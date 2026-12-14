#!/usr/bin/env node
// Usage: node desktop/scripts/live-compose-keyframes.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  measurePreviewViewport,
  openProjectFromDashboard,
  readLiveLogEvents,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const PROJECT_ID = 'live-compose-keyframes'
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const CMD_MOD = process.platform === 'darwin' ? 4 : 2

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-live-compose-kf-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

function seedComposeWorkspace(workspaceDir, fixtureCopy) {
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
        projects: [{ id: PROJECT_ID, name: 'Live Compose Keyframes', updatedAt: now }],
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
    JSON.stringify(
      {
        schemaVersion: '2.1',
        id: PROJECT_ID,
        name: 'Live Compose Keyframes',
        createdAt: now,
        updatedAt: now,
        duration: 3,
        metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#000000' },
        media: { clip0: fixtureCopy },
        timeline: {
          tracks: [
            {
              id: 't-video',
              name: 'V1',
              kind: 'video',
              height: 60,
              locked: false,
              visible: true,
              muted: false,
              solo: false,
              order: 0,
            },
          ],
          items: [
            {
              id: 'v0',
              type: 'video',
              trackId: 't-video',
              from: 0,
              durationInFrames: 90,
              label: 'Clip 1',
              mediaId: 'clip0',
              sourceWidth: 256,
              sourceHeight: 144,
              sourceFps: 30,
              sourceStart: 0,
              sourceEnd: 90,
              sourceDuration: 90,
              embeddedAudioMuted: true,
              volume: -60,
              transform: {
                x: 0,
                y: 0,
                width: 640,
                height: 360,
                rotation: 0,
                opacity: 1,
                aspectRatioLocked: true,
              },
            },
          ],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      },
      null,
      2,
    ),
  )
}

