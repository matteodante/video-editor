#!/usr/bin/env node
/**
 * N-API suite for the media viewers and reverse play, against a built native addon and the testsrc2 fixture.
 *
 *   npm --prefix desktop/apps/standalone run build:addon
 *   node --test scripts/media-viewer-addon.test.mjs
 *
 * EDITOR_ADDON overrides the addon path (default desktop/apps/standalone/dist/editor_bridge.node). A release addon
 * checks which FFmpeg it loaded: EDITOR_FFMPEG_LIBDIR defaults to the vendored build next to the repository.
 * Needs a GPU; audio runs headless.
 */
import assert from 'node:assert/strict'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const FIXTURE = path.join(ROOT, 'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
const WAIT_MS = 10_000

const platformDir =
  process.platform === 'darwin' ? 'macos-arm64' : process.platform === 'win32' ? 'windows-x86_64' : 'linux-x86_64'
if (!process.env.EDITOR_FFMPEG_LIBDIR) {
  const vendored = [path.join(ROOT, '..', 'vendor', 'ffmpeg', platformDir), path.join(ROOT, 'vendor', 'ffmpeg', platformDir)]
    .map((dir) => path.join(dir, process.platform === 'win32' ? 'bin' : 'lib'))
    .find((dir) => fs.existsSync(dir))
  if (vendored) process.env.EDITOR_FFMPEG_LIBDIR = vendored
}
process.env.EDITOR_AUDIO_HEADLESS = '1'

const addonPath = process.env.EDITOR_ADDON ?? path.join(ROOT, 'desktop/apps/standalone/dist/editor_bridge.node')
const addon = createRequire(import.meta.url)(addonPath)

const PROGRAM = JSON.stringify({
  schemaVersion: '2.1',
  id: 'p',
  name: 'p',
  metadata: { width: 256, height: 144, fps: 30, backgroundColor: '#000000' },
  timeline: {
    tracks: [{ id: 'track-0', kind: 'video', visible: true, solo: false, order: 0, items: [] }],
    items: [
      {
        id: 'v',
        trackId: 'track-0',
        from: 0,
        durationInFrames: 60,
        type: 'video',
        mediaId: 'm',
        sourceWidth: 256,
        sourceHeight: 144,
        sourceFps: 30,
        sourceStart: 0,
        sourceDuration: 60,
        speed: 1,
        transform: { x: 0, y: 0, width: 256, height: 144, rotation: 0, opacity: 1 },
      },
    ],
    transitions: [],
    keyframes: [],
    compositions: [],
  },
})

function spec(viewportKey, extra = {}) {
  return {
    viewportKey,
    mediaId: 'm',
    path: FIXTURE,
    frames: 60,
    rateNum: 30,
    rateDen: 1,
    width: 256,
    height: 144,
    hasAudio: false,
    renderWidth: 256,
    renderHeight: 144,
    ring: 3,
    ...extra,
  }
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

async function until(what, check) {
  const deadline = Date.now() + WAIT_MS
  for (;;) {
    const value = check()
    if (value) return value
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`)
    await sleep(2)
  }
}

/** Connects a playback, releasing every frame at once and keeping its numbers. */
function collect(playback) {
  const frames = []
  playback.connect((frame) => {
    playback.release(frame.slot, frame.generation)
    frames.push({ n: frame.n, request: frame.request })
  })
  return {
    frames,
    of: (request) => frames.filter((f) => f.request === request).map((f) => f.n),
    first: (request) => until(`a frame for request ${request}`, () => frames.find((f) => f.request === request)),
  }
}

/** close() joins the playback's threads and frees its decoders and leases before it returns. */
function atBaseline(baseline) {
  assert.deepEqual(addon.engineCounts(), baseline)
}

test('openMediaViewer refuses a key that is not a viewer and a malformed spec', () => {
  for (const key of ['program', 'scopes', 'multicam', 'nope']) {
    assert.throws(() => addon.openMediaViewer(spec(key)), /viewer key|unknown viewport key/)
  }
  assert.throws(() => addon.openMediaViewer(spec('source', { frames: 0 })), /at least one frame/)
  assert.throws(() => addon.openMediaViewer(spec('source', { rateDen: 0 })), /frame rate/)
  assert.throws(() => addon.openMediaViewer(spec('source', { ring: 0 })), /ring/)
  assert.throws(() => addon.openMediaViewer(spec('source', { width: 0, height: 0 })), /neither picture nor sound/)
})

test('a source viewer seeks, plays, plays backwards and closes back to the baseline counts', async () => {
  const baseline = addon.engineCounts()
  const viewer = addon.openMediaViewer(spec('source', { renderWidth: 4000, renderHeight: 4000 }))
  const info = viewer.info
  assert.equal(info.width, 256, 'the draw size never exceeds the source')
  assert.equal(info.height, 144)
  assert.equal(info.frames, 60)
  assert.deepEqual([info.rateNum, info.rateDen], [30, 1])
  assert.equal(info.surfaceIds.length, 3)
  assert.equal(info.pixelFormat, 'bgra')
  const sink = collect(viewer)

  viewer.seek(10, 1)
  assert.equal((await sink.first(1)).n, 10)

  viewer.play(50, 2)
  await until('the play to reach the end', () => sink.of(2).includes(59))
  assert.deepEqual(sink.of(2), [50, 51, 52, 53, 54, 55, 56, 57, 58, 59])

  viewer.playReverse(20, 2, 3)
  assert.equal((await sink.first(3)).n, 20, 'a reverse play opens on its start frame')
  assert.equal(viewer.audioTelemetry().reverse, true)
  await until('the reverse play to reach frame 0', () => sink.of(3).includes(0))
  const back = sink.of(3)
  assert.ok(back.every((n, i) => i === 0 || n < back[i - 1]), `only backwards: ${back}`)
  await until('the reverse play to end', () => !viewer.audioTelemetry().reverse)

  viewer.playReverse(59, 1, 4)
  await sink.first(4)
  viewer.stopReverse()
  await until('stopReverse to end it', () => !viewer.audioTelemetry().reverse)
  assert.throws(() => viewer.playReverse(10, 3, 5), /reverse speed/)
  assert.throws(() => viewer.seek(3, 4), /must grow/)

  assert.equal(viewer.ramPreview(0, 20, 6), 6)
  await until('the warm to finish', () => viewer.cacheStatus().cachedFrames >= 20)
  assert.deepEqual(sink.of(6), [], 'a warm fills the cache and presents nothing')
  viewer.close()
  atBaseline(baseline)
})

/** A 2 s stereo 48 kHz WAV of a 440 Hz tone at half scale. */
function writeTone(file) {
  const rate = 48000
  const frames = rate * 2
  const data = Buffer.alloc(44 + frames * 4)
  data.write('RIFF', 0)
  data.writeUInt32LE(36 + frames * 4, 4)
  data.write('WAVEfmt ', 8)
  data.writeUInt32LE(16, 16)
  data.writeUInt16LE(1, 20)
  data.writeUInt16LE(2, 22)
  data.writeUInt32LE(rate, 24)
  data.writeUInt32LE(rate * 4, 28)
  data.writeUInt16LE(4, 32)
  data.writeUInt16LE(16, 34)
  data.write('data', 36)
  data.writeUInt32LE(frames * 4, 40)
  for (let i = 0; i < frames; i += 1) {
    const v = Math.round(Math.sin((i * 440 * 2 * Math.PI) / rate) * 0.5 * 32767)
    data.writeInt16LE(v, 44 + i * 4)
    data.writeInt16LE(v, 46 + i * 4)
  }
  fs.writeFileSync(file, data)
}

test('an audio-only source viewer draws a 2x2 picture, plays the sound backwards and closes back to the baseline', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'media-viewer-audio-'))
  const tone = path.join(dir, 'tone.wav')
  writeTone(tone)
  const baseline = addon.engineCounts()
  const viewer = addon.openMediaViewer(
    spec('source', { path: tone, width: 0, height: 0, hasAudio: true, renderWidth: 2, renderHeight: 2 }),
  )
  assert.deepEqual([viewer.info.width, viewer.info.height, viewer.info.frames], [2, 2, 60])
  assert.equal(addon.engineCounts().decoders, baseline.decoders, 'no video decoder')
  const sink = collect(viewer)
  viewer.playReverse(45, 2, 1)
  assert.equal((await sink.first(1)).n, 45)
  let peak = 0
  while (viewer.audioTelemetry().reverse) {
    peak = Math.max(peak, viewer.audioTelemetry().peakL)
    await sleep(2)
  }
  assert.ok(peak > 0.1, `the reverse play sounds the tone (peak ${peak})`)
  const back = sink.of(1)
  assert.ok(back.length > 2 && back.every((n, i) => i === 0 || n < back[i - 1]), `only backwards: ${back}`)
  viewer.close()
  atBaseline(baseline)
  fs.rmSync(dir, { recursive: true, force: true })
})

test('two trim viewers seek side by side and both close back to the baseline counts', async () => {
  const baseline = addon.engineCounts()
  const trimIn = addon.openMediaViewer(spec('trim-in', { renderWidth: 128, renderHeight: 72 }))
  const trimOut = addon.openMediaViewer(spec('trim-out', { renderWidth: 128, renderHeight: 72 }))
  assert.deepEqual([trimIn.info.width, trimIn.info.height], [128, 72])
  const a = collect(trimIn)
  const b = collect(trimOut)
  for (let k = 0; k < 30; k += 1) {
    trimIn.seek(40 - k, k + 1)
    trimOut.seek(10 + k, k + 1)
    await sleep(16)
  }
  assert.equal((await a.first(30)).n, 11)
  assert.equal((await b.first(30)).n, 39)
  trimIn.close()
  trimOut.close()
  atBaseline(baseline)
})

test('the program playback plays backwards too', async () => {
  const baseline = addon.engineCounts()
  const program = addon.openProject({ project: PROGRAM, media: { m: FIXTURE }, ring: 3 })
  const sink = collect(program)
  program.playReverse(30, 4, 1)
  assert.equal((await sink.first(1)).n, 30)
  await until('the reverse play to reach frame 0', () => sink.of(1).includes(0))
  await until('the reverse play to end', () => !program.audioTelemetry().reverse)
  program.close()
  atBaseline(baseline)
})
