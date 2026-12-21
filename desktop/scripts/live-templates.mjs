#!/usr/bin/env node
// Live check, in the standalone app over CDP, of a Motion Graphics Template built in the app:
// - a lower third whose box sizes and centres itself on its title with `sourceRectAtTime()`, takes its colour from a
//   Color Control, and whose accent bar wiggles and ping-pongs (`wiggle()`, `loopOut("pingpong")`);
// - the title string and the Color Control promoted to template controls, two instances with their own strings and
//   colours;
// - the preview and an export draw both instances alike, and the export matches the engine's own renders;
// - screenshots of the expression editor with a syntax error, the Expression Control inspector and the template browser.
// Needs `npm --prefix desktop/apps/standalone run build` and an `editor` CLI build (`cargo build -p editor-cli`).
// Usage: node desktop/scripts/live-templates.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import zlib from 'node:zlib'
import { cleanupScratchDir } from './e2e-parity-helpers.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  runtimeEnv,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const PROJECT_ID = 'live-templates'
const PARTIALS = path.join(import.meta.dirname, '../packages/editor-ui/src/i18n/locales/partials')
const FPS = 30
const FRAMES = 90
const [W, H] = [1920, 1080]
const PROBES = [10, 40, 70]
const ACCENT_A = [0xe0, 0x24, 0x5e]
const ACCENT_B = [0x1d, 0xa1, 0xf2]
const BACKGROUND = [0x0d, 0x14, 0x24]
const WHITE = [0xff, 0xff, 0xff]
// The accent bar's white at its lowest loopOut opacity over the background.
const BAR_GREY = [0x4a, 0x4f, 0x5b]

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-live-templates-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

const track = (id, name, order) => ({
  id,
  name,
  kind: 'video',
  height: 60,
  locked: false,
  visible: true,
  muted: false,
  solo: false,
  order,
})

const transform = (x, y, width, height) => ({ x, y, width, height, rotation: 0, opacity: 1 })

const instance = (id, trackId, label, y) => ({
  id,
  type: 'composition',
  trackId,
  compositionId: 'lt',
  from: 0,
  durationInFrames: FRAMES,
  label,
  compositionWidth: W,
  compositionHeight: H,
  sourceStart: 0,
  speed: 1,
  transform: transform(0, y, W, H),
})

// The lower third as it starts: a title, a box and an accent bar, with no expressions or controls yet.
function project(now) {
  // A Motion composition (as the app makes one), so the Motion workspace edits it.
  const lowerThird = {
    id: 'lt',
    name: 'Lower third',
    editorKind: 'composite-2d',
    fps: FPS,
    width: W,
    height: H,
    durationInFrames: FRAMES,
    tracks: [track('l-title', 'Title', 0), track('l-bar', 'Bar', 1), track('l-box', 'Box', 2)],
    items: [
      {
        id: 'title',
        type: 'text',
        trackId: 'l-title',
        from: 0,
        durationInFrames: FRAMES,
        label: 'Title',
        text: 'Name',
        color: '#ffffff',
        fontFamily: 'Inter',
        fontSize: 72,
        transform: transform(-360, 330, 1000, 120),
      },
      {
        id: 'bar',
        type: 'shape',
        trackId: 'l-bar',
        from: 0,
        durationInFrames: FRAMES,
        label: 'Bar',
        shapeType: 'rectangle',
        fillColor: '#ffffff',
        transform: transform(-860, 330, 14, 120),
      },
      {
        id: 'box',
        type: 'shape',
        trackId: 'l-box',
        from: 0,
        durationInFrames: FRAMES,
        label: 'Box',
        shapeType: 'rectangle',
        fillColor: '#202020',
        transform: transform(-360, 330, 300, 120),
      },
    ],
    transitions: [],
    keyframes: [],
  }
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'Live Templates',
    createdAt: now,
    updatedAt: now,
    duration: FRAMES / FPS,
    metadata: { width: W, height: H, fps: FPS, backgroundColor: '#0d1424' },
    media: {},
    timeline: {
      tracks: [track('t-a', 'V2', 0), track('t-b', 'V1', 1)],
      items: [instance('lt-a', 't-a', 'Lower third A', 0), instance('lt-b', 't-b', 'Lower third B', -300)],
      transitions: [],
      keyframes: [],
      compositions: [lowerThird],
    },
  }
}

