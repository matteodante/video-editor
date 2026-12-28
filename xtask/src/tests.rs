use super::*;

#[test]
fn a_file_takes_the_origin_of_its_longest_entry() {
    let manifest = "| Origin | Meaning |\n|---|---|\n| `v2` | ours |\n| Path | Origin |\n| `crates/a/` | `v2` | |\n| `crates/a/src/b.rs` | `0.1.11` | x |\n";
    let entries = origin_entries(manifest);
    assert_eq!(entries.len(), 2, "the legend's rows are not entries");
    assert_eq!(origin_of(&entries, "crates/a/src/b.rs"), Some("0.1.11"));
    assert_eq!(origin_of(&entries, "crates/a/src/c.rs"), Some("v2"));
    assert_eq!(origin_of(&entries, "crates/ab/src/c.rs"), None);
}

#[test]
fn prose_and_longer_identifiers_do_not_count() {
    let code =
        strip_comments("/// uses CVPixelBuffer\nlet a = \"objc2\"; fn cv_pixel_buffer() {}\n");
    assert!(!has_word(&code, "CVPixelBuffer"));
    assert!(!has_word(&code, "objc2"));
    assert!(has_word(&strip_comments("use objc2::rc;"), "objc2"));
    assert!(!has_word("objc2_core_video", "objc2"));
    assert!(imports_a_path("await import(path.join(dir, 'a.mjs'))"));
    assert!(imports_a_path("await import( join(dir, 'a.mjs') )"));
    assert!(!imports_a_path(
        "await import(pathToFileURL(path.join(dir, 'a.mjs')).href)"
    ));
    assert!(has_word("unsafe { x }", "unsafe"));
    assert!(!has_word("unsafe_op", "unsafe"));
}

#[test]
fn json_value_boundary_allows_project_io_and_submodules() {
    assert!(is_json_value_boundary(
        "crates/editor-core/src/project/io.rs"
    ));
    assert!(is_json_value_boundary(
        "crates/editor-core/src/project/io/tests.rs"
    ));
    assert!(is_json_value_boundary(
        "crates/editor-core/src/project/io/read.rs"
    ));
    assert!(is_json_value_boundary(
        "crates/editor-core/src/project/io/patch/items.rs"
    ));
    assert!(is_json_value_boundary(
        "crates/editor-core/src/commands/io.rs"
    ));
    assert!(is_json_value_boundary(
        "crates/editor-core/src/subtitle/interchange.rs"
    ));
    assert!(!is_json_value_boundary("crates/editor-core/src/session.rs"));
    assert!(!is_json_value_boundary(
        "crates/editor-core/src/project/io_helper.rs"
    ));
}

#[test]
fn spdx_expressions_pass_only_on_permissive_licences() {
    // Every licence string in the dependency closure today, then the operators' edge cases.
    for licence in [
        "MIT OR Apache-2.0",
        "MIT",
        "Apache-2.0 OR MIT",
        "MIT/Apache-2.0",
        "Zlib OR Apache-2.0 OR MIT",
        "Apache-2.0",
        "Apache-2.0/MIT",
        "Unicode-3.0",
        "Unlicense OR MIT",
        "BSD-3-Clause",
        "ISC",
        "Zlib",
        "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
        "BSD-2-Clause OR Apache-2.0 OR MIT",
        "BSD-3-Clause OR MIT OR Apache-2.0",
        "MIT OR Apache-2.0 OR Zlib",
        "MIT OR Zlib OR Apache-2.0",
        "Unlicense/MIT",
        "(MIT OR Apache-2.0) AND Unicode-3.0",
        "0BSD OR MIT OR Apache-2.0",
        "Apache-2.0 / MIT",
        "BSD-2-Clause OR MIT OR Apache-2.0",
        "CC0-1.0",
        "CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception",
        "CC0-1.0 OR MIT-0 OR Apache-2.0",
        "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
        "Apache-2.0 WITH LLVM-exception",
        "mit OR apache-2.0",
        "MIT OR MPL-2.0 AND GPL-3.0-only",
        "((MIT))",
    ] {
        assert_eq!(permissive_licence(licence), Ok(true), "{licence}");
    }
    for licence in [
        "MPL-2.0",
        "BSD-4-Clause",
        "GPL-3.0-or-later",
        "LGPL-2.1-or-later",
        "MIT AND MPL-2.0",
        "(MIT OR Apache-2.0) AND (MPL-2.0 OR GPL-2.0-only)",
        "GPL-2.0-only WITH Classpath-exception-2.0",
        "Apache-2.0 WITH Classpath-exception-2.0",
        "MIT+",
        "MIT AND MPL-2.0 OR GPL-3.0-only",
    ] {
        assert_eq!(permissive_licence(licence), Ok(false), "{licence}");
    }
    for licence in [
        "",
        "MIT OR",
        "OR MIT",
        "(MIT",
        "MIT)",
        "MIT Apache-2.0",
        "MIT WITH",
        "(MIT) WITH LLVM-exception",
        "MIT AND AND Apache-2.0",
    ] {
        assert!(permissive_licence(licence).is_err(), "{licence}");
    }
}

