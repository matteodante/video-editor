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

function buildCompetitorsSpeedSvg(themeName) {
  const t = THEMES[themeName]
  const W = 800
  const H = 500
  const barX = 40
  const barMaxW = 330
  const barH = 26
  const maxSec = 50
  const valX = barX + barMaxW + 14

  const sections = [
    {
      title: 'A. True 10-bit Deliverable (60 Mbps + AAC)',
      yStart: 98,
      rows: [
        {
          label: 'video-editor (HEVC Main 10, true 10-bit)',
          sec: 11.61,
          valueText: '11.6 s (46.5 fps)',
          color: t.accent,
          bold: true,
          pill: '3.2x faster true 10-bit',
          pillAccent: true,
        },
        {
          label: 'FilmCraft v0.21 (H.264 High 10, true 10-bit)',
          sec: 37.23,
          valueText: '37.2 s (14.5 fps)',
          color: t.cpuBar,
          bold: false,
          pill: 'HEVC HW drops to 8-bit',
          pillAccent: false,
        },
        {
          label: 'EffectCraft v0.26 (HEVC Main 10, CPU encoder)',
          sec: 50,
          valueText: '0.74 fps (>50x slower)',
          color: t.cpuBar,
          capped: true,
          bold: false,
          pill: '80.6 s per 1.0 s clip',
          pillAccent: false,
        },
      ],
    },
    {
      title: 'B. True 10-bit Master (Apple ProRes 422 HQ + PCM)',
      yStart: 288,
      rows: [
        {
          label: 'video-editor (ProRes 422 HQ)',
          sec: 11.98,
          valueText: '12.0 s (45.1 fps)',
          color: t.accent,
          bold: true,
          pill: '2.5x–4.0x faster',
          pillAccent: true,
        },
        {
          label: 'FilmCraft v0.21 (ProRes 422 HQ)',
          sec: 30.32,
          valueText: '30.3 s (17.8 fps)',
          color: t.cpuBar,
          bold: false,
          pill: 'CPU ProRes encoder',
          pillAccent: false,
        },
        {
          label: 'EffectCraft v0.26 (ProRes 422 HQ)',
          sec: 47.96,
          valueText: '48.0 s (11.3 fps)',
          color: t.cpuBar,
          bold: false,
          pill: 'CPU ProRes encoder',
          pillAccent: false,
        },
      ],
    },
  ]

  const blocks = sections
    .map((sec) => {
      const head = `<text x="${barX}" y="${sec.yStart}" fill="${t.text}" font-family="${FONT}" font-size="14" font-weight="700">${esc(sec.title)}</text>`
      const items = sec.rows
        .map((r, i) => {
          const y = sec.yStart + 24 + i * 52
          const w = Math.max(10, Math.round((Math.min(r.sec, maxSec) / maxSec) * barMaxW))
          const labelColor = r.bold ? t.text : t.textMuted
          const capMark = r.capped
            ? `<rect x="${barX}" y="${y + 8}" width="${w}" height="${barH}" rx="6" fill="none" stroke="${t.border}" stroke-dasharray="6,4" stroke-width="1.5"/>`
            : ''
          const pill = r.pillAccent
            ? `<rect x="562" y="${y + 8}" width="198" height="26" rx="13" fill="${t.accent}"/>
  <text x="661" y="${y + 25}" text-anchor="middle" fill="${t.accentText}" font-family="${FONT}" font-size="11.5" font-weight="700">${esc(r.pill)}</text>`
            : `<rect x="562" y="${y + 8}" width="198" height="26" rx="13" fill="${t.pillBg}" stroke="${t.border}"/>
  <text x="661" y="${y + 25}" text-anchor="middle" fill="${t.textMuted}" font-family="${FONT}" font-size="11.5" font-weight="600">${esc(r.pill)}</text>`

          return `
  <text x="${barX}" y="${y}" fill="${labelColor}" font-family="${FONT}" font-size="13" font-weight="${r.bold ? 700 : 500}">${esc(r.label)}</text>
  <rect x="${barX}" y="${y + 8}" width="${barMaxW}" height="${barH}" rx="6" fill="${t.track}"/>
  <rect x="${barX}" y="${y + 8}" width="${w}" height="${barH}" rx="6" fill="${r.color}" opacity="${r.capped ? '0.45' : '1'}"/>
  ${capMark}
  <text x="${valX}" y="${y + 26}" fill="${t.text}" font-family="${FONT}" font-size="13" font-weight="${r.bold ? 700 : 600}">${esc(r.valueText)}</text>
  ${pill}`
        })
        .join('\n')
      return `${head}\n${items}`
    })
    .join('\n')

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-labelledby="cmp-speed-title-${themeName} cmp-speed-desc-${themeName}">
  <title id="cmp-speed-title-${themeName}">Real 4K 10-bit mixed timeline export time on Apple M4</title>
  <desc id="cmp-speed-desc-${themeName}">video-editor exports a 9-second 540-frame 4K mixed-codec timeline in 11.6 seconds for true 10-bit HEVC and 12.0 seconds for ProRes 422 HQ, 2.5 to 3.2 times faster than FilmCraft and 4 to over 50 times faster than EffectCraft.</desc>
  <rect width="${W}" height="${H}" rx="12" fill="${t.bg}" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="40" fill="${t.text}" font-family="${FONT}" font-size="18" font-weight="700">Real 4K 10-bit mixed timeline — export time (shorter is faster)</text>
  <text x="40" y="62" fill="${t.textMuted}" font-family="${FONT}" font-size="12.5">540 frames (9.0 s @ 59.94 fps) · HEVC 10-bit + H.264 + ProRes HQ · 2 dissolves · PNG · title · color grade · audio</text>
  ${blocks}
  <line x1="40" y1="454" x2="760" y2="454" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="476" fill="${t.textMuted}" font-family="${FONT}" font-size="11.5">Apple M4 (16 GB), 5 interleaved runs after 1 warmup, ffprobe verified. On 8-bit H.264, FilmCraft runs 10.1 s vs 11.5 s using 4.8x RAM.</text>
</svg>
`
}

function buildCompetitorsRamSvg(themeName) {
  const t = THEMES[themeName]
  const W = 800
  const H = 344
  const barX = 40
  const barMaxW = 330
  const barH = 28
  const maxMb = 7200
  const valX = barX + barMaxW + 14

  const rows = [
    {
      label: 'video-editor (ProRes 422 HQ · HEVC 10-bit uses 782 MB)',
      mb: 872,
      valueText: '872 MB  (6.7 s CPU)',
      pill: '4.1x–7.8x less RAM',
      color: t.accent,
      bold: true,
      pillAccent: true,
    },
    {
      label: 'FilmCraft v0.21 (ProRes 422 HQ · H.264-10 uses 4,033 MB)',
      mb: 3569,
      valueText: '3,569 MB  (251 s CPU)',
      pill: '38x more CPU work',
      color: t.cpuBar,
      bold: false,
      pillAccent: false,
    },
    {
      label: 'EffectCraft v0.26 (ProRes 422 HQ)',
      mb: 6838,
      valueText: '6,838 MB  (382 s CPU)',
      pill: '57x more CPU work',
      color: t.cpuBar,
      bold: false,
      pillAccent: false,
    },
  ]

  const rowBlocks = rows
    .map((r, i) => {
      const y = 104 + i * 56
      const w = Math.max(10, Math.round((r.mb / maxMb) * barMaxW))
      const labelColor = r.bold ? t.text : t.textMuted
      const pill = r.pillAccent
        ? `<rect x="572" y="${y + 8}" width="188" height="28" rx="14" fill="${t.accent}"/>
  <text x="666" y="${y + 26}" text-anchor="middle" fill="${t.accentText}" font-family="${FONT}" font-size="11.5" font-weight="700">${esc(r.pill)}</text>`
        : `<rect x="572" y="${y + 8}" width="188" height="28" rx="14" fill="${t.pillBg}" stroke="${t.border}"/>
  <text x="666" y="${y + 26}" text-anchor="middle" fill="${t.textMuted}" font-family="${FONT}" font-size="11.5" font-weight="600">${esc(r.pill)}</text>`

      return `
  <text x="${barX}" y="${y}" fill="${labelColor}" font-family="${FONT}" font-size="13" font-weight="${r.bold ? 700 : 500}">${esc(r.label)}</text>
  <rect x="${barX}" y="${y + 8}" width="${barMaxW}" height="${barH}" rx="6" fill="${t.track}"/>
  <rect x="${barX}" y="${y + 8}" width="${w}" height="${barH}" rx="6" fill="${r.color}"/>
  <text x="${valX}" y="${y + 27}" fill="${t.text}" font-family="${FONT}" font-size="13" font-weight="${r.bold ? 700 : 600}">${esc(r.valueText)}</text>
  ${pill}`
    })
    .join('\n')

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-labelledby="cmp-ram-title-${themeName} cmp-ram-desc-${themeName}">
  <title id="cmp-ram-title-${themeName}">Peak memory and CPU work on 4K mixed timeline (ProRes 422 HQ)</title>
  <desc id="cmp-ram-desc-${themeName}">On the exact same ProRes 422 HQ export of the 4K mixed timeline, video-editor uses 872 MB peak RAM and 6.7 seconds CPU work, compared to 3,569 MB and 251 seconds CPU for FilmCraft and 6,838 MB and 382 seconds CPU for EffectCraft.</desc>
  <rect width="${W}" height="${H}" rx="12" fill="${t.bg}" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="40" fill="${t.text}" font-family="${FONT}" font-size="18" font-weight="700">Peak memory (RAM) &amp; CPU work (ProRes 422 HQ, 4K mixed)</text>
  <text x="40" y="62" fill="${t.textMuted}" font-family="${FONT}" font-size="12.5">Lower is better  ·  Apple M4 (16 GB), /usr/bin/time -l, 5-run median  ·  Same-codec comparison</text>
  ${rowBlocks}
  <line x1="40" y1="292" x2="760" y2="292" stroke="${t.border}" stroke-width="1"/>
  <text x="40" y="316" fill="${t.textMuted}" font-family="${FONT}" font-size="11.5">On HEVC Main 10, video-editor drops to 782 MB RAM (5.2 s CPU) vs FilmCraft H.264 High 10 at 4,033 MB RAM (282 s CPU, 54x).</text>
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
  ['chart-competitors-speed-dark.svg', buildCompetitorsSpeedSvg('dark')],
  ['chart-competitors-speed-light.svg', buildCompetitorsSpeedSvg('light')],
  ['chart-competitors-ram-dark.svg', buildCompetitorsRamSvg('dark')],
  ['chart-competitors-ram-light.svg', buildCompetitorsRamSvg('light')],
]
for (const [name, svg] of outputs) {
  const outPath = path.join(MEDIA_DIR, name)
  fs.writeFileSync(outPath, svg, 'utf8')
  console.log(`Wrote ${outPath}`)
}
