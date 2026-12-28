use super::{
    Path, PathBuf, Value, has_word, rust_files, strip_comments, strip_comments_keep_strings,
};

pub const MAX_CREATE_TEXTURE_ALLOWLIST: usize = 19;
pub const CREATE_TEXTURE_ALLOWLIST: &[&str] = &[
    "crates/editor-engine/src/api.rs",
    "crates/editor-engine/src/export.rs",
    "crates/editor-engine/src/gop_cache.rs",
    "crates/editor-engine/src/playback/producer.rs",
    "crates/editor-engine/src/player.rs",
    "crates/editor-engine/src/pool.rs",
    "crates/editor-engine/src/proxy.rs",
    "crates/editor-engine/src/retime.rs",
    "crates/editor-engine/src/video.rs",
    "crates/editor-gpu/src/color.rs",
    "crates/editor-gpu/src/compositing/mod.rs",
    "crates/editor-gpu/src/effect_chain/data_cache.rs",
    "crates/editor-gpu/src/effects/blur.rs",
    "crates/editor-gpu/src/input_color.rs",
    "crates/editor-gpu/src/pool.rs",
    "crates/editor-gpu/src/scopes/mod.rs",
    "crates/editor-gpu/src/stage.rs",
    "crates/editor-gpu/src/transitions/mod.rs",
    "crates/editor-gpu/src/viewport/iosurface.rs",
];

pub fn create_texture_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    fn walk_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk_rs(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for dir in ["crates/editor-engine/src", "crates/editor-gpu/src"] {
        walk_rs(&ve_root.join(dir), &mut files);
    }
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let Ok(rel_path) = file.strip_prefix(ve_root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        if rel.ends_with("/tests.rs") || CREATE_TEXTURE_ALLOWLIST.contains(&rel.as_str()) {
            continue;
        }
        let Ok(code) = std::fs::read_to_string(&file) else {
            continue;
        };
        let prod = code.split("#[cfg(test)]").next().unwrap_or(&code);
        let stripped = strip_comments(prod);
        if stripped.contains(".create_texture(") {
            problems.push(format!(
                "{prefix}{rel} calls `.create_texture(` outside audited init/pool/upload modules"
            ));
        }
    }
    problems
}

/// The licences a dependency may carry (rule 11): permissive ones, which the AGPL-3.0-or-later and the Commercial
/// licence can both take in.
pub const PERMISSIVE_LICENCES: &[&str] = &[
    "MIT",
    "MIT-0",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "0BSD",
    "Apache-2.0",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "BSL-1.0",
    "CC0-1.0",
    "Unlicense",
];
/// The SPDX `WITH` exceptions that only add permissions to the licence they qualify.
pub const PERMISSIVE_EXCEPTIONS: &[&str] = &["LLVM-exception"];

pub const MAX_LICENCE_EXCEPTIONS: usize = 2;

/// Dependencies kept on purpose although the permissive licences cannot satisfy theirs, each with the reason. An entry
/// matches the crate name and its exact `license` field (`None`: the crate gives only a `license_file`), so a change of
/// licence fails the check again.
pub const LICENCE_EXCEPTIONS: &[(&str, Option<&str>, &str)] = &[
    (
        "cbindgen",
        Some("MPL-2.0"),
        "build-time header generator of dotlottie-rs, linked into no binary",
    ),
    (
        "option-ext",
        Some("MPL-2.0"),
        "unmodified file-level weak copyleft crate linked through dirs-sys, listed in THIRD_PARTY_NOTICES.md",
    ),
];

