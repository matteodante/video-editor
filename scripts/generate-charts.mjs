#!/usr/bin/env node
/**
 * Deterministic generator for dark/light README SVG benchmark charts (`docs/media/chart-*.svg`).
 * Every figure comes from the 5-run Apple M4 (16 GB) ffprobe-verified benchmark suite (`scripts/bench-showcase.mjs`).
 */
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __filename = fileURLToPath(import.meta.url)
const MEDIA_DIR = path.resolve(path.dirname(__filename), '../docs/media')

const THEMES = {
  dark: {
    bg: '#0d1117',
    panel: '#161b22',
    panelAccent: '#1c180c',
    border: '#30363d',
    borderAccent: '#d29922',
    text: '#f0f6fc',
    textMuted: '#8b949e',
    track: '#21262d',
    accent: '#ffb938',
    accentText: '#1b1204',
    refBar: '#58a6ff',
    cpuBar: '#484f58',
    dangerBg: '#271719',
    dangerBorder: '#6e3630',
    dangerText: '#ffa198',
    pillBg: '#21262d',
  },
  light: {
    bg: '#ffffff',
    panel: '#f6f8fa',
    panelAccent: '#fff8eb',
    border: '#d0d7de',
    borderAccent: '#d97706',
    text: '#1f2328',
    textMuted: '#59636e',
    track: '#eaeef2',
    accent: '#d97706',
    accentText: '#ffffff',
    refBar: '#0969da',
    cpuBar: '#8c959f',
    dangerBg: '#ffebe9',
    dangerBorder: '#ff8182',
    dangerText: '#cf222e',
    pillBg: '#eaeef2',
  },
}

const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace"

function esc(s) {
  return String(s)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
}

