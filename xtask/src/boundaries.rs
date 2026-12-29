use super::{Path, PathBuf, Value, private_refs};

pub const NETWORK_CRATES: &[&str] = &[
    "ureq",
    "reqwest",
    "hyper",
    "curl",
    "isahc",
    "attohttpc",
    "surf",
    "native-tls",
    "rustls",
];
pub const PLATFORM_CRATES: &[&str] = &[
    "objc2",
    "windows",
    "wgpu-hal",
    "core-foundation",
    "metal",
    "io-surface",
    "core-video",
];
pub const PLATFORM_TOKENS: &[&str] = &[
    "objc2",
    "wgpu_hal",
    "IOSurface",
    "CVPixelBuffer",
    "CVMetalTexture",
    "MTLTexture",
    "MTLDevice",
    "windows::",
    "ID3D12",
    "ID3D11",
    "HANDLE",
];
pub const PRESENTATION_TOKENS: &[&str] = &[
    "IOSurfaceRef",
    "CreateSharedHandle",
    "sharedTexture",
    "ntHandle",
];

pub const MAX_MUTABLE_STATIC_ALLOWLIST: usize = 29;
pub const MUTABLE_STATIC_ALLOWLIST: &[(&str, &str)] = &[
    (
        "crates/editor-audio-host/src/host.rs",
        "static NEXT_SHM_ID: AtomicU64",
    ),
    (
        "crates/editor-plugins/src/ofx/host.rs",
        "static NEXT_SHM_ID: AtomicU64",
    ),
    ("crates/editor-vision/src/runtime.rs", "static ENVIRONMENT:"),
    ("crates/editor-vision/src/runtime.rs", "static INIT:"),
    ("crates/editor-bridge/src/lib.rs", "static REG:"),
    ("crates/editor-bridge/src/media_tasks.rs", "static JOBS:"),
    (
        "crates/editor-bridge/src/media_tasks.rs",
        "static NEXT_THUMB_TMP_SEQ: AtomicU64",
    ),
    (
        "crates/editor-bridge/src/export_jobs.rs",
        "static EXPORT_JOBS:",
    ),
    ("crates/editor-bridge/src/roto.rs", "static REG:"),
    ("crates/editor-bridge/src/plugins.rs", "static OFX_HOST:"),
    ("crates/editor-bridge/src/transcribe.rs", "static JOBS:"),
    (
        "crates/editor-bridge/src/export_jobs.rs",
        "static NEXT_EXPORT_ID: AtomicUsize",
    ),
    (
        "crates/editor-media/src/thumbnail.rs",
        "static NEXT_TMP_SEQ: AtomicU64",
    ),
    ("crates/editor-media/src/decode.rs", "static LIVE_DECODERS:"),
    ("crates/editor-media/src/decode.rs", "static CHECK:"),
    (
        "crates/editor-gpu/src/interop/mod.rs",
        "static LIVE_LEASES: AtomicUsize",
    ),
    (
        "crates/editor-gpu/src/compositing/mod.rs",
        "static NEXT_PICTURE_ID: AtomicU64",
    ),
    (
        "crates/editor-gpu/src/interop/d3d11.rs",
        "static DECODER_DEVICE: Mutex<Option<DecoderDevice>>",
    ),
    ("crates/editor-gpu/src/device.rs", "static ADAPTER:"),
    ("crates/editor-gpu/src/device.rs", "static SHARED:"),
    (
        "crates/editor-gpu/src/pool.rs",
        "static NEXT_POOL_ID: AtomicU64",
    ),
    (
        "crates/editor-engine/src/text.rs",
        "static WARNED: OnceLock<Mutex<HashSet<String>>>",
    ),
    (
        "crates/editor-engine/src/fonts.rs",
        "static BOOK: OnceLock<BundledFontBook>",
    ),
    ("crates/editor-engine/src/scene/look.rs", "static CACHE:"),
    (
        "crates/editor-engine/src/playback/mod.rs",
        "static LIVE_THREADS: AtomicUsize",
    ),
    (
        "crates/editor-engine/src/playback/kits.rs",
        "static PARKED_KITS: Mutex<ParkedKits>",
    ),
    (
        "crates/editor-engine/src/proxy.rs",
        "static NEXT_PROXY_TMP_SEQ: AtomicU64",
    ),
    (
        "crates/editor-engine/src/render_graph/plugins.rs",
        "static SHARED_PLUGIN_POOLS:",
    ),
    ("crates/editor-engine/src/disk_cache.rs", "static REGISTRY:"),
];

