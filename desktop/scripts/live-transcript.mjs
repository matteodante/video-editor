#!/usr/bin/env node
// Live check, in the standalone app over CDP, of local transcription and text-based editing on a 60 s spoken clip:
//   1. the Transcript panel starts a transcription; the model download prompt appears with nothing on disk and the
//      engine reporting the model missing; Download fetches Whisper base, whose files must match the pinned SHA-256
//      of `crates/editor-vision/src/manifest.rs`; the words appear in the panel;
//   2. Generate captions (the clip's context menu) puts the transcript's captions on the timeline;
//   3. two sentences are selected word by word, marked and deleted; then every pause of 0.5 s or more is removed;
//      the video, its linked audio, a title on another sync-locked track and the captions lose the same frames;
//   4. the captions dialog writes an .srt from the transcript and one from the captions on the timeline;
//   5. playback: at each sampled cue the preview shows a caption, and playback over a cut runs without a stall
//      (live audio is not captured: the export's transcription below covers what is heard);
//   6. the cut is exported by the engine and transcribed again with `editor transcribe`, using the model the app
//      downloaded: `scripts/transcript-cut-judge.mjs` (the thresholds `scripts/check-transcript-cuts.mjs` uses) checks
//      the deleted sentences are gone, the kept ones heard, the duration, and that each caption of both .srt files
//      starts where its words are heard; the exported frames at the sampled cues show the captions.
// The clip is cut from the speech recording named by an environment variable (never printed or saved; the clip is
// seeded under a neutral name). Every run seeds a fresh workspace, user data and cache folder in the OS temp dir.
// Screenshots (ui-*.png), a preview and an exported frame with a caption, both .srt files and summary.json go to
// --out-dir; the process exits 1 when a check fails.
// Needs `npm --prefix desktop/apps/standalone run build`, a release or debug `editor` CLI build, the network for the
// model download, and the ONNX Runtime library (`scripts/fetch-onnxruntime.sh`).
// Usage: SPEECH=/Volumes/SSD/speech.mp3 node desktop/scripts/live-transcript.mjs --speech-env SPEECH
//          [--out-dir <dir>] [--scratch-env NAME,NAME]   (each NAME must already point into the OS temp dir)
import { execFileSync } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  findEditorCli,
  openProjectFromDashboard,
  runtimeEnv,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import { judgeTranscriptCut, longSentences } from '../../scripts/transcript-cut-judge.mjs'

const VIDEO_EDITOR_ROOT = path.resolve(import.meta.dirname, '../..')
const PROJECT_ID = 'live-transcript'
const FPS = 30
const CLIP_SECONDS = 60
const CLIP_FRAMES = CLIP_SECONDS * FPS
const [W, H] = [640, 360]
const MODEL_ID = 'whisper-base'
const PAUSE_SECONDS = '0.5'
const SHIFT = 8

function parseArgs(argv) {
  const opts = {
    outDir: path.join(os.tmpdir(), `editor-live-transcript-${Date.now()}`),
    speechEnv: null,
    scratchEnv: [],
  }
  for (let i = 0; i < argv.length; i++) {
    const [flag, inline] = argv[i].split('=', 2)
    const value = () => inline ?? argv[++i]
    if (flag === '--out-dir') opts.outDir = path.resolve(value())
    else if (flag === '--speech-env') opts.speechEnv = value()
    else if (flag === '--scratch-env') opts.scratchEnv = value().split(',').filter(Boolean)
  }
  if (!opts.speechEnv) throw new Error('--speech-env NAME is required (NAME holds the path of a speech recording)')
  return opts
}

function onnxRuntimeLibrary() {
  if (process.env.EDITOR_ONNXRUNTIME_PATH) return process.env.EDITOR_ONNXRUNTIME_PATH
  const rel =
    process.platform === 'darwin'
      ? 'vendor/onnxruntime/macos-arm64/libonnxruntime.dylib'
      : process.platform === 'win32'
        ? 'vendor/onnxruntime/windows-x86_64/onnxruntime.dll'
        : 'vendor/onnxruntime/linux-x86_64/libonnxruntime.so'
  for (const base of [VIDEO_EDITOR_ROOT, path.dirname(VIDEO_EDITOR_ROOT)]) {
    if (fs.existsSync(path.join(base, rel))) return path.join(base, rel)
  }
  throw new Error('no ONNX Runtime library; run scripts/fetch-onnxruntime.sh or set EDITOR_ONNXRUNTIME_PATH')
}

/** "Generate captions" in every UI language (the app follows the system's). */
function generateCaptionsLabels() {
  const dir = path.join(VIDEO_EDITOR_ROOT, 'desktop/packages/editor-ui/src/i18n/locales/partials')
  return fs
    .readdirSync(dir)
    .map(
      (lang) =>
        JSON.parse(fs.readFileSync(path.join(dir, lang, 'timeline.json'), 'utf8')).timeline?.contextMenu
          ?.generateCaptions,
    )
    .filter(Boolean)
}