#[test]
fn only_a_named_exception_excuses_a_refused_licence() {
    let problems = licence_problems(&[
        ("serde", "1.0.0", Some("MIT OR Apache-2.0")),
        ("option-ext", "0.2.0", Some("MPL-2.0")),
        ("option-ext", "0.3.0", Some("MPL-2.0 AND GPL-3.0-only")),
        ("copyleft", "1.0.0", Some("GPL-3.0-only")),
        ("licence-file", "1.0.0", None),
        ("broken", "1.0.0", Some("MIT OR")),
    ]);
    let named: Vec<&str> = problems
        .iter()
        .map(|p| p.split(" (rule 11").next().unwrap())
        .collect();
    assert_eq!(
        named,
        [
            "option-ext 0.3.0 has the licence `MPL-2.0 AND GPL-3.0-only`, which no permissive licence satisfies",
            "copyleft 1.0.0 has the licence `GPL-3.0-only`, which no permissive licence satisfies",
            "licence-file 1.0.0 has no `license` field, only a licence file",
            "broken 1.0.0 has the licence `MIT OR`, which does not parse (it ends where a licence is expected)",
        ]
    );
}

#[test]
fn every_pin_stands_in_the_notices_beside_its_version() {
    let script = "# pins\nA_VERSION=1.3.1\nA_URL=\"https://example.org/a-$A_VERSION.tar.gz\"\n\
            A_SHA256=ab12\nB_VERSION=\"2.0\"\nSTAMP=\"a-$A_VERSION\"\nfetch() {\n  actual=$(x)\n}\n";
    assert_eq!(
        shell_pins(script),
        [
            ("A_VERSION", "1.3.1"),
            ("A_SHA256", "ab12"),
            ("B_VERSION", "2.0")
        ]
    );
    let row = "| a | `1.3.1`, a-1.3.1.tar.gz, SHA-256 `ab12` |\n| b | `2.0` |\n";
    assert!(pin_problems(script, row).is_empty());
    let bumped = pin_problems(script, &row.replace("1.3.1", "1.3.10"));
    assert_eq!(
        bumped.len(),
        1,
        "1.3.10 does not stand for 1.3.1: {bumped:?}"
    );
    assert!(bumped[0].contains("A_VERSION=1.3.1"));
    let split = pin_problems(script, "| a | `1.3.1` |\n| | SHA-256 `ab12` |\n| b | 2.0 |");
    assert_eq!(split.len(), 1, "{split:?}");
    assert!(split[0].contains("different lines"));
    assert_eq!(pin_problems("# renamed\n", row).len(), 1);
}

#[test]
fn doc_hygiene_rejects_bloat_long_lines_and_done_graveyards() {
    let ok = "# Doc\n\n- Short bullet.\n```\n".to_string() + &"x".repeat(800) + "\n```\n";
    assert!(check_doc_content("AGENTS.md", &ok, 2048, 700, true).is_empty());

    let too_big = "a".repeat(200);
    let p = check_doc_content("AGENTS.md", &too_big, 100, 700, false);
    assert_eq!(p.len(), 1);
    assert!(p[0].contains("above the 100-byte doc budget"));

    let wall = "word ".repeat(200);
    let p = check_doc_content("ARCHITECTURE.md", &wall, 4096, 700, false);
    assert_eq!(p.len(), 1);
    assert!(p[0].contains("above the 700-char line cap"));

    let url_line = format!("See https://example.com/{}", "a".repeat(750));
    assert!(check_doc_content("AGENTS.md", &url_line, 4096, 700, false).is_empty());

    let done = "# Open items\n- **Done (4 Dec 2026):** old item.\n";
    let p = check_doc_content("docs/OPEN_ITEMS.md", done, 4096, 700, true);
    assert_eq!(p.len(), 1);
    assert!(p[0].contains("closed 'Done' item"));
}

