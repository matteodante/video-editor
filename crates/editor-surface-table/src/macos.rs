use std::ffi::c_void;
use std::ptr::NonNull;

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceLookup(csid: u32) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
}

pub(crate) struct SurfaceTableInner {
    surfaces: Vec<NonNull<c_void>>,
}

// SAFETY: IOSurfaceRef is a thread-safe CoreFoundation object; SurfaceTableInner only hands out
// its address and releases it once in `clear`/`Drop`.
unsafe impl Send for SurfaceTableInner {}
unsafe impl Sync for SurfaceTableInner {}

impl SurfaceTableInner {
    pub(crate) fn lookup_from_pid(
        surface_ids: &[u32],
        _owner_pid: Option<u32>,
    ) -> Result<Self, String> {
        let mut surfaces: Vec<NonNull<c_void>> = Vec::with_capacity(surface_ids.len());
        for &id in surface_ids {
            // SAFETY: IOSurfaceLookup returns a +1 retained IOSurfaceRef (Create Rule) or NULL.
            let raw = unsafe { IOSurfaceLookup(id) };
            let Some(ptr) = NonNull::new(raw) else {
                for owned in surfaces.drain(..) {
                    // SAFETY: each retained IOSurfaceRef in `surfaces` came from IOSurfaceLookup.
                    unsafe { CFRelease(owned.as_ptr().cast_const()) };
                }
                return Err(format!("IOSurfaceLookup({id}) returned NULL"));
            };
            surfaces.push(ptr);
        }
        Ok(Self { surfaces })
    }

    pub(crate) fn handle_for(&self, slot: usize) -> Result<[u8; size_of::<usize>()], String> {
        let ptr = self
            .surfaces
            .get(slot)
            .ok_or_else(|| format!("no surface for slot {slot}"))?;
        Ok((ptr.as_ptr() as usize).to_ne_bytes())
    }

    pub(crate) fn clear(&mut self) {
        for ptr in self.surfaces.drain(..) {
            // SAFETY: each retained IOSurfaceRef in `self.surfaces` came from IOSurfaceLookup
            // and is released exactly once here.
            unsafe { CFRelease(ptr.as_ptr().cast_const()) };
        }
    }
}

impl Drop for SurfaceTableInner {
    fn drop(&mut self) {
        self.clear();
    }
}
