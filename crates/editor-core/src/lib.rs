//! The v2 engine's model and orchestration (Master Plan v8, section 2.4: `editor-core`). It starts with what Gate B's
//! speed ramp needs: the exact arithmetic of time (`time`) and the speed curves of a clip (`timeline::speed`), ported
//! from 0.1.11 (`studio/src/studio/time`, `studio/src/studio/speed`) operation for operation and held to its answers
//! by `tests/speed_oracle.rs`. Gate C adds where a layer lands on the canvas (`transforms`, held to 0.1.11's answers by
//! `tests/placement_oracle.rs`), the reader of 0.1.11's project files (`project`), a layer turned into the compositor's
//! draw (`compose`) and a mask's outline as Chrome draws 0.1.11's shapes (`outline`).
pub mod audio;
pub mod audio_dsp;
pub mod compose;
pub mod cube;
pub mod document;
pub mod effects;
pub mod expression;
pub mod graph;
pub mod keyframes;
pub mod lottie;
pub mod motion;
pub mod outline;
pub mod pin;
pub mod preview;
pub mod project;
pub mod shape;
pub mod subtitle;
pub mod text;
pub mod text_motion;
pub mod time;
pub mod timeline;
pub mod transforms;
pub mod transitions;
