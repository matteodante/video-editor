use super::*;

const WIDTH: usize = 320;
const HEIGHT: usize = 180;

/// Footage drawn on demand: the picture at each frame's time.
struct Drawn {
    duration: f64,
    fps: f64,
    draw: Box<dyn Fn(f64) -> Vec<[u8; 3]>>,
    next: usize,
}

impl Drawn {
    fn new(duration: f64, fps: f64, draw: impl Fn(f64) -> Vec<[u8; 3]> + 'static) -> Self {
        Self {
            duration,
            fps,
            draw: Box::new(draw),
            next: 0,
        }
    }

    fn analyze(mut self, options: &Options) -> Report {
        analyze(&mut self, options, &mut |_| {}).expect("analyze")
    }

    fn report(self) -> Report {
        self.analyze(&Options::default())
    }
}

impl Footage for Drawn {
    fn duration_seconds(&self) -> f64 {
        self.duration
    }

    fn fps(&self) -> f64 {
        self.fps
    }

    fn picture_from(&mut self, seconds: f64) -> Result<Option<Picture>, String> {
        self.next = (seconds * self.fps - 1e-6).ceil().max(0.0) as usize;
        self.next_picture()
    }

    fn next_picture(&mut self) -> Result<Option<Picture>, String> {
        let at = self.next as f64 / self.fps;
        self.next += 1;
        if at > self.duration - 0.5 / self.fps {
            return Ok(None);
        }
        Picture::from_rgb(at, WIDTH as u32, HEIGHT as u32, &(self.draw)(at)).map(Some)
    }
}

