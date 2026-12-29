#!/usr/bin/env node
/**
 * Repeatable mixed-codec multi-clip 4K benchmark comparing `video-editor` against
 * FilmCraft CLI, EffectCraft CLI, and ungraded FFmpeg hardware ceilings (VideoToolbox on macOS,
 * NVENC on Windows, where ProRes has no hardware encoder and the row uses `prores_ks` on the CPU).
 *
 * Main workload: a 540-frame (9.01s @ 3840x2160 59.94 fps) timeline combining in ONE sequence:
 *   - 3 distinct video codecs back-to-back: HEVC Main 10 (10-bit), H.264 High (8-bit), Apple ProRes 422 HQ (10-bit)
 *   - 2 overlapping 30-frame cross-dissolve transitions (dual 4K decode windows)
 *   - Transparent 640x160 RGBA PNG badge overlay + white text title track
 *   - Color grading + vignette across the full timeline
 *   - Multi-track 48 kHz stereo audio mix (clip audio + WAV music bed)
 *
 * Measurement rigor (`benchmark-checklist`):
 *   - Runs inside a fresh OS child process via `/usr/bin/time -l` on macOS for identical wall/CPU/RSS accounting.
 *     On Windows `scripts/bench-wintime.py` runs it inside a job object instead: wall time, user+kernel CPU of
 *     the whole process tree, and the tree's peak committed memory (`PeakJobMemoryUsed`, not resident set).
 *   - Discards 1 warmup per contender, then interleaves contenders across N rounds (`A,B,C -> B,C,A -> ...`).
 *   - Starts each timed run only once the whole machine's CPU is idle (`scripts/bench-load.mjs`), and records the
 *     load it started on in the trial's `idle`.
 *   - Verifies EVERY output with `ffprobe` (codec, profile, pix_fmt, dimensions, frame count, audio) AND
 *     3-segment `ffmpeg -vf signalstats` checks across clip 1 (1.5s), clip 2 (4.5s), and clip 3 (7.5s).
 *   - Auto-generates synthetic mixed-codec 4K assets when `--media-dir` is omitted.
 *   - A contender without its binary (`--filmcraft=`, `--effectcraft=`) or encoder is listed under the
 *     workload's `notMeasured` with the reason, never silently dropped.
 *
 * Flags: --runs=N --warmup=N --workloads=a,b --media-dir=DIR --filmcraft=BIN --effectcraft=BIN
 *        --addon=PATH --ffmpeg=PATH (ffprobe is taken from the same folder) --keep-tmp
 *        --out-json=PATH | --out-json=auto (docs/bench-data/competitors-<machine id>.json)
 *        --machine-id=ID --machine-label=TEXT (override the detected ones)
 *        --max-idle-load=PCT (default 5) --idle-attempts=N (default 40): the idle gate before each timed run
 */
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import zlib from 'node:zlib'
import {
  FFMPEG,
  FFPROBE,
  FPS,
  FPS_DEN,
  FPS_NUM,
  HWDEC,
  NVENC_H264,
  NVENC_HEVC10,
  ROOT_DIR,
  argValue,
  cleanToolEnv,
  encoderWorks,
  hasFlag,
  loadAddonWithReexec,
  machineIdentity,
  measurementMetadata,
  parseIntArg,
  resolveAddonAndFfmpeg as resolveBaseAddonAndFfmpeg,
  runTimedCommand,
  summarize,
  tryExec,
} from './bench-common.mjs'
import { idleGateFromArgs, loadSnapshot, waitForIdle } from './bench-load.mjs'

const __filename = fileURLToPath(import.meta.url)
const MIXED_FRAMES = 540
const MIXED_DURATION_SEC = 9.009

const MEASUREMENT = measurementMetadata({
  darwinCpu: 'user+sys of the contender process and the children it waited for',
  darwinMemory: 'maximum resident set size (ru_maxrss)',
})

const resolveAddonAndFfmpeg = () =>
  resolveBaseAddonAndFfmpeg(
    'No editor_bridge.node found. Pass --addon=/path/to/editor_bridge.node or package standalone first.',
  )

async function runVeWorker() {
  const payloadPath = argValue('--ve-payload=')
  assert(payloadPath && fs.existsSync(payloadPath), 'Missing --ve-payload file')
  const payload = JSON.parse(fs.readFileSync(payloadPath, 'utf8'))
  const addon = loadAddonWithReexec(payload.addonPath, payload.ffmpegLibDir)

  const t0 = performance.now()
  const jobId = addon.startExport({
    projectJson: JSON.stringify(payload.project),
    mediaFiles: payload.project.media,
    outPath: payload.outPath,
    codec: payload.codec,
    audioCodec: payload.audioCodec,
    ...(payload.bitRate > 0 ? { bitRate: payload.bitRate } : {}),
    ...(payload.audioCodec === 'aac' ? { audioBitRate: 320_000 } : {}),
    overwrite: true,
  })
  let progress = addon.exportProgress(jobId)
  while (progress.status === 'running') {
    await new Promise((r) => setTimeout(r, 10))
    progress = addon.exportProgress(jobId)
  }
  const engineWallSec = (performance.now() - t0) / 1000
  if (progress.status !== 'done') {
    console.error(`video-editor export failed (${progress.status}): ${progress.error}`)
    process.exit(1)
  }
  if (process.platform !== 'darwin') {
    const ru = process.resourceUsage()
    console.log(
      JSON.stringify({
        engineWallSec,
        userCpuSec: ru.userCPUTime / 1e6,
        sysCpuSec: ru.systemCPUTime / 1e6,
        peakRssMb: ru.maxRSS / 1024,
      }),
    )
  }
}

function sampleYavgAt(filePath, sec) {
  const sig = execFileSync(
    FFMPEG,
    [
      '-v',
      'error',
      '-ss',
      sec.toFixed(3),
      '-i',
      filePath,
      '-frames:v',
      '1',
      '-vf',
      'signalstats,metadata=print:file=-',
      '-f',
      'null',
      '-',
    ],
    { encoding: 'utf8', env: cleanToolEnv() },
  )
  const m = sig.match(/YAVG=([\d.]+)/)
  assert(m, `Failed to read signalstats YAVG at ${sec}s on ${filePath}`)
  return Number(Number.parseFloat(m[1]).toFixed(2))
}

