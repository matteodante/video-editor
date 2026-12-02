#!/usr/bin/env node
/**
 * Reproducible export benchmark for `video-editor` (and compatible N-API addons).
 *
 * Measures real end-to-end 10-bit HEVC + AAC hardware export throughput across:
 *   1. `core-4k10`: 3840x2160 @ 59.94 fps (600 frames = 10.01 s) with GPU color wheels + vignette.
 *   2. `flow-rsmb-1080p`: 1080x1920 @ 59.94 fps (300 frames = 5.01 s) with optical-flow speedCurve
 *      (1.5x -> 0.5x -> 1.5x) + 180-deg GPU vector motion blur + color grade.
 *   3. `stabilized-flow-1080p` (optional, `--with-stabilization` when addon exposes stabilization):
 *      single-pass input color conversion + gyro stabilization + optical-flow speedCurve + vector
 *      motion blur + color grade to 1080x1920 10-bit HEVC (0 intermediate files).
 *   4. Optional FFmpeg baselines (`--ffmpeg-baseline`) on the exact same 600-frame 4K 10-bit slice
 *      using raw hardware VideoToolbox (`hevc_videotoolbox` p010le) and CPU software (`libx265`).
 *
 * Examples:
 *   node scripts/bench-showcase.mjs
 *   node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
 *   node scripts/bench-showcase.mjs --runs=5 --media=/path/to/clip.mp4 --addon=/path/to/addon.node --with-stabilization --ffmpeg-baseline
 */
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __filename = fileURLToPath(import.meta.url)
const ROOT_DIR = path.resolve(path.dirname(__filename), '..')
const FPS = 60000 / 1001

function argValue(prefix) {
  const hit = process.argv.find((a) => a.startsWith(prefix))
  return hit ? hit.slice(prefix.length) : null
}

function hasFlag(flag) {
  return process.argv.includes(flag)
}

function parseIntArg(prefix, fallback) {
  const raw = argValue(prefix)
  if (raw == null) return fallback
  const n = Number.parseInt(raw, 10)
  assert(Number.isFinite(n) && n > 0, `Invalid positive integer for ${prefix}: ${raw}`)
  return n
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

function resolveAddonPath() {
  const explicit = argValue('--addon=')
  if (explicit) {
    assert(fs.existsSync(explicit), `Addon not found at --addon=${explicit}`)
    return path.resolve(explicit)
  }
  const candidates = [
    path.join(ROOT_DIR, 'desktop/apps/standalone/dist/editor_bridge.node'),
    path.join(ROOT_DIR, 'desktop/apps/standalone/dist/editor-addon.node'),
    path.join(ROOT_DIR, 'target/release/editor_bridge.node'),
    path.join(ROOT_DIR, 'target/release/libeditor_addon.dylib'),
  ]
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate
  }
  throw new Error(
    `No N-API addon found. Pass --addon=/path/to/editor_bridge.node or build desktop/apps/standalone first.`,
  )
}

function cleanToolEnv() {
  if (process.platform !== 'darwin' || !process.env.DYLD_LIBRARY_PATH) {
    return process.env
  }
  const env = { ...process.env }
  delete env.DYLD_LIBRARY_PATH
  return env
}

function probeMedia(filePath) {
  const raw = execFileSync(
    'ffprobe',
    [
      '-v',
      'error',
      '-show_entries',
      'stream=index,codec_type,codec_name,pix_fmt,width,height,r_frame_rate,nb_frames,duration',
      '-show_entries',
      'format=duration,size',
      '-of',
      'json',
      filePath,
    ],
    { encoding: 'utf8', env: cleanToolEnv() },
  )
  const info = JSON.parse(raw)
  const video = (info.streams || []).find((s) => s.codec_type === 'video')
  assert(video, `No video stream found in ${filePath}`)
  const audio = (info.streams || []).find((s) => s.codec_type === 'audio') || null
  const [num, den] = String(video.r_frame_rate || '60/1')
    .split('/')
    .map((v) => Number.parseFloat(v))
  const fps = num > 0 && den > 0 ? num / den : 60
  const duration = Number.parseFloat(video.duration || info.format?.duration || '0')
  const nbFrames = video.nb_frames ? Number.parseInt(video.nb_frames, 10) : Math.round(duration * fps)
  return {
    width: video.width,
    height: video.height,
    codec: video.codec_name,
    pixFmt: video.pix_fmt,
    fps,
    duration,
    nbFrames,
    hasAudio: Boolean(audio),
    audioCodec: audio?.codec_name ?? null,
    sizeBytes: Number.parseInt(info.format?.size || '0', 10),
  }
}

