#!/usr/bin/env node
// Usage: node desktop/scripts/e2e-stress-parity.mjs [--out-dir <dir>]
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  readLiveLogEvents,
  runtimeEnv,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const PROJECT_ID = 'e2e-stress-parity'
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

const SAMPLE_GRID = (() => {
  const coords = [0.14, 0.32, 0.5, 0.68, 0.86]
  const pts = []
  for (const v of coords) {
    for (const u of coords) pts.push([u, v])
  }
  return pts
})()

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-stress-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function buildFortyTrackProject(fixtureCopy, now) {
  const tracks = []
  for (let i = 0; i < 24; i++) {
    tracks.push({
      id: `v-track-${i}`,
      name: `V${i + 1}`,
      kind: 'video',
      height: 44,
      locked: false,
      visible: true,
      muted: false,
      solo: false,
      volume: 0,
      order: -i,
      items: [],
    })
  }
  for (let i = 0; i < 16; i++) {
    tracks.push({
      id: `a-track-${i}`,
      name: `A${i + 1}`,
      kind: 'audio',
      height: 36,
      locked: false,
      visible: true,
      muted: i % 5 === 4,
      solo: false,
      volume: -36 - i,
      order: i + 1,
      items: [],
    })
  }

  const items = [
    {
      id: 'v-main-a',
      type: 'video',
      trackId: 'v-track-0',
      from: 0,
      durationInFrames: 60,
      label: 'Base A',
      mediaId: 'clip0',
      sourceWidth: 256,
      sourceHeight: 144,
      sourceFps: 30,
      sourceStart: 0,
      sourceEnd: 60,
      sourceDuration: 90,
      embeddedAudioMuted: true,
      volume: -60,
      transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
      effects: [
        { id: 'fx-a-exp', enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-exposure', params: { exposure: 0.35, gamma: 1.0, offset: 0.0 } } },
        { id: 'fx-a-sat', enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-saturation', params: { amount: 1.2 } } },
      ],
    },
    {
      id: 'v-main-b',
      type: 'video',
      trackId: 'v-track-0',
      from: 60,
      durationInFrames: 60,
      label: 'Base B',
      mediaId: 'clip0',
      sourceWidth: 256,
      sourceHeight: 144,
      sourceFps: 30,
      sourceStart: 20,
      sourceEnd: 80,
      sourceDuration: 90,
      embeddedAudioMuted: true,
      volume: -60,
      transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
      effects: [
        { id: 'fx-b-crt', enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-crt', params: { chroma: 0.3, curvature: 0.0, scanlines: 0.2, vignette: 0.5 } } },
        { id: 'fx-b-grain', enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-grain', params: { amount: 0.04, size: 1.2, speed: 1.0 } } },
      ],
    },
    {
      id: 'comp-wrap-1',
      type: 'composition',
      trackId: 'v-track-1',
      from: 0,
      durationInFrames: 90,
      label: 'Motion Comp 1',
      compositionId: 'comp-motion-1',
      compositionWidth: 640,
      compositionHeight: 360,
      sourceStart: 0,
      sourceEnd: 90,
      sourceDuration: 90,
      sourceFps: 30,
      speed: 1,
      transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 0.9, aspectRatioLocked: false },
    },
    {
      id: 'comp-wrap-remap',
      type: 'composition',
      trackId: 'v-track-2',
      from: 0,
      durationInFrames: 90,
      label: 'Remapped Comp 2',
      compositionId: 'comp-motion-2',
      compositionWidth: 320,
      compositionHeight: 180,
      sourceStart: 0,
      sourceEnd: 90,
      sourceDuration: 90,
      sourceFps: 30,
      speed: 1,
      transform: { x: 150, y: -75, width: 220, height: 124, rotation: 0, opacity: 1, aspectRatioLocked: true },
    },
  ]

  const palette = ['#e63946', '#2a9d8f', '#e9c46a', '#457b9d', '#f4a261', '#8338ec']
  for (let i = 0; i < 12; i++) {
    const col = i % 6
    const row = Math.floor(i / 6)
    items.push({
      id: `shape-t${i}`,
      type: 'shape',
      shapeType: 'rectangle',
      trackId: `v-track-${4 + i}`,
      from: i * 4,
      durationInFrames: 75,
      label: `Badge ${i + 1}`,
      fillColor: palette[i % palette.length],
      transform: {
        x: -240 + col * 92,
        y: 115 - row * 38,
        width: 52,
        height: 24,
        rotation: (i % 3) * 5,
        opacity: 0.85,
      },
      ...(i % 3 === 0
        ? {
            effects: [
              {
                id: `fx-shape-${i}`,
                enabled: true,
                effect: { type: 'gpu-effect', gpuEffectType: 'gpu-saturation', params: { amount: 1.3 } },
              },
            ],
          }
        : {}),
    })
  }

  for (let i = 0; i < 4; i++) {
    items.push({
      id: `text-t${i}`,
      type: 'text',
      trackId: `v-track-${16 + i}`,
      from: i * 15,
      durationInFrames: 60,
      label: `Title ${i + 1}`,
      text: `TRACK ${17 + i}`,
      fontSize: 22,
      color: '#ffffff',
      transform: { x: -160 + i * 95, y: -130 + i * 18, width: 160, height: 36, rotation: 0, opacity: 0.95 },
    })
  }

  for (let i = 0; i < 4; i++) {
    items.push({
      id: `adj-t${i}`,
      type: 'adjustment',
      trackId: `v-track-${20 + i}`,
      from: 10 + i * 12,
      durationInFrames: 50,
      label: `Grade ${i + 1}`,
      effects: [
        {
          id: `fx-adj-${i}`,
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: i % 2 === 0 ? 'gpu-exposure' : 'gpu-saturation',
            params: i % 2 === 0 ? { exposure: 0.12, gamma: 1.0, offset: 0.0 } : { amount: 1.08 },
          },
        },
      ],
    })
  }

  for (let i = 0; i < 16; i++) {
    items.push({
      id: `audio-t${i}`,
      type: 'audio',
      trackId: `a-track-${i}`,
      from: (i % 4) * 10,
      durationInFrames: 60,
      label: `Audio ${i + 1}`,
      mediaId: 'clip0',
      sourceStart: 0,
      sourceEnd: 60,
      sourceDuration: 90,
      sourceFps: 30,
      speed: 1,
      volume: -60,
    })
  }

  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E Stress 40-Track Parity',
    createdAt: now,
    updatedAt: now,
    duration: 4,
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#10141c' },
    media: { clip0: fixtureCopy },
    timeline: {
      masterBusDb: -12,
      tracks,
      items,
      transitions: [
        {
          id: 'tr-dissolve',
          type: 'crossfade',
          leftClipId: 'v-main-a',
          rightClipId: 'v-main-b',
          trackId: 'v-track-0',
          durationInFrames: 12,
          timing: 'linear',
          presentation: 'fade',
        },
      ],
      keyframes: [
        {
          itemId: 'shape-t0',
          lanes: [
            {
              property: 'x',
              keyframes: [
                { id: 'kf-s0-x0', frame: 0, value: -240, easing: 'cubic-bezier', easingConfig: { type: 'cubic-bezier', bezier: { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 } } },
                { id: 'kf-s0-x1', frame: 45, value: 180, easing: 'linear' },
              ],
            },
            {
              property: 'opacity',
              keyframes: [
                { id: 'kf-s0-o0', frame: 0, value: 0.35, easing: 'hold' },
                { id: 'kf-s0-o1', frame: 30, value: 1.0, easing: 'linear' },
              ],
            },
          ],
          links: [],
          expressions: [],
        },
      ],
      compositions: [
        {
          id: 'comp-motion-1',
          name: 'Motion Comp 1',
          editorKind: 'composite-2d',
          fps: 30,
          width: 640,
          height: 360,
          durationInFrames: 90,
          backgroundColor: '#182030',
          tracks: [
            { id: 'c1-v0', name: 'V1', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
            { id: 'c1-v1', name: 'V2', kind: 'video', order: -1, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
          ],
          items: [
            {
              id: 'c1-video',
              type: 'video',
              trackId: 'c1-v0',
              from: 0,
              durationInFrames: 90,
              label: 'Comp 1 Clip',
              mediaId: 'clip0',
              sourceWidth: 256,
              sourceHeight: 144,
              sourceFps: 30,
              sourceStart: 0,
              sourceEnd: 90,
              sourceDuration: 90,
              embeddedAudioMuted: true,
              volume: -60,
              transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
              effects: [
                { id: 'fx-c1-exp', enabled: true, effect: { type: 'gpu-effect', gpuEffectType: 'gpu-exposure', params: { exposure: 0.25, gamma: 1.0, offset: 0.0 } } },
              ],
            },
            {
              id: 'c1-bar',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'c1-v1',
              from: 0,
              durationInFrames: 90,
              label: 'Animated Bar',
              fillColor: '#ff3399',
              transform: { x: -180, y: 0, width: 140, height: 80, rotation: 0, opacity: 0.9 },
            },
          ],
          transitions: [],
          keyframes: [
            {
              itemId: 'c1-bar',
              lanes: [
                {
                  property: 'x',
                  keyframes: [
                    { id: 'kf-c1-x0', frame: 0, value: -180, easing: 'linear' },
                    { id: 'kf-c1-x1', frame: 89, value: 180, easing: 'linear' },
                  ],
                },
              ],
              links: [],
              expressions: [],
            },
          ],
        },
        {
          id: 'comp-motion-2',
          name: 'Remapped Comp 2',
          editorKind: 'composite-2d',
          fps: 30,
          width: 320,
          height: 180,
          durationInFrames: 90,
          backgroundColor: '#0e2a38',
          tracks: [
            { id: 'c2-v0', name: 'V1', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
            { id: 'c2-v1', name: 'V2', kind: 'video', order: -1, visible: true, muted: false, solo: false, volume: 0, height: 48, items: [] },
          ],
          items: [
            {
              id: 'c2-bg',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'c2-v0',
              from: 0,
              durationInFrames: 90,
              label: 'Remap Backdrop',
              fillColor: '#1d6f8a',
              transform: { x: 0, y: 0, width: 320, height: 180, rotation: 0, opacity: 1 },
            },
            {
              id: 'c2-sweep',
              type: 'shape',
              shapeType: 'rectangle',
              trackId: 'c2-v1',
              from: 0,
              durationInFrames: 90,
              label: 'Remap Sweep',
              fillColor: '#ffbe0b',
              transform: { x: -110, y: 0, width: 84, height: 120, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [
            {
              itemId: 'c2-sweep',
              lanes: [
                {
                  property: 'x',
                  keyframes: [
                    { id: 'kf-c2-x0', frame: 0, value: -110, easing: 'linear' },
                    { id: 'kf-c2-x1', frame: 89, value: 110, easing: 'linear' },
                  ],
                },
              ],
              links: [],
              expressions: [],
            },
          ],
        },
      ],
    },
  }
}

function seedStressWorkspace(workspaceDir, fixtureCopy) {
  const now = Date.now()
  const stat = fs.statSync(fixtureCopy)
  fs.mkdirSync(path.join(workspaceDir, 'media', 'clip0'), { recursive: true })
  fs.writeFileSync(
    path.join(workspaceDir, 'media', 'clip0', 'metadata.json'),
    JSON.stringify(
      {
        id: 'clip0',
        storageType: 'path',
        filePath: fixtureCopy,
        fileName: 'fixture.mp4',
        fileSize: stat.size,
        mimeType: 'video/mp4',
        duration: 3,
        width: 256,
        height: 144,
        fps: 30,
        frameRateIsConstant: true,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )
  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify(
      {
        version: '1.0',
        updatedAt: now,
        projects: [{ id: PROJECT_ID, name: 'E2E Stress 40-Track Parity', updatedAt: now }],
      },
      null,
      2,
    ),
  )
  const projDir = path.join(workspaceDir, 'projects', PROJECT_ID)
  fs.mkdirSync(projDir, { recursive: true })
  fs.writeFileSync(
    path.join(projDir, 'media-links.json'),
    JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }] }, null, 2),
  )
  fs.writeFileSync(
    path.join(projDir, 'project.json'),
    JSON.stringify(buildFortyTrackProject(fixtureCopy, now), null, 2),
  )
}

async function getSessionSummary(cdp) {
  return cdp.evalValue(`(async () => {
    const rev = await window.editorHost.session.revision();
    const doc = JSON.parse(await window.editorHost.session.projectJson());
    const rootItems = doc.timeline?.items ?? [];
    const comps = doc.timeline?.compositions ?? [];
    const c1 = comps.find((c) => c.id === 'comp-motion-1') ?? null;
    const w1 = rootItems.find((i) => i.id === 'comp-wrap-1') ?? null;
    const w2 = rootItems.find((i) => i.id === 'comp-wrap-remap') ?? null;
    const vb = rootItems.find((i) => i.id === 'v-main-b') ?? null;
    return {
      rev,
      trackCount: (doc.timeline?.tracks ?? []).length,
      itemCount: rootItems.length,
      metaWidth: doc.metadata?.width ?? null,
      metaHeight: doc.metadata?.height ?? null,
      c1Width: c1?.width ?? null,
      c1Height: c1?.height ?? null,
      w1CompWidth: w1?.compositionWidth ?? null,
      w1CompHeight: w1?.compositionHeight ?? null,
      w1TrWidth: w1?.transform?.width ?? null,
      w1TrHeight: w1?.transform?.height ?? null,
      w2TimeRemap: w2?.timeRemap ?? null,
      vbDuration: vb?.durationInFrames ?? null,
      vbSpeed: vb?.speed ?? null,
    };
  })()`)
}

async function getWorkspaceTabState(cdp) {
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

async function assertWorkspaceTab(cdp, expectedId, stepLabel) {
  const expectedTestId = `workspace-tab-${expectedId}`
  const state = await waitFor(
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
  return state
}

async function clickTestId(cdp, testId) {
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

async function clickButtonByText(cdp, pattern, label) {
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

async function samplePngAtGrid(cdp, pngPath, points) {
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

async function sampleLivePreviewAtGrid(cdp, points) {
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

function compareSampleGrids(livePts, refPts) {
  let sumDiff = 0
  let maxPointDiff = 0
  let nonBlack = 0
  for (let i = 0; i < livePts.length; i++) {
    const a = livePts[i]
    const b = refPts[i]
    const d = (Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]) + Math.abs(a[2] - b[2])) / 3
    sumDiff += d
    if (d > maxPointDiff) maxPointDiff = d
    if (a[0] + a[1] + a[2] > 0.12) nonBlack += 1
  }
  return {
    meanAbsDiff: Number((sumDiff / livePts.length).toFixed(4)),
    maxPointDiff: Number(maxPointDiff.toFixed(4)),
    nonBlackPoints: nonBlack,
  }
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  if (!editorCli) {
    throw new Error('Missing editor CLI binary (run `cargo build -p editor-cli` first)')
  }

  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-stress-'))
  try {
    fs.mkdirSync(outDir, { recursive: true })
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(userDataDir, { recursive: true })
    fs.mkdirSync(workspaceDir, { recursive: true })
    fs.mkdirSync(cacheDir, { recursive: true })

    const fixtureCopy = path.join(scratchDir, 'fixture.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    seedStressWorkspace(workspaceDir, fixtureCopy)
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        const initial = await getSessionSummary(cdp)
        if (initial.trackCount !== 40) {
          throw new Error(`Expected 40 tracks, got ${initial.trackCount}`)
        }
        await assertWorkspaceTab(cdp, 'edit', 'initial load')

        // Phase 1: Workspace switching chaos via tabs, hotkeys (Alt+1..4), double-click, and Reveal in Main
        await cdp.keyChord({ key: '3', code: 'Digit3', keyCode: 51, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'motion', 'Alt+3 hotkey to Motion')
        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'Alt+2 hotkey to Color')
        const colorViewport = await waitFor('Color workspace live preview visible', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp && vp.width > 100 && vp.nonBlackPct >= 50 ? vp : null
        })
        await cdp.keyChord({ key: '4', code: 'Digit4', keyCode: 52, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'audio', 'Alt+4 hotkey to Audio')
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'Alt+1 hotkey to Edit')

        const compItemRect = await waitFor('comp-wrap-1 DOM element', () =>
          cdp.evalValue(`(() => {
            const el = document.querySelector('[data-item-id="comp-wrap-1"]');
            if (!el) return null;
            el.scrollIntoView({ block: 'center', inline: 'center' });
            const r = el.getBoundingClientRect();
            return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(compItemRect.x, compItemRect.y, 2)
        await assertWorkspaceTab(cdp, 'motion', 'double-click compound clip to Motion')

        await clickTestId(cdp, 'motion-in-main-badge')
        await assertWorkspaceTab(cdp, 'edit', 'Reveal in Main back to Edit')

        const chaosOps = [
          { kind: 'hotkey', id: 'motion', key: '3', code: 'Digit3', keyCode: 51 },
          { kind: 'tab', id: 'color' },
          { kind: 'hotkey', id: 'audio', key: '4', code: 'Digit4', keyCode: 52 },
          { kind: 'tab', id: 'motion' },
          { kind: 'reveal', id: 'edit' },
          { kind: 'dblclick', id: 'motion' },
          { kind: 'togglePanelInMotion', id: 'motion' },
          { kind: 'hotkey', id: 'edit', key: '1', code: 'Digit1', keyCode: 49 },
          { kind: 'tab', id: 'audio' },
          { kind: 'hotkey', id: 'color', key: '2', code: 'Digit2', keyCode: 50 },
          { kind: 'tab', id: 'edit' },
        ]
        for (let i = 0; i < chaosOps.length; i++) {
          const op = chaosOps[i]
          if (op.kind === 'tab') {
            await clickTestId(cdp, `workspace-tab-${op.id}`)
          } else if (op.kind === 'hotkey') {
            await cdp.keyChord({ key: op.key, code: op.code, keyCode: op.keyCode, modifiers: ALT_MOD })
          } else if (op.kind === 'reveal') {
            await clickTestId(cdp, 'motion-in-main-badge')
          } else if (op.kind === 'togglePanelInMotion') {
            await clickTestId(cdp, 'workspace-layout-menu-trigger')
            await clickTestId(cdp, 'toggle-panel-media')
            await sleep(120)
            await clickTestId(cdp, 'toggle-panel-media')
            await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
            await sleep(120)
          } else if (op.kind === 'dblclick') {
            const r = await waitFor('comp-wrap-1 for chaos dblclick', () =>
              cdp.evalValue(`(() => {
                const el = document.querySelector('[data-item-id="comp-wrap-1"]');
                if (!el) return null;
                el.scrollIntoView({ block: 'center', inline: 'center' });
                const rect = el.getBoundingClientRect();
                return rect.width > 0 && rect.height > 0 ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : null;
              })()`),
            )
            await cdp.click(r.x, r.y, 2)
          }
          await assertWorkspaceTab(cdp, op.id, `chaos[${i}] ${op.kind}->${op.id}`)
        }

        // Verify native GPU compound clip thumbnails actually rendered in the Media Library DOM
        const compoundThumbStats = await waitFor('2 loaded compound clip thumbnails', () =>
          cdp.evalValue(`(() => {
            const imgs = Array.from(document.querySelectorAll('[data-composition-id] img')).filter((img) =>
              String(img.src || '').startsWith('blob:') && img.complete && img.naturalWidth > 0 && img.naturalHeight > 0
            );
            return imgs.length >= 2
              ? imgs.slice(0, 4).map((i) => ({
                  id: i.closest('[data-composition-id]')?.getAttribute('data-composition-id'),
                  w: i.naturalWidth,
                  h: i.naturalHeight,
                }))
              : null;
          })()`),
          10000,
        )

        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(150)
        await clickButtonByText(cdp, '^Swap$', 'Edit Swap 640x360 -> 360x640')
        await waitFor('Edit meta 360x640', async () => {
          const s = await getSessionSummary(cdp)
          return s.metaWidth === 360 && s.metaHeight === 640 ? s : null
        })

        const compRectForSwap = await waitFor('comp-wrap-1 for Motion swap', () =>
          cdp.evalValue(`(() => {
            const el = document.querySelector('[data-item-id="comp-wrap-1"]');
            if (!el) return null;
            el.scrollIntoView({ block: 'center', inline: 'center' });
            const r = el.getBoundingClientRect();
            return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(compRectForSwap.x, compRectForSwap.y, 2)
        await assertWorkspaceTab(cdp, 'motion', 'enter Motion for swap')
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(150)
        await clickButtonByText(cdp, '^Swap$', 'Motion Swap 640x360 -> 360x640')
        const afterMotionVertical = await waitFor('Motion comp + root wrapper synced to 360x640', async () => {
          const s = await getSessionSummary(cdp)
          return s.c1Width === 360 &&
            s.c1Height === 640 &&
            s.w1CompWidth === 360 &&
            s.w1CompHeight === 640 &&
            s.w1TrWidth === 360 &&
            s.w1TrHeight === 640
            ? s
            : null
        })
        const motionVerticalViewport = await waitFor('Motion vertical preview portrait & non-black', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp && vp.height > vp.width && vp.nonBlackPct >= 40 ? vp : null
        })

        await clickTestId(cdp, 'workspace-tab-edit')
        await assertWorkspaceTab(cdp, 'edit', 'back to Edit for landscape swap')
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(150)
        await clickButtonByText(cdp, '^Swap$', 'Edit Swap 360x640 -> 640x360')
        await waitFor('Edit meta back to 640x360', async () => {
          const s = await getSessionSummary(cdp)
          return s.metaWidth === 640 && s.metaHeight === 360 ? s : null
        })

        await clickTestId(cdp, 'workspace-tab-motion')
        await assertWorkspaceTab(cdp, 'motion', 'back to Motion for Match Project')
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(150)
        await clickButtonByText(cdp, '^Match Project$', 'Motion Match Project 360x640 -> 640x360')
        const afterMotionMatch = await waitFor('Motion Match Project synced comp + root wrapper to 640x360', async () => {
          const s = await getSessionSummary(cdp)
          return s.c1Width === 640 &&
            s.c1Height === 360 &&
            s.w1CompWidth === 640 &&
            s.w1CompHeight === 360 &&
            s.w1TrWidth === 640 &&
            s.w1TrHeight === 360
            ? s
            : null
        })

        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('Motion undo reverted comp + wrapper to 360x640', async () => {
          const s = await getSessionSummary(cdp)
          return s.c1Width === 360 && s.w1CompWidth === 360 && s.w1TrWidth === 360 ? s : null
        })
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD | 8 })
        await waitFor('Motion redo restored comp + wrapper to 640x360', async () => {
          const s = await getSessionSummary(cdp)
          return s.c1Width === 640 && s.w1CompWidth === 640 && s.w1TrWidth === 640 ? s : null
        })

        await clickTestId(cdp, 'motion-in-main-badge')
        await assertWorkspaceTab(cdp, 'edit', 'back to Edit after swap cycle')

        // Phase 3: Time Remapping + Speed Curve + Motion Blur + Crop/LayerStyle + Live Speed Shrink + Undo/Redo Storm
        await cdp.evalValue(`(async () => {
          await window.__m3Dispatch({ op: 'setTimeRemap', item_id: 'comp-wrap-remap', enabled: true, seconds: 2.5 });
          await window.__m3Dispatch({ op: 'setKeyframe', item_id: 'comp-wrap-remap', property: 'timeRemap', frame: 0, value: 2.5, easing: 'linear' });
          await window.__m3Dispatch({ op: 'setKeyframe', item_id: 'comp-wrap-remap', property: 'timeRemap', frame: 45, value: 0.5, easing: 'linear' });
          await window.__m3Dispatch({ op: 'setKeyframe', item_id: 'comp-wrap-remap', property: 'timeRemap', frame: 89, value: 0.0, easing: 'linear' });
          await window.__m3Dispatch({
            op: 'setSpeedCurve',
            item_id: 'v-main-a',
            keys: [
              { frame: 0, speed: 1.5, ease: 'smooth' },
              { frame: 30, speed: 0.65, ease: 'smooth' },
              { frame: 59, speed: 1.5, ease: 'linear' },
            ],
          });
          await window.__m3Dispatch({
            op: 'setMotionBlur',
            item_id: 'v-main-a',
            motion_blur: { shutterDegrees: 180, smoothSlowMotion: 'optical-flow', flowDetail: 'normal', flowEdges: 'nearest' },
          });
          await window.__m3Dispatch({
            op: 'setCrop',
            item_id: 'shape-t1',
            crop: { left: 0.05, right: 0.05, top: 0.05, bottom: 0.05, softness: 0.0 },
          });
          await window.__m3Dispatch({
            op: 'addEffect',
            item_id: 'comp-wrap-1',
            effect_id: 'fx-wrap-sat-live',
            kind: 'gpu-saturation',
            params: { amount: 1.15 },
          });
          await window.__m3Dispatch({
            op: 'setBlendMode',
            item_id: 'shape-t3',
            blend_mode: 2,
          });
          await window.__m3Dispatch({
            op: 'addLayerStyle',
            item_id: 'text-t0',
            style_id: 'style-text-shadow',
            kind: 'dropShadow',
          });
        })()`)
        await waitFor('Time Remap + SpeedCurve + MotionBlur + Crop + Effect committed', async () => {
          const s = await getSessionSummary(cdp)
          return s.w2TimeRemap !== null ? s : null
        })

        const revBeforeSplit = (await getSessionSummary(cdp)).rev
        await cdp.evalValue(`(async () => {
          await window.__m3Dispatch({
            op: 'splitItems',
            cuts: [{ itemId: 'shape-t2', frame: 35, newItemId: 'shape-t2-right' }],
          });
        })()`)
        await waitFor('Split created right half', async () => {
          const s = await getSessionSummary(cdp)
          return s.rev > revBeforeSplit && s.itemCount === 41 ? s : null
        })
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('Undo merged split back to 40 items', async () => {
          const s = await getSessionSummary(cdp)
          return s.itemCount === 40 ? s : null
        })

        await cdp.evalValue(`window.__m3Seek?.(115)`)
        await sleep(200)
        await cdp.evalValue(`(async () => {
          await window.__m3Dispatch({
            op: 'rateStretch',
            targets: [{ item_id: 'v-main-b', new_from: 60, new_duration: 30, new_speed: 2.0, linked_companion_ids: [] }],
            ripple_mode: 'none',
          });
        })()`)
        await waitFor('v-main-b shrunk to 30 frames (total 90) at 2x', async () => {
          const s = await getSessionSummary(cdp)
          return s.vbDuration === 30 && s.vbSpeed === 2 ? s : null
        })
        await sleep(150)
        await cdp.evalValue(`(async () => {
          await window.__m3Dispatch({
            op: 'rateStretch',
            targets: [{ item_id: 'v-main-b', new_from: 60, new_duration: 15, new_speed: 4.0, linked_companion_ids: [] }],
            ripple_mode: 'none',
          });
        })()`)
        await waitFor('v-main-b shrunk to 15 frames (total 75) at 4x', async () => {
          const s = await getSessionSummary(cdp)
          return s.vbDuration === 15 && s.vbSpeed === 4 ? s : null
        })
        await sleep(150)
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await sleep(120)
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('v-main-b restored to 60 frames after 2x undo', async () => {
          const s = await getSessionSummary(cdp)
          return s.vbDuration === 60 ? s : null
        })

        await cdp.evalValue(`window.__m3Seek?.(5)`)
        await sleep(150)
        const readVisibleFrame = async () =>
          cdp.evalValue(`(() => {
            const text = document.body.innerText || '';
            const m = text.match(/(\\d{2}):(\\d{2}):(\\d{2})(?::(\\d{2}))?\\s*\\/\\s*\\d{2}:\\d{2}:\\d{2}/);
            if (!m) return null;
            if (m[4] !== undefined) {
              return (Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3])) * 30 + Number(m[4]);
            }
            return (Number(m[1]) * 60 + Number(m[2])) * 30 + Number(m[3]);
          })()`)
        const frameBeforePlay = await waitFor('visible timecode at frame 5', async () => {
          const f = await readVisibleFrame()
          return f === 5 ? f : null
        })
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(650)
        await cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
        await sleep(150)
        const frameAfterPlay = await readVisibleFrame()
        if (frameAfterPlay === null || frameAfterPlay <= frameBeforePlay) {
          throw new Error(`Live playback did not advance: before=${frameBeforePlay}, after=${frameAfterPlay}`)
        }

        await cdp.keyChord({ key: 's', code: 'KeyS', keyCode: 83, modifiers: CMD_MOD })
        const savedSummary = await getSessionSummary(cdp)
        await waitFor('Saved project.json matches session revision', () => {
          if (!fs.existsSync(projectSavePath)) return false
          try {
            const disk = JSON.parse(fs.readFileSync(projectSavePath, 'utf8'))
            return disk.revision >= savedSummary.rev
          } catch {
            return false
          }
        })

        // Phase 4: Authoritative Pixel-Parity Verification (Live Electron GPU Preview vs Offline Rust editor render)
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(200)
        const testFrames = [8, 32, 58, 82]
        const parityResults = []
        const liveGridByFrame = {}
        for (const frame of testFrames) {
          await cdp.evalValue(`window.__m3Seek?.(${frame})`)
          await sleep(450)
          const liveGrid = await sampleLivePreviewAtGrid(cdp, SAMPLE_GRID)
          const directSample = await cdp.evalValue(`window.__m3Sample ? window.__m3Sample(${JSON.stringify(SAMPLE_GRID)}) : null`)
          liveGridByFrame[frame] = liveGrid
          const refPng = path.join(outDir, `ref-frame-${frame}.png`)
          execFileSync(
            editorCli,
            ['render', projectSavePath, '--frame', String(frame), '--out', refPng, '--media', `clip0=${fixtureCopy}`],
            { env: runtimeEnv(process.env), stdio: 'pipe' },
          )
          const refGrid = await samplePngAtGrid(cdp, refPng, SAMPLE_GRID)
          const metrics = compareSampleGrids(liveGrid, refGrid)
          const directMetrics = directSample?.values
            ? compareSampleGrids(directSample.values, refGrid)
            : null
          parityResults.push({
            frame,
            ...metrics,
            ...(directMetrics ? { directMeanAbsDiff: directMetrics.meanAbsDiff } : {}),
          })
          await cdp.capturePng(`live-frame-${frame}.png`)
        }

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
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, savedSummary.rev)
        await cdp.evalValue(`window.__m3Seek?.(32)`)
        await sleep(450)
        const reloadedLive = await sampleLivePreviewAtGrid(cdp, SAMPLE_GRID)
        const reloadedDirect = await cdp.evalValue(
          `window.__m3Sample ? window.__m3Sample(${JSON.stringify(SAMPLE_GRID)}) : null`,
        )
        const ref32 = await samplePngAtGrid(cdp, path.join(outDir, 'ref-frame-32.png'), SAMPLE_GRID)
        const postReloadParity = {
          ...compareSampleGrids(reloadedLive, ref32),
          ...(reloadedDirect?.values
            ? { directMeanAbsDiff: compareSampleGrids(reloadedDirect.values, ref32).meanAbsDiff }
            : {}),
        }

        const motionDiff8vs32 = compareSampleGrids(liveGridByFrame[8], liveGridByFrame[32]).meanAbsDiff
        const motionDiff32vs82 = compareSampleGrids(liveGridByFrame[32], liveGridByFrame[82]).meanAbsDiff
        const finalViewport = await measurePreviewViewport(cdp)

        return {
          trackCount: savedSummary.trackCount,
          itemCount: savedSummary.itemCount,
          colorViewport,
          motionVerticalViewport,
          playbackAdvance: { before: frameBeforePlay, after: frameAfterPlay },
          compoundThumbStats,
          afterMotionVertical,
          afterMotionMatch,
          parityResults,
          postReloadParity,
          motionDiff8vs32,
          motionDiff32vs82,
          finalViewport,
        }
      },
    })

    const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')
    const events = readLiveLogEvents(liveLogPath)
    const commandErrors = events.filter((e) => e.ev === 'command.error')
    const producerFails = events.filter((e) => e.ev === 'producer_fail')
    const legacyThumbWarns = events.filter(
      (e) =>
        e.ev === 'console' &&
        String(e.d?.message ?? '').includes('Legacy browser canvas render orchestrator'),
    )

    const parityOk =
      session.result.parityResults.every(
        (r) =>
          r.meanAbsDiff <= 0.055 &&
          (r.directMeanAbsDiff === undefined || r.directMeanAbsDiff <= 0.04) &&
          r.nonBlackPoints >= 15,
      ) &&
      session.result.postReloadParity !== null &&
      session.result.postReloadParity.meanAbsDiff <= 0.055 &&
      (session.result.postReloadParity.directMeanAbsDiff === undefined ||
        session.result.postReloadParity.directMeanAbsDiff <= 0.04) &&
      session.result.postReloadParity.nonBlackPoints >= 15
    const thumbsOk =
      Array.isArray(session.result.compoundThumbStats) &&
      session.result.compoundThumbStats.length >= 2
    const framesDistinct =
      session.result.motionDiff8vs32 > 0.01 && session.result.motionDiff32vs82 > 0.01
    const cleanHost =
      session.exitCode === 0 &&
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.exceptions.length === 0 &&
      commandErrors.length === 0 &&
      producerFails.length === 0 &&
      legacyThumbWarns.length === 0

    const viewportsOk =
      session.result.colorViewport.nonBlackPct >= 50 &&
      session.result.motionVerticalViewport.height > session.result.motionVerticalViewport.width &&
      session.result.motionVerticalViewport.nonBlackPct >= 40 &&
      session.result.finalViewport.width > session.result.finalViewport.height &&
      session.result.finalViewport.nonBlackPct >= 80 &&
      session.result.playbackAdvance.after > session.result.playbackAdvance.before

    const summary = {
      passed: Boolean(parityOk && thumbsOk && framesDistinct && viewportsOk && cleanHost),
      cleanHost,
      parityOk,
      thumbsOk,
      framesDistinct,
      viewportsOk,
      commandErrorCount: commandErrors.length,
      producerFailCount: producerFails.length,
      legacyThumbWarnCount: legacyThumbWarns.length,
      leaked: session.leaked,
      exitCode: session.exitCode,
      ...session.result,
    }
    fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2))
    console.log(JSON.stringify(summary, null, 2))
    if (!summary.passed) {
      if (commandErrors.length > 0) console.error('commandErrors:', commandErrors)
      if (legacyThumbWarns.length > 0) console.error('legacyThumbWarns:', legacyThumbWarns)
      process.exitCode = 1
    }
  } finally {
    fs.rmSync(scratchDir, { recursive: true, force: true })
  }
}

await main()
