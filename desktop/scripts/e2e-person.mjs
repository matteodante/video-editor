// Mouse, keyboard and document readers of the live scripts that act as a person.
import fs from 'node:fs'
import path from 'node:path'
import { captureDirectPreviewPng, comparePngFullFrame, getLiveSessionProject } from './e2e-parity-helpers.mjs'
import { sleep, waitFor } from './e2e-smoke.mjs'

export const CMD = process.platform === 'darwin' ? 4 : 2

export const testId = (id) => `[data-testid=${id}]`

export function assert(condition, message, detail) {
  if (condition) return
  throw new Error(detail === undefined ? message : `${message}: ${JSON.stringify(detail)}`)
}

/** The paths where two documents differ, with both values. */
export function differences(a, b, at = '') {
  if (JSON.stringify(a) === JSON.stringify(b)) return []
  // Reading a number back can change its last digit.
  if (typeof a === 'number' && Math.abs(a - b) <= 1e-12 * Math.abs(a)) return []
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return [[at, a, b]]
  return [...new Set([...Object.keys(a), ...Object.keys(b)])].flatMap((key) => differences(a[key], b[key], `${at}/${key}`))
}

/** Mouse, keyboard and document readers for one session. */
export function person(cdp, outDir) {
  const timeline = async () => (await getLiveSessionProject(cdp)).doc.timeline
  const revision = async () => (await getLiveSessionProject(cdp)).revision
  const key = async (name, code, modifiers = 0) => {
    for (const type of ['keyDown', 'keyUp']) {
      await cdp.send('Input.dispatchKeyEvent', {
        type,
        key: name,
        code: name.length === 1 ? `Key${name.toUpperCase()}` : name,
        windowsVirtualKeyCode: code,
        modifiers,
      })
    }
  }
  const mouse = (type, x, y, buttons) =>
    cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons, clickCount: 1 })
  const locate = (selector) =>
    waitFor(`visible ${selector}`, () =>
      cdp.evalValue(`(() => {
        const e = document.querySelector(${JSON.stringify(selector)})
        if (!e) return null
        const at = () => e.getBoundingClientRect()
        const middle = at()
        const top = document.elementFromPoint(middle.x + middle.width / 2, middle.y + middle.height / 2)
        // What is already in reach stays where it is, as under a person's hand.
        if (!e.contains(top)) e.scrollIntoView({ block: 'center', inline: 'nearest' })
        const r = at()
        return r.width > 0 ? { x: r.x + r.width / 2, y: r.y + r.height / 2, w: r.width, value: e.value ?? '' } : null
      })()`),
    )
  const me = {
    timeline,
    revision,
    locate,
    lane: async (itemId, property, compositionId) => {
      const root = await timeline()
      const scope = compositionId ? root.compositions.find((c) => c.id === compositionId) : root
      const entry = (scope.keyframes ?? []).find((k) => k.itemId === itemId)
      return entry?.lanes?.find((lane) => lane.property === property)?.keyframes ?? []
    },
    async click(selector, count = 1) {
      const at = await locate(selector)
      await cdp.click(at.x, at.y, count)
    },
    async type(selector, text) {
      const at = await locate(selector)
      await cdp.click(at.x, at.y, 1)
      await key('a', 65, CMD)
      await cdp.send('Input.insertText', { text: String(text) })
      await key('Enter', 13)
    },
    /** Replaces the text of a field one letter at a time, and leaves the cursor in it. */
    async write(selector, text) {
      const at = await locate(selector)
      await cdp.click(at.x, at.y, 1)
      await key('a', 65, CMD)
      for (const letter of text) {
        await cdp.send('Input.insertText', { text: letter })
        await sleep(30)
      }
    },
    /** `held` runs before the button is let go. */
    async drag(x, y, dx, dy, held) {
      await mouse('mouseMoved', x, y, 0)
      await mouse('mousePressed', x, y, 1)
      for (let i = 1; i <= 8; i++) {
        await mouse('mouseMoved', x + (dx * i) / 8, y + (dy * i) / 8, 1)
        await sleep(20)
      }
      await held?.()
      await mouse('mouseReleased', x + dx, y + dy, 0)
    },
    /** The list of a system menu is not part of the page, so the choice is made for it. */
    async pick(selector, value) {
      await locate(selector)
      await cdp.evalValue(`(() => {
        const e = document.querySelector(${JSON.stringify(selector)})
        if (![...e.options].some((o) => o.value === '${value}')) throw new Error('no ${value} in ' + e.dataset.testid)
        e.value = '${value}'
        e.dispatchEvent(new Event('change', { bubbles: true }))
      })()`)
      await sleep(250)
    },
    escape: () => key('Escape', 27),
    /** Right-clicks a clip and takes an entry of its menu, named as on screen without its shortcut. */
    async menu(itemId, name) {
      const at = await locate(`[data-timeline-item][data-item-id="${itemId}"]`)
      for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
        await cdp.send('Input.dispatchMouseEvent', { type, x: at.x, y: at.y, button: 'right', buttons: type === 'mousePressed' ? 2 : 0, clickCount: 1 })
      }
      await waitFor(`${name} in the clip menu`, () =>
        cdp.evalValue(`(() => {
          const entry = [...document.querySelectorAll('[role=menuitem]')].find((e) => e.firstChild?.textContent === ${JSON.stringify(name)})
          entry?.setAttribute('data-e2e-menu', 'pick')
          return Boolean(entry)
        })()`),
      )
      await me.click('[data-e2e-menu=pick]')
      await waitFor('the clip menu to close', () => cdp.evalValue(`!document.querySelector('[role=menuitem]')`))
    },
    /** The number a field or a slider shows. */
    shown: (selector) =>
      cdp.evalValue(`(() => {
        const e = document.querySelector(${JSON.stringify(selector)})
        return parseFloat(e.value ?? e.getAttribute('aria-valuetext'))
      })()`),
    undo: () => key('z', 90, CMD),
    shortcut: key,
    /** Clicks made inside select more clips. */
    async withShift(gesture) {
      const click = cdp.click
      cdp.click = async (x, y, clickCount) => {
        for (const type of ['mousePressed', 'mouseReleased']) {
          await cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount, modifiers: 8 })
        }
      }
      try {
        await gesture()
      } finally {
        cdp.click = click
      }
    },
    /** Moves the playhead and waits for the picture and the 3D outlines of that frame. */
    async seek(frame) {
      await mouse('mouseMoved', 800, 20, 0)
      await cdp.evalValue(`window.__m3Seek(${frame})`)
      await waitFor(`frame ${frame} on screen`, () => cdp.evalValue(`window.__m3Presented?.n === ${frame}`))
      await sleep(300)
    },
    async picture(name) {
      const file = path.join(outDir, `${name}.png`)
      await captureDirectPreviewPng(cdp, file)
      return file
    },
    async difference(a, b) {
      const m = await comparePngFullFrame(cdp, fs.readFileSync(a), fs.readFileSync(b))
      return m.meanAbsDiff ?? m.mae ?? m.mean ?? m
    },
    /** The picture once it no longer is `old` and has stayed still for a second. A GPU at rest takes that long to wake. */
    async newPicture(name, old) {
      const file = path.join(outDir, `${name}.png`)
      let last = null
      let stillSince = 0
      return waitFor(`a new picture for ${name}`, async () => {
        const seen = await captureDirectPreviewPng(cdp)
        const isOld = (await comparePngFullFrame(cdp, fs.readFileSync(old), seen)).meanAbsDiff === 0
        if (!last?.equals(seen)) stillSince = Date.now()
        last = seen
        if (isOld || Date.now() - stillSince < 1000) return null
        fs.writeFileSync(file, seen)
        return file
      })
    },
    /** Runs one gesture and requires it to be exactly one revision. */
    async oneEdit(label, gesture) {
      const before = await revision()
      await gesture()
      await waitFor(`${label} to reach the session`, async () => (await revision()) > before)
      await sleep(400)
      const steps = (await revision()) - before
      assert(steps === 1, `${label} must be one revision`, steps)
    },
    /** Undo pressed while the text is still being typed: it is stored as one step and taken back. */
    async undoAtOnce(label, typing) {
      const before = await revision()
      await typing()
      assert((await revision()) === before, `${label} must not be stored while it is typed`)
      await me.undo()
      await waitFor(`undo of ${label}`, async () => (await revision()) >= before + 2)
      await sleep(1200)
      assert((await revision()) === before + 2, `${label} and its undo must be two revisions`, (await revision()) - before)
    },
    /** Marks the first control of a labelled row of the open inspector tab, and returns its selector. `nth` counts the rows of that label. */
    async field(label, nth = 0) {
      const name = `${label.toLowerCase().replaceAll(' ', '-')}-${nth}`
      await waitFor(`the ${label} field`, () =>
        cdp.evalValue(`(() => {
          const text = [...document.querySelectorAll('[role=tabpanel][data-state=active] *')].filter((e) => !e.children.length && e.textContent.trim() === ${JSON.stringify(label)})[${nth}]
          let row = text
          while (row && !row.querySelector('input, [role=slider]')) row = row.parentElement
          row?.querySelector('input, [role=slider]').setAttribute('data-e2e', ${JSON.stringify(name)})
          return Boolean(row)
        })()`),
      )
      return `[data-e2e=${name}]`
    },
    outline: (itemId) =>
      cdp.evalValue(`(() => {
        const e = document.querySelector('[data-testid=layer3d-outline][data-item-id="${itemId}"]')
        if (!e) return null
        const m = e.getScreenCTM()
        return [...e.points].map((p) => [p.x * m.a + m.e, p.y * m.d + m.f])
      })()`),
    selected3d: () =>
      cdp.evalValue(
        `[...document.querySelectorAll('[data-testid=layer3d-outline][data-selected=true]')].map((e) => e.dataset.itemId)`,
      ),
    motionLayers: () =>
      cdp.evalValue(
        `[...document.querySelectorAll('[data-testid^=motion-layer-name-cell-]')].map((e) => e.dataset.testid.slice('motion-layer-name-cell-'.length))`,
      ),
  }
  return me
}
