use super::*;

const RATE: u32 = 22_050;

struct Song {
    bpm: f64,
    end_bpm: f64,
    /// When the song jumps to another tempo, and to which.
    change: Option<(f64, f64)>,
    first: f64,
    seconds: f64,
    beats_per_bar: usize,
}

impl Song {
    fn steady(bpm: f64, first: f64, seconds: f64, beats_per_bar: usize) -> Self {
        Self {
            bpm,
            end_bpm: bpm,
            change: None,
            first,
            seconds,
            beats_per_bar,
        }
    }

    fn beats(&self) -> Vec<f64> {
        let next = |time: &f64| {
            let bpm = match self.change {
                Some((at, bpm)) if *time >= at => bpm,
                _ => self.bpm + (self.end_bpm - self.bpm) * time / self.seconds,
            };
            Some(time + 60.0 / bpm)
        };
        std::iter::successors(Some(self.first), next)
            .take_while(|&time| time < self.seconds)
            .collect()
    }

    fn bars(&self) -> Vec<f64> {
        self.beats()
            .into_iter()
            .step_by(self.beats_per_bar)
            .collect()
    }

    /// A kick on every beat, the loudest on beat `loudest` of each bar, and a hat between beats.
    fn samples(&self, loudest: usize) -> Vec<f32> {
        let mut samples = vec![0.0; (self.seconds * f64::from(RATE)) as usize];
        let mut hit = |time: f64, hz: f64, level: f64| {
            let start = (time * f64::from(RATE)).round() as usize;
            for (i, sample) in samples.iter_mut().skip(start).take(1_764).enumerate() {
                let t = i as f64 / f64::from(RATE);
                *sample += (level * (-t / 0.02).exp() * (TAU * hz * t).sin()) as f32;
            }
        };
        for (n, time) in self.beats().into_iter().enumerate() {
            let kick = if n % self.beats_per_bar == loudest {
                0.9
            } else {
                0.5
            };
            hit(time, 70.0, kick);
            hit(time + 30.0 / self.bpm, 5_000.0, 0.15);
        }
        samples
    }

    fn fit(&self, heard: &BeatTimes, known: &KnownSong) -> Option<SongBeats> {
        fit(&self.samples(0), RATE, heard, known)
    }
}

/// As the model answers, in steps of 20 ms.
fn stepped(times: impl IntoIterator<Item = f64>) -> Vec<f64> {
    times
        .into_iter()
        .map(|time| (time / MODEL_STEP_SECONDS).round() * MODEL_STEP_SECONDS)
        .collect()
}

fn heard(song: &Song) -> BeatTimes {
    BeatTimes {
        beats: stepped(song.beats()),
        downbeats: stepped(song.bars()),
    }
}

#[test]
fn the_last_bar_of_a_steady_song_is_still_on_the_beat() {
    for song in [
        Song::steady(128.0, 0.37, 60.0, 4),
        Song::steady(97.5, 1.2, 45.0, 4),
        Song::steady(140.0, 0.1, 150.0, 4),
        Song::steady(174.0, 0.25, 60.0, 3),
    ] {
        let found = song
            .fit(&heard(&song), &KnownSong::default())
            .expect("beats");
        assert!((found.bpm - song.bpm).abs() < 0.02, "{found:?}");
        assert!(found.steady && found.downbeat_confidence > 0.9, "{found:?}");
        // The song starts on its first bar, so nothing comes before it.
        assert_eq!(found.bars.len(), song.bars().len(), "{found:?}");
        for (bar, truth) in found.bars.iter().zip(song.bars()) {
            assert!((bar - truth).abs() < 0.02, "{bar} for {truth}");
        }
    }
}

#[test]
fn missed_added_and_wrong_beats_do_not_move_the_grid() {
    // A waltz with its loudest kick on the second beat, which must not pull the bar there.
    let song = Song::steady(150.0, 0.213, 60.0, 3);
    let mut heard = heard(&song);
    heard.beats.remove(40);
    heard.beats.push(30.1);
    heard.beats.sort_by(f64::total_cmp);
    heard.downbeats.push(song.beats()[5]);
    heard.downbeats.sort_by(f64::total_cmp);
    let found = fit(&song.samples(1), RATE, &heard, &KnownSong::default()).expect("beats");
    assert!((found.bpm - 150.0).abs() < 0.02, "{found:?}");
    assert_eq!(found.beats_per_bar, 3);
    assert!(
        (found.first_downbeat_seconds - 0.213).abs() < 0.01,
        "{found:?}"
    );
    assert!(found.steady && found.downbeat_confidence > 0.9, "{found:?}");
}

#[test]
fn a_song_that_speeds_up_keeps_the_beats_heard_unless_it_is_described() {
    let song = Song {
        end_bpm: 132.0,
        ..Song::steady(120.0, 0.2, 60.0, 4)
    };
    let heard = heard(&song);
    let found = song.fit(&heard, &KnownSong::default()).expect("beats");
    assert!(!found.steady, "{found:?}");
    assert_eq!(
        (&found.beats, &found.bars),
        (&heard.beats, &heard.downbeats)
    );

    let known = KnownSong {
        bpm: Some(126.0),
        ..KnownSong::default()
    };
    let found = song.fit(&heard, &known).expect("beats");
    for pair in found.beats.windows(2) {
        assert!((pair[1] - pair[0] - found.beat_seconds).abs() < 1e-9);
    }
}

