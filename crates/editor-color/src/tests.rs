use super::*;

fn studio() -> Config {
    Config::load(&ConfigSource::parse(STUDIO_CONFIG).unwrap()).unwrap()
}

fn gray(values: &[f32]) -> Vec<[f32; 3]> {
    values.iter().map(|v| [*v, *v, *v]).collect()
}

/// SMPTE ST 2084 inverse EOTF in f64: absolute luminance in cd/m² to signal.
fn pq_encode(nits: f64) -> f64 {
    let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    let (c1, c2, c3) = (
        3424.0 / 4096.0,
        2413.0 / 4096.0 * 32.0,
        2392.0 / 4096.0 * 32.0,
    );
    let y = (nits / 10_000.0).powf(m1);
    ((c1 + c2 * y) / (1.0 + c3 * y)).powf(m2)
}

#[test]
fn links_the_pinned_opencolorio() {
    assert_eq!(version(), "2.5.2");
}

#[test]
fn refuses_unpinned_and_relative_configs() {
    for bad in [
        "ocio://default",
        "ocio://studio-config-latest",
        "ocio://cg-config-latest",
        "configs/show.ocio",
    ] {
        assert!(ConfigSource::parse(bad).is_err(), "{bad} must be refused");
    }
    for uri in BUILTIN_CONFIGS {
        assert_eq!(
            ConfigSource::parse(uri).unwrap(),
            ConfigSource::Builtin(uri)
        );
        Config::load(&ConfigSource::parse(uri).unwrap()).unwrap();
    }
    let missing = std::env::temp_dir()
        .join("editor-color-missing")
        .join("none.ocio");
    let err = Config::load(&ConfigSource::parse(missing.to_str().unwrap()).unwrap())
        .err()
        .expect("a missing file is an error");
    assert!(err.contains("none.ocio"), "{err}");
}

#[test]
fn the_studio_config_holds_the_aces_pipeline_and_hdr_displays() {
    let c = studio();
    let spaces = c.color_spaces().unwrap();
    for name in [
        "ACEScg",
        "ACES2065-1",
        "Linear Rec.709 (sRGB)",
        "Linear P3-D65",
        "Linear Rec.2020",
        "sRGB - Display",
        "Rec.2100-PQ - Display",
        "Rec.2100-HLG - Display",
        "D-Log D-Gamut",
    ] {
        assert!(spaces.iter().any(|s| s.name == name), "missing {name}");
    }
    assert!(!c.color_space("ACEScg").unwrap().display_referred);
    assert!(
        c.color_space("Rec.2100-PQ - Display")
            .unwrap()
            .display_referred
    );
    assert!(c.color_space("Raw").unwrap().is_data);
    let displays = c.displays().unwrap();
    for d in [
        "sRGB - Display",
        "Display P3 - Display",
        "Rec.2100-PQ - Display",
        "Rec.2100-HLG - Display",
    ] {
        assert!(displays.iter().any(|x| x == d), "missing display {d}");
    }
    let hdr_view = "ACES 2.0 - HDR 1000 nits (P3 D65)";
    assert!(
        c.views("Rec.2100-PQ - Display")
            .unwrap()
            .iter()
            .any(|v| v == hdr_view)
    );
    assert!(
        c.views("Rec.2100-HLG - Display")
            .unwrap()
            .iter()
            .any(|v| v == hdr_view)
    );
    assert!(c.color_space("No Such Space").is_err());
}

#[test]
fn a_config_round_trips_through_yaml_and_a_file() {
    let c = studio();
    let yaml = c.serialize().unwrap();
    let again = Config::from_yaml(&yaml).unwrap();
    assert_eq!(again.serialize().unwrap(), yaml);
    assert_eq!(again.cache_id(), c.cache_id());

    let dir = std::env::temp_dir().join(format!("editor-color-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("studio.ocio");
    std::fs::write(&file, &yaml).unwrap();
    let from_file = Config::load(&ConfigSource::parse(file.to_str().unwrap()).unwrap()).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(from_file.serialize().unwrap(), yaml);

    let samples = vec![[0.18f32, 0.5, 2.0], [0.02, 1.0, 0.3], [8.0, 0.1, 0.0]];
    let view = "ACES 2.0 - SDR 100 nits (Rec.709)";
    let mut results = Vec::new();
    for config in [&c, &again, &from_file] {
        let mut px = samples.clone();
        config
            .display_view("ACEScg", "sRGB - Display", view)
            .unwrap()
            .apply(&mut px)
            .unwrap();
        results.push(px);
    }
    assert_eq!(results[0], results[1]);
    assert_eq!(results[0], results[2]);
}

/// The RGB to XYZ matrix of a set of primaries and white point, in f64.
fn rgb_to_xyz(p: [[f64; 2]; 4]) -> [[f64; 3]; 3] {
    let xyz = |c: [f64; 2]| [c[0] / c[1], 1.0, (1.0 - c[0] - c[1]) / c[1]];
    let (r, g, b, w) = (xyz(p[0]), xyz(p[1]), xyz(p[2]), xyz(p[3]));
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = mul_vec(invert(m), w);
    [
        [m[0][0] * s[0], m[0][1] * s[1], m[0][2] * s[2]],
        [m[1][0] * s[0], m[1][1] * s[1], m[1][2] * s[2]],
        [m[2][0] * s[0], m[2][1] * s[1], m[2][2] * s[2]],
    ]
}

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn mul_vec(a: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2])
}

