//! The mixer's routing graph, the part of a project that says where each root track's sound goes.
//!
//! Every root track and every submix bus is a strip. A strip sums its input (a track's clips, a bus's
//! incoming outputs and sends), feeds its pre-fader sends, applies its fader and pan (static values, or
//! the automation lanes when they have keyframes), feeds its post-fader sends, and adds the result to its
//! output: another bus or the master. Signal only flows forward, so the strips of an [`AudioPlan`] come
//! in an order where every output and send points later in the list; the mixer then runs them once each,
//! in that order. The slot between a strip's input sum and its pre-fader sends is where effect inserts
//! (and their latency compensation) belong.
//!
//! Muting a strip silences everything it sends, pre-fader sends included. Solo belongs to tracks: when a
//! track is soloed, the tracks that are not are muted; buses are never muted by solo.
//!
//! Pan is a balance law with unity at centre: `L = min(1, √2·cos θ)`, `R = min(1, √2·sin θ)`, with
//! `θ = (pan + 1)·π/4`. A centred strip passes its signal unchanged; a mono-mapped clip sits in both
//! channels at unity and pans like any stereo pair.
//!
//! [`AudioPlan`]: crate::audio::AudioPlan

use crate::audio_dsp::ChannelStripDsp;
use crate::keyframes::{UnifiedKeyframe, interpolate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// The fader's travel in dB, for strips and their automation lanes.
pub const FADER_MIN_DB: f64 = -60.0;
pub const FADER_MAX_DB: f64 = 12.0;
/// A send's level travel in dB.
pub const SEND_MIN_DB: f64 = -60.0;
pub const SEND_MAX_DB: f64 = 6.0;

#[derive(Clone, Debug, PartialEq)]
pub struct AudioSend {
    pub bus_id: String,
    pub level_db: f64,
    pub pre_fader: bool,
}

/// Fader and pan automation of a strip, in project frames on the root timeline. Volume keyframes are in
/// dB, pan keyframes in -1 (left) to 1 (right). A lane with keyframes overrides the static value.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Automation {
    pub volume: Vec<UnifiedKeyframe>,
    pub pan: Vec<UnifiedKeyframe>,
}

impl Automation {
    pub fn is_empty(&self) -> bool {
        self.volume.is_empty() && self.pan.is_empty()
    }

    pub fn lane(&self, lane: AutomationLane) -> &Vec<UnifiedKeyframe> {
        match lane {
            AutomationLane::Volume => &self.volume,
            AutomationLane::Pan => &self.pan,
        }
    }

    pub fn lane_mut(&mut self, lane: AutomationLane) -> &mut Vec<UnifiedKeyframe> {
        match lane {
            AutomationLane::Volume => &mut self.volume,
            AutomationLane::Pan => &mut self.pan,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomationLane {
    Volume,
    Pan,
}

impl AutomationLane {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "volume" => Some(Self::Volume),
            "pan" => Some(Self::Pan),
            _ => None,
        }
    }

    pub fn range(self) -> (f64, f64) {
        match self {
            Self::Volume => (FADER_MIN_DB, FADER_MAX_DB),
            Self::Pan => (-1.0, 1.0),
        }
    }

    /// How far a recorded point may sit from the line through its kept neighbours and still be dropped:
    /// 0.1 dB of level or 0.5 % of pan travel, below what a listener can tell apart.
    pub fn thinning_tolerance(self) -> f64 {
        match self {
            Self::Volume => 0.1,
            Self::Pan => 0.005,
        }
    }
}

/// Supported external/out-of-process audio plugin insert formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioPluginFormat {
    Clap,
    Vst3,
    AudioUnit,
    BuiltinTest,
}

mod u32_map {
    use serde::de::{MapAccess, Visitor};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;
    use std::fmt;

    struct U32Key(u32);

    impl<'de> Deserialize<'de> for U32Key {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct KeyVisitor;

            impl Visitor<'_> for KeyVisitor {
                type Value = U32Key;

                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a u32 integer or decimal u32 string")
                }

                fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                    u32::try_from(value)
                        .map(U32Key)
                        .map_err(|_| E::custom(format!("parameter id `{value}` out of u32 range")))
                }

                fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                    u32::try_from(value)
                        .map(U32Key)
                        .map_err(|_| E::custom(format!("parameter id `{value}` out of u32 range")))
                }

                fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                    value
                        .parse::<u32>()
                        .map(U32Key)
                        .map_err(|_| E::custom(format!("invalid u32 parameter id `{value}`")))
                }
            }

            deserializer.deserialize_any(KeyVisitor)
        }
    }

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<u32, f64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        map.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<u32, f64>, D::Error> {
        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = BTreeMap<u32, f64>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of u32 parameter ids to f64 values")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some((U32Key(key), val)) = access.next_entry::<U32Key, f64>()? {
                    out.insert(key, val);
                }
                Ok(out)
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

/// One out-of-process third-party (or built-in test) audio plugin insert slot on a track or submix
/// bus strip. Parameters map plugin parameter IDs to normalized/plain scalar values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioPluginSlot {
    pub id: String,
    pub plugin_id: String,
    pub name: String,
    pub format: AudioPluginFormat,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub bypassed: bool,
    #[serde(default)]
    pub reported_latency_samples: u32,
    #[serde(default, with = "u32_map")]
    pub parameters: BTreeMap<u32, f64>,
}

impl AudioPluginSlot {
    /// Drops non-finite parameter entries and bounds reported latency to a sane maximum.
    pub fn sanitize(&mut self) {
        self.parameters.retain(|_, v| v.is_finite());
        self.reported_latency_samples = self.reported_latency_samples.min(96_000);
    }
}

/// Where a strip's sound goes: its pan, its output (a bus id, `None` for the master), its sends, its
/// automation lanes, its channel-strip DSP rack, and its out-of-process audio plugin inserts.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Routing {
    pub pan: f64,
    pub output: Option<String>,
    pub sends: Vec<AudioSend>,
    pub automation: Automation,
    pub dsp: ChannelStripDsp,
    pub plugins: Vec<AudioPluginSlot>,
}

impl Routing {
    pub fn is_default(&self) -> bool {
        self.pan == 0.0
            && self.output.is_none()
            && self.sends.is_empty()
            && self.automation.is_empty()
            && self.dsp.is_default()
            && self.plugins.is_empty()
    }
}

/// A submix bus of the root timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioBus {
    pub id: String,
    pub name: String,
    pub volume: f64,
    pub muted: bool,
    pub routing: Routing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripKind {
    Track,
    Bus,
}

/// A send of a strip in an [`crate::audio::AudioPlan`]: the strip it feeds (always later in the list),
/// its linear gain, and whether it taps the signal before the fader.
#[derive(Clone, Debug, PartialEq)]
pub struct MixSend {
    pub target: usize,
    pub gain: f64,
    pub pre_fader: bool,
}

/// One strip of an [`crate::audio::AudioPlan`]. `output` is the index of the bus it feeds (always later
/// in the list), `None` for the master. `muted` already folds in solo.
#[derive(Clone, Debug, PartialEq)]
pub struct MixStrip {
    pub id: String,
    pub kind: StripKind,
    pub volume_db: f64,
    pub pan: f64,
    pub muted: bool,
    pub output: Option<usize>,
    pub sends: Vec<MixSend>,
    pub volume_lane: Vec<UnifiedKeyframe>,
    pub pan_lane: Vec<UnifiedKeyframe>,
    pub dsp: ChannelStripDsp,
    /// Optional strip index supplying the external sidechain key for this strip's compressor.
    pub sidechain_source: Option<usize>,
    /// Ordered out-of-process audio plugin inserts (CLAP, AU, VST3, or built-in test).
    pub plugins: Vec<AudioPluginSlot>,
}

