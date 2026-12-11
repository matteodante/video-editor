//! Stack-headroom guard for synchronous N-API entrypoints.
//!
//! On Windows, host main/worker threads can run with a 1 MiB default stack (and V8 consumes part
//! of it before entering N-API). Deep synchronous calls such as project parsing, session command
//! execution, expression evaluation, and serialization check remaining stack headroom and, when
//! headroom is below [`MIN_HEADROOM_BYTES`], trampoline onto a scoped [`SAFE_STACK_BYTES`] thread.

use napi::bindgen_prelude::{Error, Result};

/// Stack size allocated for trampolined synchronous N-API calls (8 MiB, matching macOS/Linux).
pub const SAFE_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Minimum remaining stack headroom before trampolining onto an 8 MiB scoped thread.
pub const MIN_HEADROOM_BYTES: usize = 2 * 1024 * 1024;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadStackLimits(low_limit: *mut usize, high_limit: *mut usize);
}

/// Returns the approximate remaining stack bytes on the current thread when the OS exposes
/// stack bounds (Windows), or `None` on platforms with an 8 MiB default stack.
#[inline]
pub fn remaining_stack_bytes() -> Option<usize> {
    #[cfg(windows)]
    {
        let mut low: usize = 0;
        let mut high: usize = 0;
        // SAFETY: `GetCurrentThreadStackLimits` writes two `usize` values to valid stack pointers.
        unsafe {
            GetCurrentThreadStackLimits(&raw mut low, &raw mut high);
        }
        let sp = (&raw const low) as usize;
        if low > 0 && sp >= low && sp <= high {
            Some(sp.saturating_sub(low))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Runs `f` inline when the current thread has at least [`MIN_HEADROOM_BYTES`] of stack headroom
/// (or on platforms without tight default thread stacks), and otherwise runs `f` on a scoped
/// [`SAFE_STACK_BYTES`] thread.
pub fn run_with_safe_stack<T, F>(f: F) -> Result<T>
where
    F: FnOnce() -> Result<T> + Send,
    T: Send,
{
    if let Some(remaining) = remaining_stack_bytes()
        && remaining < MIN_HEADROOM_BYTES
    {
        return run_on_large_stack(f);
    }
    f()
}

/// Unconditionally runs `f` on a scoped [`SAFE_STACK_BYTES`] thread.
pub fn run_on_large_stack<T, F>(f: F) -> Result<T>
where
    F: FnOnce() -> Result<T> + Send,
    T: Send,
{
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("editor-bridge-stack".into())
            .stack_size(SAFE_STACK_BYTES)
            .spawn_scoped(scope, f)
            .map_err(|e| Error::from_reason(format!("spawn stack-guarded worker thread: {e}")))?;
        match handle.join() {
            Ok(result) => result,
            Err(_) => Err(Error::from_reason(
                "stack-guarded synchronous N-API call aborted unexpectedly",
            )),
        }
    })
}
