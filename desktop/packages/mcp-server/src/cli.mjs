// The command line over the same tool table the MCP server exposes: every tool is a command, its input schema is the
// list of flags, and `handleToolCall` does the work for both.
import crypto from 'node:crypto'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { MCP_TOOLS, handleToolCall, nativeVersion } from './tools.mjs'

/** Arguments a command also takes without their flag, in order. A list takes the rest. */
const POSITIONAL = {
  catalog: ['filter'],
  search: ['query'],
  probe: ['mediaPath'],
  beats: ['mediaPath'],
  projects: ['filter'],
  create_project: ['name', 'files'],
  import_media: ['files'],
  trash_project: ['projectPath'],
  restore_project: ['projectPath'],
  run: ['projectPath'],
  frame: ['projectPath', 'frame'],
  export: ['projectPath', 'outPath'],
  cli: ['subcommand', 'args'],
}

class UsageError extends Error {}

const kebab = (name) => name.replace(/_/g, '-').replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)
const camel = (flag) => flag.replace(/-([a-z0-9])/g, (_, c) => c.toUpperCase())
const isTextList = (prop) => prop.type === 'array' && prop.items?.type === 'string'

function overview(program) {
  const width = Math.max(...MCP_TOOLS.map((t) => kebab(t.name).length))
  return [
    `usage: ${program} <command> [arguments]`,
    `       ${program} --version | -V`,
    '',
    ...MCP_TOOLS.map((t) => `  ${kebab(t.name).padEnd(width)}  ${t.title}`),
    '',
    `\`${program} <command> --help\` lists a command's arguments, \`${program} catalog\` everything a project can hold.`,
    `The commands under \`cli\` also work on their own, as in \`${program} loudness song.wav\`.`,
    `Without a command and with its input connected, ${program} is the MCP server of the same tools.`,
  ].join('\n')
}

function toolUsage(program, tool) {
  const { properties, required = [] } = tool.inputSchema
  const positional = (POSITIONAL[tool.name] ?? []).map((key) => {
    const label = isTextList(properties[key]) ? `${key}...` : key
    return required.includes(key) ? `<${label}>` : `[${label}]`
  })
  const placeholder = (prop) =>
    prop.type === 'boolean' ? '' : isTextList(prop) ? ' <text>...' : prop.type === 'object' || prop.type === 'array' ? ' <json | @file | ->' : ` <${prop.type === 'string' ? 'text' : prop.type}>`
  const flags = Object.entries(properties).flatMap(([key, prop]) => [
    `  --${kebab(key)}${placeholder(prop)}${required.includes(key) ? '  (required)' : ''}`,
    `      ${prop.description ?? ''}${prop.enum ? ` [${prop.enum.join(' | ')}]` : ''}`,
  ])
  return [`usage: ${program} ${[kebab(tool.name), ...positional, '[--flags]'].join(' ')}`, '', tool.description, '', ...flags].join('\n')
}

async function readValue(text, stdin) {
  if (text === '-') {
    const source = stdin ?? process.stdin
    const chunks = []
    for await (const chunk of source) chunks.push(chunk)
    return Buffer.concat(chunks.map((c) => Buffer.from(c))).toString('utf8')
  }
  return text.startsWith('@') ? fs.readFile(text.slice(1), 'utf8') : text
}

async function parseValue(key, prop, text, stdin) {
  const flag = `--${kebab(key)}`
  if (prop.enum && !prop.enum.includes(text)) throw new UsageError(`${flag} is one of ${prop.enum.join(', ')}, not "${text}"`)
  if (prop.type === 'string') return text
  if (prop.type === 'number') {
    const value = Number(text)
    if (text.trim() === '' || !Number.isFinite(value)) throw new UsageError(`${flag} is a number, not "${text}"`)
    return value
  }
  if (prop.type === 'boolean') {
    if (text !== 'true' && text !== 'false') throw new UsageError(`${flag} is true or false, not "${text}"`)
    return text === 'true'
  }
  let raw
  try {
    raw = await readValue(text, stdin)
  } catch (err) {
    throw new UsageError(`${flag} could not read ${text.slice(1)}: ${err.message}`)
  }
  let value
  try {
    value = JSON.parse(raw)
  } catch (err) {
    throw new UsageError(`${flag} is not valid JSON: ${err.message}`)
  }
  const matchesType = prop.type === 'array' ? Array.isArray(value) : typeof value === 'object' && value !== null && !Array.isArray(value)
  if (!matchesType) throw new UsageError(`${flag} is a JSON ${prop.type}`)
  return value
}