function probeOutput(filePath, expectedFrames, checkMixedSegments = true) {
  assert(fs.existsSync(filePath), `Missing output file: ${filePath}`)
  const env = cleanToolEnv()
  const raw = execFileSync(
    FFPROBE,
    ['-v', 'error', '-show_format', '-show_streams', '-of', 'json', filePath],
    { encoding: 'utf8', env },
  )
  const info = JSON.parse(raw)
  const video = (info.streams || []).find((s) => s.codec_type === 'video')
  const audio = (info.streams || []).find((s) => s.codec_type === 'audio')
  assert(video, `No video stream in ${filePath}`)
  assert(audio, `No audio stream in ${filePath}`)

  const width = video.width
  const height = video.height
  assert.equal(width, 3840, `Expected width 3840, got ${width}`)
  assert.equal(height, 2160, `Expected height 2160, got ${height}`)

  const [n, d] = String(video.r_frame_rate || '60000/1001').split('/').map(Number)
  const streamFps = n > 0 && d > 0 ? n / d : FPS
  const duration = Number.parseFloat(video.duration || info.format?.duration || '0')
  const nbFrames = video.nb_frames
    ? Number.parseInt(video.nb_frames, 10)
    : Math.round(duration * streamFps)
  assert(
    Math.abs(nbFrames - expectedFrames) <= 2,
    `Expected ~${expectedFrames} frames in ${path.basename(filePath)}, got ${nbFrames}`,
  )

  const sampleTimestamps = checkMixedSegments ? [1.5, 4.5, 7.5] : [Math.max(0.1, duration / 2)]
  const yavgs = sampleTimestamps.map((t) => sampleYavgAt(filePath, t))
  for (let i = 0; i < yavgs.length; i++) {
    assert(
      yavgs[i] >= 5,
      `Rendered frame appears black/blank (YAVG=${yavgs[i]} at ${sampleTimestamps[i]}s) in ${filePath}`,
    )
  }

  return {
    codec: video.codec_name,
    profile: video.profile || '',
    pixFmt: video.pix_fmt,
    width,
    height,
    nbFrames,
    duration,
    audioCodec: audio.codec_name,
    bitRateMbps: Number(((Number.parseInt(info.format?.bit_rate || '0', 10) || 0) / 1e6).toFixed(1)),
    sizeMb: Number((fs.statSync(filePath).size / (1024 * 1024)).toFixed(2)),
    yavgSegments: yavgs,
  }
}

function crc32(buf) {
  let c = 0xffffffff
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i]
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    }
  }
  return (c ^ 0xffffffff) >>> 0
}

function writeBadgePng(outPath) {
  const w = 640
  const h = 160
  const stride = 1 + w * 4
  const raw = Buffer.alloc(stride * h)
  for (let y = 0; y < h; y++) {
    const rowOff = y * stride
    raw[rowOff] = 0
    for (let x = 0; x < w; x++) {
      const pxOff = rowOff + 1 + x * 4
      const inBox = x >= 8 && x < w - 8 && y >= 8 && y < h - 8
      if (!inBox) continue
      if (x < 24) {
        raw[pxOff] = 20
        raw[pxOff + 1] = 220
        raw[pxOff + 2] = 180
        raw[pxOff + 3] = 235
      } else {
        raw[pxOff] = 15
        raw[pxOff + 1] = 23
        raw[pxOff + 2] = 42
        raw[pxOff + 3] = 200
      }
    }
  }
  const chunk = (tag, data) => {
    const len = Buffer.alloc(4)
    len.writeUInt32BE(data.length, 0)
    const t = Buffer.from(tag, 'ascii')
    const crc = Buffer.alloc(4)
    crc.writeUInt32BE(crc32(Buffer.concat([t, data])), 0)
    return Buffer.concat([len, t, data, crc])
  }
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(w, 0)
  ihdr.writeUInt32BE(h, 4)
  ihdr[8] = 8
  ihdr[9] = 6
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ])
  fs.writeFileSync(outPath, png)
}

