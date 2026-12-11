//! Isolated plugin worker runtime (`editor-audio-worker`) hosting real CLAP, VST3, AudioUnit,
//! and deterministic built-in test plugins (`builtin.gain`, `builtin.delay_gain`, `builtin.crasher`).

use crate::ffi::audio_shm::{
    CMD_PROCESS, CMD_QUERY_LATENCY, CMD_RESET, CMD_SHUTDOWN, CMD_TRIGGER_CRASH,
    MAX_PARAM_CHANGES_PER_BLOCK, ParamChangeSlot,
};
use crate::ffi::{
    AudioPluginInstance, audiounit::AudioUnitInstance, clap::ClapPluginInstance,
    trigger_segfault_for_crash_test, vst3::Vst3PluginInstance,
};
use crate::ipc::WorkerAudioChannel;
use crate::{MAX_IPC_FRAMES, PluginDescriptor, PluginFormat, PluginHostError, PluginParamInfo};
use std::path::Path;
use std::sync::Arc;

pub const BUILTIN_GAIN_ID: &str = "builtin.gain";
pub const BUILTIN_DELAY_GAIN_ID: &str = "builtin.delay_gain";
pub const BUILTIN_CRASHER_ID: &str = "builtin.crasher";

pub const PARAM_GAIN: u32 = 0;
pub const PARAM_LATENCY: u32 = 1;
pub const PARAM_TRIGGER_CRASH: u32 = 99;

/// Descriptors for the deterministic in-repo test plugins used by PDC, crash-isolation, and IPC
/// benchmark suites.
pub fn builtin_test_descriptors() -> Vec<PluginDescriptor> {
    vec![
        PluginDescriptor {
            id: BUILTIN_GAIN_ID.into(),
            name: "Test Gain".into(),
            vendor: "Built-in Test".into(),
            version: "1.0.0".into(),
            format: PluginFormat::BuiltinTest,
            path: String::new(),
            category: "utility".into(),
            has_gui: false,
            initial_latency_samples: 0,
            parameters: vec![PluginParamInfo {
                id: PARAM_GAIN,
                name: "Gain".into(),
                min: 0.0,
                max: 4.0,
                default_value: 1.0,
                unit: "x".into(),
                automatable: true,
            }],
        },
        PluginDescriptor {
            id: BUILTIN_DELAY_GAIN_ID.into(),
            name: "Test Latency Delay".into(),
            vendor: "Built-in Test".into(),
            version: "1.0.0".into(),
            format: PluginFormat::BuiltinTest,
            path: String::new(),
            category: "utility".into(),
            has_gui: false,
            initial_latency_samples: 1024,
            parameters: vec![
                PluginParamInfo {
                    id: PARAM_GAIN,
                    name: "Gain".into(),
                    min: 0.0,
                    max: 4.0,
                    default_value: 1.0,
                    unit: "x".into(),
                    automatable: true,
                },
                PluginParamInfo {
                    id: PARAM_LATENCY,
                    name: "Latency".into(),
                    min: 0.0,
                    max: 16_384.0,
                    default_value: 1024.0,
                    unit: "samples".into(),
                    automatable: false,
                },
            ],
        },
        PluginDescriptor {
            id: BUILTIN_CRASHER_ID.into(),
            name: "Test Crasher".into(),
            vendor: "Built-in Test".into(),
            version: "1.0.0".into(),
            format: PluginFormat::BuiltinTest,
            path: String::new(),
            category: "diagnostic".into(),
            has_gui: false,
            initial_latency_samples: 0,
            parameters: vec![
                PluginParamInfo {
                    id: PARAM_GAIN,
                    name: "Gain".into(),
                    min: 0.0,
                    max: 4.0,
                    default_value: 1.0,
                    unit: "x".into(),
                    automatable: true,
                },
                PluginParamInfo {
                    id: PARAM_TRIGGER_CRASH,
                    name: "Trigger Crash".into(),
                    min: 0.0,
                    max: 1.0,
                    default_value: 0.0,
                    unit: String::new(),
                    automatable: false,
                },
            ],
        },
    ]
}

struct BuiltinTestPlugin {
    plugin_id: String,
    gain: f32,
    latency: usize,
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    cursor: usize,
    crash_armed: bool,
}

impl BuiltinTestPlugin {
    fn new(
        plugin_id: &str,
        initial_latency: u32,
        initial_gain: f32,
    ) -> Result<Self, PluginHostError> {
        let latency = match plugin_id {
            BUILTIN_GAIN_ID => initial_latency as usize,
            BUILTIN_DELAY_GAIN_ID => {
                if initial_latency == 0 {
                    1024
                } else {
                    initial_latency as usize
                }
            }
            BUILTIN_CRASHER_ID => initial_latency as usize,
            other => {
                return Err(PluginHostError::NotFound(format!(
                    "unknown builtin test plugin `{other}`"
                )));
            }
        };
        Ok(Self {
            plugin_id: plugin_id.to_owned(),
            gain: initial_gain,
            latency,
            ring_l: vec![0.0; latency],
            ring_r: vec![0.0; latency],
            cursor: 0,
            crash_armed: false,
        })
    }

    fn set_latency(&mut self, new_latency: usize) {
        let clamped = new_latency.min(32_768);
        if clamped == self.latency {
            return;
        }
        self.latency = clamped;
        self.ring_l.clear();
        self.ring_l.resize(clamped, 0.0);
        self.ring_r.clear();
        self.ring_r.resize(clamped, 0.0);
        self.cursor = 0;
    }
}