/// The modules of `editor-core`, `editor-engine` and `editor-gpu` that may hold `serde_json::Value` (besides an
/// `interchange` module): each decodes JSON that arrives from outside and hands typed values inward.
pub const JSON_VALUE_BOUNDARIES: &[&str] = &[
    // Reads and writes the project document and applies the editor's JSON patches to it.
    "crates/editor-core/src/project/io.rs",
    // Submodules and tests of `project/io` (they read/write project JSON, patches, and tests).
    "crates/editor-core/src/project/io/",
    // That module's tests: they feed it documents and read back the JSON it writes.
    "crates/editor-core/src/project/io/tests.rs",
    // Command JSON from the CLI and the bridge, before it decodes into `Command`.
    "crates/editor-core/src/commands/io.rs",
];

pub fn is_json_value_boundary(rel_file: &str) -> bool {
    JSON_VALUE_BOUNDARIES.iter().any(|entry| {
        if entry.ends_with('/') {
            rel_file.starts_with(entry)
        } else {
            rel_file == *entry
        }
    }) || rel_file.contains("interchange")
}

pub fn check_platform_crates(
    name: &str,
    direct: &[&str],
    is_gate: bool,
    allowed_note: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for d in direct {
        let platform = PLATFORM_CRATES
            .iter()
            .any(|c| d.starts_with(c) || d.contains(c));
        if platform && !(name == "editor-gpu" || is_gate) {
            problems.push(format!(
                "{name} depends directly on the platform crate {d} ({allowed_note})"
            ));
        }
    }
    problems
}

pub fn check_napi_deps(name: &str, direct: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for d in direct {
        if !matches!(
            name,
            "editor-bridge" | "editor-addon" | "editor-surface-table"
        ) && matches!(*d, "napi" | "napi-derive")
        {
            problems.push(format!(
                "{name} depends directly on {d} (allowed only in editor-bridge, editor-addon, and editor-surface-table)"
            ));
        }
    }
    problems
}

pub fn check_pkg_config_deps(name: &str, direct: &[&str], ffmpeg_script: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for d in direct {
        if d.contains("pkg-config") || d.contains("pkg_config") {
            problems.push(format!(
                "{name} uses {d}: FFmpeg comes only from {ffmpeg_script}"
            ));
        }
    }
    problems
}

/// Local inference: ONNX Runtime only in editor-vision, never with a build-time download feature (the runtime
/// comes from scripts/fetch-onnxruntime.sh); no HTTP client crate in the engine (it opens no sockets).
pub fn check_ort_and_network_deps(name: &str, deps: &[Value]) -> Vec<String> {
    let mut problems = Vec::new();
    for dep in deps {
        let d = dep["name"].as_str().unwrap();
        if d == "ort" || d == "ort-sys" {
            if name != "editor-vision" {
                problems.push(format!(
                    "{name} depends directly on {d} (allowed only in editor-vision)"
                ));
            }
            let features: Vec<&str> = dep["features"]
                .as_array()
                .map(|f| f.iter().filter_map(|x| x.as_str()).collect())
                .unwrap_or_default();
            if dep["uses_default_features"].as_bool().unwrap_or(true)
                || features
                    .iter()
                    .any(|f| matches!(*f, "download-binaries" | "fetch-models" | "copy-dylibs"))
            {
                problems.push(format!(
                    "{name} enables a download feature of {d}: ONNX Runtime comes only from scripts/fetch-onnxruntime.sh"
                ));
            }
        }
        if NETWORK_CRATES.contains(&d) {
            problems.push(format!(
                "{name} depends directly on the network crate {d} (downloads run in the desktop shell after a user action)"
            ));
        }
    }
    problems
}

