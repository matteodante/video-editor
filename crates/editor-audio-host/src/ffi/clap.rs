//! CLAP (CLever Audio Plugin) 1.2.x C ABI definitions (MIT license), bundle inspector, and
//! live stereo plugin host implementation.
//!
//! Reference: CLAP specification (`clap/entry.h`, `clap/factory/plugin-factory.h`, `clap/plugin.h`,
//! `clap/ext/{audio-ports,params,latency,gui}.h`). All structures match the exact C ABI layout.

use crate::ffi::AudioPluginInstance;
use crate::ffi::dynlib::DynamicLibrary;
use crate::{
    NativeWindowHandle, PluginDescriptor, PluginFormat, PluginHostError, PluginParamInfo,
    PluginWindowBounds,
};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

pub const CLAP_VERSION_MAJOR: u32 = 1;
pub const CLAP_VERSION_MINOR: u32 = 2;
pub const CLAP_VERSION_REVISION: u32 = 2;

const CLAP_PLUGIN_FACTORY_ID: &[u8] = b"clap.plugin-factory\0";
const CLAP_EXT_LATENCY: &[u8] = b"clap.latency\0";
const CLAP_EXT_PARAMS: &[u8] = b"clap.params\0";
const CLAP_EXT_GUI: &[u8] = b"clap.gui\0";
const CLAP_WINDOW_API_WIN32: &[u8] = b"win32\0";
const CLAP_WINDOW_API_COCOA: &[u8] = b"cocoa\0";

const CLAP_EVENT_PARAM_VALUE: u16 = 5;
const CLAP_CORE_EVENT_SPACE_ID: u16 = 0;
const CLAP_PROCESS_CONTINUE: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClapVersion {
    pub major: u32,
    pub minor: u32,
    pub revision: u32,
}

#[repr(C)]
pub struct ClapPluginEntry {
    pub clap_version: ClapVersion,
    pub init: Option<unsafe extern "C" fn(plugin_path: *const c_char) -> bool>,
    pub deinit: Option<unsafe extern "C" fn()>,
    pub get_factory: Option<unsafe extern "C" fn(factory_id: *const c_char) -> *const c_void>,
}

#[repr(C)]
pub struct ClapPluginDescriptor {
    pub clap_version: ClapVersion,
    pub id: *const c_char,
    pub name: *const c_char,
    pub vendor: *const c_char,
    pub url: *const c_char,
    pub manual_url: *const c_char,
    pub support_url: *const c_char,
    pub version: *const c_char,
    pub description: *const c_char,
    pub features: *const *const c_char,
}

#[repr(C)]
pub struct ClapPluginFactory {
    pub get_plugin_count: Option<unsafe extern "C" fn(factory: *const ClapPluginFactory) -> u32>,
    pub get_plugin_descriptor: Option<
        unsafe extern "C" fn(
            factory: *const ClapPluginFactory,
            index: u32,
        ) -> *const ClapPluginDescriptor,
    >,
    pub create_plugin: Option<
        unsafe extern "C" fn(
            factory: *const ClapPluginFactory,
            host: *const ClapHost,
            plugin_id: *const c_char,
        ) -> *const ClapPlugin,
    >,
}

#[repr(C)]
pub struct ClapHost {
    pub clap_version: ClapVersion,
    pub host_data: *mut c_void,
    pub name: *const c_char,
    pub vendor: *const c_char,
    pub url: *const c_char,
    pub version: *const c_char,
    pub get_extension: Option<
        unsafe extern "C" fn(host: *const ClapHost, extension_id: *const c_char) -> *const c_void,
    >,
    pub request_restart: Option<unsafe extern "C" fn(host: *const ClapHost)>,
    pub request_process: Option<unsafe extern "C" fn(host: *const ClapHost)>,
    pub request_callback: Option<unsafe extern "C" fn(host: *const ClapHost)>,
}

#[repr(C)]
pub struct ClapPlugin {
    pub desc: *const ClapPluginDescriptor,
    pub plugin_data: *mut c_void,
    pub init: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
    pub destroy: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    pub activate: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            sample_rate: f64,
            min_frames_count: u32,
            max_frames_count: u32,
        ) -> bool,
    >,
    pub deactivate: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    pub start_processing: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
    pub stop_processing: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    pub reset: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    pub process:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, process: *const ClapProcess) -> i32>,
    pub get_extension:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, id: *const c_char) -> *const c_void>,
    pub on_main_thread: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
}

