import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { seedSimpleWorkspace } from './e2e-cdp-utils.mjs'
import {
  measurePreviewViewport,
  readLiveLogEvents,
  runtimeEnv,
  sleep,
  waitFor,
} from './e2e-smoke.mjs'

export { seedSimpleWorkspace }

export const SAMPLE_GRID = [
  [0.15, 0.15], [0.325, 0.15], [0.5, 0.15], [0.675, 0.15], [0.85, 0.15],
  [0.15, 0.325], [0.325, 0.325], [0.5, 0.325], [0.675, 0.325], [0.85, 0.325],
  [0.15, 0.5], [0.325, 0.5], [0.5, 0.5], [0.675, 0.5], [0.85, 0.5],
  [0.15, 0.675], [0.325, 0.675], [0.5, 0.675], [0.675, 0.675], [0.85, 0.675],
  [0.15, 0.85], [0.325, 0.85], [0.5, 0.85], [0.675, 0.85], [0.85, 0.85],
]

// A bt709 output tag alone leaves lavfi's default YUV conversion in the samples.
// Generate RGB first so the numeric oracle and the file use the same matrix.
export function bt709Source(filter) {
  return `${filter},format=rgb24,scale=out_color_matrix=bt709,format=yuv420p`
}

export function generateQuadrantsClip(scratchDir, { durationSec = 5, fileName = 'quadrants.mp4' } = {}) {
  const ffmpeg = findFfmpeg()
  if (!ffmpeg) {
    throw new Error('Missing ffmpeg binary required to synthesize deterministic quadrants video')
  }
  const quadPath = path.join(scratchDir, fileName)
  execFileSync(
    ffmpeg,
    [
      '-y',
      '-f', 'lavfi', '-i', bt709Source(`color=c=0xe62020:s=320x180:r=30:d=${durationSec}`),
      '-f', 'lavfi', '-i', bt709Source(`color=c=0x20c820:s=320x180:r=30:d=${durationSec}`),
      '-f', 'lavfi', '-i', bt709Source(`color=c=0x2040e6:s=320x180:r=30:d=${durationSec}`),
      '-f', 'lavfi', '-i', bt709Source(`color=c=0xe6d020:s=320x180:r=30:d=${durationSec}`),
      '-filter_complex', '[0:v][1:v]hstack=inputs=2[top];[2:v][3:v]hstack=inputs=2[bot];[top][bot]vstack=inputs=2[v]',
      '-map', '[v]',
      '-c:v', 'libx264',
      '-crf', '10',
      '-pix_fmt', 'yuv420p',
      '-colorspace', 'bt709',
      '-color_primaries', 'bt709',
      '-color_trc', 'bt709',
      quadPath,
    ],
    { stdio: 'pipe' },
  )
  return quadPath
}

export async function assertLiveAndDirectRegions(cdp, expectations, label) {
  await waitFor(`${label}: preview viewport painted`, async () => {
    const vp = await measurePreviewViewport(cdp)
    return vp && vp.width >= 32 && vp.height >= 32 && vp.nonBlackPct >= 20 ? vp : null
  }, 5000)
  await sleep(120)
  const directRes = await waitFor(`${label}: presented pixels`, async () => {
    const directBuf = await captureDirectPreviewPng(cdp)
    return assertColorExpectations(
      await samplePngRegions(cdp, directBuf, expectations),
      expectations,
      `${label} direct-webgpu`,
    )
  }, 5000)
  const { pngBuffer: liveBuf, rect } = await captureLiveViewportPng(cdp)
  const viewportExpectations = expectations.map((e) => {
    if (!e.rgb) return e
    const luma = 0.2126 * e.rgb[0] + 0.7152 * e.rgb[1] + 0.0722 * e.rgb[2]
    return {
      name: e.name,
      u: e.u,
      v: e.v,
      radius: e.radius,
      minLuma: Math.max(0, Number((luma - 0.12).toFixed(4))),
      maxLuma: Math.min(1, Number((luma + 0.12).toFixed(4))),
    }
  })
  const liveRes = assertColorExpectations(
    await samplePngRegions(cdp, liveBuf, viewportExpectations),
    viewportExpectations,
    `${label} live-viewport`,
  )
  return { direct: directRes.regions, live: liveRes.regions, rect }
}

export function finalizeCleanHostReport({ outDir, userDataDir, session }) {
  const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')
  const events = readLiveLogEvents(liveLogPath)
  const commandErrors = events.filter((e) => e.ev === 'command.error')
  const producerFails = events.filter((e) => e.ev === 'producer_fail')
  const cleanHost =
    session.exitCode === 0 &&
    !session.leaked &&
    session.windowErrorsCount === 0 &&
    session.exceptions.length === 0 &&
    commandErrors.length === 0 &&
    producerFails.length === 0
  const summary = {
    passed: Boolean(cleanHost),
    cleanHost,
    commandErrorCount: commandErrors.length,
    producerFailCount: producerFails.length,
    leaked: session.leaked,
    exitCode: session.exitCode,
    ...session.result,
  }
  fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2))
  console.log(JSON.stringify(summary, null, 2))
  if (!summary.passed) {
    if (commandErrors.length > 0) console.error('commandErrors:', commandErrors)
    if (producerFails.length > 0) console.error('producerFails:', producerFails)
    process.exitCode = 1
  }
  return summary
}

export function dumpLiveLogOnError(scratchDir, outDir, tailBytes = 4000) {
  const liveLogPath = path.join(scratchDir, 'user-data', 'logs', 'live.jsonl')
  if (fs.existsSync(liveLogPath)) {
    fs.copyFileSync(liveLogPath, path.join(outDir, 'live.jsonl'))
    console.error('--- live.jsonl tail ---\n' + fs.readFileSync(liveLogPath, 'utf8').slice(-tailBytes))
  }
}

export function findFfmpeg() {
  const rel =
    process.platform === 'win32'
      ? 'vendor/ffmpeg/windows-x86_64/bin/ffmpeg.exe'
      : process.platform === 'darwin'
        ? 'vendor/ffmpeg/macos-arm64/bin/ffmpeg'
        : 'vendor/ffmpeg/linux-x86_64/bin/ffmpeg'
  const candidates = [
    path.resolve(import.meta.dirname, '../..', rel),
    path.resolve(import.meta.dirname, '../../..', rel),
    'ffmpeg',
  ]
  for (const c of candidates) {
    if (c === 'ffmpeg' || fs.existsSync(c)) return c
  }
  return null
}

