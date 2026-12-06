import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import readline from 'node:readline'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { detectBeats, detectBeatsFromFile, parseWavBuffer } from './beats.mjs'
import { runProjectScript } from './project-ops.mjs'
import { handleToolCall } from './tools.mjs'

const here = path.dirname(fileURLToPath(import.meta.url))
const serverEntry = path.join(here, 'index.mjs')

function buildPulseSamples({ bpm = 120, durationSec = 5.0, sampleRate = 44100 } = {}) {
  const total = Math.floor(durationSec * sampleRate)
  const samples = new Float32Array(total)
  const interval = 60 / bpm
  const hitLen = Math.floor(0.06 * sampleRate)
  for (let beatIdx = 0; beatIdx * interval < durationSec - 0.1; beatIdx += 1) {
    const start = Math.floor(beatIdx * interval * sampleRate)
    for (let i = 0; i < hitLen && start + i < total; i += 1) {
      const env = Math.exp(-i / (0.015 * sampleRate))
      samples[start + i] += 0.9 * env * Math.sin((2 * Math.PI * 80 * i) / sampleRate)
    }
  }
  return { samples, sampleRate }
}

function encodeWavPcm16(samples, sampleRate, channels = 1) {
  const bytesPerSample = 2
  const dataBytes = samples.length * channels * bytesPerSample
  const buf = Buffer.alloc(44 + dataBytes)
  buf.write('RIFF', 0, 'ascii')
  buf.writeUInt32LE(36 + dataBytes, 4)
  buf.write('WAVE', 8, 'ascii')
  buf.write('fmt ', 12, 'ascii')
  buf.writeUInt32LE(16, 16)
  buf.writeUInt16LE(1, 20)
  buf.writeUInt16LE(channels, 22)
  buf.writeUInt32LE(sampleRate, 24)
  buf.writeUInt32LE(sampleRate * channels * bytesPerSample, 28)
  buf.writeUInt16LE(channels * bytesPerSample, 32)
  buf.writeUInt16LE(16, 34)
  buf.write('data', 36, 'ascii')
  buf.writeUInt32LE(dataBytes, 40)
  let off = 44
  for (let i = 0; i < samples.length; i += 1) {
    const clamped = Math.max(-1, Math.min(1, samples[i]))
    const intVal = Math.round(clamped * 32767)
    for (let ch = 0; ch < channels; ch += 1) {
      buf.writeInt16LE(intVal, off)
      off += 2
    }
  }
  return buf
}

function encodeWavFloat32(samples, sampleRate) {
  const dataBytes = samples.length * 4
  const buf = Buffer.alloc(44 + dataBytes)
  buf.write('RIFF', 0, 'ascii')
  buf.writeUInt32LE(36 + dataBytes, 4)
  buf.write('WAVE', 8, 'ascii')
  buf.write('fmt ', 12, 'ascii')
  buf.writeUInt32LE(16, 16)
  buf.writeUInt16LE(3, 20)
  buf.writeUInt16LE(1, 22)
  buf.writeUInt32LE(sampleRate, 24)
  buf.writeUInt32LE(sampleRate * 4, 28)
  buf.writeUInt16LE(4, 32)
  buf.writeUInt16LE(32, 34)
  buf.write('data', 36, 'ascii')
  buf.writeUInt32LE(dataBytes, 40)
  for (let i = 0; i < samples.length; i += 1) {
    buf.writeFloatLE(samples[i], 44 + i * 4)
  }
  return buf
}

function encodeWavPcm24(samples, sampleRate) {
  const dataBytes = samples.length * 3
  const buf = Buffer.alloc(44 + dataBytes)
  buf.write('RIFF', 0, 'ascii')
  buf.writeUInt32LE(36 + dataBytes, 4)
  buf.write('WAVE', 8, 'ascii')
  buf.write('fmt ', 12, 'ascii')
  buf.writeUInt32LE(16, 16)
  buf.writeUInt16LE(1, 20)
  buf.writeUInt16LE(1, 22)
  buf.writeUInt32LE(sampleRate, 24)
  buf.writeUInt32LE(sampleRate * 3, 28)
  buf.writeUInt16LE(3, 32)
  buf.writeUInt16LE(24, 34)
  buf.write('data', 36, 'ascii')
  buf.writeUInt32LE(dataBytes, 40)
  for (let i = 0; i < samples.length; i += 1) {
    const val = Math.round(Math.max(-1, Math.min(1, samples[i])) * 8388607)
    const u = val < 0 ? val + 0x1000000 : val
    const off = 44 + i * 3
    buf[off] = u & 0xff
    buf[off + 1] = (u >> 8) & 0xff
    buf[off + 2] = (u >> 16) & 0xff
  }
  return buf
}

