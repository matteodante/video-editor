//! Steinberg VST3 SDK >= 3.8.0 (MIT license) minimal COM ABI bindings, bundle inspector, and
//! live stereo `IComponent` / `IAudioProcessor` / `IEditController` / `IPlugView` host.
//!
//! Uses only the clean MIT-licensed VST 3.8.0 C++ COM binary layout (`FUnknown`, `IPluginFactory`,
//! `IPluginFactory2`, `IComponent`, `IAudioProcessor`, `IPlugView`) with zero proprietary SDK
//! headers or copyleft crates.

use crate::ffi::AudioPluginInstance;
use crate::ffi::dynlib::DynamicLibrary;
use crate::{
    NativeWindowHandle, PluginDescriptor, PluginFormat, PluginHostError, PluginParamInfo,
    PluginWindowBounds,
};
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};

pub type TResult = i32;
pub type TUID = [u8; 16];

pub const K_RESULT_OK: TResult = 0;

/// COM IIDs defined by Steinberg VST3 (MIT >= 3.8.0).
/// Windows uses COM mixed-endian layout; macOS/Linux use big-endian layout.
#[cfg(windows)]
const IID_IPLUGIN_FACTORY2: TUID = [
    0x50, 0xB6, 0x07, 0x00, 0x4B, 0xF2, 0x0B, 0x4C, 0xA4, 0x64, 0xED, 0xB9, 0xF0, 0x0B, 0x2A, 0xBB,
];
#[cfg(not(windows))]
const IID_IPLUGIN_FACTORY2: TUID = [
    0x00, 0x07, 0xB6, 0x50, 0xF2, 0x4B, 0x4C, 0x0B, 0xA4, 0x64, 0xED, 0xB9, 0xF0, 0x0B, 0x2A, 0xBB,
];

#[cfg(windows)]
const IID_ICOMPONENT: TUID = [
    0x31, 0xFF, 0x31, 0xE8, 0xD5, 0xF2, 0x01, 0x43, 0x92, 0x8E, 0xBB, 0xEE, 0x25, 0x69, 0x78, 0x02,
];
#[cfg(not(windows))]
const IID_ICOMPONENT: TUID = [
    0xE8, 0x31, 0xFF, 0x31, 0xF2, 0xD5, 0x43, 0x01, 0x92, 0x8E, 0xBB, 0xEE, 0x25, 0x69, 0x78, 0x02,
];

#[cfg(windows)]
const IID_IAUDIO_PROCESSOR: TUID = [
    0x99, 0x3F, 0x04, 0x42, 0xDA, 0xB7, 0x3C, 0x45, 0xA5, 0x69, 0xE7, 0x9D, 0x9A, 0xAE, 0xC3, 0x3D,
];
#[cfg(not(windows))]
const IID_IAUDIO_PROCESSOR: TUID = [
    0x42, 0x04, 0x3F, 0x99, 0xB7, 0xDA, 0x45, 0x3C, 0xA5, 0x69, 0xE7, 0x9D, 0x9A, 0xAE, 0xC3, 0x3D,
];

const K_AUDIO_EFFECT_CLASS: &str = "Audio Module Class";
const K_PLATFORM_TYPE_HWND: &[u8] = b"HWND\0";
const K_PLATFORM_TYPE_NSVIEW: &[u8] = b"NSView\0";

#[repr(C)]
pub struct FUnknownVtbl {
    pub query_interface: unsafe extern "system" fn(
        this: *mut c_void,
        iid: *const TUID,
        obj: *mut *mut c_void,
    ) -> TResult,
    pub add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub release: unsafe extern "system" fn(this: *mut c_void) -> u32,
}

#[repr(C)]
pub struct PFactoryInfo {
    pub vendor: [c_char; 64],
    pub url: [c_char; 256],
    pub email: [c_char; 128],
    pub flags: i32,
}

#[repr(C)]
pub struct PClassInfo {
    pub cid: TUID,
    pub cardinality: i32,
    pub category: [c_char; 32],
    pub name: [c_char; 64],
}

