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
    pillBg: '#21262d',
    green: '#3fb950',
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
    pillBg: '#eaeef2',
    green: '#1a7f37',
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

function buildEffectsSvg(themeName) {
  const t = THEMES[themeName]
  const W = 800
  const H = 310
  const barX = 40
  const barMaxW = 450
  const barH = 30
  const maxFps = 60

  const rows = [
    {
      label: '4K 10-bit graded export (3840x2160 @ 60 fps, 10 s)',
      detail: 'Color wheels + vignette + AAC audio',
      fps: 55.44,
      wall: '10.8 s',
      color: t.accent,
      badge: '0.92x real-time',
      badgeAccent: true,
    },
    {
      label: 'Optical-flow slow motion + 180 deg vector motion blur (1080x1920 @ 60 fps, 5 s)',
      detail: 'Twixtor-style + RSMB-style GPU passes + color grade',
      fps: 24.91,
      wall: '12.0 s',
      color: t.refBar,
      badge: 'Included free',
      badgeAccent: false,
    },
  ]

  const rowBlocks = rows
    .map((r, i) => {
      const y = 98 + i * 76
      const w = Math.max(8, Math.round((r.fps / maxFps) * barMaxW))
      return `
  <text x="${barX}" y="${y}" fill="${t.text}" font-family="${FONT}" font-size="13.5" font-weight="700">${esc(r.label)}</text>
  <text x="${barX}" y="${y + 17}" fill="${t.textMuted}" font-family="${FONT}" font-size="12">${esc(r.detail)}</text>
  <rect x="${barX}" y="${y + 25}" width="${barMaxW}" height="${barH}" rx="6" fill="${t.track}"/>
  <rect x="${barX}" y="${y + 25}" width="${w}" height="${barH}" rx="6" fill="${r.color}"/>
  <text x="${barX + barMaxW + 14}" y="${y + 45}" fill="${t.text}" font-family="${FONT}" font-size="13" font-weight="700">${r.fps.toFixed(1)} fps · ${r.wall}</text>
  ${
    r.badgeAccent
      ? `<rect x="646" y="${y + 26}" width="114" height="28" rx="14" fill="${t.accent}"/>
  <text x="703" y="${y + 44}" text-anchor="middle" fill="${t.accentText}" font-family="${FONT}" font-size="11.5" font-weight="700">${esc(r.badge)}</text>`
      : `<rect x="646" y="${y + 26}" width="114" height="28" rx="14" fill="${t.pillBg}" stroke="${t.border}"/>
  <text x="703" y="${y + 44}" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="11.5" font-weight="600">${esc(r.badge)}</text>`
  }`
    })
    .join('\n')

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-labelledby="fx-title-${themeName} fx-desc-${themeName}">
  <title id="fx-title-${themeName}">Paid-tier GPU effects included free on Apple M4</title>
  <desc id="fx-desc-${themeName}">4K 10-bit graded export runs at 55.4 fps (10.8 s) and optical-flow slow motion with 180 degree vector motion blur runs at 24.9 fps (12.0 s) on Apple M4 with 0 GB temp files.</desc>
  <rect width="${W}" height="${H}" rx="12" fill="${t.bg}" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="42" fill="${t.text}" font-family="${FONT}" font-size="18" font-weight="700">Paid-tier GPU effects included free (Apple M4, 10-bit 60 fps)</text>
  <text x="40" y="64" fill="${t.textMuted}" font-family="${FONT}" font-size="13">100% local in video-editor  ·  0 GB temp files  ·  5-run median verified with ffprobe</text>
  ${rowBlocks}
  <rect x="40" y="254" width="720" height="36" rx="8" fill="${t.panelAccent}" stroke="${t.borderAccent}" stroke-width="1"/>
  <text x="400" y="276" text-anchor="middle" fill="${t.text}" font-family="${FONT}" font-size="12.5" font-weight="600">0 watermarks  ·  0 extra apps  ·  0 paid FX plugins needed  ·  10-bit HEVC &amp; ProRes</text>
</svg>
`
}

fs.mkdirSync(MEDIA_DIR, { recursive: true })
for (const legacy of ['chart-workflow-dark.svg', 'chart-workflow-light.svg']) {
  const legacyPath = path.join(MEDIA_DIR, legacy)
  if (fs.existsSync(legacyPath)) {
    fs.unlinkSync(legacyPath)
    console.log(`Removed ${legacyPath}`)
  }
}

const outputs = [
  ['chart-export-speed-dark.svg', buildExportSpeedSvg('dark')],
  ['chart-export-speed-light.svg', buildExportSpeedSvg('light')],
  ['chart-effects-dark.svg', buildEffectsSvg('dark')],
  ['chart-effects-light.svg', buildEffectsSvg('light')],
]
for (const [name, svg] of outputs) {
  const outPath = path.join(MEDIA_DIR, name)
  fs.writeFileSync(outPath, svg, 'utf8')
  console.log(`Wrote ${outPath}`)
}