impl AudioPluginInstance for BuiltinTestPlugin {
    fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    fn latency_samples(&self) -> u32 {
        self.latency as u32
    }

    fn parameters(&self) -> Vec<PluginParamInfo> {
        builtin_test_descriptors()
            .into_iter()
            .find(|d| d.id == self.plugin_id)
            .map(|d| d.parameters)
            .unwrap_or_default()
    }

    fn set_parameter(&mut self, param_id: u32, value: f64) {
        match param_id {
            PARAM_GAIN => self.gain = (value as f32).clamp(0.0, 16.0),
            PARAM_LATENCY => self.set_latency(value.max(0.0).round() as usize),
            PARAM_TRIGGER_CRASH if self.plugin_id == BUILTIN_CRASHER_ID && value > 0.5 => {
                self.crash_armed = true;
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.cursor = 0;
    }

    fn process_stereo(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        if self.crash_armed {
            trigger_segfault_for_crash_test();
        }
        let frames = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());
        let g = self.gain;
        if self.latency == 0 {
            for i in 0..frames {
                out_l[i] = in_l[i] * g;
                out_r[i] = in_r[i] * g;
            }
            return;
        }
        let n = self.latency;
        let mut cur = self.cursor;
        for i in 0..frames {
            let dl = self.ring_l[cur];
            let dr = self.ring_r[cur];
            self.ring_l[cur] = in_l[i];
            self.ring_r[cur] = in_r[i];
            out_l[i] = dl * g;
            out_r[i] = dr * g;
            cur += 1;
            if cur >= n {
                cur = 0;
            }
        }
        self.cursor = cur;
    }
}

/// Arguments parsed by `editor-audio-worker` when serving a shared-memory audio channel.
#[derive(Clone, Debug)]
pub struct WorkerRunArgs {
    pub shm_name: String,
    pub format: PluginFormat,
    pub plugin_path: String,
    pub plugin_id: String,
    pub sample_rate: u32,
    pub initial_latency: u32,
    pub initial_gain: f32,
    pub watch_parent_stdin: bool,
}

fn instantiate_plugin(
    args: &WorkerRunArgs,
) -> Result<Box<dyn AudioPluginInstance>, PluginHostError> {
    match args.format {
        PluginFormat::BuiltinTest => Ok(Box::new(BuiltinTestPlugin::new(
            &args.plugin_id,
            args.initial_latency,
            args.initial_gain,
        )?)),
        PluginFormat::Clap => Ok(Box::new(ClapPluginInstance::load(
            Path::new(&args.plugin_path),
            &args.plugin_id,
            args.sample_rate,
            MAX_IPC_FRAMES as u32,
        )?)),
        PluginFormat::Vst3 => Ok(Box::new(Vst3PluginInstance::load(
            Path::new(&args.plugin_path),
            &args.plugin_id,
            args.sample_rate,
            MAX_IPC_FRAMES as u32,
        )?)),
        PluginFormat::AudioUnit => Ok(Box::new(AudioUnitInstance::load(
            &args.plugin_id,
            args.sample_rate,
        )?)),
    }
}

/// Runs the isolated plugin worker processing loop until `CMD_SHUTDOWN` or parent stdin EOF.
pub fn run_worker(args: &WorkerRunArgs) -> Result<(), PluginHostError> {
    let channel = Arc::new(WorkerAudioChannel::open(&args.shm_name)?);
    if args.watch_parent_stdin {
        let ch = Arc::clone(&channel);
        let _ = std::thread::Builder::new()
            .name("audio-worker-stdin-watch".into())
            .spawn(move || {
                use std::io::Read;
                let mut stdin = std::io::stdin().lock();
                let mut buf = [0u8; 64];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            ch.signal_parent_eof();
                            break;
                        }
                        Ok(_) => {}
                    }
                }
            });
    }
    let mut plugin = instantiate_plugin(args)?;
    channel.mark_ready(plugin.latency_samples());

    let mut params = [ParamChangeSlot::default(); MAX_PARAM_CHANGES_PER_BLOCK];
    let mut in_l = [0.0_f32; MAX_IPC_FRAMES];
    let mut in_r = [0.0_f32; MAX_IPC_FRAMES];
    let mut out_l = [0.0_f32; MAX_IPC_FRAMES];
    let mut out_r = [0.0_f32; MAX_IPC_FRAMES];

    while let Some((cmd, frames, _sr, pcount)) =
        channel.wait_request(&mut params, &mut in_l, &mut in_r)
    {
        for p in &params[..pcount] {
            plugin.set_parameter(p.param_id, f64::from(p.value));
        }
        match cmd {
            CMD_PROCESS => {
                plugin.process_stereo(
                    &in_l[..frames],
                    &in_r[..frames],
                    &mut out_l[..frames],
                    &mut out_r[..frames],
                );
                channel.finish_request(frames, plugin.latency_samples(), 0, &out_l, &out_r);
            }
            CMD_RESET => {
                plugin.reset();
                channel.finish_request(0, plugin.latency_samples(), 0, &out_l, &out_r);
            }
            CMD_QUERY_LATENCY => {
                channel.finish_request(0, plugin.latency_samples(), 0, &out_l, &out_r);
            }
            CMD_TRIGGER_CRASH => {
                trigger_segfault_for_crash_test();
            }
            CMD_SHUTDOWN => break,
            _ => {
                channel.finish_request(0, plugin.latency_samples(), 1, &out_l, &out_r);
            }
        }
    }
    Ok(())
}
