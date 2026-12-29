#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "macos", windows)))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(target_os = "macos", windows)))]
use other as platform;
#[cfg(windows)]
use windows as platform;

use napi::bindgen_prelude::*;
use napi_derive::napi;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

#[napi]
pub struct SurfaceTable {
    inner: platform::SurfaceTableInner,
}

#[napi]
impl SurfaceTable {
    #[napi(constructor)]
    pub fn new(surface_ids: Vec<u32>, owner_pid: Option<u32>) -> Result<Self> {
        Ok(Self {
            inner: platform::SurfaceTableInner::lookup_from_pid(&surface_ids, owner_pid)
                .map_err(reason)?,
        })
    }

    #[napi]
    pub fn handle_for(&self, slot: u32) -> Result<Buffer> {
        let bytes = self.inner.handle_for(slot as usize).map_err(reason)?;
        Ok(Buffer::from(bytes.to_vec()))
    }

    #[napi]
    pub fn clear(&mut self) {
        self.inner.clear();
    }
}
