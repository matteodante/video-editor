use super::super::{ProjectError, refuse, types::AudioItem};
use super::helpers::{
    flag, lower_first, metadata_to_value, number, object, opt_bool_m, opt_f64_m, opt_metadata,
    opt_str_m, string, warn_unknown_keys, whole_frames,
};
use super::items::{linked_group, origin_id};
use super::keyframes::{keyframe_to_value, kf_list, parse_keyframe};
use crate::audio::mixer::{AudioBus, AudioPluginSlot, AudioSend, Automation, Routing};
use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings, ChannelStripDsp, EqBandType};
use crate::keyframes::UnifiedKeyframe;
use editor_types::property::PropertyKind;
use serde_json::{Map, Value, json};

const AUDIO_BUS_KEYS: &[&str] = &[
    "id",
    "name",
    "volume",
    "pan",
    "muted",
    "outputBusId",
    "sends",
    "automation",
    "dsp",
    "plugins",
];

const AUDIO_ITEM_KEYS: &[&str] = &[
    "id",
    "type",
    "trackId",
    "label",
    "from",
    "durationInFrames",
    "mediaId",
    "src",
    "waveformData",
    "offset",
    "trimStart",
    "trimEnd",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "speed",
    "isReversed",
    "volume",
    "audioFadeIn",
    "audioFadeOut",
    "audioFadeInCurve",
    "audioFadeOutCurve",
    "audioFadeInCurveX",
    "audioFadeOutCurveX",
    "audioPitchSemitones",
    "audioPitchCents",
    "audioDucking",
    "originId",
    "linkedGroupId",
    "compositionId",
    "metadata",
    "audioChannelMap",
    "transcriptCaptions",
    "enabled",
];

