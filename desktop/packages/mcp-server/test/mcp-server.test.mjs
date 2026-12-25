import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import readline from 'node:readline'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const repoRoot = path.resolve(here, '../../../..')
const monorepoRoot = path.resolve(repoRoot, '..')
const serverEntry = path.resolve(here, '../src/index.mjs')
const fixtureClip = path.join(repoRoot, 'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')

function findEditorCli() {
  const envBin = process.env.EDITOR_CLI_BIN
  if (envBin && existsSync(envBin)) return path.resolve(envBin)
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  for (const base of [repoRoot, monorepoRoot, path.resolve(monorepoRoot, '../..')]) {
    for (const dir of ['debug', 'release']) {
      const candidate = path.join(base, 'target', dir, exe)
      if (existsSync(candidate)) return candidate
    }
  }
  return null
}

function ffmpegRuntimeEnv() {
  const env = { ...process.env }
  const rels =
    process.platform === 'win32'
      ? [
          path.join('vendor', 'ffmpeg', 'windows-x86_64', 'bin'),
          path.join('vendor', 'dxc', 'windows-x86_64'),
        ]
      : process.platform === 'darwin'
        ? [path.join('vendor', 'ffmpeg', 'macos-arm64', 'lib')]
        : [path.join('vendor', 'ffmpeg', 'linux-x86_64', 'lib')]

  const dirs = []
  for (const rel of rels) {
    for (const base of [repoRoot, monorepoRoot]) {
      const dir = path.join(base, rel)
      if (!existsSync(dir)) continue
      dirs.push(dir)
      break
    }
  }
  if (dirs.length > 0) {
    if (process.platform === 'win32') {
      env.PATH = env.PATH ? `${dirs.join(path.delimiter)}${path.delimiter}${env.PATH}` : dirs.join(path.delimiter)
      const dxcDir = dirs.find((dir) => existsSync(path.join(dir, 'dxcompiler.dll')))
      if (dxcDir && !env.EDITOR_DXC_DLL) {
        env.EDITOR_DXC_DLL = path.join(dxcDir, 'dxcompiler.dll')
      }
    } else if (process.platform === 'darwin') {
      env.DYLD_LIBRARY_PATH = env.DYLD_LIBRARY_PATH
        ? `${dirs[0]}${path.delimiter}${env.DYLD_LIBRARY_PATH}`
        : dirs[0]
      env.EDITOR_FFMPEG_LIBDIR = env.EDITOR_FFMPEG_LIBDIR || dirs[0]
    } else {
      env.LD_LIBRARY_PATH = env.LD_LIBRARY_PATH
        ? `${dirs[0]}${path.delimiter}${env.LD_LIBRARY_PATH}`
        : dirs[0]
      env.EDITOR_FFMPEG_LIBDIR = env.EDITOR_FFMPEG_LIBDIR || dirs[0]
    }
  }
  return env
}

