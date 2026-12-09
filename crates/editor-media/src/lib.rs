#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
pub mod ahead;
pub mod audio;
pub mod decode;
pub mod encode;
pub mod index;
pub mod picture;
pub mod probe;
pub mod thread;
pub mod thumbnail;