#[test]
fn a_song_that_changes_tempo_keeps_the_beats_heard() {
    // Two songs one after the other, and a long one that changes after the minutes the grid is fitted on.
    for (bpm, at, then, seconds) in [(120.0, 90.0, 90.0, 180.0), (120.0, 610.0, 126.0, 700.0)] {
        let song = Song {
            change: Some((at, then)),
            ..Song::steady(bpm, 0.25, seconds, 4)
        };
        let heard = heard(&song);
        let found = song.fit(&heard, &KnownSong::default()).expect("beats");
        let drift = found.drift_seconds;
        assert!(!found.steady, "{bpm} then {then} at {at} s: {drift} s off");
        assert_eq!(
            (&found.beats, &found.bars),
            (&heard.beats, &heard.downbeats)
        );
    }
}

#[test]
fn what_is_known_of_the_song_wins() {
    let song = Song::steady(150.0, 0.2, 60.0, 4);
    let heard = heard(&song);
    let half = KnownSong {
        bpm: Some(75.0),
        ..KnownSong::default()
    };
    let found = song.fit(&heard, &half).expect("beats");
    assert!((found.bpm - 75.0).abs() < 0.01, "{found:?}");
    assert!(found.steady, "{found:?}");
    let on_the_beat = |time: &f64| {
        let beats = (time - 0.2) / 0.4;
        (beats - beats.round()).abs() * 0.4 < 0.01
    };
    assert!(found.beats.iter().all(on_the_beat), "{found:?}");

    let third_beat = KnownSong {
        first_downbeat: Some(0.2 + 6.0 * 0.4),
        ..KnownSong::default()
    };
    let found = song.fit(&heard, &third_beat).expect("beats");
    assert!(
        (found.first_downbeat_seconds - 1.0).abs() < 0.01,
        "{found:?}"
    );
    assert_eq!(found.downbeat_confidence, 1.0);
}

#[test]
fn a_sound_without_beats_has_none() {
    let silence = vec![0.0; 10 * RATE as usize];
    let none = KnownSong::default();
    assert_eq!(fit(&silence, RATE, &BeatTimes::default(), &none), None);
    assert_eq!(fit(&[], RATE, &BeatTimes::default(), &none), None);
    let one_time = BeatTimes {
        beats: vec![1.0; 5],
        downbeats: vec![1.0],
    };
    assert_eq!(fit(&silence, RATE, &one_time, &none), None);
}

#[test]
fn beat_strengths_distinguish_accented_beats_quiet_breaks_and_long_songs() {
    let song = Song::steady(120.0, 0.25, 30.0, 4);
    let found = song
        .fit(&heard(&song), &KnownSong::default())
        .expect("beats");
    assert_eq!(found.strengths.len(), found.beats.len());
    assert!(
        found
            .strengths
            .iter()
            .all(|s| s.is_finite() && (0.0..=1.0).contains(s))
    );
    let max_s = found.strengths.iter().copied().fold(0.0_f32, f32::max);
    assert!((max_s - 1.0).abs() < 1e-5, "max strength must be 1.0");

    // In Song::samples(0), beat 0 of every bar has kick 0.9 while beats 1..3 have 0.5.
    let mut accented = Vec::new();
    let mut regular = Vec::new();
    for (idx, &s) in found.strengths.iter().enumerate() {
        if idx % 4 == 0 {
            accented.push(s);
        } else {
            regular.push(s);
        }
    }
    let min_accented = accented.iter().copied().fold(f32::INFINITY, f32::min);
    let max_regular = regular.iter().copied().fold(0.0_f32, f32::max);
    assert!(
        min_accented > 0.7 && max_regular < 0.65,
        "accented ({min_accented}) must clearly separate from regular ({max_regular})"
    );

    // Silence out a middle breakdown (10s..18s): those beats must drop near 0 while others stay high.
    let mut with_break = song.samples(0);
    for sample in &mut with_break[10 * RATE as usize..18 * RATE as usize] {
        *sample = 0.0;
    }
    let broken = fit(&with_break, RATE, &heard(&song), &KnownSong::default()).expect("beats");
    assert_eq!(broken.strengths.len(), broken.beats.len());
    let break_strengths: Vec<f32> = broken
        .beats
        .iter()
        .zip(&broken.strengths)
        .filter(|(t, _)| **t >= 11.0 && **t <= 17.0)
        .map(|(_, &s)| s)
        .collect();
    assert!(!break_strengths.is_empty());
    assert!(
        break_strengths.iter().all(|&s| s < 0.05),
        "silent breakdown beats must be near 0, got {break_strengths:?}"
    );

    // A song longer than FITTED_SECONDS (600 s) still reports strengths for beats past 600 s.
    let long_song = Song::steady(120.0, 0.25, 620.0, 4);
    let long_found = long_song
        .fit(&heard(&long_song), &KnownSong::default())
        .expect("long beats");
    assert_eq!(long_found.strengths.len(), long_found.beats.len());
    let late_accented: Vec<f32> = long_found
        .beats
        .iter()
        .zip(&long_found.strengths)
        .enumerate()
        .filter(|(i, (t, _))| **t > 605.0 && i % 4 == 0)
        .map(|(_, (_, &s))| s)
        .collect();
    assert!(!late_accented.is_empty());
    assert!(
        late_accented.iter().all(|&s| s > 0.7),
        "late accented beats past 600s must keep strong scores, got {late_accented:?}"
    );
}
