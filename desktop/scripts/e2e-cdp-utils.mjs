import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

export async function waitFor(label, fn, timeoutMs = 30000, intervalMs = 100) {
  const deadline = Date.now() + timeoutMs
  let lastErr = null
  while (Date.now() < deadline) {
    try {
      const val = await fn()
      if (val) return val
    } catch (err) {
      lastErr = err
    }
    await sleep(intervalMs)
  }
  const extra = lastErr ? ` (${lastErr.message ?? String(lastErr)})` : ''
  throw new Error(`Timed out waiting for ${label}${extra}`)
}

export function parseArgs(argv, options = {}) {
  const opts = typeof options === 'string' ? { defaultPrefix: options } : options
  let outDir =
    opts.defaultOutDir ??
    path.join(os.tmpdir(), `${opts.defaultPrefix ?? 'editor-e2e'}-${Date.now()}`)
  let skipPerf = false
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    if (arg.startsWith('--out-dir=')) {
      outDir = path.resolve(arg.slice('--out-dir='.length))
    } else if (arg === '--out-dir' && argv[i + 1]) {
      outDir = path.resolve(argv[++i])
    } else if (opts.withSkipPerf && arg === '--skip-perf') {
      skipPerf = true
    }
  }
  const result = { outDir }
  if (opts.withOnly) {
    const only = argv
      .find((arg) => arg.startsWith('--only='))
      ?.slice('--only='.length)
      .split(',')
    result.wants = (part) => !only || only.includes(part)
  }
  if (opts.withSkipPerf) {
    result.skipPerf = skipPerf
  }
  return result
}

export function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer()
    srv.unref()
    srv.on('error', reject)
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address()
      const port = typeof addr === 'object' && addr ? addr.port : 0
      srv.close((err) => (err ? reject(err) : resolve(port)))
    })
  })
}

export function makeVideoItem({
  id,
  trackId,
  from,
  durationInFrames,
  label,
  sourceStart = 0,
  sourceEnd = Math.min(90, durationInFrames),
  effects = null,
  withVignette = false,
}) {
  const resolvedEffects =
    effects ??
    (withVignette
      ? [
          {
            id: `${id}-fx0`,
            enabled: true,
            effect: {
              type: 'gpu-effect',
              gpuEffectType: 'gpu-vignette',
              params: { intensity: 0.45, radius: 0.65, softness: 0.35 },
            },
          },
        ]
      : [])
  return {
    id,
    type: 'video',
    trackId,
    from,
    durationInFrames,
    label,
    mediaId: 'clip0',
    sourceWidth: 256,
    sourceHeight: 144,
    sourceFps: 30,
    sourceStart,
    sourceEnd,
    sourceDuration: 90,
    embeddedAudioMuted: true,
    volume: -60,
    effects: resolvedEffects,
    transform: {
      x: 0,
      y: 0,
      width: 640,
      height: 360,
      rotation: 0,
      opacity: 1,
      aspectRatioLocked: true,
    },
  }
}

export async function mouseDrag(cdp, x1, y1, x2, y2, steps = 10) {
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x1, y: y1, buttons: 0 })
  await sleep(30)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mousePressed',
    x: x1,
    y: y1,
    button: 'left',
    clickCount: 1,
    buttons: 1,
  })
  await sleep(40)
  for (let i = 1; i <= steps; i++) {
    const t = i / steps
    await cdp.send('Input.dispatchMouseEvent', {
      type: 'mouseMoved',
      x: x1 + (x2 - x1) * t,
      y: y1 + (y2 - y1) * t,
      button: 'left',
      buttons: 1,
    })
    await sleep(16)
  }
  await sleep(30)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mouseReleased',
    x: x2,
    y: y2,
    button: 'left',
    clickCount: 1,
    buttons: 0,
  })
  await sleep(160)
}

export async function getElementRect(cdp, selector, label) {
  return waitFor(label, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return null;
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height, x: r.left + r.width / 2, y: r.top + r.height / 2 };
    })()`),
  )
}

export async function getItemFromSession(cdp, itemId, compositionId = null) {
  const doc = await cdp.evalValue(
    `(async () => JSON.parse(await window.editorHost.session.projectJson()))()`,
  )
  if (compositionId) {
    const comp = (doc.timeline?.compositions ?? []).find((c) => c.id === compositionId)
    return (comp?.items ?? []).find((i) => i.id === itemId) ?? null
  }
  return (doc.timeline?.items ?? []).find((i) => i.id === itemId) ?? null
}

export async function readPropertyInput(cdp, rowLabelPattern, index = 0) {
  return waitFor(`PropertyRow input ${rowLabelPattern}[${index}]`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      for (const span of document.querySelectorAll('span')) {
        if (!re.test((span.textContent || '').trim())) continue;
        const row = span.parentElement;
        if (!row) continue;
        const inputs = Array.from(row.querySelectorAll('input')).filter((i) => {
          const r = i.getBoundingClientRect();
          return r.width > 0 && r.height > 0;
        });
        const inp = inputs[${index}];
        if (!inp) continue;
        return { value: inp.value, num: Number(String(inp.value).replace(/[^0-9.+-]/g, '')) };
      }
      return null;
    })()`),
  )
}

