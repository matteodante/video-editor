#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
pub mod ahead;
pub mod audio;
pub mod cpu_decoder;
pub mod decode;
pub mod encode;
pub mod encode_trim;
pub mod index;
pub mod picture;
pub mod probe;
pub mod svg;
mod svg_preflight;
pub mod thread;
pub mod thumbnail;
