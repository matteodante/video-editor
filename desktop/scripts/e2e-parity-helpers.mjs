import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { runtimeEnv, sleep, waitFor } from './e2e-smoke.mjs'

export const SAMPLE_GRID = [
  [0.15, 0.15], [0.325, 0.15], [0.5, 0.15], [0.675, 0.15], [0.85, 0.15],
  [0.15, 0.325], [0.325, 0.325], [0.5, 0.325], [0.675, 0.325], [0.85, 0.325],
  [0.15, 0.5], [0.325, 0.5], [0.5, 0.5], [0.675, 0.5], [0.85, 0.5],
  [0.15, 0.675], [0.325, 0.675], [0.5, 0.675], [0.675, 0.675], [0.85, 0.675],
  [0.15, 0.85], [0.325, 0.85], [0.5, 0.85], [0.675, 0.85], [0.85, 0.85],
]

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

export async function samplePngAtGrid(cdp, pngPath, points = SAMPLE_GRID) {
  const b64 = fs.readFileSync(pngPath).toString('base64')
  return cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(b64)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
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
  return cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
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
    const img = ctx.getImageData(0, 0, w, h);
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

export async function compareFrameParity({
  cdp,
  editorCli,
  projectSavePath,
  frame,
  outDir,
  mediaArgs,
  tag = `frame-${frame}`,
  settleMs = 400,
}) {
  await cdp.evalValue(`window.__m3Seek?.(${frame})`)
  await sleep(settleMs)
  const liveGrid = await sampleLivePreviewAtGrid(cdp, SAMPLE_GRID)
  const directGrid = await sampleDirectPreview(cdp, SAMPLE_GRID)
  const refPng = path.join(outDir, `ref-${tag}.png`)
  renderOfflineFrame(editorCli, projectSavePath, frame, refPng, mediaArgs)
  const refGrid = await samplePngAtGrid(cdp, refPng, SAMPLE_GRID)
  const metrics = compareSampleGrids(liveGrid, refGrid)
  const directMetrics = directGrid ? compareSampleGrids(directGrid, refGrid) : null
  await cdp.capturePng(`live-${tag}.png`)
  return {
    frame,
    tag,
    ...metrics,
    ...(directMetrics ? { directMeanAbsDiff: directMetrics.meanAbsDiff } : {}),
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