export async function readPropertySlider(cdp, rowLabelPattern) {
  return waitFor(`PropertyRow slider ${rowLabelPattern}`, () =>
    cdp.evalValue(`(() => {
      const re = new RegExp(${JSON.stringify(rowLabelPattern)}, 'i');
      for (const span of document.querySelectorAll('span')) {
        if (!re.test((span.textContent || '').trim())) continue;
        const slider = span.parentElement?.querySelector('[role="slider"]');
        if (!slider) continue;
        slider.scrollIntoView({ block: 'center', inline: 'center' });
        const r = slider.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) continue;
        const ariaNow = slider.getAttribute('aria-valuenow');
        const txt = (slider.textContent || '').trim();
        const num = ariaNow !== null ? Number(ariaNow) : Number(txt.replace(/[^0-9.+-]/g, ''));
        return {
          x: r.left + r.width / 2,
          y: r.top + r.height / 2,
          num: Number.isFinite(num) ? num : null,
          text: txt,
        };
      }
      return null;
    })()`),
  )
}

export async function setPropertySlider(cdp, rowLabelPattern, textValue) {
  const sl = await readPropertySlider(cdp, rowLabelPattern)
  await cdp.click(sl.x, sl.y, 1)
  const opened = await waitFor(
    `inline input ${rowLabelPattern}`,
    () => cdp.evalValue(`Boolean(document.activeElement && document.activeElement.tagName === 'INPUT')`),
    1500,
  ).catch(() => false)
  if (!opened) {
    const again = await readPropertySlider(cdp, rowLabelPattern)
    await cdp.click(again.x, again.y, 2)
    await waitFor(
      `inline input dblclick ${rowLabelPattern}`,
      () => cdp.evalValue(`Boolean(document.activeElement && document.activeElement.tagName === 'INPUT')`),
      5000,
    )
  }
  await cdp.evalValue(`document.activeElement?.select?.()`)
  await cdp.send('Input.insertText', { text: String(textValue) })
  await sleep(60)
  await cdp.keyChord({ key: 'Enter', code: 'Enter', keyCode: 13 })
  await sleep(180)
}

export async function escapeCancelMouseDrag(cdp, x, y, dx, dy, { midDrag = null, afterEscMs = 180, afterReleaseMs = 180 } = {}) {
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, buttons: 0 })
  await sleep(25)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mousePressed',
    x,
    y,
    button: 'left',
    clickCount: 1,
    buttons: 1,
  })
  await sleep(35)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mouseMoved',
    x: x + dx,
    y: y + dy,
    button: 'left',
    buttons: 1,
  })
  await sleep(50)
  if (midDrag) await midDrag()
  await cdp.keyChord({ key: 'Escape', code: 'Escape', keyCode: 27 })
  if (afterEscMs > 0) await sleep(afterEscMs)
  await cdp.send('Input.dispatchMouseEvent', {
    type: 'mouseReleased',
    x: x + dx,
    y: y + dy,
    button: 'left',
    clickCount: 1,
    buttons: 0,
  })
  if (afterReleaseMs > 0) await sleep(afterReleaseMs)
}

export async function readGizmo3dAxisMidpoint(cdp, axis, label) {
  const testId = `gizmo3d-translate-${axis}`
  return waitFor(label, () =>
    cdp.evalValue(`(() => {
      const ln = document.querySelector('[data-testid=${JSON.stringify(testId)}] line');
      const svg = ln?.closest('svg')?.getBoundingClientRect();
      if (!ln || !svg) return null;
      const x = svg.left + (Number(ln.getAttribute('x1')) + Number(ln.getAttribute('x2'))) / 2;
      const y = svg.top + (Number(ln.getAttribute('y1')) + Number(ln.getAttribute('y2'))) / 2;
      return Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
    })()`),
  )
}

