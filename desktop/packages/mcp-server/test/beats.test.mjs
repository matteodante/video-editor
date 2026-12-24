// The `beats` tool over a stand-in for `editor beats`; the analysis itself is tested in `editor-engine`.
import assert from 'node:assert/strict'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { findBeatModel } from '../src/beat-model.mjs'
import { handleToolCall, resolveEditorCliBin } from '../src/tools.mjs'

/** Two beats a second in bars of three, from 0.5 s: the bars start at 0.5 s, 2 s, 3.5 s and so on. */
const WALTZ = {
  bpm: 120, beatsPerBar: 3, beatSeconds: 0.5, firstDownbeatSeconds: 0.5, downbeatConfidence: 0.95, driftSeconds: 0, steady: true,
  beats: Array.from({ length: 30 }, (_, n) => 0.5 + n * 0.5),
  bars: Array.from({ length: 10 }, (_, n) => 0.5 + n * 1.5),
  strengths: Array.from({ length: 30 }, (_, n) => (n % 3 === 0 ? 0.95 : n % 3 === 1 ? 0.45 : 0.25)),
}

/** Runs `fn` with a project whose clip plays the song from second 4 on frame 100, and an engine that heard `heard`. */
async function withSong(heard, fn) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-beats-'))
  const saved = { ...process.env }
  try {
    const files = { song: path.join(dir, 'song.wav'), project: path.join(dir, 'project.json'), asked: path.join(dir, 'asked.json') }
    const engine = path.join(dir, 'engine.mjs')
    const runtime = path.join(dir, 'runtime.lib')
    await fs.writeFile(
      engine,
      `#!/usr/bin/env node
import { spawnSync } from 'node:child_process'
import { writeFileSync } from 'node:fs'
const args = process.argv.slice(2)
if (args[0] !== 'beats') process.exit(spawnSync(${JSON.stringify(resolveEditorCliBin())}, args, { stdio: 'inherit' }).status)
writeFileSync(${JSON.stringify(files.asked)}, JSON.stringify(args))
console.log(${JSON.stringify(JSON.stringify(heard))})
`,
      { mode: 0o755 },
    )
    await fs.mkdir(path.join(dir, 'models/beat-this-small'), { recursive: true })
    await fs.writeFile(runtime, '')
    await fs.writeFile(files.song, '')
    const item = {
      id: 'music', trackId: 'a0', type: 'audio', mediaId: 'm0', from: 100, durationInFrames: 90, sourceStart: 120, sourceDuration: 900,
      sourceFps: 30, speed: 1,
    }
    await fs.writeFile(
      files.project,
      JSON.stringify({
        schemaVersion: '2.1', id: 'p', name: 'p', revision: 1, metadata: { width: 1920, height: 1080, fps: 30 },
        media: { m0: files.song },
        timeline: {
          tracks: [{ id: 'a0', kind: 'audio', visible: true, muted: false, solo: false, order: 0, items: [] }],
          items: [item],
          markers: [],
        },
      }),
    )
    Object.assign(process.env, { EDITOR_CLI_BIN: engine, EDITOR_MODELS_DIR: path.join(dir, 'models'), EDITOR_ONNXRUNTIME_PATH: runtime })
    const beats = async (args) => JSON.parse((await handleToolCall('beats', args)).content[0].text)
    const markers = async () => JSON.parse(await fs.readFile(files.project, 'utf8')).timeline.markers
    await fn({ ...files, beats, markers })
  } finally {
    for (const key of ['EDITOR_CLI_BIN', 'EDITOR_MODELS_DIR', 'EDITOR_ONNXRUNTIME_PATH']) {
      if (saved[key] === undefined) delete process.env[key]
      else process.env[key] = saved[key]
    }
    await fs.rm(dir, { recursive: true, force: true })
  }
}