pub fn check_editor_types_deps(name: &str, direct: &[&str]) -> Option<String> {
    (name == "editor-types" && !direct.is_empty())
        .then(|| format!("editor-types must depend on nothing, it depends on {direct:?}"))
}

pub fn check_path_deps(
    name: &str,
    deps: &[Value],
    allowed_root: &Path,
    outside_label: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for d in deps {
        if let Some(path) = d["path"].as_str()
            && !Path::new(path).starts_with(allowed_root)
        {
            problems.push(format!(
                "{name} depends by path on {path}, outside {outside_label} (rule 6)"
            ));
        }
    }
    problems
}

pub fn check_crate_includes(
    crate_dir: &Path,
    allowed_root: &Path,
    outside_label: &str,
) -> Vec<String> {
    let mut files: Vec<PathBuf> = ["src", "tests", "benches", "examples"]
        .iter()
        .flat_map(|sub| rust_files(&crate_dir.join(sub)))
        .collect();
    if crate_dir.join("build.rs").is_file() {
        files.push(crate_dir.join("build.rs"));
    }
    let mut problems = Vec::new();
    for file in files {
        let code = strip_comments_keep_strings(&std::fs::read_to_string(&file).unwrap());
        problems.extend(includes_outside(&file, &code, allowed_root, outside_label));
    }
    problems
}

pub fn check_unsafe_isolation(
    rel_file: &str,
    name: &str,
    code: &str,
    is_gate: bool,
    reason: &str,
) -> Option<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    let unsafe_ok = is_gate
        || name == "editor-ffmpeg-sys"
        || editor_rel.starts_with("crates/editor-media/src/decode")
        || editor_rel.starts_with("crates/editor-media/src/encode")
        || editor_rel.starts_with("crates/editor-media/src/audio")
        || editor_rel.starts_with("crates/editor-media/src/probe")
        || editor_rel.starts_with("crates/editor-media/src/index")
        || editor_rel.starts_with("crates/editor-media/src/thread")
        || editor_rel.starts_with("crates/editor-gpu/src/interop/")
        || editor_rel.starts_with("crates/editor-gpu/src/viewport/")
        || editor_rel.starts_with("crates/editor-surface-table/src/")
        || editor_rel == "crates/editor-color/src/ffi.rs"
        || editor_rel == "crates/editor-bridge/src/stack_guard.rs"
        || editor_rel.starts_with("crates/editor-audio-host/src/ffi/")
        || editor_rel.starts_with("crates/editor-audio-host/src/platform/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/ffi/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/platform/")
        || name == "xtask";
    let unsafe_code = code.replace("unsafe trait", "trait");
    (!unsafe_ok && has_word(&unsafe_code, "unsafe"))
        .then(|| format!("{rel_file} uses unsafe ({reason})"))
}

pub fn check_platform_tokens(rel_file: &str, name: &str, code: &str, is_gate: bool) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    let platform_ok = is_gate
        || editor_rel.starts_with("crates/editor-gpu/src/interop/")
        || editor_rel.starts_with("crates/editor-gpu/src/viewport/")
        || editor_rel.starts_with("crates/editor-surface-table/src/")
        || editor_rel.starts_with("crates/editor-audio-host/src/ffi/")
        || editor_rel.starts_with("crates/editor-audio-host/src/platform/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/ffi/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/platform/")
        || name == "xtask";
    if platform_ok {
        return Vec::new();
    }
    let platform_code = code.replace("std::os::windows::", "std::os::");
    let mut problems = Vec::new();
    for t in PLATFORM_TOKENS {
        if has_word(&platform_code, t) {
            problems.push(format!(
                "{rel_file} names the platform type {t} (allowed only in editor-gpu's interop/ and viewport/)"
            ));
        }
    }
    problems
}

