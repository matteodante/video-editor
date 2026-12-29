import fs from 'node:fs'
import path from 'node:path'
import zlib from 'node:zlib'
import { sleep, waitFor } from './e2e-cdp-utils.mjs'

export const meanAbs = (a, b) => a.reduce((s, v, i) => s + Math.abs(v - b[i]), 0) / a.length

export const lumaAt = (img, x, y) => {
  const p = (y * img.w + x) * img.channels
  return 0.2126 * img.px[p] + 0.7152 * img.px[p + 1] + 0.0722 * img.px[p + 2]
}

// Seeks to `frame`, waits until the engine delivers it, then crops the preview from a full-page capture
// (a clipped capture returns the engine surface black on macOS).
export async function previewAt(cdp, frame, outDir, { settleMs = 350, withLuma = true } = {}) {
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
  await sleep(settleMs)
  const rect = await cdp.evalValue(`(() => {
    const host = document.querySelector('[data-engine-preview]');
    const target = host && (host.querySelector('canvas') || host);
    if (!target) return null;
    const r = target.getBoundingClientRect();
    return { x: Math.max(0, r.left), y: Math.max(0, r.top), width: r.width, height: r.height };
  })()`)
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const crop = await cdp.evalValue(`(async () => {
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
    let luma = null;
    if (${Boolean(withLuma)}) {
      const grid = document.createElement('canvas');
      grid.width = 96;
      grid.height = 54;
      const g = grid.getContext('2d');
      g.drawImage(full, 0, 0, 96, 54);
      const data = g.getImageData(0, 0, 96, 54).data;
      luma = [];
      for (let i = 0; i < data.length; i += 4) luma.push(0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2]);
    }
    bmp.close();
    return { png: full.toDataURL('image/png').split(',')[1], luma };
  })()`)
  const file = path.join(outDir, `preview-${String(frame).padStart(3, '0')}.png`)
  fs.writeFileSync(file, Buffer.from(crop.png, 'base64'))
  return withLuma ? { frame, delivered, file, luma: crop.luma } : { frame, delivered, file }
}

// Plays from frame 0 for `ms` and records each frame the engine delivers until the pause key goes down.
export async function playback(cdp, ms, { includeAfterPause = false } = {}) {
  await cdp.evalValue(`(() => {
    window.__liveArrivals = [];
    window.__liveUnsub = window.editorHost.frames.subscribe((f) => {
      window.__liveArrivals.push([f.n, performance.now()]);
      try { f.open().close(); } catch {}
    });
    window.__m3Seek(0);
  })()`)
  await sleep(600)
  await cdp.evalValue(`window.__liveArrivals.length = 0`)
  await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  await sleep(ms)
  const pausedAt = await cdp.evalValue('performance.now()')
  await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  await sleep(300)
  const all = await cdp.evalValue(`(() => { window.__liveUnsub(); return window.__liveArrivals; })()`)
  const arrivals = all.filter(([, t]) => t < pausedAt)
  const frames = arrivals.map(([n]) => n)
  const gaps = arrivals.slice(1).map(([, t], i) => t - arrivals[i][1])
  const sorted = [...gaps].sort((a, b) => a - b)
  const span = arrivals.length > 1 ? arrivals[arrivals.length - 1][1] - arrivals[0][1] : 0
  return {
    delivered: arrivals.length,
    distinct: new Set(frames).size,
    firstFrame: frames[0] ?? null,
    lastFrame: frames[frames.length - 1] ?? null,
    backwards: frames.slice(1).filter((n, i) => n < frames[i]).length,
    skipped: frames.slice(1).reduce((s, n, i) => s + Math.max(0, n - frames[i] - 1), 0),
    spanMs: Math.round(span),
    fps: span > 0 ? Number((((arrivals.length - 1) * 1000) / span).toFixed(2)) : 0,
    p95GapMs: Number((sorted[Math.floor(sorted.length * 0.95)] ?? 0).toFixed(1)),
    maxGapMs: Number((sorted[sorted.length - 1] ?? 0).toFixed(1)),
    frames,
    ...(includeAfterPause
      ? { afterPause: all.filter(([, t]) => t >= pausedAt).map(([n]) => n) }
      : {}),
  }
}

// RGB(A) 8-bit, non-interlaced PNGs as the editor CLI and canvas write them.
export function readPng(file) {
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

// Luma PSNR of two same-size PNGs (paths or decoded images), plus share >24 codes apart.
export function comparePngLuma(aOrFile, bOrFile, where = null) {
  const a = typeof aOrFile === 'string' ? readPng(aOrFile) : aOrFile
  const b = typeof bOrFile === 'string' ? readPng(bOrFile) : bOrFile
  if (a.w !== b.w || a.h !== b.h) return { psnr: 0, badPct: 100, size: [a.w, a.h, b.w, b.h] }
  let se = 0
  let bad = 0
  let n = 0
  for (let y = 0; y < a.h; y++) {
    for (let x = 0; x < a.w; x++) {
      if (where && !where(x, y)) continue
      const d = lumaAt(a, x, y) - lumaAt(b, x, y)
      se += d * d
      if (Math.abs(d) > 24) bad++
      n++
    }
  }
  const mse = se / Math.max(1, n)
  return {
    psnr: Number((mse === 0 ? 99 : 10 * Math.log10((255 * 255) / mse)).toFixed(2)),
    badPct: Number(((bad * 100) / Math.max(1, n)).toFixed(4)),
    ...(where ? { pixels: n } : {}),
  }
}

export async function clickElement(cdp, selector, { leftOffsetMax = null, settleMs = 300 } = {}) {
  const at = await waitFor(selector, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return null;
      el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      const dx = ${leftOffsetMax === null ? 'r.width / 2' : `Math.min(r.width / 2, ${leftOffsetMax})`};
      return { x: r.left + dx, y: r.top + r.height / 2 };
    })()`),
  )
  await cdp.click(at.x, at.y)
  if (settleMs > 0) await sleep(settleMs)
}