/** The pinned files of the model, read from the engine's manifest: name, bytes and SHA-256. */
function manifestFiles() {
  const src = fs.readFileSync(path.join(VIDEO_EDITOR_ROOT, 'crates/editor-vision/src/manifest.rs'), 'utf8')
  const block = src.slice(src.indexOf(`id: "${MODEL_ID}"`), src.indexOf('peak_bytes', src.indexOf(`id: "${MODEL_ID}"`)))
  const files = [...block.matchAll(/name: "([^"]+)"[\s\S]*?sha256: "([0-9a-f]{64})"[\s\S]*?bytes: ([\d_]+)/g)].map(
    (m) => ({
      name: m[1],
      sha256: m[2],
      bytes: Number(m[3].replaceAll('_', '')),
    }),
  )
  if (files.length === 0) throw new Error(`no files for ${MODEL_ID} in the manifest`)
  return files
}

/** A 60 s clip: a title card over the first minute of the speech recording, encoded by the engine's exporter. */
function makeClip(cli, speech, dir) {
  const project = path.join(dir, 'clip-source.json')
  fs.writeFileSync(
    project,
    JSON.stringify({
      schemaVersion: '2.1',
      id: 'clip',
      name: 'clip',
      metadata: { width: W, height: H, fps: FPS },
      timeline: {
        tracks: [
          { id: 'v0', order: 0 },
          { id: 'a0', order: 1 },
        ],
        items: [
          {
            id: 'card',
            trackId: 'v0',
            from: 0,
            durationInFrames: CLIP_FRAMES,
            type: 'text',
            text: 'Speech',
            fontSize: 48,
            color: '#ffffff',
          },
          {
            id: 'voice',
            trackId: 'a0',
            from: 0,
            durationInFrames: CLIP_FRAMES,
            type: 'audio',
            mediaId: 'src',
            sourceStart: 0,
            sourceFps: FPS,
          },
        ],
      },
    }),
  )
  const clip = path.join(dir, 'clip0.mp4')
  try {
    execFileSync(
      cli,
      ['export', project, '--out', clip, '--media', `src=${speech}`, '--codec', 'h264', '--audio-codec', 'aac'],
      {
        env: runtimeEnv(process.env),
        stdio: 'ignore',
      },
    )
  } catch {
    // The error would quote the command line, the recording's path included.
    throw new Error('`editor export` could not cut the 60 s clip from the speech recording')
  }
  return clip
}

const track = (id, name, kind, order) => ({
  id,
  name,
  kind,
  height: 60,
  locked: false,
  visible: true,
  muted: false,
  solo: false,
  order,
})

function seedWorkspace(workspace, clip, probe) {
  const now = Date.now()
  fs.mkdirSync(path.join(workspace, 'media', 'clip0'), { recursive: true })
  fs.writeFileSync(
    path.join(workspace, 'media', 'clip0', 'metadata.json'),
    JSON.stringify({
      ...probe.library,
      id: 'clip0',
      storageType: 'path',
      filePath: clip,
      fileName: 'clip0.mp4',
      fileSize: fs.statSync(clip).size,
      mimeType: 'video/mp4',
      duration: CLIP_SECONDS,
      width: W,
      height: H,
      fps: FPS,
      frameRateIsConstant: true,
      audioCodec: probe.library?.audioCodec ?? 'aac',
      audioCodecSupported: true,
      createdAt: now,
      updatedAt: now,
    }),
  )
  fs.writeFileSync(
    path.join(workspace, 'index.json'),
    JSON.stringify({
      version: '1.0',
      updatedAt: now,
      projects: [{ id: PROJECT_ID, name: 'Live Transcript', updatedAt: now }],
    }),
  )
  const dir = path.join(workspace, 'projects', PROJECT_ID)
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(
    path.join(dir, 'media-links.json'),
    JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }] }),
  )
  const timing = {
    from: 0,
    durationInFrames: CLIP_FRAMES,
    mediaId: 'clip0',
    sourceStart: 0,
    sourceEnd: CLIP_FRAMES,
    sourceDuration: CLIP_FRAMES,
    sourceFps: FPS,
  }
  fs.writeFileSync(
    path.join(dir, 'project.json'),
    JSON.stringify({
      schemaVersion: '2.1',
      id: PROJECT_ID,
      name: 'Live Transcript',
      createdAt: now,
      updatedAt: now,
      duration: CLIP_SECONDS,
      metadata: { width: W, height: H, fps: FPS, backgroundColor: '#101820' },
      media: { clip0: clip },
      timeline: {
        tracks: [track('t-title', 'Title', 'video', 0), track('v1', 'V1', 'video', 1), track('a1', 'A1', 'audio', 2)],
        items: [
          {
            id: 'title',
            type: 'text',
            trackId: 't-title',
            from: 0,
            durationInFrames: CLIP_FRAMES,
            label: 'Title',
            text: 'Live transcript',
            color: '#ffffff',
            fontSize: 28,
            transform: { x: 0, y: -140, width: 500, height: 50, rotation: 0, opacity: 1 },
          },
          {
            id: 'cam',
            type: 'video',
            trackId: 'v1',
            label: 'Clip',
            linkedGroupId: 'g1',
            sourceWidth: W,
            sourceHeight: H,
            ...timing,
            transform: { x: 0, y: 0, width: W, height: H, rotation: 0, opacity: 1, aspectRatioLocked: true },
          },
          { id: 'snd', type: 'audio', trackId: 'a1', label: 'Clip', linkedGroupId: 'g1', ...timing },
        ],
        transitions: [],
        keyframes: [],
        compositions: [],
      },
    }),
  )
}

