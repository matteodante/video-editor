#!/usr/bin/env node
/**
 * One-command / optional installer hook that wires Video Editor's MCP server
 * and reusable Agent Skill into local AI clients (Claude Code, Claude Desktop, Cursor)
 * without overwriting unrelated settings.
 */
import { copyFileSync, existsSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url))
const MCP_SERVER_KEY = 'video-editor'

function parseArgs(argv) {
  const opts = {
    dryRun: false,
    uninstall: false,
    noSkill: false,
    noMcp: false,
    clients: null,
    quiet: false,
    help: false,
  }
  for (const arg of argv) {
    if (arg === '--dry-run') opts.dryRun = true
    else if (arg === '--uninstall') opts.uninstall = true
    else if (arg === '--no-skill') opts.noSkill = true
    else if (arg === '--no-mcp') opts.noMcp = true
    else if (arg === '--quiet' || arg === '-q') opts.quiet = true
    else if (arg === '--help' || arg === '-h') opts.help = true
    else if (arg.startsWith('--clients=')) {
      opts.clients = arg
        .slice('--clients='.length)
        .split(',')
        .map((s) => s.trim().toLowerCase())
        .filter(Boolean)
    } else {
      throw new Error(`Unknown option: ${arg} (use --help)`)
    }
  }
  return opts
}

function printHelp() {
  console.log(`Configure Video Editor MCP server + Agent Skill for local AI tools.

Usage:
  node scripts/setup-agent.mjs [options]

Options:
  --clients=<list>  Comma-separated: auto (default), all, claude-code, claude-desktop, cursor, codex
  --no-mcp          Install only the Agent Skill (skip MCP client config files)
  --no-skill        Configure only MCP client config files (skip SKILL.md copy)
  --uninstall       Remove Video Editor MCP entries and installed SKILL.md copies
  --dry-run         Show planned changes without writing files
  -q, --quiet       Minimal output (for installer hooks)
  -h, --help        Show this help`)
}

function normalizeForCompare(targetPath, platform) {
  let candidate = targetPath
  if (platform === process.platform) {
    try {
      candidate = realpathSync(targetPath)
    } catch {
      // Synthetic or not-yet-created paths fall back to lexical resolution.
    }
  }
  const resolved = platform === 'win32' ? path.win32.resolve(candidate) : path.posix.resolve(candidate)
  const trimmed = resolved.replace(/[\\/]+$/, '')
  return platform === 'darwin' || platform === 'win32' ? trimmed.toLowerCase() : trimmed
}

function isInsideDir(targetPath, dirPath, platform) {
  const target = normalizeForCompare(targetPath, platform)
  const dir = normalizeForCompare(dirPath, platform)
  const sep = platform === 'win32' ? '\\' : '/'
  return target === dir || target.startsWith(dir + sep)
}

export function detectTransientInstallPath(
  targetPath,
  { home = os.homedir(), platform = process.platform, mode = 'packaged' } = {},
) {
  if (!targetPath) return null
  if (platform === 'darwin') {
    if (/\/AppTranslocation\//i.test(targetPath)) {
      return 'macOS App Translocation (temporary read-only path)'
    }
    if (mode === 'packaged' && /^\/Volumes\//i.test(targetPath)) {
      return 'a mounted volume or disk image (/Volumes/...)'
    }
  }
  if (home) {
    const downloadsDir =
      platform === 'win32' ? path.win32.join(home, 'Downloads') : path.posix.join(home, 'Downloads')
    if (isInsideDir(targetPath, downloadsDir, platform)) {
      return 'the Downloads folder'
    }
  }
  return null
}

function resolveBundledOrRepoPaths() {
  const packagedLauncher = path.join(SCRIPT_DIR, 'launcher.mjs')
  const packagedSkill = path.join(SCRIPT_DIR, 'skills', 'video-editor', 'SKILL.md')
  if (existsSync(packagedLauncher) && existsSync(path.join(SCRIPT_DIR, 'server', 'src', 'index.mjs'))) {
    const appDir = path.dirname(SCRIPT_DIR)
    let runtimeCommand = process.execPath
    let needsElectronAsNode = Boolean(process.versions.electron)
    if (!needsElectronAsNode) {
      if (process.platform === 'darwin') {
        const macExe = path.resolve(appDir, '..', '..', 'MacOS', 'Video Editor')
        if (existsSync(macExe)) {
          runtimeCommand = macExe
          needsElectronAsNode = true
        }
      } else if (process.platform === 'win32') {
        const winExe = path.resolve(appDir, '..', '..', 'Video Editor.exe')
        if (existsSync(winExe)) {
          runtimeCommand = winExe
          needsElectronAsNode = true
        }
      }
    }
    const mcpEntry = needsElectronAsNode
      ? { command: runtimeCommand, args: [packagedLauncher], env: { ELECTRON_RUN_AS_NODE: '1' } }
      : { command: runtimeCommand, args: [packagedLauncher] }

    return {
      mode: 'packaged',
      mcpEntry,
      skillSrc: existsSync(packagedSkill) ? packagedSkill : null,
    }
  }

  const repoRoot = path.resolve(SCRIPT_DIR, '..')
  const workspaceLauncher = path.join(repoRoot, 'desktop', 'apps', 'standalone', 'scripts', 'mcp-launcher.mjs')
  const workspaceSkill = path.join(repoRoot, 'skills', 'video-editor', 'SKILL.md')
  if (!existsSync(workspaceLauncher)) {
    throw new Error(`Could not locate MCP launcher at ${workspaceLauncher}`)
  }

  const mcpEntry = process.versions.electron
    ? { command: process.execPath, args: [workspaceLauncher], env: { ELECTRON_RUN_AS_NODE: '1' } }
    : { command: process.execPath, args: [workspaceLauncher] }

  return {
    mode: 'workspace',
    mcpEntry,
    skillSrc: existsSync(workspaceSkill) ? workspaceSkill : null,
  }
}

