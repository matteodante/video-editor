#![no_main]

use editor_core::interchange::{InterchangeFormat, InterchangeOptions, import_project_bytes};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let opts = InterchangeOptions::default();
    let payload = &data[1..];
    match data[0] % 5 {
        0 => {
            let _ = import_project_bytes(payload, InterchangeFormat::Otio, &opts);
        }
        1 => {
            let _ = import_project_bytes(payload, InterchangeFormat::Fcpxml, &opts);
        }
        2 => {
            let _ = import_project_bytes(payload, InterchangeFormat::Edl, &opts);
        }
        3 => {
            let _ = import_project_bytes(payload, InterchangeFormat::Aaf, &opts);
        }
        _ => {
            let _ = import_project_bytes(payload, InterchangeFormat::AeBridge, &opts);
        }
    }
});