function seedWorkspace(workspaceDir) {
  const now = Date.now()
  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify({ version: '1.0', updatedAt: now, projects: [{ id: PROJECT_ID, name: 'Live Templates', updatedAt: now }] }),
  )
  const dir = path.join(workspaceDir, 'projects', PROJECT_ID)
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(path.join(dir, 'media-links.json'), JSON.stringify({ version: '1.0', mediaIds: [] }))
  fs.writeFileSync(path.join(dir, 'project.json'), JSON.stringify(project(now), null, 2))
}

const expr = (item, target, source) => ({
  op: 'setPropertyExpression',
  composition_id: 'lt',
  item_id: item,
  target_property: target,
  source,
  enabled: true,
})

// Builds the template through the editor's own command path, as the panels do.
const BUILD = [
  { op: 'setExpressionControl', composition_id: 'lt', item_id: 'box', control_id: 'accent', name: 'Accent', kind: 'color', value: '#ff9a1a' },
  expr('box', 'width', 'thisComp.layer("title").sourceRectAtTime(time, false).width + 80'),
  expr('box', 'fillColor', 'thisComp.layer("box").effect("Accent")("Color")'),
  { op: 'setKeyframe', composition_id: 'lt', item_id: 'bar', property: 'opacity', frame: 0, value: 0.25, easing: 'linear' },
  { op: 'setKeyframe', composition_id: 'lt', item_id: 'bar', property: 'opacity', frame: 15, value: 1, easing: 'linear' },
  expr('bar', 'opacity', 'loopOut("pingpong")'),
  expr('bar', 'position', 'wiggle(2, 14)'),
  {
    op: 'setCompositionControls',
    composition_id: 'lt',
    controls: [
      { id: 'name', name: 'Name', targetItemId: 'title', property: 'text.text' },
      { id: 'accent', name: 'Accent', targetItemId: 'box', property: 'control:color:accent' },
    ],
  },
  { op: 'setCompositionControlOverride', composition_id: null, item_id: 'lt-a', control_id: 'name', value: 'Ada Lovelace' },
  { op: 'setCompositionControlOverride', composition_id: null, item_id: 'lt-a', control_id: 'accent', value: '#e0245e' },
  { op: 'setCompositionControlOverride', composition_id: null, item_id: 'lt-b', control_id: 'name', value: 'Bo' },
  { op: 'setCompositionControlOverride', composition_id: null, item_id: 'lt-b', control_id: 'accent', value: '#1da1f2' },
]

