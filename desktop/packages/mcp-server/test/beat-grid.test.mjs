import assert from 'node:assert/strict'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { findBeatModel } from '../src/beat-model.mjs'
import { detectBeatsFromFile, fitBeatGrid, gridTimes } from '../src/beats.mjs'
import { handleToolCall } from '../src/tools.mjs'

const RATE = 16000
// The synthetic songs here are for the arithmetic; the model itself is tested in `editor-engine/src/beats.rs`.
process.env.EDITOR_MODELS_DIR = path.join(os.tmpdir(), 'editor-no-models')

/** A kick on every beat, louder on the first of each bar, and a hat between beats. `endBpm` speeds the song up. */
function song({ bpm, first, seconds, endBpm = bpm, beatsPerBar = 4 }) {
  const samples = new Float32Array(seconds * RATE)
  const hit = (time, hz, level) => {
    const start = Math.round(time * RATE)
    for (let i = 0; i < 0.08 * RATE && start + i < samples.length; i += 1) {
      if (start + i >= 0) samples[start + i] += level * Math.exp(-i / (0.02 * RATE)) * Math.sin((2 * Math.PI * hz * i) / RATE)
    }
  }
  let time = first
  for (let beat = 0; time < seconds; beat += 1) {
    const length = 60 / (bpm + ((endBpm - bpm) * time) / seconds)
    hit(time, 70, beat % beatsPerBar === 0 ? 0.9 : 0.5)
    hit(time + length / 2, 5000, 0.15)
    time += length
  }
  return samples
}

function wav16(samples) {
  const data = Buffer.alloc(samples.length * 2)
  samples.forEach((value, i) => data.writeInt16LE(Math.round(Math.max(-1, Math.min(1, value)) * 32767), i * 2))
  const head = Buffer.alloc(44)
  head.write('RIFF', 0)
  head.writeUInt32LE(36 + data.length, 4)
  head.write('WAVEfmt ', 8)
  head.writeUInt32LE(16, 16)
  head.writeUInt16LE(1, 20)
  head.writeUInt16LE(1, 22)
  head.writeUInt32LE(RATE, 24)
  head.writeUInt32LE(RATE * 2, 28)
  head.writeUInt16LE(2, 32)
  head.writeUInt16LE(16, 34)
  head.write('data', 36)
  head.writeUInt32LE(data.length, 40)
  return Buffer.concat([head, data])
}

for (const known of [
  { bpm: 128, first: 0.37, seconds: 60 },
  { bpm: 97.5, first: 1.2, seconds: 45 },
  { bpm: 140, first: 0.1, seconds: 150 },
  { bpm: 174, first: 0.25, seconds: 60, beatsPerBar: 3, hint: 172 },
]) {
  test(`the last bar of a ${known.bpm} BPM song is still on the grid`, () => {
    const grid = fitBeatGrid(song(known), RATE, { beatsPerBar: known.beatsPerBar, bpm: known.hint })
    const bar = ((known.beatsPerBar ?? 4) * 60) / known.bpm
    const truth = Array.from({ length: Math.ceil((known.seconds - known.first) / bar) }, (_, n) => known.first + n * bar)
    const bars = gridTimes(grid, known.seconds, grid.beatsPerBar)
    assert.equal(bars.length, truth.length)
    const worst = Math.max(...bars.map((time, n) => Math.abs(time - truth[n])))
    assert.ok(worst < 0.02, `${worst} s off`)
    assert.ok(grid.downbeatConfidence > 0.2, `${grid.downbeatConfidence}`)
    assert.ok(grid.driftSeconds < 0.01, `${grid.driftSeconds}`)
  })
}

test('a song that speeds up is reported as straying from the grid', () => {
  const grid = fitBeatGrid(song({ bpm: 120, endBpm: 123, first: 0.2, seconds: 120 }), RATE)
  assert.ok(grid.driftSeconds > 0.1, `${grid.driftSeconds}`)
})

test('what is known of the song wins over the guess', () => {
  const samples = song({ bpm: 150, first: 0.2, seconds: 60 })
  assert.ok(Math.abs(fitBeatGrid(samples, RATE, { bpm: 75 }).bpm - 75) < 0.1)
  const grid = fitBeatGrid(samples, RATE, { firstDownbeat: 0.2 + 5 * 0.4 })
  assert.ok(Math.abs(grid.firstDownbeatSeconds - 0.6) < 0.01, `${grid.firstDownbeatSeconds}`)
  assert.equal(grid.downbeatConfidence, 1)
})

