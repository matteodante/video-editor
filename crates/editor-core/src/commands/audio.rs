//! Mixer commands: submix buses, strip faders and pans, sends, automation lanes, and the mapping of a
//! multichannel clip's channels onto tracks. Buses and strips belong to the root timeline (see
//! [`crate::audio::mixer`]); a strip id names a root track or a bus, which share one namespace.

use super::{
    ChangeKind, Command, InverseOp, SessionDelta, SessionError, keyframes::parse_easing,
    timeline::has_item_id, timeline_mut,
};
use crate::audio::mixer::{
    AudioBus, AudioSend, AutomationLane, FADER_MAX_DB, FADER_MIN_DB, Routing, SEND_MAX_DB,
    SEND_MIN_DB, record, would_loop,
};
use crate::audio_dsp::normalize_dsp_order;
use crate::keyframes::{ItemKeyframes, KeyframeLane, UnifiedKeyframe};
use crate::project::types::{AudioItem, Track};
use crate::project::{Content, Project, Timeline};
use editor_types::property::PropertyId;
use serde::{Deserialize, Deserializer, Serialize};

/// The most source channels a clip may name (0-based indices stay below this).
pub const MAX_SOURCE_CHANNELS: u16 = 64;

/// A keyframe of an automation lane as commands carry it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationPoint {
    pub frame: f64,
    pub value: f64,
    #[serde(default = "linear")]
    pub easing: String,
}

fn linear() -> String {
    "linear".to_owned()
}

/// One track a multichannel clip's channels go to: one channel (mono) or two (a stereo pair), 0-based in
/// decoded order. No channels plays the source downmixed to stereo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelTarget {
    pub channels: Vec<u16>,
    pub track_id: String,
    #[serde(default)]
    pub new_item_id: Option<String>,
}

/// `null` and a missing key differ: `Some(None)` routes to the master, `None` leaves the output alone.
pub(crate) fn double_option<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

/// A root track's mixer state, as an inverse restores it.
#[derive(Clone, Debug)]
pub(crate) struct TrackMix {
    pub id: String,
    pub volume: f64,
    pub muted: bool,
    pub solo: bool,
    pub routing: Routing,
}

impl TrackMix {
    fn of(t: &Track) -> Self {
        Self {
            id: t.id.clone(),
            volume: t.volume,
            muted: t.muted,
            solo: t.solo,
            routing: t.routing.clone(),
        }
    }
}

fn invalid(reason: impl Into<String>) -> SessionError {
    SessionError::Invalid {
        reason: reason.into(),
    }
}

fn not_found(what: impl Into<String>) -> SessionError {
    SessionError::NotFound { what: what.into() }
}

fn finite(v: f64, what: &str) -> Result<f64, SessionError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(invalid(format!("{what} must be finite")))
    }
}

enum Strip {
    Track(usize),
    Bus(usize),
}

fn strip(tl: &Timeline, id: &str) -> Result<Strip, SessionError> {
    if let Some(i) = tl.tracks.iter().position(|t| t.id == id) {
        return Ok(Strip::Track(i));
    }
    tl.audio_buses
        .iter()
        .position(|b| b.id == id)
        .map(Strip::Bus)
        .ok_or_else(|| not_found(format!("mixer strip `{id}`")))
}

fn routing_mut<'a>(tl: &'a mut Timeline, s: &Strip) -> &'a mut Routing {
    match *s {
        Strip::Track(i) => &mut tl.tracks[i].routing,
        Strip::Bus(i) => &mut tl.audio_buses[i].routing,
    }
}

/// Refuses a route from `from` into the bus `to` that does not exist or would close a loop.
fn check_route(tl: &Timeline, from: &str, from_is_bus: bool, to: &str) -> Result<(), SessionError> {
    if !tl.audio_buses.iter().any(|b| b.id == to) {
        return Err(not_found(format!("audio bus `{to}`")));
    }
    if from_is_bus && would_loop(&tl.audio_buses, from, to) {
        return Err(invalid(format!(
            "routing `{from}` into `{to}` would feed the bus back into itself"
        )));
    }
    Ok(())
}

