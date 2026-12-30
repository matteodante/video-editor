import assert from 'node:assert/strict'
import path from 'node:path'
import { seedSimpleWorkspace, writeStereoToneWav } from './e2e-cdp-utils.mjs'
import { dispatchOrThrow } from './e2e-parity-helpers.mjs'
import { person } from './e2e-person.mjs'
import { sleep, waitFor } from './e2e-smoke.mjs'

// A steady signal lets the strip meter prove that the provisional edit reached playback.
function seed(root, workspaceDir, fixture) {
  const tones = path.join(root, 'stereo.wav')
  writeStereoToneWav(tones, 20)
  const track = (id, kind, order) => ({
    id, kind, order, name: id, height: 56, visible: true, locked: false, muted: false, solo: false,
  })
  const clip = (type, mediaId, trackId, durationInFrames) => ({
    id: mediaId, type, trackId, mediaId, label: mediaId, from: 0, durationInFrames,
    sourceStart: 0, sourceEnd: durationInFrames, sourceDuration: durationInFrames, sourceFps: 30,
  })
  const project = {
    id: 'mixer-gesture', name: 'Mixer gestures', schemaVersion: '2.1', createdAt: 1, updatedAt: 1,
    revision: 1, duration: 20, metadata: { width: 640, height: 360, fps: 30 },
    media: { movie: fixture, tones },
    timeline: {
      tracks: [
        track('picture', 'video', 0),
        {
          ...track('speech', 'audio', 1),
          dsp: { parametricEq: { enabled: true } },
          plugins: [{
            id: 'level', pluginId: 'builtin.gain', format: 'builtinTest', name: 'Gain', parameters: { 0: 1 },
          }],
        },
      ],
      items: [
        { ...clip('video', 'movie', 'picture', 90), embeddedAudioMuted: true, sourceWidth: 256, sourceHeight: 144 },
        { ...clip('audio', 'tones', 'speech', 600), transcriptCaptions: {
          type: 'transcript', mediaId: 'tones', enabled: true, updatedAt: 1,
          cues: [{ id: 'caption', startSeconds: 0, endSeconds: 18, text: 'Steady tone' }],
          style: { fontSize: 64, color: '#ffffff' },
        } },
      ],
      transitions: [], keyframes: [], compositions: [],
    },
  }
  seedSimpleWorkspace(workspaceDir, project, [
    { id: 'movie', filePath: fixture },
    { id: 'tones', filePath: tones, mimeType: 'audio/wav', width: 0, height: 0, duration: 20, extra: { audioChannels: 2 } },
  ])
  return project.id
}

