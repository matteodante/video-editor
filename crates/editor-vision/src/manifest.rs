//! Models pinned by URL, byte size and SHA-256, and the folder they are installed in.
//!
//! Nothing here opens a socket. [`ModelStore::install`] takes the fetch as a closure that writes one file into a
//! `.part` path; the store then checks size and SHA-256 and renames the file into place, or deletes it and refuses.
//! A caller runs `install` only when the user asks for the model; nothing installs or downloads on its own.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::VisionError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifest {
    pub id: &'static str,
    pub label: &'static str,
    /// Who published these exact files, and the revision.
    pub source: &'static str,
    pub licence: &'static str,
    pub files: &'static [ModelFile],
    /// Measured peak memory footprint of a whole transcription with this model, less the decoded audio it held
    /// (see [`ModelManifest::reservation_bytes`]). A measurement, not an estimate: where it was taken is noted on
    /// each manifest.
    pub peak_bytes: u64,
}

impl ModelManifest {
    pub fn download_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// Memory to reserve before transcribing `audio_seconds` of audio: the measured peak plus the decoded audio
    /// (16 kHz mono `f32`, 64 kB a second). Uses saturating arithmetic so corrupt huge container durations never
    /// overflow or wrap.
    pub fn reservation_bytes(&self, audio_seconds: f64) -> u64 {
        if audio_seconds.is_nan() || audio_seconds <= 0.0 {
            return self.peak_bytes;
        }
        if !audio_seconds.is_finite() {
            return u64::MAX;
        }
        let samples_f = (audio_seconds * f64::from(crate::provider::SAMPLE_RATE)).ceil();
        let samples = if !samples_f.is_finite() || samples_f >= u64::MAX as f64 {
            u64::MAX
        } else {
            samples_f as u64
        };
        let audio = samples.saturating_mul(std::mem::size_of::<f32>() as u64);
        self.peak_bytes.saturating_add(audio)
    }

    pub fn file(&self, name: &str) -> Option<&'static ModelFile> {
        self.files.iter().find(|f| f.name == name)
    }
}

const WHISPER_BASE_REV: &str = "27a07b4b52b3a4c5886134bb4320e93e1a4bbc7c";

macro_rules! whisper_base_url {
    ($path:literal) => {
        concat!(
            "https://huggingface.co/onnx-community/whisper-base/resolve/27a07b4b52b3a4c5886134bb4320e93e1a4bbc7c/",
            $path
        )
    };
}

/// OpenAI Whisper base (weights MIT), ONNX export by onnx-community (Apache-2.0), fp32 encoder and merged decoder.
pub const WHISPER_BASE: ModelManifest = ModelManifest {
    id: "whisper-base",
    label: "Whisper Base",
    source: "huggingface.co/onnx-community/whisper-base",
    licence: "MIT (OpenAI Whisper weights); Apache-2.0 (onnx-community ONNX export)",
    files: &[
        ModelFile {
            name: "encoder_model.onnx",
            url: whisper_base_url!("onnx/encoder_model.onnx"),
            sha256: "a9f3b752833b49e880dec91ee5b6d936112be7c3ea07c221024ba493439f46fe",
            bytes: 82_468_078,
        },
        ModelFile {
            name: "decoder_model_merged.onnx",
            url: whisper_base_url!("onnx/decoder_model_merged.onnx"),
            sha256: "514903744bb1b45803ec571af99b31110491c6f77b0a154825866995fb124b73",
            bytes: 208_521_528,
        },
        ModelFile {
            name: "vocab.json",
            url: whisper_base_url!("vocab.json"),
            sha256: "50d6a919f0a0601d56a04eb583c780d18553aa388254ba3158eb6a00f13e2c1a",
            bytes: 1_036_584,
        },
        ModelFile {
            name: "generation_config.json",
            url: whisper_base_url!("generation_config.json"),
            sha256: "61070cf8de25b1e9256e8e102ded49d8d24a8369ed36ef84fdf21549e68125a0",
            bytes: 3_832,
        },
        ModelFile {
            name: "config.json",
            url: whisper_base_url!("config.json"),
            sha256: "f4d0608f7d918166da7edb3e188de5ef1bfe70d9802e785d271fd88111e9cf4b",
            bytes: 2_243,
        },
    ],
    // macOS machine (Apple M4, 16 GB), CPU execution provider, 8 intra-op threads, 300 s of one English reader,
    // 2026-12-10: peak footprint 1,176,962,848 B (highest of 3 cold runs), less 300 s of decoded audio
    // (19,200,000 B). Not measured on Windows.
    peak_bytes: 1_157_762_848,
};

