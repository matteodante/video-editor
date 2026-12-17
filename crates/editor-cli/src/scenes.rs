//! `editor scenes`: one video's dead time, hard cuts and best stretches, as JSON.

use editor_engine::scenes::video::VideoFootage;
use editor_engine::scenes::{Options, analyze};
use std::path::Path;

/// Progress goes to stderr, so that stdout holds one JSON object and nothing else.
pub fn run(args: &[String]) -> Result<(), String> {
    let (file, options) = parse(args)?;
    let mut footage = VideoFootage::open(Path::new(file))?;
    let mut shown = 0;
    let report = analyze(&mut footage, &options, &mut |share| {
        let tenths = (share * 10.0) as u32;
        if tenths > shown {
            shown = tenths;
            eprintln!("scenes: {}%", tenths * 10);
        }
    })?;
    if report.best.is_empty() && options.count > 0 {
        eprintln!(
            "scenes: `best` is empty: nothing keeps moving for {} s",
            options.clip_seconds
        );
    }
    let json = serde_json::to_string(&report).map_err(|e| format!("serialize scenes: {e}"))?;
    println!("{json}");
    Ok(())
}

fn parse(args: &[String]) -> Result<(&str, Options), String> {
    let mut options = Options::default();
    let mut args = args.iter().map(String::as_str);
    let file = args
        .next()
        .filter(|a| !a.starts_with("--"))
        .ok_or("scenes needs a video file before its options")?;
    while let Some(name) = args.next() {
        if !["--min-still", "--clip", "--count"].contains(&name) {
            return Err(format!(
                "scenes does not know {name:?}: it takes --min-still <seconds>, --clip <seconds> and --count <n>"
            ));
        }
        let value = args.next().ok_or_else(|| format!("{name} wants a value"))?;
        match name {
            "--min-still" => options.min_still_seconds = seconds(name, value)?,
            "--clip" => options.clip_seconds = seconds(name, value)?,
            _ => {
                options.count = value
                    .parse()
                    .map_err(|_| format!("{name} wants a whole number, got {value:?}"))?;
            }
        }
    }
    Ok((file, options))
}

fn seconds(name: &str, value: &str) -> Result<f64, String> {
    value
        .parse()
        .ok()
        .filter(|s: &f64| s.is_finite() && *s > 0.0)
        .ok_or_else(|| format!("{name} wants seconds above 0, got {value:?}"))
}
