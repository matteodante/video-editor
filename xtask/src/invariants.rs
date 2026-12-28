use super::{Path, PathBuf, strip_cfg_test_items, strip_comments_keep_strings};

pub const MAX_FREECUT_FILENAME_ALLOWLIST: usize = 2;
pub const FREECUT_FILENAME_ALLOWLIST: &[&str] = &[
    "desktop/packages/editor-ui/src/features/project-bundle/services/json-import-service.ts",
    "desktop/packages/editor-ui/src/features/project-bundle/types/bundle.ts",
];

pub const STALE_SDK_MCP_TERMS: &[&str] =
    &["costCredits", "followCredits", "ShadowQuote", "gyroflow"];

const _: () = {
    assert!(FREECUT_FILENAME_ALLOWLIST.len() <= MAX_FREECUT_FILENAME_ALLOWLIST);
};

pub fn is_js_test_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.contains("/__tests__/")
        || lower.contains("/test-")
        || lower.contains("test-helpers")
        || [
            ".test.ts",
            ".test.tsx",
            ".test.js",
            ".test.jsx",
            ".test.mjs",
            ".test.cjs",
            ".spec.ts",
            ".spec.tsx",
            ".spec.js",
            ".spec.jsx",
            ".spec.mjs",
            ".spec.cjs",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

pub fn walk_files_with_exts(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if path.is_dir() {
            if !matches!(
                name_str,
                "node_modules" | "target" | "dist" | "out" | "vendor" | "pkg" | ".git"
            ) {
                walk_files_with_exts(&path, exts, out);
            }
        } else if exts.is_empty()
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
        {
            out.push(path);
        }
    }
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Rejects `.freecut.` filename leaks in `editor-ui/src/` outside the explicit legacy-import allowlist and tests.
pub fn check_freecut_filename_leaks(rel_file: &str, source: &str) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    if !editor_rel.starts_with("desktop/packages/editor-ui/src/")
        || is_js_test_path(editor_rel)
        || FREECUT_FILENAME_ALLOWLIST.contains(&editor_rel)
    {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        if line.to_ascii_lowercase().contains(".freecut.") {
            problems.push(format!(
                "{rel_file}:{} leaks '.freecut.' filename outside legacy-import allowlist (FREECUT_FILENAME_ALLOWLIST)",
                idx + 1
            ));
        }
    }
    problems
}

pub fn freecut_filename_leak_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for &rel in FREECUT_FILENAME_ALLOWLIST {
        if !ve_root.join(rel).is_file() {
            problems.push(format!(
                "{prefix}{rel} in FREECUT_FILENAME_ALLOWLIST no longer exists (remove stale entry)"
            ));
        }
    }
    let mut files = Vec::new();
    walk_files_with_exts(
        &ve_root.join("desktop/packages/editor-ui/src"),
        &["ts", "tsx", "js", "jsx", "mjs", "cjs", "json"],
        &mut files,
    );
    files.sort();
    for file in files {
        let Ok(rel_path) = file.strip_prefix(ve_root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        problems.extend(check_freecut_filename_leaks(
            &format!("{prefix}{rel}"),
            &source,
        ));
    }
    problems
}

/// Rejects retired cloud-credit and legacy stabilizer terms in non-test SDK reference and MCP server sources.
pub fn check_stale_sdk_mcp_terms(rel_file: &str, source: &str) -> Vec<String> {
    if is_js_test_path(rel_file) {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let lower = line.to_ascii_lowercase();
        for &term in STALE_SDK_MCP_TERMS {
            if lower.contains(&term.to_ascii_lowercase()) {
                problems.push(format!(
                    "{rel_file}:{} contains retired term `{term}` (keep SDK reference and MCP sources free of legacy cloud-credit/stabilizer names)",
                    idx + 1
                ));
            }
        }
    }
    problems
}

pub fn stale_sdk_mcp_reference_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let dirs = [
        "desktop/packages/editor-ui/src/studio/sdk/reference",
        "desktop/packages/mcp-server/src",
    ];
    let mut problems = Vec::new();
    let mut files = Vec::new();
    for dir in dirs {
        let full = ve_root.join(dir);
        if !full.is_dir() {
            problems.push(format!(
                "{prefix}{dir} directory is missing for stale SDK/MCP reference check"
            ));
            continue;
        }
        walk_files_with_exts(&full, &[], &mut files);
    }
    files.sort();
    for file in files {
        let Ok(rel_path) = file.strip_prefix(ve_root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        if is_js_test_path(&rel) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        problems.extend(check_stale_sdk_mcp_terms(
            &format!("{prefix}{rel}"),
            &source,
        ));
    }
    problems
}

