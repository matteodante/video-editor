import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import readline from 'node:readline'
import test from 'node:test'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import {
  MCP_TOOLS,
  assertGenericCliFallbackAllowed,
  handleToolCall,
  inspectHostProviderRequirements,
  parseBitrateBps,
  resolveEditorCliBin,
  resolveExportProfile,
  rustCommandMatchesCategory,
} from './tools.mjs'

const execFileAsync = promisify(execFile)
const here = path.dirname(fileURLToPath(import.meta.url))
const serverEntry = path.join(here, 'index.mjs')
const repoRoot = path.resolve(here, '../../../..')
const monorepoRoot = path.resolve(repoRoot, '..')

function cliRuntimeEnv() {
  const env = { ...process.env }
  const dirs =
    process.platform === 'win32'
      ? ['vendor/ffmpeg/windows-x86_64/bin', 'vendor/dxc/windows-x86_64']
      : process.platform === 'darwin'
        ? ['vendor/ffmpeg/macos-arm64/lib']
        : ['vendor/ffmpeg/linux-x86_64/lib']
  const found = []
  for (const rel of dirs) {
    for (const base of [repoRoot, monorepoRoot]) {
      const candidate = path.join(base, rel)
      if (existsSync(candidate)) {
        found.push(candidate)
        break
      }
    }
  }
  if (found.length > 0) {
    if (process.platform === 'win32') {
      env.PATH = env.PATH ? `${found.join(path.delimiter)}${path.delimiter}${env.PATH}` : found.join(path.delimiter)
    } else if (process.platform === 'darwin') {
      env.DYLD_LIBRARY_PATH = env.DYLD_LIBRARY_PATH
        ? `${found[0]}${path.delimiter}${env.DYLD_LIBRARY_PATH}`
        : found[0]
      env.EDITOR_FFMPEG_LIBDIR = env.EDITOR_FFMPEG_LIBDIR || found[0]
    } else {
      env.LD_LIBRARY_PATH = env.LD_LIBRARY_PATH
        ? `${found[0]}${path.delimiter}${env.LD_LIBRARY_PATH}`
        : found[0]
      env.EDITOR_FFMPEG_LIBDIR = env.EDITOR_FFMPEG_LIBDIR || found[0]
    }
  }
  return env
}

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
    schemaVersion: '2.1',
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
    assert.deepEqual(names, MCP_TOOLS.map((t) => t.name))
    assert.ok(names.includes('catalog') && names.includes('export'))
  })

  await withStdioServer({ EDITOR_MCP_INSTRUCTIONS: 'Custom agent directive' }, async ({ call }) => {
    const init = await call('initialize', {})
    assert.equal(init.result.instructions, 'Custom agent directive')
  })
})

test('rustCommandMatchesCategory covers tracking, text, scene3d, multicam, and setEffectEnabled (DATA-59)', () => {
  assert.equal(rustCommandMatchesCategory({ name: 'applyPointTrack', domain: 'tracking' }, 'tracking'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'applyPointTrack', domain: 'tracking' }, 'keyframes'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'applyPointTrack', domain: 'tracking' }, 'effects'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'addTextAnimator', domain: 'text' }, 'text'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'addTextAnimator', domain: 'text' }, 'compositing'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'addCamera', domain: 'scene3d' }, 'scene3d'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'addCamera', domain: 'scene3d' }, 'compositing'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'createMulticam', domain: 'multicam' }, 'multicam'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'createMulticam', domain: 'multicam' }, 'compositing'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'createMulticam', domain: 'multicam' }, 'audio'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'setEffectEnabled', domain: 'effects' }, 'effects'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'setEffectEnabled', domain: 'other' }, 'effects'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'addAudioBus', domain: 'mixer' }, 'mixer'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'addCamera', domain: 'scene3d' }, 'audio'), false)
  assert.equal(rustCommandMatchesCategory({ name: 'patchItems', domain: 'timeline' }, 'audio'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'patchItems', domain: 'timeline' }, 'color'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'setProjectMetadata', domain: 'composition' }, 'color'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'patchItems', domain: 'timeline' }, 'retime'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'setMotionBlur', domain: 'timeline' }, 'retime'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'setSpeedCurve', domain: 'timeline' }, 'retime'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'patchItems', domain: 'timeline' }, 'stabilization'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'patchItems', domain: 'timeline' }, 'shadow'), true)
  assert.equal(rustCommandMatchesCategory({ name: 'createComposition', domain: 'composition' }, 'retime'), false)
})

