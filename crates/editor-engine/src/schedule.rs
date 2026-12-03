//! What the playback's producer does next (`docs/v2/designs/playback.md`), apart from the threads and the GPU so it can
//! be tested alone. The producer drains every waiting request into [`Scheduler::submit`] between two frames, then asks
//! [`Scheduler::next`] for one action.
//!
//! - **Latest wins.** A `Stop` or a `Seek` ends a play at once (the frame being recorded finishes); of several `Seek`s
//!   waiting, only the last is made: a drag over the timeline asks for many frames, and the ones it has passed are never
//!   made (plan Appendix A, invariant 8).
//! - **Nothing made ahead delays a request.** After a still frame the next one is made ahead, but only when no request is
//!   waiting ([`Scheduler::next`]'s `idle` argument), and a request drops it.

use std::path::PathBuf;

/// What the caller asks of the playback.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Make frames `from, from + 1, ...` ahead of the clock, until the end of the clip, a `Stop` or a `Seek`.
    Play { from: usize },
    /// A play with an out point, a rate or a loop ([`Span`]).
    PlaySpan(Span),
    /// Make no more frames.
    Stop,
    /// Make frame `n` alone (a still: a scrub or a paused seek).
    Seek(usize),
    /// Render and cache frames `[from, end)` sequentially as an After Effects-style RAM Preview.
    RamPreview { from: usize, end: Option<usize> },
    /// Play the clip's pre-render from this file instead of making its frames.
    Cached(PathBuf),
}

/// A play (M2, the transport's rate, loop and in/out): from frame `from` to the out point `end` (exclusive; the clip's
/// end when `None`), `rate` frames of the clip a tick of the project's clock (a fraction: 2/1 twice as fast, 1/2 half),
/// back to `repeat` (the in point) at the out point when it loops. The frame shown at tick `k` is the one at
/// `from + k × rate`, wrapped into the loop; a frame shown for several ticks (a rate under 1) is made once, at its
/// first tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub from: usize,
    pub end: Option<usize>,
    pub rate: (u32, u32),
    pub repeat: Option<usize>,
}

impl Span {
    /// A plain play from `from`.
    pub fn from(from: usize) -> Self {
        Self {
            from,
            end: None,
            rate: (1, 1),
            repeat: None,
        }
    }
}

/// One thing for the producer to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Make frame `n` of a play and deliver it, due at tick `k` of the play.
    Play(usize, u64),
    /// Read frame `n` of a play from the pre-render and deliver it.
    Cached(usize),
    /// Make frame `n` as a still and deliver it.
    Still(usize),
    /// Render and cache frame `n` for RAM Preview and deliver it as a still.
    RamPreview(usize),
    /// Make frame `n` ahead (keep it, deliver nothing): the frame after the last still.
    Ahead(usize),
    /// Nothing to do: wait for a request.
    Wait,
}

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Stopped,
    /// A play at its next tick, and the last frame it made.
    Playing {
        span: Span,
        tick: u64,
        last: Option<usize>,
    },
    Cached {
        next: usize,
    },
    RamPreview {
        next: usize,
        end: Option<usize>,
    },
    Still(usize),
}

/// The producer's state between requests.
#[derive(Debug)]
pub struct Scheduler {
    frames: usize,
    mode: Mode,
    /// The frame after the last still, to make ahead while idle.
    ahead: Option<usize>,
    /// The pre-render the current cached play reads, when it started (the producer opens it on `Cached(0)`).
    cache: Option<PathBuf>,
}

impl Scheduler {
    /// A clip of `frames` output frames, stopped.
    pub fn new(frames: usize) -> Self {
        Self {
            frames,
            mode: Mode::Stopped,
            ahead: None,
            cache: None,
        }
    }

    /// Updates the clip's or project's frame count (e.g. after a document edit).
    pub fn set_frames(&mut self, frames: usize) {
        self.frames = frames;
        if let Some(n) = self.ahead
            && n >= frames
        {
            self.ahead = None;
        }
        if let Mode::Still(n) = self.mode {
            self.mode = if frames == 0 {
                Mode::Stopped
            } else {
                Mode::Still(n.min(frames - 1))
            };
        }
    }

    /// Whether the scheduler is currently stopped (paused).
    pub fn is_stopped(&self) -> bool {
        matches!(self.mode, Mode::Stopped)
    }

    /// Whether the scheduler is currently stepping through a RAM Preview range.
    pub fn is_ram_preview(&self) -> bool {
        matches!(self.mode, Mode::RamPreview { .. })
    }

    /// Takes one request; the latest of several wins.
    pub fn submit(&mut self, request: Request) {
        self.ahead = None;
        self.mode = match request {
            Request::Play { from } => Mode::Playing {
                span: Span::from(from),
                tick: 0,
                last: None,
            },
            Request::PlaySpan(span) => Mode::Playing {
                span,
                tick: 0,
                last: None,
            },
            Request::Stop => Mode::Stopped,
            Request::Seek(n) => Mode::Still(n.min(self.frames.saturating_sub(1))),
            Request::RamPreview { from, end } => Mode::RamPreview { next: from, end },
            Request::Cached(path) => {
                self.cache = Some(path);
                Mode::Cached { next: 0 }
            }
        };
    }

