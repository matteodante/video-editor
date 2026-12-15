#!/usr/bin/env node
// Usage: node desktop/scripts/e2e-ui-sync-and-presets.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts,
  findEditorCli,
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
const FIXTURE = path.resolve(
  import.meta.dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const CMD_MOD = process.platform === 'darwin' ? 4 : 2
const ALT_MOD = 1

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-ui-sync-${Date.now()}`)
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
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

async function readPropertyRowSlider(cdp, rowLabelPattern) {
  return waitFor(`PropertyRow slider ${rowLabelPattern}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      const spans = Array.from(document.querySelectorAll('span'));
      for (const span of spans) {
        const txt = (span.textContent || '').trim();
        if (!re.test(txt)) continue;
        const row = span.parentElement;
        if (!row) continue;
        const slider = row.querySelector('[role="slider"]');
        if (!slider) continue;
        slider.scrollIntoView({ block: 'center', inline: 'center' });
        const r = slider.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) continue;
        const rawText = (slider.textContent || '').trim();
        const ariaNow = slider.getAttribute('aria-valuenow');
        const num = ariaNow !== null ? Number(ariaNow) : Number(rawText.replace(/[^0-9.+-]/g, ''));
        return {
          x: r.left + r.width / 2,
          y: r.top + r.height / 2,
          text: rawText,
          ariaNow: ariaNow !== null ? Number(ariaNow) : null,
          num: Number.isFinite(num) ? num : null,
        };
      }
      return null;
    })()`),
  )
}

async function setPropertyRowSlider(cdp, rowLabelPattern, textValue) {
  const slider = await readPropertyRowSlider(cdp, rowLabelPattern)
  await cdp.click(slider.x, slider.y, 1)
  let opened = await waitFor(
    `inline input for ${rowLabelPattern}`,
    () =>
      cdp.evalValue(
        `Boolean(document.activeElement && document.activeElement.tagName === 'INPUT')`,
      ),
    1500,
  ).catch(() => false)
  if (!opened) {
    const again = await readPropertyRowSlider(cdp, rowLabelPattern)
    await cdp.click(again.x, again.y, 2)
    await waitFor(
      `inline input (dblclick) for ${rowLabelPattern}`,
      () =>
        cdp.evalValue(
          `Boolean(document.activeElement && document.activeElement.tagName === 'INPUT')`,
        ),
      5000,
    )
  }
  await cdp.evalValue(`document.activeElement?.select?.()`)
  await cdp.send('Input.insertText', { text: String(textValue) })
  await sleep(60)
  await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
  await sleep(180)
}

async function readPropertyRowNumberInput(cdp, rowLabelPattern, inputIndex = 0) {
  return waitFor(`PropertyRow input ${rowLabelPattern}[${inputIndex}]`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      const spans = Array.from(document.querySelectorAll('span'));
      for (const span of spans) {
        const txt = (span.textContent || '').trim();
        if (!re.test(txt)) continue;
        const row = span.parentElement;
        if (!row) continue;
        const inputs = Array.from(row.querySelectorAll('input')).filter((i) => {
          const r = i.getBoundingClientRect();
          return r.width > 0 && r.height > 0;
        });
        const input = inputs[${inputIndex}];
        if (!input) continue;
        const r = input.getBoundingClientRect();
        return {
          x: r.left + r.width / 2,
          y: r.top + r.height / 2,
          value: input.value,
          num: Number(String(input.value).replace(/[^0-9.+-]/g, '')),
        };
      }
      return null;
    })()`),
  )
}

async function readDopesheetInput(cdp, ariaLabelPattern) {
  return waitFor(`dopesheet input ${ariaLabelPattern}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(ariaLabelPattern)}, 'i');
      const inputs = Array.from(document.querySelectorAll('input[aria-label]'));
      const el = inputs.find((i) => !i.disabled && re.test(i.getAttribute('aria-label') || ''));
      if (!el) return null;
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      return {
        x: r.left + r.width / 2,
        y: r.top + r.height / 2,
        value: el.value,
        num: Number(String(el.value).replace(/[^0-9.+-]/g, '')),
        label: el.getAttribute('aria-label'),
      };
    })()`),
  )
}

