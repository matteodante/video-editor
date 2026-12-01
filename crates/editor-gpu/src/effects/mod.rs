//! The editor's effects on the GPU, ported from 0.1.11 with its WGSL unchanged (`wgsl/`, copied by
//! `v2/tools/extract-wgsl.ts`). Each is held to 0.1.11's CPU twin or golden frames by a gate.
//!
//! - [`flow`]: optical flow between two frames and the frame made between them (designs 11.12, 11.24).
//! - [`blur`]: the vector motion blur along each pixel's motion, from the flows of the gaps around a frame (design 9.2).
//!
//! Input contract, as in 0.1.11: the pictures are `rgba16float` textures of display-referred code values (0.1.11's
//! staged pictures: the file's R'G'B' as Chrome shows them), not the linear Rec.2020 that `color::YuvToLinear` writes.
//! The flow's luma weighs code values and the blur turns them into light with the sRGB curve itself. Which reading of a
//! BT.709 file the engine works in is a decision still open (AGENTS.md, for Matteo), so nothing connects these effects
//! to `YuvToLinear`'s output yet.
pub mod blur;
pub mod flow;