fn invert(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let c =
        |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [
        [
            c(1, 1, 2, 2) / det,
            -c(0, 1, 2, 2) / det,
            c(0, 1, 1, 2) / det,
        ],
        [
            -c(1, 0, 2, 2) / det,
            c(0, 0, 2, 2) / det,
            -c(0, 0, 1, 2) / det,
        ],
        [
            c(1, 0, 2, 1) / det,
            -c(0, 0, 2, 1) / det,
            c(0, 0, 1, 1) / det,
        ],
    ]
}

/// Bradford chromatic adaptation between two white points.
fn bradford(from: [f64; 2], to: [f64; 2]) -> [[f64; 3]; 3] {
    let b = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let xyz = |c: [f64; 2]| [c[0] / c[1], 1.0, (1.0 - c[0] - c[1]) / c[1]];
    let (s, d) = (mul_vec(b, xyz(from)), mul_vec(b, xyz(to)));
    let scale = [
        [d[0] / s[0], 0.0, 0.0],
        [0.0, d[1] / s[1], 0.0],
        [0.0, 0.0, d[2] / s[2]],
    ];
    mul(invert(b), mul(scale, b))
}

#[test]
fn acescg_converts_to_rec709_p3_and_rec2020_by_their_primaries() {
    const ACES_WHITE: [f64; 2] = [0.32168, 0.33767];
    const D65: [f64; 2] = [0.3127, 0.3290];
    let ap1 = [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044], ACES_WHITE];
    let targets = [
        (
            "Linear Rec.709 (sRGB)",
            [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06], D65],
        ),
        (
            "Linear P3-D65",
            [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060], D65],
        ),
        (
            "Linear Rec.2020",
            [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046], D65],
        ),
    ];
    let c = studio();
    for (name, primaries) in targets {
        let expected = mul(
            invert(rgb_to_xyz(primaries)),
            mul(bradford(ACES_WHITE, D65), rgb_to_xyz(ap1)),
        );
        let mut px = vec![[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        c.processor("ACEScg", name).unwrap().apply(&mut px).unwrap();
        for col in 0..3 {
            for row in 0..3 {
                let got = f64::from(px[col][row]);
                assert!(
                    (got - expected[row][col]).abs() < 1e-4,
                    "{name} [{row}][{col}]: OpenColorIO {got}, primaries {}",
                    expected[row][col]
                );
            }
        }
    }
}

#[test]
fn the_pq_display_space_decodes_st2084_with_100_nits_at_one() {
    let c = studio();
    let nits = [0.1, 1.0, 100.0, 203.0, 1000.0, 4000.0];
    let mut px = gray(&nits.map(|n| pq_encode(n) as f32));
    c.processor("Rec.2100-PQ - Display", "Linear Rec.2020")
        .unwrap()
        .apply(&mut px)
        .unwrap();
    for (p, n) in px.iter().zip(nits) {
        let expected = n / 100.0;
        assert!(
            (f64::from(p[0]) - expected).abs() <= 1e-4 * expected.max(1.0),
            "{n} nits: {} against {expected}",
            p[0]
        );
    }
}

#[test]
fn pq_round_trips_through_the_working_space_under_the_colorimetric_view() {
    let c = studio();
    let signal: Vec<f32> = (0..=20).map(|i| i as f32 / 20.0).collect();
    let mut px = gray(&signal);
    c.processor("Rec.2100-PQ - Display", "ACEScg")
        .unwrap()
        .apply(&mut px)
        .unwrap();
    c.display_view("ACEScg", "Rec.2100-PQ - Display", "Video (colorimetric)")
        .unwrap()
        .apply(&mut px)
        .unwrap();
    for (p, s) in px.iter().zip(&signal) {
        assert!((p[0] - s).abs() < 1e-4, "{s} came back as {}", p[0]);
    }
}

fn worst_lut_error(processor: &Processor, lut: &Lut3d, inputs: &[[f32; 3]]) -> f32 {
    let mut exact = inputs.to_vec();
    processor.apply(&mut exact).unwrap();
    inputs
        .iter()
        .zip(&exact)
        .map(|(i, e)| {
            let s = lut.sample(*i);
            (0..3).map(|c| (s[c] - e[c]).abs()).fold(0.0, f32::max)
        })
        .fold(0.0, f32::max)
}

#[test]
fn a_baked_lut_tracks_its_processor() {
    let c = studio();
    // Scene-linear colours from deep shadow to 64x diffuse white, off the lattice points.
    let mut scene = Vec::new();
    for i in 0..23 {
        for j in 0..7 {
            let v = (-10.0 + i as f32 * 0.7).exp2();
            scene.push([v, v * (0.2 + 0.13 * j as f32), v * (1.1 - 0.15 * j as f32)]);
        }
    }
    let neutral: Vec<[f32; 3]> = (0..60)
        .map(|i| [(-10.0 + i as f32 * 0.29).exp2(); 3])
        .collect();
    // The ACES 2.0 SDR gamut compression bends hardest on saturated highlights, where tetrahedral interpolation of
    // a 65³ lattice is off by up to 0.0064 of the display range (measured; 0.0009 for the HDR view, 0.0001 for the
    // colorimetric one); neutral tones stay within 0.0008.
    for (display, view, bound) in [
        ("sRGB - Display", "ACES 2.0 - SDR 100 nits (Rec.709)", 8e-3),
        (
            "Rec.2100-PQ - Display",
            "ACES 2.0 - HDR 1000 nits (P3 D65)",
            2e-3,
        ),
        ("Rec.2100-PQ - Display", "Video (colorimetric)", 5e-4),
    ] {
        let p = c.display_view("ACEScg", display, view).unwrap();
        let lut = p.bake(65, Shaper::SCENE_LINEAR).unwrap();
        let worst = worst_lut_error(&p, &lut, &scene);
        assert!(worst < bound, "{display} / {view}: worst LUT error {worst}");
        let worst = worst_lut_error(&p, &lut, &neutral);
        assert!(
            worst < 1e-3,
            "{display} / {view}: worst LUT error on neutral tones {worst}"
        );
        // Black lands where the processor puts it, not on the colour of the first log2 stop (2^-14, about 15 PQ
        // codes up), and the shadows below that toe stay within two 10-bit codes (0.0011 at 1e-6 under PQ's steep
        // foot, measured). Negative input reads as black: the LUT's domain starts at 0.
        let worst = worst_lut_error(&p, &lut, &[[0.0; 3]]);
        assert!(
            worst < 1e-6,
            "{display} / {view}: LUT error at black {worst}"
        );
        let shadows: Vec<[f32; 3]> = [1e-6f32, 1e-5, 3e-5, 6e-5, 1e-4, 3e-4]
            .iter()
            .map(|v| [*v; 3])
            .chain([[0.0, 2e-5, 0.0], [4e-5, 0.0, 1e-5]])
            .collect();
        let worst = worst_lut_error(&p, &lut, &shadows);
        assert!(
            worst < 2e-3,
            "{display} / {view}: worst LUT error in the shadows {worst}"
        );
    }
    // A display encoding in, through an identity shaper.
    let p = c
        .processor("Rec.2100-PQ - Display", "Rec.2100-HLG - Display")
        .unwrap();
    let lut = p.bake(33, Shaper::Identity).unwrap();
    let codes: Vec<[f32; 3]> = (0..50)
        .map(|i| {
            let v = i as f32 / 49.0;
            [v, (v * 0.7 + 0.1).min(1.0), 1.0 - v]
        })
        .collect();
    let worst = worst_lut_error(&p, &lut, &codes);
    assert!(worst < 4e-3, "PQ to HLG: worst LUT error {worst}");
    assert!(p.bake(1, Shaper::Identity).is_err());
}

#[test]
fn the_scene_linear_shaper_inverts() {
    let s = Shaper::SCENE_LINEAR;
    for u in [0.0f32, 0.1, 0.5, 0.9, 1.0] {
        assert!((s.forward(s.inverse(u)) - u).abs() < 1e-6);
    }
    assert_eq!(s.forward(-1.0), 0.0);
    assert_eq!(s.forward(0.0), 0.0);
    assert_eq!(s.inverse(0.0), 0.0);
    assert_eq!(s.forward(1e9), 1.0);
    assert_eq!(Shaper::Identity.forward(1.5), 1.0);
}

#[test]
fn scene_linear_encoding_distinguishes_linear_from_log_spaces() {
    let c = studio();
    for linear in ["ACEScg", "ACES2065-1", "Linear Rec.709 (sRGB)"] {
        let sp = c.color_space(linear).unwrap();
        assert!(sp.scene_linear, "{linear} must be scene-linear");
        assert_eq!(sp.encoding, "scene-linear", "{linear} encoding");
    }
    for non_linear in ["ACEScct", "D-Log D-Gamut", "sRGB - Display", "Raw"] {
        let sp = c.color_space(non_linear).unwrap();
        assert!(
            !sp.scene_linear,
            "{non_linear} (encoding `{}`) must not be scene-linear",
            sp.encoding
        );
    }
    assert_eq!(c.color_space("ACEScct").unwrap().encoding, "log");
}

#[test]
fn sdr_extended_shaper_preserves_super_whites_without_clipping() {
    let s = Shaper::SDR_EXTENDED;
    for u in [0.0f32, 0.1, 0.5, 0.9, 1.0] {
        assert!((s.forward(s.inverse(u)) - u).abs() < 1e-6);
    }
    assert!((s.inverse(0.0) - (-0.1)).abs() < 1e-6);
    assert!((s.inverse(1.0) - 1.1).abs() < 1e-6);
    assert!(s.forward(1.08) > s.forward(1.0));
    assert!(s.forward(-0.05) < s.forward(0.0));

    let c = studio();
    let p = c.processor("sRGB - Display", "ACEScg").unwrap();
    let lut = p.bake(65, Shaper::SDR_EXTENDED).unwrap();
    let white = lut.sample([1.0, 1.0, 1.0]);
    let super_white = lut.sample([1.08, 1.08, 1.08]);
    for ch in 0..3 {
        assert!(
            super_white[ch] > white[ch] + 0.1,
            "channel {ch}: super-white {super_white:?} was clipped against white {white:?}"
        );
    }
}

#[test]
fn refuses_unsafe_network_device_traversal_and_non_ocio_paths() {
    for bad in [
        r"\\server\share\config.ocio",
        "//server/share/config.ocio",
        r"\\.\pipe\config.ocio",
        r"\\?\C:\configs\show.ocio",
        "//?/C:/configs/show.ocio",
        r"\/server\share\config.ocio",
        r"/\server/share/config.ocio",
        "/etc/../configs/show.ocio",
        "/configs/./show.ocio",
        "/configs//show.ocio",
        r"C:\configs\..\show.ocio",
        r"C:\configs\.\show.ocio",
        r"C:\configs\\show.ocio",
        "C:relative.ocio",
        r"C:\configs\show.ocio:stream",
        r"C:\configs\NUL.ocio",
        "/configs/CON.ocio",
        "/etc/passwd",
        r"C:\Windows\win.ini",
        "/.ocio",
        "file:///configs/show.ocio",
        "/configs/show.ocio\0",
        "/configs/show.ocio\n",
    ] {
        assert!(
            ConfigSource::parse(bad).is_err(),
            "unsafe path `{bad}` must be refused"
        );
    }
    for good in [
        "/configs/show.ocio",
        "/Volumes/SSD/looks/show.ocio",
        r"C:\configs\show.ocio",
        "C:/configs/show.ocio",
    ] {
        assert!(
            ConfigSource::parse(good).is_ok(),
            "safe local path `{good}` must be accepted"
        );
    }
}

#[test]
fn ignores_external_ocio_environment_variables() {
    // Run the assertion in a clean child process carrying hostile OCIO_* env vars so this test
    // needs zero `unsafe` env mutation and cannot race with parallel tests.
    if std::env::var_os("EDITOR_COLOR_ENV_CHILD").is_some() {
        let c = studio();
        let spaces = c.color_spaces().unwrap();
        assert!(
            spaces.iter().any(|s| s.name == "ACEScg"),
            "OCIO_INACTIVE_COLORSPACES must not hide ACEScg"
        );
        let displays = c.displays().unwrap();
        assert!(
            displays.iter().any(|d| d == "sRGB - Display"),
            "OCIO_ACTIVE_DISPLAYS must not hide sRGB - Display: {displays:?}"
        );
        let views = c.views("sRGB - Display").unwrap();
        assert!(
            views
                .iter()
                .any(|v| v == "ACES 2.0 - SDR 100 nits (Rec.709)"),
            "OCIO_ACTIVE_VIEWS must not hide SDR view: {views:?}"
        );
        let expected_cache_id = std::env::var("EDITOR_COLOR_EXPECTED_CACHE_ID").unwrap();
        assert_eq!(c.cache_id(), expected_cache_id);
        return;
    }

    let baseline = studio();
    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("tests::ignores_external_ocio_environment_variables")
        .env("EDITOR_COLOR_ENV_CHILD", "1")
        .env("EDITOR_COLOR_EXPECTED_CACHE_ID", baseline.cache_id())
        .env("OCIO", "/nonexistent/hostile.ocio")
        .env("OCIO_ACTIVE_DISPLAYS", "NonExistentDisplay")
        .env("OCIO_ACTIVE_VIEWS", "NonExistentView")
        .env("OCIO_INACTIVE_COLORSPACES", "ACEScg,ACES2065-1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