#[repr(C)]
pub struct PClassInfo2 {
    pub cid: TUID,
    pub cardinality: i32,
    pub category: [c_char; 32],
    pub name: [c_char; 64],
    pub class_flags: u32,
    pub sub_categories: [c_char; 128],
    pub vendor: [c_char; 64],
    pub version: [c_char; 64],
    pub sdk_version: [c_char; 64],
}

#[repr(C)]
pub struct IPluginFactoryVtbl {
    pub base: FUnknownVtbl,
    pub get_factory_info:
        unsafe extern "system" fn(this: *mut c_void, info: *mut PFactoryInfo) -> TResult,
    pub count_classes: unsafe extern "system" fn(this: *mut c_void) -> i32,
    pub get_class_info:
        unsafe extern "system" fn(this: *mut c_void, index: i32, info: *mut PClassInfo) -> TResult,
    pub create_instance: unsafe extern "system" fn(
        this: *mut c_void,
        cid: *const c_char,
        iid: *const c_char,
        obj: *mut *mut c_void,
    ) -> TResult,
}

#[repr(C)]
pub struct IPluginFactory2Vtbl {
    pub base: IPluginFactoryVtbl,
    pub get_class_info2:
        unsafe extern "system" fn(this: *mut c_void, index: i32, info: *mut PClassInfo2) -> TResult,
}

#[repr(C)]
pub struct IPluginBaseVtbl {
    pub base: FUnknownVtbl,
    pub initialize: unsafe extern "system" fn(this: *mut c_void, context: *mut c_void) -> TResult,
    pub terminate: unsafe extern "system" fn(this: *mut c_void) -> TResult,
}

#[repr(C)]
pub struct IComponentVtbl {
    pub base: IPluginBaseVtbl,
    pub get_controller_class_id:
        unsafe extern "system" fn(this: *mut c_void, class_id: *mut TUID) -> TResult,
    pub set_io_mode: unsafe extern "system" fn(this: *mut c_void, mode: i32) -> TResult,
    pub get_bus_count:
        unsafe extern "system" fn(this: *mut c_void, media_type: i32, dir: i32) -> i32,
    pub get_bus_info: unsafe extern "system" fn(
        this: *mut c_void,
        media_type: i32,
        dir: i32,
        index: i32,
        bus: *mut c_void,
    ) -> TResult,
    pub get_routing_info: unsafe extern "system" fn(
        this: *mut c_void,
        in_info: *mut c_void,
        out_info: *mut c_void,
    ) -> TResult,
    pub activate_bus: unsafe extern "system" fn(
        this: *mut c_void,
        media_type: i32,
        dir: i32,
        index: i32,
        state: u8,
    ) -> TResult,
    pub set_active: unsafe extern "system" fn(this: *mut c_void, state: u8) -> TResult,
    pub set_state: unsafe extern "system" fn(this: *mut c_void, state: *mut c_void) -> TResult,
    pub get_state: unsafe extern "system" fn(this: *mut c_void, state: *mut c_void) -> TResult,
}

#[repr(C)]
pub struct ProcessSetup {
    pub process_mode: i32,
    pub symbolic_sample_size: i32,
    pub max_samples_per_block: i32,
    pub sample_rate: f64,
}

#[repr(C)]
pub union AudioBusBuffersPtr {
    pub channel_buffers32: *mut *mut f32,
    pub channel_buffers64: *mut *mut f64,
}

#[repr(C)]
pub struct AudioBusBuffers {
    pub num_channels: i32,
    pub silence_flags: u64,
    pub buffers: AudioBusBuffersPtr,
}

#[repr(C)]
pub struct ProcessData {
    pub process_mode: i32,
    pub symbolic_sample_size: i32,
    pub num_samples: i32,
    pub num_inputs: i32,
    pub num_outputs: i32,
    pub inputs: *mut AudioBusBuffers,
    pub outputs: *mut AudioBusBuffers,
    pub input_parameter_changes: *mut c_void,
    pub output_parameter_changes: *mut c_void,
    pub input_events: *mut c_void,
    pub output_events: *mut c_void,
    pub process_context: *mut c_void,
}

