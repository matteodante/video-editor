#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod audio;
pub mod audio_dsp;
pub mod auto_orient;
pub mod commands;
pub mod compose;
pub mod cube;
pub mod effects;
pub mod expression;
pub mod graph;
pub mod interchange;
pub mod journal;
pub mod keyframes;
pub mod lottie;
pub mod loudness;
pub mod motion;
pub mod multicam;
pub mod outline;
pub mod particles;
pub mod pin;
pub mod preview;
pub mod project;
pub mod property_registry;
pub mod puppet;
pub mod render_plan;
pub mod scene3d;
pub(crate) mod scene3d_bounds;
pub mod scene3d_lights;
pub mod session;
pub mod shape;
pub mod shape_ops;
pub mod subtitle;
pub mod template;
pub mod text;
pub mod text_animator;
pub mod text_motion;
pub mod time;
pub mod timeline;
pub mod track;
pub mod transcript;
pub mod transforms;
pub mod transitions;
pub mod ui_meta;