/// The `(name, version, license)` of every package outside the workspace that `roots` reach through cargo's resolve
/// graph: normal, build and dev edges (cargo resolves dev ones only from workspace members), on every platform.
pub fn dependency_closure<'a>(
    meta: &'a Value,
    roots: &[&'a str],
) -> Vec<(&'a str, &'a str, Option<&'a str>)> {
    let edges: std::collections::HashMap<&str, Vec<&str>> = meta["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| {
            let deps = node["dependencies"].as_array().unwrap();
            let deps = deps.iter().map(|d| d.as_str().unwrap()).collect();
            (node["id"].as_str().unwrap(), deps)
        })
        .collect();
    let members: Vec<&str> = meta["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut stack = roots.to_vec();
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            stack.extend(edges.get(id).into_iter().flatten());
        }
    }
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| {
            let id = p["id"].as_str().unwrap();
            seen.contains(id) && !members.contains(&id)
        })
        .map(|p| {
            let name = p["name"].as_str().unwrap();
            (name, p["version"].as_str().unwrap(), p["license"].as_str())
        })
        .collect()
}

/// Rule 11: each package's licence is satisfiable with the permissive licences alone, or the package is excused by
/// `LICENCE_EXCEPTIONS`.
pub fn licence_problems(packages: &[(&str, &str, Option<&str>)]) -> Vec<String> {
    let mut problems = Vec::new();
    for &(name, version, licence) in packages {
        if LICENCE_EXCEPTIONS
            .iter()
            .any(|&(n, l, _)| n == name && l == licence)
        {
            continue;
        }
        let problem = match licence {
            None => "has no `license` field, only a licence file".to_string(),
            Some(licence) => match permissive_licence(licence) {
                Ok(true) => continue,
                Ok(false) => {
                    format!("has the licence `{licence}`, which no permissive licence satisfies")
                }
                Err(err) => format!("has the licence `{licence}`, which does not parse ({err})"),
            },
        };
        problems.push(format!(
            "{name} {version} {problem} (rule 11: replace it, or add it to LICENCE_EXCEPTIONS with the reason)"
        ));
    }
    problems
}

/// Whether the SPDX expression `licence` is satisfied by the permissive licences alone: `OR` (and the legacy `/`)
/// needs one side, `AND` both, and `<licence> WITH <exception>` a permissive licence and a permissive exception.
/// `WITH` binds tighter than `AND`, and `AND` tighter than `OR`. An expression that does not parse is an error.
pub fn permissive_licence(licence: &str) -> Result<bool, String> {
    let spaced = licence
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let mut parser = SpdxParser {
        tokens: spaced.split_whitespace().collect(),
        at: 0,
    };
    let satisfied = parser.any()?;
    match parser.tokens.get(parser.at) {
        Some(token) => Err(format!("unexpected `{token}`")),
        None => Ok(satisfied),
    }
}

/// A recursive-descent reader of one SPDX licence expression, which evaluates it as it reads.
struct SpdxParser<'a> {
    tokens: Vec<&'a str>,
    at: usize,
}

impl<'a> SpdxParser<'a> {
    fn eat(&mut self, token: &str) -> bool {
        let hit = self.tokens.get(self.at) == Some(&token);
        self.at += usize::from(hit);
        hit
    }

    /// `a OR b OR ...`; both sides are always read, so a malformed right side is still an error.
    fn any(&mut self) -> Result<bool, String> {
        let mut satisfied = self.all()?;
        while self.eat("OR") {
            satisfied |= self.all()?;
        }
        Ok(satisfied)
    }

    /// `a AND b AND ...`.
    fn all(&mut self) -> Result<bool, String> {
        let mut satisfied = self.term()?;
        while self.eat("AND") {
            satisfied &= self.term()?;
        }
        Ok(satisfied)
    }

    /// `( expression )` or `licence [WITH exception]`.
    fn term(&mut self) -> Result<bool, String> {
        if self.eat("(") {
            let satisfied = self.any()?;
            return if self.eat(")") {
                Ok(satisfied)
            } else {
                Err("a `(` is never closed".into())
            };
        }
        let licence = self.identifier()?;
        let mut satisfied = PERMISSIVE_LICENCES
            .iter()
            .any(|l| l.eq_ignore_ascii_case(licence));
        if self.eat("WITH") {
            let exception = self.identifier()?;
            satisfied &= PERMISSIVE_EXCEPTIONS
                .iter()
                .any(|e| e.eq_ignore_ascii_case(exception));
        }
        Ok(satisfied)
    }