async function setDopesheetInput(cdp, ariaLabelPattern, textValue) {
  const input = await readDopesheetInput(cdp, ariaLabelPattern)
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
  const { outDir } = parseArgs(process.argv.slice(2))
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
    seedSimpleWorkspace(workspaceDir, buildProject(), [
      { id: 'clip0', filePath: fixtureCopy, fileName: 'fixture.mp4' },
    ])
    const projectSavePath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')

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
        const baseDirect = await sampleDirectPreview(cdp, SAMPLE_GRID)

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
        const crtDirect = await sampleDirectPreview(cdp, SAMPLE_GRID)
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
          await sampleDirectPreview(cdp, SAMPLE_GRID),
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
          await sampleDirectPreview(cdp, SAMPLE_GRID),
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
          const rot = await readPropertyRowSlider(cdp, '^Rotation$')
          const op = await readPropertyRowSlider(cdp, '^Opacity$')
          const posX = await readPropertyRowNumberInput(cdp, '^Position$', 0)
          const direct = await sampleDirectPreview(cdp, SAMPLE_GRID)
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
        await setPropertyRowSlider(cdp, '^Rotation$', '120')
        const afterEditBetween = await waitFor('Rotation auto-keyframed to 120 at frame 20', async () => {
          const rot = await readPropertyRowSlider(cdp, '^Rotation$')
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
          await sampleDirectPreview(cdp, SAMPLE_GRID),
          editF20.direct,
        ).meanAbsDiff

        // Edit Opacity ON existing keyframe at frame 0 via real Edit Properties Sidebar slider (20% -> 50%)
        await cdp.evalValue(`window.__m3Seek?.(0)`)
        await sleep(160)
        await setPropertyRowSlider(cdp, '^Opacity$', '50')
        const afterEditOnKf = await waitFor('Opacity keyframe at frame 0 updated to 50%', async () => {
          const op = await readPropertyRowSlider(cdp, '^Opacity$')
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
        await sleep(200)

        const expandBtn = await waitFor('Motion layer expand button', () =>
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
        await sleep(220)
        const hasOpInput = await cdp.evalValue(`Boolean(document.querySelector('input[aria-label*="Opacity" i]'))`)
        if (!hasOpInput) {
          await clickCardByText(cdp, '^Transform$', 'Transform group toggle')
          await sleep(180)
        }

        await cdp.evalValue(`window.__m3Seek?.(20)`)
        await sleep(220)
        const motionDopeAt20 = {
          opacity: (await readDopesheetInput(cdp, 'Opacity')).num,
          rotation: (await readDopesheetInput(cdp, 'Rotation')).num,
        }
        const motionPropsAt20 = {
          opacity: (await readPropertyRowSlider(cdp, '^Opacity$')).num,
          rotation: (await readPropertyRowSlider(cdp, '^Rotation$')).num,
        }

        // Change Rotation in Motion Properties Sidebar -> Motion Dopesheet MUST reflect 90 immediately
        await setPropertyRowSlider(cdp, '^Rotation$', '90')
        const dopeAfterPropsEdit = await waitFor('Motion Dopesheet reflects Properties rotation=90', async () => {
          const inp = await readDopesheetInput(cdp, 'Rotation')
          return approx(inp.num, 90, 1) ? inp.num : null
        })

        // Change Opacity in Motion Dopesheet (0..1 scale) -> Motion Properties Sidebar MUST reflect 40% immediately
        await setDopesheetInput(cdp, 'Opacity', '0.4')
        const propsAfterDopeEdit = await waitFor('Motion Properties reflects Dopesheet opacity=40', async () => {
          const sl = await readPropertyRowSlider(cdp, '^Opacity$')
          return approx(sl.num, 40, 1) ? sl.num : null
        })

        // Bidirectional Speed UI sync between Motion and Edit
        await setSpeedSlider(cdp, '1.5')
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
        await clickTestId(cdp, 'workspace-tab-motion')
        await assertWorkspaceTab(cdp, 'motion', 'back to Motion to check Edit 2.00x speed')
        await cdp.evalValue(`window.__m3Select?.(['comp-v0'])`)
        const motionSpeedSynced = await waitFor('Motion speed reflects Edit 2.00x', async () => {
          const s = await readSpeedSlider(cdp)
          return /2\.00x/i.test(s.text) ? s.text : null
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
    const producerFails = events.filter((e) => e.ev === 'producer_fail')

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
      r.mixerShowsMuted === true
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
      producerFails.length === 0

    const summary = {
      passed: Boolean(presetsOk && keyframeUiOk && crossPanelOk && parityOk && cleanHost),
      cleanHost,
      presetsOk,
      keyframeUiOk,
      crossPanelOk,
      parityOk,
      commandErrorCount: commandErrors.length,
      producerFailCount: producerFails.length,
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
    fs.rmSync(scratchDir, { recursive: true, force: true })
  }
}

await main()