#[repr(C)]
pub struct ClapPluginLatency {
    pub get: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> u32>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClapParamInfo {
    pub id: u32,
    pub flags: u32,
    pub cookie: *mut c_void,
    pub name: [c_char; 256],
    pub module: [c_char; 1024],
    pub min_value: f64,
    pub max_value: f64,
    pub default_value: f64,
}

#[repr(C)]
pub struct ClapPluginParams {
    pub count: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> u32>,
    pub get_info: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            param_index: u32,
            param_info: *mut ClapParamInfo,
        ) -> bool,
    >,
    pub get_value: Option<
        unsafe extern "C" fn(plugin: *const ClapPlugin, param_id: u32, out_value: *mut f64) -> bool,
    >,
    pub value_to_text: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            param_id: u32,
            value: f64,
            out_buffer: *mut c_char,
            out_buffer_capacity: u32,
        ) -> bool,
    >,
    pub text_to_value: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            param_id: u32,
            param_value_text: *const c_char,
            out_value: *mut f64,
        ) -> bool,
    >,
    pub flush: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            in_events: *const ClapInputEvents,
            out_events: *const ClapOutputEvents,
        ),
    >,
}

#[repr(C)]
pub union ClapWindowHandleUnion {
    pub cocoa: *mut c_void,
    pub x11: u64,
    pub win32: *mut c_void,
    pub ptr: *mut c_void,
}

#[repr(C)]
pub struct ClapWindow {
    pub api: *const c_char,
    pub specific: ClapWindowHandleUnion,
}

#[repr(C)]
pub struct ClapPluginGui {
    pub is_api_supported: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            api: *const c_char,
            is_floating: bool,
        ) -> bool,
    >,
    pub get_preferred_api: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            api: *mut *const c_char,
            is_floating: *mut bool,
        ) -> bool,
    >,
    pub create: Option<
        unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            api: *const c_char,
            is_floating: bool,
        ) -> bool,
    >,
    pub destroy: Option<unsafe extern "C" fn(plugin: *const ClapPlugin)>,
    pub set_scale: Option<unsafe extern "C" fn(plugin: *const ClapPlugin, scale: f64) -> bool>,
    pub get_size: Option<
        unsafe extern "C" fn(plugin: *const ClapPlugin, width: *mut u32, height: *mut u32) -> bool,
    >,
    pub can_resize: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
    pub get_resize_hints:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, hints: *mut c_void) -> bool>,
    pub adjust_size: Option<
        unsafe extern "C" fn(plugin: *const ClapPlugin, width: *mut u32, height: *mut u32) -> bool,
    >,
    pub set_size:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, width: u32, height: u32) -> bool>,
    pub set_parent:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, window: *const ClapWindow) -> bool>,
    pub set_transient:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, window: *const ClapWindow) -> bool>,
    pub suggest_title:
        Option<unsafe extern "C" fn(plugin: *const ClapPlugin, title: *const c_char)>,
    pub show: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
    pub hide: Option<unsafe extern "C" fn(plugin: *const ClapPlugin) -> bool>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClapEventHeader {
    pub size: u32,
    pub time: u32,
    pub space_id: u16,
    pub kind: u16,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClapEventParamValue {
    pub header: ClapEventHeader,
    pub param_id: u32,
    pub cookie: *mut c_void,
    pub note_id: i32,
    pub port_index: i16,
    pub channel: i16,
    pub key: i16,
    pub value: f64,
}

#[repr(C)]
pub struct ClapInputEvents {
    pub ctx: *mut c_void,
    pub size: Option<unsafe extern "C" fn(list: *const ClapInputEvents) -> u32>,
    pub get: Option<
        unsafe extern "C" fn(list: *const ClapInputEvents, index: u32) -> *const ClapEventHeader,
    >,
}

#[repr(C)]
pub struct ClapOutputEvents {
    pub ctx: *mut c_void,
    pub try_push: Option<
        unsafe extern "C" fn(list: *const ClapOutputEvents, event: *const ClapEventHeader) -> bool,
    >,
}

#[repr(C)]
pub struct ClapAudioBuffer {
    pub data32: *mut *mut f32,
    pub data64: *mut *mut f64,
    pub channel_count: u32,
    pub latency: u32,
    pub constant_mask: u64,
}

#[repr(C)]
pub struct ClapProcess {
    pub steady_time: i64,
    pub frames_count: u32,
    pub transport: *const c_void,
    pub audio_inputs: *const ClapAudioBuffer,
    pub audio_outputs: *mut ClapAudioBuffer,
    pub audio_inputs_count: u32,
    pub audio_outputs_count: u32,
    pub in_events: *const ClapInputEvents,
    pub out_events: *const ClapOutputEvents,
}

unsafe fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: Caller passes a NUL-terminated C string pointer from the CLAP plugin descriptor.
    unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
}

