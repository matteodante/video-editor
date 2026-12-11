#!/usr/bin/env node
// Cross-GPU Metal & DX12 golden-frame visual regression suite driver.
//
// Usage:
//   node video-editor/scripts/check-visual-regression.mjs [options]
//
// Options:
//   --update                      Regenerate baselines (EDITOR_UPDATE_GOLDENS=1)
//   --diff-dir=<path>             Directory for highlighted diff PNGs (EDITOR_GOLDEN_DIFF_DIR)
//   --verify-diff-on-perturbation Assert the perturbation test emits a valid non-empty diff PNG
//   --max-seconds=<n>             Wall-time budget in seconds (default: 30)

import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const EXPECTED_SCENARIOS = [
  'boolean_masks_and_expansion',
  'layer_styles_combo',
  'track_matte_alpha_and_luma',
  'precomp_time_remap',
  'fp32_hdr_tonemap',
  'hue_curves_secondary_grade',
  'text_animators_bidi_cjk',
  'shape_repeater_boolean_merge',
  'scene3d_lights_and_shadows',
  'scene3d_gltf_pbr',
  'gpu_particles_3d_deterministic',
  'puppet_pin_arap_warp',
  'planar_pin_tracking',
  'chroma_and_luma_keyer',
]

function parseArgs(argv) {
  const opts = {
    update: false,
    diffDir: null,
    verifyDiffOnPerturbation: false,
    maxSeconds: 30,
  }
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]
    if (arg === '--update') {
      opts.update = true
    } else if (arg === '--verify-diff-on-perturbation') {
      opts.verifyDiffOnPerturbation = true
    } else if (arg.startsWith('--diff-dir=')) {
      opts.diffDir = arg.slice('--diff-dir='.length)
    } else if (arg === '--diff-dir' && i + 1 < argv.length) {
      opts.diffDir = argv[i + 1]
      i += 1
    } else if (arg.startsWith('--max-seconds=')) {
      opts.maxSeconds = Number(arg.slice('--max-seconds='.length))
    } else if (arg === '--max-seconds' && i + 1 < argv.length) {
      opts.maxSeconds = Number(argv[i + 1])
      i += 1
    } else if (arg === '--help' || arg === '-h') {
      console.log(
        [
          'Usage: node video-editor/scripts/check-visual-regression.mjs [options]',
          '  --update                       Regenerate baselines (EDITOR_UPDATE_GOLDENS=1)',
          '  --diff-dir=<path>              Output directory for highlighted diff PNGs',
          '  --verify-diff-on-perturbation  Verify perturbation test writes a valid diff PNG',
          '  --max-seconds=<n>              Wall-time budget in seconds (default: 30)',
        ].join('\n'),
      )
      process.exit(0)
    } else {
      throw new Error(`Unknown argument: ${arg}`)
    }
  }
  if (!Number.isFinite(opts.maxSeconds) || opts.maxSeconds <= 0) {
    throw new Error(`Invalid --max-seconds value: ${opts.maxSeconds}`)
  }
  return opts
}

function padRight(str, width) {
  return str.length >= width ? str : str + ' '.repeat(width - str.length)
}

function padLeft(str, width) {
  return str.length >= width ? str : ' '.repeat(width - str.length) + str
}

function formatTable(rows) {
  const headers = ['Scenario', 'Backend', 'Status', 'SSIM', 'MeanAbs', 'MaxDelta', 'Time(ms)']
  const cols = rows.map((r) => [
    r.scenario,
    r.backend,
    r.status,
    Number(r.ssim).toFixed(6),
    Number(r.mean_abs_error).toFixed(4),
    String(r.max_channel_delta),
    Number(r.ms).toFixed(1),
  ])
  const widths = headers.map((h, idx) =>
    Math.max(h.length, ...cols.map((c) => c[idx].length)),
  )
  const sep = widths.map((w) => '-'.repeat(w)).join('  ')
  const fmtRow = (cells) =>
    cells
      .map((cell, idx) => (idx <= 2 ? padRight(cell, widths[idx]) : padLeft(cell, widths[idx])))
      .join('  ')

  return [fmtRow(headers), sep, ...cols.map(fmtRow)].join('\n')
}

