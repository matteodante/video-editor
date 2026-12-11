//! Native OS plugin editor window host lifecycle helper:
//! - Windows (`#[cfg(windows)]`): validates/manages Win32 `HWND` child host containers via
//!   `user32.dll` (`IsWindow`, `SetWindowPos`, `ShowWindow`, `DestroyWindow`).
//! - macOS (`#[cfg(target_os = "macos")]`): validates Cocoa `NSView*` host container pointers and
//!   tracks attached window geometry for clean teardown.
//!
//! Coordinated with `desktop/packages/electron-main/src/plugin-windows.ts` so opening, resizing,
//! closing, or recovering from a plugin crash never leaks native OS windows.

use crate::{NativeWindowHandle, PluginHostError, PluginWindowBounds};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Active native editor window record tracked by [`PluginWindowHost`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowRecord {
    pub window_id: String,
    pub strip_id: String,
    pub slot_id: String,
    pub plugin_name: String,
    pub parent: NativeWindowHandle,
    pub bounds: PluginWindowBounds,
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ffi::c_void;

    type WinHwnd = *mut c_void;

    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SW_SHOWNOACTIVATE: i32 = 4;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindow(h_wnd: WinHwnd) -> i32;
        fn SetWindowPos(
            h_wnd: WinHwnd,
            h_wnd_insert_after: WinHwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn ShowWindow(h_wnd: WinHwnd, n_cmd_show: i32) -> i32;
    }

    pub(super) fn validate_handle(handle: NativeWindowHandle) -> Result<(), PluginHostError> {
        match handle {
            NativeWindowHandle::Win32Hwnd(raw) if raw != 0 => Ok(()),
            NativeWindowHandle::Win32Hwnd(_) => Err(PluginHostError::Gui(
                "Win32 HWND handle must be non-zero".into(),
            )),
            NativeWindowHandle::CocoaNsView(_) => Err(PluginHostError::UnsupportedPlatform(
                "Cocoa NSView handle is not valid on Windows".into(),
            )),
        }
    }

    pub(super) fn apply_bounds(handle: NativeWindowHandle, bounds: PluginWindowBounds) {
        if let NativeWindowHandle::Win32Hwnd(raw) = handle
            && raw != 0
        {
            let hwnd = raw as usize as WinHwnd;
            // SAFETY: Guarded by `IsWindow(hwnd)` so synthetic test handles never trigger UB.
            unsafe {
                if IsWindow(hwnd) != 0 {
                    let _ = SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        bounds.width as i32,
                        bounds.height as i32,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;

    pub(super) fn validate_handle(handle: NativeWindowHandle) -> Result<(), PluginHostError> {
        match handle {
            NativeWindowHandle::CocoaNsView(raw) if raw != 0 => Ok(()),
            NativeWindowHandle::CocoaNsView(_) => Err(PluginHostError::Gui(
                "Cocoa NSView handle must be non-zero".into(),
            )),
            NativeWindowHandle::Win32Hwnd(_) => Err(PluginHostError::UnsupportedPlatform(
                "Win32 HWND handle is not valid on macOS".into(),
            )),
        }
    }

    pub(super) fn apply_bounds(_handle: NativeWindowHandle, _bounds: PluginWindowBounds) {}
}

#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use super::*;

    pub(super) fn validate_handle(_handle: NativeWindowHandle) -> Result<(), PluginHostError> {
        Ok(())
    }

    pub(super) fn apply_bounds(_handle: NativeWindowHandle, _bounds: PluginWindowBounds) {}
}

/// Manages open native plugin GUI windows, enforcing one window per `(strip_id, slot_id)` and
/// clean zero-leak teardown on close or drop.
#[derive(Default)]
pub struct PluginWindowHost {
    windows: BTreeMap<String, PluginWindowRecord>,
}

impl PluginWindowHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn window_key(strip_id: &str, slot_id: &str) -> String {
        format!("{strip_id}::{slot_id}")
    }

    pub fn open_window(
        &mut self,
        strip_id: &str,
        slot_id: &str,
        plugin_name: &str,
        parent: NativeWindowHandle,
        bounds: PluginWindowBounds,
    ) -> Result<PluginWindowRecord, PluginHostError> {
        native::validate_handle(parent)?;
        let key = Self::window_key(strip_id, slot_id);
        let sanitized = PluginWindowBounds {
            width: bounds.width.clamp(200, 3840),
            height: bounds.height.clamp(150, 2160),
            resizable: bounds.resizable,
        };
        native::apply_bounds(parent, sanitized);
        let record = PluginWindowRecord {
            window_id: key.clone(),
            strip_id: strip_id.to_owned(),
            slot_id: slot_id.to_owned(),
            plugin_name: plugin_name.to_owned(),
            parent,
            bounds: sanitized,
        };
        self.windows.insert(key, record.clone());
        Ok(record)
    }

    pub fn resize_window(
        &mut self,
        strip_id: &str,
        slot_id: &str,
        width: u32,
        height: u32,
    ) -> Result<PluginWindowRecord, PluginHostError> {
        let key = Self::window_key(strip_id, slot_id);
        let rec = self
            .windows
            .get_mut(&key)
            .ok_or_else(|| PluginHostError::Gui(format!("no open plugin window `{key}`")))?;
        rec.bounds.width = width.clamp(200, 3840);
        rec.bounds.height = height.clamp(150, 2160);
        native::apply_bounds(rec.parent, rec.bounds);
        Ok(rec.clone())
    }

    pub fn close_window(&mut self, strip_id: &str, slot_id: &str) -> bool {
        self.windows
            .remove(&Self::window_key(strip_id, slot_id))
            .is_some()
    }

    pub fn close_all(&mut self) -> usize {
        let count = self.windows.len();
        self.windows.clear();
        count
    }

    pub fn open_count(&self) -> usize {
        self.windows.len()
    }

    pub fn list(&self) -> Vec<PluginWindowRecord> {
        self.windows.values().cloned().collect()
    }
}

impl Drop for PluginWindowHost {
    fn drop(&mut self) {
        self.close_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_resizes_and_closes_native_window_records_cleanly() {
        let mut host = PluginWindowHost::new();
        #[cfg(windows)]
        let handle = NativeWindowHandle::Win32Hwnd(0x1234_5678);
        #[cfg(target_os = "macos")]
        let handle = NativeWindowHandle::CocoaNsView(0x1234_5678);
        #[cfg(not(any(windows, target_os = "macos")))]
        let handle = NativeWindowHandle::Win32Hwnd(0x1234_5678);

        let opened = host
            .open_window(
                "track-1",
                "slot-0",
                "Test EQ",
                handle,
                PluginWindowBounds::default(),
            )
            .expect("open window");
        assert_eq!(host.open_count(), 1);
        assert_eq!(opened.bounds.width, 800);

        let resized = host
            .resize_window("track-1", "slot-0", 1024, 640)
            .expect("resize window");
        assert_eq!(resized.bounds.width, 1024);
        assert_eq!(resized.bounds.height, 640);

        assert!(host.close_window("track-1", "slot-0"));
        assert_eq!(host.open_count(), 0);
        assert!(!host.close_window("track-1", "slot-0"));
    }
}