export async function getWorkspaceTabState(cdp) {
  return cdp.evalValue(`(() => {
    const selectedTab = document.querySelector('[role="tab"][aria-selected="true"]');
    const tabTestId = selectedTab?.getAttribute('data-testid') ?? null;
    const inMotion = Boolean(
      document.querySelector('[data-testid="motion-in-main-badge"]') ||
      document.querySelector('[data-testid="motion-preview-empty"]') ||
      document.querySelector('[data-testid^="motion-layer-name-cell-"]')
    );
    const inAudio = Boolean(document.querySelector('[data-testid="audio-workspace-mixer-dock"]'));
    const inEditTimeline = Boolean(document.querySelector('[data-item-id]'));
    return { tabTestId, inMotion, inAudio, inEditTimeline };
  })()`)
}

export async function assertWorkspaceTab(cdp, expectedId, stepLabel) {
  const expectedTestId = `workspace-tab-${expectedId}`
  return waitFor(
    `${stepLabel}: tab=${expectedTestId}`,
    async () => {
      const s = await getWorkspaceTabState(cdp)
      if (s.tabTestId !== expectedTestId) return null
      if (expectedId === 'motion' && !s.inMotion) return null
      if (expectedId === 'audio' && !s.inAudio) return null
      if (expectedId === 'edit' && !s.inEditTimeline) return null
      return s
    },
    8000,
  )
}

// The pivot intercepts clicks at the centre. Hit-test a point on the actual
// translate surface, keeping scale and rotation measurements centred.
export async function gizmoMovePoint(cdp, label) {
  return waitFor(label, () => cdp.evalValue(`(() => {
    const el = document.querySelector('[data-gizmo="border"]')
    if (!el) return null
    const r = el.getBoundingClientRect()
    const y = r.top + r.height / 2
    for (const fraction of [0.62, 0.38, 0.7, 0.3]) {
      const x = r.left + fraction * r.width
      if (document.elementFromPoint(x, y) === el) return { x, y }
    }
    return null
  })()`))
}

export async function clickTimelineItem(cdp, itemId, doubleClick = false) {
  const readRect = (scroll) => cdp.evalValue(`(() => {
    const el = document.querySelector('[data-timeline-item][data-item-id="${itemId}"]')
    if (!el) return null
    const hitPoint = () => {
      const r = el.getBoundingClientRect()
      if (r.width <= 4 || r.height <= 4) return null
      const left = Math.max(0, r.left)
      const right = Math.min(window.innerWidth, r.right)
      const top = Math.max(0, r.top)
      const bottom = Math.min(window.innerHeight, r.bottom)
      if (right - left <= 4 || bottom - top <= 4) return null
      const y = top + (bottom - top) / 2
      for (const f of [0.5, 0.35, 0.65, 0.2, 0.8]) {
        const x = left + (right - left) * f
        if (el.contains(document.elementFromPoint(x, y))) return { ...r.toJSON(), x, y }
      }
      return null
    }
    if (${scroll}) {
      el.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
      const near = hitPoint()
      if (near) return near
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' })
    }
    return hitPoint()
  })()`)
  // A workspace switch restores the track divider after the first DOM layout.
  // Wait for layout + paint to settle via rAF (never a clipped screenshot, which
  // evicts Chromium GPU-accelerated 2D canvas tiles outside the clip rect).
  const rect = await waitFor(`settled timeline item ${itemId}`, async () => {
    const first = await readRect(true)
    if (!first) return null
    await cdp.evalValue(`new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))`)
    await sleep(80)
    const settled = await readRect(false)
    return settled && settled.x === first.x && settled.y === first.y ? settled : null
  })
  await cdp.click(rect.x, rect.y, 1)
  if (doubleClick) {
    await sleep(50)
    await cdp.click(rect.x, rect.y, 2)
  }
  await sleep(140)
  return rect
}

export async function clickTestId(cdp, testId) {
  const rect = await waitFor(`[data-testid="${testId}"]`, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector('[data-testid="${testId}"]');
      if (!el) return null;
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
    })()`),
  )
  await cdp.click(rect.x, rect.y, 1)
}

export async function clickButtonByText(cdp, pattern, label) {
  const rect = await waitFor(`button ${label}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(pattern)}, 'i');
      const btn = Array.from(document.querySelectorAll('button')).find((b) => {
        if (b.disabled) return false;
        const txt = (b.textContent || '').trim();
        if (!re.test(txt)) return false;
        const r = b.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      });
      if (!btn) return null;
      btn.scrollIntoView({ block: 'center', inline: 'center' });
      const r = btn.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    })()`),
  )
  await cdp.click(rect.x, rect.y, 1)
}

export async function captureDirectPreviewPng(cdp, outPngPath = null) {
  const dataUrl = await waitFor('direct preview PNG capture', async () => {
    const res = await cdp.evalValue(`window.__DEBUG__?.capturePreviewPng ? window.__DEBUG__.capturePreviewPng() : null`)
    return typeof res === 'string' && res.startsWith('data:image/png;base64,') ? res : null
  })
  const buf = Buffer.from(dataUrl.slice('data:image/png;base64,'.length), 'base64')
  if (outPngPath) fs.writeFileSync(outPngPath, buf)
  return buf
}

export async function captureLiveViewportPng(cdp, outPngPath = null) {
  // Dock layouts can resize while CDP is capturing the window. Only crop a
  // screenshot measured in the same viewport and canvas on both sides.
  const measure = () => cdp.evalValue(`(() => {
      const host = document.querySelector('[data-engine-preview]');
      const target = host?.querySelector('canvas');
      if (!target) return null;
      const r = target.getBoundingClientRect();
      return r.width >= 32 && r.height >= 32
        ? { x: Math.max(0, r.left), y: Math.max(0, r.top), width: r.width, height: r.height,
            winW: innerWidth, winH: innerHeight, dpr: devicePixelRatio,
            pixelsW: target.width, pixelsH: target.height }
        : null;
    })()`)
  const { rect, shot } = await waitFor('stable preview canvas during capture', async () => {
    const rect = await measure()
    if (!rect) return null
    const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
    return JSON.stringify(rect) === JSON.stringify(await measure()) ? { rect, shot } : null
  })
  const croppedB64 = await cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }), { colorSpaceConversion: 'none' });
    const scaleX = bmp.width / ${rect.winW};
    const scaleY = bmp.height / ${rect.winH};
    const sx = ${rect.x} * scaleX;
    const sy = ${rect.y} * scaleY;
    const sw = ${rect.width} * scaleX;
    const sh = ${rect.height} * scaleY;
    const w = Math.max(16, Math.round(sw));
    const h = Math.max(16, Math.round(sh));
    const c = new OffscreenCanvas(w, h);
    const ctx = c.getContext('2d');
    ctx.drawImage(bmp, sx, sy, sw, sh, 0, 0, w, h);
    bmp.close();
    const blob = await c.convertToBlob({ type: 'image/png' });
    const ab = await blob.arrayBuffer();
    const u8 = new Uint8Array(ab);
    let out = '';
    const chunk = 0x8000;
    for (let i = 0; i < u8.length; i += chunk) {
      out += String.fromCharCode(...u8.subarray(i, i + chunk));
    }
    return btoa(out);
  })()`)
  const pngBuffer = Buffer.from(croppedB64, 'base64')
  if (outPngPath) fs.writeFileSync(outPngPath, pngBuffer)
  return {
    pngBuffer,
    rect: {
      width: Number(rect.width.toFixed(1)),
      height: Number(rect.height.toFixed(1)),
      aspect: Number((rect.width / rect.height).toFixed(4)),
    },
  }
}

