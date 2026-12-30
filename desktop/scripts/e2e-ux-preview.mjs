import assert from 'node:assert/strict'
import { waitFor } from './e2e-smoke.mjs'

async function visiblePicture(cdp) {
  const { data } = await cdp.send('Page.captureScreenshot', { format: 'png' })
  return cdp.evalValue(`(async () => {
    const rect = document.querySelector('[data-player-container]')?.getBoundingClientRect()
    if (!rect || rect.width < 40 || rect.height < 40) return 0
    const png = new Blob([Uint8Array.fromBase64('${data}')], {type:'image/png'})
    const bmp = await createImageBitmap(png)
    const sx = bmp.width / innerWidth
    const sy = bmp.height / innerHeight
    const ctx = new OffscreenCanvas(48, 24).getContext('2d')
    ctx.drawImage(bmp, (rect.x + rect.width * .1) * sx, (rect.y + rect.height * .35) * sy,
      rect.width * .8 * sx, rect.height * .55 * sy, 0, 0, 48, 24)
    bmp.close()
    const bytes = ctx.getImageData(0, 0, 48, 24).data
    let visible = 0
    for (let i = 0; i < bytes.length; i += 4) {
      if (bytes[i] + bytes[i + 1] + bytes[i + 2] > 45) visible++
    }
    return visible / (48 * 24)
  })()`)
}

export async function run({ cdp, open, shot }) {
  await open()
  await waitFor('lit example frame', async () => (await visiblePicture(cdp)) > 0.3)
  await cdp.evalValue(`(() => {
    const sample = new OffscreenCanvas(16, 9).getContext('2d', { willReadFrequently: true })
    const pending = { samples: 0, missing: 0, blank: 0 }
    window.uxMonitor = pending
    function tick() {
      if (!window.uxMonitor) return
      const monitor = document.querySelector('[data-player-container]')
      if (!monitor) pending.missing++
      const status = monitor?.querySelector('[data-preview-pending]')
      if (status) {
        pending.samples++
        const picture = status.parentElement.querySelector(':scope > canvas')
        if (!picture || !status.textContent.trim() || !status.getClientRects().length) {
          pending.blank++
        } else {
          sample.clearRect(0, 0, 16, 9)
          sample.drawImage(picture, 0, 0, 16, 9)
          const data = sample.getImageData(0, 0, 16, 9).data
          if (!data.some((v, i) => i % 4 !== 3 && v > 45)) pending.blank++
        }
      }
      requestAnimationFrame(tick)
    }
    requestAnimationFrame(tick)
  })()`)
  for (const id of ['audio', 'edit', 'color', 'edit']) {
    const prior = await cdp.evalValue('window.__m3Presented.at')
    await cdp.clickSelector('[data-testid=workspace-tab-' + id + ']')
    await waitFor(id + ' active', () => cdp.evalValue(
      `document.querySelector('[data-testid=workspace-tab-${id}]')?.ariaSelected === 'true'`,
    ))
    let ready = false
    const deadline = Date.now() + 12000
    do {
      const lit = await visiblePicture(cdp)
      if (lit <= 0.2) {
        console.error('Monitor at failure', await cdp.evalValue(`({
          ...window.uxMonitor, presented: window.__m3Presented,
          canvases: [...document.querySelectorAll('[data-player-container] canvas')].map(c => [c.width, c.height, c.className])
        })`))
      }
      assert(lit > 0.2, id + ' replaced a visible frame with black (' + lit + ')')
      ready = await cdp.evalValue(`window.__m3Presented?.at > ${prior} && !document.querySelector('[data-preview-pending]')`)
    } while (!ready && Date.now() < deadline)
    assert(ready, id + ' never replaced the previous frame')
    await shot('ready-' + id)
  }
  const transitions = await cdp.evalValue('(() => { const result = window.uxMonitor; delete window.uxMonitor; return result })()')
  console.log('Monitor transitions', transitions)
  assert(transitions.samples > 0, 'No loading status appeared during any workspace switch')
  assert.equal(transitions.missing, 0, 'Workspace hid the entire monitor')
  assert.equal(transitions.blank, 0, 'Monitor lost the picture or status while loading')
}
