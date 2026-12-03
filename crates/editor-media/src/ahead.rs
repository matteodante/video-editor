use crate::decode::{Backend, DecodeError, DecodedFrame, VideoDecoder, plain_error};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

pub const AHEAD: usize = 6;

const _: () = assert!(AHEAD + 2 <= crate::decode::HELD_OUTSIDE_THE_DECODER);

type AheadFrame = (u64, Result<Option<DecodedFrame>, DecodeError>);

pub enum FrameSource {
    Here(VideoDecoder),
    Ahead {
        frames: Option<mpsc::Receiver<AheadFrame>>,
        seeks: Option<mpsc::Sender<f64>>,
        generation: u64,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    },
}

impl Drop for FrameSource {
    fn drop(&mut self) {
        if let FrameSource::Ahead {
            frames,
            seeks,
            stop,
            thread,
            ..
        } = self
        {
            stop.store(true, Ordering::Release);
            drop(frames.take());
            drop(seeks.take());
            if let Some(handle) = thread.take() {
                let _ = handle.join();
            }
        }
    }
}

impl FrameSource {
    pub fn open(
        path: &Path,
        backend: Backend,
        from_seconds: f64,
        ahead: bool,
    ) -> Result<Self, DecodeError> {
        let mut decoder = VideoDecoder::open(path, backend)?;
        decoder.seek(from_seconds)?;
        if !ahead {
            return Ok(FrameSource::Here(decoder));
        }
        let (tx, rx) = mpsc::sync_channel(AHEAD);
        let (seek_tx, seek_rx) = mpsc::channel::<f64>();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            crate::thread::mark_playback();
            let mut generation = 0u64;
            let mut ended = false;
            loop {
                if thread_stop.load(Ordering::Acquire) {
                    return;
                }
                let mut pending_seek = None;
                if ended {
                    let Ok(seconds) = seek_rx.recv() else { return };
                    if thread_stop.load(Ordering::Acquire) {
                        return;
                    }
                    generation += 1;
                    pending_seek = Some(seconds);
                    ended = false;
                }
                while let Ok(seconds) = seek_rx.try_recv() {
                    generation += 1;
                    pending_seek = Some(seconds);
                }
                if thread_stop.load(Ordering::Acquire) {
                    return;
                }
                if let Some(seconds) = pending_seek
                    && let Err(e) = decoder.seek(seconds)
                {
                    let _ = tx.send((generation, Err(e)));
                    return;
                }
                match decoder.next_frame() {
                    Ok(Some(frame)) => {
                        if tx.send((generation, Ok(Some(frame)))).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {
                        ended = true;
                        if tx.send((generation, Ok(None))).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send((generation, Err(e)));
                        return;
                    }
                }
            }
        });
        Ok(FrameSource::Ahead {
            frames: Some(rx),
            seeks: Some(seek_tx),
            generation: 0,
            stop,
            thread: Some(thread),
        })
    }

    pub fn try_next(&mut self) -> Result<Option<DecodedFrame>, DecodeError> {
        match self {
            FrameSource::Here(d) => d.next_frame(),
            FrameSource::Ahead {
                frames, generation, ..
            } => {
                let Some(frames) = frames.as_ref() else {
                    return Err(plain_error("FrameSource::try_next", "source closed"));
                };
                loop {
                    let Ok((g, result)) = frames.recv() else {
                        return Err(plain_error(
                            "FrameSource::try_next",
                            "decode thread terminated",
                        ));
                    };
                    if g == *generation {
                        return result;
                    }
                }
            }
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), DecodeError> {
        match self {
            FrameSource::Here(d) => d.seek(seconds),
            FrameSource::Ahead {
                seeks, generation, ..
            } => {
                *generation += 1;
                let Some(seeks) = seeks.as_ref() else {
                    return Err(plain_error("FrameSource::seek", "source closed"));
                };
                seeks
                    .send(seconds)
                    .map_err(|_| plain_error("FrameSource::seek", "decode thread terminated"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_from_ahead_thread_propagate_instead_of_returning_eof() {
        let (tx, rx) = mpsc::sync_channel(AHEAD);
        let (seek_tx, _seek_rx) = mpsc::channel();
        tx.send((0, Err(plain_error("decode", "corrupt frame"))))
            .unwrap();
        let mut src = FrameSource::Ahead {
            frames: Some(rx),
            seeks: Some(seek_tx),
            generation: 0,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        };
        let err = src.try_next().err().expect("error must propagate");
        assert!(err.to_string().contains("corrupt frame"), "{err}");

        drop(tx);
        let err2 = src.try_next().err().expect("disconnect must propagate");
        assert!(err2.to_string().contains("terminated"), "{err2}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn drop_joins_decode_thread_while_ahead_queue_is_full() {
        use std::path::PathBuf;
        use std::time::Duration;

        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
        let mut src = FrameSource::open(&fixture, Backend::VideoToolbox, 0.0, true)
            .expect("open ahead source");
        std::thread::sleep(Duration::from_millis(60));
        assert!(src.try_next().expect("first frame").is_some());
        std::thread::sleep(Duration::from_millis(40));

        let handle = match &mut src {
            FrameSource::Ahead { thread, .. } => thread.as_ref().map(|h| h.thread().id()),
            FrameSource::Here(_) => None,
        };
        assert!(handle.is_some());
        drop(src);

        let mut src2 = FrameSource::open(&fixture, Backend::VideoToolbox, 0.0, true)
            .expect("open second ahead source");
        let mut count = 0;
        while let Some(_f) = src2.try_next().expect("read frame") {
            count += 1;
        }
        assert!(count > 0);
        src2.seek(0.0).expect("seek back");
        assert!(src2.try_next().expect("frame after eof seek").is_some());
    }
}