async function center(cdp, selector) {
  return waitFor(selector, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return null;
      el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && !el.disabled ? { x: r.left + Math.min(r.width / 2, 40), y: r.top + r.height / 2 } : null;
    })()`),
  )
}

async function clickOn(cdp, selector) {
  const at = await center(cdp, selector)
  await cdp.click(at.x, at.y)
  await sleep(300)
}

async function mouse(cdp, at, modifiers = 0, button = 'left') {
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: at.x, y: at.y, buttons: 0, modifiers })
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mousePressed',
    x: at.x,
    y: at.y,
    button,
    buttons: button === 'left' ? 1 : 2,
    clickCount: 1,
    modifiers,
  })
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mouseReleased',
    x: at.x,
    y: at.y,
    button,
    buttons: 0,
    clickCount: 1,
    modifiers,
  })
  await sleep(150)
}

/** Sets a React-controlled input through the native setter, as typing would. */
async function setInput(cdp, selector, value) {
  await cdp.evalValue(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    set.call(el, ${JSON.stringify(value)});
    el.dispatchEvent(new Event('input', { bubbles: true }));
  })()`)
  await sleep(300)
}

/** The first of `selectors` (name -> selector) present in the page, or null. */
function firstPresent(cdp, selectors) {
  return cdp.evalValue(`(() => {
    const all = ${JSON.stringify(selectors)};
    for (const [name, sel] of Object.entries(all)) if (document.querySelector(sel)) return name;
    return null;
  })()`)
}

async function sessionDoc(cdp) {
  const raw = await cdp.evalValue('window.editorHost.session.projectJson()')
  return typeof raw === 'string' ? JSON.parse(raw) : raw
}

const revision = (cdp) => cdp.evalValue('window.editorHost.session.revision()')

/** Waits for the session to move past `before`; an error toast (a refused cut) fails at once with its text. */
async function waitForRevisionAfter(cdp, before, label) {
  const outcome = await waitFor(
    label,
    async () => {
      if ((await revision(cdp)) > before) return { ok: true }
      const toast = await cdp.evalValue(
        `[...document.querySelectorAll('[data-sonner-toast][data-type="error"]')].map((t) => t.textContent.trim()).join(' | ')`,
      )
      return toast ? { ok: false, toast } : null
    },
    60000,
  )
  if (!outcome.ok) throw new Error(`${label} is refused: ${outcome.toast}`)
}

function modelDirListing(modelsRoot) {
  const dir = path.join(modelsRoot, MODEL_ID)
  return fs.existsSync(dir) ? fs.readdirSync(dir, { recursive: true }) : []
}

/** The transcript words of the first clip the panel shows, in order, with their element keys. */
function panelWords(cdp) {
  return cdp.evalValue(`(() => {
    const all = [...document.querySelectorAll('[data-testid="transcript-word"]')];
    const itemId = all[0]?.dataset.itemId;
    return all
      .filter((el) => el.dataset.itemId === itemId)
      .map((el) => ({ key: el.dataset.tokenKey, index: Number(el.dataset.tokenIndex), text: el.textContent.trim(),
        start: Number(el.dataset.start), end: Number(el.dataset.end) }))
      .sort((a, b) => a.index - b.index);
  })()`)
}

async function wordAt(cdp, key) {
  return center(cdp, `[data-testid="transcript-word"][data-token-key="${key}"]`)
}

/** Selects the words from `firstKey` to `lastKey` as a user does: press on the first, Shift+press on the last. */
async function selectWords(cdp, firstKey, lastKey) {
  await mouse(cdp, await wordAt(cdp, firstKey))
  await mouse(cdp, await wordAt(cdp, lastKey), SHIFT)
}

/**
 * The share of bright pixels in the bottom third of the preview at `frame`, where the captions sit (the card and
 * the title do not), counted at the capture's own resolution so thin glyph strokes are not averaged away. Read
 * from a full-page capture: a clipped capture returns the engine surface black on macOS.
 */
// Page-side: the share of the RGBA pixels in `data` brighter than luma 200 (the captions are drawn white).
const BRIGHT_SHARE = `(data) => {
  let bright = 0;
  for (let i = 0; i < data.length; i += 4) {
    if (0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2] > 200) bright++;
  }
  return bright / (data.length / 4);
}`

