import fs from 'node:fs'
import path from 'node:path'
import { sleep, waitFor } from './e2e-cdp-utils.mjs'

export class CdpClient {
  constructor(wsUrl, { outDir = null, defaultTimeoutMs = 20000, onClose = null, keys = null } = {}) {
    this.outDir = outDir
    this.defaultTimeoutMs = defaultTimeoutMs
    this._onClose = onClose
    this._keys = keys
    this.ws = new WebSocket(wsUrl)
    this.nextId = 1
    this.pending = new Map()
    this.listeners = new Map()
    this.consoleErrors = []
    this.exceptions = []
    this.ready = new Promise((resolve, reject) => {
      const onOpen = () => {
        cleanup()
        resolve()
      }
      const onErr = (ev) => {
        cleanup()
        reject(new Error(`CDP WebSocket error: ${String(ev?.message ?? ev)}`))
      }
      const cleanup = () => {
        this.ws.removeEventListener('open', onOpen)
        this.ws.removeEventListener('error', onErr)
      }
      this.ws.addEventListener('open', onOpen)
      this.ws.addEventListener('error', onErr)
    })
    this.ws.addEventListener('message', (ev) => {
      let msg
      try {
        msg = JSON.parse(String(ev.data))
      } catch {
        return
      }
      if (typeof msg.id === 'number' && this.pending.has(msg.id)) {
        const entry = this.pending.get(msg.id)
        this.pending.delete(msg.id)
        if (msg.error) {
          entry.reject(new Error(`${entry.method}: ${msg.error.message ?? JSON.stringify(msg.error)}`))
        } else {
          entry.resolve(msg.result ?? {})
        }
      } else if (typeof msg.method === 'string') {
        if (msg.method === 'Runtime.exceptionThrown') {
          const txt =
            msg.params?.exceptionDetails?.exception?.description ||
            msg.params?.exceptionDetails?.text ||
            'exception'
          this.exceptions.push(txt)
        } else if (msg.method === 'Console.messageAdded' && msg.params?.message?.level === 'error') {
          this.consoleErrors.push(msg.params.message.text)
        }
        const set = this.listeners.get(msg.method)
        if (set) {
          for (const fn of set) fn(msg.params ?? {})
        }
      }
    })
  }

  connect() {
    return this.ready
  }

  on(method, fn) {
    if (!this.listeners.has(method)) this.listeners.set(method, new Set())
    this.listeners.get(method).add(fn)
  }

  off(method, fn) {
    this.listeners.get(method)?.delete(fn)
  }

