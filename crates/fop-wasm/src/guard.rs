//! Calls that leave the module usable whatever happens in them
//!
//! A panic, a recursion that is too deep and a lack of memory end a WebAssembly function at
//! once: nothing in it is dropped, and the pointer of its stack stays where it was. Without
//! this module, the object whose method was called would count as borrowed for ever, and each
//! such end would leave less of the stack for the next call.
//!
//! [`guarded`] calls the function through JavaScript, which catches such an end. When the
//! caller then returns, it puts the pointer of the stack back to where it was before. What
//! the function had allocated is not freed.
//!
//! The engine ends a recursion that is too deep at the call of any function, also inside of
//! the allocator, and what is in memory is unreliable then. All later work is refused after
//! that, and work inside of work has a limit, which leaves no other known way to get there.

use crate::error::Failure;

/// Does some work, which must not keep anything half done outside of itself.
///
/// # Errors
///
/// `internal` if the work has not come to its end
#[cfg(not(target_arch = "wasm32"))]
pub fn guarded<T>(work: impl FnOnce() -> T) -> Result<T, Failure> {
    // Other programs unwind, which leaves everything in order.
    Ok(work())
}

/// How many calls can be inside of each other, when a function for events calls the converter
#[cfg(target_arch = "wasm32")]
const MAX_DEPTH: u32 = 4;

/// Does some work, which must not keep anything half done outside of itself.
///
/// # Errors
///
/// `internal` if the work has not come to its end, or if the memory is unreliable, and
/// `options` if this is inside of too many other calls
#[cfg(target_arch = "wasm32")]
#[inline(never)]
pub fn guarded<T>(work: impl FnOnce() -> T) -> Result<T, Failure> {
    use state::{DEPTH, IS_OPEN, IS_UNRELIABLE};
    use wasm_bindgen::{closure::ScopedClosure, JsCast, JsValue};

    // If no call can begin now, an earlier one has ended in this function itself.
    if IS_UNRELIABLE.get() || !IS_OPEN.get() {
        return Err(Failure::internal(
            "The stack was too small for an earlier call; load the module again",
        ));
    }
    let depth = DEPTH.get();
    if depth >= MAX_DEPTH {
        return Err(Failure::options(format!(
            "A function for events cannot call the converter inside of {MAX_DEPTH} other calls"
        )));
    }
    DEPTH.set(depth + 1);
    IS_OPEN.set(false);

    panics::listen();
    let mut work = Some(work);
    let mut result = None;
    let ended = {
        let mut call = || result = work.take().map(|work| work());
        let call = ScopedClosure::<dyn FnMut()>::borrow_mut_aborting(&mut call);
        let function: &js_sys::Function = call.as_ref().unchecked_ref();
        function.call0(&JsValue::UNDEFINED)
    };
    DEPTH.set(depth);
    IS_OPEN.set(true);
    let panic = panics::take();
    match (result, ended) {
        (Some(result), Ok(_)) => Ok(result),
        (_, ended) => {
            let thrown = ended.err();
            if panic.is_none() && !thrown.as_ref().is_some_and(is_orderly) {
                IS_UNRELIABLE.set(true);
            }
            let reason = panic.or_else(|| {
                let error = thrown?.dyn_into::<js_sys::Error>().ok()?;
                Some(String::from(error.message()))
            });
            let reason = reason.unwrap_or_else(|| "it has no result".into());
            Err(Failure::internal(format!(
                "The call has ended abnormally: {reason}"
            )))
        }
    }
}

/// Whether the memory is in order after this ended a call. A panic and a lack of memory end
/// in the instruction `unreachable`, and what a function of JavaScript throws ends the call
/// at the place that has called it. Everything else can happen anywhere.
#[cfg(target_arch = "wasm32")]
fn is_orderly(thrown: &wasm_bindgen::JsValue) -> bool {
    use wasm_bindgen::JsCast;

    let Some(error) = thrown.dyn_ref::<js_sys::Error>() else {
        return true;
    };
    let message = String::from(error.message()).to_lowercase();
    if error.is_instance_of::<js_sys::WebAssembly::RuntimeError>() {
        return message.contains("unreachable");
    }
    // The engines of Chrome and Safari, and that of Firefox
    !(message.contains("call stack") || message.contains("recursion"))
}

/// Whether the memory is in order, as far as this is known
#[cfg(target_arch = "wasm32")]
pub(crate) fn is_reliable() -> bool {
    !state::IS_UNRELIABLE.get()
}

/// Whether the memory is in order, as far as this is known
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn is_reliable() -> bool {
    true
}

#[cfg(target_arch = "wasm32")]
mod state {
    use std::cell::Cell;

    thread_local! {
        /// Whether a call can begin: at first, after each one, and in functions for events
        pub(super) static IS_OPEN: Cell<bool> = const { Cell::new(true) };
        pub(super) static IS_UNRELIABLE: Cell<bool> = const { Cell::new(false) };
        pub(super) static DEPTH: Cell<u32> = const { Cell::new(0) };
    }
}

/// Runs code of the program, which can use the converter in turn.
#[cfg(target_arch = "wasm32")]
pub(crate) fn outside<T>(call: impl FnOnce() -> T) -> T {
    state::IS_OPEN.set(true);
    let result = call();
    state::IS_OPEN.set(false);
    result
}

/// Runs code of the program, which can use the converter in turn.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn outside<T>(call: impl FnOnce() -> T) -> T {
    call()
}

/// The messages of panics
#[cfg(target_arch = "wasm32")]
mod panics {
    use std::cell::RefCell;
    use std::sync::Once;

    thread_local! {
        static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub(super) fn listen() {
        static LISTENING: Once = Once::new();
        LISTENING.call_once(|| {
            let other = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |panic| {
                let payload = panic.payload();
                let text = payload.downcast_ref::<&str>().copied();
                let text = text.or(payload.downcast_ref::<String>().map(String::as_str));
                let text = text.unwrap_or("panic");
                let text = match panic.location() {
                    // Without the directories of the computer that has built the module
                    Some(place) => {
                        let file = place.file().rsplit(['/', '\\']).next();
                        format!("{text} ({}:{})", file.unwrap_or_default(), place.line())
                    }
                    None => text.to_string(),
                };
                LAST.with(|last| {
                    if let Ok(mut last) = last.try_borrow_mut() {
                        *last = Some(text);
                    }
                });
                other(panic);
            }));
        });
        take();
    }

    pub(super) fn take() -> Option<String> {
        LAST.with(|last| last.try_borrow_mut().ok()?.take())
    }
}