function toBase64Png(input) {
  if (Buffer.isBuffer(input)) return input.toString('base64')
  return fs.readFileSync(input).toString('base64')
}

export async function comparePngFullFrame(cdp, pngA, pngB, options = {}) {
  const b64A = toBase64Png(pngA)
  const b64B = toBase64Png(pngB)
  const borderInset = options.borderInset ?? 2
  const topInset = options.topInset ?? borderInset
  return cdp.evalValue(`(async () => {
    const decode = async (b64) => {
      const bin = atob(b64);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      return createImageBitmap(new Blob([bytes], { type: 'image/png' }), { colorSpaceConversion: 'none' });
    };
    const [bmpA, bmpB] = await Promise.all([
      decode(${JSON.stringify(b64A)}),
      decode(${JSON.stringify(b64B)}),
    ]);
    const wA = bmpA.width, hA = bmpA.height;
    const wB = bmpB.width, hB = bmpB.height;
    const aspectA = wA / Math.max(1, hA);
    const aspectB = wB / Math.max(1, hB);
    const aspectDiff = Math.abs(aspectA - aspectB);
    const w = wB, h = hB;
    const cA = new OffscreenCanvas(w, h);
    const ctxA = cA.getContext('2d');
    ctxA.drawImage(bmpA, 0, 0, w, h);
    const cB = new OffscreenCanvas(w, h);
    const ctxB = cB.getContext('2d');
    ctxB.drawImage(bmpB, 0, 0, w, h);
    bmpA.close();
    bmpB.close();
    const dA = ctxA.getImageData(0, 0, w, h).data;
    const dB = ctxB.getImageData(0, 0, w, h).data;
    const inset = Math.min(${borderInset}, Math.floor(Math.min(w, h) / 8));
    const yStart = Math.min(${topInset}, Math.floor(h / 3));
    const hist = new Uint32Array(256);
    const tileSize = 16;
    const innerW = Math.max(1, w - 2 * inset);
    const innerH = Math.max(1, h - inset - yStart);
    const tilesX = Math.ceil(innerW / tileSize);
    const tilesY = Math.ceil(innerH / tileSize);
    const tileSums = new Float64Array(tilesX * tilesY);
    const tileCounts = new Uint32Array(tilesX * tilesY);
    let sumAbs = 0;
    let sumSq = 0;
    let maxDiff = 0;
    let above5 = 0;
    let above10 = 0;
    let nonBlack = 0;
    let pixels = 0;
    for (let y = yStart; y < h - inset; y++) {
      const row = y * w;
      const ty = Math.floor((y - yStart) / tileSize);
      const tileRow = ty * tilesX;
      for (let x = inset; x < w - inset; x++) {
        const idx = (row + x) * 4;
        const rA = dA[idx] / 255, gA = dA[idx + 1] / 255, bA = dA[idx + 2] / 255;
        const rB = dB[idx] / 255, gB = dB[idx + 1] / 255, bB = dB[idx + 2] / 255;
        const luma = 0.2126 * rA + 0.7152 * gA + 0.0722 * bA;
        if (luma > 0.02) nonBlack += 1;
        const dr = Math.abs(rA - rB);
        const dg = Math.abs(gA - gB);
        const db = Math.abs(bA - bB);
        const pxDiff = (dr + dg + db) / 3;
        sumAbs += pxDiff;
        sumSq += (dr * dr + dg * dg + db * db) / 3;
        if (pxDiff > maxDiff) maxDiff = pxDiff;
        if (pxDiff > 0.05) above5 += 1;
        if (pxDiff > 0.10) above10 += 1;
        hist[Math.min(255, Math.round(pxDiff * 255))] += 1;
        const tIdx = tileRow + Math.floor((x - inset) / tileSize);
        tileSums[tIdx] += pxDiff;
        tileCounts[tIdx] += 1;
        pixels += 1;
      }
    }
    let maxTileMeanDiff = 0;
    let maxTileAt = [0, 0];
    for (let ty = 0; ty < tilesY; ty++) {
      for (let tx = 0; tx < tilesX; tx++) {
        const tIdx = ty * tilesX + tx;
        const cnt = tileCounts[tIdx];
        if (cnt >= 16) {
          const mean = tileSums[tIdx] / cnt;
          if (mean > maxTileMeanDiff) {
            maxTileMeanDiff = mean;
            maxTileAt = [tx, ty];
          }
        }
      }
    }
    let acc = 0;
    const target99 = Math.ceil(pixels * 0.99);
    let p99Bin = 0;
    for (let b = 0; b < 256; b++) {
      acc += hist[b];
      if (acc >= target99) {
        p99Bin = b;
        break;
      }
    }
    return {
      widthA: wA,
      heightA: hA,
      widthB: wB,
      heightB: hB,
      aspectDiff: Number(aspectDiff.toFixed(4)),
      pixels,
      meanAbsDiff: Number((sumAbs / Math.max(1, pixels)).toFixed(4)),
      rmse: Number(Math.sqrt(sumSq / Math.max(1, pixels)).toFixed(4)),
      p99Diff: Number((p99Bin / 255).toFixed(4)),
      maxDiff: Number(maxDiff.toFixed(4)),
      maxTileMeanDiff: Number(maxTileMeanDiff.toFixed(4)),
      maxTileAt,
      pctAbove5: Number(((above5 * 100) / Math.max(1, pixels)).toFixed(2)),
      pctAbove10: Number(((above10 * 100) / Math.max(1, pixels)).toFixed(2)),
      nonBlackPct: Number(((nonBlack * 100) / Math.max(1, pixels)).toFixed(2)),
    };
  })()`)
}

export const DIRECT_PARITY_LIMITS = {
  maxMean: 0.008,
  maxP99: 0.075,
  maxTileMean: 0.065,
  maxPct10: 0.8,
  maxAspect: 0.015,
}

export const LIVE_PARITY_LIMITS = {
  maxMean: 0.08,
  maxP99: 0.16,
  maxTileMean: 0.14,
  maxPct10: 6.0,
  maxAspect: 0.025,
}

