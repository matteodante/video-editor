import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import path from 'node:path'
import { waitFor } from './e2e-smoke.mjs'

export async function run({ cdp, root, workspaceDir, open, shot, fixture, pick }) {
  const source = path.join(root, 'replacement.mp4')
  const scenes = path.join(path.dirname(fixture), 'scenes-320x180-30fps.mp4')
  const seen = []
  const point = (id) => waitFor(id, () => cdp.evalValue(`(() => {
    const el = document.querySelector('[data-testid="${id}"]')
    if (!el || el.disabled) return null
    const r = el.getBoundingClientRect()
    const x = r.left + r.width / 2, y = r.top + r.height / 2
    return el.contains(document.elementFromPoint(x, y)) ? {x, y} : null
  })()`))
  async function click(id) {
    const { x, y } = await point(id)
    await cdp.click(x, y)
  }

  async function link(clip, modified, mode, width, height) {
    await fs.copyFile(clip, source)
    await fs.utimes(source, modified, modified)
    if (mode === 'pick') {
      await pick([source])
      await click('media-import-link')
    } else {
      const position = await point('media-library-drop')
      const data = { items: [], files: [source], dragOperationsMask: 1 }
      for (const type of ['dragEnter', 'dragOver', 'drop']) {
        await cdp.send('Input.dispatchDragEvent', { type, ...position, data })
      }
    }

    const id = await waitFor(`${mode} replacement ${width}×${height}`, () => cdp.evalValue(`(() => {
      for (const card of document.querySelectorAll('[data-testid="media-card"]')) {
        const id = card.closest('[data-media-id]')?.dataset.mediaId
        if (!id || ${JSON.stringify(seen)}.includes(id) || !card.draggable) continue
        if (card.querySelector('h3')?.textContent !== 'replacement.mp4') continue
        card.scrollIntoView({block:'center', behavior:'instant'})
        if (card.querySelector('img')?.naturalWidth) return id
      }
      return null
    })()`))
    seen.push(id)
    const folder = path.join(workspaceDir, 'media', id)
    const metadata = JSON.parse(await fs.readFile(path.join(folder, 'metadata.json'), 'utf8'))
    assert.equal(metadata.storageType, 'path')
    assert.equal(metadata.filePath, source)
    assert.equal(metadata.fileSize, (await fs.stat(source)).size)
    assert.equal(metadata.fileLastModified, modified * 1000)
    assert.deepEqual([metadata.width, metadata.height], [width, height])
    const poster = await fs.readFile(path.join(folder, 'thumbnail.jpg'))
    assert.ok(poster.length)
    return poster
  }

  await open()
  if (!await cdp.evalValue('!!document.querySelector(\'[data-testid="media-library-drop"]\')')) {
    await click('sidebar-tab-media')
  }
  const time = Math.floor(Date.now() / 1000) - 60
  const first = await link(fixture, time, 'pick', 256, 144)
  const second = await link(scenes, time, 'drop', 320, 180)
  assert.ok(!first.equals(second), 'The replacement must have its own poster')
  const third = await link(fixture, time + 30, 'pick', 256, 144)
  assert.ok(!second.equals(third), 'Picking a changed file must regenerate the poster')
  await shot('import-replaced-source')
}
