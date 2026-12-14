use crate::decode::DecodeError as Error;
use crate::encode::EncodeCodec;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn plain(op: &'static str, message: impl Into<String>) -> Error {
    Error {
        op,
        code: 0,
        message: message.into(),
    }
}

pub(super) fn format_name_for(codec: EncodeCodec, path: &Path) -> Option<&'static CStr> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match codec {
        EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq | EncodeCodec::ProRes4444 => Some(c"mov"),
        EncodeCodec::WebmVp9Alpha => Some(c"webm"),
        EncodeCodec::DnxHrHq | EncodeCodec::DnxHrHqx | EncodeCodec::DnxHr444 => {
            if ext.as_deref() == Some("mxf") {
                Some(c"mxf")
            } else {
                Some(c"mov")
            }
        }
        EncodeCodec::Av1 => {
            if ext.as_deref() == Some("webm") {
                Some(c"webm")
            } else {
                None
            }
        }
        EncodeCodec::HevcMain10 | EncodeCodec::H264Nv12 => None,
    }
}

pub(super) fn uses_faststart(codec: EncodeCodec, path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match codec {
        EncodeCodec::HevcMain10 | EncodeCodec::H264Nv12 => true,
        EncodeCodec::Av1 => ext.as_deref() != Some("webm"),
        _ => false,
    }
}

pub fn temp_export_path(final_path: &Path) -> Result<PathBuf, Error> {
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("export");
    let ext = final_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0u32..1024 {
        let name = match ext {
            Some(ext) => format!(".{stem}.export-tmp-{pid}-{nanos}-{attempt}.{ext}"),
            None => format!(".{stem}.export-tmp-{pid}-{nanos}-{attempt}"),
        };
        let candidate = final_path.with_file_name(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(plain(
        "temp_export_path",
        format!(
            "failed to allocate unique temp export file beside {}",
            final_path.display()
        ),
    ))
}

pub(super) fn prepare_transactional_temp_path(
    final_path: &Path,
    overwrite: bool,
) -> Result<PathBuf, Error> {
    if !overwrite && final_path.exists() {
        return Err(plain(
            "create",
            format!(
                "a file already exists at {}: the encoder does not overwrite",
                final_path.display()
            ),
        ));
    }
    if let Some(parent) = final_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| plain("create", format!("create dir {}: {e}", parent.display())))?;
    }
    temp_export_path(final_path)
}