export const EXPORT_PARITY_LIMITS = {
  maxMean: 0.025,
  maxP99: 0.11,
  maxTileMean: 0.09,
  maxPct10: 1.5,
  maxAspect: 0.015,
}

export function assertFullFrameParity(metrics, label, limits = DIRECT_PARITY_LIMITS) {
  const maxMean = limits.maxMean ?? DIRECT_PARITY_LIMITS.maxMean
  const maxP99 = limits.maxP99 ?? DIRECT_PARITY_LIMITS.maxP99
  const maxTileMean = limits.maxTileMean ?? DIRECT_PARITY_LIMITS.maxTileMean
  const maxPct10 = limits.maxPct10 ?? DIRECT_PARITY_LIMITS.maxPct10
  const maxAspect = limits.maxAspect ?? DIRECT_PARITY_LIMITS.maxAspect
  const errs = []
  if (metrics.aspectDiff > maxAspect) errs.push(`aspectDiff=${metrics.aspectDiff} > ${maxAspect}`)
  if (metrics.meanAbsDiff > maxMean) errs.push(`meanAbsDiff=${metrics.meanAbsDiff} > ${maxMean}`)
  if (metrics.p99Diff > maxP99) errs.push(`p99Diff=${metrics.p99Diff} > ${maxP99}`)
  if (typeof metrics.maxTileMeanDiff === 'number' && metrics.maxTileMeanDiff > maxTileMean) {
    errs.push(`maxTileMeanDiff=${metrics.maxTileMeanDiff} > ${maxTileMean} at tile ${JSON.stringify(metrics.maxTileAt)}`)
  }
  if (metrics.pctAbove10 > maxPct10) errs.push(`pctAbove10=${metrics.pctAbove10}% > ${maxPct10}%`)
  if (errs.length > 0) {
    throw new Error(`Full-frame parity failed [${label}]: ${errs.join(', ')} (${JSON.stringify(metrics)})`)
  }
  return metrics
}

export async function samplePngRegions(cdp, pngInput, regions) {
  const b64 = toBase64Png(pngInput)
  return cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(b64)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }), { colorSpaceConversion: 'none' });
    const w = bmp.width, h = bmp.height;
    const c = new OffscreenCanvas(w, h);
    const ctx = c.getContext('2d');
    ctx.drawImage(bmp, 0, 0);
    bmp.close();
    const data = ctx.getImageData(0, 0, w, h).data;
    const regs = ${JSON.stringify(regions)};
    const out = {};
    for (const reg of regs) {
      const cx = Math.min(w - 1, Math.max(0, Math.floor(reg.u * w)));
      const cy = Math.min(h - 1, Math.max(0, Math.floor(reg.v * h)));
      const rad = reg.radius ?? 2;
      let r = 0, g = 0, b = 0, n = 0;
      for (let dy = -rad; dy <= rad; dy++) {
        for (let dx = -rad; dx <= rad; dx++) {
          const px = Math.min(w - 1, Math.max(0, cx + dx));
          const py = Math.min(h - 1, Math.max(0, cy + dy));
          const idx = (py * w + px) * 4;
          r += data[idx] / 255;
          g += data[idx + 1] / 255;
          b += data[idx + 2] / 255;
          n += 1;
        }
      }
      const rgb = [
        Number((r / n).toFixed(4)),
        Number((g / n).toFixed(4)),
        Number((b / n).toFixed(4)),
      ];
      const luma = Number((0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).toFixed(4));
      out[reg.name] = { rgb, luma };
    }
    return { width: w, height: h, regions: out };
  })()`)
}

export function assertColorExpectations(sampled, expectations, label) {
  const failures = []
  for (const exp of expectations) {
    const got = sampled.regions?.[exp.name]
    if (!got) {
      failures.push(`${exp.name}: missing sample`)
      continue
    }
    const [r, g, b] = got.rgb
    if (exp.rgb) {
      const [er, eg, eb] = exp.rgb
      const tol = exp.tol ?? 0.045
      const maxCh = Math.max(Math.abs(r - er), Math.abs(g - eg), Math.abs(b - eb))
      if (maxCh > tol) {
        failures.push(
          `${exp.name}: rgb=[${r},${g},${b}] expected=[${er.toFixed(3)},${eg.toFixed(3)},${eb.toFixed(3)}] maxCh=${maxCh.toFixed(4)} > tol=${tol}`,
        )
      }
    }
    if (exp.grayscale) {
      const maxChroma = exp.maxChroma ?? 0.03
      const chroma = Math.max(Math.abs(r - g), Math.abs(g - b), Math.abs(r - b))
      if (chroma > maxChroma) {
        failures.push(`${exp.name}: not grayscale rgb=[${r},${g},${b}] chroma=${chroma.toFixed(4)} > ${maxChroma}`)
      }
    }
    if (typeof exp.minLuma === 'number' && got.luma < exp.minLuma) {
      failures.push(`${exp.name}: luma=${got.luma} < minLuma=${exp.minLuma}`)
    }
    if (typeof exp.maxLuma === 'number' && got.luma > exp.maxLuma) {
      failures.push(`${exp.name}: luma=${got.luma} > maxLuma=${exp.maxLuma}`)
    }
  }
  if (failures.length > 0) {
    throw new Error(`Visual oracle failed [${label}]:\n  - ${failures.join('\n  - ')}`)
  }
  return sampled
}

export async function samplePngAtGrid(cdp, pngPath, points = SAMPLE_GRID) {
  const b64 = toBase64Png(pngPath)
  return cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(b64)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }), { colorSpaceConversion: 'none' });
    const c = new OffscreenCanvas(bmp.width, bmp.height);
    const ctx = c.getContext('2d');
    ctx.drawImage(bmp, 0, 0);
    bmp.close();
    const img = ctx.getImageData(0, 0, c.width, c.height);
    const w = img.width;
    const h = img.height;
    const pts = ${JSON.stringify(points)};
    return pts.map(([u, v]) => {
      const cx = Math.min(w - 1, Math.max(0, Math.floor(u * w)));
      const cy = Math.min(h - 1, Math.max(0, Math.floor(v * h)));
      let r = 0, g = 0, b = 0, n = 0;
      for (let dy = -2; dy <= 2; dy++) {
        for (let dx = -2; dx <= 2; dx++) {
          const px = Math.min(w - 1, Math.max(0, cx + dx));
          const py = Math.min(h - 1, Math.max(0, cy + dy));
          const idx = (py * w + px) * 4;
          r += img.data[idx] / 255;
          g += img.data[idx + 1] / 255;
          b += img.data[idx + 2] / 255;
          n += 1;
        }
      }
      return [r / n, g / n, b / n];
    });
  })()`)
}