test('headless MCP server speaks initialize, catalog, search, run, frame, export & cli over stdio on schema 2.1', async () => {
  const cli = findEditorCli()
  assert.ok(cli, 'expected built `editor` CLI binary in v2/target/{debug,release}')

  const workDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-test-'))
  try {
    const projectPath = path.join(workDir, 'project.json')
    const exportPath = path.join(workDir, 'out.mp4')
    await fs.writeFile(
      projectPath,
      JSON.stringify({
        schemaVersion: '2.1',
        id: 'mcp-test',
        name: 'MCP Test',
        metadata: { width: 256, height: 144, fps: 30, backgroundColor: '#000000' },
        media: { m0: fixtureClip },
        timeline: {
          tracks: [{ id: 't0', kind: 'video', visible: true, solo: false, order: 0, items: [] }],
          items: [
            {
              id: 'v0',
              trackId: 't0',
              from: 0,
              durationInFrames: 30,
              type: 'video',
              mediaId: 'm0',
              sourceWidth: 256,
              sourceHeight: 144,
              sourceFps: 30,
              sourceStart: 0,
              sourceDuration: 60,
              speed: 1,
            },
          ],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      }),
      'utf8',
    )

    const child = spawn(process.execPath, [serverEntry], {
      stdio: ['pipe', 'pipe', 'pipe'],
      env: { ...ffmpegRuntimeEnv(), EDITOR_CLI_BIN: cli, EDITOR_PROJECT: projectPath },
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

    try {
      let nextId = 1
      const call = (method, params) => {
        const id = nextId++
        const p = new Promise((resolve) => waiters.set(id, resolve))
        child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`)
        return p
      }

      const init = await call('initialize', {})
      assert.equal(init.result.serverInfo.name, 'editor')
      assert.equal(init.result.serverInfo.version, '1')
      assert.ok(typeof init.result.instructions === 'string' && init.result.instructions.length > 0)

      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' })}\n`)

      const list = await call('tools/list', {})
      const names = list.result.tools.map((t) => t.name)
      for (const name of [
        'catalog',
        'search',
        'projects',
        'create_project',
        'import_media',
        'trash_project',
        'restore_project',
        'run',
        'frame',
        'export',
        'cli',
      ])
        assert.ok(names.includes(name), name)

      const searchRes = await call('tools/call', { name: 'search', arguments: { query: 'tiktok' } })
      assert.ok(!searchRes.result.isError)
      const searchPayload = JSON.parse(searchRes.result.content[0].text)
      assert.ok(searchPayload.results.some((r) => r.text.includes('1080')))

      const runRes = await call('tools/call', {
        name: 'run',
        arguments: {
          baseRevision: 1,
          label: 'set-bg',
          command: { op: 'setProjectMetadata', background: [16, 20, 24] },
        },
      })
      assert.ok(!runRes.result.isError, JSON.stringify(runRes.result))
      const runPayload = JSON.parse(runRes.result.content[0].text)
      assert.equal(runPayload.revision, 2)
      assert.equal(runPayload.saved, true)
      assert.equal(runPayload.delta.command, 'setProjectMetadata')
      const updatedDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
      assert.equal(updatedDoc.schemaVersion, '2.1')
      assert.equal(updatedDoc.revision, 2)
      assert.equal(updatedDoc.metadata.backgroundColor, '#101418')
      const backups = await fs.readdir(path.join(workDir, 'backups'))
      assert.equal(backups.length, 1)

      const staleRes = await call('tools/call', {
        name: 'run',
        arguments: {
          baseRevision: 1,
          command: { op: 'setGuide', itemId: 'v0', isGuide: true },
        },
      })
      assert.equal(staleRes.result.isError, true)
      const staleErr = JSON.parse(staleRes.result.content[0].text)
      assert.equal(staleErr.code, 'REVISION_CONFLICT')

      const frameRes = await call('tools/call', {
        name: 'frame',
        arguments: { frame: 5 },
      })
      assert.ok(!frameRes.result.isError, JSON.stringify(frameRes.result))
      const imgItem = frameRes.result.content.find((c) => c.type === 'image')
      assert.equal(imgItem.mimeType, 'image/png')
      const pngBytes = Buffer.from(imgItem.data, 'base64')
      assert.deepEqual([...pngBytes.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])

      const exportRes = await call('tools/call', {
        name: 'export',
        arguments: { outPath: exportPath, from: 0, to: 10, codec: 'h264' },
      })
      assert.ok(!exportRes.result.isError, JSON.stringify(exportRes.result))
      const exportPayload = JSON.parse(exportRes.result.content[0].text)
      assert.ok(exportPayload.bytes > 1000)

      child.stdin.end()
      await new Promise((resolve) => child.once('exit', resolve))
    } finally {
      rl.close()
      if (!child.killed && child.exitCode === null) {
        try {
          child.stdin.end()
        } catch {}
        child.kill()
      }
    }
  } finally {
    await fs.rm(workDir, { recursive: true, force: true })
  }
})
