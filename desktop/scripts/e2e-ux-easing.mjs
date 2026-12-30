import assert from 'node:assert/strict'
import { person } from './e2e-person.mjs'
import { seedSimpleWorkspace, clickTestId, getLiveSessionProject } from './e2e-parity-helpers.mjs'
import { sleep, waitFor } from './e2e-smoke.mjs'

export async function run({ cdp, workspaceDir, out, fixture, open, size, shot }) {
  const film = (id, from, sourceStart) => ({
    id, type: 'video', mediaId: 'film', trackId: 'v1', label: id, from, durationInFrames: 60,
    sourceWidth: 256, sourceHeight: 144, sourceFps: 30, sourceStart, sourceEnd: sourceStart + 60,
    sourceDuration: 90, embeddedAudioMuted: true,
  })
  const project = {
    id: 'transition-easing', name: 'Transition easing', schemaVersion: '2.1', createdAt: 1, updatedAt: 1,
    revision: 1, duration: 4, metadata: { width: 640, height: 360, fps: 30 }, media: {film:fixture},
    timeline: {
      tracks: [{ id:'v1', name:'Film', order:0, kind:'video', visible:true, height:56, muted:false, locked:false, solo:false }],
      items: [film('left',0,0),film('right',60,30)],
      transitions: [{
        id:'fade', type:'crossfade', presentation:'fade', timing:'cubic-bezier',
        bezierPoints: {x1:.42, y1:0, x2:.58, y2:1}, leftClipId:'left', rightClipId:'right',
        trackId:'v1', durationInFrames:24, alignment:.5,
      }],
      keyframes: [], markers: [], compositions: [],
    },
  }
  seedSimpleWorkspace(workspaceDir, project, [{ id:'film', filePath:fixture }])
  await cdp.send('Page.reload')
  await size(1600, 1000)
  await open(project.id)
  const me = person(cdp, out)
  const hit = await waitFor('transition hit zone', () => cdp.evalValue(`(() => {
    const root = document.querySelector('[data-transition-id=fade]')
    if (!root) return null
    root.scrollIntoView({block:'center', inline:'center', behavior:'instant'})
    const body = [...root.querySelectorAll('.pointer-events-auto')].find(
      el => !el.hasAttribute('data-transition-hit-zone') && el.getBoundingClientRect().width > 2)
    const r = (body || root).getBoundingClientRect()
    return r.width > 0 && [r.x + r.width / 2, r.y + r.height / 2]
  })()`))
  await cdp.click(...hit)
  await clickTestId(cdp, 'transition-ease-custom')
  const box = '[data-testid=transition-bezier-popover]'
  const selector = box + ' input[aria-label=x1]'
  await me.locate(selector)
  await sleep(350)
  const shown = () => cdp.evalValue(`Number(document.querySelector('${selector}')?.value)`)
  const stored = async () => (await getLiveSessionProject(cdp)).doc.timeline.transitions[0].bezierPoints.x1
  const baseline = await me.revision()
  const original = await stored()
  for (const cancel of [true,false]) {
    const {x,y} = await me.locate(selector)
    await me.drag(x, y, 18, 0, async () => {
      await waitFor('live curve value', async () => await shown() > original + .1, 3500)
      assert.equal(await me.revision(),baseline)
      assert.equal(await stored(),original)
      if (cancel) await me.escape()
    })
    if (cancel) {
      await waitFor('reset curve value', async () => Math.abs(await shown() - original) < .001)
      assert.equal(await me.revision(),baseline)
    }
  }
  await waitFor('curve persisted once', async () => await me.revision() === baseline + 1 && await stored() > original + .1)
  await shot('curve')
  await me.escape()
  await me.oneEdit('undo curve drag', me.undo)
  assert.equal(await stored(),original)
}
