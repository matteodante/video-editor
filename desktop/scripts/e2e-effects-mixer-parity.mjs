#!/usr/bin/env node
// Hidden CDP E2E for Slice 3A (Effects list, Audio Ducking, Audio Mixer UX, Missing Controls & Multicam Roll):
//   1. Effects list: Luma Key added from picker (renders via newPicture, no duplicate RotoKeyerSection),
//      compact Warp row with "Edit in Tracking & Warp" + move/toggle.
//   2. Audio Ducking section + single clip with EQ off does NOT show "Mixed EQ values".
//   3. Audio Mixer: audio tracks appear first, "Add bus" clearly visible, Master fader commits, Bus Solo works.
//   4. Text spanLayout "Stacked / On one line" switch updates preview (newPicture) & undo restores exact frame.
//   5. Custom transition bezier curve popover updates transition timing + bezierPoints.
//   6. Color Management Working precision select (float16/float32 + locked explanation when color management is on).
//   7. Multicam rolling cut strip moves cut boundary without adding a spurious cut.
//
// Usage: node video-editor/desktop/scripts/e2e-effects-mixer-parity.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  assertWorkspaceTab,
  cleanupScratchDir,
  clickButtonByText,
  clickTestId,
  clickTimelineItem,
  getLiveSessionProject,
} from './e2e-parity-helpers.mjs'
import { assert, person } from './e2e-person.mjs'
import {
  assertBuiltArtifacts,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const FIXTURE = path.resolve(
  __dirname,
  '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)
const PROJECT_ID = 'e2e-slice3a-effects-mixer'
const FPS = 30

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), 'ag-slice3a-effects-mixer')
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--out-dir=')) outDir = path.resolve(argv[i].slice('--out-dir='.length))
    else if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
  }
  return { outDir }
}

async function saveFullShot(cdp, outDir, name) {
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  const outPath = path.join(outDir, name)
  fs.writeFileSync(outPath, Buffer.from(shot.data, 'base64'))
  return outPath
}