test('a trimmed clip gets the beats and bars it plays, marked in two colours', async () => {
  await withSong(WALTZ, async ({ project, beats, markers }) => {
    const call = { projectPath: project, clipId: 'music', writeMarkers: true }
    const found = await beats({ ...call, baseRevision: 1 })
    assert.deepEqual(found, {
      bpm: 120, beatsPerBar: 3, beatSeconds: 0.5, firstDownbeatSeconds: 0.5, downbeatConfidence: 0.95, driftSeconds: 0, steady: true,
      fps: 30,
      beatFrames: [100, 115, 130, 145, 160, 175],
      beatStrengths: [0.45, 0.25, 0.95, 0.45, 0.25, 0.95],
      barFrames: [130, 175],
      markersWritten: 6,
      revision: 2,
    })
    const written = await markers()
    assert.deepEqual(written.map((marker) => marker.frame), found.beatFrames)
    const colours = new Map(written.map((marker) => [marker.frame, marker.color]))
    assert.equal(colours.get(130), colours.get(175))
    assert.notEqual(colours.get(130), colours.get(100))

    assert.equal((await beats(call)).markersWritten, 0, 'a frame with a marker keeps it')
    await assert.rejects(beats({ ...call, baseRevision: 1 }), (error) => error?.code === 'REVISION_CONFLICT')
  })
})

test('a project at 59.94 counts frames at 60000/1001 a second, as the app does', async () => {
  const late = 500.50867
  assert.notEqual(Math.round(late * 59.94), Math.round((late * 60000) / 1001), 'a beat that tells the two apart')
  await withSong({ ...WALTZ, beats: [late], bars: [] }, async ({ song, beats }) => {
    assert.deepEqual((await beats({ mediaPath: song, fps: 59.94 })).beatFrames, [Math.round((late * 60000) / 1001)])
  })
})

test('a clip played backwards at double speed gets its beats from its end', async () => {
  await withSong(WALTZ, async ({ project, beats }) => {
    const doc = JSON.parse(await fs.readFile(project, 'utf8'))
    Object.assign(doc.timeline.items[0], { isReversed: true, speed: 2, durationInFrames: 45 })
    await fs.writeFile(project, JSON.stringify(doc))
    const { beatFrames, beatStrengths, barFrames } = await beats({ projectPath: project, clipId: 'music' })
    assert.deepEqual(beatFrames, [100, 108, 115, 123, 130, 138])
    assert.deepEqual(barFrames, [108, 130])
    // Reversed playback flips beat order: strongest beats stay aligned with frames 108 and 130.
    assert.deepEqual(beatStrengths, [0.45, 0.95, 0.25, 0.45, 0.95, 0.25])
  })
})

test('a reversed clip without a source end plays back from where the engine ends it', async () => {
  await withSong(WALTZ, async ({ project, beats }) => {
    const doc = JSON.parse(await fs.readFile(project, 'utf8'))
    Object.assign(doc.timeline.items[0], { isReversed: true, speed: 0.57, durationInFrames: 1700 })
    await fs.writeFile(project, JSON.stringify(doc))
    // 1700 frames at 0.57 are 968.99… source frames in floating point, which the app and the engine floor to 968.
    const end = (120 + 968) / 30
    const played = WALTZ.beats.map((time) => Math.round(100 + ((end - time) * 30) / 0.57)).filter((frame) => frame < 1800)
    assert.deepEqual((await beats({ projectPath: project, clipId: 'music' })).beatFrames, played.toSorted((a, b) => a - b))
  })
})

test('only the bars are marked when asked, with the label and the colour asked for', async () => {
  await withSong(WALTZ, async ({ project, beats, markers }) => {
    await beats({ projectPath: project, clipId: 'music', writeMarkers: true, markAt: 'bars', labelPrefix: 'Drop', color: '#ff5500' })
    assert.deepEqual(
      (await markers()).map(({ frame, label, color }) => ({ frame, label, color })),
      [{ frame: 130, label: 'Drop 1', color: '#ff5500' }, { frame: 175, label: 'Drop 2', color: '#ff5500' }],
    )
  })
})

test('what is known of the song reaches the engine', async () => {
  await withSong(WALTZ, async ({ song, asked, beats }) => {
    await beats({ mediaPath: song, bpm: 75, firstDownbeat: 0.6, beatsPerBar: 3 })
    const args = JSON.parse(await fs.readFile(asked, 'utf8'))
    assert.deepEqual(args.slice(-6), ['--bpm', '75', '--first-downbeat', '0.6', '--beats-per-bar', '3'])
  })
})