async function parseArgs(tool, argv, stdin) {
  const { properties, required = [] } = tool.inputSchema
  const positional = [...(POSITIONAL[tool.name] ?? [])]
  const args = {}
  const set = async (key, text) => {
    const prop = properties[key]
    if (isTextList(prop)) {
      args[key] = [...(args[key] ?? []), text]
      return
    }
    if (Object.hasOwn(args, key)) throw new UsageError(`--${kebab(key)} is given twice`)
    args[key] = await parseValue(key, prop, text, stdin)
  }
  let flagsEnded = false
  for (let i = 0; i < argv.length; i += 1) {
    const word = argv[i]
    if (word === '--' && !flagsEnded) {
      flagsEnded = true
      continue
    }
    if (word.startsWith('--') && !flagsEnded) {
      const [, flag, inline] = word.match(/^--([^=]*)(?:=(.*))?$/s)
      const negated = flag.startsWith('no-') && properties[camel(flag.slice(3))]?.type === 'boolean'
      const key = camel(negated ? flag.slice(3) : flag)
      if (!Object.hasOwn(properties, key)) {
        throw new UsageError(`unknown flag --${flag} (${Object.keys(properties).map((k) => `--${kebab(k)}`).join(', ')})`)
      }
      if (negated) {
        if (inline !== undefined) throw new UsageError(`--${flag} takes no value`)
        await set(key, 'false')
        continue
      }
      let value = inline
      if (value === undefined) {
        const next = argv[i + 1]
        if (properties[key].type === 'boolean' && next !== 'true' && next !== 'false') {
          value = 'true'
        } else {
          value = next
          i += 1
        }
      }
      if (value === undefined) throw new UsageError(`--${flag} needs a value`)
      await set(key, value)
      continue
    }
    while (positional.length > 0 && !isTextList(properties[positional[0]]) && Object.hasOwn(args, positional[0])) positional.shift()
    if (positional.length === 0) throw new UsageError(`unexpected argument "${word}"`)
    await set(positional[0], word)
  }
  const missing = required.filter((key) => !Object.hasOwn(args, key))
  if (missing.length > 0) throw new UsageError(`missing ${missing.map((key) => `--${kebab(key)}`).join(', ')}`)
  return args
}

/** Text goes to stdout as it is. A picture the tool did not keep is saved, and its path takes its place. */
async function printResult(name, result, stdout) {
  const image = result.content.find((part) => part.type === 'image')
  for (const part of result.content.filter((p) => p.type === 'text')) {
    let text = part.text
    const meta = image ? JSON.parse(text) : null
    if (meta && !meta.path) {
      const file = path.join(os.tmpdir(), `${name}-${process.pid}-${Date.now()}-${crypto.randomBytes(3).toString('hex')}.png`)
      await fs.writeFile(file, Buffer.from(image.data, 'base64'))
      text = JSON.stringify({ path: file, ...meta })
    }
    stdout.write(`${text}\n`)
  }
}

function progressLine(stderr) {
  let last = -1
  let wroteTty = false
  return {
    update({ done, total }) {
      const percent = total > 0 ? Math.floor((100 * done) / total) : 0
      if (stderr.isTTY) {
        if (percent === last) return
        last = percent
        wroteTty = true
        stderr.write(`\r${percent}% (${done}/${total} frames)`)
      } else {
        const bucket = Math.floor(percent / 10)
        if (bucket === last) return
        last = bucket
        stderr.write(`${percent}% (${done}/${total} frames)\n`)
      }
    },
    finish() {
      if (wroteTty) stderr.write('\n')
    },
  }
}

function hasHelpFlag(tool, argv) {
  const properties = tool?.inputSchema?.properties ?? {}
  for (let i = 0; i < argv.length; i += 1) {
    const word = argv[i]
    if (word === '--') break
    if (word === '--help' || word === '-h') return true
    if (word.startsWith('--') && !word.includes('=')) {
      const flag = word.slice(2)
      const negated = flag.startsWith('no-') && properties[camel(flag.slice(3))]?.type === 'boolean'
      const key = camel(negated ? flag.slice(3) : flag)
      const prop = properties[key]
      if (prop && !negated) {
        if (prop.type === 'boolean') {
          const next = argv[i + 1]
          if (next === 'true' || next === 'false') i += 1
        } else {
          i += 1
        }
      }
    }
  }
  return false
}