    fn identifier(&mut self) -> Result<&'a str, String> {
        match self.tokens.get(self.at) {
            None => Err("it ends where a licence is expected".into()),
            Some(&token) if matches!(token, "(" | ")" | "AND" | "OR" | "WITH") => {
                Err(format!("`{token}` where a licence is expected"))
            }
            Some(&token) => {
                self.at += 1;
                Ok(token)
            }
        }
    }
}

/// The `<NAME>_VERSION` and `<NAME>_SHA256` assignments of a sourced shell script, as `(variable, value)`.
pub fn shell_pins(script: &str) -> Vec<(&str, &str)> {
    script
        .lines()
        .filter_map(|line| {
            let (var, value) = line.trim().split_once('=')?;
            let pin = (var.ends_with("_VERSION") || var.ends_with("_SHA256"))
                && var
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            pin.then(|| (var, value.trim_matches('"')))
        })
        .collect()
}

/// Rule 12: every version and SHA-256 that `script` pins stands in `notices`, each SHA-256 on the line of its version,
/// so a pin bumped without its notice fails.
pub fn pin_problems(script: &str, notices: &str) -> Vec<String> {
    let pins = shell_pins(script);
    if pins.is_empty() {
        return vec!["ocio-libs.sh pins no `<NAME>_VERSION` or `<NAME>_SHA256` (rule 12)".into()];
    }
    let mut problems = Vec::new();
    for &(var, value) in &pins {
        if !has_word(notices, value) {
            problems.push(format!(
                "THIRD_PARTY_NOTICES.md lacks {var}={value} of ocio-libs.sh (rule 12)"
            ));
        }
    }
    for &(var, sha) in &pins {
        let Some(name) = var.strip_suffix("_SHA256") else {
            continue;
        };
        let version_var = format!("{name}_VERSION");
        if let Some(&(_, version)) = pins.iter().find(|(v, _)| *v == version_var)
            && has_word(notices, sha)
            && has_word(notices, version)
            && !notices
                .lines()
                .any(|line| has_word(line, sha) && has_word(line, version))
        {
            problems.push(format!(
                "THIRD_PARTY_NOTICES.md has {var} and {version_var} of ocio-libs.sh on different lines (rule 12)"
            ));
        }
    }
    problems
}

pub struct DocBudget {
    pub rel_path: &'static str,
    pub max_bytes: usize,
    pub max_line_chars: usize,
    pub forbid_done_entries: bool,
}

pub fn check_doc_content(
    rel_path: &str,
    content: &str,
    max_bytes: usize,
    max_line_chars: usize,
    forbid_done_entries: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    if content.len() > max_bytes {
        problems.push(format!(
            "{rel_path} is {} bytes, above the {max_bytes}-byte doc budget (keep agent docs concise and single-source-of-truth)",
            content.len()
        ));
    }
    let mut in_fence = false;
    for (idx, raw) in content.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if !raw.contains("http://") && !raw.contains("https://") {
            let chars = raw.chars().count();
            if chars > max_line_chars {
                problems.push(format!(
                    "{rel_path}:{} is {chars} chars, above the {max_line_chars}-char line cap (split wall-of-text paragraphs into short bullets)",
                    idx + 1
                ));
            }
        }
        if forbid_done_entries
            && (trimmed.starts_with("- **Done (")
                || trimmed.starts_with("- Done (")
                || trimmed.starts_with("## Done"))
        {
            problems.push(format!(
                "{rel_path}:{} records a closed 'Done' item; delete closed items instead of keeping history in OPEN_ITEMS.md",
                idx + 1
            ));
        }
    }
    problems
}