// Hardware encoders at 80 Mbps where the machine has them (VideoToolbox, NVENC), so both machines
// decode sources of the same bitrate; the x264/x265 ultrafast fallback makes much lighter files.
function generateSyntheticMixedAssets(dir, nvenc) {
  const env = cleanToolEnv()
  fs.mkdirSync(dir, { recursive: true })
  const clip1 = path.join(dir, 'clip1-hevc10.mp4')
  const clip2 = path.join(dir, 'clip2-h264.mp4')
  const clip3 = path.join(dir, 'clip3-prores10.mov')
  const badge = path.join(dir, 'overlay-badge.png')
  const music = path.join(dir, 'music-bed.wav')

  const hevcArgs =
    process.platform === 'darwin'
      ? ['-c:v', 'hevc_videotoolbox', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '80M', '-tag:v', 'hvc1']
      : nvenc.hevc10
        ? [...NVENC_HEVC10, '-b:v', '80M', '-tag:v', 'hvc1']
        : ['-c:v', 'libx265', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p10le', '-tag:v', 'hvc1']
  const h264Args =
    process.platform === 'darwin'
      ? ['-c:v', 'h264_videotoolbox', '-pix_fmt', 'nv12', '-b:v', '80M']
      : nvenc.h264
        ? [...NVENC_H264, '-b:v', '80M']
        : ['-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p']
  const proresArgs =
    process.platform === 'darwin'
      ? ['-c:v', 'prores_videotoolbox', '-profile:v', 'hq']
      : ['-c:v', 'prores_ks', '-profile:v', '3', '-pix_fmt', 'yuv422p10le']

  console.log('Generating synthetic 5-asset mixed-codec 4K 59.94 fps test suite...')
  execFileSync(
    FFMPEG,
    [
      '-y', '-v', 'error',
      '-f', 'lavfi', '-i', 'testsrc2=size=3840x2160:rate=60000/1001:duration=4.5',
      '-f', 'lavfi', '-i', 'sine=frequency=261.63:sample_rate=48000:duration=4.5',
      '-ac', '2', ...hevcArgs, '-c:a', 'aac', '-b:a', '192k', clip1,
    ],
    { stdio: 'inherit', env },
  )
  execFileSync(
    FFMPEG,
    [
      '-y', '-v', 'error',
      '-f', 'lavfi', '-i', 'smptebars=size=3840x2160:rate=60000/1001:duration=4.5',
      '-f', 'lavfi', '-i', 'sine=frequency=329.63:sample_rate=48000:duration=4.5',
      '-ac', '2', ...h264Args, '-c:a', 'aac', '-b:a', '192k', clip2,
    ],
    { stdio: 'inherit', env },
  )
  execFileSync(
    FFMPEG,
    [
      '-y', '-v', 'error',
      '-f', 'lavfi', '-i', 'rgbtestsrc=size=3840x2160:rate=60000/1001:duration=4.5',
      '-f', 'lavfi', '-i', 'sine=frequency=392.00:sample_rate=48000:duration=4.5',
      '-ac', '2', ...proresArgs, '-c:a', 'pcm_s16le', clip3,
    ],
    { stdio: 'inherit', env },
  )
  writeBadgePng(badge)
  execFileSync(
    FFMPEG,
    [
      '-y', '-v', 'error',
      '-f', 'lavfi', '-i', 'sine=frequency=110:sample_rate=48000:duration=10.0',
      '-f', 'lavfi', '-i', 'sine=frequency=164.81:sample_rate=48000:duration=10.0',
      '-filter_complex', 'amix=inputs=2:normalize=0,volume=-14dB,pan=stereo|c0=c0|c1=c0',
      '-c:a', 'pcm_s16le', music,
    ],
    { stdio: 'inherit', env },
  )
  return { clip1, clip2, clip3, badge, music }
}

function resolveMixedAssets(mediaDir, tmpDir, nvenc) {
  if (!mediaDir) {
    return generateSyntheticMixedAssets(path.join(tmpDir, 'synthetic-mixed'), nvenc)
  }
  const dir = path.resolve(mediaDir)
  const assets = {
    clip1: path.join(dir, 'clip1-hevc10.mp4'),
    clip2: path.join(dir, 'clip2-h264.mp4'),
    clip3: path.join(dir, 'clip3-prores10.mov'),
    badge: path.join(dir, 'overlay-badge.png'),
    music: path.join(dir, 'music-bed.wav'),
  }
  for (const [k, p] of Object.entries(assets)) {
    assert(fs.existsSync(p), `Missing mixed asset '${k}' at ${p}`)
  }
  return assets
}

function probeClipMeta(filePath) {
  const v = JSON.parse(
    execFileSync(
      FFPROBE,
      ['-v', 'error', '-select_streams', 'v:0', '-show_entries', 'stream=width,height,nb_frames', '-of', 'json', filePath],
      { encoding: 'utf8', env: cleanToolEnv() },
    ),
  ).streams[0]
  return {
    width: v.width,
    height: v.height,
    nbFrames: Number.parseInt(v.nb_frames || '268', 10),
  }
}

function createVeMixedProject(assets) {
  const m1 = probeClipMeta(assets.clip1)
  const m2 = probeClipMeta(assets.clip2)
  const m3 = probeClipMeta(assets.clip3)

  return {
    schemaVersion: '2.1',
    id: 'mixed-timeline-4k',
    name: '4K 10-bit Mixed Codec Timeline',
    metadata: { width: 3840, height: 2160, fps: FPS, backgroundColor: '#000000' },
    media: {
      v1: assets.clip1,
      v2: assets.clip2,
      v3: assets.clip3,
      png: assets.badge,
      bgm: assets.music,
    },
    timeline: {
      masterBusDb: 0,
      tracks: [
        { id: 't-fx', name: 'V4', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-text', name: 'V3', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-ov', name: 'V2', kind: 'video', order: 2, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-vid', name: 'V1', kind: 'video', order: 3, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-aud', name: 'A2', kind: 'audio', order: 4, visible: true, muted: false, solo: false, volume: 0 },
      ],
      items: [
        {
          id: 'adj-grade',
          trackId: 't-fx',
          from: 0,
          durationInFrames: MIXED_FRAMES,
          type: 'adjustment',
          label: 'Color Grade',
          effects: [
            {
              id: 'fx-wheels',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-color-wheels',
                params: { exposure: 0.08, contrast: 1.12, saturation: 10 },
              },
            },
            {
              id: 'fx-vig',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-vignette',
                params: { amount: 0.22 },
              },
            },
          ],
        },
        {
          id: 'title-1',
          trackId: 't-text',
          from: 0,
          durationInFrames: MIXED_FRAMES,
          type: 'text',
          text: '4K 10-BIT MIXED',
          color: '#ffffff',
          fontFamily: 'Inter',
          fontSize: 44,
          fontWeight: 'bold',
          textAlign: 'center',
          verticalAlign: 'middle',
          transform: {
            x: -1380,
            y: 840,
            width: 600,
            height: 120,
            rotation: 0,
            opacity: 1,
          },
        },
        {
          id: 'badge-1',
          trackId: 't-ov',
          from: 0,
          durationInFrames: MIXED_FRAMES,
          type: 'image',
          mediaId: 'png',
          sourceWidth: 640,
          sourceHeight: 160,
          transform: {
            x: -1400,
            y: 840,
            width: 640,
            height: 160,
            rotation: 0,
            opacity: 1,
            aspectRatioLocked: true,
          },
        },
        {
          id: 'c1',
          trackId: 't-vid',
          from: 0,
          durationInFrames: 195,
          type: 'video',
          mediaId: 'v1',
          sourceWidth: m1.width,
          sourceHeight: m1.height,
          sourceFps: FPS,
          sourceStart: 0,
          sourceDuration: m1.nbFrames,
          embeddedAudioMuted: false,
          speed: 1,
          transform: {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            rotation: 0,
            opacity: 1,
            aspectRatioLocked: true,
          },
        },
        {
          id: 'c2',
          trackId: 't-vid',
          from: 165,
          durationInFrames: 210,
          type: 'video',
          mediaId: 'v2',
          sourceWidth: m2.width,
          sourceHeight: m2.height,
          sourceFps: FPS,
          sourceStart: 0,
          sourceDuration: m2.nbFrames,
          embeddedAudioMuted: false,
          speed: 1,
          transform: {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            rotation: 0,
            opacity: 1,
            aspectRatioLocked: true,
          },
        },
        {
          id: 'c3',
          trackId: 't-vid',
          from: 345,
          durationInFrames: 195,
          type: 'video',
          mediaId: 'v3',
          sourceWidth: m3.width,
          sourceHeight: m3.height,
          sourceFps: FPS,
          sourceStart: 0,
          sourceDuration: m3.nbFrames,
          embeddedAudioMuted: false,
          speed: 1,
          transform: {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            rotation: 0,
            opacity: 1,
            aspectRatioLocked: true,
          },
        },
        {
          id: 'a-bgm',
          trackId: 't-aud',
          from: 0,
          durationInFrames: MIXED_FRAMES,
          type: 'audio',
          mediaId: 'bgm',
          sourceStart: 0,
          sourceDuration: 600,
          volume: -10,
        },
      ],
      transitions: [
        {
          id: 'tr-1',
          type: 'crossfade',
          presentation: 'fade',
          leftClipId: 'c1',
          rightClipId: 'c2',
          trackId: 't-vid',
          durationInFrames: 30,
          timing: 'linear',
          alignment: 0.5,
        },
        {
          id: 'tr-2',
          type: 'crossfade',
          presentation: 'fade',
          leftClipId: 'c2',
          rightClipId: 'c3',
          trackId: 't-vid',
          durationInFrames: 30,
          timing: 'linear',
          alignment: 0.5,
        },
      ],
      keyframes: [],
      compositions: [],
    },
  }
}