fn snapshot(tl: &Timeline, track_ids: &[&str], buses: bool) -> InverseOp {
    InverseOp::RestoreMixer {
        buses: buses.then(|| tl.audio_buses.clone()),
        tracks: tl
            .tracks
            .iter()
            .filter(|t| track_ids.contains(&t.id.as_str()))
            .map(TrackMix::of)
            .collect(),
    }
}

/// A snapshot of a strip before a command changes it: the track, or the whole bus list for a bus.
fn strip_snapshot(tl: &Timeline, s: &Strip) -> InverseOp {
    match *s {
        Strip::Track(i) => snapshot(tl, &[tl.tracks[i].id.as_str()], false),
        Strip::Bus(_) => snapshot(tl, &[], true),
    }
}

fn mixer_delta(delta: &mut SessionDelta, ids: &[&str]) {
    delta.changes.push(ChangeKind::Tracks);
    delta
        .affected_item_ids
        .extend(ids.iter().map(|s| (*s).to_owned()));
}

fn lane_keyframes(
    points: &[AutomationPoint],
    lane: AutomationLane,
) -> Result<Vec<UnifiedKeyframe>, SessionError> {
    let (lo, hi) = lane.range();
    let mut out: Vec<UnifiedKeyframe> = Vec::with_capacity(points.len());
    for p in points {
        let frame = finite(p.frame, "an automation frame")?;
        if frame < 0.0 {
            return Err(invalid("automation frames start at 0"));
        }
        let value = finite(p.value, "an automation value")?.clamp(lo, hi);
        // Lanes take straight segments and steps only: what the Touch recorder writes and the timeline
        // overlay draws (an eased segment would play a curve the overlay shows as a line).
        if !matches!(p.easing.as_str(), "linear" | "hold") {
            return Err(invalid(
                "automation keyframes take the linear or hold easing",
            ));
        }
        let k = UnifiedKeyframe::scalar(frame, value, parse_easing(&p.easing)?, None);
        match out.iter_mut().find(|o| o.frame == frame) {
            Some(same) => *same = k,
            None => out.push(k),
        }
    }
    out.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    Ok(out)
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::AddAudioBus {
            id,
            name,
            volume,
            output_bus_id,
        } => {
            let tl = &mut project.timeline;
            if id.is_empty() || strip(tl, id).is_ok() {
                return Err(invalid(format!(
                    "a mixer strip named `{id}` already exists"
                )));
            }
            if let Some(out) = output_bus_id {
                check_route(tl, id, true, out)?;
            }
            let inverse = snapshot(tl, &[], true);
            tl.audio_buses.push(AudioBus {
                id: id.clone(),
                name: name.clone().unwrap_or_else(|| id.clone()),
                volume: finite(volume.unwrap_or(0.0), "bus volume")?
                    .clamp(FADER_MIN_DB, FADER_MAX_DB),
                muted: false,
                routing: Routing {
                    output: output_bus_id.clone(),
                    ..Routing::default()
                },
            });
            mixer_delta(delta, &[id]);
            Ok(inverse)
        }
        Command::RemoveAudioBus { id } => {
            let tl = &mut project.timeline;
            let Strip::Bus(index) = strip(tl, id)? else {
                return Err(invalid(format!("`{id}` is a track, not a bus")));
            };
            let touched: Vec<String> = tl
                .tracks
                .iter()
                .filter(|t| {
                    t.routing.output.as_deref() == Some(id.as_str())
                        || t.routing.sends.iter().any(|s| s.bus_id == *id)
                        || t.routing.dsp.compressor.sidechain_strip_id.as_deref()
                            == Some(id.as_str())
                })
                .map(|t| t.id.clone())
                .collect();
            let touched_refs: Vec<&str> = touched.iter().map(String::as_str).collect();
            let inverse = snapshot(tl, &touched_refs, true);
            let removed = tl.audio_buses.remove(index);
            // What fed the bus now goes where the bus went, so removing a bus never silences a strip.
            let reroute = |r: &mut Routing| {
                if r.output.as_deref() == Some(id.as_str()) {
                    r.output = removed.routing.output.clone();
                }
                r.sends.retain(|s| s.bus_id != *id);
                if r.dsp.compressor.sidechain_strip_id.as_deref() == Some(id.as_str()) {
                    r.dsp.compressor.sidechain_strip_id = None;
                }
            };
            tl.tracks.iter_mut().for_each(|t| reroute(&mut t.routing));
            tl.audio_buses
                .iter_mut()
                .for_each(|b| reroute(&mut b.routing));
            let mut ids = touched_refs;
            ids.push(id);
            mixer_delta(delta, &ids);
            Ok(inverse)
        }
        Command::UpdateMixerStrip {
            strip_id,
            name,
            volume,
            pan,
            muted,
            solo,
            output_bus_id,
        } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let is_bus = matches!(s, Strip::Bus(_));
            if let Some(Some(out)) = output_bus_id {
                check_route(tl, strip_id, is_bus, out)?;
            }
            if solo.is_some() && is_bus {
                return Err(invalid(
                    "buses have no solo; solo the tracks that feed them",
                ));
            }
            if name.is_some() && !is_bus {
                return Err(invalid("rename tracks in the timeline, not the mixer"));
            }
            let inverse = strip_snapshot(tl, &s);
            let volume = volume
                .map(|v| finite(v, "strip volume").map(|v| v.clamp(FADER_MIN_DB, FADER_MAX_DB)))
                .transpose()?;
            let pan = pan
                .map(|p| finite(p, "strip pan").map(|p| p.clamp(-1.0, 1.0)))
                .transpose()?;
            match s {
                Strip::Track(i) => {
                    let t = &mut tl.tracks[i];
                    if let Some(v) = volume {
                        t.volume = v;
                    }
                    if let Some(m) = muted {
                        t.muted = *m;
                    }
                    if let Some(so) = solo {
                        t.solo = *so;
                    }
                }
                Strip::Bus(i) => {
                    let b = &mut tl.audio_buses[i];
                    if let Some(v) = volume {
                        b.volume = v;
                    }
                    if let Some(m) = muted {
                        b.muted = *m;
                    }
                    if let Some(n) = name {
                        b.name = n.clone();
                    }
                }
            }
            let r = routing_mut(tl, &s);
            if let Some(p) = pan {
                r.pan = p;
            }
            if let Some(out) = output_bus_id {
                r.output = out.clone();
            }
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::SetAudioSend {
            strip_id,
            bus_id,
            level_db,
            pre_fader,
        } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            check_route(tl, strip_id, matches!(s, Strip::Bus(_)), bus_id)?;
            let inverse = strip_snapshot(tl, &s);
            let level = level_db
                .map(|l| finite(l, "send level").map(|l| l.clamp(SEND_MIN_DB, SEND_MAX_DB)))
                .transpose()?;
            let r = routing_mut(tl, &s);
            match r.sends.iter_mut().find(|x| x.bus_id == *bus_id) {
                Some(send) => {
                    if let Some(l) = level {
                        send.level_db = l;
                    }
                    if let Some(p) = pre_fader {
                        send.pre_fader = *p;
                    }
                }
                None => r.sends.push(AudioSend {
                    bus_id: bus_id.clone(),
                    level_db: level.unwrap_or(0.0),
                    pre_fader: pre_fader.unwrap_or(false),
                }),
            }
            mixer_delta(delta, &[strip_id, bus_id]);
            Ok(inverse)
        }
        Command::RemoveAudioSend { strip_id, bus_id } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let r = routing_mut(tl, &s);
            let before = r.sends.len();
            r.sends.retain(|x| x.bus_id != *bus_id);
            if r.sends.len() == before {
                return Err(not_found(format!("a send from `{strip_id}` to `{bus_id}`")));
            }
            mixer_delta(delta, &[strip_id, bus_id]);
            Ok(inverse)
        }
        Command::SetAutomation {
            strip_id,
            lane,
            keyframes,
        } => {
            let kind = AutomationLane::parse(lane)
                .ok_or_else(|| invalid(format!("unknown automation lane `{lane}`")))?;
            let fresh = lane_keyframes(keyframes, kind)?;
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            *routing_mut(tl, &s).automation.lane_mut(kind) = fresh;
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::RecordAutomation {
            strip_id,
            lane,
            points,
            guard_frames,
        } => {
            let kind = AutomationLane::parse(lane)
                .ok_or_else(|| invalid(format!("unknown automation lane `{lane}`")))?;
            if points.is_empty() {
                return Err(invalid("a recorded pass needs at least one point"));
            }
            let mut pass = Vec::with_capacity(points.len());
            for &[frame, value] in points {
                let frame = finite(frame, "a recorded frame")?;
                let value = finite(value, "a recorded value")?;
                if frame < 0.0 || pass.last().is_some_and(|&(f, _): &(f64, f64)| frame < f) {
                    return Err(invalid("recorded frames start at 0 and never go back"));
                }
                pass.push((frame, value));
            }
            let guard = finite(guard_frames.unwrap_or(2.0), "guardFrames")?.max(0.0);
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let base = match (&s, kind) {
                (Strip::Track(i), AutomationLane::Volume) => tl.tracks[*i].volume,
                (Strip::Bus(i), AutomationLane::Volume) => tl.audio_buses[*i].volume,
                (_, AutomationLane::Pan) => routing_mut(tl, &s).pan,
            };
            record(
                routing_mut(tl, &s).automation.lane_mut(kind),
                kind,
                &pass,
                base,
                guard,
            );
            mixer_delta(delta, &[strip_id]);
            delta.affected_frame_ranges.push((
                pass[0].0.floor() as i64,
                pass[pass.len() - 1].0.ceil() as i64,
            ));
            Ok(inverse)
        }
        Command::MapClipChannels {
            composition_id,
            item_id,
            targets,
        } => map_clip_channels(project, composition_id.as_deref(), item_id, targets, delta),
        Command::SetStripDsp { strip_id, dsp } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            if let Some(sc_id) = dsp.compressor.sidechain_strip_id.as_deref()
                && !sc_id.trim().is_empty()
            {
                if sc_id == strip_id {
                    return Err(invalid(
                        "a strip cannot sidechain its compressor from itself",
                    ));
                }
                let _ = strip(tl, sc_id)?;
            }
            let inverse = strip_snapshot(tl, &s);
            let mut next = (**dsp).clone();
            next.sanitize();
            routing_mut(tl, &s).dsp = next;
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::UpdateStripDsp { strip_id, patch } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            if let Some(comp) = &patch.compressor
                && let Some(sc_id) = comp.sidechain_strip_id.as_deref()
                && !sc_id.trim().is_empty()
            {
                if sc_id == strip_id {
                    return Err(invalid(
                        "a strip cannot sidechain its compressor from itself",
                    ));
                }
                let _ = strip(tl, sc_id)?;
            }
            let inverse = strip_snapshot(tl, &s);
            routing_mut(tl, &s).dsp.apply_patch(patch);
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::BypassStripDsp {
            strip_id,
            bypass,
            processor,
        } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let dsp = &mut routing_mut(tl, &s).dsp;
            match processor {
                None => dsp.bypass = *bypass,
                Some(kind) => dsp.set_processor_enabled(*kind, !*bypass),
            }
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::ReorderStripDsp { strip_id, order } => {
            if order.is_empty() {
                return Err(invalid("DSP order must list at least one processor"));
            }
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            routing_mut(tl, &s).dsp.order = normalize_dsp_order(order);
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::NormalizeStripLoudness {
            strip_id,
            target_lufs,
            measured_lufs,
            true_peak_limit_dbtp,
            measured_true_peak_dbtp,
        } => {
            let target = finite(*target_lufs, "targetLufs")?;
            let measured = finite(*measured_lufs, "measuredLufs")?;
            let tp_limit = true_peak_limit_dbtp
                .map(|v| finite(v, "truePeakLimitDbtp"))
                .transpose()?;
            let measured_tp = measured_true_peak_dbtp
                .map(|v| finite(v, "measuredTruePeakDbtp"))
                .transpose()?;
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let ln = &mut routing_mut(tl, &s).dsp.loudness_normalizer;
            ln.enabled = true;
            ln.target_lufs = target;
            ln.measured_lufs = Some(measured);
            if let Some(lim) = tp_limit {
                ln.true_peak_limit_dbtp = lim;
            }
            if let Some(tp) = measured_tp {
                ln.measured_true_peak_dbtp = Some(tp);
            }
            ln.sanitize();
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::AddAudioPlugin {
            strip_id,
            slot,
            index,
        } => {
            if slot.id.trim().is_empty() {
                return Err(invalid("plugin slot id must not be empty"));
            }
            if slot.plugin_id.trim().is_empty() {
                return Err(invalid("pluginId must not be empty"));
            }
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            if routing_mut(tl, &s)
                .plugins
                .iter()
                .any(|existing| existing.id == slot.id)
            {
                return Err(invalid(format!(
                    "plugin slot `{}` already exists on `{strip_id}`",
                    slot.id
                )));
            }
            let inverse = strip_snapshot(tl, &s);
            let mut next = slot.clone();
            next.sanitize();
            let plugins = &mut routing_mut(tl, &s).plugins;
            let at = index.unwrap_or(plugins.len()).min(plugins.len());
            plugins.insert(at, next);
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::RemoveAudioPlugin { strip_id, slot_id } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let plugins = &mut routing_mut(tl, &s).plugins;
            let before = plugins.len();
            plugins.retain(|p| p.id != *slot_id);
            if plugins.len() == before {
                return Err(not_found(format!(
                    "plugin slot `{slot_id}` on `{strip_id}`"
                )));
            }
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::BypassAudioPlugin {
            strip_id,
            slot_id,
            bypassed,
        } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let slot = routing_mut(tl, &s)
                .plugins
                .iter_mut()
                .find(|p| p.id == *slot_id)
                .ok_or_else(|| not_found(format!("plugin slot `{slot_id}` on `{strip_id}`")))?;
            slot.bypassed = *bypassed;
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::SetAudioPluginParam {
            strip_id,
            slot_id,
            param_id,
            value,
        } => {
            let val = finite(*value, "plugin parameter value")?;
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let slot = routing_mut(tl, &s)
                .plugins
                .iter_mut()
                .find(|p| p.id == *slot_id)
                .ok_or_else(|| not_found(format!("plugin slot `{slot_id}` on `{strip_id}`")))?;
            slot.parameters.insert(*param_id, val);
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        Command::ReorderAudioPlugins { strip_id, order } => {
            let tl = &mut project.timeline;
            let s = strip(tl, strip_id)?;
            let inverse = strip_snapshot(tl, &s);
            let plugins = &mut routing_mut(tl, &s).plugins;
            let mut reordered = Vec::with_capacity(plugins.len());
            let mut remaining = std::mem::take(plugins);
            for id in order {
                if let Some(pos) = remaining.iter().position(|p| p.id == *id) {
                    reordered.push(remaining.remove(pos));
                }
            }
            reordered.extend(remaining);
            *plugins = reordered;
            mixer_delta(delta, &[strip_id]);
            Ok(inverse)
        }
        _ => Err(invalid(format!(
            "`{}` is not a mixer command",
            cmd.catalog_name()
        ))),
    }
}

fn channel_map(t: &ChannelTarget) -> Result<Option<Vec<u16>>, SessionError> {
    match t.channels.len() {
        0 => Ok(None),
        1 | 2 => {
            if let Some(c) = t.channels.iter().find(|&&c| c >= MAX_SOURCE_CHANNELS) {
                return Err(invalid(format!(
                    "channel {c} is past the last mappable channel ({})",
                    MAX_SOURCE_CHANNELS - 1
                )));
            }
            Ok(Some(t.channels.clone()))
        }
        n => Err(invalid(format!(
            "a track takes one channel (mono) or two (stereo), not {n}"
        ))),
    }
}

fn map_clip_channels(
    project: &mut Project,
    composition_id: Option<&str>,
    item_id: &str,
    targets: &[ChannelTarget],
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    if targets.is_empty() {
        return Err(invalid("map the clip's channels onto at least one track"));
    }
    let maps = targets
        .iter()
        .map(channel_map)
        .collect::<Result<Vec<_>, _>>()?;
    let media_keys = &project.media;
    let tl = match composition_id {
        None => &mut project.timeline,
        Some(cid) => {
            &mut project
                .compositions
                .get_mut(cid)
                .ok_or_else(|| not_found(format!("composition `{cid}`")))?
                .timeline
        }
    };
    let audio_index = tl.audio.iter().position(|a| a.id == item_id);
    let video_index = tl.layers.iter().position(|l| {
        l.id == item_id
            && matches!(
                &l.content,
                Content::Video {
                    media_id,
                    speaks,
                    embedded_audio,
                    ..
                } if embedded_audio.has_src || *speaks || media_keys.contains_key(media_id)
            )
    });
    if audio_index.is_none() && video_index.is_none() {
        return Err(not_found(format!("an audio or video clip `{item_id}`")));
    }
    // An audio clip plays the first target itself; a video clip's own audio falls silent and every target
    // becomes a new audio clip.
    let fresh_targets = if audio_index.is_some() {
        &targets[1..]
    } else {
        targets
    };
    let mut new_ids: Vec<String> = Vec::with_capacity(fresh_targets.len());
    for t in fresh_targets {
        let id = t.new_item_id.clone().ok_or_else(|| {
            invalid(format!(
                "the target on `{}` needs a `newItemId`",
                t.track_id
            ))
        })?;
        if id.is_empty() || has_item_id(tl, &id) || new_ids.contains(&id) {
            return Err(invalid(format!("item `{id}` already exists")));
        }
        new_ids.push(id);
    }

    // Validate all target track IDs up front before mutating `tl.tracks`.
    let mut tracks_to_add: Vec<String> = Vec::new();
    for t in targets {
        if t.track_id.is_empty() {
            return Err(invalid("a target needs a track id"));
        }
        if !tl.tracks.iter().any(|x| x.id == t.track_id)
            && !tracks_to_add.iter().any(|id| id == &t.track_id)
        {
            if tl.audio_buses.iter().any(|b| b.id == t.track_id) {
                return Err(invalid(format!("`{}` is a bus, not a track", t.track_id)));
            }
            tracks_to_add.push(t.track_id.clone());
        }
    }

    let mut added_tracks = Vec::with_capacity(tracks_to_add.len());
    let mut next_order = tl.tracks.iter().map(|t| t.order).fold(0.0, f64::max);
    for track_id in tracks_to_add {
        next_order += 1.0;
        tl.tracks.push(Track {
            id: track_id.clone(),
            order: next_order,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        });
        added_tracks.push(track_id);
    }

    let volume_lane = |tl: &Timeline, id: &str| -> Option<ItemKeyframes> {
        let lane = tl.keyframes.get(id)?.lane(&PropertyId::Volume);
        (!lane.is_empty()).then(|| ItemKeyframes {
            lanes: vec![KeyframeLane {
                property: PropertyId::Volume,
                keyframes: lane.to_vec(),
            }],
            ..ItemKeyframes::default()
        })
    };
    let (template, old) = match (audio_index, video_index) {
        (Some(i), _) => {
            let item = &mut tl.audio[i];
            let old = (item.track_id.clone(), item.channel_map.clone(), None);
            item.track_id = targets[0].track_id.clone();
            item.channel_map = maps[0].clone();
            (item.clone(), old)
        }
        (None, Some(i)) => {
            let layer = &mut tl.layers[i];
            let (from, duration, track) =
                (layer.from, layer.duration_in_frames, layer.track_id.clone());
            let Content::Video {
                media_id,
                embedded_audio,
                ..
            } = &mut layer.content
            else {
                return Err(not_found(format!("a video clip `{item_id}`")));
            };
            let old = (
                track.clone(),
                embedded_audio.channel_map.clone(),
                Some(embedded_audio.muted),
            );
            embedded_audio.muted = true;
            let e = &**embedded_audio;
            let template = AudioItem {
                id: String::new(),
                track_id: track,
                media_id: media_id.clone(),
                composition_id: None,
                from,
                duration_in_frames: duration,
                source_start: e.source_start_exact.floor() as i64,
                source_start_exact: e.source_start_exact,
                source_fps: e.source_fps,
                volume: e.volume,
                fade_in: e.fade_in,
                fade_out: e.fade_out,
                speed: e.speed,
                is_reversed: e.is_reversed,
                pitch_semitones: e.pitch_semitones,
                pitch_cents: e.pitch_cents,
                eq: e.eq.clone(),
                ducking: e.ducking.clone(),
                metadata: None,
                channel_map: None,
                linked_group_id: None,
                origin_id: None,
            };
            (template, old)
        }
        (None, None) => return Err(not_found(format!("clip `{item_id}`"))),
    };
    let lane = volume_lane(tl, item_id);
    let fresh_maps = if audio_index.is_some() {
        &maps[1..]
    } else {
        &maps[..]
    };
    for ((t, map), id) in fresh_targets.iter().zip(fresh_maps).zip(&new_ids) {
        let mut item = template.clone();
        item.id = id.clone();
        item.track_id = t.track_id.clone();
        item.channel_map = map.clone();
        tl.audio.push(item);
        if let Some(k) = &lane {
            tl.keyframes.insert(id.clone(), k.clone());
        }
    }
    delta.changes.push(ChangeKind::Items);
    if !added_tracks.is_empty() {
        delta.changes.push(ChangeKind::Tracks);
    }
    delta.affected_item_ids.push(item_id.to_owned());
    delta.affected_item_ids.extend(new_ids.iter().cloned());
    delta
        .affected_frame_ranges
        .push((template.from, template.from + template.duration_in_frames));
    Ok(InverseOp::RestoreChannelMap {
        composition_id: composition_id.map(str::to_owned),
        item_id: item_id.to_owned(),
        old_track_id: old.0,
        old_map: old.1,
        old_embedded_muted: old.2,
        added_items: new_ids,
        added_tracks,
    })
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let mut delta = SessionDelta {
        revision: 0,
        command: delta_command.to_owned(),
        composition_id: None,
        changes: Vec::new(),
        affected_item_ids: Vec::new(),
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    };
    match inv {
        InverseOp::RestoreMixer { buses, tracks } => {
            let tl = &mut project.timeline;
            if let Some(b) = buses {
                tl.audio_buses = b.clone();
            }
            for mix in tracks {
                let t = tl
                    .tracks
                    .iter_mut()
                    .find(|t| t.id == mix.id)
                    .ok_or_else(|| not_found(format!("track `{}`", mix.id)))?;
                t.volume = mix.volume;
                t.muted = mix.muted;
                t.solo = mix.solo;
                t.routing = mix.routing.clone();
                delta.affected_item_ids.push(mix.id.clone());
            }
            delta.changes.push(ChangeKind::Tracks);
        }
        InverseOp::RestoreChannelMap {
            composition_id,
            item_id,
            old_track_id,
            old_map,
            old_embedded_muted,
            added_items,
            added_tracks,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.audio.retain(|a| !added_items.contains(&a.id));
            for id in added_items {
                tl.keyframes.remove(id);
            }
            if let Some(a) = tl.audio.iter_mut().find(|a| a.id == *item_id) {
                a.track_id = old_track_id.clone();
                a.channel_map = old_map.clone();
            } else if let Some(Content::Video { embedded_audio, .. }) = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .map(|l| &mut l.content)
            {
                embedded_audio.channel_map = old_map.clone();
                if let Some(m) = old_embedded_muted {
                    embedded_audio.muted = *m;
                }
            } else {
                return Err(not_found(format!("clip `{item_id}`")));
            }
            tl.tracks.retain(|t| !added_tracks.contains(&t.id));
            delta.composition_id = composition_id.clone();
            delta.changes.push(ChangeKind::Items);
            if !added_tracks.is_empty() {
                delta.changes.push(ChangeKind::Tracks);
            }
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_item_ids.extend(added_items.iter().cloned());
        }
        _ => return Err(invalid("not a mixer inverse")),
    }
    Ok(delta)
}
