//! The playback's threads on a real clip (`tests/fixtures`), the GPU and the shared-texture presenter. Ordering between
//! the test and the producer never rests on timing: a full ring is the latch (the producer cannot draw a frame until the
//! test releases a slot), and a message sent before a release reaches the producer before it (one inbox).

use editor_core::time::Rate;
use editor_core::timeline::position::ClipTiming;
use editor_engine::plan::{ClipPlayback, FramePlan};
use editor_engine::playback::{ClipSetup, Delivered, Playback};
use editor_engine::schedule::Request;
use editor_engine::source::backend_for;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::viewport::{FramePresenter, SharedFrame, SharedTexturePresenter};
use editor_media::decode::VideoDecoder;
use editor_types::PixelFormat;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const FRAMES: usize = 60;
const RATE: Rate = Rate::new(30, 1);
/// Long enough for any frame of the clip; a test that waits this long has failed.
const FRAME_WAIT: Duration = Duration::from_secs(10);
/// How long "nothing more comes" is watched for.
const QUIET: Duration = Duration::from_millis(400);

fn clip() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4")
}

fn playback_of(frames: i64) -> ClipPlayback {
    ClipPlayback {
        clip: ClipTiming::video(0.0, 1.0),
        rate: RATE,
        blur: None,
        source_frames: frames,
    }
}

struct Rig {
    playback: Playback<SharedTexturePresenter>,
    frames: mpsc::Receiver<Delivered<SharedFrame>>,
}

impl Rig {
    fn new(ring: usize, raw_size: (u32, u32)) -> Self {
        let gpu = Gpu::new(false).expect("the GPU");
        let presenter = SharedTexturePresenter::new(
            &gpu.device,
            raw_size,
            wgpu::TextureFormat::Bgra8Unorm,
            ring,
        )
        .expect("the presenter");
        let (tx, frames) = mpsc::channel();
        let playback = Playback::spawn(
            gpu,
            ClipSetup {
                path: clip(),
                playback: playback_of(FRAMES as i64),
                frames: FRAMES,
                stage: None,
                raw_size,
                source_rate: RATE,
            },
            presenter,
            move |frame| {
                let _ = tx.send(frame);
            },
        )
        .expect("the playback");
        Self { playback, frames }
    }

    /// The next frame delivered.
    fn next(&self) -> Delivered<SharedFrame> {
        self.frames.recv_timeout(FRAME_WAIT).unwrap_or_else(|_| {
            panic!(
                "no frame within {FRAME_WAIT:?}: {:?}",
                self.playback.failure()
            )
        })
    }

    fn release(&self, frame: &Delivered<SharedFrame>) {
        self.playback
            .release(frame.frame.slot, frame.frame.generation);
    }

    /// Nothing more is delivered.
    fn quiet(&self) {
        if let Ok(frame) = self.frames.recv_timeout(QUIET) {
            panic!(
                "frame {} (request {}) was delivered after the last one expected",
                frame.n, frame.request
            );
        }
    }