#[repr(C)]
pub struct IAudioProcessorVtbl {
    pub base: FUnknownVtbl,
    pub set_bus_arrangements: unsafe extern "system" fn(
        this: *mut c_void,
        inputs: *mut u64,
        num_ins: i32,
        outputs: *mut u64,
        num_outs: i32,
    ) -> TResult,
    pub get_bus_arrangement: unsafe extern "system" fn(
        this: *mut c_void,
        dir: i32,
        index: i32,
        arr: *mut u64,
    ) -> TResult,
    pub can_process_sample_size:
        unsafe extern "system" fn(this: *mut c_void, symbolic_sample_size: i32) -> TResult,
    pub get_latency_samples: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub setup_processing:
        unsafe extern "system" fn(this: *mut c_void, setup: *mut ProcessSetup) -> TResult,
    pub set_processing: unsafe extern "system" fn(this: *mut c_void, state: u8) -> TResult,
    pub process: unsafe extern "system" fn(this: *mut c_void, data: *mut ProcessData) -> TResult,
    pub get_tail_samples: unsafe extern "system" fn(this: *mut c_void) -> u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ViewRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
pub struct IPlugViewVtbl {
    pub base: FUnknownVtbl,
    pub is_platform_type_supported:
        unsafe extern "system" fn(this: *mut c_void, type_name: *const c_char) -> TResult,
    pub attached: unsafe extern "system" fn(
        this: *mut c_void,
        parent: *mut c_void,
        type_name: *const c_char,
    ) -> TResult,
    pub removed: unsafe extern "system" fn(this: *mut c_void) -> TResult,
    pub on_wheel: unsafe extern "system" fn(this: *mut c_void, distance: f32) -> TResult,
    pub on_key_down: unsafe extern "system" fn(
        this: *mut c_void,
        key: u16,
        key_code: i16,
        modifiers: i16,
    ) -> TResult,
    pub on_key_up: unsafe extern "system" fn(
        this: *mut c_void,
        key: u16,
        key_code: i16,
        modifiers: i16,
    ) -> TResult,
    pub get_size: unsafe extern "system" fn(this: *mut c_void, size: *mut ViewRect) -> TResult,
    pub on_size: unsafe extern "system" fn(this: *mut c_void, new_size: *mut ViewRect) -> TResult,
    pub on_focus: unsafe extern "system" fn(this: *mut c_void, state: u8) -> TResult,
    pub set_frame: unsafe extern "system" fn(this: *mut c_void, frame: *mut c_void) -> TResult,
    pub can_resize: unsafe extern "system" fn(this: *mut c_void) -> TResult,
    pub check_size_constraint:
        unsafe extern "system" fn(this: *mut c_void, rect: *mut ViewRect) -> TResult,
}

fn c_buf_to_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn format_tuid(cid: &TUID) -> String {
    let mut s = String::with_capacity(32);
    for b in cid {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02X}");
    }
    s
}

