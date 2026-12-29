#!/usr/bin/env node
// Usage: node desktop/scripts/e2e-ui-sync-and-presets.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  makeVideoItem,
  parseArgs,
  readDopesheetInput as readDopesheetInputInShell,
  readPropertyInput,
  readPropertySlider,
  setPropertySlider,
} from './e2e-cdp-utils.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  measurePreviewViewport,
  openProjectFromDashboard,
  readLiveLogEvents,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'
import {
  SAMPLE_GRID,
  assertWorkspaceTab,
  expandMotionLayer,
  cleanupScratchDir,
  clickBackToProjects,
  clickTestId,
  compareFrameParity,
  compareSampleGrids,
  dispatchOrThrow,
  sampleDirectPreview,
  saveAndWaitRevision,
  seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const PROJECT_ID = 'e2e-ui-sync-presets'
const COMPOSE_EMPTY_PROJECT_ID = 'e2e-compose-empty'
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

// Switching workspaces can briefly detach the preview while the next surface opens.
async function readPreviewGrid(cdp, previous) {
  return waitFor('fresh live preview sample grid', async () => {
    const values = await sampleDirectPreview(cdp, SAMPLE_GRID)
    if (values?.length !== SAMPLE_GRID.length) return null
    if (previous && compareSampleGrids(values, previous).meanAbsDiff === 0) return null
    return values
  })
}

function buildProject() {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'E2E UI Sync and Presets',
    createdAt: now,
    updatedAt: now,
    duration: 120,
    revision: 1,
    metadata: {
      width: 640,
      height: 360,
      fps: 30,
      backgroundColor: '#10141c',
    },
    timeline: {
      tracks: [
        { id: 'v-main', name: 'V1 Main', height: 56, locked: false, visible: true, muted: false, solo: false, order: 2, items: [] },
        { id: 'v-comp', name: 'V2 Comp', height: 56, locked: false, visible: true, muted: false, solo: false, order: 1, items: [] },
        { id: 'a-main', name: 'A1 Audio', height: 48, locked: false, visible: true, muted: false, solo: false, order: 3, items: [] },
      ],
      items: [
        {
          id: 'v-base',
          type: 'video',
          trackId: 'v-main',
          from: 0,
          durationInFrames: 90,
          label: 'Base Clip',
          mediaId: 'clip0',
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          embeddedAudioMuted: true,
        },
        {
          id: 'comp-wrap-1',
          type: 'composition',
          trackId: 'v-comp',
          from: 60,
          durationInFrames: 60,
          label: 'Motion Clip',
          compositionId: 'comp-1',
          compositionWidth: 640,
          compositionHeight: 360,
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
        },
        {
          id: 'audio-1',
          type: 'audio',
          trackId: 'a-main',
          from: 0,
          durationInFrames: 90,
          label: 'Audio Track',
          mediaId: 'clip0',
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          sourceFps: 30,
          speed: 1,
          volume: -24,
        },
      ],
      transitions: [],
      keyframes: [],
      markers: [],
      compositions: [
        {
          id: 'comp-1',
          name: 'Motion Clip',
          editorKind: 'composite-2d',
          width: 640,
          height: 360,
          fps: 30,
          durationInFrames: 60,
          backgroundColor: '#10141c',
          tracks: [
            { id: 'c1-v1', name: 'Layer 1', height: 48, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
          ],
          items: [
            {
              id: 'comp-v0',
              type: 'video',
              trackId: 'c1-v1',
              from: 0,
              durationInFrames: 60,
              label: 'Inner Video',
              mediaId: 'clip0',
              sourceStart: 0,
              sourceEnd: 60,
              sourceDuration: 90,
              sourceFps: 30,
              speed: 1,
              embeddedAudioMuted: true,
              transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1 },
            },
          ],
          transitions: [],
          keyframes: [
            {
              itemId: 'comp-v0',
              properties: [
                {
                  property: 'opacity',
                  keyframes: [
                    { id: 'ckf-op-0', frame: 0, value: 0.3, easing: 'linear' },
                    { id: 'ckf-op-40', frame: 40, value: 1.0, easing: 'linear' },
                  ],
                },
                {
                  property: 'rotation',
                  keyframes: [
                    { id: 'ckf-rot-0', frame: 0, value: 0, easing: 'linear' },
                    { id: 'ckf-rot-40', frame: 40, value: 60, easing: 'linear' },
                  ],
                },
              ],
            },
          ],
        },
      ],
    },
  }
}

