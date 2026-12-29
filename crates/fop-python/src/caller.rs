//! A conversion in a thread of its own, while the thread of the caller stays with Python
//!
//! Only the main thread of Python can handle signals, and only while it is not busy with
//! something else. So it waits for the conversion, looks for Ctrl+C, and calls the functions
//! of the program: they run in the thread that has started the conversion, as they expect.

use crate::error::to_python;
use crate::event::Event;
use fop::{Action, CancelToken, EventSink};
use pyo3::prelude::*;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// The time between two looks at signals and at the token of the caller
const INTERVAL: Duration = Duration::from_millis(50);

/// Documents can be nested deeply, and threads have less room than a program.
const STACK_SIZE: usize = 16 * 1024 * 1024;

type Task = Box<dyn FnOnce(Python<'_>) + Send>;

enum Message {
    Call(Task),
    /// The conversion is over. The end of the channel does not say this, because a thread
    /// that is not needed any more can still have the other end.
    Done,
}

/// The way from the conversion to the thread that has started it
pub(crate) struct Caller {
    calls: Sender<Message>,
    raised: Mutex<Option<PyErr>>,
    /// Ends this conversion only
    pub token: CancelToken,
    /// That of the program
    given: Option<CancelToken>,
}

impl Caller {
    /// Calls something in the thread of the caller. After an exception there is no result,
    /// and the conversion ends.
    pub fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(Python<'_>) -> PyResult<T> + Send + 'static,
    ) -> Option<T> {
        // What follows from an exception is not a problem of the document.
        if self.token.is_cancelled() {
            return None;
        }
        let (answer, answered) = channel();
        let task: Task = Box::new(move |py| {
            // Without a receiver, nobody needs the answer.
            let _ = answer.send(work(py));
        });
        self.calls.send(Message::Call(task)).ok()?;
        let answer = answered.recv().ok()?;
        // The function may have cancelled the conversion itself.
        self.look_at_token();
        match answer {
            Ok(value) => Some(value),
            Err(error) => {
                self.raise(error);
                None
            }
        }
    }

    fn look_at_token(&self) {
        if self.given.as_ref().is_some_and(CancelToken::is_cancelled) {
            self.token.cancel();
        }
    }

    /// Ends the conversion because of an exception.
    fn raise(&self, error: PyErr) {
        self.token.cancel();
        let mut raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        raised.get_or_insert(error);
    }

    fn take_raised(&self) -> Option<PyErr> {
        let mut raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        raised.take()
    }
}

/// Runs a conversion without the GIL. `cancel` is the token of the caller, who can use it
/// for several conversions.
pub(crate) fn run<T: Send>(
    py: Python<'_>,
    cancel: Option<&CancelToken>,
    work: impl FnOnce(&Arc<Caller>) -> fop::Result<T> + Send,
) -> PyResult<T> {
    let (calls, mut receiver) = channel();
    let caller = Arc::new(Caller {
        calls: calls.clone(),
        raised: Mutex::default(),
        token: CancelToken::default(),
        given: cancel.cloned(),
    });
    caller.look_at_token();
    let result = std::thread::scope(|scope| {
        let theirs = Arc::clone(&caller);
        let worker = std::thread::Builder::new()
            .name("fop".into())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, move || {
                /// Also after a panic
                struct Done(Sender<Message>);
                impl Drop for Done {
                    fn drop(&mut self) {
                        let _ = self.0.send(Message::Done);
                    }
                }
                let _done = Done(calls);
                work(&theirs)
            })?;
        loop {
            let waiting = &mut receiver;
            match py.detach(move || waiting.recv_timeout(INTERVAL)) {
                Ok(Message::Call(task)) => task(py),
                Ok(Message::Done) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Err(interrupt) = py.check_signals() {
                caller.raise(interrupt);
            }
            caller.look_at_token();
        }
        py.detach(|| worker.join())
            .map_or_else(|panic| std::panic::resume_unwind(panic), PyResult::Ok)
    })?;
    match caller.take_raised() {
        Some(raised) => Err(raised),
        None => result.map_err(|error| to_python(py, &error)),
    }
}

/// Who gets the events
pub(crate) enum Receiver {
    /// A function of the program. If it returns `False`, the conversion ends.
    Function(Py<PyAny>),
    /// `logging.getLogger("fop")`
    Logger,
    /// `sys.stderr`
    Stderr,
    Nobody,
}

impl Receiver {
    pub fn sink(&self, py: Python<'_>, caller: &Arc<Caller>) -> Arc<dyn EventSink> {
        Arc::new(Sink {
            receiver: match self {
                Self::Function(function) => Self::Function(function.clone_ref(py)),
                Self::Logger => Self::Logger,
                Self::Stderr => Self::Stderr,
                Self::Nobody => Self::Nobody,
            },
            caller: Arc::clone(caller),
        })
    }
}

struct Sink {
    receiver: Receiver,
    caller: Arc<Caller>,
}

impl EventSink for Sink {
    fn on_event(&self, event: &fop::Event) -> Action {
        let answer = match &self.receiver {
            Receiver::Nobody => return Action::Continue,
            Receiver::Function(function) => {
                let function = Python::attach(|py| function.clone_ref(py));
                let event = Event::from(event);
                self.caller.call(move |py| {
                    let answer = function.bind(py).call1((event,))?;
                    // Everything but False goes on, so that a function need not return
                    // anything.
                    Ok(answer.extract::<bool>().unwrap_or(true))
                })
            }
            Receiver::Logger => {
                let event = Event::from(event);
                self.caller.call(move |py| log(py, event).map(|()| true))
            }
            Receiver::Stderr if event.severity > fop::Severity::Info => {
                let line = format!("{}: {event} [{}]\n", event.severity, event.id);
                self.caller.call(move |py| {
                    // There is nobody to tell if this fails.
                    let stderr = py.import("sys").and_then(|sys| sys.getattr("stderr"));
                    let _ = stderr.and_then(|stderr| stderr.call_method1("write", (line,)));
                    Ok(true)
                })
            }
            Receiver::Stderr => return Action::Continue,
        };
        match answer {
            Some(false) => Action::Abort,
            // After an exception the token ends the conversion, and it says why.
            Some(true) | None => Action::Continue,
        }
    }
}

/// Writes an event to the logger `fop`. The record has it as `event`.
fn log(py: Python<'_>, event: Event) -> PyResult<()> {
    let logging = py.import("logging")?;
    let logger = logging.call_method1("getLogger", ("fop",))?;
    let level = logging.getattr(event.level())?;
    let event = Py::new(py, event)?;
    let extra = pyo3::types::PyDict::new(py);
    extra.set_item("event", &event)?;
    let options = pyo3::types::PyDict::new(py);
    options.set_item("extra", extra)?;
    logger.call_method("log", (level, "%s", event), Some(&options))?;
    Ok(())
}
