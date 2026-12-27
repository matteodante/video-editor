use super::{
    Compositor, FULL_TRIANGLE_WGSL, Picture, pipeline, texture_entry, uniform, uniform_entry,
};

impl Compositor {
    /// Apply a vertically stacked colour/matte pair in native source coordinates. Keep the
    /// source precision and signal even when the final composition targets an 8-bit surface.
    pub fn composite_patch(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        original: &Picture,
        stacked: &Picture,
        origin: [u32; 2],
        source_size: (u32, u32),
    ) -> Result<Picture, &'static str> {
        let format = original.format();
        let slot = match format {
            wgpu::TextureFormat::Rgba16Float => 0,
            wgpu::TextureFormat::Rgba32Float => 1,
            _ => return Err("unsupported patch target"),
        };
        let (w, rows) = stacked.dimensions();
        let h = rows / 2;
        if !rows.is_multiple_of(2)
            || origin[0].checked_add(w).is_none_or(|x| x > source_size.0)
            || origin[1].checked_add(h).is_none_or(|y| y > source_size.1)
        {
            return Err("invalid patch bounds");
        }
        let pass = self.patch[slot].get_or_init(|| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("stacked patch"),
                entries: &[texture_entry(0), texture_entry(1), uniform_entry(2)],
            });
            pipeline(
                device,
                "stacked patch",
                format!(
                    "{FULL_TRIANGLE_WGSL}{}",
                    include_str!("patch_composite.wgsl")
                ),
                &layout,
                format,
            )
        });
        let params = uniform(
            device,
            &[
                origin[0] as f32,
                origin[1] as f32,
                w as f32,
                h as f32,
                source_size.0 as f32,
                source_size.1 as f32,
                0.0,
                0.0,
            ],
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("stacked patch"),
            layout: &pass.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(original.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(stacked.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let output = self.pool.take(
            device,
            "patched source",
            original.dimensions(),
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        Self::pass(encoder, output.view(), Some((pass, &group)));
        let mut picture = Picture::from_pooled(output).with_has_alpha_opt(original.has_alpha());
        picture.stream_transfer = original.stream_transfer();
        Ok(picture)
    }
}
