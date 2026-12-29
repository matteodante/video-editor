// Every tool gives the same answer as a command and as an MCP call.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { PassThrough } from 'node:stream'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { inflateSync } from 'node:zlib'
import { findBeatModel } from '../src/beat-model.mjs'
import { runCli } from '../src/cli.mjs'
import { MCP_TOOLS, handleToolCall, resolveExportProfile, shouldUseMcpNoEditList } from '../src/tools.mjs'

const fixtureClip = fileURLToPath(
  new URL('../../../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4', import.meta.url),
)

/** Four bars of a kick at 120 BPM, 8 kHz mono PCM. */
function songWav() {
  const rate = 8000
  const samples = Buffer.alloc(rate * 8 * 2)
  for (let beat = 0; beat < 16; beat += 1) {
    for (let i = 0; i < 400; i += 1) {
      const at = beat * (rate / 2) + i
      samples.writeInt16LE(Math.round(28000 * Math.exp(-i / 120) * Math.sin((2 * Math.PI * 80 * i) / rate)), at * 2)
    }
  }
  const head = Buffer.alloc(44)
  head.write('RIFF', 0)
  head.writeUInt32LE(36 + samples.length, 4)
  head.write('WAVEfmt ', 8)
  head.writeUInt32LE(16, 16)
  head.writeUInt16LE(1, 20)
  head.writeUInt16LE(1, 22)
  head.writeUInt32LE(rate, 24)
  head.writeUInt32LE(rate * 2, 28)
  head.writeUInt16LE(2, 32)
  head.writeUInt16LE(16, 34)
  head.write('data', 36)
  head.writeUInt32LE(samples.length, 40)
  return Buffer.concat([head, samples])
}

async function makeLibrary(dir) {
  const files = {
    dir,
    clip: path.join(dir, 'clip.mp4'),
    song: path.join(dir, 'song.wav'),
    out: path.join(dir, 'out.mp4'),
    projectPath: path.join(dir, 'projects', 'p1', 'project.json'),
  }
  await fs.mkdir(path.dirname(files.projectPath), { recursive: true })
  await fs.writeFile(path.join(dir, '.freecut-workspace.json'), '{}')
  await fs.copyFile(fixtureClip, files.clip)
  await fs.writeFile(files.song, songWav())
  const track = { visible: true, muted: false, solo: false, items: [] }
  const item = {
    id: 'v0', trackId: 't0', type: 'video', mediaId: 'm0', from: 0, durationInFrames: 10, sourceWidth: 256, sourceHeight: 144,
    sourceFps: 30, sourceStart: 0, sourceDuration: 30, speed: 1,
  }
  await fs.writeFile(
    files.projectPath,
    JSON.stringify({
      schemaVersion: '2.1', id: 'p1', name: 'First', revision: 1, updatedAt: 1, metadata: { width: 320, height: 240, fps: 30 },
      media: { m0: files.clip },
      timeline: { tracks: [{ ...track, id: 't0', kind: 'video', order: 0 }, { ...track, id: 'a0', kind: 'audio', order: 1 }], items: [item] },
    }),
  )
  return files
}

async function cli(argv, stdinText) {
  const stdin = new PassThrough()
  stdin.end(stdinText ?? '')
  const written = { stdout: '', stderr: '' }
  const sink = (key) => ({ write: (text) => (written[key] += text) })
  const code = await runCli(argv, { stdin, stdout: sink('stdout'), stderr: sink('stderr'), program: 'editor-mcp' })
  return { code, ...written }
}

async function withLibraries(count, fn) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-cli-'))
  try {
    return await fn(...(await Promise.all(Array.from({ length: count }, (_, i) => makeLibrary(path.join(root, `library-${i}`))))))
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}

const rename = [{ op: 'setProjectMetadata', metadata: { backgroundColor: '#102030' } }]

/** Tool -> [command line, the same call as tool arguments]. */
const SAME_CALL = {
  catalog: () => [['catalog', 'loudness', '--no-include-sdk-methods'], { filter: 'loudness', includeSdkMethods: false }],
  search: () => [['search', 'optical flow', '--limit', '2'], { query: 'optical flow', limit: 2 }],
  probe: ({ clip }) => [['probe', clip], { mediaPath: clip }],
  beats: ({ song }) => [['beats', song], { mediaPath: song }],
  projects: ({ dir }) => [['projects', '--workspace', dir], { workspace: dir }],
  create_project: ({ dir, clip, song }) => [
    ['create-project', 'Flight', clip, song, '--fps=25', '--width=1280', '--height=720', '--workspace', dir],
    { name: 'Flight', files: [clip, song], fps: 25, width: 1280, height: 720, workspace: dir },
  ],
  import_media: ({ song, projectPath }) => [['import_media', song, '--project-path', projectPath], { files: [song], projectPath }],
  trash_project: ({ projectPath }) => [['trash-project', projectPath], { projectPath }],
  restore_project: ({ projectPath }) => [['restore-project', projectPath], { projectPath }],
  run: ({ projectPath }) => [['run', projectPath, '--commands', JSON.stringify(rename)], { projectPath, commands: rename }],
  frame: ({ projectPath }) => [['frame', projectPath, '3'], { projectPath, frame: 3 }],
  export: ({ projectPath, out }) => [
    ['export', projectPath, out, '--codec', 'av1', '--audio-codec', 'none', '--from', '0', '--to', '2'],
    { projectPath, outPath: out, codec: 'av1', audioCodec: 'none', from: 0, to: 2 },
  ],
  cli: ({ song }) => [['cli', 'loudness', song], { subcommand: 'loudness', args: [song] }],
}

