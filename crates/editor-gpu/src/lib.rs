//! The v2 engine's GPU side (Master Plan v8, section 2.4: `editor-gpu`).
//!
//! - [`device`]: the one `wgpu` device, on the platform's own API (Metal; DX12 on Windows, never the default Vulkan).
//! - [`interop`]: decoder surfaces imported as textures without a CPU copy, held by a [`interop::FrameLease`] until the
//!   GPU has finished with them. Platform types live only in `interop/` and `viewport/` (plan 4.1, 5.4).
//! - [`compositing`]: layers drawn onto the canvas as 0.1.11's Canvas 2D places them (Gate C).
//! - [`color`]: the input transform from the decoder's YCbCr to linear Rec.2020 in `rgba16float` (plan section 6).
//! - [`effects`]: 0.1.11's GPU effects with their WGSL unchanged (optical flow first).
//! - [`viewport`]: presentation behind the `FramePresenter` trait, with the shared-texture ring the shell opens
//!   (plan 5.4).
//! - [`reduce`]: 0.1.11's preview frame reduction, the two-pass form of the staging.
//! - [`text`]: a text's picture, its background and glyphs filled by `vello_gpu` as Chrome's canvas holds them (Gate C).
//! - [`effect_chain`]: 0.1.11's GPU effects run on a layer's canvas as its canvas route runs them (Gate C).
//! - [`transitions`]: 0.1.11's GPU transition shaders, run on two participants' pictures (Gate C).
//! - [`stage`]: the `ClipStage` seam through which a vertical's per-clip GPU stage (the stabilization warp) plugs into
//!   the render path.
pub mod color;
mod compile;
pub mod compositing;
pub mod device;
pub mod effect_chain;
pub mod effects;
pub mod input_color;
pub mod interop;
pub mod pool;
pub mod reduce;
pub mod scopes;
pub mod stage;
pub mod text;
pub mod transitions;
pub mod viewport;
