#!/usr/bin/env node
/**
 * Render real GPU FX comparison clips using `video-editor`'s native Rust/wgpu addon:
 *   1. Slow-Mo comparison (Original 1x | Standard 0.15x | Optical Flow 0.15x)
 *   2. Vector Motion Blur / RSMB comparison (Original | 180-deg Vector Motion Blur)
 *
 * Options:
 *   --source=<path>      Input clip (defaults to docs/media/demo-highlight.mp4)
 *   --start=<frame>      0-based start frame (default 375 for demo-highlight.mp4)
 *   --only=<mode>        Optional: `slowmo` or `rsmb` (renders both when omitted)
 *   --rsmb-speed=<n>     Playback speed multiplier for RSMB clip (default 1)
 *   --rsmb-fps=<n>       Timeline/output fps for RSMB clip (default 24 for cinema shutter blur)
 *   --rsmb-ramp          Use a 1x -> 2.6x -> 1x FPV speed ramp across the RSMB clip
 *   --grade              Apply GPU color wheels grade layer (useful on log/flat footage)
 *   --web-dir=<path>     Destination for clean web MP4s + posters
 *   --inspect-dir=<path> Save mid-clip PNG frames for visual verification
 */
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __filename = fileURLToPath(import.meta.url)
const ROOT_DIR = path.resolve(path.dirname(__filename), '..')
const DOCS_MEDIA_DIR = path.join(ROOT_DIR, 'docs/media')
const DEFAULT_SOURCE = path.join(DOCS_MEDIA_DIR, 'demo-highlight.mp4')

if (process.platform === 'darwin' && !process.env.DYLD_LIBRARY_PATH) {
  const vendorLibDir = path.join(ROOT_DIR, 'vendor/ffmpeg/macos-arm64/lib')
  if (fs.existsSync(vendorLibDir)) {
    const res = spawnSync(process.execPath, process.argv.slice(1), {
      stdio: 'inherit',
      env: { ...process.env, DYLD_LIBRARY_PATH: vendorLibDir },
    })
    process.exit(res.status ?? 1)
  }
}

function argValue(prefix) {
  const hit = process.argv.find((a) => a.startsWith(prefix))
  return hit ? hit.slice(prefix.length) : null
}

function hasFlag(flag) {
  return process.argv.includes(flag)
}

function cleanToolEnv() {
  if (process.platform !== 'darwin' || !process.env.DYLD_LIBRARY_PATH) {
    return process.env
  }
  const env = { ...process.env }
  delete env.DYLD_LIBRARY_PATH
  return env
}

function resolveFfmpegBin() {
  return process.env.FFMPEG_BIN || 'ffmpeg'
}

function resolveFfprobeBin() {
  return process.env.FFPROBE_BIN || 'ffprobe'
}

function resolveImg2WebpBin() {
  return process.env.IMG2WEBP_BIN || 'img2webp'
}

function probeVideo(filePath) {
  const raw = execFileSync(
    resolveFfprobeBin(),
    [
      '-v',
      'error',
      '-select_streams',
      'v:0',
      '-show_entries',
      'stream=width,height,r_frame_rate,nb_frames,duration',
      '-of',
      'json',
      filePath,
    ],
    { encoding: 'utf8', env: cleanToolEnv() },
  )
  const stream = JSON.parse(raw).streams?.[0]
  assert(stream, `No video stream found in ${filePath}`)
  const [num, den] = String(stream.r_frame_rate || '60000/1001')
    .split('/')
    .map((v) => Number.parseFloat(v))
  const fps = num > 0 && den > 0 ? num / den : 60000 / 1001
  const nbFrames = stream.nb_frames
    ? Number.parseInt(stream.nb_frames, 10)
    : Math.round(Number.parseFloat(stream.duration || '10') * fps)
  return {
    width: stream.width,
    height: stream.height,
    fps,
    nbFrames,
  }
}