fn c_array_to_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Resolves the loadable native binary inside a `.clap` file or macOS `.clap` bundle directory.
pub fn resolve_clap_binary(path: &Path) -> Result<PathBuf, PluginHostError> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    #[cfg(target_os = "macos")]
    {
        let macos_dir = path.join("Contents").join("MacOS");
        if macos_dir.is_dir()
            && let Ok(entries) = std::fs::read_dir(&macos_dir)
        {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }
    Err(PluginHostError::NotFound(format!(
        "CLAP binary not found at {}",
        path.display()
    )))
}

unsafe extern "C" fn host_get_extension(
    _host: *const ClapHost,
    _extension_id: *const c_char,
) -> *const c_void {
    std::ptr::null()
}

unsafe extern "C" fn host_noop(_host: *const ClapHost) {}

const HOST_NAME: &[u8] = b"Video Editor Audio Host\0";
const HOST_VENDOR: &[u8] = b"Video Editor\0";
const HOST_URL: &[u8] = b"https://example.invalid\0";
const HOST_VERSION: &[u8] = b"2.1.0\0";

fn make_clap_host() -> ClapHost {
    ClapHost {
        clap_version: ClapVersion {
            major: CLAP_VERSION_MAJOR,
            minor: CLAP_VERSION_MINOR,
            revision: CLAP_VERSION_REVISION,
        },
        host_data: std::ptr::null_mut(),
        name: HOST_NAME.as_ptr().cast::<c_char>(),
        vendor: HOST_VENDOR.as_ptr().cast::<c_char>(),
        url: HOST_URL.as_ptr().cast::<c_char>(),
        version: HOST_VERSION.as_ptr().cast::<c_char>(),
        get_extension: Some(host_get_extension),
        request_restart: Some(host_noop),
        request_process: Some(host_noop),
        request_callback: Some(host_noop),
    }
}

unsafe extern "C" fn input_events_size(list: *const ClapInputEvents) -> u32 {
    if list.is_null() {
        return 0;
    }
    // SAFETY: `ctx` points to `Vec<ClapEventParamValue>` during `process()`.
    unsafe {
        let ctx = (*list).ctx.cast::<Vec<ClapEventParamValue>>();
        if ctx.is_null() {
            0
        } else {
            (&*ctx).len() as u32
        }
    }
}

unsafe extern "C" fn input_events_get(
    list: *const ClapInputEvents,
    index: u32,
) -> *const ClapEventHeader {
    if list.is_null() {
        return std::ptr::null();
    }
    // SAFETY: `ctx` points to `Vec<ClapEventParamValue>` during `process()`.
    unsafe {
        let ctx = (*list).ctx.cast::<Vec<ClapEventParamValue>>();
        if ctx.is_null() {
            return std::ptr::null();
        }
        (&*ctx).get(index as usize).map_or(std::ptr::null(), |ev| {
            (&ev.header) as *const ClapEventHeader
        })
    }
}

unsafe extern "C" fn output_events_try_push(
    _list: *const ClapOutputEvents,
    _event: *const ClapEventHeader,
) -> bool {
    true
}

