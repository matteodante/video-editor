// Loaded with `electron -r` by the live suites: every window of the app is created hidden, never takes focus and still
// draws with the GPU. Windows paints a hidden window about once a second, so the main window renders offscreen there.
const Module = require('node:module')

const load = Module._load
let proxy = null

function hide(electron) {
  const { BrowserWindow, app } = electron
  if (process.env.EDITOR_UX_PICKER) require("./ux-picker.cjs")(electron.dialog, process.env.EDITOR_UX_PICKER)
  if (process.platform === 'darwin') app.setActivationPolicy('prohibited')
  let main = true
  class HiddenWindow extends BrowserWindow {
    constructor(options = {}) {
      const offscreen = process.platform === 'win32' && main
      main = false
      super({
        ...options,
        show: false,
        skipTaskbar: true,
        focusable: false,
        paintWhenInitiallyHidden: true,
        webPreferences: { ...options.webPreferences, ...(offscreen ? { offscreen: true } : {}) },
      })
      this.on('show', () => this.hide())
    }
  }
  return new Proxy(electron, {
    get: (target, key) => (key === 'BrowserWindow' ? HiddenWindow : Reflect.get(target, key)),
  })
}

Module._load = function (request, ...rest) {
  const loaded = load.call(this, request, ...rest)
  if (request !== 'electron') return loaded
  proxy ??= hide(loaded)
  return proxy
}
