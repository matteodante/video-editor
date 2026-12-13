#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The text presets (`textMotion`) and static text draw exactly what they drew before stackable text animators,
//! Unicode BiDi and font fallback joined the text pipeline: every case below paints a fixed style at fixed frames and
//! compares an FNV-1a digest of the `TextPaint` (each `f32` printed in its shortest round-trip form, so any bit
//! change shows) with the digest the pipeline produced before that work. `BLESS_TEXT_PRESETS=1` prints the table
//! instead of checking it; the table was captured from the code before the change and must not be re-blessed to make
//! a change pass.

use editor_core::compose::{TextFrame, Turn};
use editor_core::text::{Font, HAlign, Span, TextShadow, TextStyle, VAlign, layout};
use editor_core::text_motion::{
    TextMotionEasing, TextMotionEffect, TextMotionOrder, TextMotionPresetId, TextMotionSpec,
    TextMotionUnit,
};
use editor_engine::fonts::BundledFontBook;
use editor_engine::text::{Drawn, Faces, face_for, paint};
use editor_types::compose::{LayerPlacement, MaskSet};

const FRAMES: [f64; 12] = [
    0.0, 2.0, 5.0, 9.0, 14.0, 22.0, 40.0, 60.0, 75.0, 82.0, 86.0, 89.0,
];

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn font(family: &str, size: f64, weight: u16, italic: bool) -> Font {
    Font {
        family: family.into(),
        size,
        weight,
        italic,
    }
}

fn span(text: &str, font: Font, letter_spacing: f64, color: [u8; 3]) -> Span {
    Span {
        text: text.into(),
        font,
        letter_spacing,
        color,
        underline: false,
        own_size: false,
    }
}

fn style(text: &str, spans: Vec<Span>, inline: bool) -> TextStyle {
    TextStyle {
        text: text.into(),
        font_size: 48.0,
        font_family: "Inter".into(),
        font_weight: 400,
        color: [255, 255, 255],
        letter_spacing: 0.0,
        line_height: 1.2,
        align: HAlign::Left,
        vertical: VAlign::Top,
        padding: 0.0,
        background: None,
        background_radius: 0.0,
        underline: false,
        stroke: None,
        shadow: None,
        spans,
        inline,
        preset: false,
        preset_id: None,
        motion: None,
        animators: Vec::new(),
        path: None,
        text_role: None,
        caption_source: None,
    }
}

/// Multi-line, centred, stroked, shadowed and underlined, with a kerned pair and a ligature.
fn plain() -> TextStyle {
    let text = "Hello World\nAV fi Typo";
    let mut s = style(
        text,
        vec![Span {
            underline: true,
            ..span(text, font("Inter", 48.0, 400, false), 0.0, [255, 240, 200])
        }],
        false,
    );
    s.align = HAlign::Center;
    s.vertical = VAlign::Middle;
    s.underline = true;
    s.stroke = Some((3.0, [10, 20, 30]));
    s.shadow = Some(TextShadow {
        offset_x: 4.0,
        offset_y: 5.0,
        blur: 6.0,
        color: [0, 0, 0, 160],
    });
    s
}

/// Inline spans: weight, italic, colour, letter-spacing and an own size per span.
fn inline() -> TextStyle {
    let spans = vec![
        span(
            "Mixed ",
            font("Inter", 48.0, 400, false),
            0.0,
            [255, 255, 255],
        ),
        span("BOLD ", font("Inter", 48.0, 700, true), 2.0, [255, 0, 0]),
        Span {
            own_size: true,
            underline: true,
            ..span(
                "big words",
                font("Inter", 64.0, 500, false),
                0.0,
                [0, 200, 255],
            )
        },
    ];
    let mut s = style("Mixed BOLD big words", spans, true);
    s.align = HAlign::Right;
    s
}

/// A family with one weight asked for 700 (synthetic bold), italic, on a rounded background.
fn synthetic() -> TextStyle {
    let text = "Bold Bebas";
    let mut s = style(
        text,
        vec![span(
            text,
            font("Bebas Neue", 56.0, 700, true),
            0.0,
            [250, 250, 250],
        )],
        false,
    );
    s.background = Some([20, 30, 40, 255]);
    s.background_radius = 12.0;
    s.padding = 10.0;
    s
}