function setupFilmcraftMixedProject(fcBin, assets, projectPath) {
  const env = cleanToolEnv()
  const baseName = path.basename(projectPath, '.fcproj')
  const jsonlCreate = [
    JSON.stringify({ id: 'file.newProject', params: { name: baseName, path: projectPath } }),
    JSON.stringify({
      id: 'file.import',
      params: { paths: [assets.clip1, assets.clip2, assets.clip3, assets.badge, assets.music] },
    }),
    JSON.stringify({
      id: 'file.newSequence',
      params: { name: 'mixed-seq', width: 3840, height: 2160, fps: FPS, sampleRate: 48000, video: 4, audio: 3 },
    }),
  ].join('\n')
  execFileSync(fcBin, ['--save-as', projectPath, 'run', '-'], { input: jsonlCreate, encoding: 'utf8', env })

  const projTree = JSON.parse(
    execFileSync(fcBin, ['--project', projectPath, 'inspect', 'project'], { encoding: 'utf8', env }),
  )
  const itemByName = new Map()
  for (const child of projTree.root?.children || []) {
    if (child?.name && child?.item != null) itemByName.set(child.name, child.item)
  }
  const id1 = itemByName.get(path.basename(assets.clip1))
  const id2 = itemByName.get(path.basename(assets.clip2))
  const id3 = itemByName.get(path.basename(assets.clip3))
  const idBadge = itemByName.get(path.basename(assets.badge))
  const idMusic = itemByName.get(path.basename(assets.music))
  assert(id1 && id2 && id3 && idBadge && idMusic, 'Missing imported items in FilmCraft project tree')

  const jsonlPlace = [
    JSON.stringify({ id: 'timeline.place', params: { item: id1, track: 'V1', audioTrack: 'A1', frame: 0, insert: false, sourceIn: { frame: 15 }, duration: { frame: 180 } } }),
    JSON.stringify({ id: 'timeline.place', params: { item: id2, track: 'V1', audioTrack: 'A1', frame: 180, insert: false, sourceIn: { frame: 15 }, duration: { frame: 180 } } }),
    JSON.stringify({ id: 'timeline.place', params: { item: id3, track: 'V1', audioTrack: 'A1', frame: 360, insert: false, sourceIn: { frame: 15 }, duration: { frame: 180 } } }),
    JSON.stringify({ id: 'timeline.place', params: { item: idBadge, track: 'V2', frame: 0, insert: false, video: true, audio: false, duration: { frame: MIXED_FRAMES } } }),
    JSON.stringify({ id: 'timeline.place', params: { item: idMusic, track: 'A2', frame: 0, insert: false, video: false, audio: true, duration: { frame: MIXED_FRAMES } } }),
    JSON.stringify({ id: 'graphics.newText', params: { text: '4K 10-BIT MIXED', position: [540, 1920], size: 44, seconds: MIXED_DURATION_SEC, track: 2, time: 0 } }),
  ].join('\n')
  execFileSync(fcBin, ['--project', projectPath, '--save', 'run', '-'], { input: jsonlPlace, encoding: 'utf8', env })

  const seq = JSON.parse(
    execFileSync(fcBin, ['--project', projectPath, 'inspect', 'sequence'], { encoding: 'utf8', env }),
  )
  const v1Clips = (seq.video?.[0]?.items || []).map((i) => i.clip)
  const badgeClip = seq.video?.[1]?.items?.[0]?.clip
  assert.equal(v1Clips.length, 3, `Expected 3 video clips on V1 in FilmCraft, got ${v1Clips.length}`)
  assert(badgeClip != null, 'Missing badge clip on V2 in FilmCraft')

  const jsonlFx = [
    JSON.stringify({ id: 'sequence.applyVideoTransition', params: { clip: v1Clips[0], effect: 'cross_dissolve', frames: 30, edge: 'out', align: 'center' } }),
    JSON.stringify({ id: 'sequence.applyVideoTransition', params: { clip: v1Clips[1], effect: 'cross_dissolve', frames: 30, edge: 'out', align: 'center' } }),
    JSON.stringify({ id: 'effects.setParam', params: { clip: badgeClip, effect: 'motion', param: 'position', value: [520, 1920] } }),
    JSON.stringify({ id: 'lumetri.applyPreset', params: { name: 'Teal Shadows, Warm Skin', clips: v1Clips } }),
    ...v1Clips.flatMap((cid) => [
      JSON.stringify({ id: 'lumetri.setSection', params: { clip: cid, section: 'vignette', on: true } }),
      JSON.stringify({ id: 'effects.setParam', params: { clip: cid, effect: 'lumetri', param: 'vignette_amount', value: -0.8 } }),
    ]),
  ].join('\n')
  execFileSync(fcBin, ['--project', projectPath, '--save', 'run', '-'], { input: jsonlFx, encoding: 'utf8', env })
}