/** What differs between two runs of one call: the folder, new ids, times. */
function comparable(text, { dir }) {
  return text
    .replaceAll(JSON.stringify(dir).slice(1, -1), '<dir>')
    .replace(/[0-9a-f]{8}-[0-9a-f-]{27}/g, '<uuid>')
    .replace(/("projectId": |projects[/\\]+)"?(?!p1\b)[0-9A-Za-z]{8}/g, '$1<id>')
    .replace(/\d{4}-\d\d-\d\dT[\d:.]+Z/g, '<time>')
    .replace(/"durationMs": \d+|[\d.]+ frames a second/g, '<speed>')
}

for (const { name } of MCP_TOOLS) {
  const skip = name === 'beats' && !findBeatModel() && 'the beat model is not fetched'
  test(`${name} is the same as a command and as a tool`, { skip }, async () => {
    assert.ok(SAME_CALL[name], `add ${name} to SAME_CALL`)
    await withLibraries(2, async (a, b) => {
      const asCommand = await cli(SAME_CALL[name](a)[0])
      const asTool = await handleToolCall(name, SAME_CALL[name](b)[1])
      assert.equal(asCommand.code, 0, asCommand.stderr)
      const text = asTool.content.find((part) => part.type === 'text').text
      const image = asTool.content.find((part) => part.type === 'image')
      if (image) {
        const { path: saved, ...meta } = JSON.parse(asCommand.stdout)
        const { path: _kept, ...expected } = JSON.parse(text)
        assert.deepEqual(meta, expected)
        assert.equal((await fs.readFile(saved)).toString('base64'), image.data)
        await fs.rm(saved)
        return
      }
      assert.equal(comparable(asCommand.stdout, a), `${comparable(text, b)}\n`)
    })
  })
}

test('a native subcommand works without `cli` in front', async () => {
  await withLibraries(1, async (library) => {
    const [short, long, flagged] = [
      await cli(['loudness', library.song]),
      await cli(['cli', 'loudness', library.song]),
      await cli(['cli', '--subcommand', 'loudness', '--args', library.song]),
    ]
    assert.equal(short.code, 0, short.stderr)
    assert.equal(flagged.code, 0, flagged.stderr)
    assert.equal(comparable(short.stdout, library), comparable(long.stdout, library))
    assert.equal(comparable(flagged.stdout, library), comparable(long.stdout, library))
  })
})

test('JSON arguments also come from a file or from stdin', async () => {
  await withLibraries(1, async (library) => {
    const file = path.join(library.dir, 'commands.json')
    await fs.writeFile(file, JSON.stringify(rename))
    const dryRun = async (commands, stdinText) => {
      const { code, stdout, stderr } = await cli(['run', library.projectPath, '--dry-run', '--commands', commands], stdinText)
      assert.equal(code, 0, stderr)
      return comparable(stdout, library)
    }
    const inline = await dryRun(JSON.stringify(rename))
    assert.match(inline, /setProjectMetadata/)
    assert.equal(await dryRun(`@${file}`), inline)
    assert.equal(await dryRun('-', JSON.stringify(rename)), inline)
  })
})

test('a picture is kept where --out-path says', async () => {
  await withLibraries(1, async ({ dir, projectPath }) => {
    const outPath = path.join(dir, 'still.png')
    const { code, stdout, stderr } = await cli(['frame', projectPath, '0', '--out-path', outPath])
    assert.equal(code, 0, stderr)
    assert.equal(JSON.parse(stdout).path, outPath)
    assert.equal((await fs.readFile(outPath)).subarray(1, 4).toString(), 'PNG')
  })
})

test('wrong usage exits 2 and says where to look; a tool that fails exits 1', async () => {
  const usage = [
    [['nope'], /unknown command "nope"/],
    [['cli'], /missing --subcommand|missing <subcommand>/],
    [['cli', 'nope'], /Unknown or disallowed `cli` subcommand/],
    [['probe'], /missing --media-path/],
    [['probe', 'a.mp4', 'b.mp4'], /unexpected argument "b\.mp4"/],
    [['probe', '--size', '3'], /unknown flag --size \(--media-path\)/],
    [['search', 'cut', '--limit', 'many'], /--limit is a number/],
    [['search', 'cut', '--limit'], /--limit needs a value/],
    [['run', 'p.json', '--command', 'null'], /--command is a JSON object/],
    [['run', 'p.json', '--command', '123'], /--command is a JSON object/],
    [['run', 'p.json', '--commands', '{"op":1}'], /--commands is a JSON array/],
    [['run', 'p.json', '--commands', 'cut'], /--commands is not valid JSON/],
    [['run', 'p.json', '--commands', `@${path.join(os.tmpdir(), 'no-such-commands.json')}`], /could not read/i],
    [['run', 'p.json', '--no-dry-run=true'], /--no-dry-run takes no value/],
    [['run', 'p.json', '--project-path', 'q.json', '--project-path', 'r.json'], /--project-path is given twice/],
  ]
  for (const [argv, message] of usage) {
    const { code, stdout, stderr } = await cli(argv)
    assert.equal(code, 2, argv.join(' '))
    assert.equal(stdout, '')
    assert.match(stderr, message)
    assert.match(stderr, /See `editor-mcp.* --help`/)
  }
  const failed = await cli(['frame', path.join(os.tmpdir(), 'no-such-project.json'), '0'])
  assert.equal(failed.code, 1)
  assert.match(failed.stderr, /no-such-project\.json/)
})

test('help lists every tool, and every argument of one', async () => {
  const { stdout } = await cli(['--help'])
  for (const { name, title } of MCP_TOOLS) {
    assert.ok(stdout.includes(name.replace('_', '-')) && stdout.includes(title), name)
  }
  assert.deepEqual(await cli([]), await cli(['--help']))
  const frame = await cli(['help', 'frame'])
  for (const flag of ['--project-path', '--frame', '--out-path']) assert.ok(frame.stdout.includes(flag), flag)
  assert.deepEqual(await cli(['frame', '--help']), frame)
  const cliHelp = await cli(['cli', '--help'])
  assert.match(cliHelp.stdout, /usage: editor-mcp cli <subcommand> \[args\.\.\.\]/)
  const runHelp = await cli(['run', '--help'])
  assert.ok(runHelp.stdout.includes('--summary'), runHelp.stdout)
})

test('run --summary returns a compact summary with capped changedItemIds while default keeps deltas', async () => {
  await withLibraries(1, async ({ dir, projectPath }) => {
    const batch = Array.from({ length: 60 }, (_, i) => ({
      op: 'addLayer',
      spec: {
        id: `txt-${i}`,
        trackId: 't0',
        from: i * 10,
        durationInFrames: 10,
        payload: { kind: 'text', text: `Title ${i}` },
      },
    }))
    const batchFile = path.join(dir, 'batch.json')
    await fs.writeFile(batchFile, JSON.stringify(batch))

    // Default dry-run keeps full deltas untouched.
    const full = await cli(['run', projectPath, '--dry-run', '--commands', `@${batchFile}`])
    assert.equal(full.code, 0, full.stderr)
    const fullJson = JSON.parse(full.stdout)
    assert.equal(Array.isArray(fullJson.deltas), true)
    assert.equal(fullJson.deltas.length, 60)

    // CLI --summary returns a short summary and caps changedItemIds at 50.
    const summaryCli = await cli(['run', projectPath, '--dry-run', '--summary', '--commands', `@${batchFile}`])
    assert.equal(summaryCli.code, 0, summaryCli.stderr)
    const summaryJson = JSON.parse(summaryCli.stdout)
    assert.equal(summaryJson.saved, false)
    assert.equal(summaryJson.revision, 61)
    assert.equal(summaryJson.commandsApplied, 60)
    assert.equal(summaryJson.changedItemCount, 60)
    assert.equal(summaryJson.changedItemIds.length, 50)
    assert.equal(summaryJson.changedItemIdsTruncated, true)
    assert.equal('errors' in summaryJson, false)
    assert.equal('delta' in summaryJson, false)
    assert.equal('deltas' in summaryJson, false)
    assert.ok(summaryCli.stdout.length < full.stdout.length / 4, `expected compact summary (${summaryCli.stdout.length} vs ${full.stdout.length})`)

    // MCP tool call with summary: true matches and persists when not dryRun.
    const mcpRes = await handleToolCall('run', { projectPath, commands: batch, summary: true })
    const mcpJson = JSON.parse(mcpRes.content[0].text)
    assert.equal(mcpJson.saved, true)
    assert.equal(mcpJson.revision, 61)
    assert.equal(mcpJson.commandsApplied, 60)
    assert.equal(mcpJson.changedItemCount, 60)
    assert.equal(mcpJson.changedItemIds.length, 50)
    assert.equal(mcpJson.changedItemIdsTruncated, true)
    assert.equal('errors' in mcpJson, false)
    assert.equal('delta' in mcpJson, false)
    assert.equal('deltas' in mcpJson, false)
  })
})

test('run, frame and export do not hang or read stdin when given files and stdin stays open', async () => {
  const entry = fileURLToPath(new URL('../src/index.mjs', import.meta.url))
  await withLibraries(1, async ({ dir, projectPath, out }) => {
    const cmdFile = path.join(dir, 'cmds.json')
    const frameOut = path.join(dir, 'open-stdin.png')
    await fs.writeFile(cmdFile, JSON.stringify(rename))

    // In-process check: an unclosed stdin stream that fails if read must never be touched.
    const untouchedStdin = {
      async *[Symbol.asyncIterator]() {
        throw new Error('stdin must not be read when --commands uses @file')
      },
    }
    const sink = { write: () => {} }
    const directCode = await runCli(['run', projectPath, '--dry-run', '--commands', `@${cmdFile}`], {
      stdin: untouchedStdin,
      stdout: sink,
      stderr: sink,
      program: 'editor-mcp',
    })
    assert.equal(directCode, 0)

    // Subprocess check: keep child.stdin open with nothing written for run, frame, and export.
    const runWithOpenStdin = (args) =>
      new Promise((resolve, reject) => {
        const child = spawn(process.execPath, [entry, ...args], {
          stdio: ['pipe', 'pipe', 'pipe'],
          env: process.env,
        })
        let stdout = ''
        let stderr = ''
        child.stdout.on('data', (chunk) => {
          stdout += chunk
        })
        child.stderr.on('data', (chunk) => {
          stderr += chunk
        })
        const timer = setTimeout(() => {
          child.kill('SIGKILL')
          reject(new Error(`command hung with open stdin: ${args.join(' ')}\nstderr: ${stderr}`))
        }, 15_000)
        child.on('error', (err) => {
          clearTimeout(timer)
          reject(err)
        })
        child.on('exit', (code, signal) => {
          clearTimeout(timer)
          child.stdin.destroy()
          resolve({ code, signal, stdout, stderr })
        })
      })

    const runRes = await runWithOpenStdin(['run', projectPath, '--commands', `@${cmdFile}`])
    assert.equal(runRes.code, 0, runRes.stderr)
    assert.equal(JSON.parse(runRes.stdout).saved, true)

    const frameRes = await runWithOpenStdin(['frame', projectPath, '0', '--out-path', frameOut])
    assert.equal(frameRes.code, 0, frameRes.stderr)
    assert.equal((await fs.readFile(frameOut)).subarray(1, 4).toString(), 'PNG')

    const exportRes = await runWithOpenStdin([
      'export',
      projectPath,
      out,
      '--codec',
      'h264',
      '--audio-codec',
      'none',
      '--from',
      '0',
      '--to',
      '2',
    ])
    assert.equal(exportRes.code, 0, exportRes.stderr)
    assert.equal(JSON.parse(exportRes.stdout).status, 'completed')
  })
})

test('project folder resolves to project.json inside it, and non-project folders fail cleanly without EISDIR', async () => {
  await withLibraries(1, async ({ dir, projectPath, out }) => {
    const projectDir = path.dirname(projectPath)
    const emptyFolder = path.join(dir, 'not-a-project')
    await fs.mkdir(emptyFolder)

    // Passing the project folder works for run, frame, and export.
    const runDirRes = await cli(['run', projectDir, '--inspect'])
    assert.equal(runDirRes.code, 0, runDirRes.stderr)
    assert.equal(JSON.parse(runDirRes.stdout).project.id, 'p1')

    const exportDirRes = await cli([
      'export',
      projectDir,
      out,
      '--codec',
      'h264',
      '--audio-codec',
      'none',
      '--from',
      '0',
      '--to',
      '1',
    ])
    assert.equal(exportDirRes.code, 0, exportDirRes.stderr)
    assert.equal(JSON.parse(exportDirRes.stdout).status, 'completed')

    // Passing a folder without project.json fails cleanly with exit 1 and no EISDIR.
    for (const argv of [
      ['run', emptyFolder, '--inspect'],
      ['frame', emptyFolder, '0'],
      ['export', emptyFolder, out],
    ]) {
      const failed = await cli(argv)
      assert.equal(failed.code, 1, argv.join(' '))
      assert.match(failed.stderr, /is a folder, not a project\.json/)
      assert.doesNotMatch(failed.stderr, /EISDIR/)
    }

    // Passing a folder to probe or import_media fails cleanly too.
    const badProbe = await cli(['probe', emptyFolder])
    assert.equal(badProbe.code, 1)
    assert.match(badProbe.stderr, /is a folder, not a media file/)
    assert.doesNotMatch(badProbe.stderr, /EISDIR/)

    const badImport = await cli(['import-media', emptyFolder, '--project-path', projectPath])
    assert.equal(badImport.code, 1)
    assert.match(badImport.stderr, /is a folder, not a media file/)
    assert.doesNotMatch(badImport.stderr, /EISDIR/)
  })
})

test('run and import_media warn when .project-open.json names a live PID and clean up stale markers', async () => {
  await withLibraries(1, async ({ projectPath, song }) => {
    const markerPath = path.join(path.dirname(projectPath), '.project-open.json')

    // 1. Live PID: warn (never refuse) on both run and import_media.
    await fs.writeFile(markerPath, JSON.stringify({ pid: process.pid, projectId: 'p1', openedAt: Date.now() }))
    const runRes = await cli(['run', projectPath, '--commands', JSON.stringify(rename)])
    assert.equal(runRes.code, 0, runRes.stderr)
    const runOut = JSON.parse(runRes.stdout)
    assert.equal(runOut.saved, true)
    assert.ok(
      runOut.warnings?.some((w) => w.includes('currently open in the desktop app') && w.includes(`PID ${process.pid}`)),
      `expected open-project warning, got ${JSON.stringify(runOut.warnings)}`,
    )

    const importRes = await cli(['import-media', song, '--project-path', projectPath])
    assert.equal(importRes.code, 0, importRes.stderr)
    const importOut = JSON.parse(importRes.stdout)
    assert.ok(
      importOut.warnings?.some((w) => w.includes('currently open in the desktop app')),
      `expected open-project warning on import_media, got ${JSON.stringify(importOut.warnings)}`,
    )

    // 2. Dead PID: stale marker is cleaned up silently and emits no open-project warning.
    const deadPid = await new Promise((resolve, reject) => {
      const child = spawn(process.execPath, ['-e', 'process.exit(0)'], { stdio: 'ignore' })
      child.on('error', reject)
      child.on('exit', () => resolve(child.pid))
    })
    await fs.writeFile(markerPath, JSON.stringify({ pid: deadPid, projectId: 'p1', openedAt: 1 }))
    const staleRun = await cli(['run', projectPath, '--dry-run', '--commands', JSON.stringify(rename)])
    assert.equal(staleRun.code, 0, staleRun.stderr)
    const staleOut = JSON.parse(staleRun.stdout)
    assert.ok(
      !(staleOut.warnings ?? []).some((w) => w.includes('currently open')),
      `did not expect warning for dead PID ${deadPid}, got ${JSON.stringify(staleOut.warnings)}`,
    )
    await assert.rejects(fs.stat(markerPath), { code: 'ENOENT' })
  })
})

test('export supports shared delivery profiles, explicit overrides, width/height pairing, and platform guards', async () => {
  await withLibraries(1, async ({ dir, projectPath }) => {
    // 1. Instagram Reel profile sets h264, 128k audio, edit-list-free muxing, and fits 1080p box.
    const reelOut = path.join(dir, 'reel.mp4')
    const reelRes = await cli([
      'export',
      projectPath,
      reelOut,
      '--profile',
      'instagram-reel',
      '--audio-codec',
      'none',
      '--from',
      '0',
      '--to',
      '2',
    ])
    assert.equal(reelRes.code, 0, reelRes.stderr)
    const reelMeta = JSON.parse(reelRes.stdout)
    assert.equal(reelMeta.status, 'completed')
    assert.equal(reelMeta.profile, 'instagram-reel')
    assert.equal(reelMeta.codec, 'h264')
    assert.equal(reelMeta.bitRate, 12_000_000)
    assert.equal(reelMeta.audioBitRate, 128_000)
    assert.equal(reelMeta.noEditList, true)

    // 2. Explicit codec, bitRate, audioBitRate, and width/height override the profile.
    const overrideOut = path.join(dir, 'override.mp4')
    const overrideRes = await cli([
      'export',
      projectPath,
      overrideOut,
      '--profile',
      'instagram-reel',
      '--codec',
      'hevc',
      '--bit-rate',
      '15000000',
      '--audio-bit-rate',
      '256000',
      '--width',
      '320',
      '--height',
      '240',
      '--audio-codec',
      'none',
      '--from',
      '0',
      '--to',
      '2',
    ])
    assert.equal(overrideRes.code, 0, overrideRes.stderr)
    const overrideMeta = JSON.parse(overrideRes.stdout)
    assert.equal(overrideMeta.codec, 'hevc')
    assert.equal(overrideMeta.bitRate, 15_000_000)
    assert.equal(overrideMeta.audioBitRate, 256_000)
    assert.equal(overrideMeta.width, 320)
    assert.equal(overrideMeta.height, 240)

    // 3. Passing width without height fails cleanly with exit code 1.
    const unpaired = await cli(['export', projectPath, path.join(dir, 'bad.mp4'), '--width', '320'])
    assert.equal(unpaired.code, 1)
    assert.match(unpaired.stderr, /width.*height.*together/i)

    // 4. Platform guard: master-prores is refused cleanly on non-macOS hosts.
    if (process.platform !== 'darwin') {
      const prores = await cli(['export', projectPath, path.join(dir, 'p.mov'), '--profile', 'master-prores'])
      assert.equal(prores.code, 1)
      assert.match(prores.stderr, /macOS/i)
    }
  })
})

test('SVG files probe, generate media library thumbnails, and render frames', async () => {
  await withLibraries(1, async ({ dir, projectPath }) => {
    const svgPath = path.join(dir, 'badge.svg')
    await fs.writeFile(
      svgPath,
      '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40" viewBox="0 0 80 40"><rect width="80" height="40" fill="#22aa44"/></svg>',
    )

    const probed = await cli(['probe', svgPath])
    assert.equal(probed.code, 0, probed.stderr)
    const probeJson = JSON.parse(probed.stdout)
    assert.equal(probeJson.mediaType, 'image')
    assert.equal(probeJson.mimeType, 'image/svg+xml')
    assert.equal(probeJson.width, 80)
    assert.equal(probeJson.height, 40)

    const imported = await cli(['import-media', svgPath, '--project-path', projectPath])
    assert.equal(imported.code, 0, imported.stderr)
    const media = JSON.parse(imported.stdout).media[0]
    assert.equal(media.mimeType, 'image/svg+xml')
    assert.equal(media.width, 80)
    assert.equal(media.height, 40)
    const thumbBuf = await fs.readFile(path.join(dir, 'media', media.mediaId, 'thumbnail.jpg'))
    assert.equal(thumbBuf.subarray(1, 4).toString(), 'PNG')

    const add = await cli([
      'run',
      projectPath,
      '--command',
      JSON.stringify({
        op: 'insertItems',
        itemsJson: JSON.stringify([
          {
            id: 'svg-item',
            trackId: 't0',
            from: 0,
            durationInFrames: 10,
            type: 'image',
            mediaId: media.mediaId,
            sourceWidth: 80,
            sourceHeight: 40,
            transform: { x: 0, y: 0, width: 320, height: 160 },
          },
        ]),
      }),
    ])
    assert.equal(add.code, 0, add.stderr)

    const frameOut = path.join(dir, 'svg-frame.png')
    const rendered = await cli(['frame', projectPath, '0', '--out-path', frameOut])
    assert.equal(rendered.code, 0, rendered.stderr)
    assert.equal((await fs.readFile(frameOut)).subarray(1, 4).toString(), 'PNG')

    // SVGs with <text> elements surface a visible warning on probe and import-media.
    const textSvgPath = path.join(dir, 'label.svg')
    await fs.writeFile(
      textSvgPath,
      '<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40"><rect width="120" height="40" fill="#111"/><text x="8" y="24" fill="#fff">Hi</text></svg>',
    )
    const probedText = await cli(['probe', textSvgPath])
    assert.equal(probedText.code, 0, probedText.stderr)
    const probedTextJson = JSON.parse(probedText.stdout)
    assert.ok(
      Array.isArray(probedTextJson.warnings) &&
        probedTextJson.warnings.some((w) => w.includes('<text>')),
      `expected <text> warning from probe, got ${probedText.stdout}`,
    )
    const importedText = await cli(['import-media', textSvgPath, '--project-path', projectPath])
    assert.equal(importedText.code, 0, importedText.stderr)
    const importedTextJson = JSON.parse(importedText.stdout)
    assert.ok(
      Array.isArray(importedTextJson.warnings) &&
        importedTextJson.warnings.some((w) => w.includes('<text>')),
      `expected <text> warning from import-media, got ${importedText.stdout}`,
    )
  })
})

test('patchItems and insertItems warnings reach both summary and default run replies', async () => {
  await withLibraries(1, async ({ projectPath }) => {
    const insertCmd = {
      op: 'insertItems',
      itemsJson: JSON.stringify([
        {
          id: 'warn-txt',
          type: 'text',
          trackId: 't0',
          from: 0,
          durationInFrames: 30,
          text: 'Hello',
          fontWeight: 200,
        },
      ]),
    }
    const inserted = await cli(['run', projectPath, '--summary', '--command', JSON.stringify(insertCmd)])
    assert.equal(inserted.code, 0, inserted.stderr)
    const insertedJson = JSON.parse(inserted.stdout)
    assert.ok(
      Array.isArray(insertedJson.warnings) &&
        insertedJson.warnings.some((w) => w.includes('200') && w.includes('normal (400)')),
      `expected insertItems fontWeight warning in summary reply, got ${inserted.stdout}`,
    )

    const patchSummary = await cli([
      'run',
      projectPath,
      '--summary',
      '--command',
      JSON.stringify({
        op: 'patchItems',
        patchesJson: JSON.stringify([{ id: 'warn-txt', fontWeight: 900 }]),
      }),
    ])
    assert.equal(patchSummary.code, 0, patchSummary.stderr)
    const patchSummaryJson = JSON.parse(patchSummary.stdout)
    assert.ok(
      Array.isArray(patchSummaryJson.warnings) &&
        patchSummaryJson.warnings.some((w) => w.includes('900') && w.includes('bold (700)')),
      `expected patchItems fontWeight warning in summary reply, got ${patchSummary.stdout}`,
    )

    const patchFull = await cli([
      'run',
      projectPath,
      '--command',
      JSON.stringify({
        op: 'patchItems',
        patchesJson: JSON.stringify([{ id: 'warn-txt', fontWeight: 100 }]),
      }),
    ])
    assert.equal(patchFull.code, 0, patchFull.stderr)
    const patchFullJson = JSON.parse(patchFull.stdout)
    assert.ok(
      Array.isArray(patchFullJson.warnings) &&
        patchFullJson.warnings.some((w) => w.includes('100') && w.includes('normal (400)')),
      `expected patchItems warning in top-level default reply, got ${patchFull.stdout}`,
    )
    assert.ok(
      Array.isArray(patchFullJson.delta?.warnings) &&
        patchFullJson.delta.warnings.some((w) => w.includes('100') && w.includes('normal (400)')),
      `expected patchItems warning in delta.warnings, got ${patchFull.stdout}`,
    )
  })
})

test('frame CLI fallback uses --export semantics (omits guide layers) matching export', async () => {
  await withLibraries(1, async ({ dir, projectPath }) => {
    const addGuide = await cli([
      'run',
      projectPath,
      '--command',
      JSON.stringify({
        op: 'insertItems',
        itemsJson: JSON.stringify([
          {
            id: 'guide-rect',
            type: 'shape',
            shapeType: 'rectangle',
            trackId: 't0',
            from: 0,
            durationInFrames: 10,
            fillColor: '#ff0000',
            isGuide: true,
            transform: { x: 0, y: 0, width: 320, height: 180 },
          },
        ]),
      }),
    ])
    assert.equal(addGuide.code, 0, addGuide.stderr)

    const frameOut = path.join(dir, 'frame-guide.png')
    const frameRes = await cli(['frame', projectPath, '0', '--out-path', frameOut])
    assert.equal(frameRes.code, 0, frameRes.stderr)

    const seqDir = path.join(dir, 'export-guide')
    const exportRes = await cli([
      'export',
      projectPath,
      seqDir,
      '--codec',
      'png_8',
      '--audio-codec',
      'none',
      '--alpha-mode',
      'none',
      '--from',
      '0',
      '--to',
      '1',
    ])
    assert.equal(exportRes.code, 0, exportRes.stderr)

    const framePng = await fs.readFile(frameOut)
    const seqFiles = (await fs.readdir(seqDir)).filter((f) => f.endsWith('.png')).sort()
    assert.ok(seqFiles.length >= 1, 'expected exported PNG frame')
    const exportPng = await fs.readFile(path.join(seqDir, seqFiles[0]))
    const decodeRgba8Png = (buf) => {
      assert.equal(buf.subarray(1, 4).toString(), 'PNG')
      let pos = 8
      let width = 0
      let height = 0
      const idats = []
      while (pos + 8 <= buf.length) {
        const len = buf.readUInt32BE(pos)
        const type = buf.subarray(pos + 4, pos + 8).toString('ascii')
        const data = buf.subarray(pos + 8, pos + 8 + len)
        if (type === 'IHDR') {
          width = data.readUInt32BE(0)
          height = data.readUInt32BE(4)
          assert.equal(data[8], 8, 'expected 8-bit PNG')
          assert.equal(data[9], 6, 'expected RGBA PNG')
        } else if (type === 'IDAT') {
          idats.push(data)
        } else if (type === 'IEND') {
          break
        }
        pos += 12 + len
      }
      const raw = inflateSync(Buffer.concat(idats))
      const stride = width * 4
      const rgba = Buffer.alloc(height * stride)
      for (let y = 0; y < height; y++) {
        const filter = raw[y * (stride + 1)]
        const src = y * (stride + 1) + 1
        const dst = y * stride
        for (let x = 0; x < stride; x++) {
          const a = x >= 4 ? rgba[dst + x - 4] : 0
          const b = y > 0 ? rgba[dst - stride + x] : 0
          const c = x >= 4 && y > 0 ? rgba[dst - stride + x - 4] : 0
          let recon = raw[src + x]
          if (filter === 1) recon += a
          else if (filter === 2) recon += b
          else if (filter === 3) recon += (a + b) >> 1
          else if (filter === 4) {
            const p = a + b - c
            const pa = Math.abs(p - a)
            const pb = Math.abs(p - b)
            const pc = Math.abs(p - c)
            recon += pa <= pb && pa <= pc ? a : pb <= pc ? b : c
          }
          rgba[dst + x] = recon & 0xff
        }
      }
      return { width, height, rgba }
    }
    const a = decodeRgba8Png(framePng)
    const b = decodeRgba8Png(exportPng)
    assert.deepEqual([a.width, a.height], [b.width, b.height])
    let maxDiff = 0
    let redGuidePixels = 0
    for (let i = 0; i < a.rgba.length; i += 4) {
      for (let c = 0; c < 4; c++) maxDiff = Math.max(maxDiff, Math.abs(a.rgba[i + c] - b.rgba[i + c]))
      if (a.rgba[i] > 240 && a.rgba[i + 1] < 15 && a.rgba[i + 2] < 15) redGuidePixels += 1
    }
    assert.ok(
      redGuidePixels < (a.width * a.height) / 2,
      `full-frame guide layer (#ff0000) must be omitted via --export (got ${redGuidePixels}/${a.width * a.height} red pixels)`,
    )
    assert.ok(
      maxDiff <= 1,
      `MCP frame CLI fallback pixels must match export PNG within 1 LSB (got maxDiff=${maxDiff})`,
    )
  })
})

test('resolveExportProfile same-as-source skips disabled video clips and noEditList matches UI/Rust gates', async () => {
  await withLibraries(1, async ({ dir, clip }) => {
    const projectDoc = {
      schemaVersion: '2.1',
      metadata: { width: 256, height: 144, fps: 30 },
      media: {
        disabledMedia: path.join(dir, 'does-not-exist.mp4'),
        activeMedia: clip,
      },
      timeline: {
        items: [
          { id: 'v-off', type: 'video', enabled: false, mediaId: 'disabledMedia' },
          { id: 'v-on', type: 'video', enabled: true, mediaId: 'activeMedia' },
        ],
      },
    }
    const resolved = await resolveExportProfile('same-as-source', projectDoc, dir)
    assert.equal(resolved.width, 256)
    assert.equal(resolved.height, 144)

    const allDisabledDoc = {
      ...projectDoc,
      timeline: {
        items: [{ id: 'v-off', type: 'video', enabled: false, mediaId: 'activeMedia' }],
      },
    }
    await assert.rejects(
      () => resolveExportProfile('same-as-source', allDisabledDoc, dir),
      /same-as-source/,
    )

    const igProfile = { noEditList: true }
    assert.equal(
      shouldUseMcpNoEditList({ resolvedProfile: igProfile, normalizedCodec: 'h264', outPath: '/tmp/reel.mp4' }),
      true,
    )
    assert.equal(
      shouldUseMcpNoEditList({ resolvedProfile: igProfile, normalizedCodec: 'hevc', outPath: '/tmp/reel.mp4' }),
      false,
    )
    assert.equal(
      shouldUseMcpNoEditList({ resolvedProfile: igProfile, normalizedCodec: 'h264', hdr: 'pq', outPath: '/tmp/reel.mp4' }),
      false,
    )
    assert.equal(
      shouldUseMcpNoEditList({ resolvedProfile: igProfile, normalizedCodec: 'h264', outPath: '/tmp/reel.mkv' }),
      false,
    )
    assert.equal(
      shouldUseMcpNoEditList({ resolvedProfile: igProfile, normalizedCodec: 'h264', outPath: '/tmp/reel.webm' }),
      false,
    )
    assert.equal(
      shouldUseMcpNoEditList({ resolvedProfile: igProfile, normalizedCodec: 'h264', isSequence: true, outPath: '/tmp/seq' }),
      false,
    )
  })
})

test('CLI trash-project, restore-project, and projects --trashed round-trip and enforce guards', async () => {
  await withLibraries(1, async ({ dir, projectPath }) => {
    const projectsHelp = await cli(['projects', '--help'])
    assert.equal(projectsHelp.code, 0)
    assert.ok(projectsHelp.stdout.includes('--trashed'), projectsHelp.stdout)

    const trashHelp = await cli(['trash-project', '--help'])
    assert.equal(trashHelp.code, 0)
    assert.match(trashHelp.stdout, /usage: editor-mcp trash-project <projectPath>/)

    const restoreHelp = await cli(['restore-project', '--help'])
    assert.equal(restoreHelp.code, 0)
    assert.match(restoreHelp.stdout, /usage: editor-mcp restore-project <projectPath>/)

    // Missing projectPath exits 2 even when EDITOR_PROJECT is set.
    const prevEnv = process.env.EDITOR_PROJECT
    process.env.EDITOR_PROJECT = projectPath
    try {
      const missingTrash = await cli(['trash-project'])
      assert.equal(missingTrash.code, 2)
      assert.match(missingTrash.stderr, /missing --project-path/)
      const missingRestore = await cli(['restore-project'])
      assert.equal(missingRestore.code, 2)
      assert.match(missingRestore.stderr, /missing --project-path/)
    } finally {
      if (prevEnv === undefined) delete process.env.EDITOR_PROJECT
      else process.env.EDITOR_PROJECT = prevEnv
    }

    // Open-project marker with live PID refuses trash-project with exit 1.
    const openMarker = path.join(path.dirname(projectPath), '.project-open.json')
    await fs.writeFile(openMarker, JSON.stringify({ pid: process.pid, projectId: 'p1', openedAt: Date.now() }))
    const openRefused = await cli(['trash-project', projectPath])
    assert.equal(openRefused.code, 1)
    assert.match(openRefused.stderr, /open in the desktop app/)
    assert.match(openRefused.stderr, /\[PROJECT_OPEN\]/)
    await fs.rm(openMarker, { force: true })

    // Not trashed restore succeeds and says so.
    const notTrashed = await cli(['restore-project', projectPath])
    assert.equal(notTrashed.code, 0, notTrashed.stderr)
    const notTrashedJson = JSON.parse(notTrashed.stdout)
    assert.equal(notTrashedJson.restored, false)
    assert.match(notTrashedJson.message, /not in the trash/i)

    // Trash -> projects --trashed lists it -> default projects omits it -> restore -> default lists it again.
    const trashed = await cli(['trash-project', projectPath])
    assert.equal(trashed.code, 0, trashed.stderr)
    const trashedJson = JSON.parse(trashed.stdout)
    assert.equal(trashedJson.trashed, true)
    assert.equal(trashedJson.alreadyTrashed, false)

    const activeList = await cli(['projects', '--workspace', dir])
    assert.equal(activeList.code, 0, activeList.stderr)
    assert.deepEqual(JSON.parse(activeList.stdout).projects, [])

    const trashedList = await cli(['projects', '--trashed', '--workspace', dir])
    assert.equal(trashedList.code, 0, trashedList.stderr)
    const trashedItems = JSON.parse(trashedList.stdout).projects
    assert.equal(trashedItems.length, 1)
    assert.equal(trashedItems[0].projectId, 'p1')
    assert.equal(trashedItems[0].projectPath, projectPath)
    assert.equal(trashedItems[0].deletedAt, trashedJson.deletedAt)

    const restored = await cli(['restore-project', projectPath])
    assert.equal(restored.code, 0, restored.stderr)
    assert.equal(JSON.parse(restored.stdout).restored, true)

    const activeAgain = await cli(['projects', '--workspace', dir])
    assert.equal(activeAgain.code, 0, activeAgain.stderr)
    assert.deepEqual(
      JSON.parse(activeAgain.stdout).projects.map((p) => p.projectId),
      ['p1'],
    )

    // Path outside a library and missing project.json both exit 1.
    const outside = await cli(['trash-project', path.join(dir, 'outside.json')])
    assert.equal(outside.code, 1)
    assert.match(outside.stderr, /not in a project library/)

    const missing = await cli(['restore-project', path.join(dir, 'projects', 'missing', 'project.json')])
    assert.equal(missing.code, 1)
    assert.match(missing.stderr, /does not exist/)
  })
})

test('native version and help work through the command line', async () => {
  const version = await cli(['--version'])
  assert.equal(version.code, 0, version.stderr)
  assert.match(version.stdout, /^editor \d+\.\d+\.\d+/)
  assert.deepEqual(await cli(['-V']), version)
  for (const name of ['loudness', 'transcribe', 'captions', 'scenes', 'proxy', 'render-queue']) {
    const help = await cli([name, '--help'])
    assert.equal(help.code, 0, help.stderr)
    assert.ok(help.stdout.startsWith(`usage: editor-mcp ${name} `), help.stdout)
    assert.deepEqual(await cli([name, '-h']), help)
    assert.deepEqual(await cli(['help', name]), help)
    assert.deepEqual(await cli(['--help', name]), help)
    assert.deepEqual(await cli(['-h', name]), help)
    assert.deepEqual(await cli(['cli', name, '--help']), help)
    assert.deepEqual(await cli(['cli', name, '-h']), help)
    assert.deepEqual(await cli(['cli', '--subcommand', name, '--args', '--help']), help)
  }
  assert.deepEqual(await cli(['render-queue', 'run', '--help']), await cli(['render-queue', '--help']))
  assert.deepEqual(await cli(['cli', 'render-queue', 'run', '--help']), await cli(['render-queue', '--help']))
  assert.deepEqual(await cli(['cli', '--subcommand', 'proxy', '--help']), await cli(['cli', '--help']))
  const runHelp = await cli(['run', '--help'])
  assert.equal(runHelp.code, 0, runHelp.stderr)
  assert.deepEqual(await cli(['run', 'proj.json', '--help']), runHelp)
  assert.deepEqual(await cli(['run', 'proj.json', '-h']), runHelp)
  assert.deepEqual(await cli(['--help', 'run']), runHelp)
  assert.deepEqual(await cli(['-h', 'run']), runHelp)
  const searchDashH = await cli(['search', '--', '-h'])
  assert.equal(searchDashH.code, 0, searchDashH.stderr)
  assert.ok(Array.isArray(JSON.parse(searchDashH.stdout).results))
  await withLibraries(1, async ({ dir }) => {
    const created = await cli(['create-project', '--name', '-h', '--workspace', dir])
    assert.equal(created.code, 0, created.stderr)
    assert.equal(JSON.parse(created.stdout).name, '-h')

    // Unknown flags do not swallow a following value-taking flag: mirror Rust `option_takes_value`.
    const queueStore = path.join(dir, 'q.json')
    const realHelp = await cli(['render-queue', 'run', '--store', queueStore, '--help'])
    assert.equal(realHelp.code, 0, realHelp.stderr)
    assert.match(realHelp.stdout, /^usage: editor-mcp render-queue /)
    await assert.rejects(fs.stat(queueStore), { code: 'ENOENT' })

    for (const argv of [
      ['render-queue', 'run', '--store', queueStore, '--bogus', '--name', '--help'],
      ['cli', 'render-queue', 'run', '--store', queueStore, '--bogus', '--name', '--help'],
    ]) {
      const notHelp = await cli(argv)
      assert.equal(notHelp.code, 0, notHelp.stderr)
      assert.doesNotMatch(notHelp.stdout, /^usage: /)
      const parsed = JSON.parse(notHelp.stdout)
      assert.equal(parsed.subcommand, 'render-queue')
      assert.deepEqual(parsed.output.jobs, [])
    }
  })
})

test('search finds relinking and rack fields, and malformed DSP never writes a project', async () => {
  for (const query of ['relink', 'missing media', 'moved files', 'freqHz', 'updateStripDsp']) {
    const result = await cli(['search', query])
    assert.equal(result.code, 0, result.stderr)
    const { results } = JSON.parse(result.stdout)
    const dsp = query === 'freqHz' || query === 'updateStripDsp'
    const hit = results.find((r) => r.location === (dsp ? 'command://updateStripDsp' : 'command://setMediaPath'))
    assert.ok(hit, query)
    if (dsp) assert.match(hit.text, /freqHz.*high-pass.*thresholdDb.*ceilingDbtp/)
    else assert.equal(hit, results[0])
  }
  await withLibraries(1, async ({ projectPath, song }) => {
    const original = await fs.readFile(projectPath)
    for (const patch of [{ compressor: { enabled: true, treshold: -24 } }, { compresor: {} }]) {
      const command = { op: 'updateStripDsp', stripId: 'a0', patch }
      const result = await cli(['run', projectPath, '--command', JSON.stringify(command)])
      assert.equal(result.code, 1)
      assert.match(result.stderr, /unknown field.*(treshold|compresor)/)
      assert.deepEqual(await fs.readFile(projectPath), original)
    }
    const measured = await cli(['loudness', song, '--from', '1.1', '--to', '2.35'])
    assert.equal(measured.code, 0, measured.stderr)
    const { output } = JSON.parse(measured.stdout)
    assert.equal(output.frames, 60000)
    assert.equal(output.from, 1.1)
    assert.equal(output.to, 2.35)
  })
})
