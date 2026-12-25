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
// Usage: node desktop/scripts/e2e-ui-polish.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import zlib from 'node:zlib'
import {
  assertBuiltArtifacts,
  openProjectFromDashboard,
  runtimeEnv,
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

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-ui-polish-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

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
    { env: runtimeEnv(process.env), stdio: 'pipe' },
  )
}

async function saveFullScreenshot(cdp, outPath) {
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  fs.writeFileSync(outPath, Buffer.from(shot.data, 'base64'))
  return outPath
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
  const pngStat = fs.statSync(pngPath)
  const imgMediaDir = path.join(workspaceDir, 'media', 'img-agent')
  fs.mkdirSync(imgMediaDir, { recursive: true })
  fs.writeFileSync(
    path.join(imgMediaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'img-agent',
        storageType: 'path',
        filePath: pngPath,
        fileName: 'badge-alpha.png',
        fileSize: pngStat.size,
        mimeType: 'image/png',
        duration: 0,
        width: 240,
        height: 160,
        fps: 0,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

  // 2. Black-leader video clip (0..1.2s black, 1.2..5.0s vivid orange)
  const leaderMp4 = path.join(fixtureDir, 'black-leader-orange.mp4')
  generateBlackLeaderClip(leaderMp4)
  const leaderStat = fs.statSync(leaderMp4)
  const clipMediaDir = path.join(workspaceDir, 'media', 'clip-leader')
  fs.mkdirSync(clipMediaDir, { recursive: true })
  fs.writeFileSync(
    path.join(clipMediaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'clip-leader',
        storageType: 'path',
        filePath: leaderMp4,
        fileName: 'black-leader-orange.mp4',
        fileSize: leaderStat.size,
        mimeType: 'video/mp4',
        duration: 5,
        width: 320,
        height: 180,
        fps: 30,
        frameRateIsConstant: true,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

  // 3. Tone WAV for waveform check (#26a)
  const wavPath = path.join(fixtureDir, 'tone-440.wav')
  fs.writeFileSync(wavPath, makeToneWav(3.0))
  const wavStat = fs.statSync(wavPath)
  const wavMediaDir = path.join(workspaceDir, 'media', 'audio-tone')
  fs.mkdirSync(wavMediaDir, { recursive: true })
  fs.writeFileSync(
    path.join(wavMediaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'audio-tone',
        storageType: 'path',
        filePath: wavPath,
        fileName: 'tone-440.wav',
        fileSize: wavStat.size,
        mimeType: 'audio/wav',
        duration: 3,
        width: 0,
        height: 0,
        fps: 0,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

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

  const projectDir = path.join(workspaceDir, 'projects', PROJECT_ID)
  fs.mkdirSync(projectDir, { recursive: true })
  fs.writeFileSync(path.join(projectDir, 'project.json'), JSON.stringify(project, null, 2))
  fs.writeFileSync(
    path.join(projectDir, 'media-links.json'),
    JSON.stringify(
      {
        version: '1.0',
        mediaIds: [
          { id: 'img-agent', addedAt: now },
          { id: 'clip-leader', addedAt: now },
          { id: 'audio-tone', addedAt: now },
        ],
      },
      null,
      2,
    ),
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
    await clickButtonByText(cdp, '^cancel$', 'Cancel New Project')
    await sleep(250)

    // ------------------------------------------------------------------
    // Open main polish project
    // ------------------------------------------------------------------
    await openProjectFromDashboard(cdp, PROJECT_ID)
    await waitForEditorReady(cdp, liveLogPath)

    // ------------------------------------------------------------------
    // 2. #26a Initial paint BEFORE ANY SCROLL (ruler, waveform, transitions)
    // ------------------------------------------------------------------
    await sleep(1200)
    const initialPaint = await cdp.evalValue(`(() => {
      const canvases = [...document.querySelectorAll('canvas')]
      const nonEmptyCanvases = []
      for (const c of canvases) {
        const r = c.getBoundingClientRect()
        if (r.width < 10 || r.height < 10) continue
        let nonZero = -1
        try {
          const ctx = c.getContext('2d')
          if (ctx) {
            const img = ctx.getImageData(0, 0, Math.min(c.width, 400), Math.min(c.height, 120)).data
            let count = 0
            for (let i = 3; i < img.length; i += 4) if (img[i] > 10) count++
            nonZero = count
          }
        } catch {}
        const testId = c.closest('[data-testid]')?.getAttribute('data-testid') || c.parentElement?.className?.slice(0, 40) || ''
        const itemId = c.closest('[data-item-id]')?.getAttribute('data-item-id') || null
        nonEmptyCanvases.push({ w: Math.round(r.width), h: Math.round(r.height), nonZero, testId, itemId })
      }
      const rulerLabels = [...document.querySelectorAll('[data-testid="timeline-ruler"] *, [class*="ruler"] *')]
        .filter((el) => !el.children.length && /\\d{2}:\\d{2}/.test((el.textContent || '').trim()))
        .map((el) => el.textContent.trim())
      return {
        canvasCount: nonEmptyCanvases.length,
        audioWaveform: nonEmptyCanvases.filter((c) => c.itemId === 'audio-1'),
        rulerCanvases: nonEmptyCanvases.filter((c) => /ruler/i.test(c.testId) || c.h <= 36),
        rulerLabels: rulerLabels.slice(0, 10),
      }
    })()`)
    report.screenshots.initialPaint26a = await saveFullScreenshot(cdp, path.join(outDir, '02-initial-paint-26a.png'))

    // Also inspect Transitions tab initial thumbnails before scrolling
    await cdp.evalValue(`(() => {
      const btn = [...document.querySelectorAll('button, [role="tab"]')].find((b) => /^transitions$/i.test((b.textContent || '').trim()) || /transitions/i.test(b.getAttribute('aria-label') || ''))
      btn?.click()
    })()`)
    await sleep(600)
    const transitionThumbCheck = await cdp.evalValue(`(() => {
      const cards = [...document.querySelectorAll('[data-testid*="transition"], [draggable="true"]')]
      const canvases = [...document.querySelectorAll('aside canvas, [data-testid*="transition"] canvas, [data-testid*="sidebar"] canvas')]
      let painted = 0
      for (const c of canvases) {
        const r = c.getBoundingClientRect()
        if (r.width < 8 || r.height < 8) continue
        try {
          const ctx = c.getContext('2d')
          if (!ctx) continue
          const d = ctx.getImageData(0, 0, Math.min(c.width, 80), Math.min(c.height, 60)).data
          let nz = 0
          for (let i = 3; i < d.length; i += 4) if (d[i] > 10) nz++
          if (nz > 20) painted++
        } catch {}
      }
      const imgs = [...document.querySelectorAll('img')].filter((i) => i.complete && i.naturalWidth > 0).length
      const svgs = [...document.querySelectorAll('[role="tabpanel"] svg, aside svg')].length
      return { cardCount: cards.length, canvasCount: canvases.length, paintedCanvases: painted, imgs, svgs }
    })()`)
    report.checks.investigation26a = { initialPaint, transitionThumbCheck }
    report.screenshots.transitionsTab26a = await saveFullScreenshot(cdp, path.join(outDir, '02b-transitions-tab-26a.png'))

    // Switch back to Media tab
    await cdp.evalValue(`(() => {
      const btn = [...document.querySelectorAll('button, [role="tab"]')].find((b) => /^media$/i.test((b.textContent || '').trim()) || /^media$/i.test(b.getAttribute('aria-label') || ''))
      btn?.click()
    })()`)
    await sleep(300)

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
    report.screenshots.subtitleDraftInput = await saveFullScreenshot(cdp, path.join(outDir, '07-subtitle-draft-input.png'))
    report.checks.draftInputs = { passed: true, revBeforeDraft, revWhileTyping, revAfterEsc, revAfterEnter, afterEscVal }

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

    // Double-click Asking (set-terminal), then double-click Terminal (terminal) inside it
    const layerRect = await waitFor('Asking composition card or layer in Motion', () =>
      cdp.evalValue(`(() => {
        const el = document.querySelector('[data-testid="motion-layer-name-cell-film-10"]')
          || [...document.querySelectorAll('[data-composition-id="set-terminal"]')][0]
        if (!el) return null
        el.scrollIntoView({ block: 'center' })
        const r = el.getBoundingClientRect()
        return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
      })()`),
    )

    const t0 = Date.now()
    await cdp.click(layerRect.x, layerRect.y, 1)
    await sleep(40)
    await cdp.click(layerRect.x, layerRect.y, 2)

    const samples = []
    let firstNonBlackMs = null
    let enteredTerminalMs = null
    let sawLoadingOverlay = false
    for (let i = 0; i < 65; i++) {
      await sleep(100)
      const elapsedMs = Date.now() - t0
      const probe = await cdp.evalValue(`(() => {
        const inTerminal = Boolean(
          document.querySelector('[data-testid="motion-layer-name-cell-set-terminal-0"]') ||
          document.querySelector('[data-testid="motion-layer-name-cell-terminal-0"]') ||
          [...document.querySelectorAll('[data-testid^="motion-layer-name-cell-"]')].some((el) => /terminal/i.test((el.textContent || '').trim()))
        )
        const loadingOverlay = document.body.textContent.includes('Loading compound clip')
        const presented = window.__m3Presented ? { n: window.__m3Presented.n, ok: window.__m3Presented.ok } : null
        const canvas = document.querySelector('[data-engine-preview] canvas')
        const r = canvas ? canvas.getBoundingClientRect() : null
        return {
          inTerminal,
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

      if (firstNonBlackMs === null && meanLuma !== null && meanLuma > 5) {
        firstNonBlackMs = elapsedMs
      }
      samples.push({ elapsedMs, inTerminal: probe.inTerminal, loadingOverlay: probe.loadingOverlay, presented: probe.presented, meanLuma })
      if (enteredTerminalMs !== null && firstNonBlackMs !== null && elapsedMs > enteredTerminalMs + 800) {
        break
      }
    }

    assert(!sawLoadingOverlay, 'Opening composition in Motion must not leave stale Loading compound clip skim overlay over preview', samples.slice(0, 10))
    const screenshot = await saveFullScreenshot(cdp, path.join(outDir, '11-terminal-motion-26b.png'))
    const blackSamplesAfterEnter = samples.filter(
      (s) => enteredTerminalMs !== null && s.elapsedMs >= enteredTerminalMs && s.meanLuma !== null && s.meanLuma <= 5,
    )
    Object.assign(metrics, {
      enteredTerminalMs,
      firstNonBlackMs,
      sawLoadingOverlay,
      blackSampleCountAfterEnter: blackSamplesAfterEnter.length,
      maxBlackDurationMs: blackSamplesAfterEnter.length * 100,
      sampleCount: samples.length,
      samples: samples.slice(0, 20),
      screenshot,
    })
    },
  })
  return metrics
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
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