test('duplicate beat timestamps do not hang or produce a non-finite tempo', () => {
  const samples = song({ bpm: 120, first: 0.2, seconds: 10 })
  assert.equal(fitBeatGrid(samples, RATE, { heard: { beats: [1, 1, 1, 1], downbeats: [1] } }), null)
  const mixed = fitBeatGrid(samples, RATE, { heard: { beats: [1, 1, 1, 1, 1.5], downbeats: [1] } })
  assert.ok(mixed === null || Number.isFinite(mixed.bpm))
})

test('passing half the tempo still fits the grid when the model heard double speed', () => {
  const samples = song({ bpm: 75, first: 0.3, seconds: 60, beatsPerBar: 3 })
  const beats = Array.from({ length: 148 }, (_, n) => 0.3 + n * (60 / 150))
  const heard = { beats, downbeats: beats.filter((_, n) => n % 3 === 0) }
  const grid = fitBeatGrid(samples, RATE, { heard, bpm: 75 })
  assert.ok(Math.abs(grid.bpm - 75) < 0.05, `${grid.bpm}`)
  assert.equal(grid.steady, true)
  assert.ok(grid.driftSeconds < 0.02, `${grid.driftSeconds}`)
})

test('the beats a model heard give the bar, the meter and the tempo, and the sound the exact time', () => {
  // A waltz whose loudest kick is on the second beat, so the bass alone starts the bar there.
  const beat = 60 / 150
  const samples = song({ bpm: 150, first: 0.213 - beat, seconds: 60, beatsPerBar: 3 })
  const beats = Array.from({ length: 149 }, (_, n) => 0.213 + n * beat)
  // As a model hears them: in steps of 20 ms, with one missed, one added and one wrong bar.
  const step = (time) => Math.round(time / 0.02) * 0.02
  const heard = {
    beats: [...beats.filter((_, n) => n !== 40), 30.1].sort((a, b) => a - b).map(step),
    downbeats: beats.filter((_, n) => n % 3 === 1 || n === 5).map(step),
  }
  const grid = fitBeatGrid(samples, RATE, { heard })
  assert.ok(Math.abs(grid.bpm - 150) < 0.02, `${grid.bpm}`)
  assert.equal(grid.beatsPerBar, 3)
  assert.ok(Math.abs(grid.firstDownbeatSeconds - (0.213 + beat)) < 0.01, `${grid.firstDownbeatSeconds}`)
  assert.ok(grid.downbeatConfidence > 0.9, `${grid.downbeatConfidence}`)
  assert.equal(grid.steady, true)
})

test('the bars of a song that speeds up are the ones heard, not the ones of its grid', async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-heard-'))
  try {
    const file = path.join(dir, 'song.wav')
    await fs.writeFile(file, wav16(song({ bpm: 120, endBpm: 132, first: 0.2, seconds: 60 })))
    const beats = [0.2]
    while (beats.at(-1) < 59) beats.push(beats.at(-1) + 60 / (120 + (12 * beats.at(-1)) / 60))
    const heard = { beats, downbeats: beats.filter((_, n) => n % 4 === 0) }
    const found = await detectBeatsFromFile(file, { heard })
    assert.equal(found.grid.steady, false)
    assert.deepEqual(found.barTimes, heard.downbeats)
    assert.deepEqual(found.beatTimes, heard.beats)
    const described = await detectBeatsFromFile(file, { heard, bpm: 126 })
    assert.deepEqual(described.beatTimes, gridTimes(described.grid, 60))
  } finally {
    await fs.rm(dir, { recursive: true, force: true })
  }
})

test('the beat model counts as installed only with its runtime', async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-model-'))
  try {
    const env = { EDITOR_MODELS_DIR: path.join(dir, 'models'), EDITOR_ONNXRUNTIME_PATH: path.join(dir, 'runtime.lib') }
    await fs.mkdir(path.join(dir, 'models/beat-this-small'), { recursive: true })
    assert.equal(findBeatModel(env), null)
    await fs.writeFile(env.EDITOR_ONNXRUNTIME_PATH, '')
    assert.deepEqual(findBeatModel(env), { modelsDir: env.EDITOR_MODELS_DIR, runtime: env.EDITOR_ONNXRUNTIME_PATH })
  } finally {
    await fs.rm(dir, { recursive: true, force: true })
  }
})