pub fn replace_file_atomically(tmp_path: &Path, final_path: &Path) -> Result<(), Error> {
    let max_attempts: usize = if cfg!(windows) { 6 } else { 1 };
    for attempt in 0..max_attempts {
        match std::fs::rename(tmp_path, final_path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let transient = cfg!(windows)
                    && (err.kind() == std::io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32 | 33)));
                if transient && attempt + 1 < max_attempts {
                    std::thread::sleep(Duration::from_millis(15 * (attempt as u64 + 1)));
                    continue;
                }
                return Err(plain(
                    "replace_file_atomically",
                    format!(
                        "rename {} -> {} failed ({err}); completed export preserved at {}",
                        tmp_path.display(),
                        final_path.display(),
                        tmp_path.display(),
                    ),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_export_path_keeps_directory_and_extension() {
        let dir = std::env::temp_dir().join(format!("editor-media-io-{}", std::process::id()));
        let final_path = dir.join("master.mp4");
        let tmp = temp_export_path(&final_path).unwrap();
        assert_eq!(tmp.parent(), final_path.parent());
        assert_eq!(tmp.extension().and_then(|e| e.to_str()), Some("mp4"));
        assert_ne!(tmp, final_path);
        assert!(
            tmp.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".master.export-tmp-"))
        );
    }

    #[test]
    fn replace_file_atomically_swaps_existing_master_without_pre_delete() {
        let dir = std::env::temp_dir().join(format!("editor-media-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let master = dir.join("deliverable.mp4");
        std::fs::write(&master, b"old-master").unwrap();

        let tmp = temp_export_path(&master).unwrap();
        std::fs::write(&tmp, b"new-master").unwrap();
        assert_eq!(std::fs::read(&master).unwrap(), b"old-master");

        replace_file_atomically(&tmp, &master).unwrap();
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&master).unwrap(), b"new-master");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn create_transactional_preserves_existing_master_on_cancel_and_swaps_on_finish() {
        use crate::encode::{EncodeBackend, EncodeSettings, VideoEncoder};
        use editor_types::{AlphaMode, ColorInfo, Matrix, Primaries, Range, Rational, Transfer};

        let dir =
            std::env::temp_dir().join(format!("editor-media-transactional-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let master = dir.join("master.mp4");
        std::fs::write(&master, b"keep-previous-master").unwrap();

        let settings = EncodeSettings {
            backend: EncodeBackend::Software,
            codec: EncodeCodec::Av1,
            width: 64,
            height: 64,
            frame_rate: Rational::new(30, 1).unwrap(),
            bit_rate: 500_000,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
            gop_size: None,
            max_b_frames: None,
            audio: None,
        };

        assert!(
            VideoEncoder::create_transactional(&master, &settings, None, AlphaMode::None, false)
                .is_err()
        );
        assert_eq!(std::fs::read(&master).unwrap(), b"keep-previous-master");

        let enc =
            VideoEncoder::create_transactional(&master, &settings, None, AlphaMode::None, true)
                .unwrap();
        assert_eq!(std::fs::read(&master).unwrap(), b"keep-previous-master");
        enc.cancel();
        assert_eq!(std::fs::read(&master).unwrap(), b"keep-previous-master");
        let left_tmps: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
            .collect();
        assert!(left_tmps.is_empty(), "temp file must be deleted on cancel");

        let mut enc2 =
            VideoEncoder::create_transactional(&master, &settings, None, AlphaMode::None, true)
                .unwrap();
        let rgba = vec![0.25_f32; 64 * 64 * 4];
        enc2.send_rgba_f32(&rgba, 64, 64, 0, AlphaMode::None)
            .unwrap();
        let summary = enc2.finish().unwrap();
        assert_eq!(summary.path, master);
        assert!(summary.bytes > 0);
        assert_ne!(std::fs::read(&master).unwrap(), b"keep-previous-master");
        let left_tmps: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
            .collect();
        assert!(left_tmps.is_empty(), "no temp files remain after commit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_file_atomically_preserves_completed_temp_file_when_rename_fails() {
        use crate::encode::{EncodeBackend, EncodeSettings, VideoEncoder};
        use editor_types::{AlphaMode, ColorInfo, Matrix, Primaries, Range, Rational, Transfer};

        let dir =
            std::env::temp_dir().join(format!("editor-media-preserve-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let blocked_dest = dir.join("blocked.mp4");
        std::fs::create_dir_all(&blocked_dest).unwrap();
        std::fs::write(blocked_dest.join("sentinel"), b"keep").unwrap();

        let raw_tmp = temp_export_path(&blocked_dest).unwrap();
        std::fs::write(&raw_tmp, b"finished-bytes").unwrap();
        let err = replace_file_atomically(&raw_tmp, &blocked_dest).unwrap_err();
        assert!(err.message.contains(&raw_tmp.display().to_string()));
        assert_eq!(std::fs::read(&raw_tmp).unwrap(), b"finished-bytes");
        let _ = std::fs::remove_file(&raw_tmp);

        let settings = EncodeSettings {
            backend: EncodeBackend::Software,
            codec: EncodeCodec::Av1,
            width: 64,
            height: 64,
            frame_rate: Rational::new(30, 1).unwrap(),
            bit_rate: 500_000,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
            gop_size: None,
            max_b_frames: None,
            audio: None,
        };
        let mut enc = VideoEncoder::create_transactional(
            &blocked_dest,
            &settings,
            None,
            AlphaMode::None,
            true,
        )
        .unwrap();
        let rgba = vec![0.25_f32; 64 * 64 * 4];
        enc.send_rgba_f32(&rgba, 64, 64, 0, AlphaMode::None)
            .unwrap();
        let finish_err = enc.finish().unwrap_err();
        assert!(finish_err.message.contains("preserved at"));
        let preserved: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
            .collect();
        assert_eq!(preserved.len(), 1);
        assert!(std::fs::metadata(preserved[0].path()).unwrap().len() > 0);
        assert!(
            finish_err
                .message
                .contains(&preserved[0].path().display().to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
