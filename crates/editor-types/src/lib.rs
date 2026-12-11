#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod blend;
pub mod compose;
pub mod layer;
pub mod property;
pub mod scene3d;
pub mod text;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rational {
    pub num: i64,
    pub den: i64,
}

impl Rational {
    pub fn new(num: i64, den: i64) -> Option<Self> {
        match den {
            0 => None,
            d if d < 0 => Some(Self { num: -num, den: -d }),
            d => Some(Self { num, den: d }),
        }
    }

    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Nv12,
    P010,
    P210,
}

impl PixelFormat {
    pub fn bit_depth(self) -> u32 {
        match self {
            Self::Nv12 => 8,
            Self::P010 | Self::P210 => 10,
        }
    }

    pub fn bytes_per_sample(self) -> u32 {
        match self {
            Self::Nv12 => 1,
            Self::P010 | Self::P210 => 2,
        }
    }

    pub fn chroma_height(self, height: u32) -> u32 {
        match self {
            Self::Nv12 | Self::P010 => height.div_ceil(2),
            Self::P210 => height,
        }
    }
}

/// The precision a project keeps every intermediate picture in.
///
/// `Float16` is the default: half-float pictures, display-referred, with the effect shaders' colour clamps at 1.0.
/// `Float32` keeps the pictures in full float and lifts every colour clamp above 1.0, so super-white values survive
/// blurs, glows, curves and transitions; it needs an adapter that filters 32-bit float textures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkingFormat {
    #[default]
    Float16,
    Float32,
}

impl WorkingFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Float16 => "float16",
            Self::Float32 => "float32",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "float16" => Some(Self::Float16),
            "float32" => Some(Self::Float32),
            _ => None,
        }
    }

    /// Bytes one RGBA texel of a working picture takes.
    pub fn bytes_per_pixel(self) -> u64 {
        match self {
            Self::Float16 => 8,
            Self::Float32 => 16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Primaries {
    Bt709,
    Bt2020,
    DisplayP3,
    Unspecified,
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transfer {
    /// BT.709 / BT.601 / BT.2020 10-bit: the same camera curve (H.273 values 1, 6, 14).
    Bt709,
    Srgb,
    Pq,
    Hlg,
    Linear,
    Unspecified,
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    Bt709,
    Bt601,
    Bt2020Ncl,
    Unspecified,
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Range {
    Limited,
    Full,
    Unspecified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorInfo {
    pub primaries: Primaries,
    pub transfer: Transfer,
    pub matrix: Matrix,
    pub range: Range,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    pub pts: i64,
    pub time_base: Rational,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub color: ColorInfo,
}

impl FrameInfo {
    pub fn seconds(&self) -> f64 {
        self.pts as f64 * self.time_base.as_f64()
    }
}

/// A frame held in platform memory that the GPU side can import without a copy: a decoder's output or an encoder's
/// empty buffer. This is how a surface crosses from `editor-media` to `editor-gpu` with neither depending on the other
/// and no platform type in this crate: the handle is an opaque pointer whose meaning is per platform (macOS: a
/// `CVPixelBufferRef`).
///
/// # Safety
/// `raw()` returns, for as long as the value lives, a valid handle of the platform's kind: on macOS a
/// `CVPixelBufferRef` backed by an IOSurface, in a biplanar 4:2:0 layout matching the [`FrameInfo::format`] it is
/// imported with (`420v`/`420f` for NV12, `x420`/`xf20` for P010); the GPU side checks the layout and refuses a
/// mismatch, but relies on the kind. The value may be moved to and dropped on another thread.
pub unsafe trait NativeSurface: Send + Sync + 'static {
    fn raw(&self) -> *mut core::ffi::c_void;
}

/// An owned platform hardware decoder device handed from `editor-gpu` to `editor-media` without either crate
/// depending on the other or `editor-engine` touching `unsafe` or raw pointers.
///
/// # Safety
/// `into_raw` consumes `self` and transfers ownership of one valid, non-null COM reference to a
/// multithread-protected `ID3D11Device` (Windows). Dropping `self` without calling `into_raw` must release that
/// reference.
pub unsafe trait NativeDecoderDevice: Send + Sync + 'static {
    fn into_raw(self) -> *mut core::ffi::c_void;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rational_keeps_its_denominator_positive() {
        assert_eq!(Rational::new(1, -2), Some(Rational { num: -1, den: 2 }));
        assert_eq!(Rational::new(3, 0), None);
        assert_eq!(
            Rational::new(1001, 60000).unwrap().as_f64(),
            1001.0 / 60000.0
        );
    }

    #[test]
    fn p010_is_ten_bits_in_two_bytes() {
        assert_eq!(PixelFormat::P010.bit_depth(), 10);
        assert_eq!(PixelFormat::P010.bytes_per_sample(), 2);
        assert_eq!(PixelFormat::P210.bit_depth(), 10);
        assert_eq!(PixelFormat::P210.bytes_per_sample(), 2);
        assert_eq!(PixelFormat::P210.chroma_height(1080), 1080);
        assert_eq!(PixelFormat::P010.chroma_height(1080), 540);
        assert_eq!(PixelFormat::Nv12.bytes_per_sample(), 1);
    }
}
