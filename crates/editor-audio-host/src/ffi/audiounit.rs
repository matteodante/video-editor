//! macOS AudioUnit (AudioToolbox / CoreAudio system frameworks) ABI loader, scanner, and live
//! stereo effect host. Compiles cleanly on non-macOS targets with `UnsupportedPlatform` errors.

use crate::ffi::AudioPluginInstance;
use crate::{PluginDescriptor, PluginHostError, PluginParamInfo};

/// Four-character OSType identifier packed into a big-endian `u32`.
pub const fn fourcc(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}

pub fn format_fourcc(code: u32) -> String {
    let bytes = code.to_be_bytes();
    bytes
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

/// Parses an AudioUnit ID formatted as `<type>:<subtype>:<manufacturer>` (each 4 ASCII chars).
pub fn parse_au_id(id: &str) -> Option<(u32, u32, u32)> {
    let mut parts = id.split(':');
    let parse_one = |s: &str| -> Option<u32> {
        let b = s.as_bytes();
        if b.len() != 4 {
            return None;
        }
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let ty = parse_one(parts.next()?)?;
    let sub = parse_one(parts.next()?)?;
    let mfg = parse_one(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((ty, sub, mfg))
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use crate::PluginFormat;
    use std::ffi::{CStr, c_char, c_void};

    const K_AUDIO_UNIT_TYPE_EFFECT: u32 = fourcc(b"aufx");
    const K_AUDIO_UNIT_TYPE_MUSIC_EFFECT: u32 = fourcc(b"aumf");
    const K_AUDIO_UNIT_PROPERTY_LATENCY: u32 = 12;
    const K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
    const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
    const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;
    const K_AUDIO_UNIT_SCOPE_OUTPUT: u32 = 2;
    const K_AUDIO_FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
    const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
    const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
    const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 1 << 5;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioComponentDescription {
        component_type: u32,
        component_sub_type: u32,
        component_manufacturer: u32,
        component_flags: u32,
        component_flags_mask: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioStreamBasicDescription {
        sample_rate: f64,
        format_id: u32,
        format_flags: u32,
        bytes_per_packet: u32,
        frames_per_packet: u32,
        bytes_per_frame: u32,
        channels_per_frame: u32,
        bits_per_channel: u32,
        reserved: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioTimeStamp {
        sample_time: f64,
        host_time: u64,
        rate_scalar: f64,
        word_clock_time: u64,
        smpte_time: [u8; 24],
        flags: u32,
        reserved: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioBuffer {
        number_channels: u32,
        data_byte_size: u32,
        data: *mut c_void,
    }

    #[repr(C)]
    struct StereoAudioBufferList {
        number_buffers: u32,
        buffers: [AudioBuffer; 2],
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioComponentFindNext(
            in_component: *mut c_void,
            in_desc: *const AudioComponentDescription,
        ) -> *mut c_void;
        fn AudioComponentCopyName(in_component: *mut c_void, out_name: *mut *const c_void) -> i32;
        fn AudioComponentGetDescription(
            in_component: *mut c_void,
            out_desc: *mut AudioComponentDescription,
        ) -> i32;
        fn AudioComponentGetVersion(in_component: *mut c_void, out_version: *mut u32) -> i32;
        fn AudioComponentInstanceNew(
            in_component: *mut c_void,
            out_instance: *mut *mut c_void,
        ) -> i32;
        fn AudioComponentInstanceDispose(in_instance: *mut c_void) -> i32;
        fn AudioUnitInitialize(in_unit: *mut c_void) -> i32;
        fn AudioUnitUninitialize(in_unit: *mut c_void) -> i32;
        fn AudioUnitReset(in_unit: *mut c_void, in_scope: u32, in_element: u32) -> i32;
        fn AudioUnitSetProperty(
            in_unit: *mut c_void,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            in_data: *const c_void,
            in_data_size: u32,
        ) -> i32;
        fn AudioUnitGetProperty(
            in_unit: *mut c_void,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            out_data: *mut c_void,
            io_data_size: *mut u32,
        ) -> i32;
        fn AudioUnitSetParameter(
            in_unit: *mut c_void,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            in_value: f32,
            in_buffer_offset_in_frames: u32,
        ) -> i32;
        fn AudioUnitRender(
            in_unit: *mut c_void,
            io_action_flags: *mut u32,
            in_time_stamp: *const AudioTimeStamp,
            in_output_bus_number: u32,
            in_number_frames: u32,
            io_data: *mut StereoAudioBufferList,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> bool;
        fn CFRelease(cf: *const c_void);
    }

    pub fn scan_system_audiounits() -> Vec<PluginDescriptor> {
        let mut results = Vec::new();
        for comp_type in [K_AUDIO_UNIT_TYPE_EFFECT, K_AUDIO_UNIT_TYPE_MUSIC_EFFECT] {
            let query = AudioComponentDescription {
                component_type: comp_type,
                ..AudioComponentDescription::default()
            };
            let mut comp = std::ptr::null_mut();
            loop {
                // SAFETY: Iterating macOS AudioToolbox component registry.
                comp = unsafe { AudioComponentFindNext(comp, &query) };
                if comp.is_null() {
                    break;
                }
                let mut desc = AudioComponentDescription::default();
                let mut version = 0u32;
                let mut name_cf: *const c_void = std::ptr::null();
                // SAFETY: `comp` is non-null component returned by `AudioComponentFindNext`.
                let full_name = unsafe {
                    let _ = AudioComponentGetDescription(comp, &mut desc);
                    let _ = AudioComponentGetVersion(comp, &mut version);
                    if AudioComponentCopyName(comp, &mut name_cf) == 0 && !name_cf.is_null() {
                        let mut buf = [0 as c_char; 256];
                        let ok = CFStringGetCString(
                            name_cf,
                            buf.as_mut_ptr(),
                            buf.len() as isize,
                            K_CF_STRING_ENCODING_UTF8,
                        );
                        CFRelease(name_cf);
                        if ok {
                            CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
                        } else {
                            String::new()
                        }
                    } else {
                        String::new()
                    }
                };
                let (vendor, name) = match full_name.split_once(": ") {
                    Some((v, n)) => (v.to_owned(), n.to_owned()),
                    None => (format_fourcc(desc.component_manufacturer), full_name),
                };
                let id = format!(
                    "{}:{}:{}",
                    format_fourcc(desc.component_type),
                    format_fourcc(desc.component_sub_type),
                    format_fourcc(desc.component_manufacturer)
                );
                let version_str = format!(
                    "{}.{}.{}",
                    (version >> 16) & 0xFF,
                    (version >> 8) & 0xFF,
                    version & 0xFF
                );
                results.push(PluginDescriptor {
                    id: id.clone(),
                    name,
                    vendor,
                    version: version_str,
                    format: PluginFormat::AudioUnit,
                    path: format!("au://{id}"),
                    category: "audio-effect".into(),
                    has_gui: true,
                    initial_latency_samples: 0,
                    parameters: Vec::new(),
                });
            }
        }
        results
    }

    pub struct AudioUnitInstance {
        unit: *mut c_void,
        plugin_id: String,
        sample_rate: u32,
        latency_samples: u32,
        sample_time: f64,
    }

    // SAFETY: Driven from a single worker thread.
    unsafe impl Send for AudioUnitInstance {}

    impl AudioUnitInstance {
        pub fn load(plugin_id: &str, sample_rate: u32) -> Result<Self, PluginHostError> {
            let (ty, sub, mfg) = parse_au_id(plugin_id).ok_or_else(|| {
                PluginHostError::InvalidPlugin(format!("invalid AudioUnit id `{plugin_id}`"))
            })?;
            let desc = AudioComponentDescription {
                component_type: ty,
                component_sub_type: sub,
                component_manufacturer: mfg,
                component_flags: 0,
                component_flags_mask: 0,
            };
            // SAFETY: AudioToolbox standard instantiation & initialization.
            unsafe {
                let comp = AudioComponentFindNext(std::ptr::null_mut(), &desc);
                if comp.is_null() {
                    return Err(PluginHostError::NotFound(format!(
                        "AudioUnit `{plugin_id}` not installed"
                    )));
                }
                let mut unit: *mut c_void = std::ptr::null_mut();
                let status = AudioComponentInstanceNew(comp, &mut unit);
                if status != 0 || unit.is_null() {
                    return Err(PluginHostError::InvalidPlugin(format!(
                        "AudioComponentInstanceNew failed (OSStatus {status})"
                    )));
                }
                let stream = AudioStreamBasicDescription {
                    sample_rate: f64::from(sample_rate),
                    format_id: K_AUDIO_FORMAT_LINEAR_PCM,
                    format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT
                        | K_AUDIO_FORMAT_FLAG_IS_PACKED
                        | K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED,
                    bytes_per_packet: 4,
                    frames_per_packet: 1,
                    bytes_per_frame: 4,
                    channels_per_frame: 2,
                    bits_per_channel: 32,
                    reserved: 0,
                };
                let size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
                let _ = AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    0,
                    (&stream as *const AudioStreamBasicDescription).cast::<c_void>(),
                    size,
                );
                let _ = AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_OUTPUT,
                    0,
                    (&stream as *const AudioStreamBasicDescription).cast::<c_void>(),
                    size,
                );
                let init_status = AudioUnitInitialize(unit);
                if init_status != 0 {
                    let _ = AudioComponentInstanceDispose(unit);
                    return Err(PluginHostError::InvalidPlugin(format!(
                        "AudioUnitInitialize failed (OSStatus {init_status})"
                    )));
                }
                let mut latency_sec = 0.0_f64;
                let mut lat_size = std::mem::size_of::<f64>() as u32;
                let _ = AudioUnitGetProperty(
                    unit,
                    K_AUDIO_UNIT_PROPERTY_LATENCY,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    (&mut latency_sec as *mut f64).cast::<c_void>(),
                    &mut lat_size,
                );
                let latency_samples =
                    (latency_sec.max(0.0) * f64::from(sample_rate)).round() as u32;
                Ok(Self {
                    unit,
                    plugin_id: plugin_id.to_owned(),
                    sample_rate,
                    latency_samples,
                    sample_time: 0.0,
                })
            }
        }
    }

    impl AudioPluginInstance for AudioUnitInstance {
        fn plugin_id(&self) -> &str {
            &self.plugin_id
        }

        fn latency_samples(&self) -> u32 {
            self.latency_samples
        }

        fn parameters(&self) -> Vec<PluginParamInfo> {
            Vec::new()
        }

        fn set_parameter(&mut self, param_id: u32, value: f64) {
            // SAFETY: `self.unit` is an initialized AudioUnit instance.
            unsafe {
                let _ = AudioUnitSetParameter(
                    self.unit,
                    param_id,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    value as f32,
                    0,
                );
            }
        }

        fn reset(&mut self) {
            // SAFETY: `self.unit` is initialized.
            unsafe {
                let _ = AudioUnitReset(self.unit, K_AUDIO_UNIT_SCOPE_GLOBAL, 0);
            }
            self.sample_time = 0.0;
        }

        fn process_stereo(
            &mut self,
            in_l: &[f32],
            in_r: &[f32],
            out_l: &mut [f32],
            out_r: &mut [f32],
        ) {
            let frames = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());
            if frames == 0 {
                return;
            }
            out_l[..frames].copy_from_slice(&in_l[..frames]);
            out_r[..frames].copy_from_slice(&in_r[..frames]);
            let mut flags = 0u32;
            let ts = AudioTimeStamp {
                sample_time: self.sample_time,
                flags: 1, // kAudioTimeStampSampleTimeValid
                ..AudioTimeStamp::default()
            };
            let mut list = StereoAudioBufferList {
                number_buffers: 2,
                buffers: [
                    AudioBuffer {
                        number_channels: 1,
                        data_byte_size: (frames * 4) as u32,
                        data: out_l.as_mut_ptr().cast::<c_void>(),
                    },
                    AudioBuffer {
                        number_channels: 1,
                        data_byte_size: (frames * 4) as u32,
                        data: out_r.as_mut_ptr().cast::<c_void>(),
                    },
                ],
            };
            // SAFETY: Non-interleaved stereo buffers stay valid for `frames`.
            unsafe {
                let status =
                    AudioUnitRender(self.unit, &mut flags, &ts, 0, frames as u32, &mut list);
                if status != 0 {
                    out_l[..frames].copy_from_slice(&in_l[..frames]);
                    out_r[..frames].copy_from_slice(&in_r[..frames]);
                }
            }
            self.sample_time += frames as f64;
            let _ = self.sample_rate;
        }
    }

    impl Drop for AudioUnitInstance {
        fn drop(&mut self) {
            if !self.unit.is_null() {
                // SAFETY: Disposing initialized AudioUnit exactly once.
                unsafe {
                    let _ = AudioUnitUninitialize(self.unit);
                    let _ = AudioComponentInstanceDispose(self.unit);
                }
                self.unit = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::{AudioUnitInstance, scan_system_audiounits};

#[cfg(not(target_os = "macos"))]
pub fn scan_system_audiounits() -> Vec<PluginDescriptor> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub struct AudioUnitInstance;

#[cfg(not(target_os = "macos"))]
impl AudioUnitInstance {
    pub fn load(plugin_id: &str, _sample_rate: u32) -> Result<Self, PluginHostError> {
        Err(PluginHostError::UnsupportedPlatform(format!(
            "AudioUnit `{plugin_id}` is only available on macOS"
        )))
    }
}

#[cfg(not(target_os = "macos"))]
impl AudioPluginInstance for AudioUnitInstance {
    fn plugin_id(&self) -> &str {
        ""
    }
    fn latency_samples(&self) -> u32 {
        0
    }
    fn parameters(&self) -> Vec<PluginParamInfo> {
        Vec::new()
    }
    fn set_parameter(&mut self, _param_id: u32, _value: f64) {}
    fn reset(&mut self) {}
    fn process_stereo(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let n = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());
        out_l[..n].copy_from_slice(&in_l[..n]);
        out_r[..n].copy_from_slice(&in_r[..n]);
    }
}