function main() {
  const opts = parseArgs(process.argv.slice(2))
  const scriptDir = path.dirname(fileURLToPath(import.meta.url))
  const workspaceDir = path.resolve(scriptDir, '..')

  const env = { ...process.env }
  if (opts.update) {
    env.EDITOR_UPDATE_GOLDENS = '1'
  } else {
    delete env.EDITOR_UPDATE_GOLDENS
  }
  if (opts.diffDir) {
    env.EDITOR_GOLDEN_DIFF_DIR = path.resolve(opts.diffDir)
  }

  const cargoArgs = [
    'test',
    '-p',
    'editor-engine',
    '--test',
    'visual_regression',
    '--',
    '--test-threads=1',
    '--nocapture',
  ]

  const startedAt = process.hrtime.bigint()
  const proc = spawnSync('cargo', cargoArgs, {
    cwd: workspaceDir,
    env,
    encoding: 'utf8',
    maxBuffer: 32 * 1024 * 1024,
  })
  const wallSeconds = Number(process.hrtime.bigint() - startedAt) / 1e9

  if (proc.error) {
    console.error(`Failed to spawn cargo: ${proc.error.message}`)
    process.exit(1)
  }

  const stdout = proc.stdout ?? ''
  const stderr = proc.stderr ?? ''
  const combined = `${stdout}\n${stderr}`

  const resultsByScenario = new Map()
  let perturbationDiffPath = null
  let rustTestSummary = null

  for (const rawLine of combined.split(/\r?\n/)) {
    const line = rawLine.trim()
    const goldenIdx = line.indexOf('GOLDEN_RESULT ')
    const perturbIdx = line.indexOf('PERTURBATION_DIFF ')
    if (goldenIdx >= 0) {
      const payload = line.slice(goldenIdx + 'GOLDEN_RESULT '.length)
      try {
        const parsed = JSON.parse(payload)
        resultsByScenario.set(parsed.scenario, parsed)
      } catch (err) {
        console.error(`Failed to parse GOLDEN_RESULT line: ${payload} (${err.message})`)
      }
    } else if (perturbIdx >= 0) {
      perturbationDiffPath = line.slice(perturbIdx + 'PERTURBATION_DIFF '.length).trim()
    } else if (line.startsWith('test result:')) {
      rustTestSummary = line
    }
  }

  const orderedRows = EXPECTED_SCENARIOS.map((name) => {
    const found = resultsByScenario.get(name)
    if (found) return found
    return {
      scenario: name,
      backend: 'n/a',
      status: 'MISSING',
      ssim: 0,
      mean_abs_error: 0,
      max_channel_delta: 0,
      ms: 0,
      diff: null,
    }
  })

  console.log('\n=== Cross-GPU Visual Regression Summary ===')
  console.log(formatTable(orderedRows))

  const failures = orderedRows.filter((r) => r.status !== 'PASS' && r.status !== 'UPDATED')
  const diffPaths = orderedRows.filter((r) => r.diff).map((r) => ({ scenario: r.scenario, diff: r.diff }))
  const renderTotalMs = orderedRows.reduce((acc, r) => acc + Number(r.ms || 0), 0)

  console.log('')
  console.log(`Scenarios: ${orderedRows.length - failures.length}/${EXPECTED_SCENARIOS.length} ok`)
  console.log(`Total render time: ${(renderTotalMs / 1000).toFixed(2)} s`)
  console.log(`Total wall time:   ${wallSeconds.toFixed(2)} s (budget < ${opts.maxSeconds.toFixed(1)} s)`)
  if (rustTestSummary) {
    console.log(`Cargo test:        ${rustTestSummary}`)
  }

  const errors = []
  if (proc.status !== 0) {
    errors.push(`cargo test exited with code ${proc.status}`)
  }
  if (failures.length > 0) {
    errors.push(
      `${failures.length} scenario(s) failed or missing: ${failures.map((f) => `${f.scenario}(${f.status})`).join(', ')}`,
    )
  }
  if (wallSeconds >= opts.maxSeconds) {
    errors.push(
      `wall time ${wallSeconds.toFixed(2)} s exceeded budget ${opts.maxSeconds.toFixed(1)} s`,
    )
  }
  if (opts.verifyDiffOnPerturbation) {
    if (!perturbationDiffPath) {
      errors.push('perturbation test did not emit a PERTURBATION_DIFF path')
    } else if (!fs.existsSync(perturbationDiffPath)) {
      errors.push(`perturbation diff PNG missing on disk: ${perturbationDiffPath}`)
    } else {
      const size = fs.statSync(perturbationDiffPath).size
      if (size < 256) {
        errors.push(`perturbation diff PNG unexpectedly small (${size} bytes): ${perturbationDiffPath}`)
      } else {
        console.log(`Perturbation diff: ${perturbationDiffPath} (${size} bytes, verified)`)
      }
    }
  } else if (perturbationDiffPath) {
    console.log(`Perturbation diff: ${perturbationDiffPath}`)
  }

  if (diffPaths.length > 0) {
    console.error('\nHighlighted diff PNGs:')
    for (const item of diffPaths) {
      console.error(`  - ${item.scenario}: ${item.diff}`)
    }
  }

  if (errors.length > 0) {
    console.error('\nVisual regression FAILED:')
    for (const msg of errors) {
      console.error(`  * ${msg}`)
    }
    if (proc.status !== 0) {
      console.error('\n--- cargo test output ---')
      if (stdout.trim()) console.error(stdout.trim())
      if (stderr.trim()) console.error(stderr.trim())
    }
    process.exit(1)
  }

  console.log('\nVisual regression PASSED.')
}

main()