    /// The pre-render a cached play reads.
    pub fn cache(&self) -> Option<&PathBuf> {
        self.cache.as_ref()
    }

    /// The next action. `idle` says no request is waiting (only then is a frame made ahead).
    pub fn next(&mut self, idle: bool) -> Action {
        if let Mode::Playing { span, tick, last } = &mut self.mode {
            // the next tick whose frame differs from the last made
            loop {
                match span_frame(span, *tick, self.frames) {
                    None => break,
                    Some(n) if Some(n) == *last => *tick += 1,
                    Some(n) => {
                        let k = *tick;
                        *last = Some(n);
                        *tick += 1;
                        return Action::Play(n, k);
                    }
                }
            }
        }
        match self.mode {
            Mode::Cached { next } if next < self.frames => {
                self.mode = Mode::Cached { next: next + 1 };
                Action::Cached(next)
            }
            Mode::RamPreview { next, end }
                if next < end.unwrap_or(self.frames).min(self.frames) =>
            {
                self.mode = Mode::RamPreview {
                    next: next + 1,
                    end,
                };
                Action::RamPreview(next)
            }
            Mode::Still(n) => {
                self.mode = Mode::Stopped;
                self.ahead = (n + 1 < self.frames).then_some(n + 1);
                Action::Still(n)
            }
            _ => match self.ahead {
                Some(n) if idle => {
                    self.ahead = None;
                    Action::Ahead(n)
                }
                _ => {
                    if matches!(
                        self.mode,
                        Mode::Playing { .. } | Mode::Cached { .. } | Mode::RamPreview { .. }
                    ) {
                        // the end of the clip: the play/ram-preview is over
                        self.mode = Mode::Stopped;
                    }
                    Action::Wait
                }
            },
        }
    }
}