function getClientDefinitions(home) {
  const appData =
    process.platform === 'win32'
      ? process.env.APPDATA || path.join(home, 'AppData', 'Roaming')
      : process.platform === 'darwin'
        ? path.join(home, 'Library', 'Application Support')
        : process.env.XDG_CONFIG_HOME || path.join(home, '.config')

  return [
    {
      id: 'claude-code',
      label: 'Claude Code',
      configPath: path.join(home, '.claude.json'),
      detect: () => existsSync(path.join(home, '.claude.json')) || existsSync(path.join(home, '.claude')),
    },
    {
      id: 'claude-desktop',
      label: 'Claude Desktop',
      configPath: path.join(appData, 'Claude', 'claude_desktop_config.json'),
      detect: () => existsSync(path.join(appData, 'Claude')),
    },
    {
      id: 'cursor',
      label: 'Cursor',
      format: 'json',
      configPath: path.join(home, '.cursor', 'mcp.json'),
      detect: () => existsSync(path.join(home, '.cursor')),
    },
    {
      id: 'codex',
      label: 'Codex',
      format: 'toml',
      configPath: path.join(home, '.codex', 'config.toml'),
      detect: () => existsSync(path.join(home, '.codex')),
    },
  ]
}

function tomlString(value) {
  return JSON.stringify(String(value))
}

function stripCodexMcpSection(raw, serverKey) {
  const lines = raw.split(/\r?\n/)
  const out = []
  const sectionRe = new RegExp(`^\\s*\\[mcp_servers\\.(?:"${serverKey}"|${serverKey})(?:\\.env)?\\]\\s*$`)
  const anyTableRe = /^\s*\[/
  let skipping = false
  for (const line of lines) {
    if (sectionRe.test(line)) {
      skipping = true
      continue
    }
    if (skipping && anyTableRe.test(line)) {
      skipping = false
    }
    if (!skipping) out.push(line)
  }
  return out.join('\n').replace(/\n{3,}/g, '\n\n').trimEnd()
}

function renderCodexMcpSection(serverKey, mcpEntry) {
  const lines = [
    `[mcp_servers.${serverKey}]`,
    `command = ${tomlString(mcpEntry.command)}`,
    `args = [${mcpEntry.args.map(tomlString).join(', ')}]`,
  ]
  if (mcpEntry.env && Object.keys(mcpEntry.env).length > 0) {
    lines.push('')
    lines.push(`[mcp_servers.${serverKey}.env]`)
    for (const [k, v] of Object.entries(mcpEntry.env)) {
      lines.push(`${k} = ${tomlString(v)}`)
    }
  }
  return lines.join('\n')
}

function getSkillTargets(home) {
  return [
    path.join(home, '.agents', 'skills', 'video-editor', 'SKILL.md'),
    path.join(home, '.claude', 'skills', 'video-editor', 'SKILL.md'),
  ]
}

function readJsonObjectOrEmpty(filePath) {
  if (!existsSync(filePath)) return {}
  const raw = readFileSync(filePath, 'utf8').trim()
  if (!raw) return {}
  const parsed = JSON.parse(raw)
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new Error(`Expected JSON object in ${filePath}`)
  }
  return parsed
}

function writeWithBackup(filePath, content, dryRun) {
  if (dryRun) return
  mkdirSync(path.dirname(filePath), { recursive: true })
  if (existsSync(filePath)) {
    copyFileSync(filePath, `${filePath}.bak`)
  }
  writeFileSync(filePath, content, 'utf8')
}

