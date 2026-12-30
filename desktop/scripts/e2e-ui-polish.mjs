#!/usr/bin/env node
// Hidden CDP E2E for Slice 3B UI polish, thumbnails, project cover, time formats,
// color workspace UX, draft inputs, and live investigations (#26a, #26b):
//   1. #22 4K UHD (3840x2160 30fps) template in New Project dialog right after 1080p
//   2. #26a Initial paint check (ruler labels, audio waveform, transition thumbnails before scroll)
//   3. #2 Agent-added PNG with alpha gets lazy thumbnail rendered via Rust extract_thumbnail
//   4. #15 Composition cards stable-sorted naturally by name then id
//   5. #21 Import Captions & Import Timeline live in Tools menu (absent from Export menu)
//   6. #16 Null layer hides Size, Fit, Blend Mode, and Corner Pin
//   7. #13 Narrow sidebar (248px): all 6 text align buttons unclipped + preview align bar check
//   8. #20 DraftNumberField in Subtitle inspector: zero commits while typing, Esc cancels, Enter commits once
//   9. #14, #17, #18, #19, #4 Color workspace: no "Chan…" label, exact 00:02:15 at 2.5s, unclipped end tick,
//      Shift+click multi-select without moving playhead, Copy/Paste grade toasts, trimmed filmstrip start tile non-black
//  10. #3 Save from inside blue nested composition -> project cover rendered from root timeline (warm/bright, not blue)
//  11. #26b Live timing check opening example-look-no-hands -> Motion -> Terminal
//  12. Left sidebar tab round-trip (Effects -> Text -> Media keeps Import label visible, Effects presets & thumbnails painted)
//  13. Inline Marker editor keeps Canvas visible, closes on Escape, reopens on re-select
//  14. Settings auto-save interval single-line & Export dialog delivery preset invalidation + unclipped OpenEXR wrap
// Usage: node desktop/scripts/e2e-ui-polish.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import { parseArgs, seedSimpleWorkspace } from './e2e-cdp-utils.mjs'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import zlib from 'node:zlib'
import {
  assertBuiltArtifacts,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import {
  cleanupScratchDir,
  clickButtonByText,
  clickTestId,
  clickTimelineItem,
  findFfmpeg,
  getLiveSessionProject,
} from './e2e-parity-helpers.mjs'
import { assert, person } from './e2e-person.mjs'

const PROJECT_ID = 'e2e-ui-polish-main'
const EXAMPLE_LIB_DIR = path.resolve(import.meta.dirname, '../../docs/examples/library')
const EXAMPLE_PROJECT_ID = 'example-look-no-hands'

/** Pure-Node RGBA PNG encoder so the test needs no external image fixture. */
function makeRgbaPng(width, height, pixelFn) {
  const crcTable = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = (c & 1) ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    crcTable[n] = c >>> 0
  }
  const crc32 = (buf) => {
    let c = 0xffffffff
    for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8)
    return (c ^ 0xffffffff) >>> 0
  }
  const chunk = (type, data) => {
    const typeBuf = Buffer.from(type, 'ascii')
    const len = Buffer.alloc(4)
    len.writeUInt32BE(data.length, 0)
    const crcBuf = Buffer.alloc(4)
    crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0)
    return Buffer.concat([len, typeBuf, data, crcBuf])
  }
  const raw = Buffer.alloc(height * (1 + width * 4))
  for (let y = 0; y < height; y++) {
    const rowStart = y * (1 + width * 4)
    raw[rowStart] = 0
    for (let x = 0; x < width; x++) {
      const [r, g, b, a] = pixelFn(x, y)
      const p = rowStart + 1 + x * 4
      raw[p] = r
      raw[p + 1] = g
      raw[p + 2] = b
      raw[p + 3] = a
    }
  }
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(width, 0)
  ihdr.writeUInt32BE(height, 4)
  ihdr[8] = 8
  ihdr[9] = 6 // RGBA
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  return Buffer.concat([
    sig,
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

/** Pure-Node 16-bit PCM WAV generator (440 Hz tone) for waveform checks. */
function makeToneWav(durationSec, sampleRate = 48000, freq = 440) {
  const numSamples = Math.round(durationSec * sampleRate)
  const dataSize = numSamples * 2
  const buf = Buffer.alloc(44 + dataSize)
  buf.write('RIFF', 0)
  buf.writeUInt32LE(36 + dataSize, 4)
  buf.write('WAVE', 8)
  buf.write('fmt ', 12)
  buf.writeUInt32LE(16, 16)
  buf.writeUInt16LE(1, 20) // PCM
  buf.writeUInt16LE(1, 22) // mono
  buf.writeUInt32LE(sampleRate, 24)
  buf.writeUInt32LE(sampleRate * 2, 28)
  buf.writeUInt16LE(2, 32)
  buf.writeUInt16LE(16, 34)
  buf.write('data', 36)
  buf.writeUInt32LE(dataSize, 40)
  for (let i = 0; i < numSamples; i++) {
    const env = 0.4 + 0.55 * Math.abs(Math.sin((2 * Math.PI * 1.5 * i) / sampleRate))
    const sample = Math.round(Math.sin((2 * Math.PI * freq * i) / sampleRate) * 26000 * env)
    buf.writeInt16LE(sample, 44 + i * 2)
  }
  return buf
}

/** Generate a 5s 30fps video: frames 0..35 (0..1.2s) PURE BLACK, frames 36..149 bright warm orange/amber. */
function generateBlackLeaderClip(outMp4) {
  const ffmpeg = findFfmpeg()
  assert(ffmpeg, 'ffmpeg not found to generate black-leader fixture clip')
  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f',
      'lavfi',
      '-i',
      'color=c=black:s=320x180:r=30:d=1.2',
      '-f',
      'lavfi',
      '-i',
      'color=c=#ff9800:s=320x180:r=30:d=3.8',
      '-filter_complex',
      '[0:v][1:v]concat=n=2:v=1:a=0,format=yuv420p[v]',
      '-map',
      '[v]',
      '-c:v',
      'libx264',
      '-pix_fmt',
      'yuv420p',
      '-g',
      '15',
      '-movflags',
      '+faststart',
      outMp4,
    ],
    { stdio: 'pipe' },
  )
}

async function saveFullScreenshot(cdp, outPath) {
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  fs.writeFileSync(outPath, Buffer.from(shot.data, 'base64'))
  return outPath
}

async function assertTimelineCanvasesPaintedOnScreen(cdp, stageLabel) {
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const stats = await cdp.evalValue(`(async () => {
    const ruler = document.querySelector('[data-main-timeline-ruler-canvas]')
    const audioEl = document.querySelector('[data-timeline-item][data-item-id="audio-1"]')
    const audioCanvas = audioEl?.querySelector('canvas') ?? null
    const videoEl = document.querySelector('[data-timeline-item][data-item-id="clip-trimmed"]')
    const videoCanvas = videoEl?.querySelector('canvas') ?? null
    if (!ruler || !audioEl || !videoEl) return null
    const bin = atob(${JSON.stringify(shot.data)})
    const u8 = new Uint8Array(bin.length)
    for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i)
    const bmp = await createImageBitmap(new Blob([u8], { type: 'image/png' }))
    const scaleX = bmp.width / innerWidth
    const scaleY = bmp.height / innerHeight
    const sampleRegion = (el, pred) => {
      const r = el.getBoundingClientRect()
      if (r.width < 8 || r.height < 4) return 0
      const w = Math.max(1, Math.round(r.width * scaleX))
      const h = Math.max(1, Math.round(r.height * scaleY))
      const oc = new OffscreenCanvas(w, h)
      const ctx = oc.getContext('2d')
      ctx.drawImage(bmp, r.left * scaleX, r.top * scaleY, r.width * scaleX, r.height * scaleY, 0, 0, w, h)
      const d = ctx.getImageData(0, 0, w, h).data
      let count = 0
      for (let i = 0; i < d.length; i += 4) if (pred(d[i], d[i + 1], d[i + 2])) count++
      return count
    }
    const rulerBrightPx = sampleRegion(ruler, (r, g, b) => r > 65 || g > 65 || b > 65)
    const waveformBrightPx = audioCanvas
      ? sampleRegion(audioCanvas, (r, g, b) => g > 95 && g > r + 15)
      : 0
    const filmstripOrangePx = videoCanvas
      ? sampleRegion(videoCanvas, (r, g, b) => r > 170 && g > 90 && b < 80)
      : 0
    bmp.close()
    return {
      stage: ${JSON.stringify(stageLabel)},
      rulerBrightPx,
      hasAudioCanvas: Boolean(audioCanvas),
      waveformBrightPx,
      hasVideoCanvas: Boolean(videoCanvas),
      filmstripOrangePx,
    }
  })()`)
  assert(stats, `Timeline elements missing at ${stageLabel}`)
  assert(stats.rulerBrightPx > 500, `Timeline ruler canvas blank on screen at ${stageLabel}`, stats)
  assert(stats.hasAudioCanvas && stats.waveformBrightPx > 150, `Audio waveform blank on screen at ${stageLabel}`, stats)
  assert(stats.hasVideoCanvas && stats.filmstripOrangePx > 200, `Video filmstrip blank on screen at ${stageLabel}`, stats)
  return stats
}

