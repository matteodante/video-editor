---
name: editor-debug
description: Systematic root-cause diagnosis loop for WGSL GPU shaders (Optical Flow, VectorBlur, warp, color, compositor), playback stutter, memory growth, audio glitches, and Rust/Electron crashes.
---

# Editor Debug & Diagnostics

Use this skill for visual artifacts, timing/sync drift, OOM/memory leaks, audio clicks, or native crashes.

## Steps

1. **Reproduce small first**: Build a minimal deterministic repro (synthetic Rust unit test in `editor-gpu` / `editor-core`, `testsrc2-256x144-30fps.mp4`, or synthetic frame fixture) before running multi-GB 4K footage.
2. **Trace to the root cause**:
   - Inspect shader math/uniforms, raw pixel deltas, `live.jsonl` forensic events, or `addon.engineCounts()` (`threads`, `decoders`, `leases`).
   - Never hide symptoms with sleeps, retries, silent clamps, or relaxed test tolerances.
   - Turn every structural root cause into an automated regression check (`cargo test`, Vitest, or `xtask`).
3. **Prove the fix twice**:
   - **Automated test**: Write a failing test before the fix and confirm it passes after.
   - **Real-artifact check**: Render real PNGs (`editor render`, `addon.renderProjectFrame`, or MCP `frame`) and inspect them visually, or run CDP end-to-end UI/stress/torture verification.
4. **Measure real 4K footage only after synthetic repro is green**:
   - Serialize heavy 16 GB macOS runs through `./scripts/heavy.sh -- ...`.
   - Report exact measured numbers, the limiting bottleneck, and what was not measured.
5. **Process safety**: Never kill processes by broad image name (`pkill -f`, `node.exe`, `python.exe`, `blender.exe`). Stop only verified PIDs you spawned.