function buildComposeEmptyProject(fixtureCopy) {
  const now = Date.now()
  return {
    schemaVersion: '2.1',
    id: COMPOSE_EMPTY_PROJECT_ID,
    name: 'E2E Compose Empty Bootstrap',
    createdAt: now,
    updatedAt: now,
    duration: 3,
    metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#000000' },
    media: { clip0: fixtureCopy },
    timeline: {
      tracks: [
        { id: 't-video', name: 'V1', kind: 'video', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 },
      ],
      items: [makeVideoItem({ id: 'v0', trackId: 't-video', from: 0, durationInFrames: 90, label: 'Clip 1' })],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
}

async function getComposeSessionSummary(cdp) {
  return cdp.evalValue(`(async () => {
    const rev = await window.editorHost.session.revision();
    const doc = JSON.parse(await window.editorHost.session.projectJson());
    const rootItems = doc.timeline?.items ?? [];
    const comps = doc.timeline?.compositions ?? [];
    const firstComp = comps[0] ?? null;
    const innerVideo = firstComp?.items?.find((i) => i.type === 'video') ?? null;
    const rootComp = rootItems.find((i) => i.type === 'composition') ?? null;
    return {
      rev,
      rootItemIds: rootItems.map((i) => i.id),
      domItemIds: Array.from(document.querySelectorAll('[data-item-id]')).map((el) => el.getAttribute('data-item-id')),
      compCount: comps.length,
      compDuration: firstComp?.durationInFrames ?? null,
      innerVideoId: innerVideo?.id ?? null,
      innerVideoSpeed: innerVideo?.speed ?? null,
      rootCompDuration: rootComp?.durationInFrames ?? null,
    };
  })()`)
}

function readDopesheetInput(cdp, property) {
  return readDopesheetInputInShell(cdp, {
    shellTestId: 'motion-dopesheet-shell-comp-v0',
    property,
  })
}

async function setDopesheetInput(cdp, property, textValue) {
  const input = await readDopesheetInput(cdp, property)
  await cdp.click(input.x, input.y, 1)
  await sleep(60)
  await cdp.evalValue(`document.activeElement?.select?.()`)
  await cdp.send('Input.insertText', { text: String(textValue) })
  await sleep(60)
  await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
  await sleep(180)
}

async function readSpeedSlider(cdp) {
  return waitFor('video-speed-slider visible', () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector('[data-testid="video-speed-slider"]');
      if (!el) return null;
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0
        ? { x: r.left + r.width / 2, y: r.top + r.height / 2, text: (el.textContent || '').trim() }
        : null;
    })()`),
  )
}

async function setSpeedSlider(cdp, text) {
  const slider = await readSpeedSlider(cdp)
  await cdp.click(slider.x, slider.y, 1)
  await waitFor('video-speed-slider inline input', () =>
    cdp.evalValue(`Boolean(document.querySelector('[data-testid="video-speed-slider"] input'))`),
  )
  await cdp.evalValue(`document.activeElement?.select?.()`)
  await cdp.send('Input.insertText', { text: String(text) })
  await sleep(60)
  await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
  await sleep(180)
}

async function clickCardByText(cdp, pattern, label) {
  const rect = await waitFor(`card/button ${label}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(pattern)}, 'i');
      const candidates = Array.from(document.querySelectorAll('button, [role="button"]'));
      const el = candidates.find((b) => {
        if (b.disabled) return false;
        const txt = (b.textContent || '').trim();
        if (!re.test(txt)) return false;
        const r = b.getBoundingClientRect();
        return r.width > 12 && r.height > 12;
      });
      if (!el) return null;
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2, text: (el.textContent || '').trim() };
    })()`),
  )
  await cdp.click(rect.x, rect.y, 1)
  return rect
}

function approx(actual, expected, tol = 2.5) {
  return typeof actual === 'number' && Number.isFinite(actual) && Math.abs(actual - expected) <= tol
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2), 'editor-e2e-ui-sync')
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const editorCli = findEditorCli()
  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-ui-sync-'))
  try {
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(cacheDir, { recursive: true })
    const fixtureCopy = path.join(scratchDir, 'fixture.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    seedSimpleWorkspace(workspaceDir, [buildProject(), buildComposeEmptyProject(fixtureCopy)], [
      { id: 'clip0', filePath: fixtureCopy, fileName: 'fixture.mp4' },
    ])
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')
    const emptyProjectSavePath = path.join(workspaceDir, 'projects', COMPOSE_EMPTY_PROJECT_ID, 'project.json')
    const emptyJournalPath = path.join(workspaceDir, 'projects', COMPOSE_EMPTY_PROJECT_ID, 'session.journal.ndjson')

    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        await cdp.evalValue(`window.__m3Select?.([])`)
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(300)
        const baseDirect = await readPreviewGrid(cdp)

        // Phase 1: Built-in Effect Presets from left Effects sidebar + Color workspace Effects sync
        await clickTestId(cdp, 'sidebar-tab-effects')
        await sleep(200)
        await clickCardByText(cdp, '^CRT$', 'CRT effect preset')
        const afterCrt = await waitFor('CRT adjustment layer added', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const adj = (p?.timeline?.items ?? []).find((i) => i.type === 'adjustment' && (i.effects?.length ?? 0) >= 2);
            return adj ? { id: adj.id, effects: adj.effects.map((e) => e.effect?.gpuEffectType) } : null;
          })()`),
        )
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(300)
        const crtDirect = await readPreviewGrid(cdp, baseDirect)
        const crtPixelDiff = compareSampleGrids(crtDirect, baseDirect).meanAbsDiff

        // Verify Color workspace Effects dock shows the same preset effects on the selected CRT adjustment layer
        await cdp.evalValue(`window.__m3Select?.([${JSON.stringify(afterCrt.id)}])`)
        await cdp.keyChord({ key: '2', code: 'Digit2', keyCode: 50, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'color', 'switch to Color to inspect preset effects')
        const hasCompactEffectsTab = await cdp.evalValue(
          `Boolean(document.querySelector('[data-testid="color-dock-tab-effects"]'))`,
        )
        if (hasCompactEffectsTab) {
          await clickTestId(cdp, 'color-dock-tab-effects')
        }
        await sleep(200)
        const colorDockHasCrtEffects = await waitFor('Color dock displays CRT preset effects', () =>
          cdp.evalValue(`(() => {
            const dock = document.querySelector('[data-testid="effects-section-dock"]') || document.body;
            const txt = dock.innerText || '';
            return /CRT/i.test(txt) && /Grain/i.test(txt);
          })()`),
        )

        // Return to Edit and Undo CRT preset -> pixels must revert to baseline
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'return to Edit after Color preset check')
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('CRT preset undone', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            return !(p?.timeline?.items ?? []).some((i) => i.id === ${JSON.stringify(afterCrt.id)});
          })()`),
        )
        await sleep(250)
        const afterUndoCrtDiff = compareSampleGrids(
          await readPreviewGrid(cdp, crtDirect),
          baseDirect,
        ).meanAbsDiff

        // Phase 2: Built-in Text Style Preset from left Text sidebar
        await clickTestId(cdp, 'sidebar-tab-text')
        await sleep(350)
        const textPresetCard = await waitFor('built-in text style preset card', () =>
          cdp.evalValue(`(() => {
            const buttons = Array.from(document.querySelectorAll('button[draggable="true"]'));
            const presetBtn = buttons.find((b) => {
              if (b.disabled) return false;
              const r = b.getBoundingClientRect();
              if (r.width <= 30 || r.height <= 30 || r.left < 24 || r.left > 480) return false;
              const spans = Array.from(b.querySelectorAll('span'));
              const label = (spans[spans.length - 1]?.textContent || '').trim();
              if (!label || /^add text$/i.test(label)) return false;
              const cx = r.left + r.width / 2;
              const cy = r.top + r.height / 2;
              const topEl = document.elementFromPoint(cx, cy);
              return Boolean(topEl && b.contains(topEl));
            });
            if (!presetBtn) return null;
            const r = presetBtn.getBoundingClientRect();
            const spans = Array.from(presetBtn.querySelectorAll('span'));
            return {
              x: r.left + r.width / 2,
              y: r.top + r.height / 2,
              label: (spans[spans.length - 1]?.textContent || '').trim(),
            };
          })()`),
        )
        const textPresetAdded = Boolean(textPresetCard)
        await cdp.click(textPresetCard.x, textPresetCard.y, 1)
        const addedTextItem = await waitFor(
          `text preset item added to timeline (clicked ${textPresetCard.label})`,
          () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const txt = (p?.timeline?.items ?? []).find((i) => i.type === 'text');
            return txt ? { id: txt.id, text: txt.text, fontSize: txt.fontSize } : null;
          })()`),
        )
        await sleep(250)
        const textPresetDiff = compareSampleGrids(
          await readPreviewGrid(cdp, baseDirect),
          baseDirect,
        ).meanAbsDiff
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        await waitFor('text preset undone', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            return !(p?.timeline?.items ?? []).some((i) => i.id === ${JSON.stringify(addedTextItem.id)});
          })()`),
        )

        // Phase 3: Keyframes + Edit Properties UI scrub reflection + editing ON and BETWEEN keyframes
        await cdp.evalValue(`window.__m3Select?.(['v-base'])`)
        await clickTestId(cdp, 'clip-tab-transform')
        await sleep(120)
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'v-base',
          property: 'opacity',
          frame: 0,
          value: 0.2,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'v-base',
          property: 'opacity',
          frame: 40,
          value: 1.0,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'v-base',
          property: 'rotation',
          frame: 0,
          value: 0,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'v-base',
          property: 'rotation',
          frame: 40,
          value: 80,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'v-base',
          property: 'x',
          frame: 0,
          value: -80,
          easing: 'linear',
        })
        await dispatchOrThrow(cdp, {
          op: 'setKeyframe',
          item_id: 'v-base',
          property: 'x',
          frame: 40,
          value: 80,
          easing: 'linear',
        })

        const readEditPropsAt = async (frame) => {
          await cdp.evalValue(`window.__m3Seek?.(${frame})`)
          await sleep(220)
          const rot = await readPropertySlider(cdp, '^Rotation$')
          const op = await readPropertySlider(cdp, '^Opacity$')
          const posX = await readPropertyInput(cdp, '^Position$', 0)
          const direct = await readPreviewGrid(cdp)
          const meanLuma =
            direct.reduce((s, p) => s + 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2], 0) /
            direct.length
          return {
            frame,
            rotation: rot.num,
            opacity: op.num,
            posX: posX.num,
            meanLuma: Number(meanLuma.toFixed(4)),
            direct,
          }
        }

        const editF0 = await readEditPropsAt(0)
        const editF20 = await readEditPropsAt(20)
        const editF40 = await readEditPropsAt(40)

        // Edit Rotation BETWEEN keyframes at frame 20 via real Edit Properties Sidebar slider
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(160)
        await setPropertySlider(cdp, '^Rotation$', '120')
        const afterEditBetween = await waitFor('Rotation auto-keyframed to 120 at frame 20', async () => {
          const rot = await readPropertySlider(cdp, '^Rotation$')
          const kfVal = await cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const entry = (p?.timeline?.keyframes ?? []).find((k) => k.itemId === 'v-base');
            const lane = (entry?.lanes ?? entry?.properties ?? []).find((pr) => pr.property === 'rotation');
            const kf = (lane?.keyframes ?? []).find((k) => k.frame === 20);
            return kf ? kf.value : null;
          })()`)
          return approx(rot.num, 120, 1) && approx(kfVal, 120, 1) ? { ui: rot.num, rust: kfVal } : null
        })
        await sleep(220)
        const rotEditPixelDiff = compareSampleGrids(
          await readPreviewGrid(cdp, editF20.direct),
          editF20.direct,
        ).meanAbsDiff

        // Edit Opacity ON existing keyframe at frame 0 via real Edit Properties Sidebar slider (20% -> 50%)
        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(160)
        await setPropertySlider(cdp, '^Opacity$', '50')
        const afterEditOnKf = await waitFor('Opacity keyframe at frame 0 updated to 50%', async () => {
          const op = await readPropertySlider(cdp, '^Opacity$')
          const kfInfo = await cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const entry = (p?.timeline?.keyframes ?? []).find((k) => k.itemId === 'v-base');
            const lane = (entry?.lanes ?? entry?.properties ?? []).find((pr) => pr.property === 'opacity');
            const kfs = lane?.keyframes ?? [];
            const k0 = kfs.find((k) => k.frame === 0);
            return { count: kfs.length, v0: k0 ? k0.value : null };
          })()`)
          return approx(op.num, 50, 1) && kfInfo.count === 2 && approx(kfInfo.v0, 0.5, 0.02)
            ? { ui: op.num, rust: kfInfo }
            : null
        })
        const editF20Reinterp = await readEditPropsAt(20)

        // Phase 4: Cross-panel Motion Dopesheet <-> Motion Properties <-> Edit Speed sync
        const compRect = await waitFor('comp-wrap-1 DOM element', () =>
          cdp.evalValue(`(() => {
            const el = document.querySelector('[data-item-id="comp-wrap-1"]');
            if (!el) return null;
            el.scrollIntoView({ block: 'center', inline: 'center' });
            const r = el.getBoundingClientRect();
            return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(compRect.x, compRect.y, 2)
        await assertWorkspaceTab(cdp, 'motion', 'enter Motion via double-click')
        await cdp.evalValue(`window.__m3Select?.(['comp-v0'])`)
        await expandMotionLayer(cdp, 'comp-v0')

        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(220)
        const motionDopeAt20 = {
          opacity: (await readDopesheetInput(cdp, 'Opacity')).num,
          rotation: (await readDopesheetInput(cdp, 'Rotation')).num,
        }
        const motionPropsAt20 = {
          opacity: (await readPropertySlider(cdp, '^Opacity$')).num,
          rotation: (await readPropertySlider(cdp, '^Rotation$')).num,
        }

        // Change Rotation in Motion Properties Sidebar -> Motion Dopesheet MUST reflect 90 immediately
        await setPropertySlider(cdp, '^Rotation$', '90')
        const dopeAfterPropsEdit = await waitFor('Motion Dopesheet reflects Properties rotation=90', async () => {
          const inp = await readDopesheetInput(cdp, 'Rotation')
          return approx(inp.num, 90, 1) ? inp.num : null
        })

        // Change Opacity in Motion Dopesheet (0..1 scale) -> Motion Properties Sidebar MUST reflect 40% immediately
        await setDopesheetInput(cdp, 'Opacity', '0.4')
        const propsAfterDopeEdit = await waitFor('Motion Properties reflects Dopesheet opacity=40', async () => {
          const sl = await readPropertySlider(cdp, '^Opacity$')
          return approx(sl.num, 40, 1) ? sl.num : null
        })

        // Playhead sync across Motion <-> Edit (ported from live-compose-keyframes; comp-wrap-1 starts at root frame 60)
        await cdp.evalValue(`window.__m3Seek?.(42)`)
        await sleep(150)
        await clickTestId(cdp, 'workspace-tab-edit')
        await assertWorkspaceTab(cdp, 'edit', 'Motion->Edit playhead sync')
        const editFrameAfterMotionSwitch = await cdp.evalValue(`window.__m3Playhead?.() ?? -1`)
        await cdp.evalValue(`window.__m3Seek?.(78)`)
        await sleep(150)
        await clickTestId(cdp, 'workspace-tab-motion')
        await assertWorkspaceTab(cdp, 'motion', 'Edit->Motion playhead sync')
        const motionFrameAfterEditSwitch = await cdp.evalValue(`window.__m3Playhead?.() ?? -1`)
        await cdp.evalValue(`window.__m3Select?.(['comp-v0'])`)

        // Bidirectional Speed UI + exact Rust duration sync + Edit Undo cross-scope revert
        await setSpeedSlider(cdp, '1.5')
        const afterMotionSpeed = await waitFor(
          'Motion speed 1.5x synced inner clip, comp duration=40, and root wrapper=40',
          async () => {
            const s = await getComposeSessionSummary(cdp)
            return s.innerVideoSpeed === 1.5 && s.compDuration === 40 && s.rootCompDuration === 40 ? s : null
          },
          6000,
        )
        await waitFor('Motion speed 1.50x', async () => {
          const s = await readSpeedSlider(cdp)
          return /1\.50x/i.test(s.text) ? s.text : null
        })
        await clickTestId(cdp, 'workspace-tab-edit')
        await assertWorkspaceTab(cdp, 'edit', 'back to Edit to check synced speed')
        await cdp.evalValue(`window.__m3Select?.(['comp-wrap-1'])`)
        const editSpeedSynced = await waitFor('Edit speed reflects Motion 1.50x', async () => {
          const s = await readSpeedSlider(cdp)
          return /1\.50x/i.test(s.text) ? s.text : null
        })
        await setSpeedSlider(cdp, '2')
        const afterEditSpeed = await waitFor(
          'Edit speed 2.0x synced inner clip, comp duration=30, and root wrapper=30',
          async () => {
            const s = await getComposeSessionSummary(cdp)
            return s.rev > afterMotionSpeed.rev &&
              s.innerVideoSpeed === 2 &&
              s.compDuration === 30 &&
              s.rootCompDuration === 30
              ? s
              : null
          },
          6000,
        )
        await clickTestId(cdp, 'workspace-tab-motion')
        await assertWorkspaceTab(cdp, 'motion', 'back to Motion to check Edit 2.00x speed')
        await cdp.evalValue(`window.__m3Select?.(['comp-v0'])`)
        const motionSpeedSynced = await waitFor('Motion speed reflects Edit 2.00x', async () => {
          const s = await readSpeedSlider(cdp)
          return /2\.00x/i.test(s.text) ? s.text : null
        })
        await clickTestId(cdp, 'workspace-tab-edit')
        await assertWorkspaceTab(cdp, 'edit', 'back to Edit to test cross-scope speed undo')
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
        const afterEditSpeedUndo = await waitFor(
          'Edit undo reverted cross-scope speed back to 1.5x and 40 frames',
          async () => {
            const s = await getComposeSessionSummary(cdp)
            return s.innerVideoSpeed === 1.5 && s.compDuration === 40 && s.rootCompDuration === 40 ? s : null
          },
          6000,
        )
        await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD | 8 })
        await waitFor('Redo restored 2.0x speed', async () => {
          const s = await getComposeSessionSummary(cdp)
          return s.innerVideoSpeed === 2 && s.compDuration === 30 ? s : null
        })

        // Phase 5: Audio Mixer <-> Edit Timeline Mute Sync
        await cdp.keyChord({ key: '4', code: 'Digit4', keyCode: 52, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'audio', 'switch to Audio mixer')
        const muteClicked = await waitFor('Audio mixer M button for a-main', () =>
          cdp.evalValue(`(() => {
            const strip = document.querySelector('[data-mixer-strip="a-main"]');
            if (!strip) return null;
            const btns = Array.from(strip.querySelectorAll('button'));
            const mBtn = btns.find((b) => /^M$/i.test((b.textContent || '').trim()));
            if (!mBtn) return null;
            mBtn.scrollIntoView({ block: 'center', inline: 'center' });
            const r = mBtn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(muteClicked.x, muteClicked.y, 1)
        const audioMutedInRust = await waitFor('a-main muted in Rust session', () =>
          cdp.evalValue(`(async () => {
            const p = JSON.parse(await window.editorHost.session.projectJson());
            const t = (p?.timeline?.tracks ?? []).find((x) => x.id === 'a-main');
            return t?.muted === true ? true : null;
          })()`),
        )
        const mixerShowsMuted = await waitFor('Audio mixer a-main M button aria-pressed=true', () =>
          cdp.evalValue(`(() => {
            const strip = document.querySelector('[data-mixer-strip="a-main"]');
            const mBtn = strip && Array.from(strip.querySelectorAll('button')).find((b) => /^M$/i.test((b.textContent || '').trim()));
            return mBtn?.getAttribute('aria-pressed') === 'true' ? true : null;
          })()`),
        )
        await cdp.keyChord({ key: '1', code: 'Digit1', keyCode: 49, modifiers: ALT_MOD })
        await assertWorkspaceTab(cdp, 'edit', 'back to Edit after Audio mute')
        await sleep(150)

        // Phase 6: Save -> Reload -> verify BOTH UI keyframe readouts AND pixel parity survive reload
        const revBeforeSave = await cdp.evalValue(`(async () => await window.editorHost.session.revision())()`)
        await saveAndWaitRevision(cdp, projectSavePath, revBeforeSave, CMD_MOD)
        await verifyProjectCoherence(cdp, projectSavePath, { metaWidth: 640, metaHeight: 360 })
        const mediaArgs = [`clip0=${fixtureCopy}`]
        const preReloadParity = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'uisync-20-pre',
        })
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, revBeforeSave)
        await verifyProjectCoherence(cdp, projectSavePath, { metaWidth: 640, metaHeight: 360 })
        await cdp.evalValue(`window.__m3Select?.(['v-base'])`)
        const reloadedEditF20 = await readEditPropsAt(20)
        const postReloadParity = await compareFrameParity({
          cdp,
          editorCli,
          projectSavePath,
          frame: 20,
          outDir,
          mediaArgs,
          tag: 'uisync-20-post',
        })

        // Phase 7 (ported from live-compose-keyframes): Empty Motion bootstrap -> Dopesheet mouse-drag Opacity+Anchor ->
        // Main Timeline breadcrumb + Undo storm removing Compound Clip -> re-enter non-black -> Toolbar Save + empty journal
        await clickBackToProjects(cdp)
        await openProjectFromDashboard(cdp, COMPOSE_EMPTY_PROJECT_ID)
        await waitForEditorReady(cdp, liveLogPath, 1)
        const emptyInitial = await getComposeSessionSummary(cdp)
        await clickTestId(cdp, 'workspace-tab-motion')
        await clickTestId(cdp, 'motion-empty-animate-clip')
        const afterCompound = await waitFor('Composite composition created via motion-empty-animate-clip', async () => {
          const s = await getComposeSessionSummary(cdp)
          return s.compCount === 1 && s.rev > emptyInitial.rev ? s : null
        })
        await sleep(300)
        const composeInitialViewport = await measurePreviewViewport(cdp)
        await expandMotionLayer(cdp, afterCompound.innerVideoId)
        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(150)
        const beforeOpacityViewport = await measurePreviewViewport(cdp)
        const opDrag0 = await readDopesheetInputInShell(cdp, {
          shellTestId: `motion-dopesheet-shell-${afterCompound.innerVideoId}`,
          ariaLabelPattern: 'Opacity',
        })
        await cdp.drag(opDrag0.x, opDrag0.y, opDrag0.x - 160, opDrag0.y, 10)
        const afterOpacity0 = await waitFor('Opacity drag at f0 committed', async () => {
          const s = await getComposeSessionSummary(cdp)
          return s.rev > afterCompound.rev ? s : null
        }, 6000)
        await sleep(220)
        const dimmedViewport0 = await measurePreviewViewport(cdp)
        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(180)
        const opDrag20 = await readDopesheetInputInShell(cdp, {
          shellTestId: `motion-dopesheet-shell-${afterCompound.innerVideoId}`,
          ariaLabelPattern: 'Opacity',
        })
        await cdp.drag(opDrag20.x, opDrag20.y, opDrag20.x + 160, opDrag20.y, 10)
        const afterOpacity20 = await waitFor('Opacity drag at f20 committed', async () => {
          const s = await getComposeSessionSummary(cdp)
          return s.rev > afterOpacity0.rev ? s : null
        }, 6000)
        await sleep(220)
        const brightViewport20 = await waitFor('bright frame at f20', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp?.meanLuma > dimmedViewport0.meanLuma + 10 ? vp : null
        }, 5000)
        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(220)
        const verifyViewport0 = await waitFor('dimmed frame back at f0', async () => {
          const vp = await measurePreviewViewport(cdp)
          return vp && vp.meanLuma < brightViewport20.meanLuma - 10 ? vp : null
        }, 5000)
        const anchorInput = await cdp.evalValue(`(() => {
          const inputs = Array.from(document.querySelectorAll('input[aria-label]'));
          const el = inputs.find((i) => !i.disabled && /Anchor/i.test(i.getAttribute('aria-label') || ''));
          if (!el) return null;
          el.scrollIntoView({ block: 'center', inline: 'center' });
          const r = el.getBoundingClientRect();
          return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
        })()`)
        let afterAnchorRev = afterOpacity20.rev
        if (anchorInput) {
          await cdp.drag(anchorInput.x, anchorInput.y, anchorInput.x + 60, anchorInput.y, 8)
          const afterAnchor = await waitFor('Anchor drag committed', async () => {
            const s = await getComposeSessionSummary(cdp)
            return s.rev > afterOpacity20.rev ? s : null
          }, 6000)
          afterAnchorRev = afterAnchor.rev
        }
        const mainBreadcrumb = await cdp.evalValue(`(() => {
          const btn = Array.from(document.querySelectorAll('button')).find((b) => /Main Timeline|Timeline principale/i.test(b.textContent || ''));
          if (!btn) return null;
          const r = btn.getBoundingClientRect();
          return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
        })()`)
        if (mainBreadcrumb) {
          await cdp.click(mainBreadcrumb.x, mainBreadcrumb.y, 1)
          await sleep(200)
        } else {
          await clickTestId(cdp, 'workspace-tab-edit')
          await sleep(200)
        }
        for (let i = 0; i < 6; i++) {
          await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: CMD_MOD })
          await sleep(160)
        }
        const afterUndoStorm = await waitFor('Undo storm removed Compound Clip and synced DOM', async () => {
          const s = await getComposeSessionSummary(cdp)
          return s.compCount === 0 && s.rootItemIds.includes('v0') && s.domItemIds.includes('v0') ? s : null
        }, 6000)
        await clickTestId(cdp, 'workspace-tab-motion')
        await sleep(300)
        if (await cdp.evalValue(`Boolean(document.querySelector('[data-testid="motion-empty-animate-clip"]'))`)) {
          await clickTestId(cdp, 'motion-empty-animate-clip')
          await sleep(300)
        }
        const postUndoMotionViewport = await measurePreviewViewport(cdp)
        const saveBtn = await waitFor('toolbar Save button', () =>
          cdp.evalValue(`(() => {
            const direct = document.querySelector('button[data-testid="toolbar-save-btn"]');
            const bar = document.querySelector('[role="toolbar"]');
            const btns = bar ? Array.from(bar.querySelectorAll('button')) : [];
            const btn = direct || btns.find((b) => /(Save|Salva)/i.test((b.innerText || '') + ' ' + (b.getAttribute('aria-label') || '') + ' ' + (b.getAttribute('data-tooltip') || '')));
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(saveBtn.x, saveBtn.y, 1)
        const journalCleanAfterToolbarSave = await waitFor('toolbar Save emptied journal', async () => {
          if (!fs.existsSync(emptyProjectSavePath)) return false
          const saved = JSON.parse(fs.readFileSync(emptyProjectSavePath, 'utf8'))
          if (saved.schemaVersion !== '2.1') return false
          const status = await cdp.evalValue(`window.editorHost.session.checkJournal(${JSON.stringify(emptyJournalPath)})`)
          return Boolean(status && status.entryCount === 0 && !status.recoverable)
        }, 8000)

        return {
          crtEffectCount: afterCrt.effects.length,
          crtPixelDiff,
          colorDockHasCrtEffects,
          afterUndoCrtDiff,
          textPresetAdded,
          addedTextItem,
          textPresetDiff,
          editScrub: {
            f0: { rotation: editF0.rotation, opacity: editF0.opacity, posX: editF0.posX, meanLuma: editF0.meanLuma },
            f20: { rotation: editF20.rotation, opacity: editF20.opacity, posX: editF20.posX, meanLuma: editF20.meanLuma },
            f40: { rotation: editF40.rotation, opacity: editF40.opacity, posX: editF40.posX, meanLuma: editF40.meanLuma },
          },
          afterEditBetween,
          rotEditPixelDiff,
          afterEditOnKf,
          editF20Reinterp: {
            rotation: editF20Reinterp.rotation,
            opacity: editF20Reinterp.opacity,
            posX: editF20Reinterp.posX,
          },
          motionDopeAt20,
          motionPropsAt20,
          dopeAfterPropsEdit,
          propsAfterDopeEdit,
          editSpeedSynced,
          motionSpeedSynced,
          editFrameAfterMotionSwitch,
          motionFrameAfterEditSwitch,
          afterMotionSpeedDur: { comp: afterMotionSpeed.compDuration, root: afterMotionSpeed.rootCompDuration, inner: afterMotionSpeed.innerVideoSpeed },
          afterEditSpeedDur: { comp: afterEditSpeed.compDuration, root: afterEditSpeed.rootCompDuration, inner: afterEditSpeed.innerVideoSpeed },
          afterEditSpeedUndoDur: { comp: afterEditSpeedUndo.compDuration, root: afterEditSpeedUndo.rootCompDuration, inner: afterEditSpeedUndo.innerVideoSpeed },
          composeBootstrap: {
            composeInitialViewport,
            beforeOpacityViewport,
            dimmedViewport0,
            brightViewport20,
            verifyViewport0,
            afterAnchorRev,
            anchorTested: Boolean(anchorInput),
            afterUndoStormCompCount: afterUndoStorm.compCount,
            postUndoMotionViewport,
            journalCleanAfterToolbarSave,
          },
          audioMutedInRust,
          mixerShowsMuted,
          reloadedEditF20: {
            rotation: reloadedEditF20.rotation,
            opacity: reloadedEditF20.opacity,
            posX: reloadedEditF20.posX,
          },
          preReloadParity: {
            meanAbsDiff: preReloadParity.meanAbsDiff,
            directMeanAbsDiff: preReloadParity.directMeanAbsDiff,
            fullFrame: preReloadParity.fullFrame.directVsOffline,
            nonBlackPoints: preReloadParity.nonBlackPoints,
          },
          postReloadParity: {
            meanAbsDiff: postReloadParity.meanAbsDiff,
            directMeanAbsDiff: postReloadParity.directMeanAbsDiff,
            fullFrame: postReloadParity.fullFrame.directVsOffline,
            nonBlackPoints: postReloadParity.nonBlackPoints,
          },
        }
      },
    })

    const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')
    const events = readLiveLogEvents(liveLogPath)
    const commandErrors = events.filter((e) => e.ev === 'command.error')
    const producerFails = events.filter(
      (e) =>
        e.ev === 'producer_fail' ||
        (e.ev === 'stderr' && String(e.d?.line ?? '').includes('producer_fail')),
    )
    const missingCompErrors = events.filter(
      (e) =>
        e.ev === 'open.error' &&
        String(e.d?.error ?? e.d?.msg ?? e.d?.message ?? '').includes('is not there'),
    )
    const engineFailures = events.filter((e) => e.ev === 'engine.failure')

    const r = session.result
    const presetsOk =
      r.crtEffectCount >= 2 &&
      r.crtPixelDiff > 0.02 &&
      r.colorDockHasCrtEffects &&
      r.afterUndoCrtDiff < 0.01 &&
      r.textPresetDiff > 0.002
    const keyframeUiOk =
      approx(r.editScrub.f0.opacity, 20) &&
      approx(r.editScrub.f20.opacity, 60) &&
      approx(r.editScrub.f40.opacity, 100) &&
      approx(r.editScrub.f0.rotation, 0) &&
      approx(r.editScrub.f20.rotation, 40) &&
      approx(r.editScrub.f40.rotation, 80) &&
      approx(r.editScrub.f0.posX, -80) &&
      approx(r.editScrub.f20.posX, 0) &&
      approx(r.editScrub.f40.posX, 80) &&
      r.editScrub.f0.meanLuma < r.editScrub.f20.meanLuma &&
      r.editScrub.f20.meanLuma < r.editScrub.f40.meanLuma &&
      r.rotEditPixelDiff > 0.02 &&
      approx(r.editF20Reinterp.opacity, 75) &&
      approx(r.reloadedEditF20.rotation, 120) &&
      approx(r.reloadedEditF20.opacity, 75)
    const crossPanelOk =
      approx(r.motionDopeAt20.opacity, 0.65, 0.03) &&
      approx(r.motionPropsAt20.opacity, 65) &&
      approx(r.motionDopeAt20.rotation, 30) &&
      approx(r.motionPropsAt20.rotation, 30) &&
      approx(r.dopeAfterPropsEdit, 90) &&
      approx(r.propsAfterDopeEdit, 40) &&
      r.audioMutedInRust === true &&
      r.mixerShowsMuted === true &&
      r.editFrameAfterMotionSwitch === 102 &&
      r.motionFrameAfterEditSwitch === 18 &&
      r.afterMotionSpeedDur.comp === 40 &&
      r.afterMotionSpeedDur.root === 40 &&
      r.afterEditSpeedDur.comp === 30 &&
      r.afterEditSpeedDur.root === 30 &&
      r.afterEditSpeedUndoDur.inner === 1.5 &&
      r.afterEditSpeedUndoDur.root === 40
    const cb = r.composeBootstrap
    const composeBootstrapOk =
      cb.composeInitialViewport.nonBlackPct >= 5 &&
      cb.composeInitialViewport.lumaStdDev > 1.0 &&
      cb.dimmedViewport0.meanLuma < cb.beforeOpacityViewport.meanLuma - 10 &&
      cb.brightViewport20.meanLuma > cb.verifyViewport0.meanLuma + 10 &&
      cb.afterUndoStormCompCount === 0 &&
      cb.postUndoMotionViewport.nonBlackPct >= 5 &&
      cb.postUndoMotionViewport.lumaStdDev > 1.0 &&
      cb.journalCleanAfterToolbarSave === true
    const parityOk =
      r.preReloadParity.fullFrame.meanAbsDiff <= 0.03 &&
      r.preReloadParity.fullFrame.p99Diff <= 0.14 &&
      r.postReloadParity.fullFrame.meanAbsDiff <= 0.03 &&
      r.postReloadParity.fullFrame.p99Diff <= 0.14 &&
      r.preReloadParity.nonBlackPoints >= 15 &&
      r.postReloadParity.nonBlackPoints >= 15
    const cleanHost =
      session.exitCode === 0 &&
      !session.leaked &&
      session.windowErrorsCount === 0 &&
      session.exceptions.length === 0 &&
      commandErrors.length === 0 &&
      producerFails.length === 0 &&
      missingCompErrors.length === 0 &&
      engineFailures.length === 0

    const summary = {
      passed: Boolean(presetsOk && keyframeUiOk && crossPanelOk && composeBootstrapOk && parityOk && cleanHost),
      cleanHost,
      presetsOk,
      keyframeUiOk,
      crossPanelOk,
      composeBootstrapOk,
      parityOk,
      commandErrorCount: commandErrors.length,
      producerFailCount: producerFails.length,
      missingCompErrorCount: missingCompErrors.length,
      engineFailureCount: engineFailures.length,
      leaked: session.leaked,
      exitCode: session.exitCode,
      ...r,
    }
    fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2))
    console.log(JSON.stringify(summary, null, 2))
    if (!summary.passed) {
      if (commandErrors.length > 0) console.error('commandErrors:', commandErrors)
      if (producerFails.length > 0) console.error('producerFails:', producerFails)
      process.exitCode = 1
    }
  } finally {
    cleanupScratchDir(scratchDir)
  }
}

await main()
