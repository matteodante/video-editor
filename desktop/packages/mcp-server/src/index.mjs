#!/usr/bin/env node
import readline from 'node:readline'
import { MCP_TOOLS, handleToolCall } from './tools.mjs'

const SERVER_NAME = process.env.MCP_SERVER_NAME || 'editor'
const SERVER_VERSION = '1'
const PROTOCOL_VERSION = '2024-11-05'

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
          sendResult(id, {
            isError: true,
            content: [
              {
                type: 'text',
                text: JSON.stringify({ name: 'StudioError', code: 'INTERNAL', message }),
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