/// Every model the app can offer, in display order.
pub const MANIFESTS: &[&ModelManifest] = &[&WHISPER_BASE];

pub fn find_manifest(id: &str) -> Option<&'static ModelManifest> {
    MANIFESTS.iter().copied().find(|m| m.id == id)
}

/// Revision pinned in the Whisper base URLs (kept for reports and the notices file).
pub fn whisper_base_revision() -> &'static str {
    WHISPER_BASE_REV
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub id: &'static str,
    pub label: &'static str,
    pub installed: bool,
    pub missing: Vec<&'static str>,
    pub download_bytes: u64,
    pub installed_bytes: u64,
    pub path: PathBuf,
}

/// The folder models live in: `<root>/<model id>/<file name>`.
#[derive(Clone, Debug)]
pub struct ModelStore {
    root: PathBuf,
}

impl ModelStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self, manifest: &ModelManifest) -> PathBuf {
        self.root.join(manifest.id)
    }

    pub fn file_path(&self, manifest: &ModelManifest, file: &ModelFile) -> PathBuf {
        self.dir(manifest).join(file.name)
    }

    pub fn part_path(&self, manifest: &ModelManifest, file: &ModelFile) -> PathBuf {
        self.dir(manifest).join(format!("{}.part", file.name))
    }

    /// Installed means every file is present with its pinned size (the hash was checked when it was installed).
    pub fn status(&self, manifest: &'static ModelManifest) -> ModelStatus {
        let mut missing = Vec::new();
        let mut installed_bytes = 0;
        for file in manifest.files {
            match fs::metadata(self.file_path(manifest, file)) {
                Ok(meta) if meta.is_file() && meta.len() == file.bytes => {
                    installed_bytes += meta.len()
                }
                _ => missing.push(file.name),
            }
        }
        ModelStatus {
            id: manifest.id,
            label: manifest.label,
            installed: missing.is_empty(),
            missing,
            download_bytes: manifest.download_bytes(),
            installed_bytes,
            path: self.dir(manifest),
        }
    }

    /// Paths of an installed model, or `ModelMissing` naming the first absent file.
    pub fn require(&self, manifest: &'static ModelManifest) -> Result<PathBuf, VisionError> {
        for file in manifest.files {
            match fs::metadata(self.file_path(manifest, file)) {
                Ok(meta) if meta.is_file() && meta.len() == file.bytes => {}
                _ => {
                    return Err(VisionError::ModelMissing {
                        model: manifest.id,
                        file: file.name,
                    });
                }
            }
        }
        Ok(self.dir(manifest))
    }

    /// Checks a downloaded `.part` file against its pinned size and SHA-256, then renames it into place. On a
    /// mismatch the `.part` file is deleted and nothing is installed.
    pub fn install_part(
        &self,
        manifest: &ModelManifest,
        file: &'static ModelFile,
    ) -> Result<(), VisionError> {
        let part = self.part_path(manifest, file);
        let actual = sha256_file(&part)?;
        let len = fs::metadata(&part)
            .map_err(|e| VisionError::io(&part, e))?
            .len();
        if actual != file.sha256 || len != file.bytes {
            let _ = fs::remove_file(&part);
            return Err(VisionError::ChecksumMismatch {
                file: file.name,
                expected: file.sha256,
                actual,
            });
        }
        let dest = self.file_path(manifest, file);
        fs::rename(&part, &dest).map_err(|e| VisionError::io(&dest, e))
    }

    /// Installs every missing file. `fetch(file, part_path)` must write the file's bytes to `part_path`; it is the
    /// only network access and is called once per missing file. Files already installed are skipped.
    pub fn install(
        &self,
        manifest: &'static ModelManifest,
        fetch: &mut dyn FnMut(&ModelFile, &Path) -> Result<(), VisionError>,
    ) -> Result<(), VisionError> {
        let dir = self.dir(manifest);
        fs::create_dir_all(&dir).map_err(|e| VisionError::io(&dir, e))?;
        let missing = self.status(manifest).missing;
        for file in manifest.files.iter().filter(|f| missing.contains(&f.name)) {
            let part = self.part_path(manifest, file);
            let _ = fs::remove_file(&part);
            if let Err(e) = fetch(file, &part) {
                let _ = fs::remove_file(&part);
                return Err(e);
            }
            self.install_part(manifest, file)?;
        }
        Ok(())
    }

    /// Deletes an installed model's folder. Returns whether anything was there.
    pub fn remove(&self, manifest: &ModelManifest) -> Result<bool, VisionError> {
        let dir = self.dir(manifest);
        if !dir.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&dir).map_err(|e| VisionError::io(&dir, e))?;
        Ok(true)
    }
}