/// A root track as the router sees it.
pub struct TrackStrip<'a> {
    pub id: &'a str,
    pub volume: f64,
    pub muted: bool,
    pub routing: &'a Routing,
}

fn edges(routing: &Routing) -> impl Iterator<Item = &str> {
    routing
        .output
        .as_deref()
        .into_iter()
        .chain(routing.sends.iter().map(|s| s.bus_id.as_str()))
}

/// The plan's strips: the tracks in the order given, then the buses ordered so that every output and send
/// points to a later strip. Routing that cannot be honoured (an unknown bus, or a loop a hand-edited file
/// carries; commands refuse both) falls back to the master for an output and is dropped for a send, with
/// a warning.
pub fn route(
    tracks: &[TrackStrip<'_>],
    buses: &[AudioBus],
    warnings: &mut Vec<String>,
) -> Vec<MixStrip> {
    let bus_index: HashMap<&str, usize> = buses
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id.as_str(), i))
        .collect();
    let mut incoming = vec![0usize; buses.len()];
    for bus in buses {
        for target in edges(&bus.routing) {
            if let Some(&t) = bus_index.get(target)
                && target != bus.id
            {
                incoming[t] += 1;
            }
        }
    }
    let mut order: Vec<usize> = Vec::with_capacity(buses.len());
    let mut ready: Vec<usize> = (0..buses.len()).filter(|&i| incoming[i] == 0).collect();
    ready.reverse();
    while let Some(i) = ready.pop() {
        order.push(i);
        for target in edges(&buses[i].routing) {
            if let Some(&t) = bus_index.get(target)
                && t != i
            {
                incoming[t] -= 1;
                if incoming[t] == 0 {
                    ready.push(t);
                }
            }
        }
    }
    if order.len() < buses.len() {
        let looped: Vec<usize> = (0..buses.len()).filter(|i| !order.contains(i)).collect();
        warnings.push(format!(
            "the buses {} feed each other in a loop; the loop's routing goes to the master",
            looped
                .iter()
                .map(|&i| format!("`{}`", buses[i].id))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        order.extend(looped);
    }

    let mut strip_of: HashMap<&str, usize> = HashMap::new();
    for (pos, &bus) in order.iter().enumerate() {
        strip_of.insert(buses[bus].id.as_str(), tracks.len() + pos);
    }
    let mut all_strip_of: HashMap<&str, usize> = HashMap::with_capacity(tracks.len() + buses.len());
    for (i, track) in tracks.iter().enumerate() {
        all_strip_of.insert(track.id, i);
    }
    for (pos, &bus) in order.iter().enumerate() {
        all_strip_of.insert(buses[bus].id.as_str(), tracks.len() + pos);
    }
    let resolve_sidechain = |own: usize, routing: &Routing| -> Option<usize> {
        let target = routing.dsp.compressor.sidechain_strip_id.as_deref()?;
        let &idx = all_strip_of.get(target)?;
        (idx != own).then_some(idx)
    };
    let mut strips = Vec::with_capacity(tracks.len() + buses.len());
    let resolve = |own: usize, own_id: &str, routing: &Routing, warnings: &mut Vec<String>| {
        let forward = |target: &str| strip_of.get(target).copied().filter(|&t| t > own);
        let output = match routing.output.as_deref() {
            None => None,
            Some(target) => {
                let resolved = forward(target);
                if resolved.is_none() {
                    warnings.push(format!(
                        "`{own_id}` outputs to `{target}`, which it cannot reach; it goes to the master"
                    ));
                }
                resolved
            }
        };
        let mut sends = Vec::with_capacity(routing.sends.len());
        for send in &routing.sends {
            match forward(&send.bus_id) {
                Some(target) => sends.push(MixSend {
                    target,
                    gain: crate::audio::db_to_gain(send.level_db),
                    pre_fader: send.pre_fader,
                }),
                None => warnings.push(format!(
                    "`{own_id}` sends to `{}`, which it cannot reach; the send is dropped",
                    send.bus_id
                )),
            }
        }
        (output, sends)
    };
    for (i, track) in tracks.iter().enumerate() {
        let (output, sends) = resolve(i, track.id, track.routing, warnings);
        let sidechain_source = resolve_sidechain(i, track.routing);
        strips.push(MixStrip {
            id: track.id.to_owned(),
            kind: StripKind::Track,
            volume_db: track.volume,
            pan: track.routing.pan,
            muted: track.muted,
            output,
            sends,
            volume_lane: track.routing.automation.volume.clone(),
            pan_lane: track.routing.automation.pan.clone(),
            dsp: track.routing.dsp.clone(),
            sidechain_source,
            plugins: track.routing.plugins.clone(),
        });
    }
    for (pos, &b) in order.iter().enumerate() {
        let bus = &buses[b];
        let own = tracks.len() + pos;
        let (output, sends) = resolve(own, &bus.id, &bus.routing, warnings);
        let sidechain_source = resolve_sidechain(own, &bus.routing);
        strips.push(MixStrip {
            id: bus.id.clone(),
            kind: StripKind::Bus,
            volume_db: bus.volume,
            pan: bus.routing.pan,
            muted: bus.muted,
            output,
            sends,
            volume_lane: bus.routing.automation.volume.clone(),
            pan_lane: bus.routing.automation.pan.clone(),
            dsp: bus.routing.dsp.clone(),
            sidechain_source,
            plugins: bus.routing.plugins.clone(),
        });
    }
    strips
}

/// Whether routing the bus `from` into the bus `to` (as its output or a send) would close a loop: true
/// when `to` is `from` or already reaches `from` through outputs and sends.
pub fn would_loop(buses: &[AudioBus], from: &str, to: &str) -> bool {
    if from == to {
        return true;
    }
    let mut stack = vec![to];
    let mut seen: Vec<&str> = Vec::new();
    while let Some(at) = stack.pop() {
        if at == from {
            return true;
        }
        if seen.contains(&at) {
            continue;
        }
        seen.push(at);
        if let Some(bus) = buses.iter().find(|b| b.id == at) {
            stack.extend(edges(&bus.routing));
        }
    }
    false
}

/// The balance law in the module docs: (left gain, right gain) for a pan in -1..1.
pub fn pan_gains(pan: f64) -> (f64, f64) {
    let theta = (pan.clamp(-1.0, 1.0) + 1.0) * std::f64::consts::FRAC_PI_4;
    let k = std::f64::consts::SQRT_2;
    ((k * theta.cos()).min(1.0), (k * theta.sin()).min(1.0))
}

/// Evaluates a lane at successive frames in O(1) a sample while frames move forward, with exactly the
/// value [`interpolate`] gives on the whole lane (it calls it on the segment that holds the frame).
#[derive(Clone, Copy, Debug, Default)]
pub struct LaneCursor {
    at: usize,
}

impl LaneCursor {
    pub fn value(&mut self, lane: &[UnifiedKeyframe], frame: f64, base: f64) -> f64 {
        if lane.len() < 2 {
            return interpolate(lane, frame, base);
        }
        if self.at + 1 >= lane.len() || frame < lane[self.at].frame {
            self.at = 0;
        }
        while self.at + 2 < lane.len() && frame >= lane[self.at + 1].frame {
            self.at += 1;
        }
        interpolate(&lane[self.at..self.at + 2], frame, base)
    }
}

/// Keeps the fewest of `points` (frame, value) whose straight lines stay within `tolerance` of every
/// dropped point (Ramer-Douglas-Peucker on the value axis). The first and last points are always kept.
pub fn thin(points: &[(f64, f64)], tolerance: f64) -> Vec<(f64, f64)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (fa, va) = points[a];
        let (fb, vb) = points[b];
        let mut worst = (0.0, a);
        for (i, &(f, v)) in points.iter().enumerate().take(b).skip(a + 1) {
            let line = if fb > fa {
                va + (vb - va) * (f - fa) / (fb - fa)
            } else {
                va
            };
            let off = (v - line).abs();
            if off > worst.0 {
                worst = (off, i);
            }
        }
        if worst.0 > tolerance {
            keep[worst.1] = true;
            stack.push((a, worst.1));
            stack.push((worst.1, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

/// Writes a recorded pass into a lane the way a touch-mode fader does: the lane keeps its old values up
/// to `guard` frames before the first recorded point and from `guard` frames after the last, ramps to and
/// from the recorded values across the guards, and holds the thinned recorded points in between. An empty
/// lane takes `base` (the strip's static value) outside the pass. Points must be in frame order; values
/// are clamped to the lane's range.
pub fn record(
    lane: &mut Vec<UnifiedKeyframe>,
    kind: AutomationLane,
    points: &[(f64, f64)],
    base: f64,
    guard: f64,
) {
    let (Some(&(start, _)), Some(&(end, _))) = (points.first(), points.last()) else {
        return;
    };
    let (lo, hi) = kind.range();
    let before = (start - guard, interpolate(lane, start - guard, base));
    let after = (end + guard, interpolate(lane, end + guard, base));
    lane.retain(|k| k.frame < before.0 || k.frame > after.0);
    let clamped: Vec<(f64, f64)> = points.iter().map(|&(f, v)| (f, v.clamp(lo, hi))).collect();
    let mut fresh = Vec::with_capacity(clamped.len() + 2);
    if before.0 >= 0.0 {
        fresh.push((before.0, before.1.clamp(lo, hi)));
    }
    fresh.extend(thin(&clamped, kind.thinning_tolerance()));
    fresh.push((after.0, after.1.clamp(lo, hi)));
    lane.extend(
        fresh
            .into_iter()
            .map(|(f, v)| UnifiedKeyframe::scalar(f, v, crate::keyframes::Easing::Linear, None)),
    );
    lane.sort_by(|a, b| a.frame.total_cmp(&b.frame));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyframes::Easing;
    use proptest::prelude::*;

    fn bus(id: &str, output: Option<&str>, sends: &[&str]) -> AudioBus {
        AudioBus {
            id: id.into(),
            name: id.into(),
            volume: 0.0,
            muted: false,
            routing: Routing {
                output: output.map(Into::into),
                sends: sends
                    .iter()
                    .map(|s| AudioSend {
                        bus_id: (*s).into(),
                        level_db: 0.0,
                        pre_fader: false,
                    })
                    .collect(),
                ..Routing::default()
            },
        }
    }

    #[test]
    fn buses_are_ordered_after_everything_that_feeds_them() {
        let to_b = Routing {
            output: Some("b".into()),
            ..Routing::default()
        };
        let tracks = [TrackStrip {
            id: "t",
            volume: 0.0,
            muted: false,
            routing: &to_b,
        }];
        // Listed against the signal flow: c feeds nothing, b feeds a, a feeds c.
        let buses = [
            bus("c", None, &[]),
            bus("b", Some("a"), &[]),
            bus("a", Some("c"), &["c"]),
        ];
        let mut warnings = Vec::new();
        let strips = route(&tracks, &buses, &mut warnings);
        let ids: Vec<&str> = strips.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["t", "b", "a", "c"]);
        assert!(warnings.is_empty(), "{warnings:?}");
        for (i, s) in strips.iter().enumerate() {
            assert!(s.output.is_none_or(|o| o > i));
            assert!(s.sends.iter().all(|send| send.target > i));
        }
        assert_eq!(strips[0].output, Some(1));
        assert_eq!(strips[2].sends[0].target, 3);
    }

    #[test]
    fn a_loop_or_an_unknown_bus_falls_back_with_a_warning() {
        let buses = [bus("a", Some("b"), &[]), bus("b", Some("a"), &["ghost"])];
        let mut warnings = Vec::new();
        let strips = route(&[], &buses, &mut warnings);
        assert_eq!(strips.len(), 2);
        assert_eq!(strips[0].output, Some(1));
        assert_eq!(strips[1].output, None);
        assert!(strips[1].sends.is_empty());
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(would_loop(&buses[..1], "b", "a"));
        assert!(!would_loop(&[bus("a", None, &[])], "b", "a"));
        assert!(would_loop(&[], "a", "a"));
    }

    #[test]
    fn centre_pan_is_unity_and_the_ends_are_one_sided() {
        assert_eq!(pan_gains(0.0), (1.0, 1.0));
        let (l, r) = pan_gains(-1.0);
        assert!((l - 1.0).abs() < 1e-12 && r.abs() < 1e-12);
        let (l, r) = pan_gains(1.0);
        assert!(l.abs() < 1e-12 && (r - 1.0).abs() < 1e-12);
        let (l, r) = pan_gains(0.5);
        assert_eq!(r, 1.0);
        assert!(
            (l - std::f64::consts::SQRT_2 * (3.0 * std::f64::consts::FRAC_PI_8).cos()).abs()
                < 1e-12
        );
    }

    #[test]
    fn thinning_keeps_corners_and_drops_points_on_a_line() {
        let line: Vec<(f64, f64)> = (0..50).map(|i| (i as f64, i as f64 * 0.5)).collect();
        assert_eq!(thin(&line, 0.01), vec![(0.0, 0.0), (49.0, 24.5)]);
        let mut vee = line.clone();
        vee.extend((50..100).map(|i| (i as f64, 24.5 - (i - 49) as f64 * 0.5)));
        let kept = thin(&vee, 0.01);
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[1], (49.0, 24.5));
    }

    #[test]
    fn a_recorded_pass_replaces_its_range_and_returns_to_the_lane_around_it() {
        let mut lane = vec![
            UnifiedKeyframe::scalar(0.0, -10.0, Easing::Linear, None),
            UnifiedKeyframe::scalar(100.0, -10.0, Easing::Linear, None),
        ];
        let pass: Vec<(f64, f64)> = (30..=60).map(|f| (f as f64, -3.0)).collect();
        record(&mut lane, AutomationLane::Volume, &pass, 0.0, 2.0);
        let frames: Vec<f64> = lane.iter().map(|k| k.frame).collect();
        assert_eq!(frames, [0.0, 28.0, 30.0, 60.0, 62.0, 100.0]);
        assert_eq!(interpolate(&lane, 10.0, 0.0), -10.0);
        assert_eq!(interpolate(&lane, 45.0, 0.0), -3.0);
        assert_eq!(interpolate(&lane, 80.0, 0.0), -10.0);

        let mut empty = Vec::new();
        record(
            &mut empty,
            AutomationLane::Pan,
            &[(5.0, 3.0), (9.0, -0.5)],
            0.25,
            1.0,
        );
        assert_eq!(interpolate(&empty, 0.0, 0.0), 0.25);
        assert_eq!(
            interpolate(&empty, 5.0, 0.0),
            1.0,
            "clamped to the pan range"
        );
        assert_eq!(interpolate(&empty, 20.0, 0.0), 0.25);
    }

    proptest! {
        #[test]
        fn the_cursor_agrees_with_the_whole_lane(
            mut frames in proptest::collection::vec(0.0f64..500.0, 0..12),
            values in proptest::collection::vec(-60.0f64..12.0, 12),
            probes in proptest::collection::vec(-20.0f64..520.0, 1..200),
            sorted_probes in any::<bool>(),
        ) {
            frames.sort_by(f64::total_cmp);
            let lane: Vec<UnifiedKeyframe> = frames
                .iter()
                .zip(&values)
                .map(|(&f, &v)| UnifiedKeyframe::scalar(f, v, Easing::Linear, None))
                .collect();
            let mut probes = probes;
            if sorted_probes {
                probes.sort_by(f64::total_cmp);
            }
            let mut cursor = LaneCursor::default();
            for p in probes {
                prop_assert_eq!(cursor.value(&lane, p, -7.0), interpolate(&lane, p, -7.0));
            }
        }
    }
}
