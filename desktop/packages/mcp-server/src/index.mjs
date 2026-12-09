#!/usr/bin/env node
import readline from 'node:readline'
import { MCP_TOOLS, handleToolCall } from './tools.mjs'

const SERVER_NAME = process.env.MCP_SERVER_NAME || 'editor'
const SERVER_VERSION = '1'
const PROTOCOL_VERSION = '2024-11-05'

const DEFAULT_INSTRUCTIONS = [
  'Use this MCP server natively instead of external video/audio CLIs or scripts (do NOT call ffmpeg, ffprobe, librosa, Python scripts, or third-party retiming tools for operations this server already implements).',
  'Discover capabilities and Rust Session commands first with `catalog` or `search`.',
  'Native capabilities on schema 2.1 projects: media inspection (`probe`), music beat detection & timeline markers (`beats`), atomic Rust `Session` command execution (`run` with typed `command`/`commands` and optional `baseRevision` optimistic locking: Twixtor-style optical flow `motionBlur`, RSMB vector motion blur `shutterDegrees`, speed ramps `speedCurve`, GPU effects `addEffect`/`updateEffectParam`, keyframes/easing `setKeyframe`, `applyJsonPatch`), native GPU frame render (`frame`), and hardware export (`export`: HEVC Main 10, H.264, ProRes).',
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