function setupEffectcraftMixedProject(ecBin, assets, projectPath) {
  const env = cleanToolEnv()
  const c1 = path.basename(assets.clip1)
  const c2 = path.basename(assets.clip2)
  const c3 = path.basename(assets.clip3)
  const badge = path.basename(assets.badge)
  const music = path.basename(assets.music)

  execFileSync(
    ecBin,
    [
      '--empty',
      '--gpu',
      '--save-as',
      projectPath,
      'run',
      'file.import',
      JSON.stringify({ paths: [assets.clip1, assets.clip2, assets.clip3, assets.badge, assets.music] }),
      'comp.new',
      JSON.stringify({ name: 'mixed-comp', width: 3840, height: 2160, fps: FPS, duration: MIXED_DURATION_SEC }),
      'layer.addItem',
      JSON.stringify({ item: c1, time: 0, in: 0, out: 3.253 }),
      'layer.addItem',
      JSON.stringify({ item: c2, time: 2.753, in: 2.753, out: 6.256 }),
      'layer.addItem',
      JSON.stringify({ item: c3, time: 5.756, in: 5.756, out: MIXED_DURATION_SEC }),
      'layer.addItem',
      JSON.stringify({ item: badge, time: 0, duration: MIXED_DURATION_SEC, position: [520, 1920] }),
      'layer.newText',
      JSON.stringify({ text: '4K 10-BIT MIXED', position: [540, 1920], size: 44, fill: '#ffffff', applyFill: true }),
      'layer.addItem',
      JSON.stringify({ item: music, time: 0, in: 0, out: MIXED_DURATION_SEC }),
      'layer.newAdjustment',
      JSON.stringify({ name: 'Color Grade' }),
      'effect.apply',
      JSON.stringify({ effect: 'Lumetri Color', layers: [1] }),
    ],
    { encoding: 'utf8', env },
  )

  const edits = [
    ['effects/#1/basicCorrection/tone/exposure', '0.25'],
    ['effects/#1/basicCorrection/tone/contrast', '12'],
    ['effects/#1/basicCorrection/saturation', '110'],
    ['effects/#1/vignette/vignetteAmount', '-0.8'],
  ]
  for (const [propPath, val] of edits) {
    execFileSync(ecBin, ['--project', projectPath, '--save', 'set', 'mixed-comp', '1', propPath, val], {
      encoding: 'utf8',
      env,
    })
  }
  execFileSync(
    ecBin,
    [
      '--project',
      projectPath,
      '--save',
      'script',
      '--eval',
      'var c = app.project.activeItem; c.layer(6).opacity.setValueAtTime(2.753, 0); c.layer(6).opacity.setValueAtTime(3.253, 100); c.layer(5).opacity.setValueAtTime(5.756, 0); c.layer(5).opacity.setValueAtTime(6.256, 100);',
    ],
    { encoding: 'utf8', env },
  )
}

function readVersion(binPath) {
  try {
    return execFileSync(binPath, ['--version'], { encoding: 'utf8', env: cleanToolEnv() }).trim()
  } catch {
    return 'unknown'
  }
}

function printMarkdownSummary(report) {
  console.log('\n================ MIXED-CODEC TIMELINE BENCHMARK SUMMARY ================')
  console.log(`Host: ${report.machine.cpuModel} (${report.machine.cpus} cores, ${report.machine.ramGb} GB RAM, ${report.machine.platform} ${report.machine.release})`)
  console.log(`Load avg before: ${report.machine.loadAvgBefore.join(' ')} | after: ${report.machine.loadAvgAfter.join(' ')}`)
  const { id, label, gpu, gpuDriver, loadBefore, loadAfter } = report.machine
  const loadText = (l) =>
    `CPU ${l.cpuBusyPct}% busy${l.gpu ? `, GPU ${l.gpu.utilPct}% ${l.gpu.tempC} C ${l.gpu.pstate} ${l.gpu.smMhz} MHz, ${l.gpu.encoderSessions} NVENC sessions` : ''}`
  console.log(`Machine: ${id} (${label}), GPU ${gpu}${gpuDriver ? ` driver ${gpuDriver}` : ''}`)
  console.log(`Load before: ${loadText(loadBefore)} | after: ${loadText(loadAfter)}`)
  console.log(`Measured with ${report.measurement.wrapper}; peak memory = ${report.measurement.memory}`)
  console.log(`Runs per contender: ${report.config.runs} (after ${report.config.warmup} warmup, interleaved)`)
  for (const wl of report.workloads) {
    console.log(`\n### ${wl.title} (${wl.frames} frames @ 59.94 fps)`)
    const memHeader = process.platform === 'win32' ? 'Peak commit (tree)' : 'Peak RSS'
    console.log(`| Contender | Median Wall | Range (min-max) | Median FPS | Output Codec / Depth | ${memHeader} | Total CPU |`)
    console.log('|---|---:|---:|---:|---|---:|---:|')
    for (const c of wl.results) {
      const s = c.summary
      const wall = `${s.wallSec.median.toFixed(2)} s`
      const range = `${s.wallSec.min.toFixed(2)}-${s.wallSec.max.toFixed(2)} s`
      const fps = `${s.fps.median.toFixed(1)}`
      const codecInfo = `${c.verifiedOutput.codec}/${c.verifiedOutput.profile} (${c.verifiedOutput.pixFmt})`
      const rss = s.peakRssMb ? `${Math.round(s.peakRssMb.median)} MB` : 'n/a'
      const cpu = s.totalCpuSec ? `${s.totalCpuSec.median.toFixed(2)} s` : 'n/a'
      console.log(`| ${c.label} | ${wall} | ${range} | ${fps} | ${codecInfo} | ${rss} | ${cpu} |`)
    }
    for (const n of wl.notMeasured) {
      console.log(`| ${n.label} | not measured: ${n.reason} | | | | | |`)
    }
  }
}