function resolveAddonPath() {
  const explicit = argValue('--addon=')
  if (explicit) {
    assert(fs.existsSync(explicit), `Addon not found at --addon=${explicit}`)
    return path.resolve(explicit)
  }
  const candidates = [
    path.join(ROOT_DIR, 'target/release/editor_bridge.node'),
    path.join(ROOT_DIR, 'target/release/libeditor_addon.dylib'),
    path.join(ROOT_DIR, 'desktop/apps/standalone/dist/editor_bridge.node'),
  ]
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate
  }
  throw new Error('No native N-API addon found. Build standalone desktop or target/release first.')
}

function resolveWebMediaDir() {
  const explicit = argValue('--web-dir=')
  if (explicit) return path.resolve(explicit)
  const sibling = path.resolve(ROOT_DIR, '../droneclean/cloud/apps/web/public/media')
  return fs.existsSync(sibling) ? sibling : null
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

async function exportNativeProject(addon, project, outPath, expectedFrames) {
  const jobId = addon.startExport({
    projectJson: JSON.stringify(project),
    mediaFiles: project.media,
    outPath,
    codec: 'prores_422_hq',
    audioCodec: 'none',
    bitsPerPixel: 0.3,
    overwrite: true,
  })
  let progress = addon.exportProgress(jobId)
  while (progress.status === 'running') {
    await sleep(20)
    progress = addon.exportProgress(jobId)
  }
  if (progress.status !== 'done') {
    throw new Error(`Export ${project.id} failed (${progress.status}): ${progress.error}`)
  }
  assert.equal(
    progress.summary?.frames,
    expectedFrames,
    `${project.id}: expected ${expectedFrames} frames, got ${progress.summary?.frames}`,
  )
}

function makeBaseProject(id, sourcePath, meta, outputFps, durationInFrames, items, applyGrade) {
  const tracks = []
  const allItems = []
  if (applyGrade) {
    tracks.push({ id: 't-fx', name: 'V2', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0 })
    allItems.push({
      id: 'adj-grade',
      trackId: 't-fx',
      from: 0,
      durationInFrames,
      type: 'adjustment',
      label: 'Grade',
      effects: [
        {
          id: 'fx-wheels',
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: 'gpu-color-wheels',
            params: { exposure: 0.05, contrast: 1.18, saturation: 28 },
          },
        },
        {
          id: 'fx-vig',
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: 'gpu-vignette',
            params: { amount: 0.14 },
          },
        },
      ],
    })
  }
  tracks.push({
    id: 't-video',
    name: 'V1',
    kind: 'video',
    order: tracks.length,
    visible: true,
    muted: false,
    solo: false,
    volume: 0,
  })
  allItems.push(...items)

  return {
    schemaVersion: 15,
    id,
    name: id,
    metadata: {
      width: meta.width,
      height: meta.height,
      fps: outputFps,
      backgroundColor: '#0b0e14',
    },
    media: { v0: sourcePath },
    timeline: {
      masterBusDb: 0,
      tracks,
      items: allItems,
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
}

function makeVideoClip(meta, { id, from, durationInFrames, sourceStart, speed = 1, speedCurve = null, motionBlur = null }) {
  return {
    id,
    trackId: 't-video',
    from,
    durationInFrames,
    type: 'video',
    mediaId: 'v0',
    sourceWidth: meta.width,
    sourceHeight: meta.height,
    sourceFps: meta.fps,
    sourceStart,
    sourceDuration: meta.nbFrames,
    embeddedAudioMuted: true,
    speed,
    ...(speedCurve ? { speedCurve } : {}),
    ...(motionBlur ? { motionBlur } : {}),
    transform: {
      x: 0,
      y: 0,
      width: meta.width,
      height: meta.height,
      rotation: 0,
      opacity: 1,
      aspectRatioLocked: true,
    },
  }
}

function buildPillOverlayPng(outPng, width, height, badges) {
  const py = `
import json, sys
from PIL import Image, ImageDraw, ImageFont

W, H = int(sys.argv[1]), int(sys.argv[2])
badges = json.loads(sys.argv[3])
out_path = sys.argv[4]

img = Image.new("RGBA", (W, H), (0, 0, 0, 0))
draw = ImageDraw.Draw(img)

font = None
font_size = max(12, round(H * 0.052))
for candidate in [
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/HelveticaNeue.ttc",
    "/System/Library/Fonts/Helvetica.ttc",
    "C:/Windows/Fonts/segoeui.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
]:
    try:
        font = ImageFont.truetype(candidate, font_size)
        break
    except Exception:
        pass
if font is None:
    font = ImageFont.load_default()

pad_x = max(10, round(font_size * 0.72))
pad_y = max(5, round(font_size * 0.38))
inset_x = max(10, round(W * 0.012))
inset_y = max(10, round(H * 0.042))

for b in badges:
    text = b["text"]
    x0 = int(b["x"] + inset_x)
    y0 = inset_y
    bbox = draw.textbbox((0, 0), text, font=font)
    tw = bbox[2] - bbox[0]
    th = bbox[3] - bbox[1]
    rw = tw + pad_x * 2
    rh = th + pad_y * 2
    radius = rh // 2
    fill = (214, 134, 18, 224) if b.get("accent") else (10, 13, 20, 195)
    stroke = (255, 255, 255, 55)
    draw.rounded_rectangle([x0, y0, x0 + rw, y0 + rh], radius=radius, fill=fill, outline=stroke, width=1)
    draw.text((x0 + pad_x - bbox[0], y0 + pad_y - bbox[1]), text, font=font, fill=(255, 255, 255, 255))

img.save(out_path, "PNG")
`
  const scriptPath = path.join(path.dirname(outPng), 'draw_pills.py')
  fs.writeFileSync(scriptPath, py, 'utf8')
  execFileSync('python3', [scriptPath, String(width), String(height), JSON.stringify(badges), outPng], {
    stdio: 'pipe',
  })
}

function stitchSideBySide({
  inputs,
  outMp4,
  outPoster,
  outWebp,
  panelW,
  panelH,
  mp4W,
  mp4H,
  webpW,
  webpH,
  badges,
  posterSec = 0.5,
  tmpDir,
}) {
  const ffmpeg = resolveFfmpegBin()
  const img2webp = resolveImg2WebpBin()
  const env = cleanToolEnv()
  const dividerW = 4

  const n = inputs.length
  const totalMp4W = n * panelW + (n - 1) * dividerW
  assert.equal(totalMp4W, mp4W)

  const inputArgs = inputs.flatMap((p) => ['-i', p])
  const filters = []
  const stackInputs = []

  for (let i = 0; i < n; i += 1) {
    const padRight = i < n - 1 ? `pad=${panelW + dividerW}:${panelH}:0:0:#0b0e14,` : ''
    filters.push(
      `[${i}:v]scale=${panelW}:${panelH}:force_original_aspect_ratio=increase,crop=${panelW}:${panelH},${padRight}setsar=1[v${i}]`,
    )
    stackInputs.push(`[v${i}]`)
  }
  filters.push(`${stackInputs.join('')}hstack=inputs=${n}[stacked]`)

  execFileSync(
    ffmpeg,
    [
      '-y',
      '-v',
      'error',
      ...inputArgs,
      '-filter_complex',
      `${filters.join(';')};[stacked]format=yuv420p[outv]`,
      '-map',
      '[outv]',
      '-shortest',
      '-c:v',
      'libx264',
      '-preset',
      'slow',
      '-crf',
      '20',
      '-profile:v',
      'high',
      '-movflags',
      '+faststart',
      '-an',
      outMp4,
    ],
    { stdio: 'pipe', env },
  )

  execFileSync(
    ffmpeg,
    ['-y', '-v', 'error', '-ss', String(posterSec), '-i', outMp4, '-frames:v', '1', '-q:v', '2', outPoster],
    { stdio: 'pipe', env },
  )

  const overlayPng = path.join(tmpDir, `${path.basename(outWebp, '.webp')}-overlay.png`)
  buildPillOverlayPng(overlayPng, webpW, webpH, badges)

  const framesDir = path.join(tmpDir, `${path.basename(outWebp, '.webp')}-frames`)
  fs.rmSync(framesDir, { recursive: true, force: true })
  fs.mkdirSync(framesDir, { recursive: true })

  execFileSync(
    ffmpeg,
    [
      '-y',
      '-v',
      'error',
      '-i',
      outMp4,
      '-i',
      overlayPng,
      '-filter_complex',
      `[0:v]fps=24,scale=${webpW}:${webpH}:flags=lanczos[base];[base][1:v]overlay=0:0:format=auto[outv]`,
      '-map',
      '[outv]',
      path.join(framesDir, 'frame_%04d.png'),
    ],
    { stdio: 'pipe', env },
  )

  const pngFiles = fs
    .readdirSync(framesDir)
    .filter((f) => f.endsWith('.png'))
    .sort()
    .map((f) => path.join(framesDir, f))

  for (const quality of [74, 62, 50]) {
    execFileSync(
      img2webp,
      ['-loop', '0', '-lossy', '-q', String(quality), '-m', '1', '-d', '42', ...pngFiles, '-o', outWebp],
      { stdio: 'pipe' },
    )
    const sizeMb = fs.statSync(outWebp).size / (1024 * 1024)
    if (sizeMb <= 2.3 || quality === 50) {
      break
    }
  }
}

async function main() {
  const sourcePath = path.resolve(argValue('--source=') || DEFAULT_SOURCE)
  assert(fs.existsSync(sourcePath), `Missing source clip: ${sourcePath}`)
  const startArg = argValue('--start=')
  const startFrame = startArg ? Number.parseInt(startArg, 10) : 375
  const onlyMode = argValue('--only=')
  const doSlowmo = !onlyMode || onlyMode === 'slowmo'
  const doRsmb = !onlyMode || onlyMode === 'rsmb'
  const rsmbSpeedArg = argValue('--rsmb-speed=')
  const rsmbSpeed = rsmbSpeedArg ? Number.parseFloat(rsmbSpeedArg) : 1
  const rsmbFpsArg = argValue('--rsmb-fps=')
  const rsmbFps = rsmbFpsArg ? Number.parseFloat(rsmbFpsArg) : 24
  const rsmbRamp = hasFlag('--rsmb-ramp')
  const applyGrade = hasFlag('--grade')

  const meta = probeVideo(sourcePath)
  const addonPath = resolveAddonPath()
  const webMediaDir = resolveWebMediaDir()
  const inspectDir = argValue('--inspect-dir=')
  const mod = { exports: {} }
  process.dlopen(mod, addonPath)
  const addon = mod.exports

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'fx-demos-'))
  try {
    const outputs = []
    const slowOutDir = webMediaDir || tmpDir
    const slowMp4 = path.join(slowOutDir, 'compare-slowmo.mp4')
    const slowPoster = path.join(slowOutDir, 'compare-slowmo-poster.jpg')
    const slowWebp = path.join(DOCS_MEDIA_DIR, 'compare-slowmo.webp')

    if (doSlowmo) {
      // 1. Slow-Mo comparison: 240 frames (4.0 s @ source fps) over a crisp high-motion slice
      const slowSliceFrames = 36
      const slowTotalFrames = 240

      const loopClips = []
      for (let from = 0; from < slowTotalFrames; from += slowSliceFrames) {
        const dur = Math.min(slowSliceFrames, slowTotalFrames - from)
        loopClips.push(
          makeVideoClip(meta, { id: `orig-${from}`, from, durationInFrames: dur, sourceStart: startFrame, speed: 1 }),
        )
      }
      const slowOrigMov = path.join(tmpDir, 'slow-orig.mov')
      const slowStdMov = path.join(tmpDir, 'slow-std.mov')
      const slowFlowMov = path.join(tmpDir, 'slow-flow.mov')

      console.log('Rendering Slow-Mo 1/3: Original (1x)...')
      await exportNativeProject(
        addon,
        makeBaseProject('slow-orig', sourcePath, meta, meta.fps, slowTotalFrames, loopClips, applyGrade),
        slowOrigMov,
        slowTotalFrames,
      )

      console.log('Rendering Slow-Mo 2/3: Standard Slow-Mo (0.15x)...')
      await exportNativeProject(
        addon,
        makeBaseProject(
          'slow-std',
          sourcePath,
          meta,
          meta.fps,
          slowTotalFrames,
          [makeVideoClip(meta, { id: 'clip-std', from: 0, durationInFrames: slowTotalFrames, sourceStart: startFrame, speed: 0.15 })],
          applyGrade,
        ),
        slowStdMov,
        slowTotalFrames,
      )

      console.log('Rendering Slow-Mo 3/3: GPU Optical Flow (0.15x)...')
      await exportNativeProject(
        addon,
        makeBaseProject(
          'slow-flow',
          sourcePath,
          meta,
          meta.fps,
          slowTotalFrames,
          [
            makeVideoClip(meta, {
              id: 'clip-flow',
              from: 0,
              durationInFrames: slowTotalFrames,
              sourceStart: startFrame,
              speed: 0.15,
              motionBlur: { shutterDegrees: 0, smoothSlowMotion: 'optical-flow', flowDetail: 'high', flowEdges: 'nearest' },
            }),
          ],
          applyGrade,
        ),
        slowFlowMov,
        slowTotalFrames,
      )

      console.log('Stitching Slow-Mo MP4 & WebP...')
      stitchSideBySide({
        inputs: [slowOrigMov, slowStdMov, slowFlowMov],
        outMp4: slowMp4,
        outPoster: slowPoster,
        outWebp: slowWebp,
        panelW: 480,
        panelH: 360,
        mp4W: 1448,
        mp4H: 360,
        webpW: 968,
        webpH: 240,
        badges: [
          { x: 0, text: 'Original (1x)' },
          { x: 324, text: 'Standard Slow-Mo (0.15x)' },
          { x: 648, text: 'Optical Flow (0.15x)', accent: true },
        ],
        posterSec: 0.5,
        tmpDir,
      })
      outputs.push(slowWebp, ...(webMediaDir ? [slowMp4, slowPoster] : []))
    }

    const rsmbOutDir = webMediaDir || tmpDir
    const rsmbMp4 = path.join(rsmbOutDir, 'compare-rsmb.mp4')
    const rsmbPoster = path.join(rsmbOutDir, 'compare-rsmb-poster.jpg')
    const rsmbWebp = path.join(DOCS_MEDIA_DIR, 'compare-rsmb.webp')

    if (doRsmb) {
      // 2. Motion Blur / RSMB comparison (24 fps cinema export + optional 1x -> 2.6x -> 1x speed ramp)
      const rateRatio = meta.fps / rsmbFps
      const availSource = Math.max(30, meta.nbFrames - startFrame - 2)
      let rsmbTotalFrames
      let speedCurve = null
      if (rsmbRamp) {
        rsmbTotalFrames = Math.min(40, Math.max(24, Math.floor(availSource / (2.15 * rateRatio))))
        const rampIn = Math.round(rsmbTotalFrames * 0.25)
        const rampOut = Math.round(rsmbTotalFrames * 0.7)
        speedCurve = {
          keys: [
            { frame: 0, speed: 1.0, ease: 'smooth' },
            { frame: rampIn, speed: 2.6 },
            { frame: rampOut, speed: 2.6, ease: 'smooth' },
            { frame: rsmbTotalFrames, speed: 1.0 },
          ],
        }
      } else {
        rsmbTotalFrames = Math.min(96, Math.max(24, Math.floor(availSource / (rsmbSpeed * rateRatio))))
      }

      const rsmbOffMov = path.join(tmpDir, 'rsmb-off.mov')
      const rsmbOnMov = path.join(tmpDir, 'rsmb-on.mov')

      console.log(
        `Rendering Motion Blur 1/2: Original (No Blur, ${rsmbTotalFrames} frames @ ${rsmbFps} fps${rsmbRamp ? ', 1x->2.6x ramp' : ''})...`,
      )
      await exportNativeProject(
        addon,
        makeBaseProject(
          'rsmb-off',
          sourcePath,
          meta,
          rsmbFps,
          rsmbTotalFrames,
          [
            makeVideoClip(meta, {
              id: 'clip-off',
              from: 0,
              durationInFrames: rsmbTotalFrames,
              sourceStart: startFrame,
              speed: rsmbSpeed,
              speedCurve,
            }),
          ],
          applyGrade,
        ),
        rsmbOffMov,
        rsmbTotalFrames,
      )

      console.log('Rendering Motion Blur 2/2: 180-deg GPU Vector Motion Blur...')
      await exportNativeProject(
        addon,
        makeBaseProject(
          'rsmb-on',
          sourcePath,
          meta,
          rsmbFps,
          rsmbTotalFrames,
          [
            makeVideoClip(meta, {
              id: 'clip-on',
              from: 0,
              durationInFrames: rsmbTotalFrames,
              sourceStart: startFrame,
              speed: rsmbSpeed,
              speedCurve,
              motionBlur: { shutterDegrees: 180, flowDetail: 'high', flowEdges: 'nearest' },
            }),
          ],
          applyGrade,
        ),
        rsmbOnMov,
        rsmbTotalFrames,
      )

      console.log('Stitching Motion Blur MP4 & WebP...')
      stitchSideBySide({
        inputs: [rsmbOffMov, rsmbOnMov],
        outMp4: rsmbMp4,
        outPoster: rsmbPoster,
        outWebp: rsmbWebp,
        panelW: 720,
        panelH: 450,
        mp4W: 1444,
        mp4H: 450,
        webpW: 964,
        webpH: 300,
        badges: [
          { x: 0, text: 'Original (No Blur)' },
          { x: 484, text: '180° Vector Motion Blur', accent: true },
        ],
        posterSec: rsmbRamp ? 0.85 : 0.5,
        tmpDir,
      })
      outputs.push(rsmbWebp, ...(webMediaDir ? [rsmbMp4, rsmbPoster] : []))
    }

    for (const file of outputs) {
      const kb = (fs.statSync(file).size / 1024).toFixed(0)
      console.log(`Wrote ${file} (${kb} KB)`)
    }

    if (inspectDir) {
      fs.mkdirSync(inspectDir, { recursive: true })
      const ffmpeg = resolveFfmpegBin()
      const env = cleanToolEnv()
      if (doSlowmo && fs.existsSync(slowMp4)) {
        execFileSync(
          ffmpeg,
          ['-y', '-v', 'error', '-ss', '1.8', '-i', slowMp4, '-frames:v', '1', path.join(inspectDir, 'slowmo-mp4.png')],
          { stdio: 'pipe', env },
        )
        execFileSync(
          'python3',
          [
            '-c',
            'import sys; from PIL import Image; im=Image.open(sys.argv[1]); im.seek(min(40, getattr(im,"n_frames",1)-1)); im.save(sys.argv[2])',
            slowWebp,
            path.join(inspectDir, 'slowmo-webp.png'),
          ],
          { stdio: 'pipe' },
        )
      }
      if (doRsmb && fs.existsSync(rsmbMp4)) {
        const inspectSec = rsmbRamp ? '0.85' : '0.8'
        execFileSync(
          ffmpeg,
          ['-y', '-v', 'error', '-ss', inspectSec, '-i', rsmbMp4, '-frames:v', '1', path.join(inspectDir, 'rsmb-mp4.png')],
          { stdio: 'pipe', env },
        )
        execFileSync(
          'python3',
          [
            '-c',
            'import sys; from PIL import Image; im=Image.open(sys.argv[1]); im.seek(min(20, getattr(im,"n_frames",1)-1)); im.save(sys.argv[2])',
            rsmbWebp,
            path.join(inspectDir, 'rsmb-webp.png'),
          ],
          { stdio: 'pipe' },
        )
      }
    }
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