test('catalog supports unfiltered listing, category, filter, and namespace filters', async () => {
  const fullRes = await handleToolCall('catalog', {})
  const full = JSON.parse(fullRes.content[0].text)
  assert.ok(Array.isArray(full.categories) && full.categories.includes('retime'))
  assert.ok(full.categories.includes('audio'))
  assert.ok(full.categories.includes('sdk'))
  assert.ok(full.categories.includes('commands'))
  assert.equal(full.totalCapabilities, full.capabilities.length)
  assert.equal(full.totalSdkMethods, full.sdkMethods.length)
  assert.equal(full.totalCommands, full.commands.length)
  assert.ok(full.totalCapabilities >= 10)
  assert.ok(full.totalSdkMethods > 20)
  assert.ok(full.totalCommands >= 36)

  // Verify 1:1 parity between MCP `catalog` commands and `editor catalog --json` (COMMAND_CATALOG).
  const cli = resolveEditorCliBin()
  const { stdout: cliCatalogRaw } = await execFileAsync(cli, ['catalog', '--json'], { env: cliRuntimeEnv() })
  const cliCatalog = JSON.parse(cliCatalogRaw)
  assert.equal(cliCatalog.schemaVersion, '2.1')
  assert.deepEqual(full.commands, cliCatalog.commands)
  assert.ok(full.commands.every((cmd) => typeof cmd.params === 'string' && cmd.params.length > 0))
  assert.ok(full.commands.some((cmd) => cmd.name === 'setMarkers'))
  assert.ok(full.commands.some((cmd) => cmd.name === 'insertItems'))
  assert.ok(!full.commands.some((cmd) => cmd.name === 'applyJsonPatch'))
  assert.ok(!full.commands.some((cmd) => cmd.name === 'upsertItems'))
  assert.deepEqual(full.cliOnlyCommands, [])
  assert.deepEqual(full.cliSubcommands, cliCatalog.cliSubcommands)
  assert.equal(full.totalCliSubcommands, full.cliSubcommands.length)
  assert.ok(full.totalCliSubcommands >= 12)
  const cliTool = MCP_TOOLS.find((t) => t.name === 'cli')
  assert.deepEqual(
    cliTool.inputSchema.properties.subcommand.enum,
    cliCatalog.cliSubcommands.map((s) => s.name),
  )
  assert.ok(full.totalEffects >= 65)
  assert.ok(full.effects.some((fx) => fx.kind === 'gpu-hue-curves'))
  assert.ok(full.effects.some((fx) => fx.kind === 'gpu-invert'))
  const liquifyFx = full.effects.find((fx) => fx.kind === 'gpu-liquify')
  assert.ok(liquifyFx && liquifyFx.params.some((p) => p.key === 'distortionPct') && liquifyFx.params.some((p) => p.key === 'filter'))
  assert.ok(!liquifyFx.params.some((p) => p.key === 'opacity'))
  const lutFx = full.effects.find((fx) => fx.kind === 'gpu-lut')
  assert.ok(lutFx && lutFx.params.some((p) => p.key === 'lutSize') && lutFx.params.some((p) => p.key === 'lutData'))
  const nsScene3d = JSON.parse((await handleToolCall('catalog', { namespace: 'scene3d', includeSdkMethods: false })).content[0].text)
  assert.ok(nsScene3d.commands.length >= 10)
  assert.equal(nsScene3d.totalEffects, 0)
  assert.equal(nsScene3d.layerStyles.length, 0)
  assert.equal(nsScene3d.transitions.gpu.length, 0)
  const colorCat = JSON.parse((await handleToolCall('catalog', { category: 'color', includeSdkMethods: false })).content[0].text)
  assert.ok(colorCat.effects.some((fx) => fx.kind === 'gpu-hue-curves'))
  assert.ok(!colorCat.effects.some((fx) => fx.kind === 'gpu-liquify'))
  assert.equal(full.layerStyles.length, 6)
  assert.ok(full.transitions.gpu.length >= 20 && full.transitions.mask.length >= 20)
  for (const cap of full.capabilities) {
    assert.doesNotMatch(cap.howTo, /\bstudio\.(clips|effects|keyframes|project|markers)\./)
    assert.doesNotMatch(cap.howTo, /\bapplyJsonPatch\b/)
  }
  const pitchCap = full.capabilities.find((c) => c.id === 'audio-wsola-fades-ducking')
  assert.match(pitchCap.howTo, /\bpatchItems\b/)
  assert.match(pitchCap.howTo, /\baudioPitchCents\b/)
  const particlesCap = full.capabilities.find((c) => c.id === 'scene3d-lights-gltf-particles')
  assert.match(particlesCap.howTo, /\bpatchItems\b.*\bmetadataPatch\b/)
  const retimeCap = full.capabilities.find((c) => c.id === 'speed-ramps-retime')
  assert.match(retimeCap.howTo, /\bsetSpeedCurve\b/)
  assert.doesNotMatch(retimeCap.howTo, /\bspeedCurve\b/)

  const topGuides = JSON.parse((await handleToolCall('search', { query: '', limit: 20 })).content[0].text).results
  for (const guide of topGuides.filter((r) => r.source === 'guide')) {
    assert.doesNotMatch(guide.text, /\bapplyJsonPatch\b/)
  }
  const opticalGuide = topGuides.find((r) => r.location === 'guide://retime/optical-flow')
  assert.match(opticalGuide.text, /\bsetSpeedCurve\b.*\bsetMotionBlur\b/)
  assert.doesNotMatch(opticalGuide.text, /\bpatchItems\b/)
  const pitchSearch = JSON.parse((await handleToolCall('search', { query: 'audioPitchCents', limit: 3 })).content[0].text)
  assert.ok(pitchSearch.results.some((r) => r.location === 'guide://audio/wsola-fades-ducking'))

  for (const cat of ['scene3d', 'tracking', 'multicam', 'text', 'timeline']) {
    const catRes = await handleToolCall('catalog', { category: cat, includeSdkMethods: false })
    const catData = JSON.parse(catRes.content[0].text)
    assert.ok(catData.capabilities.length >= 1, `expected capability in category ${cat}`)
    assert.ok(catData.commands.length >= 3, `expected Rust commands in category ${cat}`)
  }
  for (const q of [
    'rippleTrim',
    'gpu-hue-curves',
    'deleteSourceRanges',
    'colorManagement',
    'float32',
    'ocio',
    'dropShadow',
    'addCamera',
    'multicam',
    'setMarkers',
    'loudness',
    'render-queue',
  ]) {
    const sRes = await handleToolCall('search', { query: q, limit: 3 })
    const sHits = JSON.parse(sRes.content[0].text).results
    assert.ok(sHits.length > 0, `expected search results for "${q}"`)
  }

  const noCommandsRes = await handleToolCall('catalog', { includeCommands: false })
  const noCommands = JSON.parse(noCommandsRes.content[0].text)
  assert.equal(noCommands.totalCommands, 0)
  assert.deepEqual(noCommands.commands, [])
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
  assert.ok(audio.capabilities.some((c) => c.id === 'audio-mixer-buses-automation'))
  assert.ok(audio.commands.some((c) => c.name === 'mapClipChannels' && c.domain === 'mixer'))
  assert.ok(audio.capabilities.some((c) => c.id === 'transcript-text-cuts-captions'))
  assert.ok(full.commands.some((c) => c.name === 'deleteSourceRanges'))

  const compositingRes = await handleToolCall('catalog', { category: 'compositing' })
  const compositing = JSON.parse(compositingRes.content[0].text)
  assert.ok(compositing.capabilities.some((c) => c.id === 'expressions-templates'))
  assert.ok(compositing.commands.some((c) => c.name === 'setCompositionControlOverride'))
  const mogrtRes = await handleToolCall('catalog', { filter: 'mogrt' })
  const mogrt = JSON.parse(mogrtRes.content[0].text)
  assert.ok(mogrt.capabilities.some((c) => c.id === 'expressions-templates'))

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

  const shadowSdkRes = await handleToolCall('catalog', { namespace: 'shadow', includeCommands: false, includeEffects: false })
  const shadowSdk = JSON.parse(shadowSdkRes.content[0].text)
  assert.deepEqual(shadowSdk.sdkMethods, [])
  assert.equal(shadowSdk.totalSdkMethods, 0)

  const noSdkRes = await handleToolCall('catalog', { includeSdkMethods: false })
  const noSdk = JSON.parse(noSdkRes.content[0].text)
  assert.equal(noSdk.totalSdkMethods, 0)
  assert.deepEqual(noSdk.sdkMethods, [])

  const prevCaps = process.env.EDITOR_MCP_EXTRA_CAPABILITIES
  process.env.EDITOR_MCP_EXTRA_CAPABILITIES = JSON.stringify([
    {
      id: 'host-native-stabilization',
      category: 'stabilization',
      title: 'Native Rust Horizon Stabilization',
      tool: 'run',
      aliases: ['horizon lock', 'stabilization'],
      replaces: ['ffmpeg vidstab'],
      howTo: 'studio.clips.setStabilization(id, { enabled: true })',
    },
    {
      id: 'host-shadow-removal',
      category: 'shadow',
      title: 'Local Shadow Removal',
      tool: 'run',
      aliases: ['shadow'],
      replaces: ['manual rotoscoping'],
      howTo: 'clip.shadowRemoval',
    },
  ])
  try {
    const stabRes = await handleToolCall('catalog', { category: 'stabilization', filter: 'horizon lock' })
    const stab = JSON.parse(stabRes.content[0].text)
    assert.ok(stab.categories.includes('stabilization'))
    assert.ok(stab.categories.includes('shadow'))
    assert.equal(stab.totalCapabilities, 1)
    assert.equal(stab.capabilities[0].id, 'host-native-stabilization')
  } finally {
    if (prevCaps === undefined) delete process.env.EDITOR_MCP_EXTRA_CAPABILITIES
    else process.env.EDITOR_MCP_EXTRA_CAPABILITIES = prevCaps
  }
})