    /// Waits until the shell holds no slot (the releases sent are applied by the producer).
    fn none_held(&self) {
        let until = Instant::now() + FRAME_WAIT;
        while self.playback.held() != 0 {
            assert!(
                Instant::now() < until,
                "{} slots still held",
                self.playback.held()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn healthy(&self) {
        assert_eq!(self.playback.failure(), None);
        assert_eq!(self.playback.release_errors(), 0);
    }
}

#[test]
fn the_clip_decodes_frame_k_at_k_thirtieths_of_a_second() {
    let gpu = Gpu::new(false).expect("the GPU");
    let importer = Importer::new(&gpu).expect("the importer");
    let mut decoder = VideoDecoder::open(&clip(), backend_for(&importer))
        .expect("the platform's decoder opens the clip");
    let mut k = 0;
    while let Some(frame) = decoder.next_frame().expect("decode") {
        assert_eq!((frame.info.seconds() * 30.0).round() as usize, k);
        assert_eq!(frame.info.format, PixelFormat::Nv12);
        assert_eq!((frame.info.width, frame.info.height), (256, 144));
        k += 1;
    }
    assert_eq!(k, FRAMES);
    for n in 0..FRAMES as i64 {
        assert_eq!(
            playback_of(FRAMES as i64).plan(n).unwrap(),
            FramePlan::Frame(n)
        );
    }
}

#[test]
fn a_play_delivers_every_frame_in_order_without_seeking() {
    // the staging's one-pass reduction (256x144 to 128x72) on every frame
    let rig = Rig::new(3, (128, 72));
    let request = rig.playback.request(Request::Play { from: 0 }).unwrap();
    for n in 0..FRAMES {
        let frame = rig.next();
        assert_eq!((frame.n, frame.request), (n, request));
        rig.release(&frame);
    }
    rig.quiet();
    rig.none_held();
    assert_eq!(
        rig.playback.reseeks(),
        0,
        "a play from where the decoder is never seeks"
    );
    // a frame behind the decoder: one seek, counted for this request alone
    let seek = rig.playback.request(Request::Seek(10)).unwrap();
    let still = rig.next();
    assert_eq!((still.n, still.request), (10, seek));
    assert_eq!(rig.playback.reseeks(), 1);
    assert_eq!(rig.playback.total_reseeks(), 1);
    rig.release(&still);
    rig.quiet();
    rig.none_held();
    rig.healthy();
}

#[test]
fn a_seek_during_a_play_stops_it_within_one_frame() {
    let rig = Rig::new(2, (128, 72));
    let play = rig.playback.request(Request::Play { from: 0 }).unwrap();
    // both slots held: the producer cannot draw frame 2
    let held = [rig.next(), rig.next()];
    assert_eq!(
        held.iter().map(|f| (f.n, f.request)).collect::<Vec<_>>(),
        [(0, play), (1, play)]
    );
    let seek = rig.playback.request(Request::Seek(40)).unwrap();
    assert!(seek > play);
    for frame in &held {
        rig.release(frame);
    }
    let still = rig.next();
    assert_eq!(
        (still.n, still.request),
        (40, seek),
        "the seek's frame, and no play frame after it"
    );
    rig.release(&still);
    rig.quiet();
    assert_eq!(
        rig.playback.reseeks(),
        0,
        "frame 40 is less than 90 frames ahead: decoded forward"
    );
    rig.none_held();
    rig.healthy();
}

#[test]
fn of_three_waiting_seeks_only_the_last_is_made() {
    let rig = Rig::new(1, (128, 72));
    rig.playback.request(Request::Seek(5)).unwrap();
    let first = rig.next();
    assert_eq!(first.n, 5);
    // the one slot held: none of these can be drawn before the release that follows them
    let numbers: Vec<u64> = [10, 20, 30]
        .into_iter()
        .map(|n| rig.playback.request(Request::Seek(n)).unwrap())
        .collect();
    rig.release(&first);
    let last = rig.next();
    assert_eq!((last.n, last.request), (30, numbers[2]));
    rig.release(&last);
    rig.quiet();
    rig.none_held();
    rig.healthy();
}

#[test]
fn a_stop_leaves_no_slot_held_and_the_whole_ring_comes_back() {
    let rig = Rig::new(3, (128, 72));
    rig.playback.request(Request::Play { from: 0 }).unwrap();
    let held = [rig.next(), rig.next(), rig.next()];
    rig.playback.request(Request::Stop).unwrap();
    for frame in &held {
        rig.release(frame);
    }
    rig.quiet();
    rig.none_held();
    // every slot is free again: a new play fills the whole ring without a release
    let play = rig.playback.request(Request::Play { from: 10 }).unwrap();
    let again = [rig.next(), rig.next(), rig.next()];
    assert_eq!(
        again.iter().map(|f| (f.n, f.request)).collect::<Vec<_>>(),
        [(10, play), (11, play), (12, play)]
    );
    rig.playback.request(Request::Stop).unwrap();
    for frame in &again {
        rig.release(frame);
    }
    rig.quiet();
    rig.none_held();
    rig.healthy();
}

#[test]
fn a_cached_play_reads_every_frame_of_its_file() {
    // the clip at its own size is its own pre-render
    let rig = Rig::new(2, (256, 144));
    let request = rig.playback.request(Request::Cached(clip())).unwrap();
    for n in 0..FRAMES {
        let frame = rig.next();
        assert_eq!((frame.n, frame.request), (n, request));
        rig.release(&frame);
    }
    rig.quiet();
    rig.none_held();
    rig.healthy();
}

#[test]
fn the_callers_numbers_reach_the_frames_and_must_grow() {
    let rig = Rig::new(2, (128, 72));
    rig.playback.request_numbered(Request::Seek(3), 7).unwrap();
    let still = rig.next();
    assert_eq!((still.n, still.request), (3, 7));
    rig.release(&still);
    assert!(
        rig.playback.request_numbered(Request::Seek(4), 7).is_err(),
        "a number that does not grow is refused"
    );
    assert_eq!(
        rig.playback.request(Request::Seek(5)).unwrap(),
        8,
        "the next after the caller's"
    );
    let still = rig.next();
    assert_eq!((still.n, still.request), (5, 8));
    rig.release(&still);
    rig.quiet();
    rig.none_held();
    rig.healthy();
}

#[test]
fn requests_outside_the_clip_and_a_presenter_of_another_size_are_refused() {
    let rig = Rig::new(1, (128, 72));
    assert!(rig.playback.request(Request::Seek(FRAMES)).is_err());
    assert!(
        rig.playback
            .request(Request::Play { from: FRAMES })
            .is_err()
    );
    assert!(
        rig.playback
            .request(Request::Cached(PathBuf::from("/nowhere.mp4")))
            .is_err()
    );
    let gpu = Gpu::new(false).unwrap();
    let presenter =
        SharedTexturePresenter::new(&gpu.device, (64, 36), wgpu::TextureFormat::Bgra8Unorm, 1)
            .unwrap();
    assert_eq!(presenter.size(), (64, 36));
    let refused = Playback::spawn(
        gpu,
        ClipSetup {
            path: clip(),
            playback: playback_of(FRAMES as i64),
            frames: FRAMES,
            stage: None,
            raw_size: (128, 72),
            source_rate: RATE,
        },
        presenter,
        |_| {},
    );
    assert!(refused.is_err());
}
