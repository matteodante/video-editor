//! Offline model and runtime discovery for a standalone binary, packaged app bundles, and dev checkouts.
use editor_engine::transcript::{ModelStore, TranscriptionRequest, find_manifest};
use std::path::{Path, PathBuf};

const ONNX_PLATFORM_DIRS: &[&str] = &["macos-arm64", "windows-x64", "linux-x64"];

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn onnx_library_name() -> String {
    format!(
        "{}onnxruntime{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    )
}

fn user_data() -> Option<PathBuf> {
    if let Some(dir) = env_path("EDITOR_USER_DATA") {
        return Some(dir);
    }
    let base = if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library/Application Support")
    } else if cfg!(windows) {
        env_path("APPDATA").or_else(|| std::env::home_dir().map(|d| d.join("AppData/Roaming")))?
    } else {
        env_path("XDG_CONFIG_HOME").or_else(|| std::env::home_dir().map(|d| d.join(".config")))?
    };
    Some(base.join(env_path("EDITOR_APP_TITLE").unwrap_or_else(|| "Video Editor".into())))
}

fn push_unique(roots: &mut Vec<PathBuf>, path: PathBuf) {
    if !roots.contains(&path) {
        roots.push(path);
    }
}

fn exe_dir(exe: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    canonical.parent().map(Path::to_path_buf)
}

fn bundled(bin: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    push_unique(&mut roots, bin.to_owned());
    push_unique(&mut roots, bin.join("resources"));
    if let Some(parent) = bin.parent() {
        push_unique(&mut roots, parent.to_owned());
        push_unique(&mut roots, parent.join("resources"));
        if bin.ends_with("MacOS") {
            push_unique(&mut roots, parent.join("Resources"));
        }
        // Packaged macOS and Windows apps place `editor[.exe]` at
        // `<Resources|resources>/app/bin/editor[.exe]` with `onnxruntime/` and `models/`
        // two levels up at `<Resources|resources>/`.
        if let Some(grandparent) = parent.parent() {
            push_unique(&mut roots, grandparent.to_owned());
            push_unique(&mut roots, grandparent.join("resources"));
            push_unique(&mut roots, grandparent.join("Resources"));
        }
    }
    // Dev repo layout (`target/{debug,release}/editor`): walk ancestors up to repo root(s)
    // for `vendor/` (holding `vendor/models` and `vendor/onnxruntime/<platform>`).
    for ancestor in bin.ancestors().take(6) {
        let vendor = ancestor.join("vendor");
        if vendor.is_dir() {
            push_unique(&mut roots, vendor);
        }
    }
    roots
}

fn model_candidates(
    roots: &[PathBuf],
    explicit: Option<PathBuf>,
    user_data_dir: Option<PathBuf>,
) -> Vec<PathBuf> {
    if let Some(root) = explicit {
        vec![root]
    } else {
        let mut dirs = Vec::new();
        for root in user_data_dir.into_iter().chain(roots.iter().cloned()) {
            push_unique(&mut dirs, root.join("models"));
        }
        dirs
    }
}

fn find_runtime(roots: &[PathBuf], explicit: Option<PathBuf>, library: &str) -> Option<PathBuf> {
    explicit
        .or_else(|| {
            roots
                .iter()
                .flat_map(|p| {
                    let mut paths = Vec::with_capacity(ONNX_PLATFORM_DIRS.len() + 2);
                    paths.push(p.join("onnxruntime").join(library));
                    for platform in ONNX_PLATFORM_DIRS {
                        paths.push(p.join("onnxruntime").join(platform).join(library));
                    }
                    paths.push(p.join(library));
                    paths
                })
                .find(|p| p.is_file())
        })
        .filter(|p| p.is_file())
}