// Seeks to `frame`, waits until the engine delivers it, then crops the preview from a full-page capture (a clipped
// capture returns the engine surface black on macOS).
async function previewAt(cdp, frame, outDir) {
  const delivered = await cdp.evalValue(`(async () => {
    const got = new Promise((resolve) => {
      let unsub = () => {};
      const timer = setTimeout(() => { unsub(); resolve(false); }, 8000);
      unsub = window.editorHost.frames.subscribe((f) => {
        try { f.open().close(); } catch {}
        if (f.n === ${frame}) { clearTimeout(timer); unsub(); resolve(true); }
      });
    });
    window.__m3Seek(${frame});
    return got;
  })()`)
  await sleep(400)
  const rect = await cdp.evalValue(`(() => {
    const host = document.querySelector('[data-engine-preview]');
    const target = host && (host.querySelector('canvas') || host);
    if (!target) return null;
    const r = target.getBoundingClientRect();
    return { x: Math.max(0, r.left), y: Math.max(0, r.top), width: r.width, height: r.height };
  })()`)
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const png = await cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const sx = bmp.width / window.innerWidth;
    const sy = bmp.height / window.innerHeight;
    const r = ${JSON.stringify(rect)};
    const full = document.createElement('canvas');
    full.width = Math.round(r.width * sx);
    full.height = Math.round(r.height * sy);
    full.getContext('2d').drawImage(bmp, r.x * sx, r.y * sy, r.width * sx, r.height * sy, 0, 0, full.width, full.height);
    bmp.close();
    return full.toDataURL('image/png').split(',')[1];
  })()`)
  const file = path.join(outDir, `preview-${String(frame).padStart(3, '0')}.png`)
  fs.writeFileSync(file, Buffer.from(png, 'base64'))
  return { frame, delivered, file }
}

// RGB(A) 8-bit, non-interlaced PNGs as the editor CLI and the canvas write them.
function readPng(file) {
  const b = fs.readFileSync(file)
  let i = 8
  let w = 0
  let h = 0
  let channels = 0
  const idat = []
  while (i < b.length) {
    const n = b.readUInt32BE(i)
    const type = b.toString('latin1', i + 4, i + 8)
    const data = b.subarray(i + 8, i + 8 + n)
    if (type === 'IHDR') {
      w = data.readUInt32BE(0)
      h = data.readUInt32BE(4)
      if (data[8] !== 8 || data[12] !== 0) throw new Error(`${file}: not an 8-bit non-interlaced PNG`)
      channels = { 2: 3, 6: 4 }[data[9]]
      if (!channels) throw new Error(`${file}: colour type ${data[9]}`)
    } else if (type === 'IDAT') idat.push(data)
    i += 12 + n
  }
  const raw = zlib.inflateSync(Buffer.concat(idat))
  const stride = w * channels
  const out = Buffer.alloc(h * stride)
  for (let y = 0; y < h; y++) {
    const filter = raw[y * (stride + 1)]
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1))
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? out[y * stride + x - channels] : 0
      const up = y > 0 ? out[(y - 1) * stride + x] : 0
      const c = x >= channels && y > 0 ? out[(y - 1) * stride + x - channels] : 0
      let pred = 0
      if (filter === 1) pred = a
      else if (filter === 2) pred = up
      else if (filter === 3) pred = (a + up) >> 1
      else if (filter === 4) {
        const p = a + up - c
        const [pa, pb, pc] = [Math.abs(p - a), Math.abs(p - up), Math.abs(p - c)]
        pred = pa <= pb && pa <= pc ? a : pb <= pc ? up : c
      }
      out[y * stride + x] = (line[x] + pred) & 255
    }
  }
  return { w, h, channels, px: out }
}

// A 96x54 luma grid (box average) of a PNG of any size.
function lumaGrid(img) {
  const [gw, gh] = [96, 54]
  const sum = new Float64Array(gw * gh)
  const count = new Float64Array(gw * gh)
  for (let y = 0; y < img.h; y++) {
    const gy = Math.min(gh - 1, Math.floor((y * gh) / img.h))
    for (let x = 0; x < img.w; x++) {
      const gx = Math.min(gw - 1, Math.floor((x * gw) / img.w))
      const p = (y * img.w + x) * img.channels
      sum[gy * gw + gx] += 0.2126 * img.px[p] + 0.7152 * img.px[p + 1] + 0.0722 * img.px[p + 2]
      count[gy * gw + gx]++
    }
  }
  return Array.from(sum, (s, i) => s / Math.max(1, count[i]))
}

const meanAbs = (a, b) => a.reduce((s, v, i) => s + Math.abs(v - b[i]), 0) / a.length

// Where a colour is drawn: pixel count and bounding box as fractions of the frame (so preview and export compare).
function colourRegion(img, rgb, tolerance = 28) {
  let n = 0
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity]
  for (let y = 0; y < img.h; y++) {
    for (let x = 0; x < img.w; x++) {
      const p = (y * img.w + x) * img.channels
      if (
        Math.abs(img.px[p] - rgb[0]) <= tolerance &&
        Math.abs(img.px[p + 1] - rgb[1]) <= tolerance &&
        Math.abs(img.px[p + 2] - rgb[2]) <= tolerance
      ) {
        n++
        x0 = Math.min(x0, x)
        x1 = Math.max(x1, x)
        y0 = Math.min(y0, y)
        y1 = Math.max(y1, y)
      }
    }
  }
  if (n === 0) return { pixels: 0, sharePct: 0, width: 0, height: 0, centerY: null }
  return {
    pixels: n,
    sharePct: Number(((n * 100) / (img.w * img.h)).toFixed(3)),
    width: Number(((x1 - x0 + 1) / img.w).toFixed(4)),
    height: Number(((y1 - y0 + 1) / img.h).toFixed(4)),
    centerY: Number(((y0 + y1) / 2 / img.h).toFixed(4)),
  }
}

// Where each palette colour is drawn when every pixel goes to its nearest palette entry: a screenshot of the preview
// passes the engine surface through the display's colour conversion, which moves a saturated colour by tens of codes
// (the report keeps the colours actually captured), so the preview's boxes are told apart by nearest colour.
function nearestRegions(img, palette) {
  const boxes = palette.map(() => ({ n: 0, x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity }))
  for (let y = 0; y < img.h; y++) {
    for (let x = 0; x < img.w; x++) {
      const p = (y * img.w + x) * img.channels
      let best = 0
      let bestD = Infinity
      palette.forEach((c, i) => {
        const d = (img.px[p] - c[0]) ** 2 + (img.px[p + 1] - c[1]) ** 2 + (img.px[p + 2] - c[2]) ** 2
        if (d < bestD) [best, bestD] = [i, d]
      })
      const b = boxes[best]
      b.n++
      b.x0 = Math.min(b.x0, x)
      b.x1 = Math.max(b.x1, x)
      b.y0 = Math.min(b.y0, y)
      b.y1 = Math.max(b.y1, y)
    }
  }
  return boxes.map((b) =>
    b.n === 0
      ? { pixels: 0, sharePct: 0, width: 0, height: 0, centerY: null }
      : {
          pixels: b.n,
          sharePct: Number(((b.n * 100) / (img.w * img.h)).toFixed(3)),
          width: Number(((b.x1 - b.x0 + 1) / img.w).toFixed(4)),
          height: Number(((b.y1 - b.y0 + 1) / img.h).toFixed(4)),
          centerY: Number(((b.y0 + b.y1) / 2 / img.h).toFixed(4)),
        },
  )
}

// The most common exact colours of a PNG (background first), to show what a box was drawn in.
function dominantColours(img, n = 4) {
  const counts = new Map()
  for (let p = 0; p < img.w * img.h * img.channels; p += img.channels) {
    const key = `${img.px[p]},${img.px[p + 1]},${img.px[p + 2]}`
    counts.set(key, (counts.get(key) ?? 0) + 1)
  }
  return [...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, n)
}

// Luma PSNR of two same-size PNGs, plus the share of pixels more than 24 codes apart.
function compare(fileA, fileB) {
  const a = readPng(fileA)
  const b = readPng(fileB)
  if (a.w !== b.w || a.h !== b.h) return { psnr: 0, badPct: 100, size: [a.w, a.h, b.w, b.h] }
  let se = 0
  let bad = 0
  const n = a.w * a.h
  for (let p = 0; p < n; p++) {
    const ya = 0.2126 * a.px[p * a.channels] + 0.7152 * a.px[p * a.channels + 1] + 0.0722 * a.px[p * a.channels + 2]
    const yb = 0.2126 * b.px[p * b.channels] + 0.7152 * b.px[p * b.channels + 1] + 0.0722 * b.px[p * b.channels + 2]
    se += (ya - yb) ** 2
    if (Math.abs(ya - yb) > 24) bad++
  }
  const mse = se / n
  return {
    psnr: Number((mse === 0 ? 99 : 10 * Math.log10((255 * 255) / mse)).toFixed(2)),
    badPct: Number(((bad * 100) / n).toFixed(4)),
  }
}

// The colours a full-page capture gives two CSS swatches of the accents: the reference for the preview's boxes, since
// the capture goes through the same display colour conversion as the engine surface (a colour outside the display's
// gamut comes back changed).
async function captureSwatches(cdp, outDir) {
  const swatch = (rgb, left) =>
    `(() => { const d = document.createElement('div'); d.className = 'live-swatch'; d.style.cssText = 'position:fixed;top:0;left:${left}px;width:48px;height:48px;z-index:2147483647;background:rgb(${rgb.join(',')})'; document.body.appendChild(d); })()`
  await cdp.evalValue(swatch(ACCENT_A, 0))
  await cdp.evalValue(swatch(ACCENT_B, 60))
  await sleep(300)
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  await cdp.evalValue(`document.querySelectorAll('.live-swatch').forEach((d) => d.remove())`)
  const file = path.join(outDir, 'swatches.png')
  fs.writeFileSync(file, Buffer.from(shot.data, 'base64'))
  const img = readPng(file)
  const scale = img.w / (await cdp.evalValue('window.innerWidth'))
  const at = (x, y) => {
    const p = (Math.round(y * scale) * img.w + Math.round(x * scale)) * img.channels
    return [img.px[p], img.px[p + 1], img.px[p + 2]]
  }
  return { a: at(24, 24), b: at(84, 24) }
}

const click = async (cdp, selector) => {
  const pt = await cdp.evalValue(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    el.scrollIntoView({ block: 'center', inline: 'center' });
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
  })()`)
  if (!pt) return false
  await cdp.click(pt.x, pt.y, 1)
  return true
}