function buildExportSpeedSvg(themeName) {
  const t = THEMES[themeName]
  const W = 800
  const H = 316
  const barX = 40
  const barMaxW = 490
  const barH = 30
  const maxSec = 105

  const rows = [
    {
      label: 'video-editor (full GPU color grade + AAC audio)',
      seconds: 10.82,
      fps: '55.4 fps',
      badge: '9.4x faster  ·  99% of chip speed',
      color: t.accent,
      labelWeight: 700,
      badgeAccent: true,
    },
    {
      label: 'Raw Apple M4 hardware limit (ffmpeg scale, no grading)',
      seconds: 10.72,
      fps: '56.0 fps',
      badge: 'Hardware ceiling',
      color: t.refBar,
      labelWeight: 500,
      badgeAccent: false,
    },
    {
      label: 'Standard CPU 10-bit export (ffmpeg libx265 medium)',
      seconds: 101.29,
      fps: '5.9 fps',
      badge: 'CPU baseline',
      color: t.cpuBar,
      labelWeight: 500,
      badgeAccent: false,
    },
  ]

  const rowBlocks = rows
    .map((r, i) => {
      const y = 96 + i * 64
      const w = Math.max(8, Math.round((r.seconds / maxSec) * barMaxW))
      const valueX = w > barMaxW - 140 ? barX + barMaxW + 16 : barX + w + 14
      const labelColor = i === 0 ? t.text : t.textMuted
      return `
  <text x="${barX}" y="${y}" fill="${labelColor}" font-family="${FONT}" font-size="13.5" font-weight="${r.labelWeight}">${esc(r.label)}</text>
  <rect x="${barX}" y="${y + 10}" width="${barMaxW}" height="${barH}" rx="6" fill="${t.track}"/>
  <rect x="${barX}" y="${y + 10}" width="${w}" height="${barH}" rx="6" fill="${r.color}"/>
  <text x="${valueX}" y="${y + 30}" fill="${t.text}" font-family="${FONT}" font-size="13.5" font-weight="700">${r.seconds.toFixed(1)} s (${r.fps})</text>
  ${
    r.badgeAccent
      ? `<rect x="546" y="${y + 11}" width="214" height="28" rx="14" fill="${t.accent}"/>
  <text x="653" y="${y + 29}" text-anchor="middle" fill="${t.accentText}" font-family="${FONT}" font-size="12" font-weight="700">${esc(r.badge)}</text>`
      : ''
  }`
    })
    .join('\n')

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-labelledby="title-${themeName} desc-${themeName}">
  <title id="title-${themeName}">Exporting 10 seconds of 4K 10-bit 60 fps video on Apple M4</title>
  <desc id="desc-${themeName}">video-editor finishes in 10.8 seconds (55.4 fps), within 1 percent of raw VideoToolbox (10.7 seconds) and 9.4 times faster than CPU libx265 (101.3 seconds).</desc>
  <rect width="${W}" height="${H}" rx="12" fill="${t.bg}" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="42" fill="${t.text}" font-family="${FONT}" font-size="18" font-weight="700">Exporting 10 seconds of 4K 10-bit 60 fps video (Apple M4)</text>
  <text x="40" y="64" fill="${t.textMuted}" font-family="${FONT}" font-size="13">Shorter bar means less waiting  ·  5-run median (3 runs CPU)  ·  All files verified with ffprobe</text>
  ${rowBlocks}
  <line x1="40" y1="280" x2="760" y2="280" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="300" fill="${t.textMuted}" font-family="${MONO}" font-size="11.5">Reproduce locally: node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline</text>
</svg>
`
}

function buildWorkflowSvg(themeName) {
  const t = THEMES[themeName]
  const W = 800
  const H = 330

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-labelledby="wf-title-${themeName} wf-desc-${themeName}">
  <title id="wf-title-${themeName}">One drone flight to finished 60 fps vertical video</title>
  <desc id="wf-desc-${themeName}">Comparison between the usual three-app workflow with multi-gigabyte intermediate files and a single native GPU pass finishing in 6.96 seconds with 0 GB extra files.</desc>
  <rect width="${W}" height="${H}" rx="12" fill="${t.bg}" stroke="${t.border}" stroke-width="1"/>
  <text x="36" y="40" fill="${t.text}" font-family="${FONT}" font-size="18" font-weight="700">From raw drone clip to finished 60 fps vertical video</text>
  <text x="36" y="62" fill="${t.textMuted}" font-family="${FONT}" font-size="13">Stabilization + log color + smooth slow motion + directional motion blur</text>

  <!-- Row 1: Usual 3-app chain -->
  <rect x="36" y="84" width="728" height="96" rx="10" fill="${t.panel}" stroke="${t.border}" stroke-width="1"/>
  <text x="54" y="108" fill="${t.textMuted}" font-family="${FONT}" font-size="12.5" font-weight="700">USUAL 3-APP WORKFLOW</text>
  <rect x="54" y="122" width="142" height="38" rx="6" fill="${t.bg}" stroke="${t.border}"/>
  <text x="125" y="146" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="12.5" font-weight="600">1. Stabilizer app</text>
  <text x="208" y="146" text-anchor="middle" fill="${t.textMuted}" font-family="${FONT}" font-size="14">→</text>
  <rect x="220" y="122" width="176" height="38" rx="6" fill="${t.dangerBg}" stroke="${t.dangerBorder}"/>
  <text x="308" y="146" text-anchor="middle" fill="${t.dangerText}" font-family="${FONT}" font-size="12.5" font-weight="600">Multi-GB temp export</text>
  <text x="408" y="146" text-anchor="middle" fill="${t.textMuted}" font-family="${FONT}" font-size="14">→</text>
  <rect x="420" y="122" width="166" height="38" rx="6" fill="${t.bg}" stroke="${t.border}"/>
  <text x="503" y="146" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="12.5" font-weight="600">2. Paid NLE ($295+)</text>
  <text x="598" y="146" text-anchor="middle" fill="${t.textMuted}" font-family="${FONT}" font-size="14">→</text>
  <rect x="610" y="122" width="136" height="38" rx="6" fill="${t.bg}" stroke="${t.border}"/>
  <text x="678" y="146" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="12.5" font-weight="600">3. Blur / Flow FX</text>

  <!-- Row 2: Single GPU pass -->
  <rect x="36" y="196" width="728" height="106" rx="10" fill="${t.panelAccent}" stroke="${t.borderAccent}" stroke-width="1.5"/>
  <text x="54" y="220" fill="${t.accent}" font-family="${FONT}" font-size="12.5" font-weight="700">THIS ENGINE + NATIVE STABILIZATION STAGE (1 PASS)</text>
  <rect x="54" y="234" width="144" height="44" rx="6" fill="${t.bg}" stroke="${t.border}"/>
  <text x="126" y="260" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="12.5" font-weight="600">Raw 4K 10-bit clip</text>
  <text x="210" y="261" text-anchor="middle" fill="${t.accent}" font-family="${FONT}" font-size="15" font-weight="700">→</text>
  <rect x="222" y="234" width="332" height="44" rx="6" fill="${t.accent}"/>
  <text x="388" y="254" text-anchor="middle" fill="${t.accentText}" font-family="${FONT}" font-size="12.5" font-weight="700">1 GPU pass: Stabilize + Color + Flow + Blur</text>
  <text x="388" y="270" text-anchor="middle" fill="${t.accentText}" font-family="${FONT}" font-size="11" font-weight="600">0 GB temp files on disk  ·  6.96 s for 5 s @ 60 fps</text>
  <text x="566" y="261" text-anchor="middle" fill="${t.accent}" font-family="${FONT}" font-size="15" font-weight="700">→</text>
  <rect x="578" y="234" width="168" height="44" rx="6" fill="${t.bg}" stroke="${t.borderAccent}"/>
  <text x="662" y="260" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="12.5" font-weight="700">Finished 10-bit MP4</text>
</svg>
`
}

fs.mkdirSync(MEDIA_DIR, { recursive: true })
const outputs = [
  ['chart-export-speed-dark.svg', buildExportSpeedSvg('dark')],
  ['chart-export-speed-light.svg', buildExportSpeedSvg('light')],
  ['chart-workflow-dark.svg', buildWorkflowSvg('dark')],
  ['chart-workflow-light.svg', buildWorkflowSvg('light')],
]
for (const [name, svg] of outputs) {
  const outPath = path.join(MEDIA_DIR, name)
  fs.writeFileSync(outPath, svg, 'utf8')
  console.log(`Wrote ${outPath}`)
}
