import assert from 'node:assert/strict'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { fitBeatGrid, gridTimes } from '../src/beats.mjs'
import { handleToolCall } from '../src/tools.mjs'

const RATE = 16000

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
    assert.equal(result.grid.barFrames.length, expected.length)
    const { markers } = JSON.parse(await fs.readFile(projectPath, 'utf8')).timeline
    assert.deepEqual(markers.map((m) => m.label), ['Bar 1', 'Bar 2', 'Bar 3'])
    markers.forEach((m, i) => assert.ok(Math.abs(m.frame - expected[i]) <= 1, `${m.frame}`))
    await assert.rejects(call({ bpm: 20 }), /`bpm` must be a number from 40 to 220/)
  } finally {
    await fs.rm(dir, { recursive: true, force: true })
  }
})