async function withStdioServer(extraEnv, fn) {
  const child = spawn(process.execPath, [serverEntry], {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, ...extraEnv },
  })
  const rl = readline.createInterface({ input: child.stdout })
  const waiters = new Map()
  rl.on('line', (line) => {
    if (!line.trim()) return
    const msg = JSON.parse(line)
    if (msg.id !== undefined && waiters.has(msg.id)) {
      const resolve = waiters.get(msg.id)
      waiters.delete(msg.id)
      resolve(msg)
    }
  })
  let nextId = 1
  const call = (method, params) => {
    const id = nextId++
    const p = new Promise((resolve) => waiters.set(id, resolve))
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`)
    return p
  }
  try {
    return await fn({ call, child })
  } finally {
    rl.close()
    if (!child.killed && child.exitCode === null) {
      try {
        child.stdin.end()
      } catch {}
      await new Promise((resolve) => {
        const timer = setTimeout(() => {
          child.kill()
          resolve()
        }, 500)
        child.once('exit', () => {
          clearTimeout(timer)
          resolve()
        })
      })
    }
  }
}

function makeBaseProject(media = {}) {
  return {
    schemaVersion: 15,
    id: 'test-proj',
    name: 'Test Project',
    metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
    media,
    timeline: {
      tracks: [
        { id: 't0', kind: 'video', visible: true, muted: false, solo: false, order: 0, items: [] },
        { id: 'a0', kind: 'audio', visible: true, muted: false, solo: false, order: 1, items: [] },
      ],
      items: [
        {
          id: 'v0',
          trackId: 't0',
          from: 0,
          durationInFrames: 150,
          type: 'video',
          mediaId: 'm0',
          sourceWidth: 1920,
          sourceHeight: 1080,
          sourceFps: 30,
          sourceStart: 0,
          sourceDuration: 150,
          speed: 1,
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [],
      markers: [],
    },
  }
}

test('initialize exposes instructions & tools/list includes catalog, probe, and beats', async () => {
  await withStdioServer({}, async ({ call }) => {
    const init = await call('initialize', {})
    assert.equal(init.result.serverInfo.name, 'editor')
    assert.ok(typeof init.result.instructions === 'string' && init.result.instructions.length > 40)
    assert.match(init.result.instructions, /catalog/i)
    assert.match(init.result.instructions, /ffmpeg/i)
    assert.match(init.result.instructions, /optical flow|Twixtor/i)

    const list = await call('tools/list', {})
    const names = list.result.tools.map((t) => t.name)
    assert.deepEqual(names, ['catalog', 'search', 'probe', 'beats', 'run', 'frame', 'export'])
  })

  await withStdioServer({ EDITOR_MCP_INSTRUCTIONS: 'Custom agent directive' }, async ({ call }) => {
    const init = await call('initialize', {})
    assert.equal(init.result.instructions, 'Custom agent directive')
  })
})

test('catalog supports unfiltered listing, category, filter, and namespace filters', async () => {
  const fullRes = await handleToolCall('catalog', {})
  const full = JSON.parse(fullRes.content[0].text)
  assert.ok(Array.isArray(full.categories) && full.categories.includes('retime'))
  assert.ok(full.categories.includes('audio'))
  assert.ok(full.categories.includes('sdk'))
  assert.equal(full.totalCapabilities, full.capabilities.length)
  assert.equal(full.totalSdkMethods, full.sdkMethods.length)
  assert.ok(full.totalCapabilities >= 10)
  assert.ok(full.totalSdkMethods > 20)
  for (const cap of full.capabilities) {
    assert.ok(cap.id && cap.category && cap.title && cap.tool)
    assert.ok(Array.isArray(cap.aliases))
    assert.ok(Array.isArray(cap.replaces))
    assert.equal(typeof cap.howTo, 'string')
  }

  const audioRes = await handleToolCall('catalog', { category: 'audio' })
  const audio = JSON.parse(audioRes.content[0].text)
  assert.ok(audio.capabilities.length >= 2)
  assert.ok(audio.capabilities.every((c) => c.category === 'audio'))
  assert.ok(audio.capabilities.some((c) => c.tool === 'beats'))
  assert.ok(audio.sdkMethods.some((m) => m.fullName === 'studio.markers.addBeats'))

  const librosaRes = await handleToolCall('catalog', { filter: 'librosa' })
  const librosa = JSON.parse(librosaRes.content[0].text)
  assert.ok(librosa.capabilities.some((c) => c.id === 'music-beat-detection'))

  const twixtorRes = await handleToolCall('catalog', { filter: 'twixtor' })
  const twixtor = JSON.parse(twixtorRes.content[0].text)
  assert.ok(twixtor.capabilities.some((c) => c.id === 'optical-flow-twixtor'))

  const clipsRes = await handleToolCall('catalog', { namespace: 'clips' })
  const clips = JSON.parse(clipsRes.content[0].text)
  assert.ok(clips.sdkMethods.length > 0)
  assert.ok(clips.sdkMethods.every((m) => m.namespace === 'clips'))

  const noSdkRes = await handleToolCall('catalog', { includeSdkMethods: false })
  const noSdk = JSON.parse(noSdkRes.content[0].text)
  assert.equal(noSdk.totalSdkMethods, 0)
  assert.deepEqual(noSdk.sdkMethods, [])

  const prevCaps = process.env.EDITOR_MCP_EXTRA_CAPABILITIES
  process.env.EDITOR_MCP_EXTRA_CAPABILITIES = JSON.stringify([
    {
      id: 'host-gyro-stabilization',
      category: 'stabilization',
      title: 'Gyroflow Native Rust Stabilization',
      tool: 'run',
      aliases: ['gyroflow'],
      replaces: ['gyroflow cli'],
      howTo: 'studio.clips.setStabilization(id, { enabled: true })',
    },
    {
      id: 'host-shadow-removal',
      category: 'shadow',
      title: 'AI Shadow Removal',
      tool: 'run',
      aliases: ['shadow'],
      replaces: ['manual rotoscoping'],
      howTo: 'clip.shadowRemoval',
    },
  ])
  try {
    const stabRes = await handleToolCall('catalog', { category: 'stabilization', filter: 'gyroflow' })
    const stab = JSON.parse(stabRes.content[0].text)
    assert.ok(stab.categories.includes('stabilization'))
    assert.ok(stab.categories.includes('shadow'))
    assert.equal(stab.totalCapabilities, 1)
    assert.equal(stab.capabilities[0].id, 'host-gyro-stabilization')
  } finally {
    if (prevCaps === undefined) delete process.env.EDITOR_MCP_EXTRA_CAPABILITIES
    else process.env.EDITOR_MCP_EXTRA_CAPABILITIES = prevCaps
  }
})

test('search hits twixtor, rsmb, beat, rhythm, shadow, gyroflow, and empty query returns top guides', async () => {
  const prevGuides = process.env.EDITOR_MCP_EXTRA_GUIDES
  process.env.EDITOR_MCP_EXTRA_GUIDES = JSON.stringify([
    {
      title: 'Gyroflow Stabilization › Native Rust Warp',
      location: 'guide://stabilization/native',
      aliases: ['gyroflow', 'stabilization'],
      text: 'Configure clip stabilization with studio.clips.setStabilization.',
    },
    {
      title: 'AI Shadow Removal › Drone Shadows',
      location: 'guide://shadow/removal',
      aliases: ['shadow', 'shadow removal'],
      text: 'Remove drone shadows natively via shadowRemoval.',
    },
  ])
  try {
    for (const [q, expectedPattern] of [
      ['twixtor', /optical-flow|optical flow/i],
      ['rsmb', /shutterDegrees|vector motion blur/i],
      ['beat', /beats|bpm/i],
      ['rhythm', /beats|bpm/i],
      ['shadow', /shadowRemoval/i],
      ['gyroflow', /setStabilization/i],
    ]) {
      const res = await handleToolCall('search', { query: q })
      const payload = JSON.parse(res.content[0].text)
      assert.ok(payload.results.length > 0, `expected search results for "${q}"`)
      assert.match(`${payload.results[0].title} ${payload.results[0].text}`, expectedPattern, `top hit for "${q}"`)
    }

    const emptyRes = await handleToolCall('search', { query: '', limit: 5 })
    const emptyPayload = JSON.parse(emptyRes.content[0].text)
    assert.equal(emptyPayload.results.length, 5)
    assert.ok(emptyPayload.results.every((r) => r.source === 'guide'))

    const badLimitRes = await handleToolCall('search', { query: '', limit: 'not-a-number' })
    const badLimitPayload = JSON.parse(badLimitRes.content[0].text)
    assert.equal(badLimitPayload.results.length, 8)
  } finally {
    if (prevGuides === undefined) delete process.env.EDITOR_MCP_EXTRA_GUIDES
    else process.env.EDITOR_MCP_EXTRA_GUIDES = prevGuides
  }
})

test('beats detects 120 BPM WAV pulse accurately and writes atomic markers with backup', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-beats-'))
  try {
    const { samples, sampleRate } = buildPulseSamples({ bpm: 120, durationSec: 5.0 })
    const wav16 = encodeWavPcm16(samples, sampleRate, 2)
    const wavPath = path.join(workDir, 'pulse-120bpm.wav')
    await fs.writeFile(wavPath, wav16)

    // Verify 24-bit PCM and 32-bit float WAV parsers too.
    const parsed24 = parseWavBuffer(encodeWavPcm24(samples.subarray(0, 1000), sampleRate))
    assert.equal(parsed24.sampleRate, sampleRate)
    assert.equal(parsed24.samples.length, 1000)
    const parsedF32 = parseWavBuffer(encodeWavFloat32(samples.subarray(0, 1000), sampleRate))
    assert.equal(parsedF32.sampleRate, sampleRate)
    assert.ok(Math.abs(parsedF32.samples[10] - samples[10]) < 1e-5)

    // Pure-JS direct check
    const rawBeats = detectBeats(samples, sampleRate, { strength: 0.5 })
    assert.ok(rawBeats.length >= 8 && rawBeats.length <= 10, `got ${rawBeats.length} beats`)

    // File helper check
    const fileResult = await detectBeatsFromFile(wavPath, { fps: 30, strength: 0.5 })
    assert.ok(fileResult.bpm !== null && Math.abs(fileResult.bpm - 120) <= 2, `expected ~120 BPM, got ${fileResult.bpm}`)
    assert.equal(fileResult.count, fileResult.frames.length)

    // Tool call with clipId + writeMarkers: true
    const projectPath = path.join(workDir, 'project.json')
    const proj = makeBaseProject({ m0: wavPath, a_song: wavPath })
    proj.timeline.items.push({
      id: 'a1',
      trackId: 'a0',
      from: 0,
      durationInFrames: 150,
      type: 'audio',
      mediaId: 'a_song',
      sourceStart: 0,
      sourceDuration: 150,
      speed: 1,
    })
    await fs.writeFile(projectPath, JSON.stringify(proj, null, 2), 'utf8')

    const res = await handleToolCall('beats', {
      clipId: 'a1',
      projectPath,
      writeMarkers: true,
      labelPrefix: 'Drop',
      color: '#ff5500',
    })
    const payload = JSON.parse(res.content[0].text)
    assert.equal(payload.fps, 30)
    assert.ok(Math.abs(payload.bpm - 120) <= 2)
    assert.ok(payload.markersWritten >= 8)
    assert.equal(payload.markersWritten, payload.frames.length)

    const updated = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    assert.equal(updated.timeline.markers.length, payload.markersWritten)
    assert.equal(updated.timeline.markers[0].label, 'Drop 1')
    assert.equal(updated.timeline.markers[0].color, '#ff5500')
    for (let i = 1; i < updated.timeline.markers.length; i += 1) {
      assert.ok(updated.timeline.markers[i].frame > updated.timeline.markers[i - 1].frame)
    }

    // Running again with writeMarkers: true deduplicates existing marker frames.
    const res2 = await handleToolCall('beats', {
      clipId: 'a1',
      projectPath,
      writeMarkers: true,
    })
    const payload2 = JSON.parse(res2.content[0].text)
    assert.equal(payload2.markersWritten, 0)

    const backups = await fs.readdir(path.join(workDir, 'backups'))
    assert.equal(backups.length, 1)

    // Verify native addon and native `editor audio-pcm` decode paths for non-WAV files (zero external ffmpeg).
    const pulse16k = buildPulseSamples({ bpm: 120, durationSec: 5.0, sampleRate: 16000 }).samples
    const fakeMp4Path = path.join(workDir, 'pulse-120bpm.mp4')
    await fs.writeFile(fakeMp4Path, 'non-wav-container-stub')

    const addonDecoded = await detectBeatsFromFile(fakeMp4Path, {
      fps: 30,
      addon: { decodeAudioMono16k: async () => pulse16k },
    })
    assert.ok(addonDecoded.bpm !== null && Math.abs(addonDecoded.bpm - 120) <= 2, `addon BPM ${addonDecoded.bpm}`)

    const f32Path = path.join(workDir, 'fixture-16k.f32')
    await fs.writeFile(f32Path, Buffer.from(pulse16k.buffer, pulse16k.byteOffset, pulse16k.byteLength))
    const mockCli = path.join(workDir, 'mock-editor-audio.mjs')
    await fs.writeFile(
      mockCli,
      `#!/usr/bin/env node\nimport * as fs from 'node:fs/promises'\nconst args = process.argv.slice(2)\nif (args[0] !== 'audio-pcm') process.exit(2)\nconst outIdx = args.indexOf('--out')\nawait fs.copyFile(${JSON.stringify(f32Path)}, args[outIdx + 1])\nconsole.log(JSON.stringify({ sampleRate: 16000 }))\n`,
      { mode: 0o755 },
    )
    const prevCli = process.env.EDITOR_CLI_BIN
    process.env.EDITOR_CLI_BIN = mockCli
    try {
      const cliRes = await handleToolCall('beats', { mediaPath: fakeMp4Path, fps: 30 })
      const cliPayload = JSON.parse(cliRes.content[0].text)
      assert.ok(cliPayload.bpm !== null && Math.abs(cliPayload.bpm - 120) <= 2, `CLI BPM ${cliPayload.bpm}`)
    } finally {
      if (prevCli === undefined) delete process.env.EDITOR_CLI_BIN
      else process.env.EDITOR_CLI_BIN = prevCli
    }

    const beatsSource = await fs.readFile(path.join(here, 'beats.mjs'), 'utf8')
    assert.doesNotMatch(beatsSource, /\bffmpeg\b/i)
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})