/// Inspects a `.clap` bundle and returns all plugin descriptors exported by its `clap_entry`.
pub fn inspect_clap_bundle(path: &Path) -> Result<Vec<PluginDescriptor>, PluginHostError> {
    let bin_path = resolve_clap_binary(path)?;
    let lib = DynamicLibrary::open(&bin_path)?;
    let entry_ptr = lib.symbol_raw("clap_entry")?.cast::<ClapPluginEntry>();
    if entry_ptr.is_null() {
        return Err(PluginHostError::InvalidPlugin(
            "null `clap_entry` symbol".into(),
        ));
    }
    let path_c = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| PluginHostError::InvalidPlugin("CLAP path contains interior NUL".into()))?;

    // SAFETY: We follow the exact CLAP 1.x lifecycle: `init(path)` -> `get_factory` -> inspect -> `deinit()`.
    unsafe {
        let entry = &*entry_ptr;
        if let Some(init_fn) = entry.init
            && !init_fn(path_c.as_ptr())
        {
            return Err(PluginHostError::InvalidPlugin(format!(
                "clap_entry.init returned false for {}",
                path.display()
            )));
        }
        let mut results = Vec::new();
        if let Some(get_factory) = entry.get_factory {
            let factory_ptr = get_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast::<c_char>())
                .cast::<ClapPluginFactory>();
            if !factory_ptr.is_null() {
                let factory = &*factory_ptr;
                let count = factory.get_plugin_count.map_or(0, |f| f(factory_ptr));
                if let Some(get_desc) = factory.get_plugin_descriptor {
                    for idx in 0..count {
                        let desc_ptr = get_desc(factory_ptr, idx);
                        if desc_ptr.is_null() {
                            continue;
                        }
                        let desc = &*desc_ptr;
                        let id = cstr_to_string(desc.id);
                        if id.is_empty() {
                            continue;
                        }
                        let mut category = String::new();
                        if !desc.features.is_null() {
                            let first = *desc.features;
                            if !first.is_null() {
                                category = cstr_to_string(first);
                            }
                        }
                        results.push(PluginDescriptor {
                            id,
                            name: cstr_to_string(desc.name),
                            vendor: cstr_to_string(desc.vendor),
                            version: cstr_to_string(desc.version),
                            format: PluginFormat::Clap,
                            path: path.to_string_lossy().into_owned(),
                            category,
                            has_gui: true,
                            initial_latency_samples: 0,
                            parameters: Vec::new(),
                        });
                    }
                }
            }
        }
        if let Some(deinit_fn) = entry.deinit {
            deinit_fn();
        }
        Ok(results)
    }
}

/// Live CLAP plugin instance hosted inside the isolated worker process.
pub struct ClapPluginInstance {
    _lib: DynamicLibrary,
    entry: *const ClapPluginEntry,
    _host: Box<ClapHost>,
    plugin: *const ClapPlugin,
    plugin_id: String,
    sample_rate: u32,
    latency_samples: u32,
    params: Vec<PluginParamInfo>,
    param_cookies: BTreeMap<u32, *mut c_void>,
    pending_events: Vec<ClapEventParamValue>,
    in_scratch_l: Vec<f32>,
    in_scratch_r: Vec<f32>,
    steady_time: i64,
    activated: bool,
    processing: bool,
    gui_open: bool,
}

// SAFETY: The worker process drives a `ClapPluginInstance` from a single owner thread at a time.
unsafe impl Send for ClapPluginInstance {}

impl ClapPluginInstance {
    pub fn load(
        path: &Path,
        plugin_id: &str,
        sample_rate: u32,
        max_frames: u32,
    ) -> Result<Self, PluginHostError> {
        let bin_path = resolve_clap_binary(path)?;
        let lib = DynamicLibrary::open(&bin_path)?;
        let entry_ptr = lib.symbol_raw("clap_entry")?.cast::<ClapPluginEntry>();
        let path_c = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| {
            PluginHostError::InvalidPlugin("CLAP path contains interior NUL".into())
        })?;
        let id_c = CString::new(plugin_id)
            .map_err(|_| PluginHostError::InvalidPlugin("CLAP id contains interior NUL".into()))?;
        let host = Box::new(make_clap_host());