test('a sound without a beat has no tempo and no frames', async () => {
  await withSong(null, async ({ song, beats }) => {
    assert.deepEqual(await beats({ mediaPath: song }), {
      bpm: null,
      fps: 30,
      beatFrames: [],
      beatStrengths: [],
      barFrames: [],
      markersWritten: 0,
    })
  })
})

test('markAt: strong marks only beats at or above the 0.65 strength threshold, including on reversed clips', async () => {
  const accented = {
    ...WALTZ,
    // Beat at 4.5s (frame 115) and 6.0s (frame 160) are strong; 5.0s (bar, frame 130) is soft here.
    strengths: WALTZ.beats.map((t) => (t === 4.5 || t === 6.0 ? 0.9 : 0.3)),
  }
  await withSong(accented, async ({ project, beats, markers }) => {
    const res = await beats({ projectPath: project, clipId: 'music', writeMarkers: true, markAt: 'strong' })
    assert.deepEqual(res.beatFrames, [100, 115, 130, 145, 160, 175])
    assert.deepEqual(res.beatStrengths, [0.3, 0.9, 0.3, 0.3, 0.9, 0.3])
    assert.equal(res.markersWritten, 2)
    assert.deepEqual((await markers()).map((m) => m.frame), [115, 160])
  })
})

test('without the model, or without its runtime, the tool says so', async () => {
  await withSong(WALTZ, async ({ song, beats }) => {
    assert.deepEqual(findBeatModel(), { modelsDir: process.env.EDITOR_MODELS_DIR, runtime: process.env.EDITOR_ONNXRUNTIME_PATH })
    await fs.rm(process.env.EDITOR_ONNXRUNTIME_PATH)
    await assert.rejects(beats({ mediaPath: song }), /beat model is not installed/)
  })
})

test('a clip inside a composition hints compositionId when omitted and marks the composition when passed', async () => {
  await withSong(WALTZ, async ({ project, beats }) => {
    const doc = JSON.parse(await fs.readFile(project, 'utf8'))
    doc.timeline.compositions = [
      {
        id: 'comp-music',
        name: 'Music Comp',
        width: 1920,
        height: 1080,
        fps: 30,
        durationInFrames: 200,
        tracks: [{ id: 'ca0', kind: 'audio', visible: true, muted: false, solo: false, order: 0, items: [] }],
        items: [{ ...doc.timeline.items[0], id: 'nested-music', trackId: 'ca0' }],
        markers: [],
      },
    ]
    await fs.writeFile(project, JSON.stringify(doc))

    await assert.rejects(
      beats({ projectPath: project, clipId: 'nested-music' }),
      (err) =>
        err?.message?.includes('it is in composition `comp-music`: pass `compositionId`') &&
        err?.details?.compositionId === 'comp-music',
    )
    await assert.rejects(
      beats({ projectPath: project, clipId: 'music', compositionId: 'comp-music' }),
      (err) =>
        err?.message?.includes('it is in the main timeline: omit `compositionId`') &&
        err?.details?.compositionId === null,
    )

    const found = await beats({ projectPath: project, clipId: 'nested-music', compositionId: 'comp-music', writeMarkers: true })
    assert.equal(found.markersWritten, 6)
    const after = JSON.parse(await fs.readFile(project, 'utf8'))
    assert.equal((after.timeline.markers ?? []).length, 0)
    assert.equal(after.timeline.compositions[0].markers.length, 6)
  })
})

test('beats with writeMarkers: true warns when .project-open.json names a live PID', async () => {
  await withSong(WALTZ, async ({ project, beats }) => {
    const markerPath = path.join(path.dirname(project), '.project-open.json')
    await fs.writeFile(markerPath, JSON.stringify({ pid: process.pid, projectId: 'p', openedAt: Date.now() }))

    // Read-only beats analysis emits no open-project warning.
    const readOnly = await beats({ projectPath: project, clipId: 'music' })
    assert.equal(readOnly.warnings, undefined)

    // Writing markers while open succeeds and includes the open-project warning.
    const written = await beats({ projectPath: project, clipId: 'music', writeMarkers: true })
    assert.equal(written.markersWritten, 6)
    assert.ok(
      written.warnings?.some((w) => w.includes('currently open in the desktop app') && w.includes(`PID ${process.pid}`)),
      `expected open-project warning on beats writeMarkers, got ${JSON.stringify(written.warnings)}`,
    )
  })
})
