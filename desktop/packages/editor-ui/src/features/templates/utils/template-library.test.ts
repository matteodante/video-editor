import { describe, expect, it, vi } from 'vitest'
import type { WorkspaceDirEntry, WorkspaceEntryStat } from '@editor/host-bridge'
import {
  importTemplatePackageFile,
  listProjectTemplates,
  listTemplatePackages,
  readTemplatePackageSummary,
  saveTemplatePackage,
  templatePackageFileName,
} from './template-library'

const CONTROLS = {
  version: 1 as const,
  controls: [
    { id: 'a', name: 'Title', targetItemId: 't', property: 'text.text' as const, kind: 'text' as const, defaultValue: 'Hi' },
    { id: 'b', name: 'Size', targetItemId: 'c', property: 'control:slider:size' as const, kind: 'slider' as const, defaultValue: 4 },
  ],
}

/** A package as `HostBridge.session.templatePackage` returns it. */
function packageJson(name: string, root = 'tpl'): string {
  return JSON.stringify({
    format: 'video-editor-template',
    version: 1,
    name,
    root,
    compositions: [
      { id: 'nested', name: 'nested', items: [], tracks: [] },
      { id: root, name: root, items: [], tracks: [], compositionControls: CONTROLS },
    ],
    media: {},
  })
}

function memoryWorkspace(files: Record<string, string>) {
  const written: Record<string, string> = {}
  const calls: string[] = []
  const workspace = {
    stat: vi.fn(async (relPath: string): Promise<WorkspaceEntryStat> => {
      const isDirectory = Object.keys(files).some((path) => path.startsWith(`${relPath}/`))
      return { exists: isDirectory, isFile: false, isDirectory, size: 0, mtimeMs: 0 }
    }),
    list: vi.fn(async (relPath: string): Promise<WorkspaceDirEntry[]> =>
      Object.keys(files)
        .filter((path) => path.startsWith(`${relPath}/`))
        .map((path) => ({ name: path.slice(relPath.length + 1), kind: 'file' as const })),
    ),
    readText: vi.fn(async (relPath: string) => {
      const text = files[relPath]
      if (text === undefined) throw new Error(`ENOENT ${relPath}`)
      return text
    }),
    ensureDir: vi.fn(async (relPath: string) => {
      calls.push(`ensureDir:${relPath}`)
    }),
    writeText: vi.fn(async (relPath: string, text: string) => {
      calls.push(`writeText:${relPath}`)
      written[relPath] = text
    }),
  }
  return { workspace, written, calls }
}

describe('project templates', () => {
  it('lists compositions that promote controls, by name, with their control count', () => {
    expect(
      listProjectTemplates([
        { id: 'plain', name: 'Plain' },
        { id: 'z', name: 'Zoom title', compositionControls: CONTROLS },
        { id: 'a', name: 'Arrow', compositionControls: { version: 1, controls: [CONTROLS.controls[0]!] } },
      ]),
    ).toEqual([
      { compositionId: 'a', name: 'Arrow', controlCount: 1 },
      { compositionId: 'z', name: 'Zoom title', controlCount: 2 },
    ])
  })
})

describe('template packages in the workspace', () => {
  it('reads a package summary and refuses anything else', () => {
    expect(readTemplatePackageSummary('lower.json', packageJson('Lower third'))).toEqual({
      fileName: 'lower.json',
      name: 'Lower third',
      controlCount: 2,
    })
    expect(readTemplatePackageSummary('x.json', '{"format":"other","version":1}')).toBeNull()
    expect(readTemplatePackageSummary('x.json', 'not json')).toBeNull()
    expect(readTemplatePackageSummary('x.json', packageJson('Broken', 'missing').replace('"root":"missing"', '"root":"gone"'))).toBeNull()
  })

  it('lists the packages in templates/ and treats a missing folder as empty', async () => {
    expect((await listTemplatePackages(memoryWorkspace({}).workspace)).packages).toEqual([])

    const { workspace } = memoryWorkspace({
      'templates/b.json': packageJson('Bumper'),
      'templates/a.json': packageJson('Arrow'),
      'templates/notes.txt': 'ignored',
      'templates/broken.json': '{',
    })
    const listing = await listTemplatePackages(workspace)
    expect(listing.packages.map((entry) => [entry.fileName, entry.name, entry.controlCount])).toEqual([
      ['a.json', 'Arrow', 2],
      ['b.json', 'Bumper', 2],
    ])
    expect(listing.unreadable).toEqual(['broken.json'])
  })

  it('saves a template as templates/<name>.json, creating the folder first', async () => {
    const { workspace, written, calls } = memoryWorkspace({})
    const templatePackage = vi.fn(async (compositionId: string, name: string) => packageJson(name, compositionId))
    const fileName = await saveTemplatePackage({
      session: { templatePackage },
      workspace,
      compositionId: 'tpl',
      name: 'Lower third: v2',
    })
    expect(templatePackage).toHaveBeenCalledWith('tpl', 'Lower third: v2')
    expect(fileName).toBe('Lower third v2.json')
    expect(calls).toEqual(['ensureDir:templates', 'writeText:templates/Lower third v2.json'])
    expect(readTemplatePackageSummary(fileName, written['templates/Lower third v2.json']!)?.name).toBe('Lower third: v2')
  })

  it('imports a saved package with its name', async () => {
    const json = packageJson('Arrow')
    const { workspace } = memoryWorkspace({ 'templates/a.json': json })
    const importPackage = vi.fn(async () => 'tpl-2')
    await expect(importTemplatePackageFile({ workspace, fileName: 'a.json', importPackage })).resolves.toBe('tpl-2')
    expect(importPackage).toHaveBeenCalledWith(json, 'Arrow')

    const bad = memoryWorkspace({ 'templates/x.json': '{}' })
    await expect(importTemplatePackageFile({ workspace: bad.workspace, fileName: 'x.json', importPackage })).rejects.toThrow()
  })

  it('makes file names every platform accepts', () => {
    expect(templatePackageFileName('a/b\\c*?"<>|')).toBe('a b c.json')
    expect(templatePackageFileName('  ...  ')).toBe('template.json')
  })
})