async function captionInkAt(cdp, frame, screenshot = null) {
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
  await sleep(300)
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  if (screenshot) fs.writeFileSync(path.join(cdp.outDir, screenshot), Buffer.from(shot.data, 'base64'))
  const ink = await cdp.evalValue(`(async () => {
    const host = document.querySelector('[data-engine-preview]');
    const target = host && (host.querySelector('canvas') || host);
    const r = target.getBoundingClientRect();
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const sx = bmp.width / window.innerWidth;
    const sy = bmp.height / window.innerHeight;
    const w = Math.round(r.width * sx);
    const h = Math.round(r.height * sy);
    const band = Math.floor(h / 3);
    const c = document.createElement('canvas');
    c.width = w;
    c.height = band;
    c.getContext('2d').drawImage(bmp, r.left * sx, r.top * sy + (h - band), w, band, 0, 0, w, band);
    const data = c.getContext('2d').getImageData(0, 0, w, band).data;
    bmp.close();
    return (${BRIGHT_SHARE})(data);
  })()`)
  return { delivered, ink: Number(ink.toFixed(5)) }
}

/** The caption ink in the bottom third of frame `frame` of the exported `file`, read with `editor frame` into `png`. */
async function exportInkAt(cdp, cli, file, frame, png) {
  execFileSync(cli, ['frame', file, '--at', String((frame + 0.5) / FPS), '--out', png], {
    env: runtimeEnv(process.env),
    stdio: 'ignore',
  })
  const ink = await cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(fs.readFileSync(png).toString('base64'))});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const band = Math.floor(bmp.height / 3);
    const c = document.createElement('canvas');
    c.width = bmp.width;
    c.height = band;
    c.getContext('2d').drawImage(bmp, 0, bmp.height - band, bmp.width, band, 0, 0, bmp.width, band);
    const data = c.getContext('2d').getImageData(0, 0, bmp.width, band).data;
    bmp.close();
    return (${BRIGHT_SHARE})(data);
  })()`)
  return Number(ink.toFixed(5))
}

async function playAcross(cdp, fromFrame, ms) {
  await cdp.evalValue(`(() => {
    window.__liveArrivals = [];
    window.__liveUnsub = window.editorHost.frames.subscribe((f) => {
      window.__liveArrivals.push([f.n, performance.now()]);
      try { f.open().close(); } catch {}
    });
    window.__m3Seek(${fromFrame});
  })()`)
  await sleep(600)
  await cdp.evalValue('document.activeElement?.blur(); window.__liveArrivals.length = 0')
  await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  await sleep(ms)
  const pausedAt = await cdp.evalValue('performance.now()')
  await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  await sleep(300)
  const all = await cdp.evalValue('(() => { window.__liveUnsub(); return window.__liveArrivals; })()')
  const arrivals = all.filter(([, t]) => t < pausedAt)
  const frames = arrivals.map(([n]) => n)
  const gaps = arrivals
    .slice(1)
    .map(([, t], i) => t - arrivals[i][1])
    .sort((a, b) => a - b)
  const span = arrivals.length > 1 ? arrivals[arrivals.length - 1][1] - arrivals[0][1] : 0
  return {
    delivered: arrivals.length,
    distinct: new Set(frames).size,
    firstFrame: frames[0] ?? null,
    lastFrame: frames[frames.length - 1] ?? null,
    backwards: frames.slice(1).filter((n, i) => n < frames[i]).length,
    spanMs: Math.round(span),
    maxGapMs: Number((gaps[gaps.length - 1] ?? 0).toFixed(1)),
    p95GapMs: Number((gaps[Math.floor(gaps.length * 0.95)] ?? 0).toFixed(1)),
  }
}

/** Track items sorted by start. */
const onTrack = (doc, trackId) =>
  doc.timeline.items.filter((it) => it.trackId === trackId).sort((a, b) => a.from - b.from)
const tiles = (items, total) =>
  items.every((it, i) => it.from === (i === 0 ? 0 : items[i - 1].from + items[i - 1].durationInFrames)) &&
  items.reduce((n, it) => n + it.durationInFrames, 0) === total
const edges = (items) => items.map((it) => it.from).join(',')

async function exportCut(cdp, clip, outPath, frames) {
  return cdp.evalValue(`(async () => {
    const projectJson = await window.editorHost.session.projectJson();
    const jobId = await window.editorHost.export.start({
      projectJson,
      mediaFiles: { clip0: ${JSON.stringify(clip)} },
      outPath: ${JSON.stringify(outPath)},
      codec: 'h264',
      audioCodec: 'aac',
      width: ${W},
      height: ${H},
      fromFrame: 0,
      toFrame: ${frames},
      overwrite: true,
    });
    for (let i = 0; i < 6000; i++) {
      const p = await window.editorHost.export.progress(jobId);
      if (p.status === 'done' || p.status === 'error' || p.status === 'cancelled') return { status: p.status, frames: p.summary?.frames ?? null, error: p.error ?? null };
      await new Promise((r) => setTimeout(r, 100));
    }
    throw new Error('export timed out');
  })()`)
}

async function saveCaptions(cdp, source, savedFile, keepAs, screenshot) {
  await clickOn(cdp, '[data-testid="captions-format-select"]')
  await clickOn(cdp, '[data-testid="captions-format-option-srt"]')
  await clickOn(cdp, `[data-testid="captions-source-select"]`)
  await clickOn(cdp, `[data-testid="captions-source-option-${source}"]`)
  // The transcript source asks the engine for its cues; give the count time to follow the choice.
  await sleep(800)
  const count = await waitFor('cue count', () =>
    cdp.evalValue(
      `(() => { const el = document.querySelector('[data-testid="captions-cue-count"]'); return el ? Number(el.dataset.count) : null; })()`,
    ),
  )
  const format = await cdp.evalValue(
    `document.querySelector('[data-testid="captions-format-select"]')?.textContent.trim()`,
  )
  if (screenshot) await cdp.capturePng(screenshot)
  if (fs.existsSync(savedFile)) fs.rmSync(savedFile)
  await clickOn(cdp, '[data-testid="captions-save"]')
  await waitFor(
    `${source} captions saved`,
    async () =>
      (await cdp.evalValue(`Boolean(document.querySelector('[data-testid="captions-saved-path"]'))`)) &&
      fs.existsSync(savedFile),
  )
  fs.copyFileSync(savedFile, keepAs)
  return { source, cues: count, format }
}

async function main() {
  const { outDir, speechEnv, scratchEnv } = parseArgs(process.argv.slice(2))
  const speech = process.env[speechEnv]
  if (!speech || !fs.existsSync(speech)) throw new Error(`${speechEnv} does not name a readable file`)
  const tmpRoot = fs.realpathSync(os.tmpdir())
  const scratchEnvOk = Object.fromEntries(
    scratchEnv.map((name) => {
      const value = process.env[name]
      return [name, Boolean(value) && fs.existsSync(value) && fs.realpathSync(value).startsWith(tmpRoot)]
    }),
  )
  assertBuiltArtifacts()
  const cli = findEditorCli()
  if (!cli) throw new Error('no editor CLI build; run `cargo build -p editor-cli` first')
  const runtime = onnxRuntimeLibrary()
  const pinned = manifestFiles()
  fs.mkdirSync(outDir, { recursive: true })
  const scratch = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-transcript-')))
  try {
    const dirs = Object.fromEntries(['user-data', 'workspace', 'cache'].map((d) => [d, path.join(scratch, d)]))
    for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true })
    const clip = makeClip(cli, speech, scratch)
    const probe = JSON.parse(execFileSync(cli, ['probe', clip], { env: runtimeEnv(process.env), encoding: 'utf8' }))
    seedWorkspace(dirs.workspace, clip, probe)
    const modelsRoot = path.join(dirs['user-data'], 'models')
    const savedSrt = path.join(scratch, 'captions.srt')
    process.env.EDITOR_SAVE_DIALOG_PATH = savedSrt
    const cutMp4 = path.join(scratch, 'cut.mp4')

    async function steps(cdp, liveLogPath, r) {
      await openProjectFromDashboard(cdp, PROJECT_ID)
      await waitForEditorReady(cdp, liveLogPath, 1)

      // 1. Transcribe from the Transcript panel; the model is downloaded only after Download.
      r.beforeDownload = {
        modelFiles: modelDirListing(modelsRoot).length,
        engineSaysInstalled: await cdp.evalValue(
          `window.editorHost.ai.models().then((ms) => ms.find((m) => m.id === '${MODEL_ID}')?.installed ?? null)`,
        ),
      }
      await clickOn(cdp, '[data-timeline-item][data-item-id="cam"]')
      await clickOn(cdp, '[data-testid="sidebar-tab-transcript"]')
      await clickOn(cdp, '[data-testid="transcript-transcribe"]')
      await clickOn(cdp, '[data-testid="transcribe-start"]')
      const outcomes = {
        download: '[data-testid="transcription-download-prompt"]',
        overBudget: '[data-testid="transcription-over-budget-prompt"]',
        error: '[data-testid="transcribe-error"]',
        words: '[data-testid="transcript-word"]',
      }
      r.firstPrompt = await waitFor('a prompt, an error or words', () => firstPresent(cdp, outcomes), 60000)
      if (r.firstPrompt === 'download') {
        await sleep(400)
        await cdp.capturePng('ui-model-download-prompt.png')
        r.atPrompt = { modelFiles: modelDirListing(modelsRoot).length }
        const t0 = Date.now()
        await clickOn(cdp, '[data-testid="transcription-download-confirm"]')
        r.sawDownloadProgress = Boolean(
          await waitFor(
            'download progress',
            () =>
              firstPresent(cdp, { progress: '[data-testid="transcription-download-progress"]', words: outcomes.words }),
            30000,
          ).catch(() => null),
        )
        const next = await waitFor(
          'words after the download',
          () =>
            firstPresent(cdp, {
              overBudget: outcomes.overBudget,
              error: '[data-testid="transcription-download-error"]',
              words: outcomes.words,
            }),
          15 * 60000,
          500,
        )
        r.downloadSeconds = Number(((Date.now() - t0) / 1000).toFixed(1))
        if (next === 'overBudget') {
          r.overBudgetPrompt = true
          await cdp.capturePng('ui-over-budget-prompt.png')
          await clickOn(cdp, '[data-testid="transcription-over-budget-confirm"]')
          await waitFor('words', () => firstPresent(cdp, { words: outcomes.words }), 120000)
        } else if (next === 'error') {
          r.downloadError = await cdp.evalValue(
            `document.querySelector('[data-testid="transcription-download-error"]').textContent`,
          )
          return r
        }
      } else if (r.firstPrompt !== 'words') {
        return r
      }
      r.model = {
        files: pinned.map((f) => {
          const file = path.join(modelsRoot, MODEL_ID, f.name)
          if (!fs.existsSync(file)) return { name: f.name, present: false }
          const bytes = fs.readFileSync(file)
          return {
            name: f.name,
            present: true,
            bytesMatch: bytes.length === f.bytes,
            sha256Match: crypto.createHash('sha256').update(bytes).digest('hex') === f.sha256,
          }
        }),
        engineSaysInstalled: await cdp.evalValue(
          `window.editorHost.ai.models().then((ms) => ms.find((m) => m.id === '${MODEL_ID}')?.installed ?? null)`,
        ),
      }
      // The whole project from here on: the cuts give the clip new pieces, which a selection would leave out.
      await clickOn(cdp, '[data-testid="transcript-scope-project"]')
      await waitFor('words in the project scope', () => firstPresent(cdp, { words: outcomes.words }))
      await sleep(500)
      r.words = await panelWords(cdp)
      await cdp.capturePng('ui-transcript-panel.png')

      // 2. Captions on the timeline, from the clip's context menu.
      const camAt = await center(cdp, '[data-timeline-item][data-item-id="cam"]')
      await mouse(cdp, camAt, 0, 'right')
      const menuItem = await waitFor('Generate captions', () =>
        cdp.evalValue(`(() => {
            const labels = ${JSON.stringify(generateCaptionsLabels())};
            const el = [...document.querySelectorAll('[role="menuitem"]')].find((m) => labels.includes(m.textContent.trim()));
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
          })()`),
      )
      await cdp.click(menuItem.x, menuItem.y)
      const captioned = await waitFor('captions in the session', async () =>
        (await sessionDoc(cdp)).timeline.items.some((it) => it.type === 'subtitle'),
      ).catch(() => false)
      if (!captioned) {
        const session = (await sessionDoc(cdp)).timeline.items.map((it) => `${it.id}:${it.type}`)
        const timeline = await cdp.evalValue(
          `[...document.querySelectorAll('[data-timeline-item]')].map((el) => el.dataset.itemId)`,
        )
        throw new Error(`no captions in the session: ${JSON.stringify({ session, timeline })}`)
      }
      r.captionsBeforeCut = (await sessionDoc(cdp)).timeline.items.filter((it) => it.type === 'subtitle').length

      // 3. Two sentences deleted from the text, then the pauses.
      const long = longSentences(r.words)
      if (long.length < 3) {
        r.tooFewSentences = long.length
        return r
      }
      r.picked = [long[0], long[2]]
      r.kept = long.filter((s) => !r.picked.includes(s))
      await waitFor('the words after the captions', () => firstPresent(cdp, { words: outcomes.words }))
      for (const [a, b] of r.picked) {
        await selectWords(cdp, r.words[a].key, r.words[b].key)
        await clickOn(cdp, '[data-testid="transcript-mark-delete"]')
      }
      await sleep(300)
      await cdp.capturePng('ui-text-delete.png')
      let before = await revision(cdp)
      await clickOn(cdp, '[data-testid="transcript-delete-marked"]')
      await waitForRevisionAfter(cdp, before, 'the sentence cut')
      await waitFor('the cut reaches V1', async () => onTrack(await sessionDoc(cdp), 'v1').length >= 2, 30000)
      r.afterSentences = { v1Pieces: onTrack(await sessionDoc(cdp), 'v1').length }

      await setInput(cdp, '[data-testid="transcript-pause-threshold"]', PAUSE_SECONDS)
      r.pausePreview = await waitFor('pause preview', () =>
        cdp.evalValue(`(() => {
            const el = document.querySelector('[data-testid="transcript-pause-preview"]');
            const apply = document.querySelector('[data-testid="transcript-pause-apply"]');
            return el && el.dataset.status === 'ready'
              ? { count: Number(el.dataset.count), seconds: Number(el.dataset.seconds), applyDisabled: Boolean(apply?.disabled), text: el.textContent.trim() }
              : null;
          })()`),
      )
      if (r.pausePreview.count > 0 && r.pausePreview.applyDisabled) {
        throw new Error(`the pause cut is refused: ${r.pausePreview.text}`)
      }
      before = await revision(cdp)
      if (r.pausePreview.count > 0) {
        await clickOn(cdp, '[data-testid="transcript-pause-apply"]')
        await waitForRevisionAfter(cdp, before, 'the pause cut')
        await sleep(500)
      }

      const doc = await sessionDoc(cdp)
      const v1 = onTrack(doc, 'v1')
      const a1 = onTrack(doc, 'a1')
      const title = onTrack(doc, 't-title')
      const captions = doc.timeline.items.filter((it) => it.type === 'subtitle')
      r.keptFrames = v1.reduce((n, it) => n + it.durationInFrames, 0)
      r.timeline = {
        v1Pieces: v1.length,
        videoTiles: tiles(v1, r.keptFrames),
        audioMatchesVideo:
          a1.length === v1.length &&
          a1.every(
            (it, i) =>
              it.from === v1[i].from &&
              it.durationInFrames === v1[i].durationInFrames &&
              it.sourceStart === v1[i].sourceStart,
          ),
        titleFollowsTheCuts: tiles(title, r.keptFrames) && edges(title) === edges(v1),
        captionPieces: captions.length,
        captionsInside: captions.every((it) => it.from >= 0 && it.from + it.durationInFrames <= r.keptFrames),
      }

      // 4. The captions dialog writes both .srt files.
      await clickOn(cdp, '[data-testid="toolbar-export-menu"]')
      await clickOn(cdp, '[data-testid="captions-export-entry"]')
      await waitFor('captions dialog', () =>
        cdp.evalValue(`Boolean(document.querySelector('[data-testid="captions-dialog"][data-mode="export"]'))`),
      )
      r.srt = [
        await saveCaptions(
          cdp,
          'transcript',
          savedSrt,
          path.join(outDir, 'cut-from-transcript.srt'),
          'ui-caption-export-dialog.png',
        ),
        await saveCaptions(cdp, 'captions', savedSrt, path.join(outDir, 'cut-from-captions.srt'), null),
      ]
      await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
      await sleep(300)

      // 5. Playback: a caption at each sampled cue, and a run over the first cut.
      const cues = fs
        .readFileSync(path.join(outDir, 'cut-from-captions.srt'), 'utf8')
        .replace(/\r/g, '')
        .split(/\n\s*\n/)
        .map((b) => b.trim().split('\n'))
        .filter((l) => l.length >= 3)
        .map((l) =>
          l[1].split(' --> ').map((t) => {
            const [h, m, rest] = t.split(':')
            const [s, ms] = rest.split(',')
            return +h * 3600 + +m * 60 + +s + +ms / 1000
          }),
        )
      const step = Math.max(1, Math.floor(cues.length / 6))
      // Nothing selected, so no selection outline is drawn over the preview.
      await cdp.evalValue('window.__m3Select([])')
      r.captionProbes = []
      for (let i = 0; i < cues.length && r.captionProbes.length < 6; i += step) {
        const [start, end] = cues[i]
        const frame = Math.round(((start + end) / 2) * FPS)
        const shot = await captionInkAt(cdp, frame, r.captionProbes.length === 0 ? 'playback-caption.png' : null)
        r.captionProbes.push({ frame, ...shot })
      }
      const gapCue = cues.findIndex((c, i) => i > 0 && c[0] - cues[i - 1][1] >= 0.2)
      const quietFrame =
        cues.length && cues[0][0] >= 0.2
          ? Math.floor((cues[0][0] / 2) * FPS)
          : gapCue > 0
            ? Math.round(((cues[gapCue - 1][1] + cues[gapCue][0]) / 2) * FPS)
            : null
      if (quietFrame !== null) {
        r.quietProbe = { frame: quietFrame, ...(await captionInkAt(cdp, quietFrame)) }
      }
      const firstCut = v1[1]?.from ?? 0
      r.playback = await playAcross(cdp, Math.max(0, firstCut - FPS), 2500)
      r.playback.overCut = firstCut

      // 6. The engine exports the cut.
      r.export = await exportCut(cdp, clip, cutMp4, r.keptFrames)

      // 7. The exported frames show the captions at the cues the preview was probed at.
      if (r.export?.status === 'done') {
        r.exportCaptionProbes = []
        for (const [i, { frame }] of r.captionProbes.entries()) {
          const png = i === 0 ? path.join(outDir, 'export-caption.png') : path.join(scratch, `export-${frame}.png`)
          r.exportCaptionProbes.push({ frame, ink: await exportInkAt(cdp, cli, cutMp4, frame, png) })
        }
        if (r.quietProbe) {
          const { frame } = r.quietProbe
          r.exportQuietProbe = { frame, ink: await exportInkAt(cdp, cli, cutMp4, frame, path.join(scratch, 'quiet.png')) }
        }
      }
    }

    const session = await withElectronSession({
      userDataDir: dirs['user-data'],
      workspaceDir: dirs.workspace,
      cacheDir: dirs.cache,
      outDir,
      run: async (cdp, liveLogPath) => {
        const r = {}
        try {
          await steps(cdp, liveLogPath, r)
        } catch (err) {
          // A failed step still returns what the host reported, with a picture of where it stopped.
          r.failure = err instanceof Error ? err.message : String(err)
          await cdp.capturePng('failure.png').catch(() => {})
        }
        return r
      },
    })

    const r = session.result
    const judged = {}
    if (r.export?.status === 'done') {
      const env = runtimeEnv(process.env)
      const heardFile = path.join(scratch, 'cut-transcript.json')
      execFileSync(
        cli,
        ['transcribe', cutMp4, '--models', modelsRoot, '--runtime', runtime, '--language', 'en', '--out', heardFile],
        { env, stdio: 'ignore' },
      )
      const heard = JSON.parse(fs.readFileSync(heardFile, 'utf8')).segments.flatMap((s) => s.words)
      const cutProbe = JSON.parse(execFileSync(cli, ['probe', cutMp4], { env, encoding: 'utf8' }))
      const exportSeconds = Number(cutProbe.duration ?? cutProbe.durationSeconds ?? cutProbe.format?.duration ?? NaN)
      for (const source of ['transcript', 'captions']) {
        judged[source] = judgeTranscriptCut({
          words: r.words,
          deleted: r.picked,
          kept: r.kept,
          heard,
          srt: fs.readFileSync(path.join(outDir, `cut-from-${source}.srt`), 'utf8'),
          keptSeconds: r.keptFrames / FPS,
          exportSeconds,
        })
      }
    }

    const ink = r.captionProbes ?? []
    const shown = ink.filter((p) => p.delivered && p.ink > Math.max(0.001, 4 * (r.quietProbe?.ink ?? 0)))
    const exportInk = r.exportCaptionProbes ?? []
    const exportShown = exportInk.filter((p) => p.ink > Math.max(0.001, 4 * (r.exportQuietProbe?.ink ?? 0)))
    const checks = {
      cleanHost:
        !session.leaked &&
        session.windowErrorsCount === 0 &&
        session.consoleErrors.length === 0 &&
        session.exceptions.length === 0 &&
        session.exitCode === 0,
      scratchEnvironment: Object.values(scratchEnvOk).every(Boolean),
      nothingDownloadedBeforeTheClick:
        r.beforeDownload?.modelFiles === 0 &&
        r.beforeDownload?.engineSaysInstalled === false &&
        r.firstPrompt === 'download' &&
        r.atPrompt?.modelFiles === 0,
      modelMatchesThePinnedFiles: Boolean(
        r.model?.files.every((f) => f.present && f.bytesMatch && f.sha256Match) &&
        r.model?.engineSaysInstalled === true,
      ),
      transcriptInThePanel: (r.words?.length ?? 0) > 50,
      captionsGenerated: (r.captionsBeforeCut ?? 0) > 0,
      sentencesAndPausesCut: (r.timeline?.v1Pieces ?? 0) >= 3 && r.keptFrames < CLIP_FRAMES,
      videoAndAudioStayInSync: Boolean(r.timeline?.videoTiles && r.timeline?.audioMatchesVideo),
      syncLockedTitleFollowsTheCuts: Boolean(r.timeline?.titleFollowsTheCuts),
      captionsCutWithTheClip: Boolean(r.timeline?.captionsInside && r.timeline.captionPieces > 0),
      srtWritten: (r.srt ?? []).length === 2 && r.srt.every((s) => s.cues > 0 && s.format?.includes('.srt')),
      captionsShownInPlayback: ink.length > 0 && shown.length >= Math.ceil(ink.length * 0.8),
      playbackOverACut: Boolean(
        r.playback &&
        r.playback.backwards === 0 &&
        r.playback.distinct >= 0.8 * (r.playback.spanMs / 1000) * FPS &&
        r.playback.maxGapMs <= 3 * (1000 / FPS) &&
        r.playback.spanMs >= 2000,
      ),
      exportDone: r.export?.status === 'done',
      exportJudgedFromTranscriptSrt: judged.transcript?.pass === true,
      exportJudgedFromTimelineCaptionsSrt: Boolean(
        judged.captions?.checks.captionsFoundInExport && judged.captions?.checks.captionsStartWhereHeard,
      ),
      captionsDrawnInExport: exportInk.length > 0 && exportShown.length >= Math.ceil(exportInk.length * 0.8),
    }
    const passed = Object.values(checks).every(Boolean)
    const summary = {
      timestamp: new Date().toISOString(),
      platform: process.platform,
      passed,
      failure: r.failure ?? null,
      checks,
      scratchEnv: scratchEnvOk,
      download: {
        firstPrompt: r.firstPrompt,
        sawProgress: r.sawDownloadProgress,
        seconds: r.downloadSeconds,
        overBudgetPrompt: r.overBudgetPrompt ?? false,
        error: r.downloadError ?? null,
        model: r.model,
      },
      words: r.words?.length ?? 0,
      deletedSentences: (r.picked ?? []).map(([a, b]) =>
        r.words
          .slice(a, b + 1)
          .map((w) => w.text)
          .join(' '),
      ),
      pausePreview: r.pausePreview,
      keptFrames: r.keptFrames,
      timeline: r.timeline,
      srt: r.srt,
      captionProbes: r.captionProbes,
      quietProbe: r.quietProbe ?? null,
      playback: r.playback,
      export: r.export,
      exportCaptionProbes: r.exportCaptionProbes ?? [],
      exportQuietProbe: r.exportQuietProbe ?? null,
      judged,
      host: {
        leaked: session.leaked,
        windowErrors: session.windowErrorsCount,
        consoleErrors: session.consoleErrors,
        exceptions: session.exceptions,
        exitCode: session.exitCode,
      },
    }
    const text = JSON.stringify(summary, null, 2).replaceAll(speech, '<speech>').replaceAll(scratch, '<scratch>')
    fs.writeFileSync(path.join(outDir, 'summary.json'), text)
    console.log(JSON.stringify({ passed, outDir, checks }, null, 2))
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err instanceof Error ? err.message : err)
  process.exit(1)
})