export async function sampleLivePreviewAtGrid(cdp, points = SAMPLE_GRID) {
  const { pngBuffer } = await captureLiveViewportPng(cdp)
  return samplePngAtGrid(cdp, pngBuffer, points)
}

export async function sampleDirectPreview(cdp, points = SAMPLE_GRID) {
  const res = await cdp.evalValue(
    `window.__m3Sample ? window.__m3Sample(${JSON.stringify(points)}) : null`,
  )
  return res?.values ?? null
}

export function compareSampleGrids(livePts, refPts) {
  let sumDiff = 0
  let maxPointDiff = 0
  let nonBlack = 0
  let finiteCount = 0
  for (let i = 0; i < livePts.length; i++) {
    const a = livePts[i]
    const b = refPts[i]
    if (a.every(Number.isFinite)) finiteCount += 1
    const luma = 0.2126 * a[0] + 0.7152 * a[1] + 0.0722 * a[2]
    if (luma > 0.02) nonBlack += 1
    const d = (Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]) + Math.abs(a[2] - b[2])) / 3
    sumDiff += d
    if (d > maxPointDiff) maxPointDiff = d
  }
  return {
    meanAbsDiff: Number((sumDiff / livePts.length).toFixed(4)),
    maxPointDiff: Number(maxPointDiff.toFixed(4)),
    nonBlackPoints: nonBlack,
    finitePoints: finiteCount,
  }
}

export function analyzeGridSamples(pts) {
  let nonBlack = 0
  let finite = 0
  let sumLuma = 0
  for (const p of pts) {
    if (Array.isArray(p) && p.length === 3 && p.every(Number.isFinite)) {
      finite += 1
      const luma = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
      sumLuma += luma
      if (luma > 0.02) nonBlack += 1
    }
  }
  return {
    finitePoints: finite,
    nonBlackPoints: nonBlack,
    meanLuma: Number((sumLuma / Math.max(1, pts.length)).toFixed(4)),
  }
}

export async function getLiveSessionProject(cdp) {
  return cdp.evalValue(`(async () => {
    const revision = await window.editorHost.session.revision();
    const doc = JSON.parse(await window.editorHost.session.projectJson());
    return { revision, doc };
  })()`)
}

export async function dispatchOrThrow(cdp, command) {
  const res = await cdp.evalValue(`(async () => {
    const out = await window.__m3Dispatch(${JSON.stringify(command)});
    if (!out) return { ok: false, op: ${JSON.stringify(command.op)} };
    return { ok: true, revision: out.revision ?? null };
  })()`)
  if (!res?.ok) {
    throw new Error(`Command ${command.op} returned null (${JSON.stringify(command)})`)
  }
  return res
}

export async function saveAndWaitRevision(cdp, projectSavePath, minRev, cmdMod) {
  // The initial fixture or a prior autosave can already have this revision.
  const before = fs.statSync(projectSavePath, { throwIfNoEntry: false, bigint: true })
  await cdp.keyChord({ key: 's', code: 'KeyS', keyCode: 83, modifiers: cmdMod })
  await waitFor(`project.json saved >= rev ${minRev}`, () => {
    try {
      const current = fs.statSync(projectSavePath, { bigint: true })
      if (before && current.ino === before.ino && current.mtimeNs === before.mtimeNs) return false
      const disk = JSON.parse(fs.readFileSync(projectSavePath, 'utf8'))
      return disk.revision >= minRev
    } catch {
      return false
    }
  })
}

export async function clickBackToProjects(cdp) {
  const backBtn = await waitFor('toolbar back-to-projects button', () =>
    cdp.evalValue(`(() => {
      const btn =
        document.querySelector('header button[data-tooltip-side="right"]') ||
        document.querySelector('button[aria-label*="Back"], button[aria-label*="projects"], button[aria-label*="progetti"]');
      if (!btn) return null;
      const r = btn.getBoundingClientRect();
      return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
    })()`),
  )
  await cdp.click(backBtn.x, backBtn.y, 1)
}

export async function readVisibleTimecodeFrame(cdp, fps = 30) {
  return cdp.evalValue(`(() => {
    const text = document.body.innerText || '';
    const m = text.match(/(\\d{2}):(\\d{2}):(\\d{2})(?::(\\d{2}))?\\s*\\/\\s*\\d{2}:\\d{2}:\\d{2}/);
    if (!m) return null;
    if (m[4] !== undefined) {
      return (Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3])) * ${fps} + Number(m[4]);
    }
    return (Number(m[1]) * 60 + Number(m[2])) * ${fps} + Number(m[3]);
  })()`)
}

export function renderOfflineFrame(editorCli, projectPath, frame, outPng, mediaArgs = []) {
  const args = ['render', projectPath, '--frame', String(frame), '--out', outPng]
  for (const m of mediaArgs) {
    args.push('--media', m)
  }
  execFileSync(editorCli, args, { env: runtimeEnv(process.env), stdio: 'pipe' })
}

export function renderCompositionOfflineFrame(
  editorCli,
  projectDoc,
  compositionId,
  frame,
  outPng,
  mediaArgs = [],
) {
  const comps = projectDoc?.timeline?.compositions ?? []
  const comp = comps.find((c) => c.id === compositionId)
  if (!comp) {
    throw new Error(`renderCompositionOfflineFrame: composition ${compositionId} not found`)
  }
  const hoisted = {
    schemaVersion: projectDoc.schemaVersion ?? '2.1',
    id: `${projectDoc.id}-comp-${compositionId}`,
    name: comp.name ?? compositionId,
    createdAt: projectDoc.createdAt ?? Date.now(),
    updatedAt: projectDoc.updatedAt ?? Date.now(),
    duration: comp.durationInFrames / Math.max(1, comp.fps ?? 30),
    metadata: {
      ...(projectDoc.metadata ?? {}),
      width: comp.width,
      height: comp.height,
      fps: comp.fps ?? projectDoc.metadata?.fps ?? 30,
      backgroundColor: comp.backgroundColor ?? projectDoc.metadata?.backgroundColor ?? '#000000',
    },
    media: projectDoc.media ?? {},
    timeline: {
      tracks: comp.tracks ?? [],
      items: comp.items ?? [],
      transitions: comp.transitions ?? [],
      keyframes: comp.keyframes ?? [],
      ...(comp.markers ? { markers: comp.markers } : {}),
      ...(comp.cameras ? { cameras: comp.cameras } : {}),
      ...(comp.lights ? { lights: comp.lights } : {}),
      ...(comp.compositionControls ? { compositionControls: comp.compositionControls } : {}),
      ...(comp.busAudioEq
        ? { busAudioEq: comp.busAudioEq }
        : projectDoc.timeline?.busAudioEq
          ? { busAudioEq: projectDoc.timeline.busAudioEq }
          : {}),
      compositions: comps.filter((c) => c.id !== compositionId),
    },
  }
  const tmpPath = path.join(os.tmpdir(), `editor-hoisted-${compositionId}-${Date.now()}-${process.pid}.json`)
  try {
    fs.writeFileSync(tmpPath, JSON.stringify(hoisted))
    renderOfflineFrame(editorCli, tmpPath, frame, outPng, mediaArgs)
  } finally {
    fs.rmSync(tmpPath, { force: true })
  }
}

