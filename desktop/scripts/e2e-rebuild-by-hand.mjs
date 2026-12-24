#!/usr/bin/env node
// Live check, in the standalone app over CDP, that a person can make by hand what an agent made through the CLI.
// The scene is a piece of the shipped example film (e2e-rebuild-reference.mjs): a title with its shadow, animator and
// fade, a card made of a mask and a text and laid in the 3D space, a null that carries the sun, the sky, the fog, the
// motion blur, and a camera with its lens, its focus and its keys.
// It starts from a new project and uses mouse and keyboard only. The values typed are the ones of the reference.
// At the end the two projects must hold the same values and show the same pictures.
// Needs `npm --prefix desktop/apps/standalone run build`.
// Usage: node desktop/scripts/e2e-rebuild-by-hand.mjs [--out-dir <dir>]
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { cleanupScratchDir, clickBackToProjects } from './e2e-parity-helpers.mjs'
import { CMD, assert, differences, person, testId } from './e2e-person.mjs'
import { referenceProject, sameTerms } from './e2e-rebuild-reference.mjs'
import { rebuildScene } from './e2e-rebuild-steps.mjs'
import { assertBuiltArtifacts, openProjectFromDashboard, sleep, waitFor, waitForEditorReady, withElectronSession } from './e2e-smoke.mjs'

const REFERENCE_ID = 'made-by-an-agent'
// The card in focus, on a curve of the camera, and the title coming in, complete and fading.
const FRAMES_SEEN = [0, 30, 45, 100, 150, 205]
// Mean absolute difference, 0 to 1. The curves of the two hands are equal in name and close in shape.
const SAME = 0.002

function outDirFrom(argv) {
  const at = argv.findIndex((arg) => arg.startsWith('--out-dir'))
  if (at < 0) return path.join(os.tmpdir(), `editor-rebuild-by-hand-${Date.now()}`)
  return path.resolve(argv[at].includes('=') ? argv[at].split('=')[1] : argv[at + 1])
}

function seedReference(workspace, project) {
  const dir = path.join(workspace, 'projects', REFERENCE_ID)
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(path.join(dir, 'project.json'), JSON.stringify(project))
  const projects = [{ id: REFERENCE_ID, name: project.name, updatedAt: 1 }]
  fs.writeFileSync(path.join(workspace, 'index.json'), JSON.stringify({ version: '1.0', updatedAt: 1, projects }))
}

async function main() {
  const outDir = outDirFrom(process.argv.slice(2))
  fs.mkdirSync(outDir, { recursive: true })
  assertBuiltArtifacts()
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-rebuild-by-hand-'))
  const dirs = Object.fromEntries(['user', 'workspace', 'cache'].map((name) => [name, path.join(scratch, name)]))
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir)
  const ref = referenceProject(REFERENCE_ID)
  seedReference(dirs.workspace, ref)
  const report = {}
  try {
    await withElectronSession({
      userDataDir: dirs.user,
      workspaceDir: dirs.workspace,
      cacheDir: dirs.cache,
      outDir,
      run: async (cdp, liveLog) => {
        await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true })
        const me = person(cdp, outDir)
        const pictures = async (name) => {
          const files = []
          for (const frame of FRAMES_SEEN) {
            await me.seek(frame)
            files.push(await me.picture(`${name}-${frame}`))
          }
          return files
        }
        try {
          await rebuildScene({ cdp, me, ref })
          const made = sameTerms(await me.timeline())
          const byHand = await pictures('by-hand')
          // The new project is the second folder of the workspace, under an id of its own.
          await me.shortcut('s', 83, CMD)
          const folder = fs.readdirSync(path.join(dirs.workspace, 'projects')).find((name) => name !== REFERENCE_ID)
          const file = path.join(dirs.workspace, 'projects', folder, 'project.json')
          await waitFor('the project on disk', () => JSON.parse(fs.readFileSync(file, 'utf8')).timeline.cameras?.length === 1)
          await clickBackToProjects(cdp)

          await openProjectFromDashboard(cdp, REFERENCE_ID)
          await waitForEditorReady(cdp, liveLog)
          await me.locate(testId('scene3d-cam-pos-x'))
          await sleep(1000)
          const wanted = sameTerms(await me.timeline())
          report.values = differences(wanted, made)
          assert(report.values.length === 0, 'the two projects hold the same values (reference, by hand)', report.values)
          console.log('values: equal')
          const byAgent = await pictures('by-agent')
          report.pictures = {}
          for (const [i, frame] of FRAMES_SEEN.entries()) report.pictures[frame] = await me.difference(byAgent[i], byHand[i])
          const seen = await me.difference(byAgent[0], byAgent.at(-1))
          assert(seen > SAME * 4, 'the pictures of the scene are not empty', seen)
          assert(Object.values(report.pictures).every((d) => d < SAME), 'the two projects show the same pictures', report.pictures)
          console.log('pictures: equal')
        } catch (error) {
          await cdp.capturePng('failure.png').catch(() => {})
          throw error
        }
      },
    })
    report.passed = true
  } finally {
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    cleanupScratchDir(scratch)
  }
  console.log(JSON.stringify(report))
}

main().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