pub fn doc_hygiene_problems(
    root: &Path,
    budgets: &[DocBudget],
    allowed_docs_entries: Option<&[&str]>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for budget in budgets {
        let path = root.join(budget.rel_path);
        match std::fs::read_to_string(&path) {
            Ok(content) => problems.extend(check_doc_content(
                budget.rel_path,
                &content,
                budget.max_bytes,
                budget.max_line_chars,
                budget.forbid_done_entries,
            )),
            Err(err) => problems.push(format!("{} cannot be read ({err})", budget.rel_path)),
        }
    }
    if let Some(allowed) = allowed_docs_entries {
        let docs_dir = root.join("docs");
        if let Ok(entries) = std::fs::read_dir(&docs_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !allowed.contains(&name.as_str()) {
                    problems.push(format!(
                        "docs/{name} is not allowed in root docs/ (only {:?} may live there)",
                        allowed
                    ));
                }
            }
        }
    }
    let designs = root.join("docs/designs");
    if designs.exists() {
        problems.push("docs/designs/ is forbidden; keep active specs in docs/ROADMAP.md".into());
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".md") && (name.starts_with("PLAN_") || name.starts_with("FINDINGS_"))
            {
                problems.push(format!(
                    "{name} is forbidden; track plans in docs/ROADMAP.md and open items in docs/OPEN_ITEMS.md"
                ));
            }
        }
    }
    problems
}

pub fn packager_ocio_license_problems(root: &Path, packagers: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for rel in packagers {
        let path = root.join(rel);
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                if !content.contains("NOTICE.txt")
                    || !content.contains("LICENSES")
                    || !content.contains("OpenColorIO")
                {
                    problems.push(format!(
                        "{rel} must copy vendor/ocio/<platform>/LICENSES/ and NOTICE.txt into the bundle (rule 14)"
                    ));
                }
            }
            Err(err) => problems.push(format!("{rel} cannot be read ({err})")),
        }
    }
    problems
}

/// Shared files whose macOS and Windows hardware paths must live in dedicated per-OS modules (PR-38).
pub const PLATFORM_SPLIT_FILES: &[&str] = &[
    "crates/editor-gpu/src/interop/mod.rs",
    "crates/editor-media/src/decode.rs",
    "crates/editor-media/src/encode.rs",
    "crates/editor-media/src/thread/mod.rs",
    "crates/editor-engine/src/proxy.rs",
];