export function exportAndExtractFrames({
  editorCli,
  projectSavePath,
  mediaArgs,
  fromFrame,
  toFrame,
  framesToExtract,
  outDir,
  tag = 'export',
}) {
  const ffmpeg = findFfmpeg()
  if (!ffmpeg) {
    throw new Error('Missing ffmpeg binary required for H.264 export frame extraction')
  }
  const mp4Path = path.join(outDir, `${tag}.mp4`)
  const args = [
    'export',
    projectSavePath,
    '--out',
    mp4Path,
    '--from',
    String(fromFrame),
    '--to',
    String(toFrame),
  ]
  for (const m of mediaArgs) {
    args.push('--media', m)
  }
  execFileSync(editorCli, args, { env: runtimeEnv(process.env), stdio: 'pipe' })
  if (!fs.existsSync(mp4Path)) {
    throw new Error(`Export did not produce ${mp4Path}`)
  }
  const framePngs = {}
  for (const frame of framesToExtract) {
    const relIndex = frame - fromFrame
    if (relIndex < 0) {
      throw new Error(`Requested frame ${frame} is before export --from ${fromFrame}`)
    }
    const pngPath = path.join(outDir, `${tag}-frame-${frame}.png`)
    execFileSync(
      ffmpeg,
      // Reconstruct the exported 4:2:0 left-sited chroma at full RGB resolution.
      // Keep matrix and range from the bitstream so wrong tags still fail.
      ['-y', '-i', mp4Path, '-vf', `select=eq(n\\,${relIndex}),scale=flags=bicubic+full_chroma_int+accurate_rnd:in_h_chr_pos=0:in_v_chr_pos=128,format=rgb24`, '-vframes', '1', pngPath],
      { stdio: 'pipe' },
    )
    if (!fs.existsSync(pngPath)) {
      throw new Error(`ffmpeg failed to extract frame ${frame} (idx ${relIndex}) from ${mp4Path}`)
    }
    framePngs[frame] = pngPath
  }
  return { mp4Path, framePngs }
}

const COHERENCE_UI_ONLY_KEYS = new Set([
  'updatedAt',
  'createdAt',
  'currentFrame',
  'scrollPosition',
  'zoomLevel',
  'separatedVectorProperties',
])

const COHERENCE_ONE_SIDED_UI_KEYS = new Set(['sourceEnd', 'locked', 'syncLock'])

function canonicalizeForCoherence(value, parentKey = null) {
  if (Array.isArray(value)) {
    return value.map((entry) => canonicalizeForCoherence(entry, parentKey))
  }
  if (value && typeof value === 'object') {
    const isKeyframePoint = parentKey === 'keyframes' && typeof value.frame === 'number' && 'value' in value
    const isTransition = parentKey === 'transitions' && typeof value.presentation === 'string'
    const isItem = parentKey === 'items' && typeof value.id === 'string' && typeof value.type === 'string'
    const out = {}
    for (const k of Object.keys(value).sort()) {
      if (COHERENCE_UI_ONLY_KEYS.has(k)) continue
      if (isKeyframePoint && k === 'id') continue
      if (isTransition && k === 'alignment' && value[k] === 0.5) continue
      if (isItem && k === 'label' && value[k] === value.id) continue
      const v = value[k]
      if (v !== undefined) out[k] = canonicalizeForCoherence(v, k)
    }
    return out
  }
  return value
}

export function cleanupScratchDir(dir) {
  try {
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 6, retryDelay: 120 })
  } catch {
    // Best-effort temp cleanup; never mask the real test error.
  }
}

function collectDeepDiffs(a, b, prefix, out, limit = 8) {
  if (out.length >= limit) return
  if (Object.is(a, b)) return
  if (typeof a === 'number' && typeof b === 'number' && Math.abs(a - b) <= 1e-6) return
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) {
      out.push(`${prefix}: length live=${a.length} disk=${b.length}`)
      return
    }
    for (let i = 0; i < a.length; i++) {
      collectDeepDiffs(a[i], b[i], `${prefix}[${i}]`, out, limit)
    }
    return
  }
  if (a && b && typeof a === 'object' && typeof b === 'object' && !Array.isArray(a) && !Array.isArray(b)) {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)])
    for (const k of [...keys].sort()) {
      if (COHERENCE_ONE_SIDED_UI_KEYS.has(k) && (a[k] === undefined || b[k] === undefined)) {
        continue
      }
      collectDeepDiffs(a[k], b[k], `${prefix}.${k}`, out, limit)
    }
    return
  }
  out.push(`${prefix}: live=${JSON.stringify(a)} disk=${JSON.stringify(b)}`)
}

