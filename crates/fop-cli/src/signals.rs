//! Ctrl-C and `SIGTERM`: the job stops at its next checkpoint, removes its temporary files
//! and leaves older output as it was. A second signal ends the program at once.

use fop_context::CancelToken;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

/// Cancels the job of this process
static TOKEN: LazyLock<CancelToken> = LazyLock::new(CancelToken::default);

/// The signal that has cancelled the job, or 0
static RECEIVED: AtomicI32 = AtomicI32::new(0);

/// How many steps are being done that the token does not stop
static WAITING: AtomicUsize = AtomicUsize::new(0);

/// The temporary files up to now. Many of them have their final names already.
static FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The token that a signal cancels
pub fn token() -> CancelToken {
    TOKEN.clone()
}

/// The exit status if a signal has stopped the job, as shells give it: 130 after Ctrl-C and
/// 143 after `SIGTERM`
pub fn exit_code() -> Option<i32> {
    let signal = RECEIVED.load(Ordering::SeqCst);
    (signal != 0).then_some(128 + signal)
}

/// Remembers a temporary file, so that the second signal can remove it.
pub fn note_file(path: &Path) {
    let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    files.push(path.to_path_buf());
}

/// Does something that waits for somebody else, for input or for a reader, or that is long. There
/// are no checkpoints in it, so that the first signal ends the program.
pub fn while_waiting<T>(step: impl FnOnce() -> T) -> T {
    WAITING.fetch_add(1, Ordering::SeqCst);
    // The signal can have come just before that.
    let signal = RECEIVED.load(Ordering::SeqCst);
    if signal != 0 {
        end(signal);
    }
    let result = step();
    WAITING.fetch_sub(1, Ordering::SeqCst);
    result
}

fn receive(signal: i32) {
    let first = RECEIVED.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
    TOKEN.cancel();
    if first.is_err() || WAITING.load(Ordering::SeqCst) > 0 {
        end(signal);
    }
}

fn end(signal: i32) -> ! {
    let files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    for file in files.iter() {
        // Most of them do not exist any more.
        let _ = std::fs::remove_file(file);
    }
    // Without the end of the other threads, which can hold any lock
    signal_hook::low_level::exit(128 + signal)
}

/// Listens for signals from now on.
///
/// # Errors
///
/// If the system does not allow that
#[cfg(unix)]
pub fn listen() -> io::Result<()> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let ignored = ignored();
    // Without knowing what is ignored, SIGHUP keeps its effect: `nohup` ignores it.
    let hangup = ignored.map(|_| SIGHUP);
    let ignored = ignored.unwrap_or(0);
    let wanted = [SIGINT, SIGTERM].into_iter().chain(hangup);
    let wanted = wanted.filter(|signal| ignored & (1 << (signal - 1)) == 0);
    let mut signals = signal_hook::iterator::Signals::new(wanted)?;
    let watch = move || signals.forever().for_each(receive);
    let thread = std::thread::Builder::new().name("signals".into());
    thread.spawn(watch).map(|_| ())
}

/// The signals that whoever has started the program wants to be ignored, one bit for each.
/// A shell does this with `SIGINT` for programs in the background. Only Linux tells it
/// without foreign code.
#[cfg(unix)]
fn ignored() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))?;
    u64::from_str_radix(line.trim(), 16).ok()
}

/// Listens for Ctrl-C from now on.
///
/// # Errors
///
/// If the system does not allow that
#[cfg(not(unix))]
pub fn listen() -> io::Result<()> {
    use signal_hook::consts::SIGINT;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::Duration;
    let flag = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(SIGINT, Arc::clone(&flag))?;
    // Nothing else is possible in the handler, and nobody can wait for a flag.
    let watch = move || loop {
        std::thread::sleep(Duration::from_millis(50));
        if flag.swap(false, Ordering::SeqCst) {
            receive(SIGINT);
        }
    };
    let thread = std::thread::Builder::new().name("signals".into());
    thread.spawn(watch).map(|_| ())
}