/// Ensures Windows export routes through `EncodeBackend::WindowsAuto` instead of hardcoding NVENC only.
pub fn check_windows_export_backend(rel_file: &str, source: &str) -> Vec<String> {
    let stripped = strip_comments_keep_strings(source);
    let prod = strip_cfg_test_items(&stripped);
    let mut problems = Vec::new();
    if prod.contains("EncodeBackend::Nvenc") {
        problems.push(format!(
            "{rel_file} hardcodes `EncodeBackend::Nvenc` in production code (route Windows export through `EncodeBackend::WindowsAuto` for multi-vendor fallback)"
        ));
    }
    if !prod.contains("EncodeBackend::WindowsAuto") {
        problems.push(format!(
            "{rel_file} does not route Windows hardware export through `EncodeBackend::WindowsAuto`"
        ));
    }
    problems
}

pub fn windows_export_backend_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let rel = "crates/editor-engine/src/export/pipeline_windows.rs";
    match std::fs::read_to_string(ve_root.join(rel)) {
        Ok(source) => check_windows_export_backend(&format!("{prefix}{rel}"), &source),
        Err(err) => vec![format!("{prefix}{rel} cannot be read ({err})")],
    }
}

/// Checks whether a `disk_cache` occurrence at `pos` is a Rust struct field-init shorthand
/// (`ProjectSetup { ..., disk_cache, }` or `ProjectSetup { ..., disk_cache\n}`), excluding
/// `use ...::{..., disk_cache}` imports and function call arguments `foo(a, disk_cache, b)`.
fn is_struct_field_shorthand(bytes: &[u8], pos: usize, next_non_ws: Option<u8>) -> bool {
    if !matches!(next_non_ws, Some(b',' | b'}')) {
        return false;
    }
    let mut prev = pos;
    while prev > 0 && bytes[prev - 1].is_ascii_whitespace() {
        prev -= 1;
    }
    if prev == 0 || !matches!(bytes[prev - 1], b'{' | b',' | b']') {
        return false;
    }
    // Walk backwards to the enclosing opening delimiter and verify it is a struct `{`, not `(` or `::{`.
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut k = prev;
    while k > 0 {
        k -= 1;
        match bytes[k] {
            b')' => paren += 1,
            b'(' => {
                if paren == 0 {
                    return false;
                }
                paren -= 1;
            }
            b']' => bracket += 1,
            b'[' => {
                if bracket == 0 {
                    return false;
                }
                bracket -= 1;
            }
            b'}' => brace += 1,
            b'{' => {
                if brace == 0 {
                    let mut before = k;
                    while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                        before -= 1;
                    }
                    return before == 0 || bytes[before - 1] != b':';
                }
                brace -= 1;
            }
            _ => {}
        }
    }
    false
}

/// Ensures desktop playback keeps SSD `disk_cache` wired instead of regressing to `disk_cache: None`.
pub fn check_playback_disk_cache(rel_file: &str, source: &str) -> Vec<String> {
    let stripped = strip_comments_keep_strings(source);
    let prod = strip_cfg_test_items(&stripped);
    let bytes = prod.as_bytes();
    let n = bytes.len();
    let mut problems = Vec::new();
    let mut wired_count = 0usize;
    let mut search = 0;
    while let Some(rel_pos) = prod[search..].find("disk_cache") {
        let pos = search + rel_pos;
        search = pos + "disk_cache".len();
        if pos > 0 && is_ident(bytes[pos - 1]) {
            continue;
        }
        let mut i = pos + "disk_cache".len();
        if bytes.get(i).is_some_and(|&b| is_ident(b)) {
            continue;
        }
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b':') && bytes.get(i + 1) != Some(&b':') {
            i += 1;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if prod[i..].starts_with("None") && bytes.get(i + 4).is_none_or(|&b| !is_ident(b)) {
                let line = 1 + prod.as_bytes()[..pos]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count();
                problems.push(format!(
                    "{rel_file}:{line} hardcodes `disk_cache: None` (keep desktop SSD render cache wired)"
                ));
            } else if !prod[i..].starts_with("Option<") {
                wired_count += 1;
            }
        } else if is_struct_field_shorthand(bytes, pos, bytes.get(i).copied()) {
            wired_count += 1;
        }
    }
    if wired_count == 0 {
        problems.push(format!(
            "{rel_file} does not wire `disk_cache` in `ProjectSetup` (desktop SSD render cache must stay enabled)"
        ));
    }
    problems
}

pub fn playback_disk_cache_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let rel = "crates/editor-bridge/src/playback.rs";
    match std::fs::read_to_string(ve_root.join(rel)) {
        Ok(source) => check_playback_disk_cache(&format!("{prefix}{rel}"), &source),
        Err(err) => vec![format!("{prefix}{rel} cannot be read ({err})")],
    }
}

/// Runs all standalone `video-editor` workspace invariants.
pub fn workspace_invariant_problems(editor_root: &Path, editor_prefix: &str) -> Vec<String> {
    let mut problems = Vec::new();
    problems.extend(freecut_filename_leak_problems(editor_root, editor_prefix));
    problems.extend(stale_sdk_mcp_reference_problems(editor_root, editor_prefix));
    problems.extend(windows_export_backend_problems(editor_root, editor_prefix));
    problems.extend(playback_disk_cache_problems(editor_root, editor_prefix));
    problems
}
