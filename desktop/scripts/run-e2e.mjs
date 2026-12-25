#!/usr/bin/env node
// Unified live Electron E2E test runner.
// Usage: node desktop/scripts/run-e2e.mjs [--only <name[,name]>] [--from <name>] [--out-dir <dir>]
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const SUITES = [
  { name: 'smoke', script: 'e2e-smoke.mjs' },
  { name: 'track-sync', script: 'e2e-track-sync.mjs' },
  { name: 'clip-geometry', script: 'e2e-clip-geometry.mjs' },
  { name: 'oracle-coherence', script: 'e2e-oracle-coherence.mjs' },
  { name: 'full-ui-workflow', script: 'e2e-full-ui-workflow.mjs' },
  { name: 'mega-step-oracle', script: 'e2e-mega-step-oracle.mjs' },
  { name: 'compose-keyframes', script: 'live-compose-keyframes.mjs' },
  { name: 'workspaces-timelines', script: 'e2e-workspaces-and-timelines.mjs' },
  { name: 'effects-transitions', script: 'e2e-all-effects-and-transitions.mjs' },
  { name: 'ui-sync-presets', script: 'e2e-ui-sync-and-presets.mjs' },
  { name: 'weird-paths', script: 'e2e-weird-paths.mjs' },
  { name: 'editorial', script: 'editorial-live.mjs' },
  { name: 'masks', script: 'live-masks.mjs' },
  { name: 'layer-styles', script: 'live-layer-styles.mjs' },
  { name: 'templates', script: 'live-templates.mjs' },
  { name: 'agent-project', script: 'e2e-agent-project.mjs' },
  { name: 'rebuild-by-hand', script: 'e2e-rebuild-by-hand.mjs' },
  { name: 'hand-preview', script: 'e2e-hand-preview.mjs' },
  { name: '3d-parity', script: 'e2e-3d-parity.mjs' },
  { name: 'hdr', script: 'live-hdr.mjs' },
  { name: 'analysis', script: 'live-analysis.mjs' },
  { name: 'cli-library-beats', script: 'e2e-cli-library-beats.mjs' },
  { name: 'timeline-ux', script: 'e2e-timeline-ux.mjs' },
  { name: 'ui-polish', script: 'e2e-ui-polish.mjs' },
  { name: 'effects-mixer-parity', script: 'e2e-effects-mixer-parity.mjs' },
  { name: 'editorial-core', script: 'e2e-editorial-core.mjs' },
]

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-suite-${Date.now()}`)
  let only = null
  let from = null
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (a.startsWith('--out-dir=')) outDir = path.resolve(a.slice('--out-dir='.length))
    else if (a === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
    else if (a.startsWith('--only=')) only = a.slice('--only='.length).split(',').filter(Boolean)
    else if (a === '--only' && argv[i + 1]) only = argv[++i].split(',').filter(Boolean)
    else if (a.startsWith('--from=')) from = a.slice('--from='.length)
    else if (a === '--from' && argv[i + 1]) from = argv[++i]
  }
  return { outDir, only, from }
}

function main() {
  const { outDir, only, from } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })

  let selected = SUITES
  if (only && only.length > 0) {
    selected = SUITES.filter((s) => only.includes(s.name) || only.includes(s.script))
    if (selected.length === 0) {
      throw new Error(`No suites matched --only=${only.join(',')}. Valid: ${SUITES.map((s) => s.name).join(', ')}`)
    }
  } else if (from) {
    const idx = SUITES.findIndex((s) => s.name === from || s.script === from)
    if (idx === -1) {
      throw new Error(`Unknown --from=${from}. Valid: ${SUITES.map((s) => s.name).join(', ')}`)
    }
    selected = SUITES.slice(idx)
  }

  const results = []
  let allPassed = true
  for (let i = 0; i < selected.length; i++) {
    const suite = selected[i]
    const suiteOut = path.join(outDir, suite.name)
    fs.mkdirSync(suiteOut, { recursive: true })
    const scriptPath = path.join(import.meta.dirname, suite.script)
    console.log(`\n[${i + 1}/${selected.length}] E2E ${suite.name} (${suite.script})...`)
    const t0 = Date.now()
    const res = spawnSync(process.execPath, [scriptPath, '--out-dir', suiteOut], {
      stdio: 'inherit',
      env: process.env,
      timeout: 300_000,
    })
    const durationSec = Number(((Date.now() - t0) / 1000).toFixed(1))
    const timedOut = res.error?.code === 'ETIMEDOUT'
    const passed = !timedOut && res.status === 0
    if (!passed) allPassed = false
    results.push({
      name: suite.name,
      script: suite.script,
      passed,
      exitCode: res.status ?? 1,
      ...(timedOut ? { timedOut: true } : {}),
      durationSec,
    })
    console.log(`[${i + 1}/${selected.length}] ${suite.name}: ${passed ? 'PASS' : 'FAIL'} (${durationSec}s)`)
  }

  const report = { passed: allPassed, outDir, total: results.length, passedCount: results.filter((r) => r.passed).length, results }
  fs.writeFileSync(path.join(outDir, 'suite-summary.json'), JSON.stringify(report, null, 2))
  console.log('\n=== E2E SUITE SUMMARY ===')
  console.log(JSON.stringify(report, null, 2))
  if (!allPassed) process.exitCode = 1
}

main()