/// Letter-spacing turns the optional ligatures off.
fn spaced() -> TextStyle {
    let text = "fi ffl -> wave";
    let mut s = style(
        text,
        vec![span(
            text,
            font("Inter", 40.0, 400, false),
            6.0,
            [200, 255, 200],
        )],
        false,
    );
    s.letter_spacing = 6.0;
    s
}

fn frame(
    style: &TextStyle,
    box_size: (f64, f64),
    relative_frame: f64,
    turned: bool,
    faces: &dyn Fn(&Font) -> Option<Drawn>,
) -> TextFrame {
    let measurer = Faces { by_font: faces };
    TextFrame {
        layout: layout(style, box_size.0, box_size.1, &measurer),
        origin: (30.0, 40.0),
        opacity: 0.9,
        placement: LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, 960.0, 540.0],
            viewport: [0.0, 0.0, 960.0, 540.0],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: MaskSet::default(),
        },
        turn: turned.then_some(Turn {
            cx: 230.0,
            cy: 140.0,
            degrees: 17.5,
            flip_h: false,
            flip_v: true,
        }),
        box_size,
        relative_frame,
        duration_in_frames: 90.0,
        fps: 30.0,
    }
}

fn digest(
    style: &TextStyle,
    box_size: (f64, f64),
    turned: bool,
    frames: &[f64],
    faces: &dyn Fn(&Font) -> Option<Drawn>,
) -> u64 {
    let mut all = String::new();
    for &f in frames {
        let fr = frame(style, box_size, f, turned, faces);
        let painted = paint(&fr, style, faces).expect("paint");
        all.push_str(&format!("{f}:{:?};", painted.draws));
    }
    fnv1a(all.as_bytes())
}

const PRESETS: [TextMotionPresetId; 17] = [
    TextMotionPresetId::Typewriter,
    TextMotionPresetId::FadeUp,
    TextMotionPresetId::Rise,
    TextMotionPresetId::Cascade,
    TextMotionPresetId::Pop,
    TextMotionPresetId::BlurIn,
    TextMotionPresetId::SlideMask,
    TextMotionPresetId::WaveIn,
    TextMotionPresetId::FadeDown,
    TextMotionPresetId::Sink,
    TextMotionPresetId::PopOut,
    TextMotionPresetId::BlurOut,
    TextMotionPresetId::TypewriterErase,
    TextMotionPresetId::Pulse,
    TextMotionPresetId::Wave,
    TextMotionPresetId::Shimmer,
    TextMotionPresetId::Swing,
];

const ORDERS: [TextMotionOrder; 4] = [
    TextMotionOrder::Forward,
    TextMotionOrder::Backward,
    TextMotionOrder::Center,
    TextMotionOrder::Random,
];

const EASINGS: [TextMotionEasing; 5] = [
    TextMotionEasing::Linear,
    TextMotionEasing::EaseIn,
    TextMotionEasing::EaseOut,
    TextMotionEasing::EaseInOut,
    TextMotionEasing::Overshoot,
];

fn effect(preset: TextMotionPresetId, k: usize, unit: Option<TextMotionUnit>) -> TextMotionEffect {
    TextMotionEffect {
        preset_id: preset,
        duration_frames: 10.0 + (k % 3) as f64 * 4.0,
        stagger_frames: 1.5 + (k % 2) as f64,
        intensity: 0.6 + (k % 4) as f64 * 0.3,
        order: ORDERS[k % ORDERS.len()],
        easing: EASINGS[k % EASINGS.len()],
        seed: 7.0 + k as f64 * 13.0,
        unit,
        offset_frames: (k % 3) as f64,
    }
}

fn spec_for(preset: TextMotionPresetId, k: usize, unit: Option<TextMotionUnit>) -> TextMotionSpec {
    let eff = effect(preset, k, unit);
    let mut spec = TextMotionSpec::default();
    match preset {
        TextMotionPresetId::FadeDown
        | TextMotionPresetId::Sink
        | TextMotionPresetId::PopOut
        | TextMotionPresetId::BlurOut
        | TextMotionPresetId::TypewriterErase => spec.out = Some(eff),
        TextMotionPresetId::Pulse
        | TextMotionPresetId::Wave
        | TextMotionPresetId::Shimmer
        | TextMotionPresetId::Swing => spec.r#loop = Some(eff),
        _ => spec.r#in = Some(eff),
    }
    spec
}

