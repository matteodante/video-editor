import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { runtimeEnv, sleep, waitFor } from './e2e-smoke.mjs'

export const SAMPLE_GRID = [
  [0.15, 0.15], [0.325, 0.15], [0.5, 0.15], [0.675, 0.15], [0.85, 0.15],
  [0.15, 0.325], [0.325, 0.325], [0.5, 0.325], [0.675, 0.325], [0.85, 0.325],
  [0.15, 0.5], [0.325, 0.5], [0.5, 0.5], [0.675, 0.5], [0.85, 0.5],
  [0.15, 0.675], [0.325, 0.675], [0.5, 0.675], [0.675, 0.675], [0.85, 0.675],
  [0.15, 0.85], [0.325, 0.85], [0.5, 0.85], [0.675, 0.85], [0.85, 0.85],
]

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
  const rect = await waitFor('live preview canvas rect', () =>
    cdp.evalValue(`(() => {
      const host = document.querySelector('[data-engine-preview]');
      if (!host) return null;
      const target = host.querySelector('canvas') || host;
      const r = target.getBoundingClientRect();
      return r.width >= 32 && r.height >= 32
        ? { x: Math.max(0, r.left), y: Math.max(0, r.top), width: r.width, height: r.height }
        : null;
    })()`),
  )
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const croppedB64 = await cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }), { colorSpaceConversion: 'none' });
    const scaleX = bmp.width / window.innerWidth;
    const scaleY = bmp.height / window.innerHeight;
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
    const hist = new Uint32Array(256);
    let sumAbs = 0;
    let sumSq = 0;
    let maxDiff = 0;
    let above5 = 0;
    let above10 = 0;
    let nonBlack = 0;
    let pixels = 0;
    for (let y = inset; y < h - inset; y++) {
      const row = y * w;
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
        pixels += 1;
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
      pctAbove5: Number(((above5 * 100) / Math.max(1, pixels)).toFixed(2)),
      pctAbove10: Number(((above10 * 100) / Math.max(1, pixels)).toFixed(2)),
      nonBlackPct: Number(((nonBlack * 100) / Math.max(1, pixels)).toFixed(2)),
    };
  })()`)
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
  await cdp.keyChord({ key: 's', code: 'KeyS', keyCode: 83, modifiers: cmdMod })
  await waitFor(`project.json saved >= rev ${minRev}`, () => {
    if (!fs.existsSync(projectSavePath)) return false
    try {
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
      ['-y', '-i', mp4Path, '-vf', `select=eq(n\\,${relIndex}),format=rgb24`, '-vframes', '1', pngPath],
      { stdio: 'pipe' },
    )
    if (!fs.existsSync(pngPath)) {
      throw new Error(`ffmpeg failed to extract frame ${frame} (idx ${relIndex}) from ${mp4Path}`)
    }
    framePngs[frame] = pngPath
  }
  return { mp4Path, framePngs }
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
      if (disk.metadata?.width !== doc.metadata?.width || disk.metadata?.height !== doc.metadata?.height) {
        errors.push(
          `metadata size mismatch: live=${doc.metadata?.width}x${doc.metadata?.height} disk=${disk.metadata?.width}x${disk.metadata?.height}`,
        )
      }
      if ((disk.timeline?.items?.length ?? 0) !== (doc.timeline?.items?.length ?? 0)) {
        errors.push(
          `root item count mismatch: live=${doc.timeline?.items?.length} disk=${disk.timeline?.items?.length}`,
        )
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
  compositionId = null,
  expectedRegions = null,
  exportedFramePng = null,
}) {
  await cdp.evalValue(`window.__m3Seek?.(${frame})`)
  await sleep(settleMs)

  const livePngPath = path.join(outDir, `viewport-${tag}.png`)
  const directPngPath = path.join(outDir, `direct-${tag}.png`)
  const refPng = path.join(outDir, `ref-${tag}.png`)

  const { pngBuffer: liveBuf, rect: viewportRect } = await captureLiveViewportPng(cdp, livePngPath)
  const directBuf = await captureDirectPreviewPng(cdp, directPngPath)

  if (compositionId) {
    const { doc } = await getLiveSessionProject(cdp)
    renderCompositionOfflineFrame(editorCli, doc, compositionId, frame, refPng, mediaArgs)
  } else {
    renderOfflineFrame(editorCli, projectSavePath, frame, refPng, mediaArgs)
  }

  const fullDirectVsOffline = await comparePngFullFrame(cdp, directBuf, refPng)
  const fullLiveVsOffline = await comparePngFullFrame(cdp, liveBuf, refPng)
  const fullLiveVsDirect = await comparePngFullFrame(cdp, liveBuf, directBuf)

  const liveGrid = await samplePngAtGrid(cdp, liveBuf, SAMPLE_GRID)
  const directGrid = await samplePngAtGrid(cdp, directBuf, SAMPLE_GRID)
  const refGrid = await samplePngAtGrid(cdp, refPng, SAMPLE_GRID)
  const metrics = compareSampleGrids(liveGrid, refGrid)
  const directMetrics = compareSampleGrids(directGrid, refGrid)

  let fullExportVsOffline = null
  let fullExportVsDirect = null
  if (exportedFramePng) {
    fullExportVsOffline = await comparePngFullFrame(cdp, exportedFramePng, refPng)
    fullExportVsDirect = await comparePngFullFrame(cdp, exportedFramePng, directBuf)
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

export function seedSimpleWorkspace(workspaceDir, projectDoc, mediaEntries) {
  const now = Date.now()
  const projDir = path.join(workspaceDir, 'projects', projectDoc.id)
  fs.mkdirSync(projDir, { recursive: true })
  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify(
      {
        version: '1.0',
        updatedAt: now,
        projects: [{ id: projectDoc.id, name: projectDoc.name, updatedAt: now }],
      },
      null,
      2,
    ),
  )
  for (const entry of mediaEntries) {
    const stat = fs.statSync(entry.filePath)
    const mediaDir = path.join(workspaceDir, 'media', entry.id)
    fs.mkdirSync(mediaDir, { recursive: true })
    fs.writeFileSync(
      path.join(mediaDir, 'metadata.json'),
      JSON.stringify(
        {
          id: entry.id,
          storageType: 'path',
          filePath: entry.filePath,
          fileName: entry.fileName,
          fileSize: stat.size,
          mimeType: entry.mimeType ?? 'video/mp4',
          duration: entry.duration ?? 3,
          width: entry.width ?? 256,
          height: entry.height ?? 144,
          fps: entry.fps ?? 30,
          frameRateIsConstant: true,
          createdAt: now,
          updatedAt: now,
        },
        null,
        2,
      ),
    )
  }
  fs.writeFileSync(
    path.join(projDir, 'media-links.json'),
    JSON.stringify(
      { version: '1.0', mediaIds: mediaEntries.map((e) => ({ id: e.id, addedAt: now })) },
      null,
      2,
    ),
  )
  fs.writeFileSync(path.join(projDir, 'project.json'), JSON.stringify(projectDoc, null, 2))
}
