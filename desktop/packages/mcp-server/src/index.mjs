#!/usr/bin/env node
import readline from 'node:readline'
import { runCli } from './cli.mjs'
import { MCP_TOOLS, closeMcpWorkers, handleToolCall } from './tools.mjs'

const SERVER_NAME = process.env.MCP_SERVER_NAME || 'editor'
const SERVER_VERSION = '1'
const PROTOCOL_VERSION = '2024-11-05'

const DEFAULT_INSTRUCTIONS = [
  'Use this MCP server natively instead of external video/audio CLIs or scripts (do NOT call ffmpeg, ffprobe, librosa, Python scripts, or third-party retiming tools for operations this server already implements).',
  'Call `catalog` or `search` first to discover all native capabilities, typed Rust `Session` commands (with exact parameter schemas), native `cli` subcommands (`cliSubcommands`), GPU & warp effects, transitions, and layer styles.',
  'Work inside the desktop app\'s library: `projects` lists it (pass `trashed: true` for the trash), `create_project` starts a project with its media files, `import_media` adds more, and `trash_project`/`restore_project` move projects to and from the trash; each gives the `projectPath` and `mediaId`s for the other tools.',
  'Mutate schema 2.1 projects strictly with typed Rust `Session` commands via `run` (`command` or `commands` array with optional `baseRevision`; pass `summary: true` on large batches for a compact summary instead of full `deltas`; both camelCase and snake_case field names are accepted; JS `script` execution was removed in 2.1).',
  'Native capabilities: media inspection (`probe`), music beat detection & timeline markers (`beats`), editorial 3/4-point insert/overwrite & ripple/roll/slip/slide trims, Twixtor-style optical flow (`motionBlur.smoothSlowMotion: "optical-flow"`), RSMB vector motion blur (`shutterDegrees` 0..360), speed ramps (`speedCurve`), GPU/warp effects (`addEffect`/`updateEffectParam`, incl. Hue curves, color match, keyers, Puppet/Mesh/Bezier/Liquify), OpenFX 1.5 & WASM plugins, masks/track mattes/layer styles, 3D compositor (cameras, lights, shadows, extrusion, glTF PBR, GPU particles), 2D/planar/mask/3D camera tracking, multicam sync/switch/flatten, text animators & paths, After Effects expressions/controls/templates, multichannel audio mixer/buses/DSP/voice isolation/CLAP-VST3-AU plugins, text-based transcript cuts (`deleteSourceRanges`), OpenColorIO/float32/HDR PQ-HLG, native GPU frame render (`frame`), hardware/mastering export (`export`: HEVC Main 10 SDR/HDR, H.264, ProRes 422/HQ/4444 alpha, WebM VP9 alpha, DNxHR, AV1, OpenEXR/PNG sequences), and all additional native `editor` CLI utilities via `cli` (`interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `scenes`, `waveform`, `frame`).',
].join(' ')

function resolveInstructions() {
  const override = process.env.EDITOR_MCP_INSTRUCTIONS
  return override && override.trim().length > 0 ? override.trim() : DEFAULT_INSTRUCTIONS
}

function writeMessage(msg) {
  process.stdout.write(`${JSON.stringify(msg)}\n`)
}

function sendResult(id, result) {
  writeMessage({ jsonrpc: '2.0', id, result })
}

function sendError(id, code, message) {
  writeMessage({ jsonrpc: '2.0', id, error: { code, message } })
}

async function handleMessage(msg) {
  const { id, method, params } = msg
  if (!method) return
  if (method === 'notifications/initialized' || id === undefined) {
    return
  }
  try {
    switch (method) {
      case 'initialize':
        sendResult(id, {
          protocolVersion: PROTOCOL_VERSION,
          capabilities: { tools: {} },
          serverInfo: { name: SERVER_NAME, version: SERVER_VERSION },
          instructions: resolveInstructions(),
        })
        break
      case 'ping':
        sendResult(id, {})
        break
      case 'tools/list':
        sendResult(id, { tools: MCP_TOOLS })
        break
      case 'tools/call': {
        const name = String(params?.name ?? '')
        const args = (params?.arguments ?? {})
        try {
          const result = await handleToolCall(name, args)
          sendResult(id, result)
        } catch (err) {
          const message = err instanceof Error ? err.message : String(err)
          const code = typeof err?.code === 'string' && err.code.length > 0 ? err.code : 'INTERNAL'
          sendResult(id, {
            isError: true,
            content: [
              {
                type: 'text',
                text: JSON.stringify({
                  name: 'StudioError',
                  code,
                  ...(err?.details !== undefined && { details: err.details }),
                  message,
                }),
              },
            ],
          })
        }
        break
      }
      default:
        sendError(id, -32601, `Method not found: ${method}`)
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    sendError(id, -32603, message)
  }
}

function serveStdio() {
  const rl = readline.createInterface({
    input: process.stdin,
    crlfDelay: Infinity,
  })

  let chain = Promise.resolve()
  rl.on('line', (line) => {
    const trimmed = line.trim()
    if (!trimmed) return
    chain = chain.then(async () => {
      try {
        const parsed = JSON.parse(trimmed)
        await handleMessage(parsed)
      } catch (err) {
        writeMessage({
          jsonrpc: '2.0',
          id: null,
          error: { code: -32700, message: err instanceof Error ? err.message : 'Parse error' },
        })
      }
    })
  })
  rl.on('close', () => {
    void chain.finally(() => closeMcpWorkers())
  })
}

const argv = process.argv.slice(2)
if (argv.length > 0 || process.stdin.isTTY) {
  try {
    process.exitCode = await runCli(argv)
  } finally {
    closeMcpWorkers()
  }
} else {
  serveStdio()
}
