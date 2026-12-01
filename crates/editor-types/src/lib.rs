//! Types every crate of the v2 engine shares (Master Plan v8, section 2.5). Nothing here depends on FFmpeg, a GPU
//! API or a platform: a decoder describes its frames with these, and the GPU side reads them, without either knowing
//! the other.

pub mod blend;
pub mod compose;
pub mod text;

/// An exact fraction, as FFmpeg's time bases and frame rates are (`AVRational`), always with a positive denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rational {
    pub num: i64,
    pub den: i64,
}

impl Rational {
    /// `None` when `den` is zero.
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

/// How a frame's pixels are laid out in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    /// 8-bit 4:2:0, a luma plane and an interleaved CbCr plane at half size.
    Nv12,
    /// 10-bit 4:2:0 in 16-bit words (the 10 bits are the high ones), laid out as NV12.
    P010,
    /// 10-bit 4:2:2 in 16-bit words (the 10 bits are the high ones), a luma plane and a full-height half-width CbCr plane.
    P210,
}

impl PixelFormat {
    pub fn bit_depth(self) -> u32 {
        match self {
            Self::Nv12 => 8,
            Self::P010 | Self::P210 => 10,
        }
    }

    /// Bytes of one sample in memory.
    pub fn bytes_per_sample(self) -> u32 {
        match self {
            Self::Nv12 => 1,
            Self::P010 | Self::P210 => 2,
        }
    }

    /// Height in rows of the interleaved CbCr plane for a luma plane of `height` rows.
    pub fn chroma_height(self, height: u32) -> u32 {
        match self {
            Self::Nv12 | Self::P010 => height.div_ceil(2),
            Self::P210 => height,
        }
    }
}

/// The colour primaries a stream signals (ITU-T H.273 code points, the same numbers as FFmpeg's `AVColorPrimaries`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Primaries {
    Bt709,
    Bt2020,
    DisplayP3,
    Unspecified,
    Other(u32),
}

/// The transfer characteristic a stream signals (H.273, FFmpeg's `AVColorTransferCharacteristic`).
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

/// The YCbCr matrix a stream signals (H.273, FFmpeg's `AVColorSpace`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    Bt709,
    Bt601,
    Bt2020Ncl,
    Unspecified,
    Other(u32),
}

/// Whether the samples use the limited ("video", 16-235 at 8 bits) or the full range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Range {
    Limited,
    Full,
    Unspecified,
}

/// What a stream says about its colour; `Unspecified` stays unspecified here and is resolved by the colour engine,
/// never silently by a decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorInfo {
    pub primaries: Primaries,
    pub transfer: Transfer,
    pub matrix: Matrix,
    pub range: Range,
}

/// What a decoded frame is, apart from where its pixels are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    /// Presentation time in `time_base` units.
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