async function getSessionState(cdp) {
  return cdp.evalValue(`(async () => {
    const rev = await window.editorHost.session.revision();
    const doc = JSON.parse(await window.editorHost.session.projectJson());
    const rootItems = doc.timeline?.items ?? [];
    const comps = doc.timeline?.compositions ?? [];
    const domItemIds = Array.from(document.querySelectorAll('[data-item-id]')).map((el) =>
      el.getAttribute('data-item-id'),
    );
    const compKeyframes = comps.flatMap((c) => c.keyframes ?? []);
    const rootKeyframes = doc.timeline?.keyframes ?? [];
    const firstComp = comps[0] ?? null;
    const innerVideo = firstComp?.items?.find((i) => i.type === 'video') ?? null;
    const rootComp = rootItems.find((i) => i.type === 'composition') ?? null;
    return {
      rev,
      metaWidth: doc.metadata?.width ?? null,
      metaHeight: doc.metadata?.height ?? null,
      rootItemIds: rootItems.map((i) => i.id),
      rootItemTypes: rootItems.map((i) => i.type),
      compIds: comps.map((c) => c.id),
      compCount: comps.length,
      compDuration: firstComp?.durationInFrames ?? null,
      innerVideoId: innerVideo?.id ?? null,
      innerVideoSpeed: innerVideo?.speed ?? null,
      innerVideoDuration: innerVideo?.durationInFrames ?? null,
      rootCompId: rootComp?.id ?? null,
      rootCompDuration: rootComp?.durationInFrames ?? null,
      domItemIds,
      rootKeyframes,
      compKeyframes,
    };
  })()`)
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

async function readSpeedSliderText(cdp) {
  return waitFor('video-speed-slider visible', () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector('[data-testid="video-speed-slider"]');
      if (!el) return null;
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2, text: (el.textContent || '').trim() } : null;
    })()`),
  )
}

async function setSpeedSliderValue(cdp, text) {
  const slider = await readSpeedSliderText(cdp)
  await cdp.click(slider.x, slider.y, 1)
  await waitFor('video-speed-slider inline input', () =>
    cdp.evalValue(`Boolean(document.querySelector('[data-testid="video-speed-slider"] input'))`),
  )
  await cdp.send('Input.insertText', { text })
  await sleep(60)
  await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
}

async function findDopesheetInput(cdp, labelPattern) {
  return waitFor(`dopesheet input matching ${labelPattern}`, () =>
    cdp.evalValue(`(() => {
      const inputs = Array.from(document.querySelectorAll('input[aria-label]'));
      const re = new RegExp(${JSON.stringify(labelPattern)}, 'i');
      const el = inputs.find((i) => !i.disabled && re.test(i.getAttribute('aria-label') || ''));
      if (!el) return null;
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0
        ? { x: r.left + r.width / 2, y: r.top + r.height / 2, value: el.value, label: el.getAttribute('aria-label') }
        : null;
    })()`),
  )
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  assertBuiltArtifacts()

  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-compose-kf-'))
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
    seedComposeWorkspace(workspaceDir, fixtureCopy)

    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')
    const journalPath = path.join(workspaceDir, 'projects', PROJECT_ID, 'session.journal.ndjson')

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        const initialViewport = await measurePreviewViewport(cdp)
        const initialState = await getSessionState(cdp)
        await cdp.capturePng('01-edit-initial.png')

        await clickTestId(cdp, 'workspace-tab-motion')
        await clickTestId(cdp, 'motion-empty-animate-clip')
        const afterCompound = await waitFor('Composite composition created in Rust session', async () => {
          const s = await getSessionState(cdp)
          return s.compCount === 1 && s.rev > initialState.rev ? s : null
        })
        await sleep(350)
        const composeInitialViewport = await measurePreviewViewport(cdp)
        await cdp.capturePng('02-compose-entered.png')

        const expandBtn = await waitFor('Compose layer expand button', () =>
          cdp.evalValue(`(() => {
            const cell = document.querySelector('[data-testid^="motion-layer-name-cell-"]');
            if (!cell) return null;
            const btn = cell.querySelector('button[aria-label*="Expand"], button[aria-label*="expand"], button[aria-label*="Espandi"]');
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(expandBtn.x, expandBtn.y, 1)
        await sleep(250)

        const opacityAlreadyVisible = await cdp.evalValue(
          `Boolean(document.querySelector('input[aria-label*="Opacity" i]'))`,
        )
        if (!opacityAlreadyVisible) {
          const transformBtn = await waitFor('Transform group toggle', () =>
            cdp.evalValue(`(() => {
              const btns = Array.from(document.querySelectorAll('button'));
              const btn = btns.find((b) => /^\\s*Transform\\s*$/i.test(b.textContent || '') || /Transform/i.test(b.getAttribute('aria-label') || ''));
              if (!btn) return null;
              const r = btn.getBoundingClientRect();
              return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
            })()`),
          )
          await cdp.click(transformBtn.x, transformBtn.y, 1)
          await sleep(200)
        }

        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(150)
        const beforeOpacityViewport = await measurePreviewViewport(cdp)
        const opacityInput0 = await findDopesheetInput(cdp, 'Opacity')
        await cdp.drag(opacityInput0.x, opacityInput0.y, opacityInput0.x - 160, opacityInput0.y, 10)
        const afterOpacity0 = await waitFor(
          'Opacity scrub at frame 0 committed to Rust session',
          async () => {
            const s = await getSessionState(cdp)
            return s.rev > afterCompound.rev ? s : null
          },
          6000,
        )
        await sleep(250)
        const dimmedViewport0 = await measurePreviewViewport(cdp)
        await cdp.capturePng('03-compose-opacity-scrub-f0.png')

        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(200)
        const opacityInput20 = await findDopesheetInput(cdp, 'Opacity')
        await cdp.drag(opacityInput20.x, opacityInput20.y, opacityInput20.x + 160, opacityInput20.y, 10)
        const afterOpacity20 = await waitFor(
          'Opacity scrub at frame 20 committed to Rust session',
          async () => {
            const s = await getSessionState(cdp)
            return s.rev > afterOpacity0.rev ? s : null
          },
          6000,
        )
        await sleep(250)
        const brightViewport20 = await measurePreviewViewport(cdp)

        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(250)
        const verifyViewport0 = await measurePreviewViewport(cdp)

        let afterAnchorRev = afterOpacity20.rev
        const anchorInput = await cdp.evalValue(`(() => {
          const inputs = Array.from(document.querySelectorAll('input[aria-label]'));
          const el = inputs.find((i) => !i.disabled && /Anchor/i.test(i.getAttribute('aria-label') || ''));
          if (!el) return null;
          el.scrollIntoView({ block: 'center', inline: 'center' });
          const r = el.getBoundingClientRect();
          return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
        })()`)
        if (anchorInput) {
          await cdp.drag(anchorInput.x, anchorInput.y, anchorInput.x + 60, anchorInput.y, 8)
          const afterAnchor = await waitFor(
            'Anchor scrub committed to Rust session',
            async () => {
              const s = await getSessionState(cdp)
              return s.rev > afterOpacity20.rev ? s : null
            },
            6000,
          )
          afterAnchorRev = afterAnchor.rev
        }

        await cdp.evalValue(`window.__m3Seek?.(42)`)
        await sleep(150)
        await clickTestId(cdp, 'workspace-tab-edit')
        await sleep(300)
        const editFrameAfterMotionSwitch = await cdp.evalValue(`window.__m3Playhead?.() ?? -1`)
        await cdp.evalValue(`window.__m3Seek?.(18)`)
        await sleep(150)
        await clickTestId(cdp, 'workspace-tab-motion')
        await sleep(300)
        const motionFrameAfterEditSwitch = await cdp.evalValue(`window.__m3Playhead?.() ?? -1`)

        const beforeSpeedState = await getSessionState(cdp)
        await cdp.evalValue(`window.__m3Select?.([${JSON.stringify(beforeSpeedState.innerVideoId)}])`)
        await clickTestId(cdp, 'clip-tab-transform')
        await setSpeedSliderValue(cdp, '1.5')
        const afterMotionSpeed = await waitFor(
          'Motion speed 1.5x synced inner clip, comp duration, and root wrapper',
          async () => {
            const s = await getSessionState(cdp)
            return s.rev > beforeSpeedState.rev &&
              s.innerVideoSpeed === 1.5 &&
              s.compDuration === 60 &&
              s.rootCompDuration === 60
              ? s
              : null
          },
          6000,
        )

        await clickTestId(cdp, 'workspace-tab-edit')
        await sleep(250)
        await cdp.evalValue(`window.__m3Select?.([${JSON.stringify(afterMotionSpeed.rootCompId)}])`)
        await clickTestId(cdp, 'clip-tab-transform')
        const editSpeedDisplayAfterMotion = (await readSpeedSliderText(cdp)).text

        await setSpeedSliderValue(cdp, '2')
        const afterEditSpeed = await waitFor(
          'Edit speed 2.0x synced inner clip, comp duration, and root wrapper',
          async () => {
            const s = await getSessionState(cdp)
            return s.rev > afterMotionSpeed.rev &&
              s.innerVideoSpeed === 2 &&
              s.compDuration === 45 &&
              s.rootCompDuration === 45
              ? s
              : null
          },
          6000,
        )

        await clickTestId(cdp, 'workspace-tab-motion')
        await sleep(250)
        await cdp.evalValue(`window.__m3Select?.([${JSON.stringify(afterEditSpeed.innerVideoId)}])`)
        await clickTestId(cdp, 'clip-tab-transform')
        const motionSpeedDisplayAfterEdit = (await readSpeedSliderText(cdp)).text

        await clickTestId(cdp, 'workspace-tab-edit')
        await sleep(250)
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        const afterEditSpeedUndo = await waitFor(
          'Edit undo reverted cross-scope speed change back to 1.5x and 60 frames',
          async () => {
            const s = await getSessionState(cdp)
            return s.innerVideoSpeed === 1.5 && s.compDuration === 60 && s.rootCompDuration === 60
              ? s
              : null
          },
          6000,
        )

        const mainBreadcrumb = await cdp.evalValue(`(() => {
          const btns = Array.from(document.querySelectorAll('button'));
          const btn = btns.find((b) => /Main Timeline|Timeline principale/i.test(b.textContent || ''));
          if (!btn) return null;
          const r = btn.getBoundingClientRect();
          return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
        })()`)
        if (mainBreadcrumb) {
          await cdp.click(mainBreadcrumb.x, mainBreadcrumb.y, 1)
          await sleep(250)
        }

        for (let i = 0; i < 6; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
          await sleep(160)
        }
        const afterUndoState = await waitFor(
          'Undo removed Compound Clip and synced UI DOM with Rust',
          async () => {
            const s = await getSessionState(cdp)
            return s.compCount === 0 &&
              s.rootItemIds.includes('v0') &&
              s.domItemIds.includes('v0')
              ? s
              : null
          },
          6000,
        )
        await cdp.capturePng('04-edit-after-undo-storm.png')

        const postUndoEditViewport = await measurePreviewViewport(cdp)
        await clickTestId(cdp, 'workspace-tab-motion')
        await sleep(350)
        const hasEmptyAnimateBtn = await cdp.evalValue(
          `Boolean(document.querySelector('[data-testid="motion-empty-animate-clip"]'))`,
        )
        if (hasEmptyAnimateBtn) {
          await clickTestId(cdp, 'motion-empty-animate-clip')
          await sleep(350)
        }
        const postUndoMotionViewport = await measurePreviewViewport(cdp)
        await cdp.capturePng('05-motion-after-undo-nonblack.png')

        await clickTestId(cdp, 'workspace-tab-edit')
        await sleep(250)
        await cdp.evalValue(`window.__m3Select?.([])`)
        await sleep(150)
        const swapBtn = await waitFor('Canvas Swap button', () =>
          cdp.evalValue(`(() => {
            const btns = Array.from(document.querySelectorAll('button'));
            const btn = btns.find((b) => /^\\s*(Swap|Inverti|Scambia)\\s*$/i.test(b.textContent || ''));
            if (!btn) return null;
            btn.scrollIntoView({ block: 'center', inline: 'center' });
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(swapBtn.x, swapBtn.y, 1)
        const afterCanvasSwap = await waitFor(
          'Project canvas swapped to 360x640 in Rust session',
          async () => {
            const s = await getSessionState(cdp)
            return s.metaWidth === 360 && s.metaHeight === 640 ? s : null
          },
          6000,
        )
        await sleep(650)
        await cdp.evalValue(`window.__m3Seek?.(25)`)
        await sleep(250)
        const canvasSwappedViewport = await measurePreviewViewport(cdp)
        const canvasSwappedContainer = await cdp.evalValue(`(() => {
          const el = document.querySelector('[data-player-container]');
          if (!el) return null;
          const r = el.getBoundingClientRect();
          return { width: Math.round(r.width), height: Math.round(r.height) };
        })()`)
        await cdp.capturePng('06-edit-after-canvas-swap.png')

        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        const afterCanvasUndo = await waitFor(
          'Undo restored project canvas to 640x360 in Rust session',
          async () => {
            const s = await getSessionState(cdp)
            return s.metaWidth === 640 && s.metaHeight === 360 ? s : null
          },
          6000,
        )
        await sleep(650)
        await cdp.evalValue(`window.__m3Seek?.(10)`)
        await sleep(250)
        const canvasUndoViewport = await measurePreviewViewport(cdp)
        const canvasUndoContainer = await cdp.evalValue(`(() => {
          const el = document.querySelector('[data-player-container]');
          if (!el) return null;
          const r = el.getBoundingClientRect();
          return { width: Math.round(r.width), height: Math.round(r.height) };
        })()`)
        await cdp.capturePng('07-edit-after-canvas-undo.png')

        const saveBtn = await waitFor('toolbar Save button', () =>
          cdp.evalValue(`(() => {
            const direct = document.querySelector('button[data-testid="toolbar-save-btn"]');
            const bar = document.querySelector('[role="toolbar"]');
            const btns = bar ? Array.from(bar.querySelectorAll('button')) : [];
            const btn =
              direct ||
              btns.find((b) => /(Save|Salva)/i.test((b.innerText || '') + ' ' + (b.getAttribute('aria-label') || '') + ' ' + (b.getAttribute('data-tooltip') || '')));
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(saveBtn.x, saveBtn.y, 1)
        await waitFor(
          'project saved cleanly with empty journal',
          async () => {
            if (!fs.existsSync(projectSavePath)) return false
            const saved = JSON.parse(fs.readFileSync(projectSavePath, 'utf8'))
            if (saved.schemaVersion !== '2.1') return false
            const status = await cdp.evalValue(
              `window.editorHost.session.checkJournal(${JSON.stringify(journalPath)})`,
            )
            return Boolean(status && status.entryCount === 0 && !status.recoverable)
          },
          8000,
        )

        const liveEvents = readLiveLogEvents(liveLogPath)
        const missingCompErrors = liveEvents.filter(
          (e) =>
            e.ev === 'open.error' &&
            String(e.d?.error ?? e.d?.msg ?? e.d?.message ?? '').includes('is not there'),
        )
        const engineFailures = liveEvents.filter((e) => e.ev === 'engine.failure')
        const producerFails = liveEvents.filter(
          (e) =>
            e.ev === 'stderr' &&
            String(e.d?.line ?? '').includes('producer_fail'),
        )

        return {
          initialViewport,
          composeInitialViewport,
          beforeOpacityViewport,
          dimmedViewport0,
          brightViewport20,
          verifyViewport0,
          afterCompoundRev: afterCompound.rev,
          afterOpacity0Rev: afterOpacity0.rev,
          afterOpacity20Rev: afterOpacity20.rev,
          afterAnchorRev,
          anchorTested: Boolean(anchorInput),
          editFrameAfterMotionSwitch,
          motionFrameAfterEditSwitch,
          editSpeedDisplayAfterMotion,
          motionSpeedDisplayAfterEdit,
          afterMotionSpeedDur: {
            comp: afterMotionSpeed.compDuration,
            root: afterMotionSpeed.rootCompDuration,
            inner: afterMotionSpeed.innerVideoSpeed,
          },
          afterEditSpeedDur: {
            comp: afterEditSpeed.compDuration,
            root: afterEditSpeed.rootCompDuration,
            inner: afterEditSpeed.innerVideoSpeed,
          },
          afterEditSpeedUndoDur: {
            comp: afterEditSpeedUndo.compDuration,
            root: afterEditSpeedUndo.rootCompDuration,
            inner: afterEditSpeedUndo.innerVideoSpeed,
          },
          afterUndoState,
          postUndoEditViewport,
          postUndoMotionViewport,
          afterCanvasSwapMeta: { width: afterCanvasSwap.metaWidth, height: afterCanvasSwap.metaHeight },
          canvasSwappedViewport,
          canvasSwappedContainer,
          afterCanvasUndoMeta: { width: afterCanvasUndo.metaWidth, height: afterCanvasUndo.metaHeight },
          canvasUndoViewport,
          canvasUndoContainer,
          missingCompErrorCount: missingCompErrors.length,
          engineFailureCount: engineFailures.length,
          producerFailCount: producerFails.length,
          firstProducerFail: producerFails[0]?.d?.line ?? null,
        }
      },
    })

    const r = session.result
    const cleanHost =
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.consoleErrors.length === 0 &&
      session.exceptions.length === 0 &&
      session.exitCode === 0
    const initialNonBlack =
      r.initialViewport.nonBlackPct >= 5 && r.initialViewport.lumaStdDev > 1.0
    const composeNonBlack =
      r.composeInitialViewport.nonBlackPct >= 5 && r.composeInitialViewport.lumaStdDev > 1.0
    const opacityAnimatedPixels =
      r.dimmedViewport0.meanLuma < r.beforeOpacityViewport.meanLuma - 10 &&
      r.brightViewport20.meanLuma > r.verifyViewport0.meanLuma + 10
    const postUndoNonBlack =
      r.postUndoMotionViewport.nonBlackPct >= 5 && r.postUndoMotionViewport.lumaStdDev > 1.0
    const playheadSyncedAcrossTabs =
      r.editFrameAfterMotionSwitch === 42 && r.motionFrameAfterEditSwitch === 18
    const speedSyncedAcrossTabs =
      r.editSpeedDisplayAfterMotion === '1.50x' &&
      r.motionSpeedDisplayAfterEdit === '2.00x' &&
      r.afterMotionSpeedDur.comp === 60 &&
      r.afterMotionSpeedDur.root === 60 &&
      r.afterEditSpeedDur.comp === 45 &&
      r.afterEditSpeedDur.root === 45 &&
      r.afterEditSpeedUndoDur.inner === 1.5 &&
      r.afterEditSpeedUndoDur.root === 60
    const canvasSwappedNonBlack =
      r.canvasSwappedViewport.nonBlackPct >= 5 &&
      r.canvasSwappedViewport.lumaStdDev > 1.0 &&
      Boolean(r.canvasSwappedContainer && r.canvasSwappedContainer.width < r.canvasSwappedContainer.height)
    const canvasUndoNonBlack =
      r.canvasUndoViewport.nonBlackPct >= 5 &&
      r.canvasUndoViewport.lumaStdDev > 1.0 &&
      Boolean(r.canvasUndoContainer && r.canvasUndoContainer.width > r.canvasUndoContainer.height)
    const noEngineFailures = r.engineFailureCount === 0 && r.producerFailCount === 0

    const passed =
      cleanHost &&
      initialNonBlack &&
      composeNonBlack &&
      r.afterOpacity0Rev > r.afterCompoundRev &&
      r.afterOpacity20Rev > r.afterOpacity0Rev &&
      opacityAnimatedPixels &&
      playheadSyncedAcrossTabs &&
      speedSyncedAcrossTabs &&
      r.afterUndoState.compCount === 0 &&
      postUndoNonBlack &&
      canvasSwappedNonBlack &&
      canvasUndoNonBlack &&
      noEngineFailures &&
      r.missingCompErrorCount === 0

    const summary = {
      passed,
      outDir,
      cleanHost,
      windowErrorsCount: session.windowErrorsCount,
      consoleErrors: session.consoleErrors,
      exceptions: session.exceptions,
      initialNonBlack,
      composeNonBlack,
      opacityAnimatedPixels,
      lumaBefore: r.beforeOpacityViewport.meanLuma,
      lumaDimmedF0: r.dimmedViewport0.meanLuma,
      lumaBrightF20: r.brightViewport20.meanLuma,
      lumaVerifyF0: r.verifyViewport0.meanLuma,
      playheadSyncedAcrossTabs,
      editFrameAfterMotionSwitch: r.editFrameAfterMotionSwitch,
      motionFrameAfterEditSwitch: r.motionFrameAfterEditSwitch,
      speedSyncedAcrossTabs,
      editSpeedDisplayAfterMotion: r.editSpeedDisplayAfterMotion,
      motionSpeedDisplayAfterEdit: r.motionSpeedDisplayAfterEdit,
      postUndoNonBlack,
      postUndoMotionViewport: r.postUndoMotionViewport,
      canvasSwappedNonBlack,
      canvasSwappedContainer: r.canvasSwappedContainer,
      canvasUndoNonBlack,
      canvasUndoContainer: r.canvasUndoContainer,
      noEngineFailures,
      engineFailureCount: r.engineFailureCount,
      producerFailCount: r.producerFailCount,
      firstProducerFail: r.firstProducerFail,
      missingCompErrorCount: r.missingCompErrorCount,
      anchorTested: r.anchorTested,
    }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify({ summary, session }, null, 2))
    console.log(JSON.stringify(summary, null, 2))
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(scratchDir, { recursive: true, force: true })
  }
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
