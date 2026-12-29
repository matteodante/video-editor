pub(crate) struct SurfaceTableInner;

impl SurfaceTableInner {
    pub(crate) fn lookup_from_pid(
        surface_ids: &[u32],
        _owner_pid: Option<u32>,
    ) -> Result<Self, String> {
        if surface_ids.is_empty() {
            return Ok(Self);
        }
        Err("shared texture surfaces are only supported on macOS and Windows".to_owned())
    }

    pub(crate) fn handle_for(&self, slot: usize) -> Result<[u8; size_of::<usize>()], String> {
        Err(format!("no surface for slot {slot}"))
    }

    pub(crate) fn clear(&mut self) {}
}
