use editor_core::loudness::{LOUDNESS_RATE, LoudnessMeter};
use std::path::Path;

pub(super) fn waveform(path: &Path, rate: u32) -> Result<(), String> {
    let wf = editor_media::audio::extract_waveform_peaks(path, rate).map_err(|e| e.to_string())?;
    let max_peak = wf.peaks.iter().copied().fold(0.0_f32, f32::max);
    println!(
        "{{\"duration\":{:.6},\"samplesPerSecond\":{},\"count\":{},\"maxPeak\":{:.6}}}",
        wf.duration,
        wf.samples_per_second,
        wf.peaks.len(),
        max_peak
    );
    Ok(())
}

fn bounds(args: &[String]) -> Result<(u64, Option<u64>), String> {
    let (mut from, mut to) = (None, None);
    for pair in args.chunks(2) {
        let flag = pair[0].as_str();
        let slot = match flag {
            "--from" => &mut from,
            "--to" => &mut to,
            _ => return Err(format!("unknown loudness option {flag}")),
        };
        if slot.is_some() {
            return Err(format!("duplicate {flag}"));
        }
        let seconds = pair
            .get(1)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(|| format!("{flag} requires finite, non-negative seconds"))?;
        let sample = (seconds * f64::from(LOUDNESS_RATE)).round();
        if sample >= i64::MAX as f64 {
            return Err(format!("{flag} is outside the supported time range"));
        }
        *slot = Some(sample as u64);
    }
    let from = from.unwrap_or(0);
    if to.is_some_and(|end| end <= from) {
        return Err("--to must be greater than --from by at least one audio sample".into());
    }
    Ok((from, to))
}

/// Seek before starting a fresh meter so neither the filter state nor the peaks
/// include audio outside the half-open interval of 48 kHz stereo frames.
pub(super) fn measure_loudness(
    path: &Path,
    from: u64,
    to: Option<u64>,
) -> Result<(LoudnessMeter, u64), String> {
    let mut decoder = editor_media::audio::AudioDecoder::open(path).map_err(|e| e.to_string())?;
    if from != 0 {
        decoder.seek_to_sample(from).map_err(|e| e.to_string())?;
    }
    let mut meter = LoudnessMeter::stereo(true);
    let mut buf = vec![0.0_f32; 4_800 * 2];
    let mut frames = 0_u64;
    let limit = to.unwrap_or(u64::MAX) - from;
    while frames < limit {
        let count = (limit - frames).min(4_800) as usize;
        let got = decoder
            .read_stereo_into(&mut buf[..count * 2])
            .map_err(|e| e.to_string())?;
        if got == 0 {
            break;
        }
        meter.push_interleaved(&buf[..got * 2]);
        frames += got as u64;
    }
    if frames == 0 && (from > 0 || to.is_some()) {
        return Err("no audio in the requested loudness interval".into());
    }
    Ok((meter, frames))
}

pub(super) fn loudness(path: &Path, args: &[String]) -> Result<(), String> {
    let (from, to) = bounds(args)?;
    let (meter, frames) = measure_loudness(path, from, to)?;
    let rate = f64::from(LOUDNESS_RATE);
    let num = |v: f64| {
        if v.is_finite() {
            serde_json::json!((v * 1e4).round() / 1e4)
        } else {
            serde_json::Value::Null
        }
    };
    let out = serde_json::json!({
        "standard": "ITU-R BS.1770-5 Annexes 1 and 2, EBU Tech 3341",
        "sampleRate": LOUDNESS_RATE,
        "from": from as f64 / rate,
        "to": (from+frames) as f64 / rate,
        "frames": frames,
        "seconds": frames as f64 / rate,
        "integrated": num(meter.integrated()),
        "momentaryMax": num(meter.momentary_max()),
        "shortTermMax": num(meter.short_term_max()),
        "truePeakDb": num(meter.true_peak_db()),
    });
    println!("{out}");
    Ok(())
}