export async function verifyProjectCoherence(cdp, projectSavePath = null, expected = {}) {
  const { revision, doc } = await getLiveSessionProject(cdp)
  const errors = []

  if (projectSavePath) {
    if (!fs.existsSync(projectSavePath)) {
      errors.push(`missing saved project.json at ${projectSavePath}`)
    } else {
      const disk = JSON.parse(fs.readFileSync(projectSavePath, 'utf8'))
      if (disk.revision !== revision) {
        errors.push(`revision mismatch: live=${revision} disk=${disk.revision}`)
      }
      const liveCanon = canonicalizeForCoherence({
        metadata: doc.metadata ?? {},
        timeline: doc.timeline ?? {},
      })
      const diskCanon = canonicalizeForCoherence({
        metadata: disk.metadata ?? {},
        timeline: disk.timeline ?? {},
      })
      const structuralDiffs = []
      collectDeepDiffs(liveCanon, diskCanon, 'doc', structuralDiffs)
      for (const d of structuralDiffs) {
        errors.push(`live vs disk structural mismatch: ${d}`)
      }
    }
  }

  const comps = doc.timeline?.compositions ?? []
  const compById = new Map(comps.map((c) => [c.id, c]))
  const allItemIds = new Set()
  const scopes = [
    { name: 'root', tracks: doc.timeline?.tracks ?? [], items: doc.timeline?.items ?? [] },
    ...comps.map((c) => ({ name: `comp:${c.id}`, tracks: c.tracks ?? [], items: c.items ?? [] })),
  ]
  for (const scope of scopes) {
    const trackIds = new Set(scope.tracks.map((t) => t.id))
    for (const item of scope.items) {
      if (allItemIds.has(item.id)) {
        errors.push(`duplicate item id ${item.id} in ${scope.name}`)
      }
      allItemIds.add(item.id)
      if (!trackIds.has(item.trackId)) {
        errors.push(`item ${item.id} in ${scope.name} references missing track ${item.trackId}`)
      }
      if (item.type === 'composition') {
        const target = compById.get(item.compositionId)
        if (!target) {
          errors.push(`wrapper ${item.id} references missing composition ${item.compositionId}`)
        } else if (item.compositionWidth !== target.width || item.compositionHeight !== target.height) {
          errors.push(
            `wrapper ${item.id} size ${item.compositionWidth}x${item.compositionHeight} != comp ${target.id} ${target.width}x${target.height}`,
          )
        }
      }
    }
  }

  if (expected.metaWidth !== undefined && doc.metadata?.width !== expected.metaWidth) {
    errors.push(`expected metaWidth=${expected.metaWidth}, got ${doc.metadata?.width}`)
  }
  if (expected.metaHeight !== undefined && doc.metadata?.height !== expected.metaHeight) {
    errors.push(`expected metaHeight=${expected.metaHeight}, got ${doc.metadata?.height}`)
  }
  if (expected.compositionSizes) {
    for (const [compId, [w, h]] of Object.entries(expected.compositionSizes)) {
      const c = compById.get(compId)
      if (!c || c.width !== w || c.height !== h) {
        errors.push(`expected comp ${compId}=${w}x${h}, got ${c ? `${c.width}x${c.height}` : 'missing'}`)
      }
    }
  }
  if (errors.length > 0) {
    throw new Error(`Project coherence failed:\n  - ${errors.join('\n  - ')}`)
  }
  return { revision, doc }
}

export async function compareFrameParity({
  cdp,
  editorCli,
  projectSavePath,
  frame,
  outDir,
  mediaArgs,
  tag = `frame-${frame}`,
  settleMs = 400,
  minLiveNonBlackPoints = 0,
  compositionId = null,
  expectedRegions = null,
  exportedFramePng = null,
}) {
  await cdp.evalValue(`window.__m3Seek?.(${frame})`)
  await sleep(settleMs)

  const livePngPath = path.join(outDir, `viewport-${tag}.png`)
  const directPngPath = path.join(outDir, `direct-${tag}.png`)
  const refPng = path.join(outDir, `ref-${tag}.png`)

  const directBuf = await captureDirectPreviewPng(cdp, directPngPath)
  // After exporting, the compositor can briefly show an empty surface while
  // the engine already has a frame. Only opt in for known non-black scenes.
  const { pngBuffer: liveBuf, rect: viewportRect, liveGrid } = await waitFor(
    `${tag}: live preview painted`,
    async () => {
      const capture = await captureLiveViewportPng(cdp, livePngPath)
      const liveGrid = await samplePngAtGrid(cdp, capture.pngBuffer, SAMPLE_GRID)
      if (minLiveNonBlackPoints && analyzeGridSamples(liveGrid).nonBlackPoints < minLiveNonBlackPoints) return null
      return { ...capture, liveGrid }
    }, 5000,
  )

  if (compositionId) {
    const { doc } = await getLiveSessionProject(cdp)
    renderCompositionOfflineFrame(editorCli, doc, compositionId, frame, refPng, mediaArgs)
  } else {
    renderOfflineFrame(editorCli, projectSavePath, frame, refPng, mediaArgs)
  }

  const has3dHudBar = await cdp.evalValue(`(() => {
    const hud = document.querySelector('[data-testid="preview-camera-view-switcher-host"]');
    if (!hud) return false;
    const r = hud.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  })()`)
  const liveCompareOpts = has3dHudBar ? { topInset: 42 } : {}
  const fullDirectVsOffline = await comparePngFullFrame(cdp, directBuf, refPng)
  const fullLiveVsOffline = await comparePngFullFrame(cdp, liveBuf, refPng, liveCompareOpts)
  const fullLiveVsDirect = await comparePngFullFrame(cdp, liveBuf, directBuf, liveCompareOpts)

  const directGrid = await samplePngAtGrid(cdp, directBuf, SAMPLE_GRID)
  const refGrid = await samplePngAtGrid(cdp, refPng, SAMPLE_GRID)
  const metrics = compareSampleGrids(liveGrid, refGrid)
  const directMetrics = compareSampleGrids(directGrid, refGrid)

  let fullExportVsOffline = null
  let fullExportVsDirect = null
  if (exportedFramePng) {
    fullExportVsOffline = await comparePngFullFrame(cdp, exportedFramePng, refPng)
    // Measure both comparisons on the project grid, independent of display DPI.
    fullExportVsDirect = await comparePngFullFrame(cdp, directBuf, exportedFramePng)
  }

  await cdp.capturePng(`live-${tag}.png`)

  let oracle = null
  if (expectedRegions && expectedRegions.length > 0) {
    const directSampled = assertColorExpectations(
      await samplePngRegions(cdp, directBuf, expectedRegions),
      expectedRegions,
      `${tag} direct-webgpu`,
    )
    const viewportExpectations = expectedRegions.map((e) => {
      if (!e.rgb) return e
      const luma = 0.2126 * e.rgb[0] + 0.7152 * e.rgb[1] + 0.0722 * e.rgb[2]
      return {
        name: e.name,
        u: e.u,
        v: e.v,
        radius: e.radius,
        minLuma: Math.max(0, Number((luma - 0.12).toFixed(4))),
        maxLuma: Math.min(1, Number((luma + 0.12).toFixed(4))),
      }
    })
    const liveSampled = assertColorExpectations(
      await samplePngRegions(cdp, liveBuf, viewportExpectations),
      viewportExpectations,
      `${tag} live-viewport`,
    )
    const offlineSampled = assertColorExpectations(
      await samplePngRegions(cdp, refPng, expectedRegions),
      expectedRegions,
      `${tag} offline-render`,
    )
    let exportSampled = null
    if (exportedFramePng) {
      exportSampled = assertColorExpectations(
        await samplePngRegions(cdp, exportedFramePng, expectedRegions),
        expectedRegions,
        `${tag} exported-mp4`,
      )
    }
    oracle = {
      direct: directSampled.regions,
      live: liveSampled.regions,
      offline: offlineSampled.regions,
      ...(exportSampled ? { export: exportSampled.regions } : {}),
    }
  }

  return {
    frame,
    tag,
    viewportRect,
    ...metrics,
    directMeanAbsDiff: directMetrics.meanAbsDiff,
    fullFrame: {
      directVsOffline: fullDirectVsOffline,
      liveVsOffline: fullLiveVsOffline,
      liveVsDirect: fullLiveVsDirect,
      ...(fullExportVsOffline ? { exportVsOffline: fullExportVsOffline } : {}),
      ...(fullExportVsDirect ? { exportVsDirect: fullExportVsDirect } : {}),
    },
    ...(oracle ? { oracle } : {}),
    liveGrid,
    directGrid,
    refGrid,
  }
}