/// A strip's `pan`, `outputBusId`, `sends` and `automation` (the mixer fields of tracks and buses).
pub(super) fn routing(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Routing, ProjectError> {
    let pan = number(map, "pan", what)?.unwrap_or(0.0);
    if !pan.is_finite() {
        return Err(refuse(format!("{what} has pan {pan}")));
    }
    let output = match map.get("outputBusId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        Some(v) => return Err(refuse(format!("{what} has `outputBusId: {v}`"))),
    };
    let mut sends = Vec::new();
    if let Some(list) = map.get("sends").filter(|v| !v.is_null()) {
        let list = list
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `sends` is not a list")))?;
        for entry in list {
            let send = object(entry, what)?;
            warn_unknown_keys(send, &["busId", "levelDb", "preFader"], what, warnings);
            let level_db = number(send, "levelDb", what)?.unwrap_or(0.0);
            if !level_db.is_finite() {
                return Err(refuse(format!("{what} has a send at {level_db} dB")));
            }
            sends.push(AudioSend {
                bus_id: string(send, "busId", what)?.to_string(),
                level_db,
                pre_fader: flag(send, "preFader", what)?.unwrap_or(false),
            });
        }
    }
    let mut automation = Automation::default();
    if let Some(lanes) = map.get("automation").filter(|v| !v.is_null()) {
        let lanes = object(lanes, what)?;
        warn_unknown_keys(lanes, &["volume", "pan"], what, warnings);
        for (key, lane) in [
            ("volume", &mut automation.volume),
            ("pan", &mut automation.pan),
        ] {
            let lane_what = format!("{what}'s {key} automation");
            for k in kf_list(lanes, key, &lane_what).map_err(refuse)? {
                lane.push(
                    parse_keyframe(k, PropertyKind::Scalar, &lane_what, warnings)
                        .map_err(refuse)?,
                );
            }
            lane.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        }
    }
    let dsp = match map.get("dsp").filter(|v| !v.is_null()) {
        None => ChannelStripDsp::default(),
        Some(v) => {
            // Older projects saved this retired measurement. Only the file reader
            // migrates it, so a new command with an obsolete field still fails.
            let mut rack = v.clone();
            if let Some(normalizer) = rack
                .get_mut("loudnessNormalizer")
                .and_then(Value::as_object_mut)
            {
                normalizer.remove("measuredTruePeakDbtp");
            }
            let mut parsed: ChannelStripDsp = serde_json::from_value(rack)
                .map_err(|e| refuse(format!("{what} has invalid `dsp`: {e}")))?;
            parsed.sanitize();
            parsed
        }
    };
    let plugins = match map.get("plugins").filter(|v| !v.is_null()) {
        None => Vec::new(),
        Some(v) => {
            let mut parsed: Vec<AudioPluginSlot> = serde_json::from_value(v.clone())
                .map_err(|e| refuse(format!("{what} has invalid `plugins`: {e}")))?;
            for slot in &mut parsed {
                slot.sanitize();
            }
            parsed
        }
    };
    Ok(Routing {
        pan,
        output,
        sends,
        automation,
        dsp,
        plugins,
    })
}

pub(super) fn audio_bus(
    value: &Value,
    warnings: &mut Vec<String>,
) -> Result<AudioBus, ProjectError> {
    let map = object(value, "an audio bus")?;
    let id = string(map, "id", "an audio bus")?.to_string();
    let what = format!("the audio bus `{id}`");
    warn_unknown_keys(map, AUDIO_BUS_KEYS, &what, warnings);
    let volume = number(map, "volume", &what)?.unwrap_or(0.0);
    if !volume.is_finite() {
        return Err(refuse(format!("{what} has volume {volume}")));
    }
    Ok(AudioBus {
        name: map
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string(),
        volume,
        muted: flag(map, "muted", &what)?.unwrap_or(false),
        routing: routing(map, &what, warnings)?,
        id,
    })
}

/// `audioChannelMap`: the one (mono) or two (stereo) source channels an item plays, 0-based.
pub(super) fn channel_map(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Option<Vec<u16>>, ProjectError> {
    let Some(v) = map.get("audioChannelMap").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let list = v
        .as_array()
        .filter(|l| matches!(l.len(), 1 | 2))
        .ok_or_else(|| {
            refuse(format!(
                "{what}'s `audioChannelMap` is not a list of one or two channels"
            ))
        })?;
    list.iter()
        .map(|c| {
            c.as_u64()
                .filter(|&c| c < 64)
                .map(|c| c as u16)
                .ok_or_else(|| refuse(format!("{what} maps the channel {c}, not one of 0 to 63")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

pub(super) fn routing_into(m: &mut Map<String, Value>, r: &Routing) {
    if r.pan != 0.0 {
        m.insert("pan".into(), json!(r.pan));
    }
    if let Some(out) = &r.output {
        m.insert("outputBusId".into(), Value::String(out.clone()));
    }
    if !r.sends.is_empty() {
        let sends: Vec<Value> = r
            .sends
            .iter()
            .map(|s| json!({ "busId": s.bus_id, "levelDb": s.level_db, "preFader": s.pre_fader }))
            .collect();
        m.insert("sends".into(), Value::Array(sends));
    }
    if !r.automation.is_empty() {
        let lane = |l: &[UnifiedKeyframe]| Value::Array(l.iter().map(keyframe_to_value).collect());
        m.insert(
            "automation".into(),
            json!({ "volume": lane(&r.automation.volume), "pan": lane(&r.automation.pan) }),
        );
    }
    if !r.dsp.is_default()
        && let Ok(val) = serde_json::to_value(&r.dsp)
    {
        m.insert("dsp".into(), val);
    }
    if !r.plugins.is_empty()
        && let Ok(val) = serde_json::to_value(&r.plugins)
    {
        m.insert("plugins".into(), val);
    }
}

pub(super) fn audio_bus_to_value(b: &AudioBus) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(b.id.clone()));
    m.insert("name".into(), Value::String(b.name.clone()));
    m.insert("volume".into(), json!(b.volume));
    m.insert("muted".into(), Value::Bool(b.muted));
    routing_into(&mut m, &b.routing);
    Value::Object(m)
}

fn opt_slope(map: &Map<String, Value>, k: &str, default: u8) -> u8 {
    match opt_f64_m(map, k).map(|v| v.round() as i64) {
        Some(6) => 6,
        Some(12) => 12,
        Some(18) => 18,
        Some(24) => 24,
        _ => default,
    }
}

pub(super) fn audio_eq_from_value(value: &Value) -> Option<AudioEqSettings> {
    let map = value.as_object()?;
    Some(audio_eq_from_prefixed_map(map, ""))
}

pub(super) fn audio_eq_from_item_map(map: &Map<String, Value>) -> Option<AudioEqSettings> {
    if !map
        .iter()
        .any(|(k, v)| k.starts_with("audioEq") && !v.is_null())
    {
        return None;
    }
    Some(audio_eq_from_prefixed_map(map, "audioEq"))
}

fn audio_eq_from_prefixed_map(map: &Map<String, Value>, prefix: &str) -> AudioEqSettings {
    let mut s = AudioEqSettings::default();
    let key = |name: &str| -> String {
        if prefix.is_empty() {
            lower_first(name)
        } else {
            format!("{prefix}{name}")
        }
    };
    if let Some(v) = opt_bool_m(map, &key("Enabled")) {
        s.enabled = v;
    }
    if let Some(v) = opt_f64_m(map, &key("OutputGainDb")) {
        s.output_gain_db = v;
    }
    if let Some(v) = opt_bool_m(map, &key("Band1Enabled")) {
        s.band1_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("Band1Type")) {
        s.band1_type = EqBandType::parse(v, EqBandType::HighPass);
    }
    if let Some(v) = opt_f64_m(map, &key("Band1FrequencyHz")) {
        s.band1_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band1GainDb")) {
        s.band1_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band1Q")) {
        s.band1_q = v;
    }
    s.band1_slope_db = opt_slope(map, &key("Band1SlopeDbPerOct"), s.band1_slope_db);
    if let Some(v) = opt_bool_m(map, &key("LowCutEnabled")) {
        s.low_cut_enabled = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowCutFrequencyHz")) {
        s.low_cut_freq_hz = v;
    }
    s.low_cut_slope_db = opt_slope(map, &key("LowCutSlopeDbPerOct"), s.low_cut_slope_db);
    if let Some(v) = opt_bool_m(map, &key("LowEnabled")) {
        s.low_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("LowType")) {
        s.low_type = EqBandType::parse(v, EqBandType::LowShelf);
    }
    if let Some(v) = opt_f64_m(map, &key("LowGainDb")) {
        s.low_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowFrequencyHz")) {
        s.low_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowQ")) {
        s.low_q = v;
    }
    if let Some(v) = opt_bool_m(map, &key("LowMidEnabled")) {
        s.low_mid_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("LowMidType")) {
        s.low_mid_type = EqBandType::parse(v, EqBandType::Peaking);
    }
    if let Some(v) = opt_f64_m(map, &key("LowMidGainDb")) {
        s.low_mid_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowMidFrequencyHz")) {
        s.low_mid_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowMidQ")) {
        s.low_mid_q = v;
    }
    if let Some(v) = opt_f64_m(map, &key("MidGainDb")) {
        s.mid_gain_db = v;
    }
    if let Some(v) = opt_bool_m(map, &key("HighMidEnabled")) {
        s.high_mid_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("HighMidType")) {
        s.high_mid_type = EqBandType::parse(v, EqBandType::Peaking);
    }
    if let Some(v) = opt_f64_m(map, &key("HighMidGainDb")) {
        s.high_mid_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighMidFrequencyHz")) {
        s.high_mid_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighMidQ")) {
        s.high_mid_q = v;
    }
    if let Some(v) = opt_bool_m(map, &key("HighEnabled")) {
        s.high_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("HighType")) {
        s.high_type = EqBandType::parse(v, EqBandType::HighShelf);
    }
    if let Some(v) = opt_f64_m(map, &key("HighGainDb")) {
        s.high_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighFrequencyHz")) {
        s.high_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighQ")) {
        s.high_q = v;
    }
    if let Some(v) = opt_bool_m(map, &key("Band6Enabled")) {
        s.band6_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("Band6Type")) {
        s.band6_type = EqBandType::parse(v, EqBandType::LowPass);
    }
    if let Some(v) = opt_f64_m(map, &key("Band6FrequencyHz")) {
        s.band6_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band6GainDb")) {
        s.band6_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band6Q")) {
        s.band6_q = v;
    }
    s.band6_slope_db = opt_slope(map, &key("Band6SlopeDbPerOct"), s.band6_slope_db);
    if let Some(v) = opt_bool_m(map, &key("HighCutEnabled")) {
        s.high_cut_enabled = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighCutFrequencyHz")) {
        s.high_cut_freq_hz = v;
    }
    s.high_cut_slope_db = opt_slope(map, &key("HighCutSlopeDbPerOct"), s.high_cut_slope_db);
    if !prefix.is_empty() && opt_bool_m(map, &key("Enabled")).is_none() {
        s.enabled = s.has_non_flat_bands();
    }
    s
}

pub(super) fn audio_ducking_from_value(value: &Value) -> Option<AudioDuckingSettings> {
    let map = value.as_object()?;
    let mut s = AudioDuckingSettings {
        enabled: opt_bool_m(map, "enabled").unwrap_or(true),
        ..AudioDuckingSettings::default()
    };
    if let Some(v) = opt_f64_m(map, "targetGainDb").or_else(|| opt_f64_m(map, "amountDb")) {
        s.target_gain_db = v.clamp(-60.0, 0.0);
    }
    if let Some(v) = opt_f64_m(map, "thresholdDb") {
        s.threshold_db = v.clamp(-80.0, 0.0);
    }
    if let Some(v) = opt_f64_m(map, "attackMs") {
        s.attack_ms = v.clamp(1.0, 2000.0);
    }
    if let Some(v) = opt_f64_m(map, "releaseMs") {
        s.release_ms = v.clamp(5.0, 5000.0);
    }
    if let Some(arr) = map.get("triggerTrackIds").and_then(Value::as_array) {
        s.trigger_track_ids = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    Some(s)
}

pub(super) fn audio_item(
    map: &Map<String, Value>,
    id: String,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<AudioItem, ProjectError> {
    for key in ["speedCurve", "sourceFrameOffset"] {
        if map.get(key).is_some_and(|v| !v.is_null()) {
            return Err(refuse(format!(
                "{what} has `{key}`, which v2 does not mix yet"
            )));
        }
    }
    let filtered: Map<String, Value> = map
        .iter()
        .filter(|(k, _)| !k.starts_with("audioEq"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    warn_unknown_keys(&filtered, AUDIO_ITEM_KEYS, what, warnings);

    let speed = match number(map, "speed", what)? {
        Some(v) if !(v.is_finite() && v > 0.0) => {
            return Err(refuse(format!("{what} has invalid `speed: {v}`")));
        }
        Some(v) => v.clamp(0.1, 16.0),
        None => 1.0,
    };
    let is_reversed = flag(map, "isReversed", what)?.unwrap_or(false);
    let pitch_cents = number(map, "audioPitchCents", what)?.unwrap_or(0.0);
    let pitch_semitones = number(map, "audioPitchSemitones", what)?.unwrap_or(0.0);
    let eq = audio_eq_from_item_map(map);
    let ducking = map
        .get("audioDucking")
        .filter(|v| !v.is_null())
        .and_then(audio_ducking_from_value);
    let start = match number(map, "sourceStart", what)? {
        Some(v) => v,
        None => number(map, "trimStart", what)?.unwrap_or(0.0),
    };
    if !start.is_finite() || start < 0.0 {
        return Err(refuse(format!(
            "{what} starts at negative source frame {start}"
        )));
    }
    let fade = |side: &str| -> Result<(f64, f64, f64), ProjectError> {
        Ok((
            number(map, &format!("audioFade{side}"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}Curve"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}CurveX"), what)?.unwrap_or(0.52),
        ))
    };
    let composition_id = map
        .get("compositionId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let media_id = if composition_id.is_some() {
        map.get("mediaId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    } else {
        string(map, "mediaId", what)?.to_string()
    };
    Ok(AudioItem {
        track_id: string(map, "trackId", what)?.to_string(),
        media_id,
        composition_id,
        from: whole_frames(map, "from", what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", what)?,
        source_start: start.floor() as i64,
        source_start_exact: start,
        source_fps: number(map, "sourceFps", what)?,
        volume: number(map, "volume", what)?.unwrap_or(0.0),
        fade_in: fade("In")?,
        fade_out: fade("Out")?,
        speed,
        is_reversed,
        pitch_semitones,
        pitch_cents,
        eq,
        ducking,
        metadata: opt_metadata(map),
        channel_map: channel_map(map, what)?,
        linked_group_id: linked_group(map),
        origin_id: origin_id(map),
        enabled: flag(map, "enabled", what)?.unwrap_or(true),
        id,
    })
}

fn eq_band_str(t: EqBandType) -> &'static str {
    match t {
        EqBandType::LowShelf => "low-shelf",
        EqBandType::Peaking => "peaking",
        EqBandType::HighShelf => "high-shelf",
        EqBandType::HighPass => "high-pass",
        EqBandType::LowPass => "low-pass",
        EqBandType::BandPass => "band-pass",
        EqBandType::Notch => "notch",
    }
}

pub(super) fn audio_ducking_to_value(d: &AudioDuckingSettings) -> Value {
    json!({
        "enabled": d.enabled,
        "targetGainDb": d.target_gain_db,
        "thresholdDb": d.threshold_db,
        "attackMs": d.attack_ms,
        "releaseMs": d.release_ms,
        "triggerTrackIds": d.trigger_track_ids,
    })
}

pub(super) fn insert_audio_fade_fields(
    m: &mut Map<String, Value>,
    fade_in: (f64, f64, f64),
    fade_out: (f64, f64, f64),
) {
    if fade_in.0 > 0.0 || fade_in.1 != 0.0 || (fade_in.2 - 0.52).abs() > 1e-9 {
        m.insert("audioFadeIn".into(), json!(fade_in.0));
        if fade_in.1 != 0.0 {
            m.insert("audioFadeInCurve".into(), json!(fade_in.1));
        }
        if (fade_in.2 - 0.52).abs() > 1e-9 {
            m.insert("audioFadeInCurveX".into(), json!(fade_in.2));
        }
    }
    if fade_out.0 > 0.0 || fade_out.1 != 0.0 || (fade_out.2 - 0.52).abs() > 1e-9 {
        m.insert("audioFadeOut".into(), json!(fade_out.0));
        if fade_out.1 != 0.0 {
            m.insert("audioFadeOutCurve".into(), json!(fade_out.1));
        }
        if (fade_out.2 - 0.52).abs() > 1e-9 {
            m.insert("audioFadeOutCurveX".into(), json!(fade_out.2));
        }
    }
}

pub(super) fn insert_eq_fields(m: &mut Map<String, Value>, eq: &AudioEqSettings, prefix: &str) {
    let k = |name: &str| -> String {
        if prefix.is_empty() {
            lower_first(name)
        } else {
            format!("{prefix}{name}")
        }
    };
    m.insert(k("Enabled"), Value::Bool(eq.enabled));
    m.insert(k("OutputGainDb"), json!(eq.output_gain_db));
    m.insert(k("Band1Enabled"), Value::Bool(eq.band1_enabled));
    m.insert(
        k("Band1Type"),
        Value::String(eq_band_str(eq.band1_type).into()),
    );
    m.insert(k("Band1FrequencyHz"), json!(eq.band1_freq_hz));
    m.insert(k("Band1GainDb"), json!(eq.band1_gain_db));
    m.insert(k("Band1Q"), json!(eq.band1_q));
    m.insert(k("Band1SlopeDbPerOct"), json!(eq.band1_slope_db));
    m.insert(k("LowCutEnabled"), Value::Bool(eq.low_cut_enabled));
    m.insert(k("LowCutFrequencyHz"), json!(eq.low_cut_freq_hz));
    m.insert(k("LowCutSlopeDbPerOct"), json!(eq.low_cut_slope_db));
    m.insert(k("LowEnabled"), Value::Bool(eq.low_enabled));
    m.insert(k("LowType"), Value::String(eq_band_str(eq.low_type).into()));
    m.insert(k("LowFrequencyHz"), json!(eq.low_freq_hz));
    m.insert(k("LowGainDb"), json!(eq.low_gain_db));
    m.insert(k("LowQ"), json!(eq.low_q));
    m.insert(k("LowMidEnabled"), Value::Bool(eq.low_mid_enabled));
    m.insert(
        k("LowMidType"),
        Value::String(eq_band_str(eq.low_mid_type).into()),
    );
    m.insert(k("LowMidFrequencyHz"), json!(eq.low_mid_freq_hz));
    m.insert(k("LowMidGainDb"), json!(eq.low_mid_gain_db));
    m.insert(k("LowMidQ"), json!(eq.low_mid_q));
    m.insert(k("MidGainDb"), json!(eq.mid_gain_db));
    m.insert(k("HighMidEnabled"), Value::Bool(eq.high_mid_enabled));
    m.insert(
        k("HighMidType"),
        Value::String(eq_band_str(eq.high_mid_type).into()),
    );
    m.insert(k("HighMidFrequencyHz"), json!(eq.high_mid_freq_hz));
    m.insert(k("HighMidGainDb"), json!(eq.high_mid_gain_db));
    m.insert(k("HighMidQ"), json!(eq.high_mid_q));
    m.insert(k("HighEnabled"), Value::Bool(eq.high_enabled));
    m.insert(
        k("HighType"),
        Value::String(eq_band_str(eq.high_type).into()),
    );
    m.insert(k("HighFrequencyHz"), json!(eq.high_freq_hz));
    m.insert(k("HighGainDb"), json!(eq.high_gain_db));
    m.insert(k("HighQ"), json!(eq.high_q));
    m.insert(k("Band6Enabled"), Value::Bool(eq.band6_enabled));
    m.insert(
        k("Band6Type"),
        Value::String(eq_band_str(eq.band6_type).into()),
    );
    m.insert(k("Band6FrequencyHz"), json!(eq.band6_freq_hz));
    m.insert(k("Band6GainDb"), json!(eq.band6_gain_db));
    m.insert(k("Band6Q"), json!(eq.band6_q));
    m.insert(k("Band6SlopeDbPerOct"), json!(eq.band6_slope_db));
    m.insert(k("HighCutEnabled"), Value::Bool(eq.high_cut_enabled));
    m.insert(k("HighCutFrequencyHz"), json!(eq.high_cut_freq_hz));
    m.insert(k("HighCutSlopeDbPerOct"), json!(eq.high_cut_slope_db));
}

pub(super) fn audio_item_to_value(aud: &AudioItem) -> Value {
    let mut am = Map::new();
    am.insert("id".into(), Value::String(aud.id.clone()));
    am.insert("trackId".into(), Value::String(aud.track_id.clone()));
    am.insert("from".into(), json!(aud.from));
    am.insert("durationInFrames".into(), json!(aud.duration_in_frames));
    am.insert("type".into(), Value::String("audio".into()));
    am.insert("mediaId".into(), Value::String(aud.media_id.clone()));
    if let Some(cid) = &aud.composition_id {
        am.insert("compositionId".into(), Value::String(cid.clone()));
    }
    if let Some(group) = &aud.linked_group_id {
        am.insert("linkedGroupId".into(), Value::String(group.clone()));
    }
    if let Some(origin) = &aud.origin_id {
        am.insert("originId".into(), Value::String(origin.clone()));
    }
    am.insert("sourceStart".into(), json!(aud.source_start_exact));
    if let Some(fps) = aud.source_fps {
        am.insert("sourceFps".into(), json!(fps));
    }
    am.insert("volume".into(), json!(aud.volume));
    am.insert("speed".into(), json!(aud.speed));
    if aud.is_reversed {
        am.insert("isReversed".into(), Value::Bool(true));
    }
    if aud.pitch_semitones != 0.0 {
        am.insert("audioPitchSemitones".into(), json!(aud.pitch_semitones));
    }
    if aud.pitch_cents != 0.0 {
        am.insert("audioPitchCents".into(), json!(aud.pitch_cents));
    }
    insert_audio_fade_fields(&mut am, aud.fade_in, aud.fade_out);
    if let Some(eq) = &aud.eq {
        insert_eq_fields(&mut am, eq, "audioEq");
    }
    if let Some(ducking) = &aud.ducking {
        am.insert("audioDucking".into(), audio_ducking_to_value(ducking));
    }
    if let Some(meta) = &aud.metadata {
        am.insert("metadata".into(), metadata_to_value(meta));
    }
    if let Some(map) = &aud.channel_map {
        am.insert("audioChannelMap".into(), json!(map));
    }
    if !aud.enabled {
        am.insert("enabled".into(), Value::Bool(false));
    }
    Value::Object(am)
}

pub(crate) fn parse_audio_eq_json(
    eq_json: &str,
) -> Result<crate::audio_dsp::AudioEqSettings, ProjectError> {
    let val: Value =
        serde_json::from_str(eq_json).map_err(|e| refuse(format!("audio EQ JSON: {e}")))?;
    audio_eq_from_value(&val).ok_or_else(|| refuse("busAudioEq must be a JSON object"))
}