/// Tokens that indicate desktop filesystem font scanning and may appear only in
/// `crates/editor-engine/src/desktop_font_provider.rs` (non-test code).
pub const FONT_PROVIDER_FORBIDDEN_TOKENS: &[&str] = &[
    "@fontsource",
    "node_modules",
    "/System/Library/Fonts",
    "\\Windows\\Fonts",
    "\\\\Windows\\\\Fonts",
    "Library/Fonts",
    "EDITOR_FONTS_DIR",
    "EDITOR_FONT_DIRS",
];

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Advances past a Rust string literal starting at `bytes[i]` (where `bytes[i] == b'"'`, or a raw
/// string `r"..."` / `r#"..."#`, or byte/char literal `'...'`). Returns the index after the literal.
fn skip_literal(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    if bytes[i] == b'"' {
        let mut j = i + 1;
        while j < n {
            if bytes[j] == b'\\' {
                j += 2;
                continue;
            }
            if bytes[j] == b'"' {
                return Some(j + 1);
            }
            j += 1;
        }
        return Some(n);
    }
    if bytes[i] == b'r' && (i == 0 || !is_ident_byte(bytes[i - 1])) {
        let mut j = i + 1;
        let mut hashes = 0usize;
        while j < n && bytes[j] == b'#' {
            hashes += 1;
            j += 1;
        }
        if j < n && bytes[j] == b'"' {
            j += 1;
            while j < n {
                if bytes[j] == b'"' {
                    let mut k = j + 1;
                    let mut seen = 0usize;
                    while seen < hashes && k < n && bytes[k] == b'#' {
                        seen += 1;
                        k += 1;
                    }
                    if seen == hashes {
                        return Some(k);
                    }
                }
                j += 1;
            }
            return Some(n);
        }
    }
    if bytes[i] == b'\'' {
        // Distinguish char literal ('a', '\n', '\x7f') from lifetime ('a, 'static).
        let j = i + 1;
        if j < n {
            if bytes[j] == b'\\' {
                let mut k = j + 2;
                while k < n && bytes[k] != b'\'' && bytes[k] != b'\n' {
                    k += 1;
                }
                if k < n && bytes[k] == b'\'' {
                    return Some(k + 1);
                }
            } else if j + 1 < n && bytes[j + 1] == b'\'' {
                return Some(j + 2);
            }
        }
    }
    None
}

/// Parses a balanced `(...)` slice starting at `bytes[open] == b'('`, returning `(inner, next_idx)`.
fn parse_balanced_parens(source: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 1usize;
    let mut i = open + 1;
    while i < bytes.len() {
        if let Some(next) = skip_literal(bytes, i) {
            i = next;
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&source[open + 1..i], i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Checks if `bytes[i..]` starts with `#[cfg(` (allowing optional whitespace) and returns
/// `(cfg_payload, index_after_closing_bracket)`.
fn parse_cfg_attr(source: &str, i: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(i) != Some(&b'#') {
        return None;
    }
    let mut j = i + 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j) != Some(&b'[') {
        return None;
    }
    j += 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if !source[j..].starts_with("cfg") {
        return None;
    }
    j += 3;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    let (inner, mut k) = parse_balanced_parens(source, j)?;
    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
        k += 1;
    }
    if bytes.get(k) != Some(&b']') {
        return None;
    }
    Some((inner, k + 1))
}

/// Removes `#[cfg(...test...)]` items (both `mod tests { ... }` and helper `#[cfg(test)] fn ... { ... }`)
/// from comment-stripped Rust code while preserving production code that appears after them.
pub(crate) fn strip_cfg_test_items(code: &str) -> String {
    let bytes = code.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut i = 0usize;
    while i < n {
        if let Some(next) = skip_literal(bytes, i) {
            out.push_str(&code[i..next]);
            i = next;
            continue;
        }
        if let Some((payload, after_attr)) = parse_cfg_attr(code, i)
            && has_word(payload, "test")
        {
            // Skip any chained attributes and the following item (terminated by `;` or balanced `{ ... }`).
            let mut j = after_attr;
            let mut paren = 0usize;
            let mut bracket = 0usize;
            while j < n {
                if let Some(next) = skip_literal(bytes, j) {
                    j = next;
                    continue;
                }
                match bytes[j] {
                    b'(' => paren += 1,
                    b')' => paren = paren.saturating_sub(1),
                    b'[' => bracket += 1,
                    b']' => bracket = bracket.saturating_sub(1),
                    b';' if paren == 0 && bracket == 0 => {
                        j += 1;
                        break;
                    }
                    b'{' if paren == 0 && bracket == 0 => {
                        let mut depth = 1usize;
                        j += 1;
                        while j < n && depth > 0 {
                            if let Some(next) = skip_literal(bytes, j) {
                                j = next;
                                continue;
                            }
                            match bytes[j] {
                                b'{' => depth += 1,
                                b'}' => depth -= 1,
                                _ => {}
                            }
                            j += 1;
                        }
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            // Preserve newlines so line numbers stay roughly aligned if needed.
            for &b in &bytes[i..j] {
                if b == b'\n' {
                    out.push('\n');
                }
            }
            i = j;
            continue;
        }
        let ch = code[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn cfg_mentions_macos_and_windows(payload: &str) -> (bool, bool) {
    let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let macos = compact.contains("target_os=\"macos\"");
    let windows = compact.contains("target_os=\"windows\"") || has_word(payload, "windows");
    (macos, windows)
}

/// Checks a single shared file for interleaved macOS and Windows `#[cfg(...)]` / `cfg!(...)`
/// branches inside non-test function bodies (top-level `#[cfg(...)] mod ...;` declarations are allowed).
pub fn check_platform_file_split(rel_file: &str, source: &str) -> Vec<String> {
    let stripped = strip_comments_keep_strings(source);
    let prod = strip_cfg_test_items(&stripped);
    let bytes = prod.as_bytes();
    let n = bytes.len();

    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut pending_fn = false;
    let mut fn_body_depth: Option<usize> = None;
    let mut has_macos_in_fn = false;
    let mut has_windows_in_fn = false;
    let mut i = 0usize;

    while i < n {
        if let Some(next) = skip_literal(bytes, i) {
            i = next;
            continue;
        }
        if fn_body_depth.is_some() {
            if let Some((payload, after)) = parse_cfg_attr(&prod, i) {
                let (m, w) = cfg_mentions_macos_and_windows(payload);
                has_macos_in_fn |= m;
                has_windows_in_fn |= w;
                i = after;
                continue;
            }
            if prod[i..].starts_with("cfg!") && (i == 0 || !is_ident_byte(bytes[i - 1])) {
                let mut j = i + 4;
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some((payload, after)) = parse_balanced_parens(&prod, j) {
                    let (m, w) = cfg_mentions_macos_and_windows(payload);
                    has_macos_in_fn |= m;
                    has_windows_in_fn |= w;
                    i = after;
                    continue;
                }
            }
        } else if !pending_fn
            && prod[i..].starts_with("fn")
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
            && bytes.get(i + 2).is_none_or(|&b| !is_ident_byte(b))
        {
            // Ignore `fn(...)` function-pointer types inside type annotations/parentheses.
            if paren_depth == 0 {
                pending_fn = true;
            }
            i += 2;
            continue;
        }
        match bytes[i] {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' => {
                if pending_fn && paren_depth == 0 && fn_body_depth.is_none() {
                    fn_body_depth = Some(brace_depth);
                    pending_fn = false;
                }
                brace_depth += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                if fn_body_depth == Some(brace_depth) {
                    fn_body_depth = None;
                }
            }
            b';' if pending_fn && paren_depth == 0 => {
                pending_fn = false;
            }
            _ => {}
        }
        i += 1;
    }

    if has_macos_in_fn && has_windows_in_fn {
        vec![format!(
            "{rel_file} interleaves macOS and Windows #[cfg] branches inside function bodies (move platform branches into dedicated *_macos.rs / *_windows.rs modules; PR-38)"
        )]
    } else {
        Vec::new()
    }
}

/// Runs the PR-38 strict platform file split check across [`PLATFORM_SPLIT_FILES`].
pub fn platform_file_split_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for rel in PLATFORM_SPLIT_FILES {
        let path = ve_root.join(rel);
        match std::fs::read_to_string(&path) {
            Ok(source) => {
                let display = format!("{prefix}{rel}");
                problems.extend(check_platform_file_split(&display, &source));
            }
            Err(err) => problems.push(format!("{prefix}{rel} cannot be read ({err})")),
        }
    }
    problems
}

/// Rejects desktop filesystem font-folder scans outside `crates/editor-engine/src/desktop_font_provider.rs`.
pub fn check_font_provider_boundary(rel_file: &str, source: &str) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    if !editor_rel.starts_with("crates/editor-engine/src/")
        || editor_rel == "crates/editor-engine/src/desktop_font_provider.rs"
    {
        return Vec::new();
    }
    let stripped = strip_comments_keep_strings(source);
    let prod = strip_cfg_test_items(&stripped);
    let mut problems = Vec::new();
    for token in FONT_PROVIDER_FORBIDDEN_TOKENS {
        if prod.contains(token) {
            problems.push(format!(
                "{rel_file} references desktop font path `{token}` outside crates/editor-engine/src/desktop_font_provider.rs (use FontProvider; PR-38)"
            ));
        }
    }
    problems
}

/// Runs the PR-38 `DesktopFontProvider` boundary check across `crates/editor-engine/src/**`.
pub fn font_provider_boundary_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let mut files = rust_files(&ve_root.join("crates/editor-engine/src"));
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let Ok(rel_path) = file.strip_prefix(ve_root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let display = format!("{prefix}{rel}");
        problems.extend(check_font_provider_boundary(&display, &source));
    }
    problems
}
