use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Play {
        from: usize,
    },
    PlaySpan(Span),
    Stop,
    Seek(usize),
    RamPreview {
        from: usize,
        end: Option<usize>,
    },
    Cached(PathBuf),
    /// Plays backwards from `from` at `speed` (1, 2 or 4) frames per frame; the reverse audio clock paces it.
    Reverse {
        from: usize,
        speed: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub from: usize,
    pub end: Option<usize>,
    pub rate: (u32, u32),
    pub repeat: Option<usize>,
}

impl Span {
    pub fn from(from: usize) -> Self {
        Self {
            from,
            end: None,
            rate: (1, 1),
            repeat: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Play(usize, u64),
    Cached(usize),
    Still(usize),
    RamPreview(usize),
    Ahead(usize),
    /// Draw the frame under the reverse clock, or wait for it to move.
    Reverse,
    Wait,
}

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Stopped,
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
    Reverse,
}

#[derive(Debug)]
pub struct Scheduler {
    frames: usize,
    mode: Mode,
    ahead: Option<usize>,
    cache: Option<PathBuf>,
}

impl Scheduler {
    pub fn new(frames: usize) -> Self {
        Self {
            frames,
            mode: Mode::Stopped,
            ahead: None,
            cache: None,
        }
    }

    pub fn set_frames(&mut self, frames: usize) {
        self.frames = frames;
        if let Some(n) = self.ahead
            && n >= frames
        {
            self.ahead = None;
        }
        if frames == 0 {
            self.mode = Mode::Stopped;
            return;
        }
        match &mut self.mode {
            Mode::Still(n) => {
                *n = (*n).min(frames - 1);
            }
            Mode::Playing { span, tick, last } => {
                if let Some(end) = &mut span.end {
                    *end = (*end).min(frames);
                }
                if let Some(rep) = &mut span.repeat
                    && *rep >= frames
                {
                    *rep = frames - 1;
                }
                if span.from >= frames {
                    self.mode = Mode::Stopped;
                } else if let Some(last_frame) = *last
                    && last_frame >= frames
                {
                    *last = Some(frames - 1);
                    if span.repeat.is_none() {
                        self.mode = Mode::Stopped;
                    } else {
                        *tick = 0;
                    }
                }
            }
            Mode::Cached { next } => {
                if *next >= frames {
                    self.mode = Mode::Stopped;
                }
            }
            Mode::RamPreview { next, end } => {
                if let Some(e) = end {
                    *e = (*e).min(frames);
                }
                if *next >= end.unwrap_or(frames).min(frames) {
                    self.mode = Mode::Stopped;
                }
            }
            Mode::Reverse | Mode::Stopped => {}
        }
    }

    pub fn is_stopped(&self) -> bool {
        matches!(self.mode, Mode::Stopped)
    }

    pub fn is_ram_preview(&self) -> bool {
        matches!(self.mode, Mode::RamPreview { .. })
    }

    pub fn is_reverse(&self) -> bool {
        matches!(self.mode, Mode::Reverse)
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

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
            Request::Reverse { .. } => Mode::Reverse,
        };
    }

    pub fn cache(&self) -> Option<&PathBuf> {
        self.cache.as_ref()
    }

    pub fn next(&mut self, idle: bool) -> Action {
        if let Mode::Playing { span, tick, last } = &mut self.mode {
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
            Mode::Reverse => Action::Reverse,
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
                        self.mode = Mode::Stopped;
                    }
                    Action::Wait
                }
            },
        }
    }
}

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
    fn a_reverse_play_asks_for_the_clock_until_another_request_replaces_it() {
        let mut s = Scheduler::new(100);
        s.submit(Request::Reverse { from: 40, speed: 2 });
        assert!(s.is_reverse());
        assert_eq!(run(&mut s, 3), vec![Action::Reverse; 3]);
        s.submit(Request::Seek(10));
        assert!(!s.is_reverse());
        assert_eq!(s.next(false), Action::Still(10));
        s.submit(Request::Reverse { from: 10, speed: 1 });
        s.submit(Request::Stop);
        assert_eq!(s.next(true), Action::Wait);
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

    #[test]
    fn data_43_set_frames_zero_stops_all_modes_and_shortening_clamps_active_play() {
        // 1. Shortening an active Play clamps its cursor/end to the new timeline length.
        let mut s = Scheduler::new(100);
        s.submit(Request::Play { from: 50 });
        assert_eq!(s.next(true), Action::Play(50, 0));
        s.set_frames(20);
        let next = s.next(true);
        assert!(
            matches!(next, Action::Wait) || matches!(next, Action::Play(n, _) if n < 20),
            "shortened Play must never emit a frame >= 20: {next:?}"
        );

        // 2. Setting frames to 0 stops Playing, Reverse, Still, and RamPreview cleanly.
        for req in [
            Request::Play { from: 0 },
            Request::Reverse { from: 10, speed: 1 },
            Request::Seek(5),
            Request::RamPreview {
                from: 0,
                end: Some(10),
            },
        ] {
            let mut s = Scheduler::new(30);
            s.submit(req);
            s.set_frames(0);
            assert_eq!(s.frames(), 0);
            assert!(!s.is_reverse());
            assert!(!s.is_ram_preview());
            assert_eq!(s.next(true), Action::Wait);
        }
    }
}