function seedWorkspace(workspaceDir, fixtureCopy) {
  const now = Date.now()
  const mediaDir = path.join(workspaceDir, 'media', 'clip0')
  fs.mkdirSync(mediaDir, { recursive: true })
  const stat = fs.statSync(fixtureCopy)
  fs.writeFileSync(
    path.join(mediaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'clip0',
        storageType: 'path',
        filePath: fixtureCopy,
        fileName: path.basename(fixtureCopy),
        fileSize: stat.size,
        mimeType: 'video/mp4',
        duration: 3,
        width: 256,
        height: 144,
        fps: FPS,
        audioCodec: 'aac',
        audioChannels: 2,
        frameRateIsConstant: true,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

  const multicamSequence = {
    id: 'mc-seq-1',
    name: 'Multicam 1',
    angles: [
      { angleIndex: 0, label: 'Cam 1', mediaId: 'clip0', syncOffsetFrames: 0, sourceStartFrames: 0, audioEnabled: true },
      { angleIndex: 1, label: 'Cam 2', mediaId: 'clip0', syncOffsetFrames: 0, sourceStartFrames: 15, audioEnabled: true },
    ],
    cuts: [
      { timelineFrame: 100, angleIndex: 0 },
      { timelineFrame: 140, angleIndex: 1 },
    ],
    audioMode: { mode: 'followVideo' },
    syncMethod: 'audio',
    activeAngle: 0,
  }

  const project = {
    id: PROJECT_ID,
    name: 'Slice 3A Effects & Mixer Parity',
    schemaVersion: '2.1',
    createdAt: now,
    updatedAt: now,
    duration: 6,
    metadata: {
      width: 640,
      height: 360,
      fps: FPS,
      backgroundColor: '#10141c',
      workingFormat: 'float16',
    },
    media: { clip0: fixtureCopy },
    timeline: {
      tracks: [
        { id: 'v2', name: 'V2 Titles', kind: 'video', order: 0, height: 64, visible: true, locked: false, muted: false, solo: false },
        { id: 'v1', name: 'V1 Video', kind: 'video', order: 1, height: 64, visible: true, locked: false, muted: false, solo: false },
        { id: 'v3', name: 'V3 Multicam', kind: 'video', order: 2, height: 64, visible: true, locked: false, muted: false, solo: false },
        { id: 'a1', name: 'A1 Dialogue', kind: 'audio', order: 3, height: 56, visible: true, locked: false, muted: false, solo: false },
        { id: 'a2', name: 'A2 Music', kind: 'audio', order: 4, height: 56, visible: true, locked: false, muted: false, solo: false },
      ],
      items: [
        {
          id: 'v-clip-1',
          type: 'video',
          trackId: 'v1',
          from: 0,
          durationInFrames: 60,
          label: 'Main Video A',
          mediaId: 'clip0',
          sourceWidth: 256,
          sourceHeight: 144,
          sourceFps: FPS,
          sourceStart: 0,
          sourceEnd: 60,
          sourceDuration: 90,
          embeddedAudioMuted: false,
          volume: 0,
          effects: [
            {
              id: 'fx-mesh-1',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-mesh-warp',
                params: { rows: 4, cols: 4, opacity: 1 },
              },
            },
          ],
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
        {
          id: 'v-clip-2',
          type: 'video',
          trackId: 'v1',
          from: 60,
          durationInFrames: 60,
          label: 'Main Video B',
          mediaId: 'clip0',
          sourceWidth: 256,
          sourceHeight: 144,
          sourceFps: FPS,
          sourceStart: 30,
          sourceEnd: 90,
          sourceDuration: 90,
          embeddedAudioMuted: true,
          volume: 0,
          effects: [],
          transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
        },
        {
          id: 'txt-1',
          type: 'text',
          trackId: 'v2',
          from: 0,
          durationInFrames: 90,
          label: 'Stacked Title',
          text: 'HELLO\nWORLD',
          spanLayout: 'stack',
          textSpans: [
            { text: 'HELLO ', fontSize: 64, color: '#ffffff' },
            { text: 'WORLD', fontSize: 64, color: '#38bdf8' },
          ],
          fontSize: 64,
          color: '#ffffff',
          transform: { x: 0, y: 0, width: 520, height: 220, rotation: 0, opacity: 1 },
        },
        {
          id: 'mc-1',
          type: 'video',
          trackId: 'v3',
          from: 100,
          durationInFrames: 80,
          label: 'Multicam Clip',
          mediaId: 'clip0',
          sourceWidth: 256,
          sourceHeight: 144,
          sourceFps: FPS,
          sourceStart: 0,
          sourceEnd: 80,
          sourceDuration: 90,
          embeddedAudioMuted: true,
          metadata: { multicam: multicamSequence },
          transform: { x: 0, y: 0, width: 320, height: 180, rotation: 0, opacity: 1 },
        },
        {
          id: 'a-clip-1',
          type: 'audio',
          trackId: 'a1',
          from: 0,
          durationInFrames: 90,
          label: 'Dialogue Clip',
          mediaId: 'clip0',
          sourceFps: FPS,
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          volume: 0,
        },
        {
          id: 'a-clip-2',
          type: 'audio',
          trackId: 'a2',
          from: 0,
          durationInFrames: 90,
          label: 'Music Bed',
          mediaId: 'clip0',
          sourceFps: FPS,
          sourceStart: 0,
          sourceEnd: 90,
          sourceDuration: 90,
          volume: -6,
        },
      ],
      transitions: [
        {
          id: 'tr-1',
          type: 'crossfade',
          presentation: 'fade',
          timing: 'ease-in-out',
          leftClipId: 'v-clip-1',
          rightClipId: 'v-clip-2',
          trackId: 'v1',
          durationInFrames: 24,
          alignment: 0.5,
        },
      ],
      keyframes: [],
      markers: [],
      compositions: [],
    },
  }

  const projectDir = path.join(workspaceDir, 'projects', PROJECT_ID)
  fs.mkdirSync(projectDir, { recursive: true })
  fs.writeFileSync(path.join(projectDir, 'project.json'), JSON.stringify(project, null, 2))
  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify(
      {
        version: 1,
        projects: [
          {
            id: PROJECT_ID,
            name: project.name,
            updatedAt: now,
            createdAt: now,
            width: 640,
            height: 360,
            fps: FPS,
          },
        ],
      },
      null,
      2,
    ),
  )
}

async function clickSelector(cdp, selector, label = selector) {
  const rect = await waitFor(`visible ${label}`, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)})
      if (!el) return null
      el.scrollIntoView({ block: 'center', inline: 'center' })
      const r = el.getBoundingClientRect()
      return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
    })()`),
  )
  await cdp.click(rect.x, rect.y, 1)
}

async function clickRoleOptionByText(cdp, pattern, label) {
  const rect = await waitFor(`option ${label}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(pattern)}, 'i')
      const opt = [...document.querySelectorAll('[role="option"]')].find((el) => re.test(el.textContent || ''))
      if (!opt) return null
      opt.scrollIntoView({ block: 'center', inline: 'center' })
      const r = opt.getBoundingClientRect()
      return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
    })()`),
  )
  await cdp.click(rect.x, rect.y, 1)
}

async function openInspectorTab(cdp, tabValue) {
  await clickTestId(cdp, `clip-tab-${tabValue}`)
  await sleep(180)
}

async function main() {
  const { outDir } = parseArgs(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  assert(fs.existsSync(FIXTURE), `Missing fixture ${FIXTURE}`)

  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-slice3a-'))
  const userDataDir = path.join(scratch, 'user-data')
  const workspaceDir = path.join(scratch, 'workspace')
  const cacheDir = path.join(scratch, 'cache')
  fs.mkdirSync(userDataDir, { recursive: true })
  fs.mkdirSync(workspaceDir, { recursive: true })
  fs.mkdirSync(cacheDir, { recursive: true })
  const fixtureCopy = path.join(scratch, 'sample-clip.mp4')
  fs.copyFileSync(FIXTURE, fixtureCopy)
  seedWorkspace(workspaceDir, fixtureCopy)

  const screenshots = []
  try {
    const session = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
      await openProjectFromDashboard(cdp, PROJECT_ID)
      await waitForEditorReady(cdp, liveLogPath)
      const me = person(cdp, outDir)
      await me.seek(15)

      // 1. Effects list: Luma Key + Warp compact row + Edit in Tracking & Warp
      console.log('1) Testing Luma Key & Warp row in Effects list...')
      await clickTimelineItem(cdp, 'v-clip-1')
      await openInspectorTab(cdp, 'effects')

      // Confirm Warp compact row is rendered in Effects list
      await me.locate('[data-testid="warp-effect-row-gpu-mesh-warp"]')
      await me.locate('[data-testid="edit-in-warp-btn-fx-mesh-1"]')

      // Hide title track temporarily so Luma Key on v-clip-1 is clearly measurable in preview
      const lumaBefore = await me.picture('luma-before')
      await clickButtonByText(cdp, '^Add Effect$', 'Add Effect')
      await waitFor('effects search input', () =>
        cdp.evalValue(`(() => {
          const inp = document.querySelector('input[placeholder*="Search effects" i]')
          if (!inp) return null
          inp.focus()
          return true
        })()`),
      )
      await cdp.send('Input.insertText', { text: 'Luma Key' })
      await sleep(160)
      await clickButtonByText(cdp, '^Luma Key$', 'Luma Key picker item')

      await waitFor('Luma Key added in session', async () => {
        const doc = (await getLiveSessionProject(cdp)).doc
        const clip = doc.timeline.items.find((i) => i.id === 'v-clip-1')
        return clip?.effects?.some((e) => e.effect?.gpuEffectType === 'gpu-luma-key')
      })

      // Confirm preview actually renders Luma Key (newPicture differs) and NO duplicate RotoKeyerSection LumaKeyPanel
      const lumaAfter = await me.newPicture('luma-after', lumaBefore)
      const lumaDiff = await me.difference(lumaBefore, lumaAfter)
      assert(lumaDiff > 0.002, `Expected Luma Key to change rendered preview (diff=${lumaDiff})`)
      const duplicateLumaCount = await cdp.evalValue(
        `document.querySelectorAll('[data-testid="luma-key-panel"]').length`,
      )
      assert(duplicateLumaCount === 0, `Duplicate LumaKeyPanel rendered alongside EffectsSection (${duplicateLumaCount})`)

      screenshots.push(await saveFullShot(cdp, outDir, '01-effects-luma-warp.png'))

      // Click "Edit in Tracking & Warp" on the Warp row -> jumps to 3D & VFX tab with Warp active
      await clickTestId(cdp, 'edit-in-warp-btn-fx-mesh-1')
      await waitFor('WarpInspector active after Edit in Tracking & Warp', () =>
        cdp.evalValue(`Boolean(document.querySelector('[data-testid="vfx-toggle-warp-btn"]'))`),
      )

      // 2. Audio Ducking & Single-clip EQ off does NOT say "Mixed EQ values"
      console.log('2) Testing Audio Ducking & Mixed EQ fix...')
      await clickTimelineItem(cdp, 'a-clip-1')
      await openInspectorTab(cdp, 'audio')
      await me.locate('[data-testid="clip-ducking-switch"]')

      const hasMixedEqOnSingleClip = await cdp.evalValue(`(() => {
        if (document.querySelector('[data-testid="audio-eq-mixed-values"]')) return true
        return (document.body.innerText || '').includes('Mixed EQ values')
      })()`)
      assert(!hasMixedEqOnSingleClip, 'Single clip with EQ off must NOT show "Mixed EQ values"')

      await me.oneEdit('enable audio ducking', async () => {
        await clickTestId(cdp, 'clip-ducking-switch')
      })
      await me.locate('[data-testid="clip-ducking-trigger-select"]')
      const duckedDoc = (await getLiveSessionProject(cdp)).doc
      const duckedItem = duckedDoc.timeline.items.find((i) => i.id === 'a-clip-1')
      assert(duckedItem?.audioDucking?.enabled === true, 'audioDucking.enabled should be true', duckedItem?.audioDucking)
      assert(duckedItem?.audioDucking?.targetGainDb === -12, 'audioDucking.targetGainDb default -12', duckedItem?.audioDucking)
      assert(duckedItem?.audioDucking?.thresholdDb === -30, 'audioDucking.thresholdDb default -30', duckedItem?.audioDucking)
      screenshots.push(await saveFullShot(cdp, outDir, '02-audio-ducking-eq.png'))

      // 3. Audio Mixer UX: audio-first, visible "Add bus", Master fader, Bus Solo
      console.log('3) Testing Audio Mixer UX (audio-first, Add bus, Master fader, Bus Solo)...')
      await clickTestId(cdp, 'workspace-tab-audio')
      await assertWorkspaceTab(cdp, 'audio', 'switch to audio workspace')
      await me.locate('[data-track-mixer="true"]')

      // Verify audio tracks appear before video tracks
      const stripOrder = await waitFor('mixer strips rendered', () =>
        cdp.evalValue(`(() => {
          const els = [...document.querySelectorAll('[data-mixer-strip]')]
          if (els.length < 3) return null
          return els.map((e) => ({ id: e.getAttribute('data-mixer-strip'), kind: e.getAttribute('data-mixer-strip-kind') }))
        })()`),
      )
      const trackStrips = stripOrder.filter((s) => s.kind === 'track').map((s) => s.id)
      const idxA1 = trackStrips.indexOf('a1')
      const idxA2 = trackStrips.indexOf('a2')
      const idxV1 = trackStrips.indexOf('v1')
      assert(idxA1 !== -1 && idxA2 !== -1 && idxV1 !== -1, 'Expected a1, a2, v1 strips', trackStrips)
      assert(idxA1 < idxV1 && idxA2 < idxV1, 'Audio tracks must appear before picture tracks', trackStrips)

      // Verify "Add bus" button is visible in viewport with its text label
      const addBusInfo = await cdp.evalValue(`(() => {
        const btn = document.querySelector('[data-testid="audio-mixer-add-bus-trigger"]')
        if (!btn) return null
        const r = btn.getBoundingClientRect()
        return { text: btn.textContent?.trim(), x: r.x, right: r.right, width: r.width, winW: window.innerWidth }
      })()`)
      assert(
        addBusInfo && addBusInfo.width > 40 && addBusInfo.right <= addBusInfo.winW && /Add bus/i.test(addBusInfo.text || ''),
        'Add bus button must be labelled and on-screen',
        addBusInfo,
      )

      // Click Add bus -> bus-1 appears
      await me.oneEdit('add audio bus', async () => {
        await clickTestId(cdp, 'audio-mixer-add-bus-trigger')
      })
      await me.locate('[data-mixer-strip="bus-1"]')

      // Route a1 to bus-1 via UI select on strip a1
      await clickSelector(cdp, '[data-mixer-strip="a1"] [role="combobox"]', 'a1 output select')
      await clickRoleOptionByText(cdp, 'Bus 1', 'Bus 1 output option')
      await waitFor('a1 routed to bus-1', async () => {
        const doc = (await getLiveSessionProject(cdp)).doc
        return doc.timeline.tracks.find((t) => t.id === 'a1')?.outputBusId === 'bus-1'
      })

      // Bus Solo on bus-1 -> solos feeding track a1
      await me.oneEdit('bus solo on bus-1', async () => {
        await clickTestId(cdp, 'mixer-strip-solo-bus-1')
      })
      const afterBusSolo = (await getLiveSessionProject(cdp)).doc
      assert(afterBusSolo.timeline.tracks.find((t) => t.id === 'a1')?.solo === true, 'Bus solo must solo feeding track a1')
      assert(afterBusSolo.timeline.tracks.find((t) => t.id === 'a2')?.solo === false, 'Non-feeding track a2 must not be soloed')
      const busSoloPressed = await cdp.evalValue(
        `document.querySelector('[data-testid="mixer-strip-solo-bus-1"]')?.getAttribute('aria-pressed')`,
      )
      assert(busSoloPressed === 'true', 'Bus solo button must show active when feeding tracks are soloed')

      // Master fader drag -> commits ONE setAudioBusState revision
      const masterRect = await me.locate('[data-testid="mixer-master-fader"]')
      await me.oneEdit('drag master fader', async () => {
        await me.drag(masterRect.x, masterRect.y, 0, 28)
      })
      const masterReadout = await cdp.evalValue(
        `document.querySelector('[data-testid="mixer-master-db"]')?.textContent?.trim()`,
      )
      assert(masterReadout && !masterReadout.startsWith('0.0'), 'Master dB readout should reflect fader move', masterReadout)
      screenshots.push(await saveFullShot(cdp, outDir, '03-audio-mixer.png'))

      // Switch back to Edit workspace
      await clickTestId(cdp, 'workspace-tab-edit')
      await assertWorkspaceTab(cdp, 'edit', 'back to edit workspace')

      // 4. Text spanLayout toggle + newPicture + undo
      console.log('4) Testing Text spanLayout Stacked / On one line + newPicture + undo...')
      await clickTimelineItem(cdp, 'txt-1')
      await openInspectorTab(cdp, 'content')
      await me.locate('[data-testid="text-span-layout-toggle"]')

      const textStackPic = await me.picture('text-stack')
      await me.oneEdit('switch text spanLayout to inline', async () => {
        await clickTestId(cdp, 'text-span-layout-inline')
      })
      const textInlinePic = await me.newPicture('text-inline', textStackPic)
      const textDiff = await me.difference(textStackPic, textInlinePic)
      assert(textDiff > 0.002, `Expected inline spanLayout to change preview (diff=${textDiff})`)

      const inlineDoc = (await getLiveSessionProject(cdp)).doc
      const inlineTextItem = inlineDoc.timeline.items.find((i) => i.id === 'txt-1')
      assert(inlineTextItem?.spanLayout === 'inline', 'spanLayout should be inline', inlineTextItem)
      assert(!String(inlineTextItem?.text).includes('\n'), 'inline text must not contain newline', inlineTextItem?.text)
      const partLabelVisible = await cdp.evalValue(`/part 1/i.test(document.body.innerText || '')`)
      assert(partLabelVisible, 'Inline text parts should show "Part 1" wording instead of Line')
      screenshots.push(await saveFullShot(cdp, outDir, '04-text-span-layout.png'))

      // Undo restores exact stacked frame
      const revBeforeUndo = await me.revision()
      await me.undo()
      await waitFor('undo spanLayout', async () => (await me.revision()) > revBeforeUndo)
      const textRestoredPic = await me.newPicture('text-restored', textInlinePic)
      const undoDiff = await me.difference(textStackPic, textRestoredPic)
      assert(undoDiff < 0.001, `Undo of spanLayout must restore exact stacked picture (diff=${undoDiff})`)

      // 5. Custom Transition Bezier Curve
      console.log('5) Testing Custom Transition Bezier curve popover...')
      await waitFor('transition hit zone on timeline', () =>
        cdp.evalValue(`(() => {
          const root = document.querySelector('[data-transition-id="tr-1"]')
          if (!root) return null
          root.scrollIntoView({ block: 'center', inline: 'center' })
          const hit = [...root.querySelectorAll('.pointer-events-auto')].find(
            (el) => !el.hasAttribute('data-transition-hit-zone') && el.getBoundingClientRect().width > 2,
          )
          const r = (hit || root).getBoundingClientRect()
          return r.width > 0 ? { x: r.x + r.width / 2, y: r.y + r.height / 2 } : null
        })()`),
      ).then((r) => cdp.click(r.x, r.y, 1))
      await me.locate('[data-testid="transition-ease-custom"]')
      await clickTestId(cdp, 'transition-ease-custom')
      await me.locate('[data-testid="transition-bezier-popover"]')
      await waitFor('transition timing updated to cubic-bezier', async () => {
        const doc = (await getLiveSessionProject(cdp)).doc
        const tr = doc.timeline.transitions.find((t) => t.id === 'tr-1')
        return tr?.timing === 'cubic-bezier' && Boolean(tr?.bezierPoints)
      })
      await waitFor('transition bezier popover fully opaque and below top toolbar', () =>
        cdp.evalValue(`(() => {
          const pop = document.querySelector('[data-testid="transition-bezier-popover"]')
          if (!pop) return false
          const style = getComputedStyle(pop)
          const rect = pop.getBoundingClientRect()
          return Number(style.opacity) === 1 && rect.top >= 44 && rect.width >= 440
        })()`),
      )
      screenshots.push(await saveFullShot(cdp, outDir, '05-transition-bezier.png'))

      // Drag the x1 slider inside the bezier popover and verify the dragged value persists after closing
      const x1Thumb = await waitFor('x1 bezier slider thumb', () =>
        cdp.evalValue(`(() => {
          const thumb = document.querySelector('[data-testid="transition-bezier-popover"] [aria-label="x1"] [role="slider"]')
          if (!thumb) return null
          const r = thumb.getBoundingClientRect()
          return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null
        })()`),
      )
      await me.oneEdit('drag transition bezier x1 slider', async () => {
        await me.drag(x1Thumb.x, x1Thumb.y, 48, 0)
      })
      await clickTestId(cdp, 'transition-ease-custom')
      await waitFor('transition bezier popover closed', () =>
        cdp.evalValue(`!document.querySelector('[data-testid="transition-bezier-popover"]')`),
      )
      const persistedTr = (await getLiveSessionProject(cdp)).doc.timeline.transitions.find(
        (t) => t.id === 'tr-1',
      )
      assert(
        persistedTr?.timing === 'cubic-bezier' &&
          persistedTr.bezierPoints &&
          Math.abs(persistedTr.bezierPoints.x1 - 0.42) > 0.05,
        'Dragged x1 bezier value must persist in Rust session after popover closes',
        persistedTr?.bezierPoints,
      )

      // 6. Color Management Working precision (16-bit / 32-bit float + locked explanation)
      console.log('6) Testing Color Management workingFormat select & locked state...')
      await clickSelector(cdp, 'button[aria-label="Settings"]', 'settings button')
      await clickTestId(cdp, 'settings-section-colorManagement')
      await me.locate('[data-testid="color-management-working-format-select"]')
      await me.locate('[data-testid="color-management-working-format-fallback"]')

      // Switch precision to 32-bit float while color management is OFF
      await clickTestId(cdp, 'color-management-working-format-select')
      await clickRoleOptionByText(cdp, '32-bit', '32-bit float option')
      await waitFor('workingFormat=float32 in session', async () => {
        const doc = (await getLiveSessionProject(cdp)).doc
        return doc.metadata?.workingFormat === 'float32'
      })

      // Turn Color Management ON -> working precision select becomes disabled and explains why
      await clickTestId(cdp, 'color-management-switch')
      await me.locate('[data-testid="color-management-working-format-locked"]')
      const precisionDisabled = await cdp.evalValue(
        `Boolean(document.querySelector('[data-testid="color-management-working-format-select"]')?.disabled)`,
      )
      assert(precisionDisabled, 'Working precision select must be disabled while Color Management is on')
      screenshots.push(await saveFullShot(cdp, outDir, '06-color-management-precision.png'))
      await me.escape()
      await waitFor('settings dialog closed', () =>
        cdp.evalValue(`!document.querySelector('[data-testid="settings-section-colorManagement"]')`),
      )

      // 7. Multicam Rolling Cut Strip
      console.log('7) Testing Multicam rolling cut strip...')
      await clickTimelineItem(cdp, 'mc-1')
      await openInspectorTab(cdp, 'transform')
      await clickTestId(cdp, 'open-multicam-monitor-btn')
      await me.locate('[data-testid="multicam-cut-strip"]')
      await me.locate('[data-testid="multicam-cut-handle-1"]')

      // Roll cut #1 by +5 frames with keyboard Shift+ArrowRight
      const handleBefore = await cdp.evalValue(
        `Number(document.querySelector('[data-testid="multicam-cut-handle-1"]')?.getAttribute('aria-valuenow'))`,
      )
      assert(handleBefore === 140, `Expected cut #1 at frame 140, got ${handleBefore}`)
      await cdp.evalValue(`document.querySelector('[data-testid="multicam-cut-handle-1"]')?.focus()`)
      await me.oneEdit('roll multicam cut +5 frames', async () => {
        await me.shortcut('ArrowRight', 39, 8)
      })
      const afterRoll = (await getLiveSessionProject(cdp)).doc
      const mcAfter = afterRoll.timeline.items.find((i) => i.id === 'mc-1')
      const rolledCuts = mcAfter?.metadata?.multicam?.cuts ?? []
      assert(rolledCuts.length === 2, `Rolling cut must not add a spurious cut (len=${rolledCuts.length})`, rolledCuts)
      assert(rolledCuts[1]?.timelineFrame === 145, `Expected rolled cut at frame 145, got ${rolledCuts[1]?.timelineFrame}`, rolledCuts)
      screenshots.push(await saveFullShot(cdp, outDir, '07-multicam-cut-roll.png'))

      // Undo must restore BOTH Rust session AND Multicam cut strip UI handle to frame 140
      const revBeforeMcUndo = await me.revision()
      await me.undo()
      await waitFor('undo multicam cut roll', async () => (await me.revision()) > revBeforeMcUndo)
      const afterMcUndo = (await getLiveSessionProject(cdp)).doc
      const mcUndone = afterMcUndo.timeline.items.find((i) => i.id === 'mc-1')
      const undoneCuts = mcUndone?.metadata?.multicam?.cuts ?? []
      assert(undoneCuts[1]?.timelineFrame === 140, `Expected Rust session cut #1 restored to 140 on undo, got ${undoneCuts[1]?.timelineFrame}`, undoneCuts)
      await waitFor('multicam cut handle UI synced back to 140 on undo', async () => {
        const val = await cdp.evalValue(
          `Number(document.querySelector('[data-testid="multicam-cut-handle-1"]')?.getAttribute('aria-valuenow'))`,
        )
        return val === 140
      })

      console.log('\nPASS: e2e-effects-mixer-parity completed cleanly!')
      console.log('Screenshots:', JSON.stringify(screenshots, null, 2))
      return { screenshots }
      },
    })
    assert(!session.leaked, 'GPU/resource leak reported on close', session.closedReports)
    assert(session.exceptions.length === 0, 'Uncaught renderer exceptions', session.exceptions)
  } finally {
    cleanupScratchDir(scratch)
  }
}

main().catch((err) => {
  console.error('FAIL e2e-effects-mixer-parity:', err)
  process.exit(1)
})