#[test]
fn packager_ocio_license_guard_checks_notice_and_licenses() {
    let unique = format!("xtask-ocio-pkg-test-{}", std::process::id());
    let dir = std::env::temp_dir().join(unique);
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(
        dir.join("good.mjs"),
        "copy('vendor/ocio/NOTICE.txt'); copy('LICENSES/OpenColorIO.txt');",
    )
    .unwrap();
    std::fs::write(dir.join("bad.mjs"), "copy('app.exe');").unwrap();
    assert!(packager_ocio_license_problems(&dir, &["good.mjs"]).is_empty());
    let bad = packager_ocio_license_problems(&dir, &["bad.mjs"]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(bad.len(), 1);
    assert!(bad[0].contains("rule 14"));
}

#[test]
fn platform_file_split_allows_top_level_mods_and_rejects_interleaved_fn_cfgs() {
    let clean = r#"
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

pub fn run() {
    platform::run();
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    fn mac_only() {}
    #[cfg(windows)]
    fn win_only() {}
}
"#;
    assert!(check_platform_file_split("crates/editor-media/src/decode.rs", clean).is_empty());

    let interleaved_same_fn = r#"
pub fn run() {
    #[cfg(target_os = "macos")]
    let x = 1;
    #[cfg(windows)]
    let x = 2;
    let _ = x;
}
"#;
    let p = check_platform_file_split("crates/editor-media/src/decode.rs", interleaved_same_fn);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(p[0].contains("interleaves macOS and Windows"));

    let interleaved_two_fns = r#"
pub fn flush() {
    #[cfg(target_os = "macos")]
    do_mac();
}
pub fn trim() {
    #[cfg(target_os = "windows")]
    do_win();
}
"#;
    let p = check_platform_file_split("crates/editor-gpu/src/interop/mod.rs", interleaved_two_fns);
    assert_eq!(p.len(), 1, "{p:?}");

    let test_helper_mid_file = r#"
#[cfg(test)]
fn helper_only_for_tests() {
    #[cfg(target_os = "macos")]
    let _ = 1;
    #[cfg(windows)]
    let _ = 2;
}
pub fn prod_after_test_helper() {
    #[cfg(target_os = "macos")]
    do_mac();
    #[cfg(windows)]
    do_win();
}
"#;
    let p = check_platform_file_split("crates/editor-media/src/encode.rs", test_helper_mid_file);
    assert_eq!(p.len(), 1, "{p:?}");
}

#[test]
fn font_provider_boundary_isolates_desktop_scans_to_desktop_font_provider() {
    let dirty = r#"
pub fn bad() {
    let _a = "/System/Library/Fonts";
    let _b = "node_modules/@fontsource";
    let _c = "C:\\Windows\\Fonts";
}
"#;
    assert!(
        check_font_provider_boundary("crates/editor-engine/src/desktop_font_provider.rs", dirty)
            .is_empty()
    );
    let p = check_font_provider_boundary("crates/editor-engine/src/fonts.rs", dirty);
    assert!(p.len() >= 3, "{p:?}");

    let test_only = r#"
pub fn clean() {}
#[cfg(test)]
mod tests {
    #[test]
    fn mentions_paths() {
        let _ = "/System/Library/Fonts";
        let _ = "node_modules/@fontsource";
    }
}
"#;
    assert!(
        check_font_provider_boundary("crates/editor-engine/src/fonts.rs", test_only).is_empty()
    );
}

#[test]
fn allowlist_caps_enforce_frozen_limits() {
    assert!(allowlist_cap_problems().is_empty());
    assert!(
        check_allowlist_cap(
            "MUTABLE_STATIC_ALLOWLIST",
            MAX_MUTABLE_STATIC_ALLOWLIST,
            MAX_MUTABLE_STATIC_ALLOWLIST,
        )
        .is_none()
    );
    assert!(
        check_allowlist_cap(
            "MUTABLE_STATIC_ALLOWLIST",
            MAX_MUTABLE_STATIC_ALLOWLIST - 1,
            MAX_MUTABLE_STATIC_ALLOWLIST,
        )
        .is_none()
    );
    let over = check_allowlist_cap(
        "CREATE_TEXTURE_ALLOWLIST",
        MAX_CREATE_TEXTURE_ALLOWLIST + 1,
        MAX_CREATE_TEXTURE_ALLOWLIST,
    )
    .expect("cap exceeded should report an error");
    assert!(over.contains("CREATE_TEXTURE_ALLOWLIST"));
    assert!(over.contains(&format!("cap of {MAX_CREATE_TEXTURE_ALLOWLIST}")));
}

#[test]
fn rust_file_line_ratchet_checks_limits_stale_caps_and_skips_tests() {
    let unique = format!(
        "xtask-line-ratchet-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    let write_lines = |rel: &str, count: usize| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = "fn f() {}\n".repeat(count);
        std::fs::write(path, content).unwrap();
    };

    write_lines("crates/a/src/ok_900.rs", 900);
    write_lines("crates/a/src/at_limit.rs", 900);
    write_lines("crates/a/src/new_over.rs", 901);
    write_lines("crates/a/src/legacy_exact.rs", 950);
    write_lines("crates/a/src/legacy_grew.rs", 951);
    write_lines("crates/a/src/legacy_shrunk.rs", 900);
    write_lines("crates/a/src/tests.rs", 1200);
    write_lines("crates/a/src/foo_tests.rs", 1200);
    write_lines("crates/a/tests/integration.rs", 1200);
    write_lines("crates/a/examples/demo.rs", 1200);
    write_lines("crates/a/benches/perf.rs", 1200);

    let caps = &[
        ("crates/a/src/legacy_exact.rs", 950),
        ("crates/a/src/legacy_grew.rs", 950),
        ("crates/a/src/legacy_shrunk.rs", 950),
        ("crates/a/src/deleted.rs", 1000),
        ("crates/a/src/legacy_exact.rs", 950),
        ("crates/a/src/at_limit.rs", 900),
    ];

    let problems =
        rust_file_line_ratchet_problems(&root, &["crates"], MAX_RUST_FILE_LINES, caps, "ve/");
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        problems
            .iter()
            .any(|p| p.contains("ve/crates/a/src/new_over.rs has 901 lines")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| {
            p.contains(
                "ve/crates/a/src/legacy_grew.rs has 951 lines, exceeding its ratchet cap of 950",
            )
        }),
        "{problems:?}"
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("ve/crates/a/src/legacy_shrunk.rs dropped to 900 lines")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| {
            p.contains("ve/crates/a/src/deleted.rs is listed in the Rust line-count cap table")
        }),
        "{problems:?}"
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("ve/crates/a/src/legacy_exact.rs is duplicated")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| {
            p.contains("ve/crates/a/src/at_limit.rs has Rust line-count cap 900 <= 900")
        }),
        "{problems:?}"
    );
    assert!(
        !problems.iter().any(|p| p.contains("ok_900.rs")),
        "uncapped 900-line file must pass: {problems:?}"
    );
    assert!(
        !problems.iter().any(|p| p.contains("tests.rs")
            || p.contains("foo_tests.rs")
            || p.contains("integration.rs")
            || p.contains("demo.rs")
            || p.contains("perf.rs")),
        "test/example/bench files must be skipped: {problems:?}"
    );

    let missing = rust_file_line_ratchet_problems(&root, &["missing_dir"], 900, &[], "ve/");
    assert_eq!(missing.len(), 1);
    assert!(missing[0].contains("ve/missing_dir directory is missing"));
}

