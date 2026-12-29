use super::{
    BATCH_UNIFORM_SIZE, COLOR_BATCH, ComputeStage, EFFECT_SHADERS, LookStage, Stage, compute_stage,
    look_stage, separable, stage,
};
use crate::input_color::InputColorPass;
use crate::working::WorkingFormat;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// Device-keyed immutable GPU pipelines for [`super::EffectChain`].
///
/// Shared across viewers, playbacks, and exports running on the same `(Device, format, working)`.
/// Individual effect, separable, batch, look, and input-color shaders compile lazily on first use.
pub struct EffectChainPipelines {
    pub(super) format: wgpu::TextureFormat,
    pub(super) working: WorkingFormat,
    pub(super) sampler: wgpu::Sampler,
    pub(super) load_layout: wgpu::BindGroupLayout,
    pub(super) sanitize_in: wgpu::RenderPipeline,
    pub(super) sanitize: wgpu::RenderPipeline,
    effects: RwLock<HashMap<&'static str, Arc<Stage>>>,
    compute_effects: RwLock<HashMap<&'static str, Arc<ComputeStage>>>,
    separable: OnceLock<Result<separable::SeparableStages, String>>,
    batch: OnceLock<Result<Stage, String>>,
    look: OnceLock<Result<LookStage, String>>,
    input_color: OnceLock<InputColorPass>,
}

impl EffectChainPipelines {
    pub(super) fn from_base(
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        sampler: wgpu::Sampler,
        load_layout: wgpu::BindGroupLayout,
        sanitize_in: wgpu::RenderPipeline,
        sanitize: wgpu::RenderPipeline,
    ) -> Self {
        Self {
            format,
            working,
            sampler,
            load_layout,
            sanitize_in,
            sanitize,
            effects: RwLock::new(HashMap::new()),
            compute_effects: RwLock::new(HashMap::new()),
            separable: OnceLock::new(),
            batch: OnceLock::new(),
            look: OnceLock::new(),
            input_color: OnceLock::new(),
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn working(&self) -> WorkingFormat {
        self.working
    }

    pub fn has(kind: &str) -> bool {
        EFFECT_SHADERS.iter().any(|s| s.id == kind)
    }

    /// Number of lazily compiled single/compute effect shaders currently cached on this device.
    pub fn compiled_effect_count(&self) -> usize {
        let render = self.effects.read().map(|g| g.len()).unwrap_or(0);
        let compute = self.compute_effects.read().map(|g| g.len()).unwrap_or(0);
        render + compute
    }

    pub(super) fn effect_stage(
        &self,
        device: &wgpu::Device,
        kind: &str,
    ) -> Result<Arc<Stage>, String> {
        if let Ok(guard) = self.effects.read()
            && let Some(hit) = guard.get(kind)
        {
            return Ok(Arc::clone(hit));
        }
        let spec = EFFECT_SHADERS
            .iter()
            .find(|s| !s.compute && s.id == kind)
            .ok_or_else(|| format!("the effect `{kind}`, which v2 does not draw yet"))?;
        let built = Arc::new(stage(
            device,
            spec.id,
            spec.source,
            spec.entry,
            spec.uniform_size,
            spec.data,
            self.working,
        )?);
        let mut guard = self
            .effects
            .write()
            .map_err(|_| "effect pipelines lock poisoned".to_owned())?;
        Ok(Arc::clone(guard.entry(spec.id).or_insert(built)))
    }

    pub(super) fn compute_stage(
        &self,
        device: &wgpu::Device,
        kind: &str,
    ) -> Result<Arc<ComputeStage>, String> {
        if let Ok(guard) = self.compute_effects.read()
            && let Some(hit) = guard.get(kind)
        {
            return Ok(Arc::clone(hit));
        }
        let spec = EFFECT_SHADERS
            .iter()
            .find(|s| s.compute && s.id == kind)
            .ok_or_else(|| format!("the compute effect `{kind}`, which v2 does not draw yet"))?;
        let built = Arc::new(compute_stage(
            device,
            spec.id,
            spec.source,
            spec.entry,
            spec.uniform_size,
            self.working,
        )?);
        let mut guard = self
            .compute_effects
            .write()
            .map_err(|_| "compute effect pipelines lock poisoned".to_owned())?;
        Ok(Arc::clone(guard.entry(spec.id).or_insert(built)))
    }

    pub(super) fn separable(
        &self,
        device: &wgpu::Device,
    ) -> Result<&separable::SeparableStages, String> {
        self.separable
            .get_or_init(|| separable::SeparableStages::new(device, self.working))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(super) fn batch(&self, device: &wgpu::Device) -> Result<&Stage, String> {
        self.batch
            .get_or_init(|| {
                stage(
                    device,
                    "colour batch",
                    COLOR_BATCH,
                    "colorBatchFragment",
                    BATCH_UNIFORM_SIZE,
                    None,
                    self.working,
                )
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(super) fn look(&self, device: &wgpu::Device) -> Result<&LookStage, String> {
        self.look
            .get_or_init(|| look_stage(device, self.working))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(super) fn input_color(&self, device: &wgpu::Device) -> &InputColorPass {
        self.input_color
            .get_or_init(|| InputColorPass::new(device, self.working))
    }
}
