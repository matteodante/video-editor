//! Worker-side OpenFX 1.5 execution loop run inside the isolated `editor-ofx-worker` binary.

use crate::OfxHostError;
use crate::ofx::ffi::host_impl::LiveOfxPlugin;
use crate::ofx::platform::{CMD_RENDER, CMD_SHUTDOWN};
use crate::ofx::shm::WorkerFrameChannel;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Launch parameters for the isolated `editor-ofx-worker` process.
#[derive(Clone, Debug)]
pub struct OfxWorkerRunArgs {
    pub shm_name: String,
    pub plugin_id: String,
    pub plugin_path: Option<String>,
    pub max_width: u32,
    pub max_height: u32,
    pub watch_parent_stdin: bool,
}

/// Attaches to the shared-memory frame channel, instantiates the target OpenFX 1.5 plugin, and
/// serves zero-copy float32 RGBA render requests until the host signals shutdown or parent stdin EOF.
pub fn run_ofx_worker(args: &OfxWorkerRunArgs) -> Result<(), OfxHostError> {
    let mut channel = WorkerFrameChannel::open(&args.shm_name, args.max_width, args.max_height)?;
    let parent_eof = args.watch_parent_stdin.then(|| {
        let flag = Arc::new(AtomicBool::new(false));
        let flag_bg = Arc::clone(&flag);
        let _ = std::thread::Builder::new()
            .name("ofx-worker-stdin-watch".into())
            .spawn(move || {
                use std::io::Read;
                let mut stdin = std::io::stdin().lock();
                let mut buf = [0u8; 64];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            flag_bg.store(true, Ordering::Release);
                            break;
                        }
                        Ok(_) => {}
                    }
                }
            });
        flag
    });
    let bundle_path = args
        .plugin_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(Path::new);
    let mut plugin = LiveOfxPlugin::load(&args.plugin_id, bundle_path)?;
    channel.mark_ready();

    while let Some(req) = channel.wait_request_with_stop(parent_eof.as_deref()) {
        match req.command {
            CMD_RENDER => {
                let (input, output) = channel.frame_slices_mut(req.width, req.height);
                let status = match plugin.render_rgba_f32(
                    req.time,
                    req.width,
                    req.height,
                    &req.params,
                    input,
                    output,
                ) {
                    Ok(()) => 0,
                    Err(_) => 1,
                };
                channel.finish_request(status);
            }
            CMD_SHUTDOWN => break,
            _ => channel.finish_request(0),
        }
    }
    Ok(())
}