function main() {
  const opts = parseArgs(process.argv.slice(2))
  if (opts.help) {
    printHelp()
    return
  }

  const home = os.homedir()
  const { mode, mcpEntry, skillSrc } = resolveBundledOrRepoPaths()
  if (!opts.uninstall && !opts.noMcp) {
    const appPaths = mcpEntry.env?.ELECTRON_RUN_AS_NODE
      ? [...mcpEntry.args, mcpEntry.command]
      : [...mcpEntry.args]
    for (const candidate of appPaths) {
      const reason = detectTransientInstallPath(candidate, { home, platform: process.platform, mode })
      if (reason) {
        const hint =
          process.platform === 'darwin'
            ? 'Move Video Editor.app to /Applications first, then rerun AI agent setup.'
            : 'Move or install Video Editor into a permanent folder (not Downloads) first, then rerun AI agent setup.'
        console.error(`Refusing to configure MCP from ${reason}: ${candidate}\n${hint}`)
        process.exitCode = 1
        return
      }
    }
  }
  const allClients = getClientDefinitions(home)

  const selectedIds = opts.clients
  const targetClients = allClients.filter((client) => {
    if (!selectedIds || selectedIds.includes('auto')) {
      return opts.uninstall ? existsSync(client.configPath) : client.detect()
    }
    if (selectedIds.includes('all')) return true
    return selectedIds.includes(client.id)
  })

  if (!opts.noMcp) {
    for (const client of targetClients) {
      if (client.format === 'toml') {
        const existing = existsSync(client.configPath) ? readFileSync(client.configPath, 'utf8') : ''
        const stripped = stripCodexMcpSection(existing, MCP_SERVER_KEY)
        if (opts.uninstall) {
          if (stripped === existing.trimEnd()) continue
          writeWithBackup(client.configPath, stripped ? `${stripped}\n` : '', opts.dryRun)
          if (!opts.quiet) {
            console.log(`${opts.dryRun ? '[dry-run] ' : ''}Removed MCP "${MCP_SERVER_KEY}" from ${client.label}: ${client.configPath}`)
          }
          continue
        }
        const block = renderCodexMcpSection(MCP_SERVER_KEY, mcpEntry)
        const nextText = stripped ? `${stripped}\n\n${block}\n` : `${block}\n`
        writeWithBackup(client.configPath, nextText, opts.dryRun)
        if (!opts.quiet) {
          console.log(`${opts.dryRun ? '[dry-run] ' : ''}Configured MCP "${MCP_SERVER_KEY}" for ${client.label}: ${client.configPath}`)
        }
        continue
      }

      let data
      try {
        data = readJsonObjectOrEmpty(client.configPath)
      } catch (err) {
        if (!opts.quiet) {
          console.warn(`Skipping ${client.label} (${client.configPath}): ${err instanceof Error ? err.message : String(err)}`)
        }
        continue
      }

      if (opts.uninstall) {
        if (!data.mcpServers || !(MCP_SERVER_KEY in data.mcpServers)) continue
        delete data.mcpServers[MCP_SERVER_KEY]
        writeWithBackup(client.configPath, JSON.stringify(data, null, 2) + '\n', opts.dryRun)
        if (!opts.quiet) {
          console.log(`${opts.dryRun ? '[dry-run] ' : ''}Removed MCP "${MCP_SERVER_KEY}" from ${client.label}: ${client.configPath}`)
        }
        continue
      }

      const nextServers =
        data.mcpServers && typeof data.mcpServers === 'object' && !Array.isArray(data.mcpServers)
          ? { ...data.mcpServers }
          : {}
      nextServers[MCP_SERVER_KEY] = mcpEntry
      const updated = { ...data, mcpServers: nextServers }
      writeWithBackup(client.configPath, JSON.stringify(updated, null, 2) + '\n', opts.dryRun)
      if (!opts.quiet) {
        console.log(`${opts.dryRun ? '[dry-run] ' : ''}Configured MCP "${MCP_SERVER_KEY}" for ${client.label}: ${client.configPath}`)
      }
    }
  }

  if (!opts.noSkill) {
    const targets = getSkillTargets(home)
    if (opts.uninstall) {
      for (const dst of targets) {
        const dir = path.dirname(dst)
        if (!existsSync(dir)) continue
        if (!opts.dryRun) rmSync(dir, { recursive: true, force: true })
        if (!opts.quiet) {
          console.log(`${opts.dryRun ? '[dry-run] ' : ''}Removed skill directory: ${dir}`)
        }
      }
    } else if (skillSrc) {
      for (const dst of targets) {
        if (!opts.dryRun) {
          mkdirSync(path.dirname(dst), { recursive: true })
          copyFileSync(skillSrc, dst)
        }
        if (!opts.quiet) {
          console.log(`${opts.dryRun ? '[dry-run] ' : ''}Installed Agent Skill: ${dst}`)
        }
      }
    }
  }

  if (!opts.quiet && !opts.uninstall && !opts.noMcp && targetClients.length === 0) {
    console.log('No Claude Code, Claude Desktop, Cursor, or Codex config detected automatically.')
    console.log('Pass --clients=claude-code,claude-desktop,cursor,codex to create config files explicitly.')
  }
}

function isDirectExecution() {
  if (!process.argv[1]) return false
  try {
    return realpathSync(path.resolve(process.argv[1])) === realpathSync(fileURLToPath(import.meta.url))
  } catch {
    return false
  }
}

if (isDirectExecution()) {
  main()
}