export function extractStereoPcmF32(mp4Path, sampleRate = 48000) {
  const ffmpeg = findFfmpeg()
  if (!ffmpeg) throw new Error('Missing ffmpeg binary required for audio PCM extraction')
  const raw = execFileSync(
    ffmpeg,
    [
      '-v', 'error',
      '-i', mp4Path,
      '-vn',
      '-ac', '2',
      '-ar', String(sampleRate),
      '-f', 'f32le',
      'pipe:1',
    ],
    { maxBuffer: 64 * 1024 * 1024 },
  )
  const samples = new Float32Array(raw.buffer, raw.byteOffset, Math.floor(raw.byteLength / 4))
  const frames = Math.floor(samples.length / 2)
  const left = new Float32Array(frames)
  const right = new Float32Array(frames)
  for (let i = 0; i < frames; i++) {
    left[i] = samples[i * 2]
    right[i] = samples[i * 2 + 1]
  }
  return { sampleRate, frames, durationSec: frames / sampleRate, left, right }
}

function goertzelAmplitude(channel, startSample, endSample, targetHz, sampleRate) {
  const n = Math.max(0, endSample - startSample)
  if (n < 16) return 0
  const omega = (2 * Math.PI * targetHz) / sampleRate
  const coeff = 2 * Math.cos(omega)
  let s1 = 0
  let s2 = 0
  for (let i = startSample; i < endSample; i++) {
    const s0 = channel[i] + coeff * s1 - s2
    s2 = s1
    s1 = s0
  }
  const power = s1 * s1 + s2 * s2 - coeff * s1 * s2
  return (2 * Math.sqrt(Math.max(0, power))) / n
}

export function analyzeAudioWindow(pcm, startSec, endSec, probeFreqs = [440, 880]) {
  const s0 = Math.max(0, Math.min(pcm.frames, Math.round(startSec * pcm.sampleRate)))
  const s1 = Math.max(s0, Math.min(pcm.frames, Math.round(endSec * pcm.sampleRate)))
  const n = Math.max(1, s1 - s0)
  let sumSqL = 0
  let sumSqR = 0
  let peakL = 0
  let peakR = 0
  for (let i = s0; i < s1; i++) {
    const l = pcm.left[i]
    const r = pcm.right[i]
    sumSqL += l * l
    sumSqR += r * r
    if (Math.abs(l) > peakL) peakL = Math.abs(l)
    if (Math.abs(r) > peakR) peakR = Math.abs(r)
  }
  const rmsL = Math.sqrt(sumSqL / n)
  const rmsR = Math.sqrt(sumSqR / n)
  const toDbfs = (v) => (v > 1e-9 ? Number((20 * Math.log10(v)).toFixed(2)) : -120)
  const tones = {}
  for (const hz of probeFreqs) {
    const ampL = goertzelAmplitude(pcm.left, s0, s1, hz, pcm.sampleRate)
    const ampR = goertzelAmplitude(pcm.right, s0, s1, hz, pcm.sampleRate)
    tones[hz] = {
      leftDbfs: toDbfs(ampL / Math.SQRT2),
      rightDbfs: toDbfs(ampR / Math.SQRT2),
    }
  }
  return {
    samples: s1 - s0,
    rmsL: Number(rmsL.toFixed(6)),
    rmsR: Number(rmsR.toFixed(6)),
    rmsLDbfs: toDbfs(rmsL),
    rmsRDbfs: toDbfs(rmsR),
    peakLDbfs: toDbfs(peakL),
    peakRDbfs: toDbfs(peakR),
    tones,
  }
}

export async function expandMotionLayer(cdp, itemId) {
  // Wait for the dock geometry to settle. A remount can discard a click even
  // when the new button occupies exactly the same position.
  let previous
  let clickedAt = -Infinity
  let repainted = false
  await waitFor(`expanded Motion properties for ${itemId}`, async () => {
    const target = await cdp.evalValue(`(() => {
      const id = CSS.escape(${JSON.stringify(itemId)});
      const shell = document.querySelector('[data-testid="motion-dopesheet-shell-' + id + '"]');
      if (shell) {
        // Off-screen lanes are virtualized when the dock changes size.
        shell.scrollIntoView({ block: 'nearest', inline: 'nearest' });
        return { open: !!shell.querySelector('input[data-dopesheet-property="opacity"]'),
          near: shell.dataset.motionDopesheetNearViewport };
      }
      const cell = document.querySelector('[data-testid="motion-layer-name-cell-' + id + '"]');
      const btn = cell?.querySelector('button[aria-label*="Expand" i], button[aria-label*="Espandi" i]');
      if (!btn) return null;
      btn.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      const r = btn.getBoundingClientRect();
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      return btn.contains(document.elementFromPoint(x, y)) ? { x, y } : null;
    })()`)
    if (target?.open) return true
    if (target?.near === 'false' && !repainted) {
      // Occluded Electron windows may defer IntersectionObserver until a paint.
      await cdp.send('Page.captureScreenshot', { format: 'png' })
      repainted = true
    }
    if (target?.x != null && target.x === previous?.x && target.y === previous?.y && performance.now() - clickedAt > 800) {
      await cdp.click(target.x, target.y, 1)
      clickedAt = performance.now()
    }
    previous = target
    return false
  }).catch(async (err) => {
    await cdp.capturePng('motion-expand-failure.png').catch(() => {})
    const state = await cdp.evalValue(`(() => ({
      layers: [...document.querySelectorAll('[data-testid^="motion-layer-name-cell-"]')].map(el =>
        [el.dataset.testid, ...[...el.querySelectorAll('button')].map(b => b.ariaLabel)]),
      shells: [...document.querySelectorAll('[data-testid^="motion-dopesheet-shell-"]')].map(el =>
        [el.dataset.testid, el.dataset.motionDopesheetNearViewport, el.getBoundingClientRect().toJSON(),
          [...el.querySelectorAll('input')].map(input => [input.dataset.dopesheetProperty, input.ariaLabel])]),
    }))()`).catch(() => null)
    throw new Error(`${err.message}: ${JSON.stringify({ previous, repainted, state })}`, { cause: err })
  })
}