export async function run({ cdp, root, workspaceDir, fixture, out, open, size, shot }) {
  const id = seed(root, workspaceDir, fixture)
  await cdp.send('Page.reload')
  await size(1600, 1000)
  await open(id)
  const me = person(cdp, out)
  await me.click('[data-testid=workspace-tab-audio]')
  const rack = '[data-strip-dsp-controls=speech] button'
  const voice = '[data-strip-voice-isolation=speech] [role=slider]'
  const eq = '[data-dsp-module=parametricEq] [role=slider]'
  const strip = async () => (await me.timeline()).tracks.find(t => t.id === 'speech')
  const dsp = async () => (await strip()).dsp
  const plugin = '[data-plugin-slot=level] [role=slider]'
  const space = () => cdp.keyChord({ key: ' ', code: 'Space', keyCode: 32 })
  const level = () => cdp.evalValue(`(async () => {
    const t = await window.editorHost.audio.telemetry()
    return t.playing && t.strips.find(s => s.id === 'speech')?.peakL
  })()`)

  async function drag(selector, dx, check, cancel = false) {
    const { x, y } = await me.locate(selector + ' > span:last-child')
    const before = await me.revision()
    const original = await me.shown(selector)
    let held
    await me.drag(x, y, dx, 0, async () => {
      held = await me.shown(selector)
      assert((held - original) * dx > 0, 'digits must follow the pointer')
      await check?.(held)
      assert.equal(await me.revision(), before, 'drag stored an intermediate value')
      if (cancel) await me.escape()
    })
    if (cancel) {
      await waitFor('Escape restores the digits', async () => await me.shown(selector) === original)
      assert.equal(await me.revision(), before)
    }
    return held
  }

  await me.locate(voice)
  await sleep(350)
  const initial = await dsp()
  // The audio command must not hide an attached subtitle on a paused picture.
  await waitFor('captioned picture', () => cdp.evalValue("window.__m3Grab('captioned')"))
  const unchanged = async () => {
    await sleep(220)
    const diff = await cdp.evalValue(`(async () =>
      await window.__m3Grab('duringMix') && window.__m3Diff('captioned','duringMix'))()`)
    assert(typeof diff === 'number' && diff < .001, 'Audio edit changed the captioned image by ' + diff)
  }
  await drag(voice, 18, unchanged, true)
  await unchanged()
  let amount
  await me.oneEdit('compact voice isolation', async () => { amount = await drag(voice, 18) })
  assert.equal((await dsp()).voiceIsolation.amount, amount / 100)
  await me.oneEdit('undo voice isolation', me.undo)
  assert.deepEqual(await dsp(), initial)

  // Mute the disposable player's monitor only. The strip meter is before the monitor.
  await cdp.evalValue('window.editorHost.audio.setMonitor(0, true)')
  await space()
  const baseline = await waitFor('tone on the speech strip', async () => {
    const peak = await level()
    return peak > 0.1 && peak
  })
  await me.click(rack)
  await me.locate('[data-dsp-module=voiceIsolation] [role=slider]')
  await sleep(250)
  await me.click('[data-dsp-module=parametricEq] button')
  await me.locate(eq)
  await sleep(250)
  await drag(eq, -90, async held => {
    assert(held <= -10)
    await waitFor('live EQ attenuation', async () => {
      const peak = await level()
      return peak > 0 && peak < baseline * 0.35
    })
    await shot('eq-live')
  }, true)
  await waitFor('Escape restores the audio', async () => await level() > baseline * 0.9)
  assert.deepEqual(await dsp(), initial)
  let gain
  await me.oneEdit('EQ gain', async () => { gain = await drag(eq, -72) })
  assert.equal((await dsp()).parametricEq.outputGainDb, gain)
  // Start a band drag without pressing Enter first. Its pointerdown stores the
  // typed output gain and the first move can precede the session's reply.
  const frequency = eq + '[aria-valuemax="18000"]'
  const originalHz = await me.shown(frequency)
  const before = await me.revision()
  const at = await me.locate(frequency + ' > span:last-child')
  await me.write(eq + ' > span:last-child', '-6')
  let hz
  await me.drag(at.x, at.y, 12, 0, async () => {
    hz = await me.shown(frequency)
    assert(hz > originalHz, 'the first EQ band follows the pointer')
  })
  await waitFor('typed gain and band as distinct edits', async () => (await me.revision()) === before + 2)
  const edited = (await dsp()).parametricEq
  assert.equal(edited.outputGainDb, -6)
  assert.equal(edited.bands[0].freqHz, hz)

  // Both toggle directions must survive an immediate gain edit.
  const toggle = '[data-dsp-module=parametricEq] [role=switch]'
  const output = await me.locate(eq + ' > span:last-child')
  for (const enabled of [false, true]) {
    const revision = await me.revision()
    const previous = await me.shown(eq)
    await me.click(toggle)
    let held
    await me.drag(output.x, output.y, enabled ? -24 : 18, 0, async () => {
      held = await me.shown(eq)
      assert.notEqual(held, previous)
    })
    await waitFor('EQ toggle then gain', async () => (await me.revision()) === revision + 2)
    const result = (await dsp()).parametricEq
    assert.equal(result.enabled, enabled)
    assert.equal(result.outputGainDb, held)
    assert.equal(result.bands[0].freqHz, hz)
  }
  await me.escape()
  await sleep(250)
  await space()
  for (const enabled of [true, false]) {
    await me.oneEdit('undo gain after toggle', me.undo)
    assert.equal((await dsp()).parametricEq.enabled, enabled)
    await me.oneEdit('undo toggle', me.undo)
    assert.equal((await dsp()).parametricEq.enabled, !enabled)
  }
  assert.deepEqual((await dsp()).parametricEq, edited)
  await me.oneEdit('undo EQ band', me.undo)
  assert.equal((await dsp()).parametricEq.outputGainDb, -6)
  assert.equal((await dsp()).parametricEq.bands[0].freqHz, originalHz)
  await me.oneEdit('undo typed EQ gain', me.undo)
  assert.equal((await dsp()).parametricEq.outputGainDb, gain)
  await me.oneEdit('undo EQ gain', me.undo)
  assert.deepEqual(await dsp(), initial)
  await shot('mixer-restored')

  // Use the packaged worker's own gain insert, without scanning local third-party plug-ins.
  const storedGain = async () => (await strip()).plugins[0].parameters[0]
  await me.seek(5)
  await space()
  await waitFor('tone after undo', async () => await level() > baseline * 0.9)
  await me.click('[data-strip-plugin-trigger=speech]')
  await me.locate(plugin)
  await sleep(250)
  await drag(plugin, -44, async held => {
    assert(held > 0 && held < 0.6)
    await waitFor('live plug-in gain', async () => {
      const peak = await level()
      return peak > 0 && Math.abs(peak / baseline - held) < 0.08
    })
    await shot('plugin-live')
  }, true)
  await waitFor('Escape restores the plug-in gain', async () => await level() > baseline * 0.9)
  assert.equal(await storedGain(), 1)
  await me.oneEdit('plug-in gain', async () => { gain = await drag(plugin, -36) })
  assert.equal(await storedGain(), gain)
  await me.escape()
  await sleep(250)
  await space()
  await me.oneEdit('undo plug-in gain', me.undo)
  assert.equal(await storedGain(), 1)

  // Measure the receiving bus, leaving the level on the source strip unchanged.
  await dispatchOrThrow(cdp, { op: 'addAudioBus', id: 'fx', name: 'FX' })
  await dispatchOrThrow(cdp, { op: 'setAudioSend', strip_id: 'speech', bus_id: 'fx', level_db: -3, pre_fader: true })
  const send = '[data-mixer-strip=speech] [data-mixer-send=fx] [role=slider]'
  const storedSend = async () => (await strip()).sends.find(s => s.busId === 'fx')
  const busLevel = () => cdp.evalValue(`(async () => {
    const t = await window.editorHost.audio.telemetry()
    return t.playing && t.strips.find(s => s.id === 'fx')?.peakL
  })()`)
  await me.locate(send)
  const original = await storedSend()
  await me.seek(5)
  await space()
  const busPeak = await waitFor('tone on the receiving bus', async () => {
    const peak = await busLevel()
    return peak > .01 && peak
  })
  await drag(send, -20, async held => {
    assert(held < -12)
    const ratio = 10 ** ((held - original.levelDb) / 20)
    await waitFor('live send attenuation', async () => {
      const peak = await busLevel()
      return peak > 0 && Math.abs(peak / busPeak - ratio) < .04 && await level() > baseline * .9
    })
    await shot('send-live')
  }, true)
  await waitFor('Escape restores the receiving bus', async () => await busLevel() > busPeak * .9)
  assert.deepEqual(await storedSend(), original)
  await me.oneEdit('send level', async () => { gain = await drag(send, -16) })
  assert.deepEqual(await storedSend(), { ...original, levelDb: gain })
  await space()
  await me.oneEdit('undo send level', me.undo)
  assert.deepEqual(await storedSend(), original)
}