        // SAFETY: Validated non-null pointers and strict CLAP lifecycle ordering.
        unsafe {
            let entry = &*entry_ptr;
            if let Some(init_fn) = entry.init
                && !init_fn(path_c.as_ptr())
            {
                return Err(PluginHostError::InvalidPlugin(
                    "clap_entry.init failed".into(),
                ));
            }
            let factory_ptr = entry
                .get_factory
                .map_or(std::ptr::null(), |f| {
                    f(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast::<c_char>())
                })
                .cast::<ClapPluginFactory>();
            if factory_ptr.is_null() {
                if let Some(deinit_fn) = entry.deinit {
                    deinit_fn();
                }
                return Err(PluginHostError::InvalidPlugin(
                    "CLAP bundle lacks clap.plugin-factory".into(),
                ));
            }
            let factory = &*factory_ptr;
            let plugin_ptr = factory.create_plugin.map_or(std::ptr::null(), |f| {
                f(factory_ptr, (&*host) as *const ClapHost, id_c.as_ptr())
            });
            if plugin_ptr.is_null() {
                if let Some(deinit_fn) = entry.deinit {
                    deinit_fn();
                }
                return Err(PluginHostError::NotFound(format!(
                    "CLAP plugin `{plugin_id}` not found in {}",
                    path.display()
                )));
            }
            let plugin = &*plugin_ptr;
            if let Some(init) = plugin.init
                && !init(plugin_ptr)
            {
                if let Some(destroy) = plugin.destroy {
                    destroy(plugin_ptr);
                }
                if let Some(deinit_fn) = entry.deinit {
                    deinit_fn();
                }
                return Err(PluginHostError::InvalidPlugin(
                    "clap_plugin.init returned false".into(),
                ));
            }
            let activated = plugin
                .activate
                .is_some_and(|act| act(plugin_ptr, f64::from(sample_rate), 1, max_frames));
            if !activated {
                if let Some(destroy) = plugin.destroy {
                    destroy(plugin_ptr);
                }
                if let Some(deinit_fn) = entry.deinit {
                    deinit_fn();
                }
                return Err(PluginHostError::InvalidPlugin(
                    "clap_plugin.activate returned false".into(),
                ));
            }
            let processing = plugin
                .start_processing
                .is_none_or(|start| start(plugin_ptr));

            // Query latency extension.
            let mut latency_samples = 0u32;
            if let Some(get_ext) = plugin.get_extension {
                let lat_ptr = get_ext(plugin_ptr, CLAP_EXT_LATENCY.as_ptr().cast::<c_char>())
                    .cast::<ClapPluginLatency>();
                if !lat_ptr.is_null()
                    && let Some(get_lat) = (*lat_ptr).get
                {
                    latency_samples = get_lat(plugin_ptr);
                }
            }

            // Query parameter descriptors.
            let mut params = Vec::new();
            let mut param_cookies = BTreeMap::new();
            if let Some(get_ext) = plugin.get_extension {
                let params_ptr = get_ext(plugin_ptr, CLAP_EXT_PARAMS.as_ptr().cast::<c_char>())
                    .cast::<ClapPluginParams>();
                if !params_ptr.is_null() {
                    let count = (*params_ptr).count.map_or(0, |f| f(plugin_ptr));
                    if let Some(get_info) = (*params_ptr).get_info {
                        for i in 0..count.min(256) {
                            let mut raw = ClapParamInfo {
                                id: 0,
                                flags: 0,
                                cookie: std::ptr::null_mut(),
                                name: [0; 256],
                                module: [0; 1024],
                                min_value: 0.0,
                                max_value: 1.0,
                                default_value: 0.0,
                            };
                            if get_info(plugin_ptr, i, &mut raw) {
                                param_cookies.insert(raw.id, raw.cookie);
                                params.push(PluginParamInfo {
                                    id: raw.id,
                                    name: c_array_to_string(&raw.name),
                                    min: raw.min_value,
                                    max: raw.max_value,
                                    default_value: raw.default_value,
                                    unit: String::new(),
                                    automatable: (raw.flags & 0x04) != 0 || raw.flags == 0,
                                });
                            }
                        }
                    }
                }
            }

            Ok(Self {
                _lib: lib,
                entry: entry_ptr,
                _host: host,
                plugin: plugin_ptr,
                plugin_id: plugin_id.to_owned(),
                sample_rate,
                latency_samples,
                params,
                param_cookies,
                pending_events: Vec::with_capacity(64),
                in_scratch_l: vec![0.0; max_frames as usize],
                in_scratch_r: vec![0.0; max_frames as usize],
                steady_time: 0,
                activated,
                processing,
                gui_open: false,
            })
        }
    }
}