pub fn check_presentation_tokens(
    rel_file: &str,
    name: &str,
    code: &str,
    is_gate: bool,
    note: &str,
) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    let presentation_ok = is_gate
        || editor_rel.starts_with("crates/editor-gpu/src/viewport/")
        || editor_rel.starts_with("crates/editor-surface-table/src/")
        || name == "xtask";
    if presentation_ok {
        return Vec::new();
    }
    let decoder_sharing = editor_rel == "crates/editor-gpu/src/interop/d3d11.rs";
    let mut problems = Vec::new();
    for t in PRESENTATION_TOKENS {
        if decoder_sharing && *t == "CreateSharedHandle" {
            continue;
        }
        if has_word(code, t) {
            problems.push(format!(
                "{rel_file} names the presentation handle {t} ({note})"
            ));
        }
    }
    problems
}

pub fn check_json_value_boundary(rel_file: &str, name: &str, code: &str) -> Option<String> {
    if !matches!(name, "editor-core" | "editor-engine" | "editor-gpu") {
        return None;
    }
    let value_boundary_ok = is_json_value_boundary(rel_file);
    let uses_json_value = code.contains("serde_json::Value")
        || (code.contains("serde_json") && has_word(code, "Value"));
    (!value_boundary_ok && uses_json_value).then(|| {
        format!(
            "{rel_file} uses serde_json::Value outside the JSON boundary modules (JSON_VALUE_BOUNDARIES, interchange)"
        )
    })
}

pub fn check_editor_core_purity(rel_file: &str, name: &str, code: &str) -> Vec<String> {
    if name != "editor-core" {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for forbidden in [
        "std::fs",
        "std::net",
        "std::process",
        "std::thread",
        "tokio",
        "async_std",
    ] {
        if code.contains(forbidden) {
            problems.push(format!(
                "{rel_file} uses `{forbidden}` (editor-core must stay pure)"
            ));
        }
    }
    problems
}

pub fn check_napi_tokens(rel_file: &str, name: &str, code: &str) -> Option<String> {
    (!matches!(
        name,
        "editor-bridge" | "editor-addon" | "editor-surface-table" | "xtask"
    ) && has_word(code, "napi"))
    .then(|| format!("{rel_file} references `napi` (allowed only in editor-bridge)"))
}

pub fn check_mutable_statics(rel_file: &str, code: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (idx, line) in code.lines().enumerate() {
        let trimmed = line.trim_start();
        let is_static_decl = trimmed.starts_with("static ")
            || trimmed.starts_with("pub static ")
            || trimmed.starts_with("pub(crate) static ");
        let is_static_mut = has_word(line, "static mut");
        let is_sync_static = is_static_decl
            && [
                "OnceLock", "LazyLock", "Mutex", "RwLock", "Atomic", "RefCell",
            ]
            .iter()
            .any(|tok| line.contains(tok));
        if is_static_mut || is_sync_static {
            let allowed = MUTABLE_STATIC_ALLOWLIST
                .iter()
                .any(|(f, sig)| rel_file == *f && line.contains(sig));
            if !allowed {
                problems.push(format!(
                    "{rel_file}:{} introduces mutable/synchronized static global outside allowlist",
                    idx + 1
                ));
            }
        }
    }
    problems
}

pub fn includes_outside(
    file: &Path,
    code: &str,
    allowed: &Path,
    outside_label: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for mac in ["include_str!", "include_bytes!", "include!"] {
        let mut rest = code;
        while let Some(at) = rest.find(mac) {
            let before = &rest[..at];
            let starts_word = before
                .chars()
                .last()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            rest = &rest[at + mac.len()..];
            if !starts_word {
                continue;
            }
            let args = rest
                .trim_start()
                .trim_start_matches(['(', '[', '{'])
                .trim_start();
            let shown = file.display();
            if args.starts_with("concat!(env!(\"OUT_DIR\")") {
                continue;
            }
            let Some(literal) = args.strip_prefix('"').and_then(|a| a.split('"').next()) else {
                problems.push(format!(
                    "{shown}: {mac} without a plain string path cannot be checked against rule 6"
                ));
                continue;
            };
            let mut resolved = PathBuf::new();
            for part in file.parent().unwrap().join(literal).components() {
                match part {
                    std::path::Component::ParentDir => {
                        resolved.pop();
                    }
                    std::path::Component::CurDir => {}
                    other => resolved.push(other),
                }
            }
            if !resolved.starts_with(allowed) {
                problems.push(format!(
                    "{shown}: {mac}(\"{literal}\") reaches {}, outside {outside_label} (rule 6)",
                    resolved.display()
                ));
            }
        }
    }
    problems
}

pub const ORIGINS: &[&str] = &["v2", "0.1.11", "freecut"];
pub const SOURCE_EXTENSIONS: &[&str] = &["rs", "ts", "tsx", "js", "mjs", "cjs", "wgsl", "sh"];

pub fn origin_entries(manifest: &str) -> Vec<(String, String)> {
    manifest
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 4 {
                return None;
            }
            let path = cells[1].strip_prefix('`')?.strip_suffix('`')?;
            let origin = cells[2].strip_prefix('`')?.strip_suffix('`')?;
            if ORIGINS.contains(&path) {
                return None;
            }
            Some((path.to_string(), origin.to_string()))
        })
        .collect()
}