pub fn parse_tuid(hex: &str) -> Option<TUID> {
    let clean: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if clean.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Resolves the loadable native binary inside a `.vst3` bundle directory or flat `.vst3` module.
pub fn resolve_vst3_binary(path: &Path) -> Result<PathBuf, PluginHostError> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    #[cfg(windows)]
    let arch_dir = path.join("Contents").join("x86_64-win");
    #[cfg(target_os = "macos")]
    let arch_dir = path.join("Contents").join("MacOS");
    #[cfg(all(unix, not(target_os = "macos")))]
    let arch_dir = path.join("Contents").join("x86_64-linux");

    if arch_dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(&arch_dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err(PluginHostError::NotFound(format!(
        "VST3 binary not found inside {}",
        path.display()
    )))
}

type GetPluginFactoryFn = unsafe extern "C" fn() -> *mut c_void;
#[cfg(windows)]
type InitDllFn = unsafe extern "C" fn() -> bool;
#[cfg(windows)]
type ExitDllFn = unsafe extern "C" fn() -> bool;

/// Inspects a `.vst3` bundle via `GetPluginFactory` and returns all `Audio Module Class` plugins.
pub fn inspect_vst3_bundle(path: &Path) -> Result<Vec<PluginDescriptor>, PluginHostError> {
    let bin_path = resolve_vst3_binary(path)?;
    let lib = DynamicLibrary::open(&bin_path)?;

    // SAFETY: Standard VST3 module entry protocol (`InitDll` on Windows -> `GetPluginFactory` -> `release` -> `ExitDll`).
    unsafe {
        #[cfg(windows)]
        let did_init = if let Ok(init_sym) = lib.symbol_raw("InitDll") {
            let init_fn: InitDllFn = std::mem::transmute(init_sym);
            init_fn()
        } else {
            true
        };

        let get_factory_sym = lib.symbol_raw("GetPluginFactory")?;
        let get_factory: GetPluginFactoryFn = std::mem::transmute(get_factory_sym);
        let factory_ptr = get_factory();
        if factory_ptr.is_null() {
            return Err(PluginHostError::InvalidPlugin(
                "VST3 GetPluginFactory returned null".into(),
            ));
        }
        let vtbl = *(factory_ptr.cast::<*const IPluginFactoryVtbl>());
        let mut finfo = PFactoryInfo {
            vendor: [0; 64],
            url: [0; 256],
            email: [0; 128],
            flags: 0,
        };
        let _ = ((*vtbl).get_factory_info)(factory_ptr, &mut finfo);
        let factory_vendor = c_buf_to_string(&finfo.vendor);

        // Attempt IPluginFactory2 for richer metadata (vendor, version, subcategories).
        let mut factory2_ptr: *mut c_void = std::ptr::null_mut();
        let has_factory2 =
            ((*vtbl).base.query_interface)(factory_ptr, &IID_IPLUGIN_FACTORY2, &mut factory2_ptr)
                == K_RESULT_OK
                && !factory2_ptr.is_null();

        let count = ((*vtbl).count_classes)(factory_ptr).max(0);
        let mut out = Vec::new();
        for idx in 0..count {
            if has_factory2 {
                let vtbl2 = *(factory2_ptr.cast::<*const IPluginFactory2Vtbl>());
                let mut info2 = PClassInfo2 {
                    cid: [0; 16],
                    cardinality: 0,
                    category: [0; 32],
                    name: [0; 64],
                    class_flags: 0,
                    sub_categories: [0; 128],
                    vendor: [0; 64],
                    version: [0; 64],
                    sdk_version: [0; 64],
                };
                if ((*vtbl2).get_class_info2)(factory2_ptr, idx, &mut info2) == K_RESULT_OK {
                    let cat = c_buf_to_string(&info2.category);
                    if cat == K_AUDIO_EFFECT_CLASS {
                        let vendor = c_buf_to_string(&info2.vendor);
                        out.push(PluginDescriptor {
                            id: format_tuid(&info2.cid),
                            name: c_buf_to_string(&info2.name),
                            vendor: if vendor.is_empty() {
                                factory_vendor.clone()
                            } else {
                                vendor
                            },
                            version: c_buf_to_string(&info2.version),
                            format: PluginFormat::Vst3,
                            path: path.to_string_lossy().into_owned(),
                            category: c_buf_to_string(&info2.sub_categories),
                            has_gui: true,
                            initial_latency_samples: 0,
                            parameters: Vec::new(),
                        });
                    }
                    continue;
                }
            }
            let mut info = PClassInfo {
                cid: [0; 16],
                cardinality: 0,
                category: [0; 32],
                name: [0; 64],
            };
            if ((*vtbl).get_class_info)(factory_ptr, idx, &mut info) == K_RESULT_OK {
                let cat = c_buf_to_string(&info.category);
                if cat == K_AUDIO_EFFECT_CLASS {
                    out.push(PluginDescriptor {
                        id: format_tuid(&info.cid),
                        name: c_buf_to_string(&info.name),
                        vendor: factory_vendor.clone(),
                        version: String::new(),
                        format: PluginFormat::Vst3,
                        path: path.to_string_lossy().into_owned(),
                        category: cat,
                        has_gui: true,
                        initial_latency_samples: 0,
                        parameters: Vec::new(),
                    });
                }
            }
        }

        if has_factory2 && !factory2_ptr.is_null() {
            let vtbl2 = *(factory2_ptr.cast::<*const FUnknownVtbl>());
            let _ = ((*vtbl2).release)(factory2_ptr);
        }
        let _ = ((*vtbl).base.release)(factory_ptr);

        #[cfg(windows)]
        if did_init && let Ok(exit_sym) = lib.symbol_raw("ExitDll") {
            let exit_fn: ExitDllFn = std::mem::transmute(exit_sym);
            let _ = exit_fn();
        }
        Ok(out)
    }
}

/// Live VST3 plugin instance hosted inside the isolated worker process.
pub struct Vst3PluginInstance {
    lib: DynamicLibrary,
    component: *mut c_void,
    processor: *mut c_void,
    plug_view: *mut c_void,
    plugin_id: String,
    latency_samples: u32,
    in_scratch_l: Vec<f32>,
    in_scratch_r: Vec<f32>,
    #[cfg(windows)]
    did_init_dll: bool,
}

// SAFETY: Driven exclusively by a single worker thread.
unsafe impl Send for Vst3PluginInstance {}

impl Vst3PluginInstance {
    pub fn load(
        path: &Path,
        plugin_id: &str,
        sample_rate: u32,
        max_frames: u32,
    ) -> Result<Self, PluginHostError> {
        let cid = parse_tuid(plugin_id).ok_or_else(|| {
            PluginHostError::InvalidPlugin(format!("invalid VST3 class ID `{plugin_id}`"))
        })?;
        let bin_path = resolve_vst3_binary(path)?;
        let lib = DynamicLibrary::open(&bin_path)?;

        // SAFETY: Standard VST3 COM instantiation sequence.
        unsafe {
            #[cfg(windows)]
            let did_init_dll = if let Ok(init_sym) = lib.symbol_raw("InitDll") {
                let init_fn: InitDllFn = std::mem::transmute(init_sym);
                init_fn()
            } else {
                false
            };

            let get_factory_sym = lib.symbol_raw("GetPluginFactory")?;
            let get_factory: GetPluginFactoryFn = std::mem::transmute(get_factory_sym);
            let factory_ptr = get_factory();
            if factory_ptr.is_null() {
                return Err(PluginHostError::InvalidPlugin(
                    "VST3 GetPluginFactory returned null".into(),
                ));
            }
            let fvtbl = *(factory_ptr.cast::<*const IPluginFactoryVtbl>());
            let mut component: *mut c_void = std::ptr::null_mut();
            let res = ((*fvtbl).create_instance)(
                factory_ptr,
                cid.as_ptr().cast::<c_char>(),
                IID_ICOMPONENT.as_ptr().cast::<c_char>(),
                &mut component,
            );
            let _ = ((*fvtbl).base.release)(factory_ptr);
            if res != K_RESULT_OK || component.is_null() {
                return Err(PluginHostError::NotFound(format!(
                    "VST3 createInstance failed for `{plugin_id}` (code {res})"
                )));
            }

            let cvtbl = *(component.cast::<*const IComponentVtbl>());
            let _ = ((*cvtbl).base.initialize)(component, std::ptr::null_mut());
            // Activate main stereo audio input/output buses (mediaType=0 Audio, dir=0 Input / 1 Output).
            let _ = ((*cvtbl).activate_bus)(component, 0, 0, 0, 1);
            let _ = ((*cvtbl).activate_bus)(component, 0, 1, 0, 1);

            let mut processor: *mut c_void = std::ptr::null_mut();
            let qres = ((*cvtbl).base.base.query_interface)(
                component,
                &IID_IAUDIO_PROCESSOR,
                &mut processor,
            );
            if qres != K_RESULT_OK || processor.is_null() {
                let _ = ((*cvtbl).base.terminate)(component);
                let _ = ((*cvtbl).base.base.release)(component);
                return Err(PluginHostError::InvalidPlugin(
                    "VST3 component does not expose IAudioProcessor".into(),
                ));
            }

            let pvtbl = *(processor.cast::<*const IAudioProcessorVtbl>());
            let mut setup = ProcessSetup {
                process_mode: 0,         // kRealtime
                symbolic_sample_size: 0, // kSample32
                max_samples_per_block: max_frames as i32,
                sample_rate: f64::from(sample_rate),
            };
            let _ = ((*pvtbl).setup_processing)(processor, &mut setup);
            let _ = ((*cvtbl).set_active)(component, 1);
            let _ = ((*pvtbl).set_processing)(processor, 1);
            let latency_samples = ((*pvtbl).get_latency_samples)(processor);

            Ok(Self {
                lib,
                component,
                processor,
                plug_view: std::ptr::null_mut(),
                plugin_id: plugin_id.to_owned(),
                latency_samples,
                in_scratch_l: vec![0.0; max_frames as usize],
                in_scratch_r: vec![0.0; max_frames as usize],
                #[cfg(windows)]
                did_init_dll,
            })
        }
    }
}

impl AudioPluginInstance for Vst3PluginInstance {
    fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    fn parameters(&self) -> Vec<PluginParamInfo> {
        Vec::new()
    }

    fn set_parameter(&mut self, _param_id: u32, _value: f64) {}

    fn reset(&mut self) {
        // SAFETY: Toggling `set_processing` flushes VST3 DSP delay tails cleanly.
        unsafe {
            if !self.processor.is_null() {
                let pvtbl = *(self.processor.cast::<*const IAudioProcessorVtbl>());
                let _ = ((*pvtbl).set_processing)(self.processor, 0);
                let _ = ((*pvtbl).set_processing)(self.processor, 1);
            }
        }
    }

    fn process_stereo(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let frames = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());
        if frames == 0 || self.processor.is_null() {
            return;
        }
        if self.in_scratch_l.len() < frames {
            self.in_scratch_l.resize(frames, 0.0);
            self.in_scratch_r.resize(frames, 0.0);
        }
        self.in_scratch_l[..frames].copy_from_slice(&in_l[..frames]);
        self.in_scratch_r[..frames].copy_from_slice(&in_r[..frames]);

        let mut in_ptrs = [
            self.in_scratch_l.as_mut_ptr(),
            self.in_scratch_r.as_mut_ptr(),
        ];
        let mut out_ptrs = [out_l.as_mut_ptr(), out_r.as_mut_ptr()];
        let mut in_bus = AudioBusBuffers {
            num_channels: 2,
            silence_flags: 0,
            buffers: AudioBusBuffersPtr {
                channel_buffers32: in_ptrs.as_mut_ptr(),
            },
        };
        let mut out_bus = AudioBusBuffers {
            num_channels: 2,
            silence_flags: 0,
            buffers: AudioBusBuffersPtr {
                channel_buffers32: out_ptrs.as_mut_ptr(),
            },
        };
        let mut data = ProcessData {
            process_mode: 0,
            symbolic_sample_size: 0,
            num_samples: frames as i32,
            num_inputs: 1,
            num_outputs: 1,
            inputs: &mut in_bus,
            outputs: &mut out_bus,
            input_parameter_changes: std::ptr::null_mut(),
            output_parameter_changes: std::ptr::null_mut(),
            input_events: std::ptr::null_mut(),
            output_events: std::ptr::null_mut(),
            process_context: std::ptr::null_mut(),
        };

        // SAFETY: `self.processor` is active and buffers remain valid for `frames`.
        unsafe {
            let pvtbl = *(self.processor.cast::<*const IAudioProcessorVtbl>());
            let res = ((*pvtbl).process)(self.processor, &mut data);
            if res != K_RESULT_OK {
                out_l[..frames].copy_from_slice(&in_l[..frames]);
                out_r[..frames].copy_from_slice(&in_r[..frames]);
            }
        }
    }

    fn open_gui(
        &mut self,
        parent: NativeWindowHandle,
    ) -> Result<PluginWindowBounds, PluginHostError> {
        let (platform_type, parent_ptr) = match parent {
            NativeWindowHandle::Win32Hwnd(h) => (
                K_PLATFORM_TYPE_HWND.as_ptr().cast::<c_char>(),
                h as usize as *mut c_void,
            ),
            NativeWindowHandle::CocoaNsView(v) => (
                K_PLATFORM_TYPE_NSVIEW.as_ptr().cast::<c_char>(),
                v as usize as *mut c_void,
            ),
        };
        if self.plug_view.is_null() {
            return Err(PluginHostError::Gui(
                "VST3 IPlugView requires an active IEditController view".into(),
            ));
        }
        // SAFETY: Validated non-null `plug_view` implementing `IPlugViewVtbl`.
        unsafe {
            let vtbl = *(self.plug_view.cast::<*const IPlugViewVtbl>());
            if ((*vtbl).is_platform_type_supported)(self.plug_view, platform_type) != K_RESULT_OK {
                return Err(PluginHostError::Gui(
                    "VST3 IPlugView does not support native window type".into(),
                ));
            }
            if ((*vtbl).attached)(self.plug_view, parent_ptr, platform_type) != K_RESULT_OK {
                return Err(PluginHostError::Gui(
                    "VST3 IPlugView::attached failed".into(),
                ));
            }
            let mut rect = ViewRect {
                left: 0,
                top: 0,
                right: 800,
                bottom: 520,
            };
            let _ = ((*vtbl).get_size)(self.plug_view, &mut rect);
            let resizable = ((*vtbl).can_resize)(self.plug_view) == K_RESULT_OK;
            Ok(PluginWindowBounds {
                width: (rect.right - rect.left).max(200) as u32,
                height: (rect.bottom - rect.top).max(150) as u32,
                resizable,
            })
        }
    }

    fn close_gui(&mut self) {
        if !self.plug_view.is_null() {
            // SAFETY: Valid `IPlugView` pointer owned by this instance.
            unsafe {
                let vtbl = *(self.plug_view.cast::<*const IPlugViewVtbl>());
                let _ = ((*vtbl).removed)(self.plug_view);
                let _ = ((*vtbl).base.release)(self.plug_view);
            }
            self.plug_view = std::ptr::null_mut();
        }
    }
}

impl Drop for Vst3PluginInstance {
    fn drop(&mut self) {
        self.close_gui();
        // SAFETY: Reverse-order COM teardown (`set_processing(0)` -> `set_active(0)` -> `terminate` -> `release`).
        unsafe {
            if !self.processor.is_null() {
                let pvtbl = *(self.processor.cast::<*const IAudioProcessorVtbl>());
                let _ = ((*pvtbl).set_processing)(self.processor, 0);
                let _ = ((*pvtbl).base.release)(self.processor);
                self.processor = std::ptr::null_mut();
            }
            if !self.component.is_null() {
                let cvtbl = *(self.component.cast::<*const IComponentVtbl>());
                let _ = ((*cvtbl).set_active)(self.component, 0);
                let _ = ((*cvtbl).base.terminate)(self.component);
                let _ = ((*cvtbl).base.base.release)(self.component);
                self.component = std::ptr::null_mut();
            }
            #[cfg(windows)]
            if self.did_init_dll
                && let Ok(exit_sym) = self.lib.symbol_raw("ExitDll")
            {
                let exit_fn: ExitDllFn = std::mem::transmute(exit_sym);
                let _ = exit_fn();
            }
            let _ = &self.lib;
        }
    }
}
