import assert from 'node:assert/strict'
import { sleep, waitFor } from './e2e-smoke.mjs'

const test = (id) => `[data-testid="${id}"]`
const monitor = '[aria-label="Program monitor"]'
const play = monitor + ' button[aria-label="Riproduci"]'
const pause = monitor + ' button[aria-label="Pausa"]'
const ground = '[data-timeline-item][data-item-id="film-17"]'

export async function run({ cdp, open, size, shot }) {
  const evaluate = (fn, ...args) => cdp.evalValue(`(${fn})(...${JSON.stringify(args)})`)
  const point = (selector) => waitFor('fully reachable ' + selector, () =>
    evaluate((selector) => {
      const el = document.querySelector(selector)
      if (!el || el.disabled) return null
      const { left, top, width, height } = el.getBoundingClientRect()
      if (width < 12 || height < 12) return null
      const y = top + height / 2
      for (const x of [left + 2, left + width / 2, left + width - 2]) {
        if (!el.contains(document.elementFromPoint(x, y))) return null
      }
      return { x: left + width / 2, y, width, height }
    }, selector), 8000)
  async function click(selector) {
    const { x, y } = await point(selector)
    await cdp.click(x, y)
  }
  async function workspace(name) {
    const tab = test('workspace-tab-' + name)
    await click(tab)
    await point(tab + '[aria-selected="true"]')
    await sleep(350)
  }
  async function dimensions() {
    return evaluate((monitor) => {
      const rect = (selector) => document.querySelector(selector)?.getBoundingClientRect()
      const program = rect(monitor)
      const tracks = rect('[data-timeline-scroll-container]')
      const video = rect('[data-track-section-scroll="video"]')
      const audio = rect('[data-track-section-scroll="audio"]')
      if (!program || !tracks || !video || !audio) return null
      return {
        left: program.left, right: innerWidth - program.right, preview: program.width,
        picture: rect('[data-player-container]')?.height ?? 0,
        clips: tracks.width, video: video.height, audio: audio.height,
        divider: rect('[data-testid="timeline-split-handle"]').top,
      }
    }, monitor)
  }
  async function usable() {
    const d = await waitFor('timeline and picture', dimensions)
    assert(d.preview >= 260 && d.picture > 60 && d.clips >= 140 &&
      d.video >= 44 && d.audio >= 44, JSON.stringify(d))
    await point(play)
    return d
  }
  async function selectClip(selector) {
    const target = await waitFor('clickable clip ' + selector, () =>
      evaluate((selector) => {
        const tracks = document.querySelector('[data-timeline-scroll-container]').getBoundingClientRect()
        for (const clip of document.querySelectorAll(selector)) {
          const pane = clip.closest('[data-track-section-scroll]')?.getBoundingClientRect()
          if (!pane) continue
          const r = clip.getBoundingClientRect()
          const x = (Math.max(tracks.left, r.left) + Math.min(tracks.right, r.right)) / 2
          const y = r.top + r.height / 2
          if (y > pane.top && y < pane.bottom && clip.contains(document.elementFromPoint(x, y))) {
            return { x, y, id: clip.dataset.itemId }
          }
        }
        return null
      }, selector), 8000)
    await cdp.click(target.x, target.y)
    await waitFor('clip selected ' + target.id, () => evaluate((id) =>
      !!document.querySelector(`[data-item-id="${id}"][data-selected="true"]`), target.id))
  }
  async function playPause() {
    const before = await cdp.evalValue('window.__m3Presented.n')
    await click(play)
    await point(pause)
    await waitFor('playback advances', () => cdp.evalValue(`window.__m3Presented.n > ${before}`))
    await click(pause)
    await point(play)
  }
  async function layoutAction(id) {
    await click(test('workspace-layout-menu-trigger'))
    await click(test(id))
    await click(test('workspace-layout-menu-trigger'))
    await sleep(350)
  }
  const reset = () => layoutAction('workspace-reset-btn')

  await open()
  await workspace('edit')
  const baseline = await usable()
  assert(baseline.left >= 250 && baseline.right >= 260, JSON.stringify(baseline))
  for (const [width, height] of [[640, 640], [853, 440]]) {
    await size(width, height, 1.5)
    await usable()
    await point(test('second-monitor-toggle-btn'))
    await point(test('second-monitor-picker-trigger'))
    await reset()
    await usable()
    await selectClip('[data-track-section-scroll="video"] [data-timeline-item]')
    await playPause()
    await shot('layout-' + width)
    if (width === 640) {
      await layoutAction('toggle-panel-preview')
      await point('[data-preview-hidden="true"] ' + play)
      const hidden = await dimensions()
      assert(hidden?.clips >= 140, JSON.stringify(hidden))
      await selectClip('[data-track-section-scroll="audio"] [data-timeline-item]')
      await shot('layout-hidden-preview')
      await layoutAction('toggle-panel-preview')
      await usable()

      await workspace('color')
      await layoutAction('toggle-panel-media')
      await point(test('effects-search-input'))
      await click(test('sidebar-tab-media'))
      await point(test('media-import-link'))
      await point(test('color-grading-dock'))
      await shot('layout-color-media')
      await layoutAction('toggle-panel-media')
      await workspace('edit')
      await usable()
    }
  }

  await size(1280, 720)
  const restored = await usable()
  for (const key of ['left', 'right', 'divider']) {
    assert(Math.abs(restored[key] - baseline[key]) < 2, JSON.stringify({ baseline, restored }))
  }
  const split = test('timeline-split-handle')
  const { x, y } = await evaluate((selector) => {
    const r = document.querySelector(selector).getBoundingClientRect()
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 }
  }, split)
  await cdp.drag(x, y, x, 718)
  await sleep(300)
  const bottom = await usable()
  assert(bottom.divider > y + 5, JSON.stringify(bottom))
  await selectClip('[data-track-section-scroll="audio"] [data-timeline-item]')
  await shot('layout-divider-bottom')

  const inspectorEdge = await evaluate((monitor) => {
    const { right, top, height } = document.querySelector(monitor).getBoundingClientRect()
    return { x: right + 3, y: top + height / 2 }
  }, monitor)
  await cdp.drag(inspectorEdge.x, inspectorEdge.y, inspectorEdge.x - 62, inspectorEdge.y)
  await sleep(350)
  await click(test('sidebar-tab-media'))
  await sleep(350)
  const chosen = await usable()
  assert(chosen.left < 50 && chosen.right > baseline.right + 45, JSON.stringify(chosen))
  await size(640, 640, 1.5)
  assert((await usable()).right < chosen.right)
  await workspace('audio')
  await usable()
  await click(test('sidebar-tab-media'))
  await sleep(350)
  const stacked = await usable()
  assert(stacked.left >= 240 && stacked.right < 10, JSON.stringify(stacked))
  await shot('layout-audio-media')
  await workspace('edit')
  await size(1280, 720)
  const grown = await usable()
  assert(grown.left < 50 && Math.abs(grown.right - chosen.right) < 2 &&
    Math.abs(grown.divider - chosen.divider) < 2, JSON.stringify({ chosen, grown }))
  await reset()
  const resetLayout = await usable()
  for (const key of ['left', 'right', 'divider']) {
    assert(Math.abs(resetLayout[key] - baseline[key]) < 2, JSON.stringify(resetLayout))
  }

  await workspace('audio')
  await selectClip(ground)
  assert.equal(await cdp.evalValue('document.querySelector("[data-media-offline-badge]")?.textContent'), undefined)
  assert((await point(test('scene3d-view-select'))).width >= 128)
  for (const mode of ['rotate', 'scale', 'translate']) {
    const button = test('scene3d-gizmo-' + mode)
    await click(button)
    await point(button + '[aria-pressed="true"]')
  }
  await shot('layout-camera-ground')
  await click(test('scene3d-more'))
  for (const id of ['nav-orbit', 'nav-pan', 'nav-dolly', 'nav-roll', 'aim', 'frame', 'focus-layer']) {
    await point(test('scene3d-' + id))
  }
  await sleep(250)
  await shot('layout-camera-tools')
  await click(test('scene3d-nav-pan'))
  await point(test('scene3d-more') + '[aria-expanded="false"]')
  await click(test('scene3d-more'))
  await point(test('scene3d-nav-pan') + '[aria-pressed="true"]')
  await click(test('scene3d-nav-pan'))
  await workspace('edit')
  await usable()
  await point(test('scene3d-nav-pan'))
  await shot('layout-restored')
}
