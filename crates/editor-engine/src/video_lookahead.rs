use crate::source::{Forward, Frame, Policy, open_at_with_surface_cap};
use editor_media::decode::Backend;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

const MAX_LOOKAHEAD_PENDING: usize = 4;
const MAX_LOOKAHEAD_READY: usize = 4;
const MAX_LOOKAHEAD_ERRORS: usize = 32;
const MAX_FAILED_IN_FLIGHT: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct PrewarmRequest {
    pub layer_id: String,
    pub cache_key: String,
    pub path: PathBuf,
    pub start_seconds: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrewarmStats {
    pub hits: usize,
    pub waits: usize,
    pub misses: usize,
    pub errors: usize,
}

struct LookaheadJob {
    key: String,
    path: PathBuf,
    start_seconds: f64,
}

struct InFlightJob {
    path: PathBuf,
    start_seconds: f64,
    generation: u64,
    invalidated: bool,
}

impl InFlightJob {
    fn is_active(&self, current_generation: u64, path: &Path) -> bool {
        !self.invalidated && self.generation == current_generation && self.path == path
    }
}

struct WorkerExitGuard {
    shared: Arc<(Mutex<LookaheadState>, Condvar, Condvar)>,
}

impl Drop for WorkerExitGuard {
    fn drop(&mut self) {
        let (lock, _, done_cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.stop = true;
        st.in_flight.clear();
        done_cv.notify_all();
    }
}

struct InFlightGuard<'a> {
    shared: &'a Arc<(Mutex<LookaheadState>, Condvar, Condvar)>,
    key: String,
    armed: bool,
}

impl<'a> InFlightGuard<'a> {
    fn new(shared: &'a Arc<(Mutex<LookaheadState>, Condvar, Condvar)>, key: String) -> Self {
        Self {
            shared,
            key,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (lock, _, done_cv) = &**self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.in_flight.remove(&self.key);
        done_cv.notify_all();
    }
}

struct FailedOpen {
    path: PathBuf,
    start_seconds: f64,
    message: String,
}

pub(super) struct PrewarmedStream {
    pub(super) path: PathBuf,
    pub(super) start_seconds: f64,
    pub(super) forward: Forward,
    pub(super) first_frame: Option<Frame>,
    seq: u64,
}

pub(super) enum LookaheadTake {
    Ready(PrewarmedStream),
    Waited(PrewarmedStream),
    Failed(String),
    Miss,
}

#[derive(Default)]
struct LookaheadState {
    stop: bool,
    generation: u64,
    pending: VecDeque<LookaheadJob>,
    in_flight: HashMap<String, InFlightJob>,
    ready: HashMap<String, PrewarmedStream>,
    failed_in_flight: HashMap<String, FailedOpen>,
    errors: VecDeque<String>,
    error_count: usize,
    seq: u64,
}

type OpenerFn =
    Box<dyn FnMut(&Path, f64) -> Result<(Forward, Option<Frame>), String> + Send + 'static>;

pub(super) struct LookaheadWorker {
    shared: Arc<(Mutex<LookaheadState>, Condvar, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl LookaheadWorker {
    pub(super) fn new(backend: Backend, policy: Policy, surface_cap: usize) -> Self {
        Self::with_opener(Box::new(move |path, start_seconds| {
            open_at_with_surface_cap(backend.clone(), path, policy, start_seconds, surface_cap)
                .map_err(|e| e.to_string())
        }))
    }

    pub(super) fn with_opener(mut opener: OpenerFn) -> Self {
        let shared = Arc::new((
            Mutex::new(LookaheadState::default()),
            Condvar::new(),
            Condvar::new(),
        ));
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("video lookahead".into())
            .spawn(move || {
                let _exit_guard = WorkerExitGuard {
                    shared: Arc::clone(&thread_shared),
                };
                let (lock, work_cv, done_cv) = &*thread_shared;
                loop {
                    let (job, job_gen) = {
                        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !st.stop && st.pending.is_empty() {
                            st = work_cv.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        if st.stop {
                            return;
                        }
                        let Some(job) = st.pending.pop_front() else {
                            continue;
                        };
                        let job_gen = st.generation;
                        st.in_flight.insert(
                            job.key.clone(),
                            InFlightJob {
                                path: job.path.clone(),
                                start_seconds: job.start_seconds,
                                generation: job_gen,
                                invalidated: false,
                            },
                        );
                        (job, job_gen)
                    };
                    let mut in_flight_guard = InFlightGuard::new(&thread_shared, job.key.clone());
                    let opened = opener(&job.path, job.start_seconds);
                    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                    in_flight_guard.disarm();
                    let was_invalidated = st
                        .in_flight
                        .remove(&job.key)
                        .map(|j| j.invalidated)
                        .unwrap_or(true);
                    if st.stop {
                        drop(opened);
                        done_cv.notify_all();
                        return;
                    }
                    if job_gen != st.generation || was_invalidated {
                        drop(opened);
                        done_cv.notify_all();
                        continue;
                    }
                    match opened {
                        Ok((forward, first_frame)) => {
                            st.seq += 1;
                            let seq = st.seq;
                            if st.ready.len() >= MAX_LOOKAHEAD_READY
                                && !st.ready.contains_key(&job.key)
                                && let Some(oldest_key) = st
                                    .ready
                                    .iter()
                                    .min_by_key(|(_, v)| v.seq)
                                    .map(|(k, _)| k.clone())
                            {
                                st.ready.remove(&oldest_key);
                            }
                            st.failed_in_flight.remove(&job.key);
                            st.ready.insert(
                                job.key,
                                PrewarmedStream {
                                    path: job.path,
                                    start_seconds: job.start_seconds,
                                    forward,
                                    first_frame,
                                    seq,
                                },
                            );
                        }
                        Err(err) => {
                            let msg = format!("{}: {err}", job.path.display());
                            eprintln!(
                                "[rust-diag] lookahead_open_error key={:?} err={}",
                                job.key, msg
                            );
                            st.error_count += 1;
                            if st.errors.len() >= MAX_LOOKAHEAD_ERRORS {
                                st.errors.pop_front();
                            }
                            st.errors.push_back(msg.clone());
                            if st.failed_in_flight.len() >= MAX_FAILED_IN_FLIGHT
                                && !st.failed_in_flight.contains_key(&job.key)
                                && let Some(drop_key) = st.failed_in_flight.keys().next().cloned()
                            {
                                st.failed_in_flight.remove(&drop_key);
                            }
                            st.failed_in_flight.insert(
                                job.key,
                                FailedOpen {
                                    path: job.path,
                                    start_seconds: job.start_seconds,
                                    message: msg,
                                },
                            );
                        }
                    }
                    done_cv.notify_all();
                }
            })
            .ok();
        Self { shared, thread }
    }

    pub(super) fn enqueue(&self, key: String, path: PathBuf, start_seconds: f64) {
        let (lock, work_cv, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let cur_gen = st.generation;
        if st.stop
            || st.in_flight.get(&key).is_some_and(|j| {
                j.is_active(cur_gen, &path) && (j.start_seconds - start_seconds).abs() < 1e-4
            })
            || st
                .ready
                .get(&key)
                .is_some_and(|r| r.path == path && (r.start_seconds - start_seconds).abs() < 1e-4)
            || st.pending.iter().any(|p| {
                p.key == key && p.path == path && (p.start_seconds - start_seconds).abs() < 1e-4
            })
        {
            return;
        }
        st.ready.remove(&key);
        st.failed_in_flight.remove(&key);
        if st.pending.len() >= MAX_LOOKAHEAD_PENDING {
            st.pending.pop_front();
        }
        st.pending.push_back(LookaheadJob {
            key,
            path,
            start_seconds,
        });
        work_cv.notify_one();
    }

    pub(super) fn take_ready_now(&self, key: &str, path: &Path) -> Option<PrewarmedStream> {
        let (lock, _, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.pending.retain(|j| j.key != key);
        match st.ready.remove(key) {
            Some(entry) if entry.path == path => Some(entry),
            _ => None,
        }
    }

    pub(super) fn take_ready_or_wait(&self, key: &str, path: &Path, seconds: f64) -> LookaheadTake {
        let (lock, _, done_cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = st.ready.remove(key)
            && entry.path == path
        {
            st.pending.retain(|j| j.key != key);
            return LookaheadTake::Ready(entry);
        }
        let cur_gen = st.generation;
        if st
            .in_flight
            .get(key)
            .is_some_and(|job| job.is_active(cur_gen, path))
        {
            while !st.stop
                && st
                    .in_flight
                    .get(key)
                    .is_some_and(|job| job.is_active(st.generation, path))
            {
                st = done_cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if let Some(entry) = st.ready.remove(key)
                && entry.path == path
            {
                st.pending.retain(|j| j.key != key);
                return LookaheadTake::Waited(entry);
            }
            if let Some(fail) = st.failed_in_flight.remove(key)
                && fail.path == path
                && (fail.start_seconds - seconds).abs() <= 1e-4
            {
                st.pending.retain(|j| j.key != key);
                return LookaheadTake::Failed(fail.message);
            }
            st.pending.retain(|j| j.key != key);
            return LookaheadTake::Miss;
        }
        // Drop any queued duplicate for this key before the render thread opens synchronously.
        st.pending.retain(|j| j.key != key);
        LookaheadTake::Miss
    }

    pub(super) fn has_ready(&self, key: &str) -> bool {
        let (lock, _, _) = &*self.shared;
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.ready.contains_key(key)
    }

    pub(super) fn error_count(&self) -> usize {
        let (lock, _, _) = &*self.shared;
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.error_count
    }

    pub(super) fn errors(&self) -> Vec<String> {
        let (lock, _, _) = &*self.shared;
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.errors.iter().cloned().collect()
    }

    pub(super) fn clear_media(&self, media_prefix: &str) {
        let (lock, _, done_cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.pending.retain(|j| !j.key.starts_with(media_prefix));
        st.ready.retain(|k, _| !k.starts_with(media_prefix));
        st.failed_in_flight
            .retain(|k, _| !k.starts_with(media_prefix));
        for (k, job) in &mut st.in_flight {
            if k.starts_with(media_prefix) {
                job.invalidated = true;
            }
        }
        done_cv.notify_all();
    }

    pub(super) fn clear_all(&self) {
        let (lock, _, done_cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.generation = st.generation.wrapping_add(1);
        for job in st.in_flight.values_mut() {
            job.invalidated = true;
        }
        st.pending.clear();
        st.ready.clear();
        st.failed_in_flight.clear();
        done_cv.notify_all();
    }
}

impl Drop for LookaheadWorker {
    fn drop(&mut self) {
        {
            let (lock, work_cv, done_cv) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.stop = true;
            st.pending.clear();
            st.ready.clear();
            st.failed_in_flight.clear();
            work_cv.notify_all();
            done_cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Policy;
    use editor_gpu::device::Gpu;
    use editor_gpu::interop::Importer;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn in_flight_wait_reuses_single_open_and_surfaces_errors() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let backend = crate::source::backend_for(&importer).expect("backend");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");

        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let open_count = Arc::new(AtomicUsize::new(0));

        let started_w = Arc::clone(&started);
        let release_w = Arc::clone(&release);
        let open_count_w = Arc::clone(&open_count);
        let worker = LookaheadWorker::with_opener(Box::new(move |path, start| {
            open_count_w.fetch_add(1, Ordering::SeqCst);
            {
                let (m, cv) = &*started_w;
                let mut g = m.lock().unwrap();
                *g = true;
                cv.notify_all();
            }
            {
                let (m, cv) = &*release_w;
                let mut g = m.lock().unwrap();
                while !*g {
                    g = cv.wait(g).unwrap();
                }
            }
            open_at_with_surface_cap(backend.clone(), path, Policy::Fallback, start, 2)
                .map_err(|e| e.to_string())
        }));

        let key = "m1\u{0}layer-1".to_string();
        worker.enqueue(key.clone(), clip.clone(), 0.25);
        // Wait until worker has started opening the job.
        {
            let (m, cv) = &*started;
            let mut g = m.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }
        // Release worker after a short delay while main thread is waiting in take_ready_or_wait.
        let release_t = Arc::clone(&release);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            let (m, cv) = &*release_t;
            let mut g = m.lock().unwrap();
            *g = true;
            cv.notify_all();
        });

        let taken = worker.take_ready_or_wait(&key, &clip, 0.25);
        releaser.join().unwrap();
        assert!(
            matches!(taken, LookaheadTake::Waited(_)),
            "expected Waited for in-flight prewarm job"
        );
        assert_eq!(
            open_count.load(Ordering::SeqCst),
            1,
            "must open decoder exactly once"
        );

        // Now test error surfacing on a missing file.
        let bad =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/does-not-exist.mp4");
        let bad_key = "missing\u{0}layer-bad".to_string();
        worker.enqueue(bad_key.clone(), bad.clone(), 0.0);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while worker.error_count() == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(worker.error_count(), 1);
        let errs = worker.errors();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("does-not-exist.mp4"));

        // Miss on unknown key returns Miss without opening anything.
        assert!(matches!(
            worker.take_ready_or_wait("unknown\u{0}layer", &clip, 0.0),
            LookaheadTake::Miss
        ));

        // Ready hit when prewarm finishes before take_ready_or_wait.
        let key2 = "m2\u{0}layer-2".to_string();
        worker.enqueue(key2.clone(), clip.clone(), 0.5);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !worker.has_ready(&key2) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(
            worker.take_ready_or_wait(&key2, &clip, 0.5),
            LookaheadTake::Ready(_)
        ));
    }

    #[test]
    fn panicking_opener_wakes_waiters_without_deadlock() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let started_w = Arc::clone(&started);
        let release_w = Arc::clone(&release);

        let worker = Arc::new(LookaheadWorker::with_opener(Box::new(
            move |_path, _start| {
                {
                    let (m, cv) = &*started_w;
                    *m.lock().unwrap() = true;
                    cv.notify_all();
                }
                {
                    let (m, cv) = &*release_w;
                    let mut g = m.lock().unwrap();
                    while !*g {
                        g = cv.wait(g).unwrap();
                    }
                }
                panic!("simulated opener panic");
            },
        )));

        let key = "m-panic\u{0}layer".to_string();
        worker.enqueue(key.clone(), clip.clone(), 0.0);
        {
            let (m, cv) = &*started;
            let mut g = m.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }

        let worker_wait = Arc::clone(&worker);
        let clip_wait = clip.clone();
        let key_wait = key.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let res = worker_wait.take_ready_or_wait(&key_wait, &clip_wait, 0.0);
            let _ = done_tx.send(matches!(res, LookaheadTake::Miss));
        });

        std::thread::sleep(Duration::from_millis(25));
        {
            let (m, cv) = &*release;
            *m.lock().unwrap() = true;
            cv.notify_all();
        }

        let got_miss = done_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("waiter must not deadlock when opener panics");
        waiter.join().unwrap();
        assert!(got_miss, "waiter should receive Miss after opener panic");
    }

    #[test]
    fn clear_all_during_in_flight_wakes_waiter_and_allows_immediate_reenqueue() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let backend = crate::source::backend_for(&importer).expect("backend");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");

        let call_num = Arc::new(AtomicUsize::new(0));
        let first_started = Arc::new((Mutex::new(false), Condvar::new()));
        let first_release = Arc::new((Mutex::new(false), Condvar::new()));

        let call_w = Arc::clone(&call_num);
        let started_w = Arc::clone(&first_started);
        let release_w = Arc::clone(&first_release);
        let worker = Arc::new(LookaheadWorker::with_opener(Box::new(
            move |path, start| {
                let n = call_w.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    {
                        let (m, cv) = &*started_w;
                        *m.lock().unwrap() = true;
                        cv.notify_all();
                    }
                    {
                        let (m, cv) = &*release_w;
                        let mut g = m.lock().unwrap();
                        while !*g {
                            g = cv.wait(g).unwrap();
                        }
                    }
                }
                open_at_with_surface_cap(backend.clone(), path, Policy::Fallback, start, 2)
                    .map_err(|e| e.to_string())
            },
        )));

        let key = "m-clear\u{0}layer".to_string();
        worker.enqueue(key.clone(), clip.clone(), 0.2);
        {
            let (m, cv) = &*first_started;
            let mut g = m.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }

        let worker_wait = Arc::clone(&worker);
        let clip_wait = clip.clone();
        let key_wait = key.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let res = worker_wait.take_ready_or_wait(&key_wait, &clip_wait, 0.2);
            let _ = done_tx.send(matches!(res, LookaheadTake::Miss));
        });

        std::thread::sleep(Duration::from_millis(25));
        worker.clear_all();
        // Waiter must wake immediately without waiting for the stale first open.
        let got_miss = done_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("clear_all must wake in-flight waiters");
        waiter.join().unwrap();
        assert!(got_miss);

        // Immediate re-enqueue of the exact same (key, path, start_seconds) must NOT be swallowed.
        worker.enqueue(key.clone(), clip.clone(), 0.2);
        {
            let (m, cv) = &*first_release;
            *m.lock().unwrap() = true;
            cv.notify_all();
        }

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while (!worker.has_ready(&key) || call_num.load(Ordering::SeqCst) < 2)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(call_num.load(Ordering::SeqCst), 2);
        assert!(matches!(
            worker.take_ready_or_wait(&key, &clip, 0.2),
            LookaheadTake::Ready(_)
        ));
    }

    #[test]
    fn clear_media_during_in_flight_wakes_waiter_and_discards_stale_result() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let backend = crate::source::backend_for(&importer).expect("backend");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");

        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let started_w = Arc::clone(&started);
        let release_w = Arc::clone(&release);
        let worker = Arc::new(LookaheadWorker::with_opener(Box::new(
            move |path, start| {
                {
                    let (m, cv) = &*started_w;
                    *m.lock().unwrap() = true;
                    cv.notify_all();
                }
                {
                    let (m, cv) = &*release_w;
                    let mut g = m.lock().unwrap();
                    while !*g {
                        g = cv.wait(g).unwrap();
                    }
                }
                open_at_with_surface_cap(backend.clone(), path, Policy::Fallback, start, 2)
                    .map_err(|e| e.to_string())
            },
        )));

        let key = "m-media\u{0}layer".to_string();
        worker.enqueue(key.clone(), clip.clone(), 0.3);
        {
            let (m, cv) = &*started;
            let mut g = m.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }

        let worker_wait = Arc::clone(&worker);
        let clip_wait = clip.clone();
        let key_wait = key.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let res = worker_wait.take_ready_or_wait(&key_wait, &clip_wait, 0.3);
            let _ = done_tx.send(matches!(res, LookaheadTake::Miss));
        });

        std::thread::sleep(Duration::from_millis(25));
        worker.clear_media("m-media\u{0}");
        let got_miss = done_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("clear_media must wake in-flight waiter");
        waiter.join().unwrap();
        assert!(got_miss);

        {
            let (m, cv) = &*release;
            *m.lock().unwrap() = true;
            cv.notify_all();
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            !worker.has_ready(&key),
            "invalidated in-flight open must not populate ready map"
        );
    }

    #[test]
    fn concurrent_waiters_wake_cleanly_with_single_open() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let backend = crate::source::backend_for(&importer).expect("backend");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");

        let open_count = Arc::new(AtomicUsize::new(0));
        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let open_w = Arc::clone(&open_count);
        let started_w = Arc::clone(&started);
        let release_w = Arc::clone(&release);
        let worker = Arc::new(LookaheadWorker::with_opener(Box::new(
            move |path, start| {
                open_w.fetch_add(1, Ordering::SeqCst);
                {
                    let (m, cv) = &*started_w;
                    *m.lock().unwrap() = true;
                    cv.notify_all();
                }
                {
                    let (m, cv) = &*release_w;
                    let mut g = m.lock().unwrap();
                    while !*g {
                        g = cv.wait(g).unwrap();
                    }
                }
                open_at_with_surface_cap(backend.clone(), path, Policy::Fallback, start, 2)
                    .map_err(|e| e.to_string())
            },
        )));

        let key = "m-conc\u{0}layer".to_string();
        worker.enqueue(key.clone(), clip.clone(), 0.1);
        {
            let (m, cv) = &*started;
            let mut g = m.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }

        let spawn_waiter = || {
            let w = Arc::clone(&worker);
            let k = key.clone();
            let c = clip.clone();
            std::thread::spawn(move || {
                matches!(w.take_ready_or_wait(&k, &c, 0.1), LookaheadTake::Waited(_))
            })
        };
        let w1 = spawn_waiter();
        let w2 = spawn_waiter();

        std::thread::sleep(Duration::from_millis(25));
        {
            let (m, cv) = &*release;
            *m.lock().unwrap() = true;
            cv.notify_all();
        }
        let r1 = w1.join().unwrap();
        let r2 = w2.join().unwrap();
        assert_eq!(open_count.load(Ordering::SeqCst), 1);
        assert_eq!(
            usize::from(r1) + usize::from(r2),
            1,
            "exactly one concurrent waiter claims the prewarmed stream while the other wakes cleanly"
        );
    }
}