pub fn origin_of<'a>(entries: &'a [(String, String)], rel: &str) -> Option<&'a str> {
    entries
        .iter()
        .filter(|(path, _)| path == rel || (path.ends_with('/') && rel.starts_with(path.as_str())))
        .max_by_key(|(path, _)| path.len())
        .map(|(_, origin)| origin.as_str())
}

pub fn script_problems(root: &Path, dirs: &[&str]) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["node_modules", "out", "target", "dist", "pkg"].contains(&name.as_str()) {
                    walk(&path, out);
                }
            } else if [".mjs", ".js", ".ts", ".tsx"]
                .iter()
                .any(|e| name.ends_with(e))
            {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for dir in dirs {
        walk(&root.join(dir), &mut files);
    }
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let Ok(code) = std::fs::read_to_string(&file) else {
            continue;
        };
        if imports_a_path(&code) {
            problems.push(format!(
                "{} imports a module by a path: use pathToFileURL(...).href (rule 8: Windows reads C: as a URL scheme)",
                file.strip_prefix(root).unwrap().display()
            ));
        }
    }
    problems
}

pub fn imports_a_path(code: &str) -> bool {
    let flat: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    flat.contains("import(path.join(")
        || flat.contains("import(join(")
        || flat.contains("import(path.resolve(")
}

pub fn origin_problems(root: &Path) -> Vec<String> {
    origin_problems_in(
        root,
        Some(&["crates", "desktop", "scripts", "xtask"]),
        "",
        "which is not an approved origin (rule 7)",
    )
}

pub fn origin_problems_in(
    editor_root: &Path,
    subdirs: Option<&[&str]>,
    prefix: &str,
    unapproved_reason: &str,
) -> Vec<String> {
    let manifest_path = editor_root.join("ORIGINS.md");
    let Ok(manifest) = std::fs::read_to_string(&manifest_path) else {
        return vec![format!("{prefix}ORIGINS.md is missing (rule 7)")];
    };
    let entries = origin_entries(&manifest);
    let mut problems = Vec::new();
    for (path, origin) in &entries {
        if !ORIGINS.contains(&origin.as_str()) {
            problems.push(format!(
                "{prefix}ORIGINS.md gives `{path}` the origin `{origin}`, {unapproved_reason}"
            ));
        }
    }
    let mut stack = match subdirs {
        Some(dirs) => dirs
            .iter()
            .map(|d| editor_root.join(d))
            .filter(|d| d.is_dir())
            .collect::<Vec<_>>(),
        None => vec![editor_root.to_path_buf()],
    };
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "node_modules"
                    && name != "target"
                    && name != "dist"
                    && name != "out"
                    && name != "vendor"
                    && !name.starts_with('.')
                {
                    stack.push(path);
                }
                continue;
            }
            let source = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| SOURCE_EXTENSIONS.contains(&e));
            if !source {
                continue;
            }
            let rel = path
                .strip_prefix(editor_root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if origin_of(&entries, &rel).is_none() {
                problems.push(format!(
                    "{prefix}{rel} has no entry in {prefix}ORIGINS.md (rule 7: say where it comes from)"
                ));
            }
        }
    }
    problems
}