#[test]
fn has_cargo_subcommand_detects_present_and_missing_subcommands() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let path = std::env::var_os("PATH").unwrap_or_default();
    assert!(has_cargo_subcommand(&cargo, &path, "fmt"));
    assert!(!has_cargo_subcommand(
        &cargo,
        &path,
        "definitely-nonexistent-xtask-subcommand"
    ));
}

#[test]
fn freecut_filename_leaks_are_rejected_outside_legacy_import_allowlist_and_tests() {
    assert!(
        check_freecut_filename_leaks(
            "desktop/packages/editor-ui/src/features/project-bundle/types/bundle.ts",
            "export const LEGACY_BUNDLE_EXTENSION = '.freecut.zip'\n",
        )
        .is_empty()
    );
    assert!(
        check_freecut_filename_leaks(
            "desktop/packages/editor-ui/src/features/project-bundle/services/json-import-service.ts",
            "new Set(['.json', '.veproj.json', '.freecut.json'])\n",
        )
        .is_empty()
    );
    assert!(
        check_freecut_filename_leaks(
            "desktop/packages/editor-ui/src/features/export/export.test.ts",
            "expect(name).toBe('clip.freecut.zip')\n",
        )
        .is_empty()
    );
    let leaked = check_freecut_filename_leaks(
        "desktop/packages/editor-ui/src/features/export/export-name.ts",
        "export const filename = 'project.FreeCut.zip'\n",
    );
    assert_eq!(leaked.len(), 1, "{leaked:?}");
    assert!(leaked[0].contains("leaks '.freecut.' filename"));
}