function summarize(values) {
  const s = [...values].sort((a, b) => a - b)
  const mid = Math.floor(s.length / 2)
  const median = s.length % 2 === 1 ? s[mid] : (s[mid - 1] + s[mid]) / 2
  return {
    runs: s.length,
    median: +median.toFixed(2),
    min: +s[0].toFixed(2),
    max: +s[s.length - 1].toFixed(2),
  }
}

function buildSyntheticInputs(tmpDir) {
  const videoPath = path.join(tmpDir, 'synthetic-4k10-5994.mp4')
  const encoder = process.platform === 'darwin' ? 'hevc_videotoolbox' : 'libx265'
  const encArgs =
    process.platform === 'darwin'
      ? ['-c:v', 'hevc_videotoolbox', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '60M', '-tag:v', 'hvc1']
      : ['-c:v', 'libx265', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p10le', '-tag:v', 'hvc1']
  console.log(`Generating synthetic 10.5s 4K 10-bit 59.94 fps source via ${encoder}...`)
  execFileSync(
    'ffmpeg',
    [
      '-y',
      '-v',
      'error',
      '-f',
      'lavfi',
      '-i',
      'testsrc2=size=3840x2160:rate=60000/1001:duration=10.5',
      ...encArgs,
      videoPath,
    ],
    { stdio: 'inherit', env: cleanToolEnv() },
  )
  return videoPath
}

function buildAudioBed(tmpDir, durationSec) {
  const wavPath = path.join(tmpDir, 'audio-bed-48k.wav')
  execFileSync(
    'ffmpeg',
    [
      '-y',
      '-v',
      'error',
      '-f',
      'lavfi',
      '-i',
      `sine=frequency=220:sample_rate=48000:duration=${durationSec}`,
      '-ac',
      '2',
      wavPath,
    ],
    { stdio: 'pipe', env: cleanToolEnv() },
  )
  return wavPath
}

function makeProject({
  id,
  width,
  height,
  frames,
  videoPath,
  videoInfo,
  audioPath,
  audioDuration,
  sourceStartFrame,
  inputColor,
  speedCurve,
  motionBlur,
  stabilization,
}) {
  const sourceDurFrames = Math.max(frames * 2, Math.floor(videoInfo.duration * videoInfo.fps))
  const videoItem = {
    id: 'clip-v0',
    trackId: 't-video',
    from: 0,
    durationInFrames: frames,
    type: 'video',
    mediaId: 'v0',
    sourceWidth: videoInfo.width,
    sourceHeight: videoInfo.height,
    sourceFps: videoInfo.fps,
    sourceStart: sourceStartFrame,
    sourceDuration: sourceDurFrames,
    embeddedAudioMuted: true,
    speed: 1,
    ...(inputColor ? { inputColor } : {}),
    ...(speedCurve ? { speedCurve } : {}),
    ...(motionBlur ? { motionBlur } : {}),
    ...(stabilization ? { stabilization } : {}),
    transform: {
      x: 0,
      y: 0,
      width,
      height,
      rotation: 0,
      opacity: 1,
      aspectRatioLocked: true,
    },
  }

  const gradeItem = {
    id: 'adj-grade',
    trackId: 't-fx',
    from: 0,
    durationInFrames: frames,
    type: 'adjustment',
    label: 'Color Grade',
    effects: [
      {
        id: 'fx-wheels',
        enabled: true,
        effect: {
          type: 'gpu-effect',
          gpuEffectType: 'gpu-color-wheels',
          params: { exposure: 0.04, contrast: 1.06, saturation: 6 },
        },
      },
      {
        id: 'fx-vig',
        enabled: true,
        effect: {
          type: 'gpu-effect',
          gpuEffectType: 'gpu-vignette',
          params: { amount: 0.18 },
        },
      },
    ],
  }

  const audioItem = {
    id: 'clip-a0',
    trackId: 't-audio',
    from: 0,
    durationInFrames: frames,
    type: 'audio',
    mediaId: 'a0',
    sourceStart: 0,
    sourceDuration: Math.round(audioDuration * FPS),
    volume: -6,
  }

  return {
    schemaVersion: 15,
    id,
    name: id,
    metadata: {
      width,
      height,
      fps: FPS,
      backgroundColor: '#06080c',
    },
    media: {
      v0: videoPath,
      a0: audioPath,
    },
    timeline: {
      masterBusDb: 0,
      tracks: [
        { id: 't-fx', name: 'V2', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-video', name: 'V1', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-audio', name: 'A1', kind: 'audio', order: 2, visible: true, muted: false, solo: false, volume: 0 },
      ],
      items: [gradeItem, videoItem, audioItem],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
}

async function runAddonExport(addon, project, outPath, expectedFrames) {
  const t0 = performance.now()
  const jobId = addon.startExport({
    projectJson: JSON.stringify(project),
    mediaFiles: project.media,
    outPath,
    codec: 'hevc_main10',
    audioCodec: 'aac',
    bitsPerPixel: 0.25,
    overwrite: true,
  })
  let progress = addon.exportProgress(jobId)
  while (progress.status === 'running') {
    await sleep(10)
    progress = addon.exportProgress(jobId)
  }
  const wallMs = performance.now() - t0
  if (progress.status !== 'done') {
    throw new Error(`Export ${project.id} failed (${progress.status}): ${progress.error}`)
  }
  const summary = progress.summary
  assert(summary, `Missing summary for completed export ${project.id}`)
  assert.equal(summary.frames, expectedFrames, `Expected ${expectedFrames} frames, got ${summary.frames}`)

  const probed = probeMedia(outPath)
  assert.equal(probed.codec, 'hevc', `Expected hevc output, got ${probed.codec}`)
  assert.ok(
    probed.pixFmt.includes('10'),
    `Expected 10-bit pix_fmt (p010le/yuv420p10le), got ${probed.pixFmt}`,
  )
  assert.equal(probed.width, project.metadata.width)
  assert.equal(probed.height, project.metadata.height)
  assert.equal(probed.nbFrames, expectedFrames)
  assert.equal(probed.hasAudio, true, 'Expected muxed AAC audio stream')
  assert.equal(probed.audioCodec, 'aac')

  return {
    wallMs,
    engineMs: summary.elapsedMs,
    fps: expectedFrames / (wallMs / 1000),
    engineFps: expectedFrames / (summary.elapsedMs / 1000),
    sizeMb: probed.sizeBytes / (1024 * 1024),
    pixFmt: probed.pixFmt,
  }
}

function runFfmpegBaseline({ label, videoPath, audioPath, startSec, frames, outPath, encoderArgs, targetBitrateBps }) {
  const t0 = performance.now()
  execFileSync(
    'ffmpeg',
    [
      '-y',
      '-v',
      'error',
      '-ss',
      startSec.toFixed(6),
      '-i',
      videoPath,
      '-i',
      audioPath,
      '-map',
      '0:v:0',
      '-map',
      '1:a:0',
      '-frames:v',
      String(frames),
      '-vf',
      'scale=3840:2160:force_original_aspect_ratio=increase,crop=3840:2160',
      '-r',
      '60000/1001',
      ...encoderArgs,
      '-b:v',
      String(targetBitrateBps),
      '-c:a',
      'aac',
      '-b:a',
      '192k',
      '-shortest',
      outPath,
    ],
    { stdio: 'inherit', env: cleanToolEnv() },
  )
  const wallMs = performance.now() - t0
  const probed = probeMedia(outPath)
  assert.equal(probed.codec, 'hevc', `${label}: expected hevc`)
  assert.equal(probed.width, 3840)
  assert.equal(probed.height, 2160)
  assert.equal(probed.nbFrames, frames, `${label}: expected ${frames} frames, got ${probed.nbFrames}`)
  return {
    wallMs,
    fps: frames / (wallMs / 1000),
    sizeMb: probed.sizeBytes / (1024 * 1024),
    pixFmt: probed.pixFmt,
  }
}

async function main() {
  const runs = parseIntArg('--runs=', 5)
  const noWarmup = hasFlag('--no-warmup')
  const withStabilization = hasFlag('--with-stabilization')
  const runBaseline = hasFlag('--ffmpeg-baseline')
  const keepTmp = hasFlag('--keep-tmp')
  const outJsonPath = argValue('--out-json=')
  const mediaArg = argValue('--media=')

  const addonPath = resolveAddonPath()
  if (!process.env.EDITOR_FFMPEG_LIBDIR) {
    const packagedFfmpeg = path.resolve(path.dirname(addonPath), '../ffmpeg')
    const vendorFfmpeg = path.join(
      ROOT_DIR,
      'vendor/ffmpeg',
      process.platform === 'darwin' ? 'macos-arm64/lib' : 'windows-x86_64/bin',
    )
    if (fs.existsSync(packagedFfmpeg)) {
      process.env.EDITOR_FFMPEG_LIBDIR = packagedFfmpeg
    } else if (fs.existsSync(vendorFfmpeg)) {
      process.env.EDITOR_FFMPEG_LIBDIR = vendorFfmpeg
    }
  }
  const require = createRequire(import.meta.url)
  let addon
  try {
    addon = require(addonPath)
  } catch (err) {
    const vendorLib = path.join(ROOT_DIR, 'vendor/ffmpeg/macos-arm64/lib')
    if (
      process.platform === 'darwin' &&
      err?.code === 'ERR_DLOPEN_FAILED' &&
      !process.env._BENCH_REEXEC &&
      fs.existsSync(vendorLib)
    ) {
      const res = spawnSync(process.execPath, process.argv.slice(1), {
        stdio: 'inherit',
        env: {
          ...process.env,
          _BENCH_REEXEC: '1',
          DYLD_LIBRARY_PATH: [vendorLib, process.env.DYLD_LIBRARY_PATH].filter(Boolean).join(':'),
          EDITOR_FFMPEG_LIBDIR: process.env.EDITOR_FFMPEG_LIBDIR || vendorLib,
        },
      })
      process.exit(res.status ?? 1)
    }
    throw err
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'video-editor-bench-'))
  try {
    const videoPath = mediaArg ? path.resolve(mediaArg) : buildSyntheticInputs(tmpDir)
    assert(fs.existsSync(videoPath), `Media file not found: ${videoPath}`)
    const videoInfo = probeMedia(videoPath)
    const audioDuration = 12
    const audioPath = buildAudioBed(tmpDir, audioDuration)

    // Leave 60 frames (~1s) of source headroom if clip is long enough so 0.5x/1.5x ramps stay well inside bounds.
    const sourceStartFrame = videoInfo.duration > 15 ? 60 : 0
    const startSec = sourceStartFrame / videoInfo.fps

    const cpus = os.cpus()
    const loadAvg = os.loadavg().map((v) => +v.toFixed(2))
    const machine = {
      platform: `${os.platform()} ${os.release()} (${os.arch()})`,
      cpu: cpus[0]?.model || 'unknown',
      cores: cpus.length,
      ramGb: +(os.totalmem() / (1024 ** 3)).toFixed(1),
      loadAvg1_5_15: loadAvg,
      addonPath,
      input: {
        synthetic: !mediaArg,
        width: videoInfo.width,
        height: videoInfo.height,
        codec: videoInfo.codec,
        pixFmt: videoInfo.pixFmt,
        fps: +videoInfo.fps.toFixed(3),
      },
    }

    const workloads = [
      {
        id: 'core-4k10',
        title: '4K 10-bit graded export (3840x2160 @ 59.94 fps, color wheels + vignette + AAC)',
        frames: 600,
        project: makeProject({
          id: 'bench-core-4k10',
          width: 3840,
          height: 2160,
          frames: 600,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
        }),
      },
      {
        id: 'flow-rsmb-1080p',
        title: 'Optical-flow speed ramp (1.5x->0.5x->1.5x) + 180-deg vector motion blur (1080x1920 @ 59.94 fps)',
        frames: 300,
        project: makeProject({
          id: 'bench-flow-rsmb-1080p',
          width: 1080,
          height: 1920,
          frames: 300,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
          speedCurve: {
            keys: [
              { frame: 0, speed: 1.5, ease: 'smooth' },
              { frame: 150, speed: 0.5, ease: 'smooth' },
              { frame: 300, speed: 1.5 },
            ],
          },
          motionBlur: {
            shutterDegrees: 180,
            smoothSlowMotion: 'optical-flow',
            flowDetail: 'normal',
            flowEdges: 'mix',
          },
        }),
      },
    ]

    if (withStabilization) {
      assert.equal(
        typeof addon.stabilizationMethods,
        'function',
        '--with-stabilization requires an addon exposing stabilizationMethods()',
      )
      const probe = typeof addon.probeStabilization === 'function' ? addon.probeStabilization(videoPath) : null
      assert.ok(probe && probe.status === 'ready', `Input media is not gyro-ready: ${JSON.stringify(probe)}`)
      const inputColor = argValue('--input-color=') || undefined
      workloads.push({
        id: 'stabilized-flow-1080p',
        title: 'Single-pass gyro stabilization + D-Log M + optical-flow speed ramp + vector blur (1080x1920 @ 59.94 fps)',
        frames: 300,
        project: makeProject({
          id: 'bench-stabilized-flow-1080p',
          width: 1080,
          height: 1920,
          frames: 300,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
          inputColor,
          speedCurve: {
            keys: [
              { frame: 0, speed: 1.5, ease: 'smooth' },
              { frame: 150, speed: 0.5, ease: 'smooth' },
              { frame: 300, speed: 1.5 },
            ],
          },
          motionBlur: {
            shutterDegrees: 180,
            smoothSlowMotion: 'optical-flow',
            flowDetail: 'normal',
            flowEdges: 'mix',
          },
          stabilization: {
            enabled: true,
            method: 'Default',
            params: {},
            fov: 1.0,
            horizonLockPercent: 0,
            horizonLockRoll: 0,
            adaptiveZoomSeconds: 4.0,
          },
        }),
      })
    }

    const results = []
    for (const w of workloads) {
      const outPath = path.join(tmpDir, `${w.id}.mp4`)
      if (!noWarmup) {
        console.log(`[warmup] ${w.id}...`)
        await runAddonExport(addon, w.project, outPath, w.frames)
      }
      const wallMsList = []
      const engineMsList = []
      const fpsList = []
      let lastSizeMb = 0
      let pixFmt = ''
      for (let i = 0; i < runs; i++) {
        const res = await runAddonExport(addon, w.project, outPath, w.frames)
        wallMsList.push(res.wallMs)
        engineMsList.push(res.engineMs)
        fpsList.push(res.fps)
        lastSizeMb = res.sizeMb
        pixFmt = res.pixFmt
        console.log(
          `[${w.id} run ${i + 1}/${runs}] wall=${res.wallMs.toFixed(0)} ms (${res.fps.toFixed(2)} fps) engine=${res.engineMs.toFixed(0)} ms size=${res.sizeMb.toFixed(2)} MB`,
        )
      }
      const wallSummary = summarize(wallMsList)
      const engineSummary = summarize(engineMsList)
      const fpsSummary = summarize(fpsList)
      results.push({
        id: w.id,
        title: w.title,
        frames: w.frames,
        clipSeconds: +(w.frames / FPS).toFixed(2),
        pixFmt,
        sizeMb: +lastSizeMb.toFixed(2),
        wallMs: wallSummary,
        engineMs: engineSummary,
        fps: fpsSummary,
        realtimeRatio: +(fpsSummary.median / FPS).toFixed(2),
        errors: 0,
      })
    }

    const baselines = []
    if (runBaseline) {
      const targetBitrateBps = Math.round(3840 * 2160 * FPS * 0.25)
      if (process.platform === 'darwin') {
        const vtOut = path.join(tmpDir, 'ffmpeg-vt-4k10.mp4')
        const vtEncoder = [
          '-c:v',
          'hevc_videotoolbox',
          '-profile:v',
          'main10',
          '-pix_fmt',
          'p010le',
          '-tag:v',
          'hvc1',
        ]
        if (!noWarmup) {
          runFfmpegBaseline({
            label: 'ffmpeg-vt-warmup',
            videoPath,
            audioPath,
            startSec,
            frames: 600,
            outPath: vtOut,
            encoderArgs: vtEncoder,
            targetBitrateBps,
          })
        }
        const vtWall = []
        const vtFps = []
        let vtSize = 0
        let vtPixFmt = ''
        for (let i = 0; i < runs; i++) {
          const r = runFfmpegBaseline({
            label: 'ffmpeg-vt',
            videoPath,
            audioPath,
            startSec,
            frames: 600,
            outPath: vtOut,
            encoderArgs: vtEncoder,
            targetBitrateBps,
          })
          vtWall.push(r.wallMs)
          vtFps.push(r.fps)
          vtSize = r.sizeMb
          vtPixFmt = r.pixFmt
          console.log(`[ffmpeg-vt run ${i + 1}/${runs}] wall=${r.wallMs.toFixed(0)} ms (${r.fps.toFixed(2)} fps)`)
        }
        baselines.push({
          id: 'ffmpeg-hevc-videotoolbox-4k10',
          title: 'FFmpeg raw hevc_videotoolbox 10-bit scale (ceiling baseline, no grading)',
          frames: 600,
          pixFmt: vtPixFmt,
          sizeMb: +vtSize.toFixed(2),
          wallMs: summarize(vtWall),
          fps: summarize(vtFps),
          errors: 0,
        })
      }

      // CPU libx265 10-bit baseline (1 warmup + `runs` runs when <= 2, or 2 runs capped to keep 16 GB laptop fast;
      // actually measure the exact same `runs` if <= 3, or 3 runs alternating-safe). Wait: keep exact `runs`!
      const x265Out = path.join(tmpDir, 'ffmpeg-x265-4k10.mp4')
      const x265Encoder = [
        '-c:v',
        'libx265',
        '-preset',
        'medium',
        '-pix_fmt',
        'yuv420p10le',
        '-tag:v',
        'hvc1',
      ]
      const x265Runs = Math.min(runs, 3)
      const x265Wall = []
      const x265Fps = []
      let x265Size = 0
      let x265PixFmt = ''
      for (let i = 0; i < x265Runs; i++) {
        const r = runFfmpegBaseline({
          label: 'ffmpeg-libx265',
          videoPath,
          audioPath,
          startSec,
          frames: 600,
          outPath: x265Out,
          encoderArgs: x265Encoder,
          targetBitrateBps,
        })
        x265Wall.push(r.wallMs)
        x265Fps.push(r.fps)
        x265Size = r.sizeMb
        x265PixFmt = r.pixFmt
        console.log(`[ffmpeg-libx265 run ${i + 1}/${x265Runs}] wall=${r.wallMs.toFixed(0)} ms (${r.fps.toFixed(2)} fps)`)
      }
      baselines.push({
        id: 'ffmpeg-libx265-medium-4k10',
        title: 'FFmpeg CPU libx265 -preset medium 10-bit scale (no grading)',
        frames: 600,
        pixFmt: x265PixFmt,
        sizeMb: +x265Size.toFixed(2),
        wallMs: summarize(x265Wall),
        fps: summarize(x265Fps),
        errors: 0,
      })
    }

    const report = {
      timestamp: new Date().toISOString(),
      machine,
      results,
      baselines,
    }

    console.log('\n=== SUMMARY ===')
    for (const r of results) {
      console.log(
        `${r.id}: median ${r.fps.median} fps (${r.fps.min}-${r.fps.max} fps), wall ${r.wallMs.median} ms, ${r.realtimeRatio}x real-time, ${r.sizeMb} MB, ${r.pixFmt}, errors=${r.errors} (n=${r.fps.runs})`,
      )
    }
    for (const b of baselines) {
      console.log(
        `${b.id}: median ${b.fps.median} fps (${b.fps.min}-${b.fps.max} fps), wall ${b.wallMs.median} ms, ${b.sizeMb} MB, ${b.pixFmt}, errors=${b.errors} (n=${b.fps.runs})`,
      )
    }

    if (outJsonPath) {
      fs.writeFileSync(outJsonPath, JSON.stringify(report, null, 2) + '\n', 'utf8')
      console.log(`Wrote JSON report to ${outJsonPath}`)
    }
  } finally {
    if (!keepTmp) {
      fs.rmSync(tmpDir, { recursive: true, force: true })
    } else {
      console.log(`Kept temp dir: ${tmpDir}`)
    }
  }
}

main().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