const present = (cdp, selector) =>
  waitFor(selector, async () => cdp.evalValue(`!!document.querySelector(${JSON.stringify(selector)})`), 15000, 200).then(
    () => true,
    () => false,
  )

async function screenshots(cdp, outDir) {
  const shots = {}
  // The template browser, with the lower third the commands promoted.
  shots.templateBrowserTab = await click(cdp, '[data-testid="sidebar-tab-templates"]')
  shots.templateBrowser = await present(cdp, '[data-testid="template-entry-lt"]')
  await sleep(500)
  await cdp.capturePng('template-browser.png')
  // The Expression Control inspector of the box inside the template.
  await cdp.evalValue(`window.__m3EnterComposition('lt', 'Lower third')`)
  await sleep(800)
  await cdp.evalValue(`window.__m3Select(['box'])`)
  await sleep(500)
  // The inspector sits in the clip panel's Video tab.
  shots.videoTab = await click(cdp, '[data-testid="clip-tab-vfx3d"]')
  shots.inspector = await present(cdp, '[data-testid="expression-controls-inspector"] [data-testid="expression-control"]')
  shots.inspectorControls = await cdp.evalValue(
    `Array.from(document.querySelectorAll('[data-testid="expression-control"]')).map((e) => [e.dataset.controlId, e.dataset.controlKind])`,
  )
  await cdp.evalValue(`document.querySelector('[data-testid="expression-controls-inspector"]')?.scrollIntoView({ block: 'center' })`)
  await sleep(500)
  await cdp.capturePng('expression-control-inspector.png')
  // The expression editor with a syntax error: the Motion workspace's timeline for the template composition.
  shots.motionWorkspace = await click(cdp, '[data-testid="workspace-tab-motion"]')
  await sleep(1200)
  await cdp.evalValue(`window.__m3Select(['bar'])`)
  await sleep(500)
  // Twirl the layers open (shift-click on a layer's expand button expands them all); its label is localized.
  const expandLabels = fs
    .readdirSync(PARTIALS)
    .map((lang) => JSON.parse(fs.readFileSync(path.join(PARTIALS, lang, 'editor.json'), 'utf8')).editor?.compose?.expandLayerProperties)
    .filter(Boolean)
  shots.layersExpanded = await cdp.evalValue(`(() => {
    const labels = new Set(${JSON.stringify(expandLabels)});
    const button = Array.from(document.querySelectorAll('button[aria-label]')).find((b) => labels.has(b.getAttribute('aria-label')));
    if (!button) return false;
    button.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, shiftKey: true }));
    return true;
  })()`)
  await sleep(800)
  shots.expressionRows = await present(cdp, '[data-testid="property-expression-button"]')
  await cdp.capturePng('motion-workspace.png')
  shots.expressionButton = await cdp.evalValue(`(() => {
    const buttons = Array.from(document.querySelectorAll('[data-testid="property-expression-button"]'));
    const pick = ['opacity', 'width'].map((p) => buttons.find((b) => b.dataset.property === p)).find(Boolean) ?? buttons[0];
    if (!pick) return null;
    pick.click();
    return pick.dataset.property;
  })()`)
  shots.expressionDock = await present(cdp, '[data-testid="expression-editor-input"]')
  if (!shots.expressionDock) return shots
  await cdp.evalValue(`(() => {
    const el = document.querySelector('[data-testid="expression-editor-input"]');
    el.focus();
    el.select?.();
  })()`)
  await cdp.send('Input.insertText', { text: 'var w = wiggle(2, 10;\nw' })
  shots.diagnosticShown = await present(cdp, '[data-testid="expression-diagnostic"]')
  shots.diagnostic = await cdp.evalValue(`(() => {
    const d = document.querySelector('[data-testid="expression-diagnostic"]');
    const apply = document.querySelector('[data-testid="expression-editor-apply"]');
    return d ? { kind: d.dataset.kind ?? null, text: d.textContent, applyDisabled: !!apply?.disabled } : null;
  })()`)
  await cdp.evalValue(`document.querySelector('[data-testid="dopesheet-expression-dock"]')?.scrollIntoView({ block: 'center' })`)
  await sleep(400)
  await cdp.capturePng('expression-editor-syntax-error.png')
  return shots
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  assertBuiltArtifacts()
  const cli = findEditorCli()
  if (!cli) throw new Error('no editor CLI build; run `cargo build -p editor-cli` first')
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-templates-'))
  try {
    fs.mkdirSync(outDir, { recursive: true })
    const dirs = Object.fromEntries(['user-data', 'workspace', 'cache'].map((d) => [d, path.join(scratch, d)]))
    for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true })
    seedWorkspace(dirs.workspace)
    const exportMp4 = path.join(scratch, 'export.mp4')
    const projectFile = path.join(scratch, 'project.json')

    const session = await withElectronSession({
      userDataDir: dirs['user-data'],
      workspaceDir: dirs.workspace,
      cacheDir: dirs.cache,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        await cdp.capturePng('before-template.png')
        const applied = []
        for (const command of BUILD) {
          const delta = await cdp.evalValue(`window.__m3Dispatch(${JSON.stringify(command)})`)
          applied.push({ op: command.op, revision: delta?.revision ?? null })
        }
        await sleep(1500)
        const viewport = await measurePreviewViewport(cdp)
        const probes = []
        for (const frame of PROBES) probes.push(await previewAt(cdp, frame, outDir))
        await cdp.capturePng('editor-two-instances.png')
        const swatches = await captureSwatches(cdp, outDir)
        // What the session reports for the template's own expressions (evaluated in Rust).
        const reports = await cdp.evalValue(`(async () => {
          const s = window.editorHost.session;
          const r = (item, property, frame) => s.expressionReport(item, property, frame, 'lt');
          return {
            barOpacity8: await r('bar', 'opacity', 8),
            barOpacity22: await r('bar', 'opacity', 22),
            barOpacity15: await r('bar', 'opacity', 15),
            barPosition0: await r('bar', 'position', 0),
            barPosition20: await r('bar', 'position', 20),
            barPosition20Again: await r('bar', 'position', 20),
            boxWidth0: await r('box', 'width', 0),
            boxFill0: await r('box', 'fillColor', 0),
            check: await s.checkExpression('wiggle(2, '),
          };
        })()`)
        const live = await cdp.evalValue('window.editorHost.session.projectJson()')
        fs.writeFileSync(projectFile, typeof live === 'string' ? live : JSON.stringify(live))
        const jobId = await cdp.evalValue(`(async () => window.editorHost.export.start({
          projectJson: await window.editorHost.session.projectJson(),
          mediaFiles: {},
          outPath: ${JSON.stringify(exportMp4)},
          codec: 'h264',
          audioCodec: 'aac',
          width: ${W},
          height: ${H},
          overwrite: true,
        }))()`)
        let exported = null
        for (let i = 0; i < 1200 && !exported; i++) {
          const p = await cdp.evalValue(`window.editorHost.export.progress(${JSON.stringify(jobId)})`)
          if (p.status === 'done' || p.status === 'error' || p.status === 'cancelled') exported = p
          else await sleep(250)
        }
        const shots = await screenshots(cdp, outDir)
        return { applied, viewport, probes, swatches, reports, exported, shots }
      },
    })

    const env = runtimeEnv(process.env)
    const probe = JSON.parse(execFileSync(cli, ['probe', exportMp4], { env, encoding: 'utf8' }))
    const video = probe.video ?? probe
    const { applied, viewport, probes, swatches, reports, exported, shots } = session.result
    const frames = PROBES.map((frame) => {
      const exp = path.join(outDir, `export-${String(frame).padStart(3, '0')}.png`)
      const ref = path.join(outDir, `render-${String(frame).padStart(3, '0')}.png`)
      execFileSync(cli, ['frame', exportMp4, '--at', String((frame + 0.5) / FPS), '--out', exp], { env })
      execFileSync(cli, ['render', projectFile, '--frame', String(frame), '--out', ref], { env })
      const preview = probes.find((p) => p.frame === frame)
      const [pImg, eImg, rImg] = [readPng(preview.file), readPng(exp), readPng(ref)]
      return {
        frame,
        exportVsRender: compare(exp, ref),
        previewVsExportLuma: Number(meanAbs(lumaGrid(pImg), lumaGrid(eImg)).toFixed(3)),
        export: { a: colourRegion(eImg, ACCENT_A), b: colourRegion(eImg, ACCENT_B) },
        preview: (([, a, b]) => ({ a, b }))(nearestRegions(pImg, [BACKGROUND, ACCENT_A, ACCENT_B, WHITE, BAR_GREY])),
        render: { a: colourRegion(rImg, ACCENT_A), b: colourRegion(rImg, ACCENT_B) },
        colours: { preview: dominantColours(pImg), export: dominantColours(eImg), render: dominantColours(rImg) },
      }
    })
    const near = (x, y, tol) => Math.abs(x - y) <= tol
    const flat = (v) => [v].flat(2).map(Number)
    const sameValue = (a, b) => a != null && b != null && flat(a).every((x, i) => near(x, flat(b)[i], 1e-6))
    const checks = {
      cleanHost:
        !session.leaked &&
        session.windowErrorsCount === 0 &&
        session.consoleErrors.length === 0 &&
        session.exceptions.length === 0 &&
        session.exitCode === 0,
      everyCommandApplied: applied.every((a) => typeof a.revision === 'number'),
      viewportDrawn: viewport.nonBlackPct >= 1,
      everyProbeDelivered: probes.every((p) => p.delivered),
      exportDone: exported?.status === 'done' && video.width === W && video.height === H,
      exportMatchesTheEngine: frames.every((f) => f.exportVsRender.psnr >= 35 && f.exportVsRender.badPct < 0.5),
      bothInstancesInTheirColours: frames.every(
        (f) => f.export.a.pixels > 2000 && f.export.b.pixels > 2000 && f.preview.a.pixels > 200 && f.preview.b.pixels > 200,
      ),
      // `sourceRectAtTime()`: the box around "Ada Lovelace" is wider than the one around "Bo".
      boxesSizedToTheirStrings: frames.every((f) => f.export.a.width > f.export.b.width + 0.1),
      previewMatchesExport: frames.every(
        (f) =>
          f.previewVsExportLuma < 6 &&
          near(f.preview.a.width, f.export.a.width, 0.03) &&
          near(f.preview.b.width, f.export.b.width, 0.03),
      ),
      loopOutPingpong:
        sameValue(reports.barOpacity8?.value, reports.barOpacity22?.value) &&
        !sameValue(reports.barOpacity8?.value, reports.barOpacity15?.value) &&
        reports.barOpacity8?.error === null,
      wiggleSeededAndMoving:
        sameValue(reports.barPosition20?.value, reports.barPosition20Again?.value) &&
        !sameValue(reports.barPosition0?.value, reports.barPosition20?.value),
      templateDefaultUnchanged: typeof reports.boxWidth0?.value === 'number' && reports.boxWidth0.error === null,
      syntaxErrorReported: reports.check !== null && typeof reports.check?.line === 'number',
      templateBrowserShown: shots.templateBrowser,
      inspectorShowsTheColorControl: shots.inspector && shots.inspectorControls.some(([id, kind]) => id === 'accent' && kind === 'color'),
      expressionEditorShowsTheError: Boolean(
        shots.diagnosticShown && shots.diagnostic?.kind === 'compile' && shots.diagnostic?.applyDisabled,
      ),
    }
    const passed = Object.values(checks).every(Boolean)
    const report = {
      timestamp: new Date().toISOString(),
      platform: process.platform,
      passed,
      checks,
      applied,
      viewport,
      swatches: { css: { a: ACCENT_A, b: ACCENT_B }, captured: swatches },
      reports,
      frames,
      shots,
      export: { status: exported?.status, summary: exported, probe: video },
      host: {
        leaked: session.leaked,
        windowErrors: session.windowErrorsCount,
        consoleErrors: session.consoleErrors,
        exceptions: session.exceptions,
        exitCode: session.exitCode,
      },
    }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    console.log(JSON.stringify({ passed, outDir, checks, swatches, frames, reports, shots }, null, 2))
    if (!passed) process.exitCode = 1
  } finally {
    cleanupScratchDir(scratch)
  }
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