pub fn sha256_file(path: &Path) -> Result<String, VisionError> {
    let mut f = fs::File::open(path).map_err(|e| VisionError::io(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| VisionError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 0xf) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    static TINY: ModelManifest = ModelManifest {
        id: "tiny-test",
        label: "Tiny",
        source: "test",
        licence: "test",
        files: &[ModelFile {
            name: "weights.onnx",
            url: "https://example.invalid/weights.onnx",
            // sha256("hello")
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            bytes: 5,
        }],
        peak_bytes: 0,
    };

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editor-vision-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn pinned_hashes_are_lowercase_sha256() {
        for m in MANIFESTS {
            for f in m.files {
                assert_eq!(f.sha256.len(), 64, "{}", f.name);
                assert!(
                    f.sha256
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                );
                assert!(f.url.starts_with("https://"), "{}", f.url);
                assert!(
                    f.url.contains(WHISPER_BASE_REV),
                    "{} is not pinned to a revision",
                    f.url
                );
            }
        }
    }

    #[test]
    fn verified_part_is_renamed_into_place() -> Result<(), VisionError> {
        let store = ModelStore::new(scratch("ok"));
        let mut calls = 0;
        store.install(&TINY, &mut |_, part| {
            calls += 1;
            fs::write(part, b"hello").map_err(|e| VisionError::io(part, e))
        })?;
        assert_eq!(calls, 1);
        assert!(store.status(&TINY).installed);
        assert!(!store.part_path(&TINY, &TINY.files[0]).exists());
        // Installed files are not fetched again.
        store.install(&TINY, &mut |_, _| {
            calls += 1;
            Ok(())
        })?;
        assert_eq!(calls, 1);
        assert!(store.remove(&TINY)?);
        assert!(!store.status(&TINY).installed);
        Ok(())
    }

    #[test]
    fn tampered_download_is_refused_and_deleted() {
        let store = ModelStore::new(scratch("bad"));
        let result = store.install(&TINY, &mut |_, part| {
            fs::write(part, b"hellp").map_err(|e| VisionError::io(part, e))
        });
        assert!(matches!(
            result,
            Err(VisionError::ChecksumMismatch {
                file: "weights.onnx",
                ..
            })
        ));
        assert!(!store.part_path(&TINY, &TINY.files[0]).exists());
        assert!(!store.file_path(&TINY, &TINY.files[0]).exists());
        assert!(matches!(
            store.require(&TINY),
            Err(VisionError::ModelMissing {
                model: "tiny-test",
                ..
            })
        ));
    }

    #[test]
    fn reservation_bytes_saturates_on_corrupt_or_non_finite_durations() {
        assert_eq!(WHISPER_BASE.reservation_bytes(0.0), WHISPER_BASE.peak_bytes);
        assert_eq!(
            WHISPER_BASE.reservation_bytes(-100.0),
            WHISPER_BASE.peak_bytes
        );
        assert_eq!(
            WHISPER_BASE.reservation_bytes(f64::NAN),
            WHISPER_BASE.peak_bytes
        );
        assert_eq!(
            WHISPER_BASE.reservation_bytes(f64::NEG_INFINITY),
            WHISPER_BASE.peak_bytes
        );
        assert_eq!(WHISPER_BASE.reservation_bytes(f64::INFINITY), u64::MAX);
        assert_eq!(WHISPER_BASE.reservation_bytes(1e30), u64::MAX);
        assert_eq!(WHISPER_BASE.reservation_bytes(f64::MAX), u64::MAX);
    }
}
