import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { openProjectFromDashboard, sleep, waitFor, withElectronSession } from './e2e-smoke.mjs'

const editor = path.resolve(import.meta.dirname, '../..')
const fixture = path.join(editor, 'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
const suites = [
  'import', 'identity', 'drop', 'projects', 'effects', 'layout', 'preview',
  'scrub', 'camera', 'pinned', 'handles', 'timing', 'panels', 'curves', 'corners', 'group', 'mixer', 'warp', 'wheel', 'easing',
]

export async function runUX({ product, projectId, launch, output, names, extraSuites = {} }) {
  const failures = []
  const available = [...suites, ...Object.keys(extraSuites)]
  for (const name of names.length ? names : available) {
    assert(available.includes(name), 'Unknown suite: ' + name)
    const { run } = extraSuites[name] ?? await import('./e2e-ux-' + name + '.mjs')
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'ux-' + name + '-'))
    const out = path.join(output, name)
    fs.mkdirSync(out, { recursive: true })
    const profile = path.join(root, 'profile')
    const workspaceDir = path.join(root, 'workspace')
    const cacheDir = path.join(root, 'cache')
    const picker = path.join(root, 'picker.json')
    const savePath = path.join(root, 'reel.mp4')
    console.log(name, out)
    try {
      await launch({ profile, workspaceDir, cacheDir, picker, savePath, out }, async (cdp) => {
        const size = async (width, height, deviceScaleFactor = 1) => {
          await cdp.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false })
          await sleep(350)
        }
        const open = async (id = projectId) => {
          await openProjectFromDashboard(cdp, id)
          await waitFor('editor and first frame', () => cdp.evalValue(
            "!!document.querySelector('[data-engine-preview] canvas') && window.__m3Grab?.('ux-open')",
          ))
        }
        const shot = (label) => cdp.captureScreenshot(path.join(out, label + '.png'))
        const pick = (paths) => fs.writeFileSync(picker, JSON.stringify(paths))
        await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true })
        await size(1280, 720)
        const dashboard = () => cdp.evalValue(`!!document.querySelector('[data-project-id="${projectId}"]')`)
        await waitFor('packaged example', dashboard)
        if (!(await cdp.evalValue("document.documentElement.lang === 'it'"))) {
          await cdp.evalValue("localStorage.setItem('freecut-language', 'it')")
          await cdp.send('Page.reload')
          await waitFor('Italian dashboard', async () =>
            await cdp.evalValue("document.documentElement.lang === 'it'") && await dashboard())
        }
        try {
          await run({ cdp, root, workspaceDir, profile, cacheDir, out, projectId, open, shot, size, fixture, pick, savePath, product })
        } catch (error) {
          await shot('failure').catch(() => {})
          throw error
        }
      })
      console.log('PASS', name)
      fs.rmSync(root, { recursive: true, force: true })
    } catch (error) {
      console.error('FAIL', name, root, error)
      failures.push(error)
    }
  }
  if (failures.length) throw new AggregateError(failures, 'UX regressions')
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  assert(!process.env.EDITOR_E2E_VISIBLE)
  const names = process.argv.slice(2)
  const output = names[0] === '--out-dir' ? names.splice(0, 2)[1] : process.env.EVIDENCE_DIR
  await runUX({
    product: 'editor',
    projectId: 'example-look-no-hands',
    output: output || fs.mkdtempSync(path.join(os.tmpdir(), 'ux-results-')),
    names,
    launch: async ({ profile, workspaceDir, cacheDir, out, picker, savePath }, run) => {
      process.env.EDITOR_EXAMPLES_DIR = path.join(editor, 'docs/examples/library')
      process.env.EDITOR_UX_PICKER = picker
      process.env.EDITOR_SAVE_DIALOG_PATH = savePath
      const audit = await withElectronSession({ userDataDir: profile, workspaceDir, cacheDir, outDir: out, run })
      fs.writeFileSync(path.join(out, 'audit.json'), JSON.stringify(audit, null, 2))
      assert(!audit.leaked && !audit.windowErrorsCount && !audit.exceptions.length && audit.exitCode === 0)
    },
  })
}
