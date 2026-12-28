use editor_core::loudness::{LOUDNESS_RATE, LoudnessMeter};
use std::path::{Path, PathBuf};

/// Upper bound (~31.7 years) so PTS conversions (`seconds / timebase`) never overflow `i64`
/// even at 1e-6 microsecond timebases.
const MAX_LOUDNESS_SECONDS: f64 = 1_000_000_000.0;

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

fn parse_loudness_args(args: &[String]) -> Result<(PathBuf, u64, Option<u64>), String> {
    let (mut path, mut from, mut to) = (None, None, None);
    let mut flags_ended = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if !flags_ended && arg == "--" {
            flags_ended = true;
            i += 1;
            continue;
        }
        if !flags_ended && matches!(arg, "--from" | "--to") {
            let slot = if arg == "--from" { &mut from } else { &mut to };
            if slot.is_some() {
                return Err(format!("duplicate {arg}"));
            }
            let seconds = args
                .get(i + 1)
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.0 && *v <= MAX_LOUDNESS_SECONDS)
                .ok_or_else(|| {
                    format!(
                        "{arg} requires finite, non-negative seconds <= {MAX_LOUDNESS_SECONDS:.0}"
                    )
                })?;
            let sample = (seconds * f64::from(LOUDNESS_RATE)).round();
            if sample >= i64::MAX as f64 {
                return Err(format!("{arg} is outside the supported time range"));
            }
            *slot = Some(sample as u64);
            i += 2;
            continue;
        }
        if !flags_ended && arg.starts_with('-') {
            return Err(format!("unknown loudness option {arg}"));
        }
        if path.is_some() {
            return Err(format!("unexpected loudness argument {arg:?}"));
        }
        path = Some(PathBuf::from(arg));
        i += 1;
    }
    let path = path.ok_or_else(|| "loudness needs <file>".to_owned())?;
    let from = from.unwrap_or(0);
    if to.is_some_and(|end| end <= from) {
        return Err("--to must be greater than --from by at least one audio sample".into());
    }
    Ok((path, from, to))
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

pub(super) fn loudness(args: &[String]) -> Result<(), String> {
    let (path, from, to) = parse_loudness_args(args)?;
    let (meter, frames) = measure_loudness(&path, from, to)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parse_loudness_accepts_flags_before_or_after_path_and_double_dash() {
        assert_eq!(
            parse_loudness_args(&vec_s(&["--from", "0", "--to", "1", "file.wav"])),
            Ok((PathBuf::from("file.wav"), 0, Some(48_000)))
        );
        assert_eq!(
            parse_loudness_args(&vec_s(&["file.wav", "--from", "0.5", "--to", "1.5"])),
            Ok((PathBuf::from("file.wav"), 24_000, Some(72_000)))
        );
        assert_eq!(
            parse_loudness_args(&vec_s(&["--from", "0", "--to", "1", "--", "-clip.wav"])),
            Ok((PathBuf::from("-clip.wav"), 0, Some(48_000)))
        );
        assert!(parse_loudness_args(&vec_s(&["--from", "0", "--to", "1"])).is_err());
        assert!(parse_loudness_args(&vec_s(&["file.wav", "--from", "1000000001"])).is_err());
        assert!(parse_loudness_args(&vec_s(&["file.wav", "--to", "1e12"])).is_err());
    }
}
