#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
pub mod color;
mod compile;
pub mod compositing;
pub mod device;
pub mod effect_chain;
pub mod effects;
pub mod hdr;
pub mod input_color;
pub mod interop;
pub mod pool;
pub mod reduce;
pub mod scene3d;
pub mod scopes;
pub mod stage;
pub mod styles;
#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub mod test_support;
pub mod text;
pub mod transitions;
pub mod viewport;
pub mod wgpu_util;
pub mod working;