  send(method, params = {}, timeoutMs = this.defaultTimeoutMs) {
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error(`CDP timeout: ${method}`))
      }, timeoutMs)
      this.pending.set(id, {
        method,
        resolve: (v) => {
          clearTimeout(timer)
          resolve(v)
        },
        reject: (e) => {
          clearTimeout(timer)
          reject(e)
        },
      })
      try {
        this.ws.send(JSON.stringify({ id, method, params }))
      } catch (err) {
        clearTimeout(timer)
        this.pending.delete(id)
        reject(err)
      }
    })
  }

  async evalValue(expression) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    })
    if (res.exceptionDetails) {
      throw new Error(
        res.exceptionDetails.exception?.description || res.exceptionDetails.text || 'eval exception',
      )
    }
    return res.result?.value
  }

  eval(expression) {
    return this.evalValue(expression)
  }

  mouse(type, x, y, extra = {}) {
    return this.send('Input.dispatchMouseEvent', { type, x, y, ...extra })
  }

  moveMouse(x, y, buttons = 0, modifiers = 0) {
    return this.mouse('mouseMoved', x, y, { buttons, modifiers })
  }

  async click(x, y, buttonOrCount = 1, clickCount = 1) {
    const button = typeof buttonOrCount === 'string' ? buttonOrCount : 'left'
    const count = typeof buttonOrCount === 'string' ? clickCount : buttonOrCount
    await this.mouse('mouseMoved', x, y, { buttons: 0 })
    await this.mouse('mousePressed', x, y, {
      button,
      clickCount: count,
      buttons: button === 'right' ? 2 : 1,
    })
    await sleep(35)
    await this.mouse('mouseReleased', x, y, { button, clickCount: count, buttons: 0 })
  }

  async clickSelector(selector, label = selector) {
    const point = await waitFor(`clickable ${label}`, () =>
      this.evalValue(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) return null;
        if ('disabled' in el && el.disabled) return null;
        el.scrollIntoView({ behavior: 'instant', block: 'center', inline: 'center' });
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
      })()`),
    )
    await this.click(point.x, point.y)
  }

  async drag(x1, y1, x2, y2, steps = 8, modifiers = 0) {
    await this.moveMouse(x1, y1, 0, modifiers)
    await sleep(40)
    await this.mouse('mousePressed', x1, y1, {
      button: 'left',
      clickCount: 1,
      buttons: 1,
      modifiers,
    })
    for (let i = 1; i <= steps; i++) {
      const t = i / steps
      await this.moveMouse(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t, 1, modifiers)
      await sleep(16)
    }
    await this.mouse('mouseReleased', x2, y2, {
      button: 'left',
      clickCount: 1,
      buttons: 0,
      modifiers,
    })
  }

  async keyChord({ key, code, keyCode, modifiers = 0, settleMs = 25 }) {
    const base = {
      key,
      code,
      windowsVirtualKeyCode: keyCode,
      nativeVirtualKeyCode: keyCode,
      modifiers,
    }
    await this.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...base })
    await sleep(settleMs)
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base })
  }

  async pressKey(key, code, vk, modifiers = 0) {
    await this.keyChord({ key, code, keyCode: vk, modifiers, settleMs: 30 })
  }

  async key(nameOrKey, codeOrModifiers = 0, keyCode = null, modifiers = 0) {
    if (keyCode !== null) {
      await this.keyChord({ key: nameOrKey, code: codeOrModifiers, keyCode, modifiers })
      await sleep(25)
      return
    }
    const spec = this._keys?.[nameOrKey]
    if (!spec) throw new Error(`Unknown CDP key name: ${nameOrKey}`)
    await this.keyChord({
      key: spec.key,
      code: spec.code,
      keyCode: spec.keyCode,
      modifiers: codeOrModifiers,
    })
    await sleep(25)
  }

  async capturePng(fileName) {
    await sleep(180)
    const shot = await this.send('Page.captureScreenshot', { format: 'png' })
    fs.writeFileSync(path.join(this.outDir, fileName), Buffer.from(shot.data, 'base64'))
  }

  async captureScreenshot(filePath, timeoutMs = this.defaultTimeoutMs) {
    const res = await this.send('Page.captureScreenshot', { format: 'png' }, timeoutMs)
    if (typeof res.data !== 'string' || res.data.length === 0) {
      throw new Error(`Empty screenshot for ${filePath}`)
    }
    fs.writeFileSync(filePath, Buffer.from(res.data, 'base64'))
  }

  async capture(file) {
    await sleep(150)
    const shot = await this.send('Page.captureScreenshot', { format: 'png' })
    if (file) fs.writeFileSync(file, Buffer.from(shot.data, 'base64'))
    return shot.data
  }

  close() {
    this._onClose?.(this)
    try {
      this.ws.close()
    } catch {}
  }
}

export async function waitForPageTarget(
  port,
  { timeoutMs = 20000, intervalMs = 150, label = `CDP page target on port ${port}` } = {},
) {
  return waitFor(
    label,
    async () => {
      const res = await fetch(`http://127.0.0.1:${port}/json/list`)
      if (!res.ok) return null
      const targets = await res.json()
      return (
        targets.find(
          (t) =>
            t.type === 'page' &&
            typeof t.webSocketDebuggerUrl === 'string' &&
            !String(t.url || '').startsWith('devtools://'),
        ) ?? null
      )
    },
    timeoutMs,
    intervalMs,
  )
}

export function readLiveLogEvents(logPath) {
  if (!fs.existsSync(logPath)) return []
  return fs
    .readFileSync(logPath, 'utf8')
    .split('\n')
    .flatMap((line) => {
      const trimmed = line.trim()
      if (!trimmed) return []
      try {
        return [JSON.parse(trimmed)]
      } catch {
        return []
      }
    })
}
