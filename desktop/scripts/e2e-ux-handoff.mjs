import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { build } from 'esbuild'

const { chromium, webkit } = createRequire(import.meta.url)('playwright-core')
const { outputFiles } = await build({
  bundle: true,
  write: false,
  jsx: 'automatic',
  define: { 'process.env.NODE_ENV': '"production"' },
  stdin: {
    loader: 'tsx',
    resolveDir: import.meta.dirname,
    contents: `
      import { createRoot } from 'react-dom/client'
      import { flushSync } from 'react-dom'
      import { ProgramPictureScope, ProgramSurface } from '../packages/editor-ui/src/viewport/program-surface'

      const root = createRoot(document.body.appendChild(document.createElement('div')))
      let reveal
      window.mount = ({ project, source, view }) => {
        flushSync(() => root.render(
          <ProgramPictureScope key={project}>
            {view && <ProgramSurface key={view} source={source}>{ready => {
              reveal = ready
              return <div><canvas width={96} height={54} /></div>
            }}</ProgramSurface>}
          </ProgramPictureScope>
        ))
      }
      window.present = () => {
        const ctx = document.querySelector('canvas:not([aria-hidden])').getContext('2d')
        ctx.fillStyle = '#22cc66'
        ctx.fillRect(0, 0, 96, 54)
        flushSync(() => reveal())
      }
    `,
  },
})

for (const engine of [chromium, webkit]) {
  const browser = await engine.launch({ headless: true })
  try {
    const page = await browser.newPage()
    await page.addScriptTag({ content: outputFiles[0].text })
    const mount = (view, source = 'main', project = 'a') =>
      page.evaluate(args => window.mount(args), { project, source, view })
    const present = () => page.evaluate(() => window.present())
    const picture = () => page.evaluate(() => {
      const still = document.querySelector('canvas[aria-hidden]')
      return still ? Array.from(still.getContext('2d').getImageData(5, 5, 1, 1).data) : null
    })
    await mount('edit')
    await present()
    await mount(null)
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    await mount('audio')
    assert.deepEqual(await picture(), [34, 204, 102, 255])
    await mount('color')
    assert.deepEqual(await picture(), [34, 204, 102, 255])
    await present()
    assert.equal(await picture(), null)
    await mount('edit', 'nested')
    assert.equal(await picture(), null)
    await present()
    await mount('edit', 'nested', 'b')
    assert.equal(await picture(), null)
    console.log('PASS', engine.name(), 'delayed preview, rapid switch, composition and project isolation')
  } finally {
    await browser.close()
  }
}
