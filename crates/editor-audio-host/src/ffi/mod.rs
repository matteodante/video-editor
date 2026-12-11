//! Scoped `unsafe` FFI layer for CLAP (MIT), Steinberg VST3 >= 3.8.0 (MIT), macOS AudioUnit,
//! dynamic library loading, and OS shared-memory / event IPC primitives.

pub mod audio_shm;
pub mod audiounit;
pub mod clap;
pub mod dynlib;
pub mod shm;
pub mod vst3;

/// Deliberately triggers a native access violation / `SIGSEGV` inside the isolated plugin worker
/// process (used exclusively by the built-in `builtin.crasher` test plugin to verify real OS-level
/// crash isolation and recovery).
pub fn trigger_segfault_for_crash_test() -> ! {
    // SAFETY: Intentional invalid memory read inside an isolated test worker subprocess.
    unsafe {
        let p: *const u8 = std::ptr::null();
        let _ = std::ptr::read_volatile(p);
    }
    std::process::abort()
}

use crate::{NativeWindowHandle, PluginHostError, PluginParamInfo, PluginWindowBounds};

/// Common runtime trait implemented by CLAP, VST3, AudioUnit, and built-in test plugin instances
/// inside the isolated worker process.
pub trait AudioPluginInstance: Send {
    fn plugin_id(&self) -> &str;
    fn latency_samples(&self) -> u32;
    fn parameters(&self) -> Vec<PluginParamInfo>;
    fn set_parameter(&mut self, param_id: u32, value: f64);
    fn reset(&mut self);
    fn process_stereo(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]);

    fn open_gui(
        &mut self,
        _parent: NativeWindowHandle,
    ) -> Result<PluginWindowBounds, PluginHostError> {
        Err(PluginHostError::Gui(
            "plugin does not provide a native GUI".into(),
        ))
    }

    fn resize_gui(
        &mut self,
        _width: u32,
        _height: u32,
    ) -> Result<PluginWindowBounds, PluginHostError> {
        Err(PluginHostError::Gui("plugin GUI is not open".into()))
    }

    fn close_gui(&mut self) {}
}