async function main() {
  if (hasFlag('--ve-worker')) {
    await runVeWorker()
    return
  }

  const runs = parseIntArg('--runs=', 5)
  const warmup = parseIntArg('--warmup=', 1, true)
  const idleGate = idleGateFromArgs()
  const workloadFilterRaw = argValue('--workloads=') || 'all'
  const workloadFilter =
    workloadFilterRaw === 'all' ? null : new Set(workloadFilterRaw.split(',').map((s) => s.trim()))
  const fcBin = argValue('--filmcraft=') ? path.resolve(argValue('--filmcraft=')) : null
  const ecBin = argValue('--effectcraft=') ? path.resolve(argValue('--effectcraft=')) : null
  const mediaDir = argValue('--media-dir=')
  const machineId = machineIdentity()
  const outJsonArg = argValue('--out-json=')
  const outJsonPath =
    outJsonArg === 'auto'
      ? path.join(ROOT_DIR, 'docs/bench-data', `competitors-${machineId.id}.json`)
      : outJsonArg
        ? path.resolve(outJsonArg)
        : null
  const keepTmp = hasFlag('--keep-tmp')

  if (fcBin) assert(fs.existsSync(fcBin), `FilmCraft CLI not found: ${fcBin}`)
  if (ecBin) assert(fs.existsSync(ecBin), `EffectCraft CLI not found: ${ecBin}`)
  const noFc = fcBin ? null : 'pass --filmcraft=<path to filmcraft-cli>'
  const noEc = ecBin ? null : 'pass --effectcraft=<path to effectcraft-cli>'
  const nvenc =
    process.platform === 'win32'
      ? { hevc10: encoderWorks(NVENC_HEVC10), h264: encoderWorks(NVENC_H264) }
      : { hevc10: false, h264: false }

  const { addonPath, ffmpegLibDir } = resolveAddonAndFfmpeg()
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 've-bench-mixed-'))

  try {
    const assets = resolveMixedAssets(mediaDir, tmpDir, nvenc)
    const veProject = createVeMixedProject(assets)

    const fcProj = path.join(tmpDir, 'mixed-timeline.fcproj')
    const ecProj = path.join(tmpDir, 'mixed-timeline.ecproj')

    if (fcBin) {
      console.log('Preparing FilmCraft 5-asset mixed-codec sequence...')
      setupFilmcraftMixedProject(fcBin, assets, fcProj)
    }
    if (ecBin) {
      console.log('Preparing EffectCraft 5-asset mixed-codec composition...')
      setupEffectcraftMixedProject(ecBin, assets, ecProj)
    }

    const makeVeRunner = (codec, audioCodec, bitRate) => (outPath) => {
      const payloadPath = path.join(tmpDir, 've-payload.json')
      fs.writeFileSync(
        payloadPath,
        JSON.stringify({ addonPath, ffmpegLibDir, project: veProject, outPath, codec, audioCodec, bitRate }),
      )
      return runTimedCommand(process.execPath, [__filename, '--ve-worker', `--ve-payload=${payloadPath}`])
    }

    const allWorkloads = [
      {
        id: 'mixed-4k10-delivery',
        title: 'Mixed-Codec 4K 59.94 fps Timeline -> 10-bit Delivery (HEVC/H.264 60 Mbps + AAC)',
        frames: MIXED_FRAMES,
        checkMixedSegments: true,
        contenders: [
          {
            id: 'video-editor-hevc10',
            label: 'video-editor (HEVC Main 10)',
            ext: '.mp4',
            run: makeVeRunner('hevc_main10', 'aac', 60_000_000),
          },
          {
            id: 'filmcraft-hevc-auto',
            unavailable: noFc,
            label: 'FilmCraft (HEVC auto - drops to 8-bit)',
            ext: '.mp4',
            run: (outPath) =>
              runTimedCommand(fcBin, [
                '--project', fcProj, 'export', outPath,
                '--format', 'hevc', '--gpu-rendering', 'auto',
                '--settings', '{"hardwareEncoding":"auto","bitrateKbps":60000}',
              ]),
          },
          {
            id: 'filmcraft-h264-10bit',
            unavailable: noFc,
            label: 'FilmCraft (H.264 High 10 Master)',
            ext: '.mp4',
            run: (outPath) =>
              runTimedCommand(fcBin, [
                '--project', fcProj, 'export', outPath,
                '--preset', 'H.264 High 10 Master', '--gpu-rendering', 'auto',
              ]),
          },
        ],
      },
      {
        id: 'mixed-4k10-prores',
        title: 'Mixed-Codec 4K 59.94 fps Timeline -> 10-bit Apple ProRes 422 HQ (yuv422p10le + PCM)',
        frames: MIXED_FRAMES,
        checkMixedSegments: true,
        contenders: [
          {
            id: 'video-editor-prores-hq',
            unavailable:
              process.platform === 'darwin'
                ? null
                : 'video-editor exports ProRes only on macOS ("Apple ProRes hardware export is only available on macOS")',
            label: 'video-editor (ProRes 422 HQ)',
            ext: '.mov',
            run: makeVeRunner('prores_422_hq', 'pcm', 0),
          },
          {
            id: 'filmcraft-prores-hq',
            unavailable: noFc,
            label: 'FilmCraft (ProRes 422 HQ)',
            ext: '.mov',
            run: (outPath) =>
              runTimedCommand(fcBin, [
                '--project', fcProj, 'export', outPath,
                '--preset', 'Apple ProRes 422 HQ', '--gpu-rendering', 'auto',
              ]),
          },
          {
            id: 'effectcraft-prores-hq',
            unavailable: noEc,
            label: 'EffectCraft (ProRes 422 HQ SW)',
            ext: '.mov',
            run: (outPath) =>
              runTimedCommand(ecBin, [
                '--project', ecProj, '--gpu', 'render', '--out', outPath,
                '--format', 'prores', '--prores', 'hq', '--audio', 'on',
              ]),
          },
        ],
      },
      {
        id: 'mixed-4k8-h264',
        title: 'Mixed-Codec 4K 59.94 fps Timeline -> 8-bit H.264 (60 Mbps + AAC)',
        frames: MIXED_FRAMES,
        checkMixedSegments: true,
        contenders: [
          {
            id: 'video-editor-h264',
            label: 'video-editor (H.264)',
            ext: '.mp4',
            run: makeVeRunner('h264', 'aac', 60_000_000),
          },
          {
            id: 'filmcraft-h264-hw',
            unavailable: noFc,
            label: 'FilmCraft (H.264 HW)',
            ext: '.mp4',
            run: (outPath) =>
              runTimedCommand(fcBin, [
                '--project', fcProj, 'export', outPath,
                '--preset', 'High Quality 2160p 4K', '--gpu-rendering', 'auto',
                '--settings', '{"hardwareEncoding":"auto"}',
              ]),
          },
          {
            id: 'effectcraft-h264',
            unavailable: noEc,
            label: 'EffectCraft (H.264 SW)',
            ext: '.mp4',
            run: (outPath) =>
              runTimedCommand(ecBin, [
                '--project', ecProj, '--gpu', 'render', '--out', outPath,
                '--format', 'h264', '--bitrate', '60000', '--audio', 'on',
              ]),
          },
        ],
      },
      ...(process.platform === 'darwin'
        ? [
            {
              id: 'ceiling-hw-reference',
              title: 'Ungraded Hardware Ceiling Reference (FFmpeg, VideoToolbox decode and encode, clip1 HEVC 10-bit)',
              frames: 240,
              checkMixedSegments: false,
              contenders: [
                {
                  id: 'ffmpeg-vt-hevc10',
                  label: 'FFmpeg VideoToolbox HEVC 10-bit (ungraded ceiling)',
                  ext: '.mp4',
                  run: (outPath) =>
                    runTimedCommand(FFMPEG, [
                      '-y', '-v', 'error', ...HWDEC, '-i', assets.clip1, '-frames:v', '240',
                      '-c:v', 'hevc_videotoolbox', '-profile:v', 'main10', '-pix_fmt', 'p010le',
                      '-b:v', '60M', '-tag:v', 'hvc1', '-c:a', 'aac', '-b:a', '320k', outPath,
                    ]),
                },
                {
                  id: 'ffmpeg-vt-prores-hq',
                  label: 'FFmpeg VideoToolbox ProRes HQ (ungraded ceiling)',
                  ext: '.mov',
                  run: (outPath) =>
                    runTimedCommand(FFMPEG, [
                      '-y', '-v', 'error', ...HWDEC, '-i', assets.clip1, '-frames:v', '240',
                      '-c:v', 'prores_videotoolbox', '-profile:v', 'hq', '-c:a', 'pcm_s16le', outPath,
                    ]),
                },
                {
                  id: 'ffmpeg-vt-h264',
                  label: 'FFmpeg VideoToolbox H.264 (ungraded ceiling)',
                  ext: '.mp4',
                  run: (outPath) =>
                    runTimedCommand(FFMPEG, [
                      '-y', '-v', 'error', ...HWDEC, '-i', assets.clip1, '-frames:v', '240',
                      '-c:v', 'h264_videotoolbox', '-b:v', '60M', '-c:a', 'aac', '-b:a', '320k', outPath,
                    ]),
                },
              ],
            },
          ]
        : process.platform === 'win32'
          ? [
              {
                id: 'ceiling-hw-reference',
                title: 'Ungraded Hardware Ceiling Reference (FFmpeg, D3D11VA decode and NVENC encode, clip1 HEVC 10-bit; ProRes encoded on the CPU)',
                frames: 240,
                checkMixedSegments: false,
                contenders: [
                  {
                    id: 'ffmpeg-nvenc-hevc10',
                    unavailable: nvenc.hevc10 ? null : `hevc_nvenc Main 10 does not run with the FFmpeg in versions.ffmpeg`,
                    label: 'FFmpeg NVENC HEVC 10-bit, preset p4 (ungraded ceiling)',
                    ext: '.mp4',
                    run: (outPath) =>
                      runTimedCommand(FFMPEG, [
                        '-y', '-v', 'error', ...HWDEC, '-i', assets.clip1, '-frames:v', '240',
                        ...NVENC_HEVC10, '-b:v', '60M', '-tag:v', 'hvc1', '-c:a', 'aac', '-b:a', '320k', outPath,
                      ]),
                  },
                  {
                    id: 'ffmpeg-prores-ks-hq',
                    label: 'FFmpeg prores_ks HQ on the CPU (no hardware ProRes encoder on Windows; ungraded)',
                    ext: '.mov',
                    run: (outPath) =>
                      runTimedCommand(FFMPEG, [
                        '-y', '-v', 'error', ...HWDEC, '-i', assets.clip1, '-frames:v', '240',
                        '-c:v', 'prores_ks', '-profile:v', '3', '-pix_fmt', 'yuv422p10le', '-c:a', 'pcm_s16le', outPath,
                      ]),
                  },
                  {
                    id: 'ffmpeg-nvenc-h264',
                    unavailable: nvenc.h264 ? null : `h264_nvenc does not run with the FFmpeg in versions.ffmpeg`,
                    label: 'FFmpeg NVENC H.264 8-bit, preset p4 (ungraded ceiling)',
                    ext: '.mp4',
                    run: (outPath) =>
                      runTimedCommand(FFMPEG, [
                        '-y', '-v', 'error', ...HWDEC, '-i', assets.clip1, '-frames:v', '240',
                        ...NVENC_H264, '-b:v', '60M', '-c:a', 'aac', '-b:a', '320k', outPath,
                      ]),
                  },
                ],
              },
            ]
          : []),
    ]
      .filter((wl) => !workloadFilter || workloadFilter.has(wl.id))
      .map((wl) => ({
        ...wl,
        contenders: wl.contenders.filter((c) => !c.unavailable),
        notMeasured: wl.contenders
          .filter((c) => c.unavailable)
          .map((c) => ({ id: c.id, label: c.label, reason: c.unavailable })),
      }))

    const loadAvgBefore = os.loadavg().map((v) => Number(v.toFixed(2)))
    const loadBefore = await loadSnapshot()
    const workloadReports = []

    for (const wl of allWorkloads) {
      console.log(`\n=== ${wl.title} ===`)
      const perContender = new Map(wl.contenders.map((c) => [c.id, []]))
      const verifiedRef = new Map()

      for (let w = 0; w < warmup; w++) {
        for (const c of wl.contenders) {
          const outPath = path.join(tmpDir, `warmup-${wl.id}-${c.id}${c.ext}`)
          const timing = c.run(outPath)
          const probed = probeOutput(outPath, wl.frames, wl.checkMixedSegments)
          fs.rmSync(outPath, { force: true })
          console.log(
            `[${wl.id}] warmup ${w + 1}/${warmup} ${c.id}: ${timing.wallSec.toFixed(2)}s (${(probed.nbFrames / timing.wallSec).toFixed(1)} fps, ${probed.pixFmt}, Y=${probed.yavgSegments.join('/')})`,
          )
        }
      }

      for (let r = 0; r < runs; r++) {
        const offset = r % wl.contenders.length
        const order = [...wl.contenders.slice(offset), ...wl.contenders.slice(0, offset)]
        for (const c of order) {
          const outPath = path.join(tmpDir, `run${r}-${wl.id}-${c.id}${c.ext}`)
          const idle = await waitForIdle(idleGate, `${wl.id} round ${r + 1}/${runs} ${c.id}`)
          const timing = c.run(outPath)
          const probed = probeOutput(outPath, wl.frames, wl.checkMixedSegments)
          fs.rmSync(outPath, { force: true })

          const totalCpuSec =
            timing.userCpuSec != null && timing.sysCpuSec != null
              ? timing.userCpuSec + timing.sysCpuSec
              : null
          const trial = {
            round: r + 1,
            wallSec: Number(timing.wallSec.toFixed(3)),
            fps: Number((probed.nbFrames / timing.wallSec).toFixed(2)),
            userCpuSec: timing.userCpuSec != null ? Number(timing.userCpuSec.toFixed(2)) : null,
            sysCpuSec: timing.sysCpuSec != null ? Number(timing.sysCpuSec.toFixed(2)) : null,
            totalCpuSec: totalCpuSec != null ? Number(totalCpuSec.toFixed(2)) : null,
            peakRssMb: timing.peakRssMb != null ? Number(timing.peakRssMb.toFixed(1)) : null,
            ...(process.platform === 'win32'
              ? {
                  rootPeakWorkingSetMb: timing.rootPeakWorkingSetMb,
                  processes: timing.processes,
                  lingeringProcesses: timing.lingeringProcesses,
                  gpu: timing.gpu,
                }
              : {}),
            idle,
            probed,
          }
          perContender.get(c.id).push(trial)
          verifiedRef.set(c.id, probed)

          const rssText = trial.peakRssMb != null ? `${Math.round(trial.peakRssMb)} MB` : 'n/a'
          const g = trial.gpu
          const treeText =
            process.platform === 'win32'
              ? `, cpu ${trial.totalCpuSec}s, ${trial.processes} proc, ws ${Math.round(trial.rootPeakWorkingSetMb)} MB${g ? `, gpu sm ${g.smPct?.max}% enc ${g.encPct?.max}% dec ${g.decPct?.max}%` : ''}`
              : ''
          console.log(
            `[${wl.id}] round ${r + 1}/${runs} ${c.id}: ${trial.wallSec.toFixed(2)}s (${trial.fps.toFixed(1)} fps, ${rssText}${treeText}, ${probed.codec}/${probed.pixFmt}, Y=${probed.yavgSegments.join('/')}, started at CPU ${idle.cpuBusyPct}%)`,
          )
        }
      }

      const results = wl.contenders.map((c) => {
        const trials = perContender.get(c.id)
        return {
          id: c.id,
          label: c.label,
          trials,
          verifiedOutput: verifiedRef.get(c.id),
          summary: {
            wallSec: summarize(trials.map((t) => t.wallSec)),
            fps: summarize(trials.map((t) => t.fps)),
            peakRssMb: summarize(trials.map((t) => t.peakRssMb)),
            totalCpuSec: summarize(trials.map((t) => t.totalCpuSec)),
            ...(process.platform === 'win32'
              ? { rootPeakWorkingSetMb: summarize(trials.map((t) => t.rootPeakWorkingSetMb)) }
              : {}),
          },
        }
      })
      workloadReports.push({ id: wl.id, title: wl.title, frames: wl.frames, results, notMeasured: wl.notMeasured })
    }

    const report = {
      generatedAt: new Date().toISOString(),
      machine: {
        platform: process.platform,
        arch: process.arch,
        release: os.release(),
        cpuModel: os.cpus()[0]?.model || 'unknown',
        cpus: os.cpus().length,
        ramGb: Math.round(os.totalmem() / (1024 * 1024 * 1024)),
        loadAvgBefore,
        loadAvgAfter: os.loadavg().map((v) => Number(v.toFixed(2))),
        ...machineId,
        loadBefore,
        loadAfter: await loadSnapshot(),
      },
      measurement: MEASUREMENT,
      versions: {
        node: process.version,
        filmcraft: fcBin ? readVersion(fcBin) : null,
        effectcraft: ecBin ? readVersion(ecBin) : null,
        ffmpeg: tryExec(FFMPEG, ['-hide_banner', '-version']).split(/\r?\n/)[0] || null,
      },
      // No path of this machine goes into a report: the addon by file name, the media by kind.
      config: { runs, warmup, addon: path.basename(addonPath), media: mediaDir ? 'own footage' : 'synthetic' },
      idleGate,
      workloads: workloadReports,
    }

    printMarkdownSummary(report)
    if (outJsonPath) {
      fs.mkdirSync(path.dirname(outJsonPath), { recursive: true })
      fs.writeFileSync(outJsonPath, JSON.stringify(report, null, 2) + '\n')
      console.log(`\nSaved JSON report to ${outJsonPath}`)
    }
  } finally {
    if (!keepTmp) {
      fs.rmSync(tmpDir, { recursive: true, force: true })
    }
  }
}

await main()