export async function readDopesheetInput(cdp, { shellTestId, ariaLabelPattern = null, property = null }) {
  const desc = property ?? ariaLabelPattern ?? 'input'
  return waitFor(`dopesheet input ${desc}`, () =>
    cdp.evalValue(`(() => {
      const shell = document.querySelector('[data-testid=${JSON.stringify(shellTestId)}]');
      if (!shell) return null;
      let el = null;
      if (${JSON.stringify(property)}) {
        el = shell.querySelector('input[data-dopesheet-property=' + ${JSON.stringify(property ? property.toLowerCase() : '')} + ']:enabled');
      } else {
        const re = new RegExp(${JSON.stringify(ariaLabelPattern)}, 'i');
        el = Array.from(shell.querySelectorAll('input[aria-label]')).find(
          (i) => !i.disabled && re.test(i.getAttribute('aria-label') || ''),
        ) || null;
      }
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

export function blendSrgb(fg, bg, alpha) {
  return [0, 1, 2].map((i) => fg[i] * alpha + bg[i] * (1 - alpha))
}

export function invertSrgb(rgb) {
  return rgb.map((c) => Math.max(0, 1 - c))
}

export function writeStereoToneWav(wavPath, durationSec = 4, sampleRate = 48000) {
  const numSamples = Math.round(durationSec * sampleRate)
  const numChannels = 2
  const bitsPerSample = 16
  const byteRate = sampleRate * numChannels * (bitsPerSample / 8)
  const blockAlign = numChannels * (bitsPerSample / 8)
  const dataBytes = numSamples * blockAlign
  const buf = Buffer.alloc(44 + dataBytes)
  buf.write('RIFF', 0)
  buf.writeUInt32LE(36 + dataBytes, 4)
  buf.write('WAVE', 8)
  buf.write('fmt ', 12)
  buf.writeUInt32LE(16, 16)
  buf.writeUInt16LE(1, 20)
  buf.writeUInt16LE(numChannels, 22)
  buf.writeUInt32LE(sampleRate, 24)
  buf.writeUInt32LE(byteRate, 28)
  buf.writeUInt16LE(blockAlign, 32)
  buf.writeUInt16LE(bitsPerSample, 34)
  buf.write('data', 36)
  buf.writeUInt32LE(dataBytes, 40)

  const amp = 0.5 * 32767
  for (let i = 0; i < numSamples; i++) {
    const t = i / sampleRate
    const left = Math.round(amp * Math.sin(2 * Math.PI * 440 * t))
    const right = Math.round(amp * Math.sin(2 * Math.PI * 880 * t))
    const off = 44 + i * 4
    buf.writeInt16LE(left, off)
    buf.writeInt16LE(right, off + 2)
  }
  fs.writeFileSync(wavPath, buf)
}

export function decodeFrameCodedRgb(rgb) {
  const fromR = (rgb[0] * 255 - 30) / 2
  const fromG = (220 - rgb[1] * 255) / 2
  return {
    fromR: Number(fromR.toFixed(2)),
    fromG: Number(fromG.toFixed(2)),
    avg: Number(((fromR + fromG) / 2).toFixed(2)),
  }
}

export function seedSimpleWorkspace(workspaceDir, projectOrDocs, mediaEntries = [], options = {}) {
  const now = options.now ?? Date.now()
  const docs = Array.isArray(projectOrDocs) ? projectOrDocs : [projectOrDocs]
  fs.mkdirSync(workspaceDir, { recursive: true })
  if (options.writeIndex !== false) {
    const projectsIndex = docs.map((d) => ({
      id: d.id,
      name: d.name,
      updatedAt: now,
      ...(options.indexExtra ? options.indexExtra(d) : {}),
    }))
    fs.writeFileSync(
      path.join(workspaceDir, 'index.json'),
      JSON.stringify(
        { version: options.indexVersion ?? '1.0', updatedAt: now, projects: projectsIndex },
        null,
        2,
      ),
    )
  }
  for (const entry of mediaEntries) {
    const stat = fs.statSync(entry.filePath)
    const mediaDir = path.join(workspaceDir, 'media', entry.id)
    fs.mkdirSync(mediaDir, { recursive: true })
    const meta = {
      ...(entry.base ?? {}),
      id: entry.id,
      storageType: 'path',
      filePath: entry.filePath,
      fileName: entry.fileName ?? path.basename(entry.filePath),
      fileSize: stat.size,
      mimeType: entry.mimeType ?? 'video/mp4',
      duration: entry.duration ?? 3,
      width: entry.width ?? 256,
      height: entry.height ?? 144,
      fps: entry.fps ?? 30,
      ...(entry.frameRateIsConstant === null
        ? {}
        : { frameRateIsConstant: entry.frameRateIsConstant ?? true }),
      ...(entry.extra ?? {}),
      createdAt: now,
      updatedAt: now,
    }
    fs.writeFileSync(path.join(mediaDir, 'metadata.json'), JSON.stringify(meta, null, 2))
  }
  const mediaLinks = {
    version: '1.0',
    mediaIds: mediaEntries.map((e) => ({ id: e.id, addedAt: now })),
  }
  let firstProjectFile = null
  for (const projectDoc of docs) {
    const projDir = path.join(workspaceDir, 'projects', projectDoc.id)
    fs.mkdirSync(projDir, { recursive: true })
    if (options.writeMediaLinks !== false) {
      fs.writeFileSync(path.join(projDir, 'media-links.json'), JSON.stringify(mediaLinks, null, 2))
    }
    const projectFile = path.join(projDir, 'project.json')
    fs.writeFileSync(projectFile, JSON.stringify(projectDoc, null, 2))
    if (!firstProjectFile) firstProjectFile = projectFile
  }
  return firstProjectFile
}