pub(super) fn transcription(
    media: &Path,
    model_id: &str,
    models: Option<PathBuf>,
    runtime: Option<PathBuf>,
    language: Option<String>,
    allow_over_budget: bool,
) -> Result<TranscriptionRequest, String> {
    let model = find_manifest(model_id).ok_or_else(|| format!("unknown model `{model_id}`"))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe_dir(&exe).ok_or("cannot locate editor binary")?;
    let roots = bundled(&dir);
    let candidates = model_candidates(
        &roots,
        models.or_else(|| env_path("EDITOR_MODELS_DIR")),
        user_data(),
    );
    let Some(models) = candidates
        .iter()
        .find(|p| ModelStore::new(*p).status(model).installed)
    else {
        let dest = candidates
            .iter()
            .map(|p| p.join(model.id).display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let files = model
            .files
            .iter()
            .map(|file| format!("{} -> {}", file.url, file.name))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "{} is missing or incomplete. Download it in the desktop app's transcription panel or place the following files directly in <root>/{model_id} and pass --models <root>. Checked: {dest}. Run transcribe before captions, which requires the transcript JSON.\n{files}",
            model.label
        ));
    };
    let library = onnx_library_name();
    let runtime = find_runtime(
        &roots,
        runtime.or_else(|| env_path("EDITOR_ONNXRUNTIME_PATH")),
        &library,
    )
    .ok_or_else(|| {
        format!(
            "ONNX Runtime missing. Install onnxruntime/{library} in the app resources or pass --runtime <library> (EDITOR_ONNXRUNTIME_PATH)."
        )
    })?;
    Ok(TranscriptionRequest {
        media: media.to_owned(),
        model,
        models_root: models.clone(),
        runtime,
        language,
        allow_over_budget,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "editor-resources-{tag}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup_packaged_bundle(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let resources = root.join("App.app/Contents/Resources");
        let bin = resources.join("app/bin");
        let ort_dir = resources.join("onnxruntime");
        let models_dir = resources.join("models");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&ort_dir).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();

        let exe = bin.join(format!("editor{}", std::env::consts::EXE_SUFFIX));
        let lib = ort_dir.join(onnx_library_name());
        let model_file = models_dir.join("whisper-small-q8.onnx");
        std::fs::write(&exe, b"bin").unwrap();
        std::fs::write(&lib, b"ort").unwrap();
        std::fs::write(&model_file, b"model").unwrap();
        (exe, lib, model_file)
    }

    #[test]
    fn discovers_packaged_app_resources_two_levels_above_bin() {
        let tmp = Scratch::new("packaged");
        let (exe, lib, model_file) = setup_packaged_bundle(&tmp.0);

        let dir = exe_dir(&exe).unwrap();
        let roots = bundled(&dir);
        let found_runtime = find_runtime(&roots, None, &onnx_library_name()).unwrap();
        assert_eq!(
            std::fs::canonicalize(&found_runtime).unwrap(),
            std::fs::canonicalize(&lib).unwrap()
        );

        let candidates = model_candidates(&roots, None, None);
        let found_models = candidates
            .iter()
            .find(|dir| dir.join("whisper-small-q8.onnx").is_file())
            .expect("models dir discovered two levels above app/bin");
        assert_eq!(
            std::fs::canonicalize(found_models.join("whisper-small-q8.onnx")).unwrap(),
            std::fs::canonicalize(&model_file).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn discovers_packaged_app_resources_through_symlinked_binary() {
        let tmp = Scratch::new("symlink");
        let (exe, lib, model_file) = setup_packaged_bundle(&tmp.0);

        let link_dir = tmp.0.join("usr-local/bin");
        std::fs::create_dir_all(&link_dir).unwrap();
        let link = link_dir.join("editor");
        std::os::unix::fs::symlink(&exe, &link).unwrap();

        let dir = exe_dir(&link).unwrap();
        let roots = bundled(&dir);
        let found_runtime = find_runtime(&roots, None, &onnx_library_name()).unwrap();
        assert_eq!(
            std::fs::canonicalize(&found_runtime).unwrap(),
            std::fs::canonicalize(&lib).unwrap()
        );

        let candidates = model_candidates(&roots, None, None);
        let found_models = candidates
            .iter()
            .find(|dir| dir.join("whisper-small-q8.onnx").is_file())
            .expect("models dir discovered through symlinked editor binary");
        assert_eq!(
            std::fs::canonicalize(found_models.join("whisper-small-q8.onnx")).unwrap(),
            std::fs::canonicalize(&model_file).unwrap()
        );
    }

    #[test]
    fn discovers_dev_repo_vendor_onnxruntime_and_models_from_target_dir() {
        let tmp = Scratch::new("dev-vendor");
        let bin = tmp.0.join("repo/target/debug");
        let platform = if cfg!(target_os = "macos") {
            "macos-arm64"
        } else if cfg!(windows) {
            "windows-x64"
        } else {
            "linux-x64"
        };
        let ort_dir = tmp.0.join("repo/vendor/onnxruntime").join(platform);
        let models_dir = tmp.0.join("repo/vendor/models");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&ort_dir).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();

        let exe = bin.join(format!("editor{}", std::env::consts::EXE_SUFFIX));
        let lib = ort_dir.join(onnx_library_name());
        let model_file = models_dir.join("whisper-small-q8.onnx");
        std::fs::write(&exe, b"bin").unwrap();
        std::fs::write(&lib, b"ort").unwrap();
        std::fs::write(&model_file, b"model").unwrap();

        let dir = exe_dir(&exe).unwrap();
        let roots = bundled(&dir);
        let found_runtime = find_runtime(&roots, None, &onnx_library_name()).unwrap();
        assert_eq!(
            std::fs::canonicalize(&found_runtime).unwrap(),
            std::fs::canonicalize(&lib).unwrap()
        );

        let candidates = model_candidates(&roots, None, None);
        assert!(
            candidates
                .iter()
                .any(|dir| dir.join("whisper-small-q8.onnx").is_file()),
            "vendor/models must be discovered from target/debug/editor"
        );
    }
}