fn cases() -> Vec<(String, u64)> {
    let book = BundledFontBook::shared();
    let faces = |f: &Font| face_for(book, f).ok();
    let mut out = Vec::new();
    let statics: [(&str, TextStyle, (f64, f64), bool); 6] = [
        ("static/plain", plain(), (520.0, 260.0), false),
        ("static/inline", inline(), (560.0, 300.0), false),
        ("static/synthetic", synthetic(), (420.0, 140.0), false),
        ("static/spaced", spaced(), (600.0, 120.0), false),
        ("static/turned", plain(), (520.0, 260.0), true),
        (
            "static/scaled",
            plain().scaled(2.0, 1.5),
            (1040.0, 520.0),
            false,
        ),
    ];
    for (name, s, size, turned) in statics {
        out.push((name.to_owned(), digest(&s, size, turned, &[0.0], &faces)));
    }
    let units = [
        None,
        Some(TextMotionUnit::Character),
        Some(TextMotionUnit::Word),
        Some(TextMotionUnit::Line),
        Some(TextMotionUnit::WholeClip),
    ];
    for (k, preset) in PRESETS.into_iter().enumerate() {
        let variants: [(&str, TextStyle, (f64, f64), bool); 4] = [
            ("plain", plain(), (520.0, 260.0), false),
            ("inline", inline(), (560.0, 300.0), false),
            ("turned", synthetic(), (420.0, 140.0), true),
            ("scaled", spaced().scaled(1.5, 1.5), (900.0, 180.0), false),
        ];
        for (v, (vname, mut s, size, turned)) in variants.into_iter().enumerate() {
            s.motion = Some(spec_for(preset, k + v, units[(k + v) % units.len()]));
            out.push((
                format!("motion/{}/{vname}", preset.as_str()),
                digest(&s, size, turned, &FRAMES, &faces),
            ));
        }
    }
    let mut combined = plain();
    combined.motion = Some(TextMotionSpec {
        r#in: Some(effect(TextMotionPresetId::Rise, 1, None)),
        out: Some(effect(
            TextMotionPresetId::BlurOut,
            2,
            Some(TextMotionUnit::Word),
        )),
        r#loop: Some(effect(TextMotionPresetId::Swing, 3, None)),
    });
    out.push((
        "motion/in-out-loop/plain".to_owned(),
        digest(&combined, (520.0, 260.0), false, &FRAMES, &faces),
    ));
    out
}

#[test]
fn presets_and_static_text_paint_exactly_as_before() {
    let got = cases();
    if std::env::var_os("BLESS_TEXT_PRESETS").is_some() {
        for (name, d) in &got {
            println!("    (\"{name}\", 0x{d:016x}),");
        }
        return;
    }
    assert_eq!(got.len(), EXPECTED.len(), "the case list changed");
    let mut diffs = Vec::new();
    for ((name, d), (want_name, want)) in got.iter().zip(EXPECTED) {
        assert_eq!(name, want_name, "the case order changed");
        if *d != want {
            diffs.push(format!("{name}: 0x{d:016x} != 0x{want:016x}"));
        }
    }
    assert!(
        diffs.is_empty(),
        "text paint changed:\n{}",
        diffs.join("\n")
    );
}