test('probe executes editor CLI probe and returns parsed JSON', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-probe-'))
  const prevCli = process.env.EDITOR_CLI_BIN
  try {
    const mediaPath = path.join(workDir, 'sample.mp4')
    await fs.writeFile(mediaPath, 'stub')
    const mockCli = path.join(workDir, 'mock-editor.mjs')
    await fs.writeFile(
      mockCli,
      `#!/usr/bin/env node\nconsole.log(JSON.stringify({ file: process.argv[3], mediaType: 'video', width: 3840, height: 2160, fps: 59.94 }))\n`,
      { mode: 0o755 },
    )
    process.env.EDITOR_CLI_BIN = mockCli
    const res = await handleToolCall('probe', { mediaPath })
    const parsed = JSON.parse(res.content[0].text)
    assert.equal(parsed.mediaType, 'video')
    assert.equal(parsed.width, 3840)
    assert.equal(parsed.height, 2160)
  } finally {
    if (prevCli === undefined) delete process.env.EDITOR_CLI_BIN
    else process.env.EDITOR_CLI_BIN = prevCli
    await fs.rm(workDir, { recursive: true, force: true })
  }
})

test('runProjectScript studio facade configures motionBlur, speedCurve, stabilization, inputColor, effects, markers, keyframes', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-facade-'))
  try {
    const projectPath = path.join(workDir, 'project.json')
    await fs.writeFile(projectPath, JSON.stringify(makeBaseProject({ m0: '/tmp/clip.mp4' }), null, 2), 'utf8')

    const res = await runProjectScript(projectPath, {
      label: 'facade-test',
      script: `
        (project, studio) => {
          studio.clips.setMotionBlur('v0', {
            shutterDegrees: 180,
            smoothSlowMotion: 'optical-flow',
            flowDetail: 'high',
            flowEdges: 'nearest',
          })
          studio.clips.setSpeed('v0', 2)
          studio.clips.setSpeedCurve('v0', [
            { frame: 0, speed: 4, ease: 'smooth' },
            { frame: 30, speed: 0.45 },
            { frame: 60, speed: 4 },
          ])
          studio.clips.setStabilization('v0', {
            enabled: true,
            horizonLockPercent: 100,
            fov: 1.0,
            framingX: 0.1,
            framingY: -0.2,
          })
          studio.clips.setInputColor('v0', 'dlog-m')
          const fxId = studio.effects.add('v0', 'gpu-glow', { intensity: 0.5 })
          const fxList = studio.effects.list('v0')
          const mId = studio.markers.add({ frame: 15, label: 'Beat 1', color: '#00ffaa' })
          const kfId = studio.keyframes.add('v0', 'opacity', 0, 1, 'ease-in-out')
          return {
            fxId,
            fxCount: fxList.length,
            mId,
            markerCount: studio.markers.list().length,
            kfId,
            kfCount: studio.keyframes.list('v0', 'opacity').length,
          }
        }
      `,
    })

    assert.equal(res.saved, true)
    assert.equal(res.value.fxCount, 1)
    assert.equal(res.value.markerCount, 1)
    assert.equal(res.value.kfCount, 1)

    const saved = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    const clip = saved.timeline.items[0]
    assert.deepEqual(clip.motionBlur, {
      shutterDegrees: 180,
      smoothSlowMotion: 'optical-flow',
      flowDetail: 'high',
      flowEdges: 'nearest',
    })
    assert.equal(clip.durationInFrames, 60)
    assert.equal(clip.embeddedAudioMuted, true)
    assert.equal(clip.speedCurve.keys.length, 3)
    assert.equal(clip.stabilization.horizonLockPercent, 100)
    assert.equal(clip.stabilization.framingX, 0.1)
    assert.equal(clip.inputColor, 'dlog-m')
    assert.equal(clip.effects[0].effect.gpuEffectType, 'gpu-glow')
    assert.equal(saved.timeline.markers[0].label, 'Beat 1')
    assert.equal(saved.timeline.keyframes[0].properties[0].property, 'opacity')

    // Validation & removal helpers
    await assert.rejects(
      runProjectScript(projectPath, {
        script: `(_, s) => s.clips.setMotionBlur('v0', { shutterDegrees: 420 })`,
      }),
      /shutterDegrees/,
    )

    const cleanupRes = await runProjectScript(projectPath, {
      script: `
        (_, studio) => {
          const fx = studio.effects.list('v0')[0]
          studio.effects.remove('v0', fx.id)
          studio.clips.setStabilization('v0', null)
          studio.clips.setInputColor('v0', null)
          studio.clips.setSpeedCurve('v0', null)
          studio.clips.setMotionBlur('v0', null)
          const cleared = studio.markers.clear()
          return { cleared, remainingFx: studio.effects.list('v0').length }
        }
      `,
    })
    assert.equal(cleanupRes.value.cleared, 1)
    assert.equal(cleanupRes.value.remainingFx, 0)
    const afterCleanup = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    assert.equal(afterCleanup.timeline.items[0].stabilization.enabled, false)
    assert.equal(afterCleanup.timeline.items[0].inputColor, undefined)
    assert.equal(afterCleanup.timeline.items[0].speedCurve, undefined)
    assert.equal(afterCleanup.timeline.items[0].motionBlur, undefined)
    assert.deepEqual(afterCleanup.timeline.markers, [])
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})