pub fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(rust_files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    out
}

pub fn strip_comments_keep_strings(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let mut in_str = false;
        let mut prev = '\0';
        let chars: Vec<char> = line.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if !in_str && c == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if c == '"' && prev != '\\' {
                in_str = !in_str;
            }
            out.push(c);
            prev = c;
        }
        out.push('\n');
    }
    out
}

pub fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let mut in_str = false;
        let mut prev = '\0';
        let mut kept = String::new();
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if !in_str && c == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if c == '"' && prev != '\\' {
                in_str = !in_str;
                kept.push('"');
            } else if !in_str {
                kept.push(c);
            }
            prev = c;
            i += 1;
        }
        out.push_str(&kept);
        out.push('\n');
    }
    out
}

pub fn has_word(code: &str, token: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut start = 0;
    while let Some(pos) = code[start..].find(token) {
        let at = start + pos;
        let before = code[..at].chars().next_back();
        let after = code[at + token.len()..].chars().next();
        let first_ident = token.chars().next().is_some_and(ident);
        let last_ident = token.chars().last().is_some_and(ident);
        let ok_before = !first_ident || before.is_none_or(|c| !ident(c));
        let ok_after = !last_ident || after.is_none_or(|c| !ident(c));
        if ok_before && ok_after {
            return true;
        }
        start = at + token.len();
    }
    false
}

pub const MAX_BRAND_ALLOWLIST: usize = 1;
pub const BRAND_ALLOWLIST: &[&str] = &["README.md"];

pub fn leak_problems(root: &Path) -> Vec<String> {
    let lgpl = concat!("GNU Lesser General ", "Public License");
    let downstream_brand = concat!("drone", "clean");
    let files = match private_refs::listed_files(root) {
        Ok(files) => files,
        Err(e) => return vec![format!("cannot list the files to check for leaks: {e}")],
    };
    let mut problems = Vec::new();
    for rel in files {
        let Ok(text) = std::fs::read_to_string(root.join(&rel)) else {
            continue;
        };
        if !BRAND_ALLOWLIST.contains(&rel.as_str()) {
            if text.contains(lgpl) {
                problems.push(format!("{rel} contains LGPL licence notice ({lgpl})"));
            }
            for (idx, line) in text.lines().enumerate() {
                if line.to_ascii_lowercase().contains(downstream_brand) {
                    problems.push(format!(
                        "{rel}:{} contains downstream brand reference outside allowlist",
                        idx + 1
                    ));
                }
            }
        }
    }
    problems
}

pub fn brand_problems(editor_root: &Path) -> Vec<String> {
    let downstream_brand = concat!("drone", "clean");
    let mut stack = vec![editor_root.to_path_buf()];
    let mut problems = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["node_modules", "target", "dist", "out", "pkg"].contains(&name.as_str())
                    && (!name.starts_with('.') || name == ".agents")
                {
                    stack.push(path);
                }
                continue;
            }
            let rel = path
                .strip_prefix(editor_root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if BRAND_ALLOWLIST.contains(&rel.as_str()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (idx, line) in text.lines().enumerate() {
                if line.to_ascii_lowercase().contains(downstream_brand) {
                    problems.push(format!(
                        "video-editor/{rel}:{} contains downstream brand reference outside the explicit IPC/legal allowlist",
                        idx + 1
                    ));
                }
            }
        }
    }
    problems.sort();
    problems
}