#[test]
fn stale_sdk_and_mcp_terms_are_rejected_case_insensitively_and_skipped_in_tests() {
    assert!(
        check_stale_sdk_mcp_terms(
            "desktop/packages/mcp-server/src/tools.mjs",
            "export const tools = ['project', 'timeline']\n",
        )
        .is_empty()
    );
    assert!(
        check_stale_sdk_mcp_terms(
            "desktop/packages/mcp-server/src/mcp-server.test.mjs",
            "assert.doesNotMatch(out, /costCredits|followCredits|ShadowQuote|gyroflow/i)\n",
        )
        .is_empty()
    );
    let dirty = "costCredits: 5\nfollowCredits: 1\ntype ShadowQuote = {}\n// old GyroFlow note\n";
    let problems = check_stale_sdk_mcp_terms(
        "desktop/packages/editor-ui/src/studio/sdk/reference/sdk-reference.md",
        dirty,
    );
    assert_eq!(problems.len(), 4, "{problems:?}");
}

#[test]
fn windows_export_backend_must_use_windows_auto_and_never_hardcode_nvenc() {
    let ok = r#"
pub(super) fn backend(importer: &Importer) -> Result<EncodeBackend, String> {
    Ok(EncodeBackend::WindowsAuto { device, vendor })
}
#[cfg(test)]
mod tests {
    // EncodeBackend::Nvenc in tests is ignored
    fn test_nvenc() { let _ = EncodeBackend::Nvenc; }
}
"#;
    assert!(
        check_windows_export_backend("crates/editor-engine/src/export/pipeline_windows.rs", ok)
            .is_empty()
    );

    let nvenc_only = r#"
pub(super) fn backend(importer: &Importer) -> Result<EncodeBackend, String> {
    Ok(EncodeBackend::Nvenc { device })
}
"#;
    let p = check_windows_export_backend(
        "crates/editor-engine/src/export/pipeline_windows.rs",
        nvenc_only,
    );
    assert_eq!(p.len(), 2, "{p:?}");
    assert!(p.iter().any(|m| m.contains("EncodeBackend::Nvenc")));
    assert!(p.iter().any(|m| m.contains("EncodeBackend::WindowsAuto")));
}

#[test]
fn playback_disk_cache_rejects_hardcoded_none_and_requires_wiring() {
    let ok = r#"
let setup = ProjectSetup {
    disk_cache: render_disk_cache(opts.cache_dir.as_deref()),
};
#[cfg(test)]
mod tests {
    fn t() { let _ = ProjectSetup { disk_cache: None }; }
}
"#;
    assert!(check_playback_disk_cache("crates/editor-bridge/src/playback.rs", ok).is_empty());

    let shorthand_comma = r#"
let disk_cache = render_disk_cache(opts.cache_dir.as_deref());
let setup = ProjectSetup {
    foo: 1,
    disk_cache,
};
"#;
    assert!(
        check_playback_disk_cache("crates/editor-bridge/src/playback.rs", shorthand_comma)
            .is_empty()
    );

    let shorthand_newline = r#"
let disk_cache = render_disk_cache(opts.cache_dir.as_deref());
let setup = ProjectSetup {
    foo: 1,
    disk_cache
};
"#;
    assert!(
        check_playback_disk_cache("crates/editor-bridge/src/playback.rs", shorthand_newline)
            .is_empty()
    );

    let import_and_call_only = r#"
use editor_engine::{other, disk_cache};
fn wire(disk_cache: Option<DiskCacheConfig>) {
    helper(a, disk_cache, b);
}
"#;
    let p_not_wired =
        check_playback_disk_cache("crates/editor-bridge/src/playback.rs", import_and_call_only);
    assert_eq!(p_not_wired.len(), 1, "{p_not_wired:?}");

    let regressed = r#"
let setup = ProjectSetup {
    disk_cache: None,
};
"#;
    let p = check_playback_disk_cache("crates/editor-bridge/src/playback.rs", regressed);
    assert_eq!(p.len(), 2, "{p:?}");
    assert!(p.iter().any(|m| m.contains("hardcodes `disk_cache: None`")));
}