test('search hits twixtor, rsmb, beat, rhythm, shadow, stabilization, and empty query returns top guides', async () => {
  const prevGuides = process.env.EDITOR_MCP_EXTRA_GUIDES
  process.env.EDITOR_MCP_EXTRA_GUIDES = JSON.stringify([
    {
      title: 'Horizon Stabilization › Native Rust Warp',
      location: 'guide://stabilization/native',
      aliases: ['horizon lock', 'stabilization'],
      text: 'Configure clip stabilization with studio.clips.setStabilization.',
    },
    {
      title: 'Local Shadow Removal › Drone Shadows',
      location: 'guide://shadow/removal',
      aliases: ['shadow', 'shadow removal'],
      text: 'Remove shadows natively via shadowRemoval.',
    },
  ])
  try {
    for (const [q, expectedPattern] of [
      ['twixtor', /optical-flow|optical flow/i],
      ['rsmb', /shutterDegrees|vector motion blur/i],
      ['beat', /beats|bpm/i],
      ['rhythm', /beats|bpm/i],
      ['dead time', /subcommand: "scenes"/],
      ['shadow', /shadowRemoval/i],
      ['horizon lock', /setStabilization/i],
      ['textPadding', /textPadding.*16|16\s*px/i],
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

test('run applies editorial insert/overwrite and ripple/roll/slip/slide edits as one revision each', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-editorial-'))
  try {
    const projectPath = path.join(workDir, 'project.json')
    await fs.writeFile(projectPath, JSON.stringify(makeBaseProject({ m0: '/tmp/clip.mp4' }), null, 2), 'utf8')
    const res = await handleToolCall('run', {
      projectPath,
      baseRevision: 1,
      label: 'editorial',
      commands: [
        {
          op: 'overwriteEdit',
          source: { mediaId: 'm0', kind: 'video', sourceIn: 0, sourceOut: 30, sourceFps: 30, sourceDuration: 150 },
          recordIn: 150,
          videoTrackId: 't0',
          videoItemId: 'v1',
        },
        { op: 'rippleTrim', itemId: 'v0', edge: 'end', delta: -30 },
        { op: 'rollTrim', leftItemId: 'v0', rightItemId: 'v1', delta: 10 },
        { op: 'slipTrim', itemId: 'v1', delta: -5 },
        { op: 'slideTrim', itemId: 'v1', delta: 4 },
        {
          op: 'insertEdit',
          source: { mediaId: 'm0', kind: 'video', sourceIn: 60, sourceOut: 70, sourceFps: 30, sourceDuration: 150 },
          recordIn: 50,
          videoTrackId: 't0',
          videoItemId: 'v2',
          splitIds: { v0: 'v0-tail' },
        },
      ],
    })
    const payload = JSON.parse(res.content[0].text)
    assert.equal(payload.revision, 7)
    assert.deepEqual(
      payload.deltas.map((d) => d.command),
      ['overwriteEdit', 'rippleTrim', 'rollTrim', 'slipTrim', 'slideTrim', 'insertEdit'],
    )
    const saved = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    const spans = saved.timeline.items
      .map((i) => [i.id, i.from, i.from + i.durationInFrames, i.sourceStart])
      .sort((a, b) => a[1] - b[1])
    // Ripple, roll and slide leave v0 at [0, 134) and v1 at [134, 154) with source
    // start 5; the insert at 50 cuts v0 and pushes everything after it by 10 frames.
    assert.deepEqual(spans, [
      ['v0', 0, 50, 0],
      ['v2', 50, 60, 60],
      ['v0-tail', 60, 144, 50],
      ['v1', 144, 164, 5],
    ])

    // A rejected edit keeps the file byte for byte.
    const before = await fs.readFile(projectPath, 'utf8')
    await assert.rejects(
      handleToolCall('run', {
        projectPath,
        command: { op: 'rollTrim', leftItemId: 'v0', rightItemId: 'v1', delta: 1 },
      }),
    )
    assert.equal(await fs.readFile(projectPath, 'utf8'), before)

    // The engine keeps a new pair's link group on its audio item.
    await handleToolCall('run', {
      projectPath,
      command: {
        op: 'insertEdit',
        source: { mediaId: 'm0', kind: 'video', sourceIn: 0, sourceOut: 30, sourceFps: 30, sourceDuration: 150, hasAudio: true },
        recordIn: 200,
        videoTrackId: 't0',
        videoItemId: 'v3',
        audioTrackId: 'a0',
        audioItemId: 'a3',
        linkedGroupId: 'pair-1',
      },
    })
    const linked = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    assert.equal(linked.timeline.items.find((i) => i.id === 'a3').linkedGroupId, 'pair-1')
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})

test('run executes typed Rust Session commands via editor apply, rejects stale baseRevision, rotates backups, and uses zero node:vm', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-rust-run-'))
  try {
    // Verify zero node:vm and zero project-ops references across mcp-server/src.
    const srcFiles = (await fs.readdir(here)).filter((name) => name.endsWith('.mjs') && !name.endsWith('.test.mjs'))
    assert.ok(!srcFiles.includes('project-ops.mjs'), 'project-ops.mjs must be deleted')
    for (const file of srcFiles) {
      const content = await fs.readFile(path.join(here, file), 'utf8')
      assert.doesNotMatch(
        content,
        /\bfrom\s*['"](?:node:)?vm['"]|\brequire\s*\(\s*['"](?:node:)?vm['"]\s*\)|\bimport\s*\(\s*['"](?:node:)?vm['"]\s*\)|getBuiltinModule\s*\(\s*['"](?:node:)?vm['"]\s*\)/,
      )
    }

    const projectPath = path.join(workDir, 'project.json')
    await fs.writeFile(projectPath, JSON.stringify(makeBaseProject({ m0: '/tmp/clip.mp4' }), null, 2), 'utf8')

    // Reject legacy script string cleanly.
    await assert.rejects(
      handleToolCall('run', { projectPath, script: 'p => p.name' }),
      /node:vm.*removed/,
    )

    // Reject v15 project cleanly (clean-break 2.1).
    const v15Path = path.join(workDir, 'v15.json')
    await fs.writeFile(v15Path, JSON.stringify({ ...makeBaseProject(), schemaVersion: 15 }), 'utf8')
    await assert.rejects(
      handleToolCall('run', {
        projectPath: v15Path,
        command: { op: 'setProjectMetadata', width: 1280 },
      }),
      /2\.1|schema/i,
    )

    // Single typed Rust command + batch commands via Rust `editor apply`.
    const singleRes = await handleToolCall('run', {
      projectPath,
      baseRevision: 1,
      label: 'transform',
      command: {
        op: 'setTransform',
        itemId: 'v0',
        transform: { x: 100, y: 50, opacity: 0.75 },
      },
    })
    const singlePayload = JSON.parse(singleRes.content[0].text)
    assert.equal(singlePayload.saved, true)
    assert.equal(singlePayload.revision, 2)
    assert.equal(singlePayload.delta.command, 'setTransform')

    const batchRes = await handleToolCall('run', {
      projectPath,
      baseRevision: 2,
      label: 'effects-keyframes',
      commands: [
        { op: 'addEffect', itemId: 'v0', effectId: 'fx-glow', kind: 'gpu-glow', params: { intensity: 0.5 } },
        { op: 'setKeyframe', itemId: 'v0', property: 'opacity', frame: 0, value: 1.0, easing: 'ease-in-out' },
        { op: 'setGuide', itemId: 'v0', isGuide: true },
      ],
    })
    const batchPayload = JSON.parse(batchRes.content[0].text)
    assert.equal(batchPayload.saved, true)
    assert.equal(batchPayload.revision, 5)
    assert.equal(batchPayload.deltas.length, 3)

    const saved = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    assert.equal(saved.schemaVersion, '2.1')
    assert.equal(saved.revision, 5)
    assert.equal(saved.timeline.items[0].transform.opacity, 0.75)
    assert.equal(saved.timeline.items[0].isGuide, true)
    assert.equal(saved.timeline.items[0].effects[0].effect.gpuEffectType, 'gpu-glow')
    assert.equal(saved.timeline.keyframes[0].lanes[0].property, 'opacity')

    // Stale baseRevision rejection over stdio MCP server preserves file and returns REVISION_CONFLICT.
    await withStdioServer({ EDITOR_PROJECT: projectPath }, async ({ call }) => {
      const conflictRes = await call('tools/call', {
        name: 'run',
        arguments: {
          baseRevision: 2,
          command: { op: 'setGuide', itemId: 'v0', isGuide: false },
        },
      })
      assert.equal(conflictRes.result.isError, true)
      const errBody = JSON.parse(conflictRes.result.content[0].text)
      assert.equal(errBody.code, 'REVISION_CONFLICT')
      assert.deepEqual(errBody.details, { expected: 2, actual: 5 })
    })

    // Rotate backups past MAX_BACKUPS (5) and verify cap holds.
    for (let i = 0; i < 5; i += 1) {
      await handleToolCall('run', {
        projectPath,
        baseRevision: 5 + i,
        command: { op: 'setGuide', itemId: 'v0', isGuide: i % 2 === 0 },
      })
    }
    const backups = await fs.readdir(path.join(workDir, 'backups'))
    assert.equal(backups.length, 5)

    const patchRes = await handleToolCall('run', {
      projectPath,
      baseRevision: 10,
      label: 'patch-items',
      command: {
        op: 'patchItems',
        patchesJson: JSON.stringify([
          {
            id: 'v0',
            inputColor: 'dlog-m',
            stabilization: { enabled: true, method: 'Default', fov: 1.0, horizonLockPercent: 100, framingX: 0, framingY: 0 },
            motionBlur: { shutterDegrees: 180 },
            volume: -6,
            audioFadeIn: 0.5,
            audioFadeOut: 1.0,
            audioPitchSemitones: 2,
            audioPitchCents: 25,
            audioDucking: { enabled: true, targetGainDb: -12, thresholdDb: -24, attackMs: 20, releaseMs: 250, triggerTrackIds: ['a0'] },
            shadowRemoval: { pieces: [{ jobId: 'j1', startFrame: 0, frames: 30, path: 'clean.mp4' }], ranges: [{ jobId: 'j1', startFrame: 0, endFrame: 30 }] },
            metadataPatch: { particleSystem: { birthRate: 250 } },
          },
        ]),
      },
    })
    const patchPayload = JSON.parse(patchRes.content[0].text)
    assert.equal(patchPayload.saved, true)
    assert.equal(patchPayload.revision, 11)
    assert.equal(patchPayload.delta.command, 'patchItems')

    const retimeRes = await handleToolCall('run', {
      projectPath,
      baseRevision: 11,
      label: 'speed-ramp-and-motion-blur',
      commands: [
        {
          op: 'setSpeedCurve',
          itemId: 'v0',
          keys: [
            { frame: 0, speed: 4, ease: 'smooth' },
            { frame: 30, speed: 0.45 },
            { frame: 60, speed: 4 },
          ],
        },
        {
          op: 'setMotionBlur',
          itemId: 'v0',
          motionBlur: { shutterDegrees: 180, smoothSlowMotion: 'optical-flow', flowDetail: 'high', flowEdges: 'nearest' },
        },
      ],
    })
    const retimePayload = JSON.parse(retimeRes.content[0].text)
    assert.equal(retimePayload.saved, true)
    assert.equal(retimePayload.revision, 13)
    assert.deepEqual(
      retimePayload.deltas.map((d) => d.command),
      ['setSpeedCurve', 'setMotionBlur'],
    )

    const reloadCheckRes = await handleToolCall('run', {
      projectPath,
      baseRevision: 13,
      label: 'verify-reload',
      command: { op: 'setGuide', itemId: 'v0', isGuide: false },
    })
    const reloadCheckPayload = JSON.parse(reloadCheckRes.content[0].text)
    assert.equal(reloadCheckPayload.saved, true)
    assert.equal(reloadCheckPayload.revision, 14)

    const patchedDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    const v0 = patchedDoc.timeline.items.find((item) => item.id === 'v0')
    assert.equal(v0.from, 0)
    assert.equal(v0.sourceStart, 0)
    assert.ok(v0.durationInFrames > 0 && v0.durationInFrames !== 150)
    assert.equal(v0.embeddedAudioMuted, true)
    assert.equal(v0.inputColor, 'dlog-m')
    assert.equal(v0.stabilization.enabled, true)
    assert.equal(v0.stabilization.horizonLockPercent, 100)
    assert.equal(v0.motionBlur.shutterDegrees, 180)
    assert.equal(v0.motionBlur.smoothSlowMotion, 'optical-flow')
    assert.ok(v0.speedCurve.keys.length >= 3)
    assert.equal(v0.speedCurve.keys[0].speed, 4)
    assert.ok(v0.speedCurve.keys.some((k) => k.speed === 0.45))
    assert.equal(v0.volume, -6)
    assert.equal(v0.audioFadeIn, 0.5)
    assert.equal(v0.audioFadeOut, 1)
    assert.equal(v0.audioPitchSemitones, 2)
    assert.equal(v0.audioPitchCents, 25)
    assert.equal(v0.audioDucking.enabled, true)
    assert.equal(v0.shadowRemoval.pieces.length, 1)
    assert.equal(v0.metadata.particleSystem.birthRate, 250)
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})

test('cli tool forwards allow-listed editor subcommands from Rust catalog and rejects disallowed ones', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-cli-tool-'))
  try {
    await assert.rejects(
      handleToolCall('cli', { subcommand: 'apply', args: [] }),
      (err) => err?.code === 'UNSUPPORTED_SUBCOMMAND' && /`run`/.test(err.message),
    )
    await assert.rejects(
      handleToolCall('cli', { subcommand: 'export', args: [] }),
      (err) => err?.code === 'UNSUPPORTED_SUBCOMMAND' && /`export`/.test(err.message),
    )
    await assert.rejects(
      handleToolCall('cli', { subcommand: 'not-a-real-subcommand', args: [] }),
      (err) => err?.code === 'UNSUPPORTED_SUBCOMMAND',
    )

    const projectPath = path.join(workDir, 'project.json')
    const otioPath = path.join(workDir, 'timeline.otio')
    const queueStore = path.join(workDir, 'queue.json')
    await fs.writeFile(projectPath, JSON.stringify(makeBaseProject({ m0: '/tmp/clip.mp4' }), null, 2), 'utf8')

    const icRes = await handleToolCall('cli', {
      subcommand: 'interchange',
      args: ['export', projectPath, '--out', otioPath],
    })
    const icPayload = JSON.parse(icRes.content[0].text)
    assert.equal(icPayload.subcommand, 'interchange')
    assert.equal(existsSync(otioPath), true)

    const rqRes = await handleToolCall('cli', {
      subcommand: 'render-queue',
      args: ['list', '--store', queueStore],
    })
    const rqPayload = JSON.parse(rqRes.content[0].text)
    assert.equal(rqPayload.subcommand, 'render-queue')

    const { samples, sampleRate } = buildPulseSamples({ bpm: 120, durationSec: 2.0 })
    const wavPath = path.join(workDir, 'tone.wav')
    await fs.writeFile(wavPath, encodeWavPcm16(samples, sampleRate, 2))
    const loudRes = await handleToolCall('cli', {
      subcommand: 'loudness',
      args: [wavPath],
    })
    const loudPayload = JSON.parse(loudRes.content[0].text)
    assert.equal(loudPayload.subcommand, 'loudness')
    assert.equal(typeof loudPayload.output, 'object')
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})

test('setup-agent.mjs installs and uninstalls MCP configs and SKILL.md for Claude Code, Claude Desktop, Cursor, and Codex', async () => {
  const fakeHome = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-setup-agent-'))
  const setupScript = path.join(repoRoot, 'scripts', 'setup-agent.mjs')
  try {
    await fs.mkdir(path.join(fakeHome, '.claude'), { recursive: true })
    await fs.mkdir(path.join(fakeHome, '.cursor'), { recursive: true })
    await fs.mkdir(path.join(fakeHome, '.codex'), { recursive: true })
    const claudeDesktopDir =
      process.platform === 'win32'
        ? path.join(fakeHome, 'AppData', 'Roaming', 'Claude')
        : process.platform === 'darwin'
          ? path.join(fakeHome, 'Library', 'Application Support', 'Claude')
          : path.join(fakeHome, '.config', 'Claude')
    await fs.mkdir(claudeDesktopDir, { recursive: true })
    const codexConfigPath = path.join(fakeHome, '.codex', 'config.toml')
    await fs.writeFile(codexConfigPath, 'model = "gpt-5"\n', 'utf8')

    const env = {
      ...process.env,
      HOME: fakeHome,
      USERPROFILE: fakeHome,
      APPDATA: path.join(fakeHome, 'AppData', 'Roaming'),
      XDG_CONFIG_HOME: path.join(fakeHome, '.config'),
    }

    await execFileAsync(process.execPath, [setupScript], { env })
    await execFileAsync(process.execPath, [setupScript], { env })

    const claudeJson = JSON.parse(await fs.readFile(path.join(fakeHome, '.claude.json'), 'utf8'))
    assert.ok(claudeJson.mcpServers['video-editor'].args[0].endsWith('mcp-launcher.mjs'))
    const desktopJson = JSON.parse(await fs.readFile(path.join(claudeDesktopDir, 'claude_desktop_config.json'), 'utf8'))
    assert.ok(desktopJson.mcpServers['video-editor'])
    const cursorJson = JSON.parse(await fs.readFile(path.join(fakeHome, '.cursor', 'mcp.json'), 'utf8'))
    assert.ok(cursorJson.mcpServers['video-editor'])
    const codexToml = await fs.readFile(codexConfigPath, 'utf8')
    assert.match(codexToml, /model = "gpt-5"/)
    assert.equal((codexToml.match(/\[mcp_servers\.video-editor\]/g) ?? []).length, 1)
    assert.equal(existsSync(path.join(fakeHome, '.agents', 'skills', 'video-editor', 'SKILL.md')), true)
    assert.equal(existsSync(path.join(fakeHome, '.claude', 'skills', 'video-editor', 'SKILL.md')), true)

    await execFileAsync(process.execPath, [setupScript, '--uninstall'], { env })
    const claudeAfter = JSON.parse(await fs.readFile(path.join(fakeHome, '.claude.json'), 'utf8'))
    assert.equal(claudeAfter.mcpServers['video-editor'], undefined)
    const codexAfter = await fs.readFile(codexConfigPath, 'utf8')
    assert.match(codexAfter, /model = "gpt-5"/)
    assert.doesNotMatch(codexAfter, /\[mcp_servers\.video-editor\]/)
    assert.equal(existsSync(path.join(fakeHome, '.agents', 'skills', 'video-editor', 'SKILL.md')), false)

    // Guard against writing transient DMG (/Volumes/...), AppTranslocation, or ~/Downloads paths.
    const { detectTransientInstallPath } = await import(pathToFileURL(setupScript).href)
    assert.match(
      detectTransientInstallPath('/Volumes/Video Editor/Video Editor.app/Contents/MacOS/Video Editor', {
        home: '/Users/alice',
        platform: 'darwin',
        mode: 'packaged',
      }),
      /\/Volumes\//,
    )
    assert.match(
      detectTransientInstallPath('/private/var/folders/ab/cd/T/AppTranslocation/1234/d/Video Editor.app/Contents/MacOS/Video Editor', {
        home: '/Users/alice',
        platform: 'darwin',
        mode: 'packaged',
      }),
      /App Translocation/,
    )
    assert.match(
      detectTransientInstallPath('/Users/alice/Downloads/Video Editor.app/Contents/MacOS/Video Editor', {
        home: '/Users/alice',
        platform: 'darwin',
        mode: 'packaged',
      }),
      /Downloads/,
    )
    assert.match(
      detectTransientInstallPath('C:\\Users\\alice\\Downloads\\Video Editor\\Video Editor.exe', {
        home: 'C:\\Users\\alice',
        platform: 'win32',
        mode: 'packaged',
      }),
      /Downloads/,
    )
    assert.equal(
      detectTransientInstallPath('/Applications/Video Editor.app/Contents/MacOS/Video Editor', {
        home: '/Users/alice',
        platform: 'darwin',
        mode: 'packaged',
      }),
      null,
    )
    assert.equal(
      detectTransientInstallPath('/Volumes/ExternalSSD/Projects/video-editor/desktop/apps/standalone/scripts/mcp-launcher.mjs', {
        home: '/Users/alice',
        platform: 'darwin',
        mode: 'workspace',
      }),
      null,
    )

    // End-to-end refusal when setup-agent.mjs runs from a packaged bundle inside ~/Downloads.
    const downloadsMcp = path.join(fakeHome, 'Downloads', 'Video Editor.app', 'Contents', 'Resources', 'app', 'mcp')
    await fs.mkdir(path.join(downloadsMcp, 'server', 'src'), { recursive: true })
    await fs.copyFile(setupScript, path.join(downloadsMcp, 'setup-agent.mjs'))
    await fs.writeFile(path.join(downloadsMcp, 'launcher.mjs'), '// stub\n', 'utf8')
    await fs.writeFile(path.join(downloadsMcp, 'server', 'src', 'index.mjs'), '// stub\n', 'utf8')
    await assert.rejects(
      execFileAsync(process.execPath, [path.join(downloadsMcp, 'setup-agent.mjs')], { env }),
      (err) => err?.code === 1 && /Downloads/.test(err.stderr ?? ''),
    )
    const claudeStillClean = JSON.parse(await fs.readFile(path.join(fakeHome, '.claude.json'), 'utf8'))
    assert.equal(claudeStillClean.mcpServers['video-editor'], undefined)
  } finally {
    await fs.rm(fakeHome, { recursive: true, force: true })
  }
})

test('MCP provider guard refuses generic CLI fallback when stabilization or custom inputColor is active', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-provider-guard-'))
  const prevAddon = process.env.EDITOR_ADDON_PATH
  const prevHint = process.env.EDITOR_HOST_ADDON_HINT
  try {
    delete process.env.EDITOR_ADDON_PATH
    process.env.EDITOR_HOST_ADDON_HINT = 'Set EDITOR_ADDON_PATH to your host addon.'

    const plainProject = makeBaseProject({ m0: path.join(workDir, 'clip.mp4') })
    plainProject.timeline.items[0].stabilization = { enabled: false, method: 'Default', fov: 1.0 }
    plainProject.timeline.items[0].inputColor = 'rec709'
    assert.deepEqual(inspectHostProviderRequirements(plainProject), {
      stabilizationClipIds: [],
      customInputColors: [],
    })
    assert.doesNotThrow(() => assertGenericCliFallbackAllowed(plainProject, 'export'))

    const noneColorProject = makeBaseProject({ m0: path.join(workDir, 'clip.mp4') })
    noneColorProject.timeline.items[0].inputColor = 'none'
    assert.deepEqual(inspectHostProviderRequirements(noneColorProject), {
      stabilizationClipIds: [],
      customInputColors: [],
    })
    assert.doesNotThrow(() => assertGenericCliFallbackAllowed(noneColorProject, 'export'))
    noneColorProject.timeline.items[0].inputColor = 'NONE'
    assert.deepEqual(inspectHostProviderRequirements(noneColorProject), {
      stabilizationClipIds: [],
      customInputColors: [],
    })

    const fixturePath = path.join(
      repoRoot,
      'crates',
      'editor-engine',
      'tests',
      'fixtures',
      'testsrc2-256x144-30fps.mp4',
    )
    if (existsSync(fixturePath)) {
      const cliNoneProject = makeBaseProject({ m0: fixturePath })
      cliNoneProject.metadata.width = 64
      cliNoneProject.metadata.height = 64
      cliNoneProject.timeline.items[0].durationInFrames = 4
      cliNoneProject.timeline.items[0].sourceWidth = 256
      cliNoneProject.timeline.items[0].sourceHeight = 144
      cliNoneProject.timeline.items[0].sourceDuration = 30
      cliNoneProject.timeline.items[0].inputColor = 'none'
      const nonePath = path.join(workDir, 'none-color.json')
      await fs.writeFile(nonePath, JSON.stringify(cliNoneProject, null, 2), 'utf8')
      const frameRes = await handleToolCall('frame', { projectPath: nonePath, frame: 0 })
      assert.equal(frameRes.content[0].type, 'image')
      const noneOut = path.join(workDir, 'none-out.mp4')
      const exportRes = await handleToolCall('export', {
        projectPath: nonePath,
        outPath: noneOut,
        codec: 'av1',
        audioCodec: 'none',
        from: 0,
        to: 2,
      })
      const exportMeta = JSON.parse(exportRes.content[0].text)
      assert.equal(exportMeta.status, 'completed')
      assert.equal(existsSync(noneOut), true)
    }

    const hiddenProject = makeBaseProject({ m0: path.join(workDir, 'clip.mp4') })
    hiddenProject.timeline.tracks[0].visible = false
    hiddenProject.timeline.items[0].stabilization = { enabled: true }
    hiddenProject.timeline.items[0].inputColor = 'dlog-m'
    assert.deepEqual(inspectHostProviderRequirements(hiddenProject), {
      stabilizationClipIds: [],
      customInputColors: [],
    })

    const stabProject = makeBaseProject({ m0: path.join(workDir, 'clip.mp4') })
    stabProject.timeline.items[0].stabilization = { enabled: true, method: 'Default', fov: 1.0 }
    const stabPath = path.join(workDir, 'stab.json')
    await fs.writeFile(stabPath, JSON.stringify(stabProject, null, 2), 'utf8')

    await assert.rejects(
      handleToolCall('frame', { projectPath: stabPath, frame: 0 }),
      (err) =>
        err?.code === 'HOST_ADDON_REQUIRED' &&
        /stabilization/i.test(err.message) &&
        /Set EDITOR_ADDON_PATH to your host addon/.test(err.message),
    )
    await assert.rejects(
      handleToolCall('export', { projectPath: stabPath, outPath: path.join(workDir, 'out.mp4') }),
      (err) => err?.code === 'HOST_ADDON_REQUIRED' && /stabilization/i.test(err.message),
    )

    const colorProject = makeBaseProject({ m0: path.join(workDir, 'clip.mp4') })
    colorProject.timeline.items[0].inputColor = 'dlog-m'
    const colorPath = path.join(workDir, 'color.json')
    await fs.writeFile(colorPath, JSON.stringify(colorProject, null, 2), 'utf8')

    await assert.rejects(
      handleToolCall('frame', { projectPath: colorPath, frame: 0 }),
      (err) => err?.code === 'HOST_ADDON_REQUIRED' && /dlog-m/.test(err.message),
    )
    await assert.rejects(
      handleToolCall('export', { projectPath: colorPath, outPath: path.join(workDir, 'out-color.mp4') }),
      (err) => err?.code === 'HOST_ADDON_REQUIRED' && /dlog-m/.test(err.message),
    )

    const nestedProject = makeBaseProject({ m0: path.join(workDir, 'clip.mp4') })
    nestedProject.timeline.compositions = [
      {
        id: 'comp-1',
        name: 'Nested',
        tracks: [{ id: 'ct0', kind: 'video', visible: true, muted: false, solo: false, order: 0 }],
        items: [
          {
            id: 'nested-clip',
            trackId: 'ct0',
            type: 'video',
            from: 0,
            durationInFrames: 30,
            mediaId: 'm0',
            inputColor: 'custom-log',
          },
        ],
      },
    ]
    const nestedReq = inspectHostProviderRequirements(nestedProject)
    assert.deepEqual(nestedReq.customInputColors, ['custom-log'])
  } finally {
    if (prevAddon === undefined) delete process.env.EDITOR_ADDON_PATH
    else process.env.EDITOR_ADDON_PATH = prevAddon
    if (prevHint === undefined) delete process.env.EDITOR_HOST_ADDON_HINT
    else process.env.EDITOR_HOST_ADDON_HINT = prevHint
    await fs.rm(workDir, { recursive: true, force: true })
  }
})

test('export profile table and bitrate parser match shared UI preset rules', async () => {
  assert.equal(parseBitrateBps('128k', 'audioBitRate'), 128_000)
  assert.equal(parseBitrateBps('20m', 'bitRate'), 20_000_000)
  assert.equal(parseBitrateBps(15_000_000, 'bitRate'), 15_000_000)
  assert.throws(() => parseBitrateBps('nope', 'bitRate'))

  const exportTool = MCP_TOOLS.find((t) => t.name === 'export')
  assert.ok(exportTool?.inputSchema?.properties?.profile?.enum?.includes('instagram-reel'))
  assert.ok(exportTool?.inputSchema?.properties?.bitRate)
  assert.ok(exportTool?.inputSchema?.properties?.audioBitRate)

  const vertical60 = { metadata: { width: 2160, height: 3840, fps: 60 }, media: {}, timeline: { items: [] } }
  const ig = await resolveExportProfile('instagram-reel', vertical60, os.tmpdir())
  assert.deepEqual(ig, {
    id: 'instagram-reel',
    codec: 'h264',
    width: 1080,
    height: 1920,
    bitRate: 20_000_000,
    audioBitRate: 128_000,
    noEditList: true,
  })

  const shorts30 = await resolveExportProfile(
    'youtube-shorts',
    { metadata: { width: 1080, height: 1920, fps: 30 }, media: {}, timeline: { items: [] } },
    os.tmpdir(),
  )
  assert.equal(shorts30.bitRate, 8_000_000)
  assert.equal(shorts30.audioBitRate, 384_000)
  assert.equal(shorts30.noEditList, false)

  await assert.rejects(
    resolveExportProfile('same-as-source', vertical60, os.tmpdir()),
    /requires a video clip/,
  )
})

test('import_media resolves in-batch duplicate copies (new and modified existing) without undefined mimeType or write races', async () => {
  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-dup-import-'))
  try {
    const workspace = path.join(workDir, 'library')
    const createRes = await handleToolCall('create_project', { name: 'Dup Import Test', workspace })
    const created = JSON.parse(createRes.content[0].text)
    const projectPath = created.projectPath

    const dirA = path.join(workDir, 'copyA')
    const dirB = path.join(workDir, 'copyB')
    await fs.mkdir(dirA, { recursive: true })
    await fs.mkdir(dirB, { recursive: true })
    const fileA = path.join(dirA, 'tone.wav')
    const fileB = path.join(dirB, 'tone.wav')

    const { samples: s1, sampleRate: sr1 } = buildPulseSamples({ bpm: 120, durationSec: 1.0 })
    const wav1 = encodeWavPcm16(s1, sr1, 1)
    await fs.writeFile(fileA, wav1)
    await fs.writeFile(fileB, wav1)
    const fixedTime1 = new Date('2026-01-01T00:00:00.000Z')
    await fs.utimes(fileA, fixedTime1, fixedTime1)
    await fs.utimes(fileB, fixedTime1, fixedTime1)

    // 1. Two identical copies of a brand-new clip in one batch.
    const firstImport = JSON.parse(
      (await handleToolCall('import_media', { projectPath, files: [fileA, fileB] })).content[0].text,
    )
    assert.equal(firstImport.media.length, 2)
    assert.equal(firstImport.media[0].mediaId, firstImport.media[1].mediaId)
    assert.equal(firstImport.media[0].mimeType, 'audio/wav')
    assert.equal(firstImport.media[1].mimeType, 'audio/wav')
    assert.ok(firstImport.media[0].durationSeconds > 0.5)
    assert.ok(firstImport.media[1].durationSeconds > 0.5)
    assert.equal(firstImport.media[0].alreadyInLibrary, false)
    assert.equal(firstImport.media[1].alreadyInLibrary, true)
    const mediaId = firstImport.media[0].mediaId

    // 2. Modify both copies to a longer clip with identical updated size & mtime and re-import together.
    const { samples: s2, sampleRate: sr2 } = buildPulseSamples({ bpm: 120, durationSec: 2.5 })
    const wav2 = encodeWavPcm16(s2, sr2, 1)
    await fs.writeFile(fileA, wav2)
    await fs.writeFile(fileB, wav2)
    const fixedTime2 = new Date('2026-01-02T00:00:00.000Z')
    await fs.utimes(fileA, fixedTime2, fixedTime2)
    await fs.utimes(fileB, fixedTime2, fixedTime2)

    const secondImport = JSON.parse(
      (await handleToolCall('import_media', { projectPath, files: [fileA, fileB] })).content[0].text,
    )
    assert.equal(secondImport.media.length, 2)
    assert.equal(secondImport.media[0].mediaId, mediaId)
    assert.equal(secondImport.media[1].mediaId, mediaId)
    assert.equal(secondImport.media[0].mimeType, 'audio/wav')
    assert.equal(secondImport.media[1].mimeType, 'audio/wav')
    assert.equal(secondImport.media[0].refreshed, true)
    assert.ok(secondImport.media[0].durationSeconds > 2.0)
    assert.ok(secondImport.media[1].durationSeconds > 2.0)

    const metaOnDisk = JSON.parse(
      await fs.readFile(path.join(workspace, 'media', mediaId, 'metadata.json'), 'utf8'),
    )
    assert.equal(metaOnDisk.fileSize, wav2.length)
    assert.equal(metaOnDisk.mimeType, 'audio/wav')
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})