function seedWorkspace(workspaceDir, fixtureDir) {
  const now = Date.now()
  fs.mkdirSync(fixtureDir, { recursive: true })

  // 1. Agent-added PNG with transparency (no thumbnailId so lazy generation runs!)
  const pngPath = path.join(fixtureDir, 'badge-alpha.png')
  fs.writeFileSync(
    pngPath,
    makeRgbaPng(240, 160, (x, y) => {
      const margin = x < 24 || x >= 216 || y < 20 || y >= 140
      if (margin) return [0, 0, 0, 0]
      if ((x - 120) ** 2 + (y - 80) ** 2 < 46 ** 2) return [0, 215, 255, 255]
      return [235, 64, 155, 255]
    }),
  )

  // 2. Black-leader video clip (0..1.2s black, 1.2..5.0s vivid orange)
  const leaderMp4 = path.join(fixtureDir, 'black-leader-orange.mp4')
  generateBlackLeaderClip(leaderMp4)

  // 3. Tone WAV for waveform check (#26a)
  const wavPath = path.join(fixtureDir, 'tone-440.wav')
  fs.writeFileSync(wavPath, makeToneWav(3.0))

  // 4. Main project (5.0s = 150 frames @ 30fps -> midpoint 50% = frame 75 = 2.5s = 00:02:15)
  const project = {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Slice 3B UI Polish',
    createdAt: now,
    updatedAt: now,
    duration: 5,
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#111622' },
    media: {
      'img-agent': pngPath,
      'clip-leader': leaderMp4,
      'audio-tone': wavPath,
    },
    timeline: {
      tracks: [
        { id: 'v2', name: 'V2', kind: 'video', height: 52, locked: false, visible: true, muted: false, solo: false, order: -1 },
        { id: 'v1', name: 'V1', kind: 'video', height: 56, locked: false, visible: true, muted: false, solo: false, order: 0 },
        { id: 'a1', name: 'A1', kind: 'audio', height: 52, locked: false, visible: true, muted: false, solo: false, volume: -18, order: 1 },
      ],
      items: [
        // Trimmed to sourceStart=42 (1.4s -> bright orange; floor(1.4)=1.0s would be black frame 30!)
        {
          id: 'clip-trimmed',
          type: 'video',
          trackId: 'v1',
          from: 0,
          durationInFrames: 75,
          label: 'Trimmed Orange',
          mediaId: 'clip-leader',
          sourceWidth: 320,
          sourceHeight: 180,
          sourceFps: 30,
          sourceStart: 42,
          sourceEnd: 117,
          sourceDuration: 150,
          embeddedAudioMuted: true,
          volume: -60,
          effects: [
            {
              id: 'fx-grade-1',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-color-wheels',
                params: { liftR: 0.08, gammaG: 0.04, gainB: -0.05 },
              },
            },
          ],
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
        {
          id: 'clip-second',
          type: 'video',
          trackId: 'v1',
          from: 75,
          durationInFrames: 75,
          label: 'Second Shot',
          mediaId: 'clip-leader',
          sourceWidth: 320,
          sourceHeight: 180,
          sourceFps: 30,
          sourceStart: 50,
          sourceEnd: 125,
          sourceDuration: 150,
          embeddedAudioMuted: true,
          volume: -60,
          effects: [],
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
        {
          id: 'text-1',
          type: 'text',
          trackId: 'v2',
          from: 0,
          durationInFrames: 40,
          label: 'Headline',
          text: 'SLICE 3B POLISH',
          color: '#22c55e',
          fontSize: 44,
          fontFamily: 'Inter',
          fontWeight: 'bold',
          textAlign: 'left',
          verticalAlign: 'middle',
          transform: { x: 0, y: 0, width: 420, height: 80, rotation: 0, opacity: 1 },
        },
        {
          id: 'null-1',
          type: 'controller',
          controllerKind: 'null',
          trackId: 'v2',
          from: 42,
          durationInFrames: 30,
          label: 'Camera Null',
          transform: { x: 0, y: 0, width: 100, height: 100, rotation: 0, opacity: 1 },
        },
        {
          id: 'sub-1',
          type: 'subtitle',
          trackId: 'v2',
          from: 74,
          durationInFrames: 36,
          label: 'Captions',
          color: '#ffffff',
          source: { type: 'subtitle-import', fileName: 'captions.srt', format: 'srt', importedAt: now },
          cues: [
            { id: 'cue-1', startSeconds: 0.5, endSeconds: 2.0, text: 'Hello Slice 3B' },
          ],
          transform: { x: 0, y: 120, width: 520, height: 80, rotation: 0, opacity: 1 },
        },
        {
          id: 'comp-item-1',
          type: 'composition',
          trackId: 'v2',
          from: 112,
          durationInFrames: 38,
          label: 'Alpha Nested',
          compositionId: 'comp-nested',
          compositionWidth: 640,
          compositionHeight: 360,
          sourceStart: 0,
          sourceEnd: 38,
          sourceDuration: 60,
          sourceFps: 30,
          speed: 1,
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
        {
          id: 'audio-1',
          type: 'audio',
          trackId: 'a1',
          from: 0,
          durationInFrames: 90,
          label: 'Tone 440Hz',
          mediaId: 'audio-tone',
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          sourceFps: 30,
          volume: -18,
        },
      ],
      transitions: [
        {
          id: 'tr-1',
          leftClipId: 'clip-trimmed',
          rightClipId: 'clip-second',
          trackId: 'v1',
          type: 'crossfade',
          presentation: 'fade',
          durationInFrames: 12,
          timing: 'linear',
        },
      ],
      markers: [
        {
          id: 'mk-1',
          frame: 30,
          label: 'Intro Beat',
          color: '#3B82F6',
        },
      ],
      keyframes: [],
      // Deliberately unsorted in JSON to test #15 natural numeric sort:
      // Expected display order: Alpha Nested -> Comp 2 -> Comp 10
      compositions: [
        {
          id: 'comp-z',
          name: 'Comp 10',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 60,
          tracks: [{ id: 'cz-v1', name: 'V1', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0 }],
          items: [
            {
              id: 'cz-shape',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cz-v1',
              from: 0,
              durationInFrames: 60,
              label: 'Green Card',
              fillColor: '#10b981',
              transform: { x: 0, y: 0, width: 320, height: 180, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
        {
          id: 'comp-b',
          name: 'Comp 2',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 60,
          tracks: [{ id: 'cb-v1', name: 'V1', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0 }],
          items: [
            {
              id: 'cb-shape',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cb-v1',
              from: 0,
              durationInFrames: 60,
              label: 'Purple Card',
              fillColor: '#8b5cf6',
              transform: { x: 0, y: 0, width: 320, height: 180, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
        {
          id: 'comp-nested',
          name: 'Alpha Nested',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 60,
          tracks: [{ id: 'cn-v1', name: 'V1', kind: 'video', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0 }],
          items: [
            {
              id: 'cn-blue-bg',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'cn-v1',
              from: 0,
              durationInFrames: 60,
              label: 'Pure Blue Nested Fill',
              fillColor: '#0022ff',
              transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [],
        },
      ],
    },
  }

  seedSimpleWorkspace(
    workspaceDir,
    project,
    [
      { id: 'img-agent', filePath: pngPath, mimeType: 'image/png', duration: 0, width: 240, height: 160, fps: 0, frameRateIsConstant: null },
      { id: 'clip-leader', filePath: leaderMp4, duration: 5, width: 320, height: 180, fps: 30 },
      { id: 'audio-tone', filePath: wavPath, mimeType: 'audio/wav', duration: 3, width: 0, height: 0, fps: 0, frameRateIsConstant: null },
    ],
    { now, writeIndex: false },
  )
}

async function analyzeImageFileRgb(cdp, filePath) {
  const b64 = fs.readFileSync(filePath).toString('base64')
  const mime = filePath.endsWith('.png') ? 'image/png' : filePath.endsWith('.webp') ? 'image/webp' : 'image/jpeg'
  return cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(b64)})
    const u8 = new Uint8Array(bin.length)
    for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i)
    const bmp = await createImageBitmap(new Blob([u8], { type: ${JSON.stringify(mime)} }))
    const c = new OffscreenCanvas(bmp.width, bmp.height)
    const ctx = c.getContext('2d')
    ctx.drawImage(bmp, 0, 0)
    bmp.close()
    const { data, width, height } = ctx.getImageData(0, 0, c.width, c.height)
    let rSum = 0, gSum = 0, bSum = 0, n = width * height
    for (let i = 0; i < data.length; i += 4) {
      rSum += data[i]; gSum += data[i + 1]; bSum += data[i + 2]
    }
    return {
      width,
      height,
      meanR: Number((rSum / n).toFixed(1)),
      meanG: Number((gSum / n).toFixed(1)),
      meanB: Number((bSum / n).toFixed(1)),
    }
  })()`)
}

async function runMainPolishChecks(outDir, scratchDir) {
  const workspaceDir = path.join(scratchDir, 'workspace-main')
  const userDataDir = path.join(scratchDir, 'profile-main')
  const cacheDir = path.join(scratchDir, 'cache-main')
  const fixtureDir = path.join(scratchDir, 'fixtures')
  fs.mkdirSync(workspaceDir, { recursive: true })
  fs.mkdirSync(userDataDir, { recursive: true })
  fs.mkdirSync(cacheDir, { recursive: true })
  seedWorkspace(workspaceDir, fixtureDir)

  const report = { checks: {}, screenshots: {} }

  await withElectronSession({
    userDataDir,
    workspaceDir,
    cacheDir,
    outDir,
    run: async (cdp, liveLogPath) => {
    const me = person(cdp, outDir)

    // ------------------------------------------------------------------
    // 1. #22 4K UHD template in New Project dialog right after 1080p
    // ------------------------------------------------------------------
    await waitFor('projects dashboard', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-testid="project-card-${PROJECT_ID}"]') || [...document.querySelectorAll('button')].some((b) => /new project/i.test(b.textContent || '')))`),
    )
    await clickButtonByText(cdp, 'new project', 'New Project button')
    await waitFor('project templates in New Project dialog', () =>
      cdp.evalValue(`document.body.textContent.includes('3840×2160') || document.body.textContent.includes('3840x2160')`),
    )
    const templateOrder = await cdp.evalValue(`(() => {
      const btns = [...document.querySelectorAll('button')].filter((b) => /1920×1080|3840×2160|1080×1920/.test(b.textContent || ''))
      return btns.map((b) => (b.textContent || '').replace(/\\s+/g, ' ').trim())
    })()`)
    assert(templateOrder.length >= 2, 'Expected 1080p and 4K templates', templateOrder)
    assert(/1920×1080/.test(templateOrder[0]), 'First template should be 1080p', templateOrder)
    assert(/3840×2160/.test(templateOrder[1]), 'Second template must be 4K UHD (3840x2160)', templateOrder)
    report.screenshots.newProject4k = await saveFullScreenshot(cdp, path.join(outDir, '01-new-project-4k.png'))
    report.checks.template4k = { passed: true, firstTwo: templateOrder.slice(0, 2) }
    await cdp.clickSelector('form a[href$="/projects"]', 'Cancel New Project')
    await sleep(250)

    // ------------------------------------------------------------------
    // Open main polish project
    // ------------------------------------------------------------------
    await openProjectFromDashboard(cdp, PROJECT_ID)
    await waitForEditorReady(cdp, liveLogPath)

    // ------------------------------------------------------------------
    // 2. #26a Initial paint BEFORE ANY SCROLL (ruler, waveform, filmstrip, transitions)
    // ------------------------------------------------------------------
    await waitFor('initial audio waveform and video filmstrip canvases before scroll', () =>
      cdp.evalValue(`Boolean(
        document.querySelector('[data-main-timeline-ruler-canvas]') &&
        document.querySelector('[data-timeline-item][data-item-id="audio-1"] canvas') &&
        document.querySelector('[data-timeline-item][data-item-id="clip-trimmed"] canvas')
      )`),
      15000,
    )
    await sleep(350)
    const initialPaint = await assertTimelineCanvasesPaintedOnScreen(cdp, '02-initial-before-scroll')
    report.screenshots.initialPaint26a = await saveFullScreenshot(cdp, path.join(outDir, '02-initial-paint-26a.png'))

    // Also inspect Transitions tab initial thumbnails before scrolling
    await cdp.evalValue(`(() => {
      const btn = [...document.querySelectorAll('button, [role="tab"]')].find((b) => /^transitions$/i.test((b.textContent || '').trim()) || /transitions/i.test(b.getAttribute('aria-label') || ''))
      btn?.click()
    })()`)
    await sleep(600)
    const transitionShot = await cdp.send('Page.captureScreenshot', { format: 'png' })
    fs.writeFileSync(path.join(outDir, '02b-transitions-tab-26a.png'), Buffer.from(transitionShot.data, 'base64'))
    const transitionThumbCheck = await cdp.evalValue(`(async () => {
      const cards = [...document.querySelectorAll('[draggable="true"]')].filter((el) => {
        const r = el.getBoundingClientRect()
        return r.left < 340 && r.width >= 40 && r.height >= 40
      })
      const bin = atob(${JSON.stringify(transitionShot.data)})
      const u8 = new Uint8Array(bin.length)
      for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i)
      const bmp = await createImageBitmap(new Blob([u8], { type: 'image/png' }))
      const sx = bmp.width / innerWidth, sy = bmp.height / innerHeight
      let paintedCards = 0
      for (const card of cards.slice(0, 8)) {
        const r = card.getBoundingClientRect()
        const w = Math.max(1, Math.round(r.width * sx)), h = Math.max(1, Math.round(r.height * sy))
        const oc = new OffscreenCanvas(w, h)
        const ctx = oc.getContext('2d')
        ctx.drawImage(bmp, r.left * sx, r.top * sy, r.width * sx, r.height * sy, 0, 0, w, h)
        const d = ctx.getImageData(0, 0, w, h).data
        let vivid = 0
        for (let i = 0; i < d.length; i += 4) if (Math.abs(d[i] - d[i + 2]) > 25 || d[i] > 140) vivid++
        if (vivid > 80) paintedCards++
      }
      bmp.close()
      return { cardCount: cards.length, checkedCards: Math.min(8, cards.length), paintedCards }
    })()`)
    assert(transitionThumbCheck.paintedCards >= 4, 'Transition thumbnails must paint immediately without scrolling', transitionThumbCheck)
    report.checks.investigation26a = { initialPaint, transitionThumbCheck }
    report.screenshots.transitionsTab26a = path.join(outDir, '02b-transitions-tab-26a.png')

    // ------------------------------------------------------------------
    // 2c. Left sidebar tab round-trip (Effects -> Text -> Media)
    //     Verify built-in presets, painted GPU effect thumbnails, and
    //     Media toolbar Import label NOT stuck in icon-only compact mode.
    // ------------------------------------------------------------------
    await clickTestId(cdp, 'sidebar-tab-effects')
    const effectsTabCheck = await waitFor(
      'Effects tab presets and painted GPU thumbnails',
      () =>
        cdp.evalValue(`(() => {
          const text = document.body.textContent || ''
          const hasPresets = /Cold/i.test(text) && /Warm/i.test(text) && /Dramatic/i.test(text)
          const thumbs = [...document.querySelectorAll('canvas, img')].filter((el) => {
            const r = el.getBoundingClientRect()
            if (!(r.left < 360 && r.width >= 40 && r.height >= 20)) return false
            return el.tagName === 'IMG' ? (el.complete && el.naturalWidth > 0) : (el.width > 0 && el.height > 0)
          })
          return hasPresets && thumbs.length >= 6
            ? { hasPresets, paintedThumbCount: thumbs.length }
            : null
        })()`),
      15000,
    )
    await clickTestId(cdp, 'sidebar-tab-text')
    await waitFor('Text tab Add Text action', () =>
      cdp.evalValue(`[...document.querySelectorAll('button')].some((b) => /add text/i.test(b.textContent || ''))`),
    )
    await clickTestId(cdp, 'sidebar-tab-media')
    const mediaToolbarRecovery = await waitFor('Media toolbar Import label visible after tab round-trip', () =>
      cdp.evalValue(`(() => {
        const span = [...document.querySelectorAll('button span')].find((s) => /^Import$/i.test((s.textContent || '').trim()))
        if (!span) return null
        const style = getComputedStyle(span)
        const r = span.getBoundingClientRect()
        if (style.display === 'none' || r.width <= 12) return null
        return { display: style.display, width: Number(r.width.toFixed(1)), height: Number(r.height.toFixed(1)) }
      })()`),
    )
    assert(
      mediaToolbarRecovery.display !== 'none' && mediaToolbarRecovery.width > 12,
      'Media toolbar Import label must recover and stay visible after switching sidebar tabs',
      mediaToolbarRecovery,
    )
    report.checks.sidebarTabRoundTrip = { passed: true, effectsTabCheck, mediaToolbarRecovery }

    // ------------------------------------------------------------------
    // 3. #2 PNG image thumbnail renders (lazy generation via Rust extract_thumbnail)
    // ------------------------------------------------------------------
    const pngThumb = await waitFor(
      'lazy PNG thumbnail <img> on media card',
      () =>
        cdp.evalValue(`(async () => {
          const card = [...document.querySelectorAll('[data-testid="media-card"]')]
            .find((el) => (el.textContent || '').includes('badge-alpha.png'))
          if (!card) return null
          const img = card.querySelector('img')
          if (!img || !img.complete || img.naturalWidth === 0 || img.naturalHeight === 0) return null
          const c = new OffscreenCanvas(img.naturalWidth, img.naturalHeight)
          const ctx = c.getContext('2d')
          ctx.drawImage(img, 0, 0)
          const d = ctx.getImageData(0, 0, c.width, c.height).data
          let colored = 0, transparent = 0
          for (let i = 0; i < d.length; i += 4) {
            if (d[i + 3] < 20) transparent++
            if (d[i + 3] > 200 && (d[i] > 100 || d[i + 1] > 100 || d[i + 2] > 100)) colored++
          }
          return { width: img.naturalWidth, height: img.naturalHeight, colored, transparent }
        })()`),
      20000,
    )
    assert(pngThumb.width > 0 && pngThumb.colored > 500, 'PNG thumbnail should have colorful pixels', pngThumb)
    report.screenshots.pngThumbnail = await saveFullScreenshot(cdp, path.join(outDir, '03-png-thumbnail.png'))
    report.checks.pngThumbnail = { passed: true, ...pngThumb }

    // ------------------------------------------------------------------
    // 4. #15 Composition cards stable-sorted naturally (Alpha Nested -> Comp 2 -> Comp 10)
    // ------------------------------------------------------------------
    const compOrder = await waitFor('composition cards in media library', () =>
      cdp.evalValue(`(() => {
        const els = [...document.querySelectorAll('[data-composition-id]')]
        return els.length >= 3 ? els.map((el) => ({ id: el.getAttribute('data-composition-id'), text: (el.textContent || '').replace(/\\s+/g, ' ').trim() })) : null
      })()`),
    )
    assert(
      compOrder[0].id === 'comp-nested' && compOrder[1].id === 'comp-b' && compOrder[2].id === 'comp-z',
      'Composition cards must be sorted naturally (Alpha Nested, Comp 2, Comp 10)',
      compOrder,
    )
    report.checks.compositionStableOrder = { passed: true, ids: compOrder.map((c) => c.id) }

    // ------------------------------------------------------------------
    // 5. #21 Import Captions & Import Timeline under Tools (absent from Export)
    // ------------------------------------------------------------------
    await clickTestId(cdp, 'toolbar-tools-menu')
    const toolsMenuItems = await waitFor('Tools menu entries', () =>
      cdp.evalValue(`(() => {
        const cap = document.querySelector('[data-testid="captions-import-entry"]')
        const imp = document.querySelector('[data-testid="toolbar-interchange-import-entry"]')
        const ae = document.querySelector('[data-testid="toolbar-ae-import-entry"]')
        if (!imp || !ae) return null
        return {
          hasCaptionsImport: Boolean(cap),
          hasTimelineImport: Boolean(imp),
          hasAeImport: Boolean(ae),
          labels: [...document.querySelectorAll('[role="menuitem"]')].map((m) => (m.textContent || '').trim()),
        }
      })()`),
    )
    assert(toolsMenuItems.hasCaptionsImport, 'Import Captions must be in Tools menu', toolsMenuItems)
    assert(toolsMenuItems.hasTimelineImport, 'Import Timeline must be in Tools menu', toolsMenuItems)
    assert(toolsMenuItems.hasAeImport, 'After Effects import must be in Tools menu', toolsMenuItems)
    report.screenshots.toolsMenuImports = await saveFullScreenshot(cdp, path.join(outDir, '04-tools-menu-imports.png'))
    await me.escape()
    await sleep(200)

    await clickTestId(cdp, 'toolbar-export-menu')
    const exportMenuCheck = await waitFor('Export menu open', () =>
      cdp.evalValue(`(() => {
        const items = [...document.querySelectorAll('[role="menuitem"]')]
        if (items.length === 0) return null
        return {
          hasCaptionsImport: Boolean(document.querySelector('[data-testid="captions-import-entry"]')),
          hasTimelineImport: Boolean(document.querySelector('[data-testid="toolbar-interchange-import-entry"]')),
          hasTimelineExport: Boolean(document.querySelector('[data-testid="toolbar-interchange-export-entry"]')),
        }
      })()`),
    )
    assert(!exportMenuCheck.hasCaptionsImport && !exportMenuCheck.hasTimelineImport, 'Imports must NOT be in Export menu', exportMenuCheck)
    assert(exportMenuCheck.hasTimelineExport, 'Export Timeline must remain in Export menu', exportMenuCheck)
    await me.escape()
    await sleep(200)
    report.checks.toolsMenuImports = { passed: true, toolsMenuItems, exportMenuCheck }

    // ------------------------------------------------------------------
    // 5b. Inline Marker Editor UX: stays inline with Canvas, Esc closes, re-select reopens
    // ------------------------------------------------------------------
    const markerOpenCheck = await waitFor('seeded Intro Beat marker row visible', () =>
      cdp.evalValue(`(() => {
        const row = [...document.querySelectorAll('button')].find((b) => /Intro Beat/.test(b.textContent || ''))
        if (!row) return null
        row.scrollIntoView({ block: 'center' })
        const r = row.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )
    await cdp.click(markerOpenCheck.x, markerOpenCheck.y)
    const inlineOpenState = await waitFor('inline marker editor visible alongside Canvas', () =>
      cdp.evalValue(`(() => {
        const editor = document.querySelector('[data-testid="inline-marker-editor"]')
        const canvasBg = document.querySelector('[data-testid="project-background"]')
        if (!editor) return null
        const er = editor.getBoundingClientRect()
        const cr = canvasBg?.getBoundingClientRect()
        return {
          editorHeight: Number(er.height.toFixed(1)),
          canvasStillVisible: Boolean(cr && cr.width > 0 && cr.height > 0),
        }
      })()`),
    )
    assert(
      inlineOpenState.canvasStillVisible && inlineOpenState.editorHeight > 80,
      'Inline marker editor must expand inside Markers without hiding Canvas',
      inlineOpenState,
    )
    await cdp.evalValue(`document.querySelector('[data-testid="inline-marker-close"]')?.focus()`)
    await me.escape()
    await waitFor('inline marker editor closed on Escape', () =>
      cdp.evalValue(`!document.querySelector('[data-testid="inline-marker-editor"]')`),
    )
    // Re-query row rect after scrollIntoView and click again to verify it reopens cleanly
    const markerReopenRect = await waitFor('Intro Beat marker row rect for re-select', () =>
      cdp.evalValue(`(() => {
        const row = [...document.querySelectorAll('button')].find((b) => /Intro Beat/.test(b.textContent || ''))
        if (!row) return null
        row.scrollIntoView({ block: 'center' })
        const r = row.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )
    await cdp.click(markerReopenRect.x, markerReopenRect.y)
    await waitFor('inline marker editor reopened on re-select', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-testid="inline-marker-editor"]'))`),
    )
    await clickTestId(cdp, 'inline-marker-close')
    await waitFor('inline marker editor closed on close button', () =>
      cdp.evalValue(`!document.querySelector('[data-testid="inline-marker-editor"]')`),
    )
    report.checks.inlineMarkerEditor = { passed: true, ...inlineOpenState }

    // ------------------------------------------------------------------
    // 5c. Settings auto-save interval single-line & Export delivery preset invalidation
    // ------------------------------------------------------------------
    await cdp.evalValue(`document.querySelector('button[aria-label="Settings"]')?.click()`)
    const autoSaveCheck = await waitFor('Settings dialog auto-save interval readout', () =>
      cdp.evalValue(`(() => {
        const dialog = document.querySelector('[role="dialog"]')
        if (!dialog) return null
        const span = [...dialog.querySelectorAll('span')].find((s) => /^\\d+\\s*m(?:in)?$/i.test((s.textContent || '').trim()))
        if (!span) return null
        const r = span.getBoundingClientRect()
        return { text: span.textContent.trim(), height: Number(r.height.toFixed(1)), width: Number(r.width.toFixed(1)), whiteSpace: getComputedStyle(span).whiteSpace }
      })()`),
    )
    assert(
      autoSaveCheck.height > 0 && autoSaveCheck.height <= 24 && autoSaveCheck.whiteSpace === 'nowrap',
      'Auto-save interval readout in Settings must stay on a single line',
      autoSaveCheck,
    )
    await me.escape()
    await waitFor('Settings dialog closed', () => cdp.evalValue(`!document.querySelector('[role="dialog"]')`))

    await clickTestId(cdp, 'toolbar-export-menu')
    await waitFor('Export Video menu item', () =>
      cdp.evalValue(`(() => {
        const item = [...document.querySelectorAll('[role="menuitem"]')].find((el) => /export video/i.test(el.textContent || ''))
        if (!item) return null
        item.click()
        return true
      })()`),
    )
    const presetBeforeChange = await waitFor('Export preset grid with OpenEXR/delivery preset', () =>
      cdp.evalValue(`(() => {
        const grid = document.querySelector('[data-testid="export-preset-grid"]')
        if (!grid) return null
        const buttons = [...grid.querySelectorAll('button')]
        const exrBtn = buttons.find((b) => /OpenEXR/i.test(b.textContent || ''))
        const target = exrBtn || buttons.find((b) => /ProRes/i.test(b.textContent || ''))
        if (!target) return null
        const exrWrapOk = buttons
          .filter((b) => /OpenEXR/i.test(b.textContent || ''))
          .every((b) => b.scrollWidth <= b.clientWidth + 2)
        target.click()
        return { selectedLabel: (target.textContent || '').trim(), exrWrapOk }
      })()`),
    )
    assert(presetBeforeChange.exrWrapOk, 'OpenEXR preset labels must wrap cleanly without horizontal clipping', presetBeforeChange)
    await waitFor('Delivery preset highlighted as aria-pressed', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-testid="export-preset-grid"] button[aria-pressed="true"]'))`),
    )
    // Manually switch container to MP4 via real CDP clicks -> must invalidate the MOV-based delivery preset
    const containerTriggerRect = await waitFor('Export container select trigger rect', () =>
      cdp.evalValue(`(() => {
        const el = document.getElementById('container')
        if (!el) return null
        el.scrollIntoView({ block: 'center' })
        const r = el.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )
    await cdp.click(containerTriggerRect.x, containerTriggerRect.y)
    const mp4OptRect = await waitFor('MP4 container option visible', () =>
      cdp.evalValue(`(() => {
        const opt = [...document.querySelectorAll('[role="option"]')].find((el) => /^MP4$/i.test((el.textContent || '').trim()))
        if (!opt) return null
        const r = opt.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )
    await cdp.click(mp4OptRect.x, mp4OptRect.y)
    const presetAfterManualChange = await waitFor('Delivery preset cleared after manual container change', () =>
      cdp.evalValue(`(() => {
        const grid = document.querySelector('[data-testid="export-preset-grid"]')
        if (!grid) return null
        const pressed = [...grid.querySelectorAll('button[aria-pressed="true"]')].map((b) => (b.textContent || '').trim())
        return pressed.length === 0 ? { pressedCount: 0 } : null
      })()`),
    )
    await me.escape()
    await waitFor('Export dialog closed', () => cdp.evalValue(`!document.querySelector('[data-testid="export-preset-grid"]')`))
    report.checks.settingsAndExportPolish = {
      passed: true,
      autoSaveCheck,
      presetBeforeChange,
      presetAfterManualChange,
    }

    // ------------------------------------------------------------------
    // 6. #16 Null layer hides Size, Fit, Blend Mode, Corner Pin
    // ------------------------------------------------------------------
    await clickTimelineItem(cdp, 'null-1')
    await waitFor('Null inspector visible', () =>
      cdp.evalValue(`(() => {
        const host = document.querySelector('[data-testid="properties-clip-panel-host"]')
        return host && !host.hidden && /Position/i.test(host.textContent || '')
      })()`),
    )
    await sleep(250)
    const nullInspectorCheck = await cdp.evalValue(`(() => {
      const host = document.querySelector('[data-testid="properties-clip-panel-host"]')
      const text = host?.textContent || ''
      const labels = [...(host?.querySelectorAll('label, span, button') ?? [])]
        .map((el) => (el.textContent || '').trim())
        .filter(Boolean)
      return {
        hasPosition: labels.some((l) => /^Position$/i.test(l)),
        hasRotation: labels.some((l) => /^Rotation$/i.test(l)),
        hasSize: labels.some((l) => /^Size$/i.test(l)),
        hasFit: labels.some((l) => /^Fit$/i.test(l)),
        hasBlendMode: /Blend Mode/i.test(text),
        hasCornerPin: /Corner Pin/i.test(text),
      }
    })()`)
    assert(nullInspectorCheck.hasPosition, 'Null inspector must show Position', nullInspectorCheck)
    assert(!nullInspectorCheck.hasSize, 'Null inspector must hide Size', nullInspectorCheck)
    assert(!nullInspectorCheck.hasFit, 'Null inspector must hide Fit', nullInspectorCheck)
    assert(!nullInspectorCheck.hasBlendMode, 'Null inspector must hide Blend Mode', nullInspectorCheck)
    assert(!nullInspectorCheck.hasCornerPin, 'Null inspector must hide Corner Pin', nullInspectorCheck)
    report.checks.investigation26a.afterNullSelect = await assertTimelineCanvasesPaintedOnScreen(cdp, '05-after-null-select')
    report.screenshots.nullInspector = await saveFullScreenshot(cdp, path.join(outDir, '05-null-inspector.png'))
    report.checks.nullInspector = { passed: true, ...nullInspectorCheck }

    // ------------------------------------------------------------------
    // 7. #13 Narrow sidebar (248px) Text Align controls + Preview align bar
    // ------------------------------------------------------------------
    await clickTimelineItem(cdp, 'text-1')
    await clickTestId(cdp, 'clip-tab-content')
    await waitFor('text-align-controls visible', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-testid="text-align-controls"]'))`),
    )
    // Drag right sidebar resize handle all the way right to hit minimum width (248px)
    const resizeHandle = await cdp.evalValue(`(() => {
      const host = document.querySelector('[data-testid="properties-clip-panel-host"]')
      let sidebar = host
      while (sidebar && !sidebar.querySelector('.cursor-col-resize')) sidebar = sidebar.parentElement
      const handle = sidebar?.querySelector('.cursor-col-resize')
      if (!handle) return null
      const r = handle.getBoundingClientRect()
      return { x: r.left + r.width / 2, y: r.top + r.height / 2, sidebarW: sidebar.getBoundingClientRect().width }
    })()`)
    assert(resizeHandle, 'Right sidebar resize handle must exist')
    await me.drag(resizeHandle.x, resizeHandle.y, 260, 0)
    await sleep(300)

    const alignGeometry = await cdp.evalValue(`(() => {
      const ctrl = document.querySelector('[data-testid="text-align-controls"]')
      let sidebar = ctrl
      while (sidebar && !sidebar.querySelector('.cursor-col-resize')) sidebar = sidebar.parentElement
      const sRect = sidebar.getBoundingClientRect()
      const cRect = ctrl.getBoundingClientRect()
      ctrl.scrollIntoView({ block: 'center' })
      const btns = [...ctrl.querySelectorAll('button')].map((b) => {
        const r = b.getBoundingClientRect()
        return {
          label: b.getAttribute('aria-label') || b.title,
          left: Number(r.left.toFixed(1)),
          right: Number(r.right.toFixed(1)),
          width: Number(r.width.toFixed(1)),
          height: Number(r.height.toFixed(1)),
          clippedRight: r.right > sRect.right + 0.5 || r.right > cRect.right + 0.5,
        }
      })
      const previewAlignButtons = [...document.querySelectorAll('button[aria-label*="Align"], button[data-tooltip*="Align"]')]
        .filter((b) => !ctrl.contains(b))
        .map((b) => {
          const r = b.getBoundingClientRect()
          return { label: b.getAttribute('aria-label') || b.getAttribute('data-tooltip'), w: Number(r.width.toFixed(1)), h: Number(r.height.toFixed(1)) }
        })
      return {
        sidebarWidth: Number(sRect.width.toFixed(1)),
        containerRight: Number(cRect.right.toFixed(1)),
        sidebarRight: Number(sRect.right.toFixed(1)),
        buttons: btns,
        previewAlignCount: previewAlignButtons.length,
      }
    })()`)
    assert(alignGeometry.sidebarWidth <= 265, 'Sidebar should have shrunk to minimum ~248px', alignGeometry)
    assert(alignGeometry.buttons.length === 6, 'Expected 6 text align buttons', alignGeometry)
    for (const btn of alignGeometry.buttons) {
      assert(!btn.clippedRight && btn.width >= 16, `Align button clipped or zero-width: ${btn.label}`, alignGeometry)
    }
    report.checks.investigation26a.afterSidebarResize = await assertTimelineCanvasesPaintedOnScreen(cdp, '06-after-sidebar-resize')
    report.screenshots.narrowSidebarAlign = await saveFullScreenshot(cdp, path.join(outDir, '06-narrow-sidebar-align.png'))
    report.checks.narrowSidebarAlign = { passed: true, ...alignGeometry }

    // ------------------------------------------------------------------
    // 8. #20 Subtitle DraftNumberField: no commit per keystroke, Esc cancels, Enter commits once
    // ------------------------------------------------------------------
    await clickTimelineItem(cdp, 'sub-1')
    await clickTestId(cdp, 'clip-tab-content')
    await waitFor('subtitle cue start input', () =>
      cdp.evalValue(`Boolean(document.getElementById('cue-cue-1-start'))`),
    )
    const revBeforeDraft = await me.revision()
    await me.write('#cue-cue-1-start', '0.75')
    await sleep(300)
    const revWhileTyping = await me.revision()
    assert(revWhileTyping === revBeforeDraft, 'DraftNumberField must not commit while typing', { revBeforeDraft, revWhileTyping })

    await me.escape()
    await sleep(250)
    const afterEscVal = await cdp.evalValue(`document.getElementById('cue-cue-1-start')?.value`)
    const revAfterEsc = await me.revision()
    assert(revAfterEsc === revBeforeDraft, 'Esc must not commit', { revBeforeDraft, revAfterEsc })
    assert(Number(afterEscVal) === 0.5, 'Esc must restore original value 0.5', afterEscVal)

    await me.type('#cue-cue-1-start', '0.8')
    await waitFor('single commit after Enter', async () => (await me.revision()) > revBeforeDraft)
    await sleep(350)
    const revAfterEnter = await me.revision()
    assert(revAfterEnter === revBeforeDraft + 1, 'Enter must commit exactly ONCE', { revBeforeDraft, revAfterEnter })
    const cueInputClip = await cdp.evalValue(`(() => {
      const endInput = document.getElementById('cue-cue-1-end')
      let sidebar = endInput
      while (sidebar && !sidebar.querySelector('.cursor-col-resize')) sidebar = sidebar.parentElement
      const sRect = sidebar.getBoundingClientRect()
      const eRect = endInput.getBoundingClientRect()
      return { endRight: Number(eRect.right.toFixed(1)), sidebarRight: Number(sRect.right.toFixed(1)), clipped: eRect.right > sRect.right + 0.5 }
    })()`)
    assert(!cueInputClip.clipped, 'Subtitle cue end-time input must not clip at narrow sidebar width', cueInputClip)

    // Also verify Subtitle cue <textarea> uses useTypedText (no per-keystroke commit, Esc reverts, blur commits once)
    const revBeforeTextarea = await me.revision()
    await me.write('[data-testid="properties-clip-panel-host"] textarea', 'Draft typing only')
    await sleep(250)
    const revDuringTextarea = await me.revision()
    assert(revDuringTextarea === revBeforeTextarea, 'Subtitle cue textarea must not commit while typing', { revBeforeTextarea, revDuringTextarea })
    await me.escape()
    await sleep(200)
    const textareaAfterEsc = await cdp.evalValue(`document.querySelector('[data-testid="properties-clip-panel-host"] textarea')?.value`)
    assert(textareaAfterEsc === 'Hello Slice 3B' && (await me.revision()) === revBeforeTextarea, 'Esc must revert subtitle cue textarea without committing', textareaAfterEsc)
    await me.write('[data-testid="properties-clip-panel-host"] textarea', 'Committed on blur')
    await cdp.evalValue(`document.querySelector('[data-testid="properties-clip-panel-host"] textarea')?.blur()`)
    await waitFor('subtitle cue textarea single commit on blur', async () => (await me.revision()) > revBeforeTextarea)
    await sleep(250)
    const revAfterTextareaBlur = await me.revision()
    assert(revAfterTextareaBlur === revBeforeTextarea + 1, 'Subtitle cue textarea blur must commit exactly ONCE', { revBeforeTextarea, revAfterTextareaBlur })

    report.checks.investigation26a.afterSubtitleSelect = await assertTimelineCanvasesPaintedOnScreen(cdp, '07-after-subtitle-select')
    report.screenshots.subtitleDraftInput = await saveFullScreenshot(cdp, path.join(outDir, '07-subtitle-draft-input.png'))
    report.checks.draftInputs = {
      passed: true,
      revBeforeDraft,
      revWhileTyping,
      revAfterEsc,
      revAfterEnter,
      afterEscVal,
      revBeforeTextarea,
      revDuringTextarea,
      revAfterTextareaBlur,
    }

    // ------------------------------------------------------------------
    // 9. #14, #17, #18, #19, #4 Color workspace
    // ------------------------------------------------------------------
    await clickTestId(cdp, 'workspace-tab-color')
    await waitFor('color timeline navigator', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-testid="color-timeline-navigator"]'))`),
    )
    await sleep(500)

    // #14 No clipped "Chan…" label in Color Curves panel, aria-label="Channel" present
    const curvesHeaderCheck = await waitFor('Color Curves channel group', () =>
      cdp.evalValue(`(() => {
        const grp = document.querySelector('[role="group"][aria-label="Channel"]')
        if (!grp) return null
        const header = grp.parentElement
        const headerText = (header?.textContent || '').replace(/\\s+/g, ' ').trim()
        const gRect = grp.getBoundingClientRect()
        const hRect = header.getBoundingClientRect()
        return {
          ariaLabel: grp.getAttribute('aria-label'),
          headerText,
          hasChanLabel: /chan/i.test(headerText),
          groupInsideHeader: gRect.right <= hRect.right + 1,
          buttonCount: grp.querySelectorAll('button').length,
        }
      })()`),
    )
    assert(!curvesHeaderCheck.hasChanLabel, 'Color dock Curves header must not render visible "Channel"/"Chan…" label', curvesHeaderCheck)
    assert(curvesHeaderCheck.ariaLabel === 'Channel' && curvesHeaderCheck.buttonCount >= 4, 'Channel group must keep aria-label and channel buttons', curvesHeaderCheck)

    // #17 Exact MM:SS:FF at 2.5s (00:02:15) and unclipped end tick (00:05:00)
    const colorRulerCheck = await cdp.evalValue(`(() => {
      const nav = document.querySelector('[data-testid="color-timeline-navigator"]')
      const nRect = nav.getBoundingClientRect()
      const ticks = [...nav.querySelectorAll('div')]
        .filter((d) => !d.children.length && /^\\d{2}:\\d{2}:\\d{2}$/.test((d.textContent || '').trim()))
        .map((d) => {
          const r = d.getBoundingClientRect()
          return {
            text: d.textContent.trim(),
            left: Number(r.left.toFixed(1)),
            right: Number(r.right.toFixed(1)),
            clippedRight: r.right > nRect.right + 1,
          }
        })
      return { navRight: Number(nRect.right.toFixed(1)), ticks }
    })()`)
    const tickTexts = colorRulerCheck.ticks.map((t) => t.text)
    assert(tickTexts.includes('00:02:15'), 'Color ruler midpoint at 2.5s must be 00:02:15 (not floored 00:00:02)', colorRulerCheck)
    assert(tickTexts.includes('00:05:00'), 'Color ruler end tick must be 00:05:00', colorRulerCheck)
    assert(colorRulerCheck.ticks.every((t) => !t.clippedRight), 'Color ruler end tick must not clip', colorRulerCheck)

    // #18 Shift+click second clip in Color navigator adds it without moving playhead
    await me.click('[data-testid="color-timeline-mini-clip"][aria-label="Trimmed Orange"]')
    await sleep(250)
    const frameBeforeShift = await cdp.evalValue(`window.__m3Presented?.n ?? null`)
    await me.withShift(async () => {
      await me.click('[data-testid="color-timeline-mini-clip"][aria-label="Second Shot"]')
    })
    await sleep(250)
    const shiftSelectionCheck = await cdp.evalValue(`(() => {
      const clips = [...document.querySelectorAll('[data-testid="color-timeline-mini-clip"]')]
      const selected = clips
        .filter((c) => c.className.split(/\\s+/).includes('border-primary'))
        .map((c) => c.getAttribute('aria-label'))
      return { selected, frameAfterShift: window.__m3Presented?.n ?? null }
    })()`)
    assert(
      shiftSelectionCheck.selected.length === 2 &&
        shiftSelectionCheck.selected.includes('Trimmed Orange') &&
        shiftSelectionCheck.selected.includes('Second Shot'),
      'Shift+click in Color navigator must multi-select exactly the two clicked clips',
      shiftSelectionCheck,
    )
    assert(
      shiftSelectionCheck.frameAfterShift === frameBeforeShift,
      'Shift+click in Color navigator must NOT move playhead',
      { frameBeforeShift, frameAfterShift: shiftSelectionCheck.frameAfterShift },
    )

    // #19 Copy/Paste grade toasts
    // Select graded clip alone -> Copy grade -> Shift+select second clip -> Paste grade
    await me.click('[data-testid="color-timeline-mini-clip"][aria-label="Trimmed Orange"]')
    await sleep(200)
    await me.click('button[aria-label="Copy Grade"], button[aria-label="Copy grade"]')
    const copyToast = await waitFor('Grade copied toast', () =>
      cdp.evalValue(`(() => {
        const toasts = [...document.querySelectorAll('[data-sonner-toast]')].map((t) => (t.textContent || '').trim())
        return toasts.find((t) => /grade copied/i.test(t)) || null
      })()`),
    )
    await me.withShift(async () => {
      await me.click('[data-testid="color-timeline-mini-clip"][aria-label="Second Shot"]')
    })
    await sleep(200)
    await me.click('button[aria-label="Paste Grade"], button[aria-label="Paste grade"]')
    const pasteToast = await waitFor('Grade pasted toast', () =>
      cdp.evalValue(`(() => {
        const toasts = [...document.querySelectorAll('[data-sonner-toast]')].map((t) => (t.textContent || '').trim())
        return toasts.find((t) => /grade pasted on 2 clips/i.test(t)) || null
      })()`),
    )
    report.screenshots.colorWorkspace = await saveFullScreenshot(cdp, path.join(outDir, '08-color-workspace.png'))

    // #4 Trimmed filmstrip start tile is bright orange (NOT black leader from floor(1.4s)=1.0s!)
    await clickTestId(cdp, 'color-timeline-mode-filmstrip')
    const trimmedTileStats = await waitFor(
      'trimmed filmstrip start tile non-black',
      () =>
        cdp.evalValue(`(async () => {
          const tile = document.querySelector('[data-testid="color-timeline-film-tile"][data-clip-id="clip-trimmed"]')
          const img = tile?.querySelector('img')
          if (!img || !img.complete || img.naturalWidth === 0) return null
          const c = new OffscreenCanvas(img.naturalWidth, img.naturalHeight)
          const ctx = c.getContext('2d')
          ctx.drawImage(img, 0, 0)
          const d = ctx.getImageData(0, 0, c.width, c.height).data
          let r = 0, g = 0, b = 0, n = c.width * c.height
          for (let i = 0; i < d.length; i += 4) { r += d[i]; g += d[i + 1]; b += d[i + 2] }
          const meanR = r / n, meanG = g / n, meanB = b / n
          const luma = 0.299 * meanR + 0.587 * meanG + 0.114 * meanB
          return { width: c.width, height: c.height, meanR: Number(meanR.toFixed(1)), meanG: Number(meanG.toFixed(1)), meanB: Number(meanB.toFixed(1)), luma: Number(luma.toFixed(1)) }
        })()`),
      20000,
    )
    assert(
      trimmedTileStats.luma > 50 && trimmedTileStats.meanR > 120,
      'Trimmed clip start filmstrip tile must show bright orange frame at 1.4s, not black leader at 1.0s',
      trimmedTileStats,
    )
    report.screenshots.colorFilmstripTile = await saveFullScreenshot(cdp, path.join(outDir, '09-color-filmstrip-trimmed-tile.png'))
    report.checks.colorWorkspace = {
      passed: true,
      curvesHeaderCheck,
      colorRulerCheck,
      shiftSelectionCheck,
      copyToast,
      pasteToast,
      trimmedTileStats,
    }

    // ------------------------------------------------------------------
    // 10. #3 Save from inside PURE BLUE nested comp -> cover rendered from ROOT timeline!
    // ------------------------------------------------------------------
    await clickTestId(cdp, 'workspace-tab-edit')
    await waitFor('Edit timeline visible', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-timeline-item][data-item-id="comp-item-1"]'))`),
    )
    await clickTimelineItem(cdp, 'comp-item-1', true)
    await waitFor('inside nested composition comp-nested', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-timeline-item][data-item-id="cn-blue-bg"]'))`),
    )
    // Make a real edit inside the nested comp so contentChanged is true before Save
    await clickTimelineItem(cdp, 'cn-blue-bg')
    await clickTestId(cdp, 'clip-tab-transform')
    await sleep(250)
    const revBeforeNestedEdit = await me.revision()
    const posXSelector = await me.field('Position', 0)
    await me.type(posXSelector, '12')
    await waitFor('nested comp edit committed', async () => (await me.revision()) > revBeforeNestedEdit)
    await sleep(200)
    await clickTestId(cdp, 'toolbar-save-btn')

    const projectDir = path.join(workspaceDir, 'projects', PROJECT_ID)
    const coverPath = await waitFor(
      'project cover written to disk',
      () => {
        for (const name of ['thumbnail.jpg', 'thumbnail.jpeg', 'thumbnail.png', 'thumbnail.webp']) {
          const candidate = path.join(projectDir, name)
          if (fs.existsSync(candidate) && fs.statSync(candidate).size > 200) return candidate
        }
        return null
      },
      20000,
    )
    const coverCopy = path.join(outDir, `10-project-cover-from-root${path.extname(coverPath)}`)
    fs.copyFileSync(coverPath, coverCopy)
    const coverRgb = await analyzeImageFileRgb(cdp, coverCopy)
    // Nested comp is pure blue (#0022ff: meanR~0, meanG~34, meanB~255).
    // Root timeline at 1/3 duration (frame 50) is bright warm orange (#ff9800: meanR>150, meanB<100).
    assert(
      coverRgb.meanR > coverRgb.meanB + 40,
      'Project cover saved from inside pure-blue nested comp must render the warm orange ROOT timeline',
      coverRgb,
    )
    report.screenshots.projectCover = coverCopy
    report.checks.projectCoverFromRoot = { passed: true, coverRgb }
    },
  })

  return report
}

async function runInvestigation26b(outDir, scratchDir) {
  const workspaceDir = path.join(scratchDir, 'workspace-example')
  const userDataDir = path.join(scratchDir, 'profile-example')
  const cacheDir = path.join(scratchDir, 'cache-example')
  fs.mkdirSync(workspaceDir, { recursive: true })
  fs.mkdirSync(userDataDir, { recursive: true })
  fs.mkdirSync(cacheDir, { recursive: true })

  // Copy example library into isolated scratch workspace
  fs.cpSync(path.join(EXAMPLE_LIB_DIR, 'media'), path.join(workspaceDir, 'media'), { recursive: true })
  fs.cpSync(
    path.join(EXAMPLE_LIB_DIR, 'projects', EXAMPLE_PROJECT_ID),
    path.join(workspaceDir, 'projects', EXAMPLE_PROJECT_ID),
    { recursive: true },
  )

  const metrics = { skipped: false }
  await withElectronSession({
    userDataDir,
    workspaceDir,
    cacheDir,
    outDir,
    run: async (cdp, liveLogPath) => {
    await openProjectFromDashboard(cdp, EXAMPLE_PROJECT_ID)
    await waitForEditorReady(cdp, liveLogPath)
    await sleep(600)

    // Switch to Motion workspace
    await clickTestId(cdp, 'workspace-tab-motion')
    await waitFor('Motion workspace layers visible', () =>
      cdp.evalValue(`document.querySelectorAll('[data-testid^="motion-layer-name-cell-"]').length > 0`),
    )
    await sleep(400)

    // Wait for Motion's initial auto-opened composition to settle first so we measure entering Terminal cleanly
    await waitFor('Motion initial preview ready', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-engine-preview] canvas') && window.__m3Presented)`),
      15000,
    )
    await sleep(300)

    // Step A: Open Asking (set-terminal) from Media Library
    const askingRect = await waitFor('Asking composition card in Motion', () =>
      cdp.evalValue(`(() => {
        const el = document.querySelector('[data-composition-id="set-terminal"]')
        if (!el) return null
        el.scrollIntoView({ block: 'center' })
        const r = el.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )
    await cdp.click(askingRect.x, askingRect.y, 1)
    await sleep(40)
    await cdp.click(askingRect.x, askingRect.y, 2)
    await waitFor('Asking composition layers visible (Terminal layer)', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-testid="motion-layer-name-cell-set-terminal-0"]'))`),
      10000,
    )
    await waitFor('Asking preview ready before entering Terminal', () =>
      cdp.evalValue(`Boolean(document.querySelector('[data-engine-preview] canvas') && window.__m3Presented)`),
      15000,
    )
    await sleep(250)

    // Step B: Actually double-click into Terminal (terminal) from the Media Library compositions list!
    const liveLogLinesBefore = fs.existsSync(liveLogPath)
      ? fs.readFileSync(liveLogPath, 'utf8').trim().split('\n').length
      : 0
    const terminalCard = await waitFor('Terminal composition card in Media Library', () =>
      cdp.evalValue(`(() => {
        const el = document.querySelector('[data-composition-id="terminal"]')
        if (!el) return null
        el.scrollIntoView({ block: 'center', behavior: 'instant' })
        const r = el.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )

    const t0 = Date.now()
    await cdp.click(terminalCard.x, terminalCard.y, 1)
    await sleep(40)
    await cdp.click(terminalCard.x, terminalCard.y, 2)

    const samples = []
    let firstNonBlackMs = null
    let enteredTerminalMs = null
    let sawLoadingOverlay = false
    for (let i = 0; i < 65; i++) {
      await sleep(100)
      const elapsedMs = Date.now() - t0
      const probe = await cdp.evalValue(`(() => {
        const inTerminal = Boolean(document.querySelector('[data-testid="motion-layer-name-cell-terminal-0"]'))
        const headerText = [...document.querySelectorAll('h2')].map((h) => (h.textContent || '').trim()).join(' | ')
        const loadingOverlay = document.body.textContent.includes('Loading compound clip')
        const presented = window.__m3Presented ? { n: window.__m3Presented.n, ok: window.__m3Presented.ok } : null
        const canvas = document.querySelector('[data-engine-preview] canvas')
        const r = canvas ? canvas.getBoundingClientRect() : null
        return {
          inTerminal,
          headerText,
          loadingOverlay,
          presented,
          rect: r && r.width > 32 ? { x: r.left, y: r.top, width: r.width, height: r.height, winW: innerWidth, winH: innerHeight } : null,
        }
      })()`)
      if (enteredTerminalMs === null && probe.inTerminal) enteredTerminalMs = elapsedMs
      if (probe.loadingOverlay) sawLoadingOverlay = true

      let meanLuma = null
      if (probe.rect) {
        try {
          const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
          meanLuma = await cdp.evalValue(`(async () => {
            const bin = atob(${JSON.stringify(shot.data)})
            const u8 = new Uint8Array(bin.length)
            for (let k = 0; k < bin.length; k++) u8[k] = bin.charCodeAt(k)
            const bmp = await createImageBitmap(new Blob([u8], { type: 'image/png' }))
            const sx = ${probe.rect.x} * (bmp.width / ${probe.rect.winW})
            const sy = ${probe.rect.y} * (bmp.height / ${probe.rect.winH})
            const sw = ${probe.rect.width} * (bmp.width / ${probe.rect.winW})
            const sh = ${probe.rect.height} * (bmp.height / ${probe.rect.winH})
            const c = new OffscreenCanvas(64, 36)
            const ctx = c.getContext('2d')
            ctx.drawImage(bmp, sx, sy, sw, sh, 0, 0, 64, 36)
            bmp.close()
            const d = ctx.getImageData(0, 0, 64, 36).data
            let sum = 0
            for (let k = 0; k < d.length; k += 4) sum += 0.299 * d[k] + 0.587 * d[k + 1] + 0.114 * d[k + 2]
            return Number((sum / (64 * 36)).toFixed(1))
          })()`)
        } catch {}
      }

      if (firstNonBlackMs === null && probe.inTerminal && meanLuma !== null && meanLuma > 10) {
        firstNonBlackMs = elapsedMs
      }
      samples.push({ elapsedMs, inTerminal: probe.inTerminal, loadingOverlay: probe.loadingOverlay, presented: probe.presented, meanLuma })
      if (enteredTerminalMs !== null && firstNonBlackMs !== null && elapsedMs > firstNonBlackMs + 400) {
        break
      }
    }

    const openEvents = fs.existsSync(liveLogPath)
      ? fs
          .readFileSync(liveLogPath, 'utf8')
          .trim()
          .split('\n')
          .slice(liveLogLinesBefore)
          .map((line) => {
            try { return JSON.parse(line) } catch { return null }
          })
          .filter((e) => e && (e.ev === 'open.start' || e.ev === 'open.ok' || e.ev === 'ready' || e.ev === 'cmd.seek'))
      : []

    assert(enteredTerminalMs !== null, 'Must actually enter Terminal composition (terminal-0 visible)', samples.slice(0, 10))
    assert(!sawLoadingOverlay, 'Opening Terminal in Motion must not leave stale Loading compound clip skim overlay over preview', samples.slice(0, 10))
    assert(firstNonBlackMs !== null && firstNonBlackMs < 6000, 'Terminal composition preview must present non-black content', { enteredTerminalMs, firstNonBlackMs, samples: samples.slice(-10) })
    const screenshot = await saveFullScreenshot(cdp, path.join(outDir, '11-terminal-motion-26b.png'))
    const blackSamplesAfterEnter = samples.filter(
      (s) => enteredTerminalMs !== null && s.elapsedMs >= enteredTerminalMs && s.meanLuma !== null && s.meanLuma <= 10,
    )
    Object.assign(metrics, {
      enteredTerminalMs,
      firstNonBlackMs,
      sawLoadingOverlay,
      blackSampleCountAfterEnter: blackSamplesAfterEnter.length,
      maxBlackDurationMs: blackSamplesAfterEnter.length * 100,
      engineOpenBreakdown: openEvents,
      sampleCount: samples.length,
      samples: samples.slice(0, 20),
      screenshot,
    })
    },
  })
  return metrics
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2), 'editor-e2e-ui-polish')
  assertBuiltArtifacts()
  fs.mkdirSync(outDir, { recursive: true })
  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-ui-polish-'))
  try {
    const mainReport = await runMainPolishChecks(outDir, scratchDir)
    const inv26b = await runInvestigation26b(outDir, scratchDir)
    const fullReport = {
      passed: true,
      outDir,
      ...mainReport,
      investigation26b: inv26b,
    }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(fullReport, null, 2))
    console.log(JSON.stringify(fullReport, null, 2))
  } finally {
    cleanupScratchDir(scratchDir)
  }
}

main().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