impl AudioPluginInstance for ClapPluginInstance {
    fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    fn parameters(&self) -> Vec<PluginParamInfo> {
        self.params.clone()
    }

    fn set_parameter(&mut self, param_id: u32, value: f64) {
        let cookie = self
            .param_cookies
            .get(&param_id)
            .copied()
            .unwrap_or(std::ptr::null_mut());
        self.pending_events.push(ClapEventParamValue {
            header: ClapEventHeader {
                size: std::mem::size_of::<ClapEventParamValue>() as u32,
                time: 0,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                kind: CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id,
            cookie,
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        });
    }

    fn reset(&mut self) {
        // SAFETY: `self.plugin` is live and activated.
        unsafe {
            if let Some(reset_fn) = (*self.plugin).reset {
                reset_fn(self.plugin);
            }
        }
        self.steady_time = 0;
    }

    fn process_stereo(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let frames = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());
        if frames == 0 {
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
        let in_buf = ClapAudioBuffer {
            data32: in_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut out_buf = ClapAudioBuffer {
            data32: out_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 2,
            latency: self.latency_samples,
            constant_mask: 0,
        };
        let in_events = ClapInputEvents {
            ctx: (&mut self.pending_events as *mut Vec<ClapEventParamValue>).cast::<c_void>(),
            size: Some(input_events_size),
            get: Some(input_events_get),
        };
        let out_events = ClapOutputEvents {
            ctx: std::ptr::null_mut(),
            try_push: Some(output_events_try_push),
        };
        let proc_data = ClapProcess {
            steady_time: self.steady_time,
            frames_count: frames as u32,
            transport: std::ptr::null(),
            audio_inputs: &in_buf,
            audio_outputs: &mut out_buf,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events: &in_events,
            out_events: &out_events,
        };

        // SAFETY: Buffers and event lists are valid for `frames` during this call.
        unsafe {
            if let Some(proc_fn) = (*self.plugin).process {
                let status = proc_fn(self.plugin, &proc_data);
                if status < CLAP_PROCESS_CONTINUE && status != 0 {
                    out_l[..frames].copy_from_slice(&in_l[..frames]);
                    out_r[..frames].copy_from_slice(&in_r[..frames]);
                }
            }
        }
        self.pending_events.clear();
        self.steady_time += frames as i64;
        let _ = self.sample_rate;
    }

    fn open_gui(
        &mut self,
        parent: NativeWindowHandle,
    ) -> Result<PluginWindowBounds, PluginHostError> {
        let (api, handle_union) = match parent {
            NativeWindowHandle::Win32Hwnd(hwnd) => (
                CLAP_WINDOW_API_WIN32.as_ptr().cast::<c_char>(),
                ClapWindowHandleUnion {
                    win32: hwnd as usize as *mut c_void,
                },
            ),
            NativeWindowHandle::CocoaNsView(view) => (
                CLAP_WINDOW_API_COCOA.as_ptr().cast::<c_char>(),
                ClapWindowHandleUnion {
                    cocoa: view as usize as *mut c_void,
                },
            ),
        };
        // SAFETY: Querying and calling CLAP `clap.gui` extension on live plugin.
        unsafe {
            let Some(get_ext) = (*self.plugin).get_extension else {
                return Err(PluginHostError::Gui("plugin lacks get_extension".into()));
            };
            let gui_ptr = get_ext(self.plugin, CLAP_EXT_GUI.as_ptr().cast::<c_char>())
                .cast::<ClapPluginGui>();
            if gui_ptr.is_null() {
                return Err(PluginHostError::Gui(
                    "CLAP plugin has no GUI extension".into(),
                ));
            }
            let gui = &*gui_ptr;
            if let Some(is_sup) = gui.is_api_supported
                && !is_sup(self.plugin, api, false)
            {
                return Err(PluginHostError::Gui("CLAP GUI API not supported".into()));
            }
            if let Some(create) = gui.create
                && !create(self.plugin, api, false)
            {
                return Err(PluginHostError::Gui("clap_plugin_gui.create failed".into()));
            }
            let mut width = 800u32;
            let mut height = 520u32;
            if let Some(get_size) = gui.get_size {
                let _ = get_size(self.plugin, &mut width, &mut height);
            }
            let resizable = gui.can_resize.is_some_and(|f| f(self.plugin));
            let window = ClapWindow {
                api,
                specific: handle_union,
            };
            if let Some(set_parent) = gui.set_parent
                && !set_parent(self.plugin, &window)
            {
                if let Some(destroy) = gui.destroy {
                    destroy(self.plugin);
                }
                return Err(PluginHostError::Gui(
                    "clap_plugin_gui.set_parent failed".into(),
                ));
            }
            if let Some(show) = gui.show {
                let _ = show(self.plugin);
            }
            self.gui_open = true;
            Ok(PluginWindowBounds {
                width: width.max(200),
                height: height.max(150),
                resizable,
            })
        }
    }

    fn resize_gui(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<PluginWindowBounds, PluginHostError> {
        if !self.gui_open {
            return Err(PluginHostError::Gui("CLAP GUI is not open".into()));
        }
        // SAFETY: `self.plugin` is valid and GUI was created.
        unsafe {
            let Some(get_ext) = (*self.plugin).get_extension else {
                return Err(PluginHostError::Gui("plugin lacks get_extension".into()));
            };
            let gui_ptr = get_ext(self.plugin, CLAP_EXT_GUI.as_ptr().cast::<c_char>())
                .cast::<ClapPluginGui>();
            if gui_ptr.is_null() {
                return Err(PluginHostError::Gui(
                    "CLAP plugin has no GUI extension".into(),
                ));
            }
            let gui = &*gui_ptr;
            let mut w = width.max(200);
            let mut h = height.max(150);
            if let Some(adjust) = gui.adjust_size {
                let _ = adjust(self.plugin, &mut w, &mut h);
            }
            if let Some(set_size) = gui.set_size {
                let _ = set_size(self.plugin, w, h);
            }
            let resizable = gui.can_resize.is_some_and(|f| f(self.plugin));
            Ok(PluginWindowBounds {
                width: w,
                height: h,
                resizable,
            })
        }
    }

    fn close_gui(&mut self) {
        if !self.gui_open {
            return;
        }
        // SAFETY: Tearing down previously opened CLAP GUI.
        unsafe {
            if let Some(get_ext) = (*self.plugin).get_extension {
                let gui_ptr = get_ext(self.plugin, CLAP_EXT_GUI.as_ptr().cast::<c_char>())
                    .cast::<ClapPluginGui>();
                if !gui_ptr.is_null() {
                    let gui = &*gui_ptr;
                    if let Some(hide) = gui.hide {
                        let _ = hide(self.plugin);
                    }
                    if let Some(destroy) = gui.destroy {
                        destroy(self.plugin);
                    }
                }
            }
        }
        self.gui_open = false;
    }
}

impl Drop for ClapPluginInstance {
    fn drop(&mut self) {
        self.close_gui();
        // SAFETY: Reverse-order CLAP teardown (`stop_processing` -> `deactivate` -> `destroy` -> `deinit`).
        unsafe {
            if !self.plugin.is_null() {
                let plugin = &*self.plugin;
                if self.processing
                    && let Some(stop) = plugin.stop_processing
                {
                    stop(self.plugin);
                }
                if self.activated
                    && let Some(deact) = plugin.deactivate
                {
                    deact(self.plugin);
                }
                if let Some(destroy) = plugin.destroy {
                    destroy(self.plugin);
                }
                self.plugin = std::ptr::null();
            }
            if !self.entry.is_null() {
                if let Some(deinit) = (*self.entry).deinit {
                    deinit();
                }
                self.entry = std::ptr::null();
            }
        }
    }
}
