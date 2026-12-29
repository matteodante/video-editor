//! Stack-headroom guard for synchronous N-API entrypoints.
//!
//! On Windows, host main/worker threads can run with a 1 MiB default stack (and V8 consumes part
//! of it before entering N-API). Deep synchronous calls such as project parsing, session command
//! execution, expression evaluation, and serialization check remaining stack headroom and, when
//! headroom is below [`MIN_HEADROOM_BYTES`], dispatch onto a single persistent [`SAFE_STACK_BYTES`]
//! worker thread owned by the session instead of spawning a new 8 MiB thread per RPC.

use napi::bindgen_prelude::{Error, Result};
use std::sync::{Mutex, mpsc};

/// Stack size allocated for trampolined synchronous N-API calls (8 MiB, matching macOS/Linux).
pub const SAFE_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Minimum remaining stack headroom before trampolining onto the persistent 8 MiB worker thread.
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

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Single persistent 8 MiB worker thread that executes stack-guarded synchronous calls without
/// per-RPC OS thread creation and joins cleanly on drop.
pub struct StackWorker {
    tx: Option<mpsc::Sender<Job>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

enum WorkerRunError {
    Disconnected(Error),
    Job(Error),
}

impl StackWorker {
    pub fn spawn() -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        let handle = std::thread::Builder::new()
            .name("editor-bridge-stack".into())
            .stack_size(SAFE_STACK_BYTES)
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
            .map_err(|e| Error::from_reason(format!("spawn stack-guarded worker thread: {e}")))?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    fn run_inner<T, F>(&self, f: F) -> std::result::Result<T, WorkerRunError>
    where
        F: FnOnce() -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let tx = self.tx.as_ref().ok_or_else(|| {
            WorkerRunError::Disconnected(Error::from_reason("stack-guarded worker is closed"))
        })?;
        let (reply_tx, reply_rx) = mpsc::sync_channel::<Result<T>>(1);
        let job: Job = Box::new(move || {
            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
                Ok(res) => res,
                Err(_) => Err(Error::from_reason(
                    "stack-guarded synchronous N-API call aborted unexpectedly",
                )),
            };
            let _ = reply_tx.send(outcome);
        });
        tx.send(job).map_err(|_| {
            WorkerRunError::Disconnected(Error::from_reason(
                "stack-guarded worker thread exited unexpectedly",
            ))
        })?;
        let outcome = reply_rx.recv().map_err(|_| {
            WorkerRunError::Disconnected(Error::from_reason(
                "stack-guarded synchronous N-API call aborted unexpectedly",
            ))
        })?;
        outcome.map_err(WorkerRunError::Job)
    }

    pub fn run<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.run_inner(f).map_err(|err| match err {
            WorkerRunError::Disconnected(e) | WorkerRunError::Job(e) => e,
        })
    }
}

impl Drop for StackWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Lazily initialized persistent 8 MiB worker owned by an `EngineSession`.
///
/// On macOS/Linux (8 MiB default stack) no thread is ever spawned; on Windows (1 MiB default
/// stack) at most one worker thread is created for the lifetime of the session and joined cleanly
/// on `shutdown()` or drop.
#[derive(Default)]
pub struct LazyStackWorker {
    worker: Mutex<Option<StackWorker>>,
}

impl LazyStackWorker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `f` inline when the current thread has at least [`MIN_HEADROOM_BYTES`] of stack
    /// headroom (or on platforms without tight default thread stacks), and otherwise dispatches
    /// `f` onto the persistent [`SAFE_STACK_BYTES`] worker thread.
    pub fn run_with_safe_stack<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        if let Some(remaining) = remaining_stack_bytes()
            && remaining < MIN_HEADROOM_BYTES
        {
            return self.run_on_worker(f);
        }
        f()
    }

    /// Unconditionally runs `f` on the persistent [`SAFE_STACK_BYTES`] worker thread.
    pub fn run_on_worker<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| Error::from_reason("stack worker lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(StackWorker::spawn()?);
        }
        let Some(worker) = guard.as_ref() else {
            return Err(Error::from_reason("stack worker unavailable"));
        };
        match worker.run_inner(f) {
            Ok(val) => Ok(val),
            Err(WorkerRunError::Job(err)) => Err(err),
            Err(WorkerRunError::Disconnected(err)) => {
                *guard = None;
                Err(err)
            }
        }
    }

    /// Stops and joins the persistent worker thread if one was spawned.
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.worker.lock() {
            guard.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_stack_worker_reuses_single_thread_and_survives_panics() {
        let worker = LazyStackWorker::new();
        let caller_tid = std::thread::current().id();
        let first_tid = worker
            .run_on_worker(|| Ok(std::thread::current().id()))
            .expect("first call");
        assert_ne!(
            first_tid, caller_tid,
            "worker must run on a dedicated thread"
        );

        for i in 0..1000usize {
            let (tid, val) = worker
                .run_on_worker(move || Ok((std::thread::current().id(), i + 1)))
                .expect("reused worker call");
            assert_eq!(tid, first_tid, "must reuse the same persistent thread");
            assert_eq!(val, i + 1);
        }

        let panicked: Result<()> = worker.run_on_worker(|| {
            panic!("simulated deep failure");
        });
        assert!(panicked.is_err(), "panic must propagate cleanly as Err");

        let after_panic_tid = worker
            .run_on_worker(|| Ok(std::thread::current().id()))
            .expect("worker must remain usable after caught panic");
        assert_eq!(after_panic_tid, first_tid);

        worker.shutdown();
        let respawned_tid = worker
            .run_on_worker(|| Ok(std::thread::current().id()))
            .expect("worker respawns lazily after shutdown");
        assert_ne!(respawned_tid, caller_tid);
    }

    #[test]
    fn lazy_stack_worker_recovers_after_channel_disconnect() {
        let caller_tid = std::thread::current().id();
        let worker = LazyStackWorker::new();

        // 1) Simulate send failure (worker exited and dropped receiver).
        {
            let (dead_tx, dead_rx) = mpsc::channel::<Job>();
            drop(dead_rx);
            *worker.worker.lock().expect("lock") = Some(StackWorker {
                tx: Some(dead_tx),
                handle: None,
            });
        }
        assert!(
            worker.run_on_worker(|| Ok(1usize)).is_err(),
            "send to dead worker must return Err"
        );
        let recovered_after_send = worker
            .run_on_worker(|| Ok(std::thread::current().id()))
            .expect("next call must lazily respawn a healthy worker");
        assert_ne!(recovered_after_send, caller_tid);

        // 2) Simulate recv failure (worker dropped the job without sending a reply).
        {
            let (tx, rx) = mpsc::channel::<Job>();
            let handle = std::thread::spawn(move || {
                let _dropped_job = rx.recv();
            });
            *worker.worker.lock().expect("lock") = Some(StackWorker {
                tx: Some(tx),
                handle: Some(handle),
            });
        }
        assert!(
            worker.run_on_worker(|| Ok(2usize)).is_err(),
            "dropped reply channel must return Err"
        );
        let recovered_after_recv = worker
            .run_on_worker(|| Ok(std::thread::current().id()))
            .expect("next call must lazily respawn after recv disconnect");
        assert_ne!(recovered_after_recv, caller_tid);
    }
}