test('silence has no grid', () => {
  assert.equal(fitBeatGrid(new Float32Array(RATE * 10), RATE), null)
})

test('the tool marks the bars where the trimmed clip plays them', async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-grid-'))
  try {
    const mediaPath = path.join(dir, 'song.wav')
    const projectPath = path.join(dir, 'project.json')
    await fs.writeFile(mediaPath, wav16(song({ bpm: 120, first: 0.5, seconds: 30 })))
    const track = { id: 'a0', kind: 'audio', visible: true, muted: false, solo: false, order: 0, items: [] }
    // The clip starts at frame 100 with the fourth second of the song: bars (0.5 + 2n s) play from 4.5 s on.
    const item = {
      id: 'music', trackId: 'a0', type: 'audio', mediaId: 'm0', from: 100, durationInFrames: 150, sourceStart: 120, sourceDuration: 900,
      sourceFps: 30, speed: 1,
    }
    await fs.writeFile(
      projectPath,
      JSON.stringify({
        schemaVersion: '2.1', id: 'p', name: 'p', revision: 1, metadata: { width: 1920, height: 1080, fps: 30 },
        media: { m0: mediaPath }, timeline: { tracks: [track], items: [item], markers: [] },
      }),
    )
    const call = async (args) => JSON.parse((await handleToolCall('beats', { projectPath, clipId: 'music', ...args })).content[0].text)
    const expected = [115, 175, 235]
    const result = await call({ writeMarkers: true, markAt: 'bars' })
    assert.equal(result.bpm, 120)
    assert.match(result.beatModel, /not installed/)
    assert.equal(result.grid.barFrames.length, expected.length)
    const { markers } = JSON.parse(await fs.readFile(projectPath, 'utf8')).timeline
    assert.deepEqual(markers.map((m) => m.label), ['Bar 1', 'Bar 2', 'Bar 3'])
    markers.forEach((m, i) => assert.ok(Math.abs(m.frame - expected[i]) <= 1, `${m.frame}`))
    await assert.rejects(call({ bpm: 20 }), /`bpm` must be a number from 40 to 220/)
  } finally {
    await fs.rm(dir, { recursive: true, force: true })
  }
})

test('invalid beats parameters fail before invoking the beat model', async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-beat-validate-'))
  const prevModels = process.env.EDITOR_MODELS_DIR
  const prevRuntime = process.env.EDITOR_ONNXRUNTIME_PATH
  const prevCli = process.env.EDITOR_CLI_BIN
  try {
    const modelsDir = path.join(dir, 'models')
    const runtime = path.join(dir, 'runtime.lib')
    const marker = path.join(dir, 'ran.txt')
    const fakeCli = path.join(dir, 'fake-cli.mjs')
    const mediaPath = path.join(dir, 'song.wav')
    await fs.mkdir(path.join(modelsDir, 'beat-this-small'), { recursive: true })
    await fs.writeFile(runtime, '')
    await fs.writeFile(mediaPath, wav16(song({ bpm: 120, first: 0.5, seconds: 4 })))
    await fs.writeFile(fakeCli, `#!/usr/bin/env node\nimport fs from 'node:fs'\nfs.writeFileSync(${JSON.stringify(marker)}, 'ran')\nprocess.stdout.write('{"beats":[],"downbeats":[]}')\n`)
    await fs.chmod(fakeCli, 0o755)
    process.env.EDITOR_MODELS_DIR = modelsDir
    process.env.EDITOR_ONNXRUNTIME_PATH = runtime
    process.env.EDITOR_CLI_BIN = fakeCli
    await assert.rejects(handleToolCall('beats', { mediaPath, bpm: 20 }), /`bpm` must be a number from 40 to 220/)
    await assert.rejects(fs.access(marker), /ENOENT/, 'beat-track must not run on invalid bpm')
  } finally {
    process.env.EDITOR_MODELS_DIR = prevModels
    if (prevRuntime === undefined) delete process.env.EDITOR_ONNXRUNTIME_PATH
    else process.env.EDITOR_ONNXRUNTIME_PATH = prevRuntime
    if (prevCli === undefined) delete process.env.EDITOR_CLI_BIN
    else process.env.EDITOR_CLI_BIN = prevCli
    await fs.rm(dir, { recursive: true, force: true })
  }
})