// Mirrors `option_takes_value` in `crates/editor-cli/src/catalog.rs`.
const NATIVE_VALUE_FLAGS = new Set([
  '--alpha',
  '--assume-transfer',
  '--at',
  '--audio-bitrate',
  '--audio-codec',
  '--base-revision',
  '--beats-per-bar',
  '--bitrate',
  '--bits-per-pixel',
  '--bpm',
  '--cache-dir',
  '--cache-quota-mb',
  '--clip',
  '--codec',
  '--command',
  '--composition',
  '--count',
  '--first-downbeat',
  '--format',
  '--fps',
  '--frame',
  '--from',
  '--gop',
  '--hdr',
  '--height',
  '--id',
  '--language',
  '--max-height',
  '--max-width',
  '--media',
  '--media-id',
  '--min-still',
  '--model',
  '--models',
  '--name',
  '--out',
  '--out-dir',
  '--rate',
  '--reading',
  '--runtime',
  '--sample-rate',
  '--scale',
  '--store',
  '--to',
  '--transcript',
  '--width',
])

function hasNativeHelpFlag(argv) {
  if (!Array.isArray(argv)) return false
  for (let i = 0; i < argv.length; i += 1) {
    const word = argv[i]
    if (word === '--') break
    if (word === '--help' || word === '-h') return true
    if (typeof word === 'string' && NATIVE_VALUE_FLAGS.has(word)) {
      i += 1
    }
  }
  return false
}

/** Runs one command and returns its exit code: 0 done, 1 the tool refused or failed, 2 wrong arguments. */
export async function runCli(argv, { stdin, stdout = process.stdout, stderr = process.stderr, program = process.env.EDITOR_COMMAND_NAME || 'editor-mcp' } = {}) {
  const [command, ...rest] = argv
  const find = (name) => MCP_TOOLS.find((t) => kebab(t.name) === kebab(name ?? ''))
  const isHelpCommand = command === 'help' || command === '--help' || command === '-h'
  const requested = isHelpCommand ? rest[0] : command
  if (command === undefined || (isHelpCommand && !requested)) {
    stdout.write(`${overview(program)}\n`)
    return 0
  }
  const directTool = find(requested)
  const asksHelp =
    isHelpCommand ||
    (directTool?.name === 'cli'
      ? rest[0] === '--help' ||
        rest[0] === '-h' ||
        (/^--(subcommand|args)(=|$)/.test(rest[0] ?? '') && hasHelpFlag(directTool, rest))
      : directTool
        ? hasHelpFlag(directTool, rest)
        : requested === 'render'
          ? hasHelpFlag(find('frame'), rest)
          : hasNativeHelpFlag(rest))
  const tool = find(asksHelp && requested === 'render' ? 'frame' : requested)
  if (tool && asksHelp) {
    stdout.write(`${toolUsage(program, tool)}\n`)
    return 0
  }
  const progress = progressLine(stderr)
  try {
    if (command === '--version' || command === '-V') {
      stdout.write(`${await nativeVersion()}\n`)
      return 0
    }
    const native = tool === undefined || tool.name === 'cli'
    const name = native ? 'cli' : tool.name
    let input
    if (tool === undefined) {
      input = { subcommand: requested, args: isHelpCommand ? ['--help'] : rest }
    } else if (tool.name === 'cli') {
      if (rest.length === 0) throw new UsageError('missing <subcommand>')
      const usesFlags = /^--(subcommand|args)(=|$)/.test(rest[0])
      input = usesFlags ? await parseArgs(tool, rest, stdin) : { subcommand: rest[0], args: rest.slice(1) }
    } else {
      input = await parseArgs(tool, rest, stdin)
    }
    const nativeHelp = native && (isHelpCommand || hasNativeHelpFlag(input.args))
    if (nativeHelp) {
      input = { subcommand: input.subcommand, args: ['--help'] }
    }
    let result
    try {
      result = await handleToolCall(name, input, { onProgress: progress.update })
    } finally {
      progress.finish()
    }
    if (nativeHelp) {
      const parsed = JSON.parse(result.content[0].text)
      if (typeof parsed.output === 'string' && parsed.output.startsWith('usage: editor ')) {
        stdout.write(`${parsed.output.replace(/^(usage: |Example: )editor /gm, (_, prefix) => prefix + program + ' ')}\n`)
      } else {
        await printResult(name, result, stdout)
      }
    } else {
      await printResult(name, result, stdout)
    }
    return 0
  } catch (err) {
    const wrongCommand = tool === undefined && err.code === 'UNSUPPORTED_SUBCOMMAND'
    const wrongSubcommand = tool?.name === 'cli' && err.code === 'UNSUPPORTED_SUBCOMMAND'
    const isUsage = err instanceof UsageError || wrongCommand || wrongSubcommand
    const code = typeof err.code === 'string' && !wrongCommand && !wrongSubcommand ? ` [${err.code}]` : ''
    stderr.write(`${program}: ${wrongCommand ? `unknown command "${requested}"` : `${err.message}${code}`}\n`)
    if (isUsage) stderr.write(`See \`${[program, ...(tool ? [kebab(tool.name)] : []), '--help'].join(' ')}\`.\n`)
    return isUsage ? 2 : 1
  }
}