const EXPECTED: [(&str, u64); 75] = [
    ("static/plain", 0x593cb2b70b677a9a),
    ("static/inline", 0xd0727d9f80df16f5),
    ("static/synthetic", 0xd1c72d0dcdf0ab30),
    ("static/spaced", 0x1744aad8984d4269),
    ("static/turned", 0x23278e1180694ae8),
    ("static/scaled", 0x5d9660600ee9d2d6),
    ("motion/typewriter/plain", 0x0abd14ae203f9147),
    ("motion/typewriter/inline", 0xa72060a4344004c3),
    ("motion/typewriter/turned", 0x1ff63e486aa61791),
    ("motion/typewriter/scaled", 0x30bf60f7323acc77),
    ("motion/fade-up/plain", 0xfb0ee07c6194bbde),
    ("motion/fade-up/inline", 0xbe4670caf6099fb8),
    ("motion/fade-up/turned", 0x8c8e4209b0a3bf70),
    ("motion/fade-up/scaled", 0x18746eb82c3e7abd),
    ("motion/rise/plain", 0xb46206a3ecac0b02),
    ("motion/rise/inline", 0x704d4edf4d5ea8e0),
    ("motion/rise/turned", 0x014c3d37de395afd),
    ("motion/rise/scaled", 0x54c7a6c261685af3),
    ("motion/cascade/plain", 0x01a3d53460c9da9c),
    ("motion/cascade/inline", 0x0b837fd8b58bc49e),
    ("motion/cascade/turned", 0x841840eb3545acac),
    ("motion/cascade/scaled", 0x7d185510a167545a),
    ("motion/pop/plain", 0xb8763a9168e717af),
    ("motion/pop/inline", 0x9916c25e3e8ac5bb),
    ("motion/pop/turned", 0x0b6525c10d7af1a7),
    ("motion/pop/scaled", 0x2d8d0edbdbe90b93),
    ("motion/blur-in/plain", 0x24f2a9830a543f61),
    ("motion/blur-in/inline", 0x7129a304d086727d),
    ("motion/blur-in/turned", 0xdb056d0a3072c05b),
    ("motion/blur-in/scaled", 0xbe03d6a3b27e4c49),
    ("motion/slide-mask/plain", 0x69302cfc5ed38b8d),
    ("motion/slide-mask/inline", 0x09200b4a935073e9),
    ("motion/slide-mask/turned", 0xfc05e2352fb4e47b),
    ("motion/slide-mask/scaled", 0xf50608bcdd644fc8),
    ("motion/wave-in/plain", 0x3fc24048b3213fdc),
    ("motion/wave-in/inline", 0x6f61e1cb088344ae),
    ("motion/wave-in/turned", 0xf8af02a8e5ad0c44),
    ("motion/wave-in/scaled", 0x4c7d76895b2d39c3),
    ("motion/fade-down/plain", 0xa88bdca1b00bd926),
    ("motion/fade-down/inline", 0xfd3f33e20da5a9b1),
    ("motion/fade-down/turned", 0xbc074a4443ffad88),
    ("motion/fade-down/scaled", 0x2981ebac386f3402),
    ("motion/sink/plain", 0xa1a518ba18d4ee91),
    ("motion/sink/inline", 0x5bbfd511ba66d396),
    ("motion/sink/turned", 0x5379534d60fc3c7b),
    ("motion/sink/scaled", 0xf5ac2bbc0318954b),
    ("motion/pop-out/plain", 0x06fb2e8559338923),
    ("motion/pop-out/inline", 0x1c51be33ee0482d8),
    ("motion/pop-out/turned", 0xaaf3cb73397c1640),
    ("motion/pop-out/scaled", 0xbea697b71ab97b73),
    ("motion/blur-out/plain", 0x93b8a0198dbed558),
    ("motion/blur-out/inline", 0xf49211eaec9a36c0),
    ("motion/blur-out/turned", 0xd3e00b1ebeb6e463),
    ("motion/blur-out/scaled", 0xffd32b551ec171c7),
    ("motion/typewriter-erase/plain", 0x21a4d50532767b6b),
    ("motion/typewriter-erase/inline", 0x4473639478f50c95),
    ("motion/typewriter-erase/turned", 0x39e5acd064f02321),
    ("motion/typewriter-erase/scaled", 0x1981b40ad38998c0),
    ("motion/pulse/plain", 0x3e947266154b9b69),
    ("motion/pulse/inline", 0xb17700dd50483932),
    ("motion/pulse/turned", 0x7d75f70dcdcd5394),
    ("motion/pulse/scaled", 0x63f1d9a2fe30a70b),
    ("motion/wave/plain", 0xd92683d02f5d3841),
    ("motion/wave/inline", 0x97683b8f46a2a321),
    ("motion/wave/turned", 0x4ef2e4d6ee02506c),
    ("motion/wave/scaled", 0xd0b36f680eef57cb),
    ("motion/shimmer/plain", 0x296ce9f9f59604a1),
    ("motion/shimmer/inline", 0xe76ae5270a51f5ef),
    ("motion/shimmer/turned", 0x3aa2a8c45bd9deba),
    ("motion/shimmer/scaled", 0x3e181554696b4c7d),
    ("motion/swing/plain", 0x0029a6c84337bd2d),
    ("motion/swing/inline", 0x37678c2c55b7cbf0),
    ("motion/swing/turned", 0xbb7215d59c267158),
    ("motion/swing/scaled", 0xdf28d42909639101),
    ("motion/in-out-loop/plain", 0x30cd555ae402df47),
];