fn hash(x: i64, y: i64, seed: u64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ seed.wrapping_mul(0x1656_67B1_9E37_79F9);
    h = (h ^ (h >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((h ^ (h >> 29)) >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth ground that goes on for ever: `x` and `y` in picture widths, each value 0 to 1.
fn ground(x: f64, y: f64, seed: u64) -> f64 {
    let octave = |size: f64, seed: u64| {
        let (u, v) = (x * size, y * size);
        let (i, j) = (u.floor(), v.floor());
        let ease = |t: f64| t * t * (3.0 - 2.0 * t);
        let (fu, fv) = (ease(u - i), ease(v - j));
        let corner = |di: i64, dj: i64| hash(i as i64 + di, j as i64 + dj, seed);
        let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * fu;
        let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * fu;
        top + (bottom - top) * fv
    };
    0.5 * octave(9.0, seed) + 0.3 * octave(23.0, seed + 1) + 0.2 * octave(51.0, seed + 2)
}

/// Where the camera is over the ground: how far right, and how close.
#[derive(Clone, Copy)]
struct Camera {
    x: f64,
    zoom: f64,
}

const PARKED: Camera = Camera { x: 0.0, zoom: 1.0 };

fn view(camera: Camera, place: u64) -> Vec<[u8; 3]> {
    let tint = [0, 1, 2].map(|channel| 0.4 + 0.6 * hash(channel, 0, place));
    let mut pixels = Vec::with_capacity(WIDTH * HEIGHT);
    for row in 0..HEIGHT {
        let y = (row as f64 - HEIGHT as f64 / 2.0) / WIDTH as f64 / camera.zoom;
        for column in 0..WIDTH {
            let x = (column as f64 / WIDTH as f64 - 0.5) / camera.zoom + camera.x;
            let level = 255.0 * ground(x, y, place * 100);
            pixels.push(tint.map(|t| (level * t) as u8));
        }
    }
    pixels
}

fn pan(at: f64, percent_per_second: f64) -> Camera {
    Camera {
        x: at * percent_per_second / 100.0,
        ..PARKED
    }
}

fn with_noise(mut pixels: Vec<[u8; 3]>, at: f64, strength: f64) -> Vec<[u8; 3]> {
    let seed = (at * 100_000.0) as u64;
    for (index, pixel) in pixels.iter_mut().enumerate() {
        for (channel, value) in pixel.iter_mut().enumerate() {
            let noise = hash(index as i64, channel as i64, seed) - 0.5;
            *value = (f64::from(*value) + noise * 2.0 * strength).clamp(0.0, 255.0) as u8;
        }
    }
    pixels
}

fn kinds(report: &Report) -> Vec<Kind> {
    report.segments.iter().map(|s| s.kind).collect()
}

#[track_caller]
fn assert_covers(report: &Report) {
    let segments = &report.segments;
    assert_eq!(segments.first().map(|s| s.start_seconds), Some(0.0));
    assert_eq!(
        segments.last().map(|s| s.end_seconds),
        Some(report.duration_seconds)
    );
    for pair in segments.windows(2) {
        assert_eq!(pair[0].end_seconds, pair[1].start_seconds);
    }
    for segment in segments {
        assert!(segment.end_seconds > segment.start_seconds, "{segment:?}");
    }
}

#[track_caller]
fn assert_near(value: f64, wanted: f64, tolerance: f64) {
    assert!(
        (value - wanted).abs() <= tolerance,
        "{value} is not within {tolerance} of {wanted}"
    );
}

#[test]
fn a_parked_camera_is_dead_time_with_nothing_to_shortlist() {
    let report = Drawn::new(7.0, 30.0, |_| view(PARKED, 1)).report();
    assert_covers(&report);
    assert_eq!(kinds(&report), [Kind::Still]);
    assert_near(report.segments[0].motion, 0.0, 0.05);
    assert_eq!(report.best, []);
    assert_eq!(report.cuts, []);
}

#[test]
fn a_pan_reads_its_own_speed() {
    for speed in [5.0, 20.0, 60.0] {
        let report = Drawn::new(4.0, 30.0, move |at| view(pan(at, speed), 1)).report();
        assert_eq!(kinds(&report), [Kind::Moving], "{speed} %/s");
        assert_near(report.segments[0].motion, speed, speed * 0.05);
        assert_eq!(report.cuts, [], "{speed} %/s");
    }
}

#[test]
fn flying_straight_in_moves_though_the_picture_as_a_whole_goes_nowhere() {
    let into = |at: f64| Camera {
        x: 0.0,
        zoom: 1.2f64.powf(at),
    };
    let report = Drawn::new(5.0, 30.0, move |at| view(into(at), 1)).report();
    assert_eq!(kinds(&report), [Kind::Moving]);
    assert!(report.segments[0].motion > 3.0, "{:?}", report.segments);
}

#[test]
fn the_same_shot_reads_the_same_at_30_and_60_fps() {
    let shot = |at: f64| {
        let moved = pan((at - 3.0).max(0.0), 12.0);
        view(moved, if at < 5.0 { 1 } else { 2 })
    };
    let slow = Drawn::new(7.0, 30.0, shot).report();
    let fast = Drawn::new(7.0, 60.0, shot).report();
    assert_eq!(kinds(&slow), [Kind::Still, Kind::Moving, Kind::Moving]);
    assert_eq!(kinds(&slow), kinds(&fast));
    assert_eq!(slow.cuts.len(), 1);
    assert_near(slow.cuts[0].at_seconds, fast.cuts[0].at_seconds, 1e-9);
    for (a, b) in slow.segments.iter().zip(&fast.segments) {
        assert_near(a.start_seconds, b.start_seconds, 0.1);
        assert_near(a.motion, b.motion, 0.5);
        assert_near(a.sharpness, b.sharpness, 0.02);
        assert_near(a.brightness, b.brightness, 0.01);
    }
}

#[test]
fn noise_does_not_wake_a_still_shot_at_any_frame_rate() {
    for fps in [30.0, 240.0] {
        let report = Drawn::new(3.0, fps, |at| with_noise(view(PARKED, 1), at, 30.0)).report();
        assert_eq!(
            kinds(&report),
            [Kind::Still],
            "{fps} fps: {:?}",
            report.segments
        );
        assert_eq!(report.cuts, [], "{fps} fps");
    }
}

#[test]
fn a_hover_sped_up_eight_times_is_still_a_hover() {
    let sway = |at: f64| Camera {
        x: 0.002 * (at * 8.0 * 0.7).sin(),
        ..PARKED
    };
    let report = Drawn::new(8.0, 30.0, move |at| with_noise(view(sway(at), 1), at, 12.0)).report();
    assert_eq!(kinds(&report), [Kind::Still], "{:?}", report.segments);
}

#[test]
fn a_subject_crossing_a_parked_frame_is_not_dead_time() {
    let report = Drawn::new(6.0, 30.0, |at| {
        let mut pixels = view(PARKED, 1);
        let subject = view(pan(at, -25.0), 2);
        let left = (at * 0.25 * WIDTH as f64) as usize % WIDTH;
        for row in 30..150 {
            for column in left..(left + 90).min(WIDTH) {
                pixels[row * WIDTH + column] = subject[row * WIDTH + column];
            }
        }
        pixels
    })
    .report();
    assert_eq!(
        report.segments[0].kind,
        Kind::Moving,
        "{:?}",
        report.segments
    );
}

#[test]
fn a_stop_is_dead_time_only_when_it_lasts_long_enough() {
    // Flies, stops from second 4 to second 7, flies on.
    let shot = |at: f64| view(pan(at.min(4.0) + (at - 7.0).max(0.0), 15.0), 1);
    let report = Drawn::new(12.0, 30.0, shot).report();
    assert_covers(&report);
    assert_eq!(kinds(&report), [Kind::Moving, Kind::Still, Kind::Moving]);
    assert_near(report.segments[1].start_seconds, 4.0, 0.5);
    assert_near(report.segments[1].end_seconds, 7.0, 0.5);

    let patient = Options {
        min_still_seconds: 5.0,
        ..Options::default()
    };
    let report = Drawn::new(12.0, 30.0, shot).analyze(&patient);
    assert_eq!(kinds(&report), [Kind::Moving]);
}

#[test]
fn a_hard_cut_is_found_on_its_frame_and_splits_the_segments() {
    for (cut_frame, fps) in [(8, 25.0), (97, 60.0), (115, 30.0)] {
        let cut = cut_frame as f64 / fps;
        let report = Drawn::new(120.0 / fps, fps, move |at| {
            let place = if at < cut - 1e-6 { 1 } else { 2 };
            view(pan(at, 20.0), place)
        })
        .report();
        assert_covers(&report);
        assert_eq!(report.cuts.len(), 1, "{:?}", report.cuts);
        assert_near(report.cuts[0].at_seconds, cut, 0.001);
        assert!((0.5..=1.0).contains(&report.cuts[0].confidence));
        assert_eq!(report.segments.len(), 2, "{:?}", report.segments);
        assert_eq!(report.segments[1].start_seconds, report.cuts[0].at_seconds);
    }
}

#[test]
fn a_flash_is_not_a_cut_however_the_samples_fall_on_it() {
    // The last one leaves nothing of the shot to see.
    for (from, lasts, light) in [
        (2.0, 0.034, 170),
        (2.02, 0.1, 170),
        (2.3, 0.2, 170),
        (2.0, 0.1, 255),
    ] {
        let report = Drawn::new(3.5, 30.0, move |at| {
            let mut pixels = view(pan(at, 10.0), 1);
            if at >= from - 1e-6 && at < from + lasts - 1e-6 {
                for pixel in &mut pixels {
                    *pixel = pixel.map(|v| v.saturating_add(light));
                }
            }
            pixels
        })
        .report();
        assert_eq!(
            report.cuts,
            [],
            "a flash of {light} for {lasts} s at {from}"
        );
    }
}

#[test]
fn the_sun_coming_out_is_not_a_cut() {
    let report = Drawn::new(4.0, 30.0, |at| {
        let mut pixels = view(pan(at, 10.0), 1);
        if at >= 2.1 {
            for pixel in &mut pixels {
                *pixel = pixel.map(|v| v.saturating_add(v / 2).saturating_add(25));
            }
        }
        pixels
    })
    .report();
    assert_eq!(report.cuts, []);
    assert_eq!(kinds(&report), [Kind::Moving]);
}

#[test]
fn black_footage_is_dark_and_never_shortlisted() {
    let report = Drawn::new(12.0, 30.0, |at| {
        if at < 4.0 {
            with_noise(vec![[4; 3]; WIDTH * HEIGHT], at, 3.0)
        } else {
            view(pan(at, 15.0), 1)
        }
    })
    .report();
    assert_covers(&report);
    assert_eq!(kinds(&report), [Kind::Dark, Kind::Moving]);
    assert!(report.segments[0].brightness < 0.05);
    assert_near(report.segments[1].start_seconds, 4.0, 0.001);
    assert!(report.best.iter().all(|w| w.start_seconds >= 4.0));
    assert_eq!(report.best.len(), 1);
}

#[test]
fn the_shortlist_fits_in_moving_footage_and_puts_steady_flying_before_shaking() {
    // Shakes for 10 seconds, stops for 5, then glides for 15.
    let shot = |at: f64| {
        let x = if at < 10.0 {
            0.05 * (at * 9.0).sin()
        } else {
            0.05 * 90f64.sin() + (at - 15.0).max(0.0) * 0.2
        };
        view(Camera { x, ..PARKED }, 1)
    };
    let options = Options {
        clip_seconds: 4.0,
        count: 4,
        ..Options::default()
    };
    let report = Drawn::new(30.0, 30.0, shot).analyze(&options);
    assert_eq!(report.best.len(), 4, "{:?}", report.best);
    for window in &report.best {
        assert_near(window.end_seconds - window.start_seconds, 4.0, 1e-6);
        let inside = report.segments.iter().any(|s| {
            s.kind == Kind::Moving
                && s.start_seconds <= window.start_seconds
                && window.end_seconds <= s.end_seconds
        });
        assert!(inside, "{window:?} in {:?}", report.segments);
    }
    for (index, a) in report.best.iter().enumerate() {
        for b in &report.best[index + 1..] {
            assert!(a.score >= b.score);
            assert!(a.end_seconds <= b.start_seconds || b.end_seconds <= a.start_seconds);
        }
    }
    for glide in &report.best[..3] {
        assert!(glide.start_seconds >= 14.0, "{:?}", report.best);
    }
}

#[test]
fn footage_too_short_to_compare_two_pictures_is_one_segment() {
    let report = Drawn::new(1.0 / 30.0, 30.0, |_| view(PARKED, 1)).report();
    assert_covers(&report);
    assert_eq!(report.segments.len(), 1);
    assert_eq!(report.cuts, []);
    assert_eq!(report.best, []);
}

/// A file that lasts longer than its pictures: they start at `first` (an MPEG-TS clock that does not start at 0) and
/// stop at the drawing's own end, while the sound runs on to `duration`. The engine shows the nearest picture, frozen.
struct Pictureless {
    drawn: Drawn,
    first: f64,
    duration: f64,
}

impl Footage for Pictureless {
    fn duration_seconds(&self) -> f64 {
        self.duration
    }

    fn fps(&self) -> f64 {
        self.drawn.fps
    }

    fn picture_from(&mut self, seconds: f64) -> Result<Option<Picture>, String> {
        self.drawn.picture_from(seconds.max(self.first))
    }

    fn next_picture(&mut self) -> Result<Option<Picture>, String> {
        self.drawn.next_picture()
    }
}

#[test]
fn time_without_pictures_of_its_own_is_dead_time_and_never_shortlisted() {
    for (first, last, duration) in [(0.0, 4.0, 10.0), (5.0, 12.0, 12.0), (3.0, 9.0, 14.0)] {
        let footage = Pictureless {
            drawn: Drawn::new(last, 30.0, |at| view(pan(at, 20.0), 1)),
            first,
            duration,
        };
        let options = Options {
            clip_seconds: 2.0,
            ..Options::default()
        };
        let mut footage = footage;
        let report = analyze(&mut footage, &options, &mut |_| {}).expect("analyze");
        let what = format!("pictures from {first} to {last} in {duration} s");
        assert_covers(&report);
        assert!(!report.best.is_empty(), "{what}");
        for window in &report.best {
            assert!(window.start_seconds >= first - 1e-6, "{what}: {window:?}");
            assert!(window.end_seconds <= last + 1e-6, "{what}: {window:?}");
        }
        let still = |from: f64, to: f64| {
            report.segments.iter().any(|s| {
                s.kind == Kind::Still
                    && s.start_seconds <= from + 1e-6
                    && to - 1e-6 <= s.end_seconds
                    && s.motion == 0.0
            })
        };
        if first > 0.0 {
            assert!(still(0.0, first), "{what}: {:?}", report.segments);
        }
        if duration > last {
            assert!(still(last, duration), "{what}: {:?}", report.segments);
        }
        let moving = report.segments.iter().filter(|s| s.kind == Kind::Moving);
        assert_near(
            moving.map(|s| s.end_seconds - s.start_seconds).sum(),
            last - first,
            0.05,
        );
    }
}