/// The frame a play shows at tick `k`, or `None` once it is over (past its out point without a loop).
fn span_frame(span: &Span, k: u64, frames: usize) -> Option<usize> {
    let end = span.end.unwrap_or(frames).min(frames);
    let (num, den) = (
        u128::from(span.rate.0.max(1)),
        u128::from(span.rate.1.max(1)),
    );
    let p = span.from as u128 + u128::from(k) * num / den;
    if p < end as u128 {
        return Some(p as usize);
    }
    match span.repeat {
        Some(r) if r.saturating_add(1) < end => {
            let len = (end - r) as u128;
            if num.is_multiple_of(den * len) {
                return None;
            }
            Some(r + ((p - end as u128) % len) as usize)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Scheduler, steps: usize) -> Vec<Action> {
        (0..steps).map(|_| s.next(true)).collect()
    }

    #[test]
    fn a_play_makes_every_frame_to_the_end_then_waits() {
        let mut s = Scheduler::new(3);
        s.submit(Request::Play { from: 1 });
        assert_eq!(
            run(&mut s, 3),
            vec![Action::Play(1, 0), Action::Play(2, 1), Action::Wait]
        );
    }

    #[test]
    fn a_seek_during_a_play_stops_it_at_once() {
        let mut s = Scheduler::new(100);
        s.submit(Request::Play { from: 0 });
        assert_eq!(s.next(true), Action::Play(0, 0));
        assert_eq!(s.next(true), Action::Play(1, 1));
        s.submit(Request::Seek(50));
        assert_eq!(s.next(false), Action::Still(50));
        assert_eq!(
            s.next(false),
            Action::Wait,
            "no play frame after the seek, and nothing ahead while a request waits"
        );
    }

    #[test]
    fn of_several_seeks_waiting_only_the_last_is_made() {
        let mut s = Scheduler::new(100);
        for n in [10, 20, 30] {
            s.submit(Request::Seek(n));
        }
        assert_eq!(s.next(true), Action::Still(30));
    }

    #[test]
    fn the_next_frame_is_made_ahead_only_when_idle_and_a_request_drops_it() {
        let mut s = Scheduler::new(100);
        s.submit(Request::Seek(10));
        assert_eq!(s.next(true), Action::Still(10));
        assert_eq!(s.next(false), Action::Wait, "a request is waiting");
        assert_eq!(s.next(true), Action::Ahead(11));
        assert_eq!(s.next(true), Action::Wait, "made ahead once");
        s.submit(Request::Seek(40));
        assert_eq!(s.next(true), Action::Still(40));
        s.submit(Request::Stop);
        assert_eq!(
            s.next(true),
            Action::Wait,
            "the stop dropped frame 41 ahead"
        );
    }

    #[test]
    fn a_stop_ends_a_play_and_a_seek_past_the_end_is_the_last_frame() {
        let mut s = Scheduler::new(5);
        s.submit(Request::Play { from: 0 });
        assert_eq!(s.next(true), Action::Play(0, 0));
        s.submit(Request::Stop);
        assert_eq!(s.next(true), Action::Wait);
        s.submit(Request::Seek(99));
        assert_eq!(s.next(true), Action::Still(4));
        assert_eq!(s.next(true), Action::Wait, "no frame after the last");
    }

    #[test]
    fn a_span_plays_to_its_out_point_at_its_rate_and_loops() {
        let play = |span: Span, steps: usize| {
            let mut s = Scheduler::new(100);
            s.submit(Request::PlaySpan(span));
            run(&mut s, steps)
        };
        // twice as fast: every other frame, one a tick, to the out point
        assert_eq!(
            play(
                Span {
                    end: Some(16),
                    rate: (2, 1),
                    ..Span::from(10)
                },
                4
            ),
            vec![
                Action::Play(10, 0),
                Action::Play(12, 1),
                Action::Play(14, 2),
                Action::Wait
            ]
        );
        // half speed: each frame made once, at the first of its two ticks
        assert_eq!(
            play(
                Span {
                    end: Some(3),
                    rate: (1, 2),
                    ..Span::from(0)
                },
                4
            ),
            vec![
                Action::Play(0, 0),
                Action::Play(1, 2),
                Action::Play(2, 4),
                Action::Wait
            ]
        );
        // a loop from the in point 5 to the out point 8, started before it: the ticks go on
        assert_eq!(
            play(
                Span {
                    end: Some(8),
                    repeat: Some(5),
                    ..Span::from(4)
                },
                8
            ),
            [
                (4, 0),
                (5, 1),
                (6, 2),
                (7, 3),
                (5, 4),
                (6, 5),
                (7, 6),
                (5, 7)
            ]
            .map(|(n, k)| Action::Play(n, k))
            .to_vec()
        );
        // 1.5x: the frames at 0, 1.5, 3, 4.5 ... floored
        assert_eq!(
            play(
                Span {
                    end: Some(5),
                    rate: (3, 2),
                    ..Span::from(0)
                },
                5
            ),
            vec![
                Action::Play(0, 0),
                Action::Play(1, 1),
                Action::Play(3, 2),
                Action::Play(4, 3),
                Action::Wait
            ]
        );
        // an out point past the clip's end stops at its end
        assert_eq!(
            play(
                Span {
                    end: Some(500),
                    ..Span::from(98)
                },
                3
            ),
            vec![Action::Play(98, 0), Action::Play(99, 1), Action::Wait]
        );
    }

    #[test]
    fn a_cached_play_reads_every_frame_of_its_file() {
        let mut s = Scheduler::new(2);
        s.submit(Request::Cached(PathBuf::from("pre-render.mp4")));
        assert_eq!(s.cache(), Some(&PathBuf::from("pre-render.mp4")));
        assert_eq!(
            run(&mut s, 3),
            vec![Action::Cached(0), Action::Cached(1), Action::Wait]
        );
    }

    #[test]
    fn single_frame_loop_span_stops_without_hanging() {
        let mut s = Scheduler::new(20);
        s.submit(Request::PlaySpan(Span {
            from: 5,
            end: Some(6),
            rate: (1, 1),
            repeat: Some(5),
        }));
        assert_eq!(
            run(&mut s, 3),
            vec![Action::Play(5, 0), Action::Wait, Action::Wait]
        );
        assert!(s.is_stopped());

        s.submit(Request::PlaySpan(Span {
            from: 4,
            end: Some(6),
            rate: (1, 1),
            repeat: Some(5),
        }));
        assert_eq!(
            run(&mut s, 3),
            vec![Action::Play(4, 0), Action::Play(5, 1), Action::Wait]
        );

        // Rate that steps by an exact multiple of loop length would also repeat the same frame forever.
        s.submit(Request::PlaySpan(Span {
            from: 5,
            end: Some(7),
            rate: (2, 1),
            repeat: Some(5),
        }));
        assert_eq!(run(&mut s, 2), vec![Action::Play(5, 0), Action::Wait]);
    }

    #[test]
    fn set_frames_updates_bounds_for_seeks_and_plays() {
        let mut s = Scheduler::new(10);
        s.submit(Request::Seek(25));
        assert_eq!(s.next(true), Action::Still(9));

        s.set_frames(30);
        s.submit(Request::Seek(25));
        assert_eq!(s.next(false), Action::Still(25));
        // Ahead frame 26 is scheduled, then invalidated if frames shrinks below 27.
        s.set_frames(20);
        assert_eq!(s.next(true), Action::Wait);
    }

    #[test]
    fn ram_preview_steps_through_range_and_interrupts_cleanly() {
        let mut s = Scheduler::new(20);
        s.submit(Request::RamPreview {
            from: 5,
            end: Some(8),
        });
        assert!(s.is_ram_preview());
        assert_eq!(
            run(&mut s, 4),
            vec![
                Action::RamPreview(5),
                Action::RamPreview(6),
                Action::RamPreview(7),
                Action::Wait
            ]
        );
        assert!(!s.is_ram_preview());

        s.submit(Request::RamPreview { from: 0, end: None });
        assert_eq!(s.next(true), Action::RamPreview(0));
        s.submit(Request::Stop);
        assert_eq!(s.next(true), Action::Wait);
        assert!(!s.is_ram_preview());
    }
}
