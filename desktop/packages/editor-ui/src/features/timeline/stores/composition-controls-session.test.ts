import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand, SessionDelta } from '@editor/host-bridge'
import type { Project } from '@/types/project'
import type { CompositionItem, TextItem } from '@/types/timeline'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  resetTimelineCompositionTestState,
} from '../test-helpers'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { useItemsStore } from './items-store'
import { buildCanonicalProjectSnapshot, buildMinimalSessionPatch } from './session-projection'
import { buildTimelineFromStores, hydrateTimelineStoresFromProject } from './timeline-persistence'
import { useSessionStore } from './session-store'
import {
  addCompositionControl,
  importTemplatePackage,
  removeCompositionControl,
  renameCompositionControl,
  setCompositionControlOverride,
} from './actions/composition-control-actions'
import { insertCompositionIntoMain } from './actions/composition-actions'

type Doc = {
  timeline: {
    items: Array<Record<string, unknown>>
    compositions?: Array<Record<string, unknown>>
  }
}

const TITLE: TextItem = {
  id: 'title',
  type: 'text',
  trackId: 'tpl-track',
  from: 0,
  durationInFrames: 90,
  label: 'Title',
  text: 'Hello',
  color: '#ffffff',
} as TextItem

function templateComposition(): SubComposition {
  return {
    id: 'tpl',
    name: 'Lower third',
    editorKind: 'composite-2d',
    items: [TITLE],
    tracks: [makeTimelineTrack({ id: 'tpl-track', name: 'V1', order: 0 })],
    transitions: [],
    keyframes: [
      {
        itemId: 'title',
        properties: [],
        controls: [{ id: 'size', name: 'Size', kind: 'slider', value: 24 }],
      } as SubComposition['keyframes'][number],
    ],
    fps: 30,
    width: 1920,
    height: 1080,
    durationInFrames: 90,
  }
}

const INSTANCE: CompositionItem = {
  id: 'inst',
  type: 'composition',
  trackId: 'v1',
  from: 0,
  durationInFrames: 90,
  label: 'Lower third',
  compositionId: 'tpl',
  compositionWidth: 1920,
  compositionHeight: 1080,
}

/**
 * Mirrors the Rust session's template commands (`commands/templates.rs`) on the in-memory test
 * session: promotions with a missing default read it from the composition, overrides land on the
 * instance, and an import adds compositions with no editor kind or display name, as
 * `composition_to_value` writes them.
 */
function mirrorTemplateCommands(sent: EditorCommand[]) {
  const bridge = window.editorHost!.session!
  const original = bridge.applyCommand.bind(bridge)
  let revision = 1000
  vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, base, media) => {
    const cmd = typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command
    sent.push(cmd)
    if (
      cmd.op !== 'setCompositionControls' &&
      cmd.op !== 'setCompositionControlOverride' &&
      cmd.op !== 'importTemplatePackage'
    ) {
      return original(command, base, media)
    }
    const doc = JSON.parse(await bridge.projectJson()) as Doc
    let affectedItemIds: string[] = []
    if (cmd.op === 'setCompositionControls') {
      const composition = doc.timeline.compositions!.find((c) => c.id === cmd.composition_id)!
      const items = composition.items as Array<Record<string, unknown>>
      const controls = cmd.controls.map((control) => {
        const kind = control.property.startsWith('control:') ? control.property.split(':')[1] : 'text'
        const defaultValue =
          control.defaultValue ??
          (kind === 'text' ? items.find((item) => item.id === control.targetItemId)!.text : 24)
        return { ...control, name: control.name ?? control.id, kind, defaultValue }
      })
      composition.compositionControls = controls.length > 0 ? { version: 1, controls } : undefined
    } else if (cmd.op === 'setCompositionControlOverride') {
      const item = doc.timeline.items.find((candidate) => candidate.id === cmd.item_id)!
      const overrides = { ...((item.compositionControlOverrides as Record<string, unknown>) ?? {}) }
      if (cmd.value === null) delete overrides[cmd.control_id]
      else overrides[cmd.control_id] = cmd.value
      item.compositionControlOverrides = Object.keys(overrides).length > 0 ? overrides : undefined
      affectedItemIds = [cmd.item_id]
    } else {
      const pkg = JSON.parse(cmd.package_json) as { root: string; compositions: Array<Record<string, unknown>> }
      const taken = new Set((doc.timeline.compositions ?? []).map((c) => c.id))
      const renamed = (id: string) => (taken.has(id) ? `${id}-2` : id)
      const imported = pkg.compositions.map((c) => {
        const { name: _name, editorKind: _kind, ...rest } = c
        return { ...rest, id: renamed(String(c.id)), name: renamed(String(c.id)) }
      })
      doc.timeline.compositions = [...(doc.timeline.compositions ?? []), ...imported]
      affectedItemIds = [renamed(pkg.root), ...imported.map((c) => String(c.id)).filter((id) => id !== renamed(pkg.root))]
    }
    await bridge.openWithJournal(JSON.stringify(doc), '')
    revision += 1
    const delta: SessionDelta = {
      revision,
      command: cmd.op,
      compositionId: null,
      changes: ['items'],
      affectedItemIds,
      affectedFrameRanges: [],
    }
    return delta
  })
}

async function openSession(): Promise<EditorCommand[]> {
  useCompositionsStore.getState().setCompositions([templateComposition()])
  useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', order: 0 })])
  useItemsStore.getState().setItems([INSTANCE])
  installTestSessionBridge()
  useSessionStore.getState().markSessionOpened(buildCanonicalProjectSnapshot()!, 1)
  const sent: EditorCommand[] = []
  mirrorTemplateCommands(sent)
  return sent
}

const template = () => useCompositionsStore.getState().getComposition('tpl')!
const instance = () => useItemsStore.getState().items.find((item) => item.id === 'inst') as CompositionItem

describe('template controls through the session', () => {
  beforeEach(() => {
    resetTimelineCompositionTestState()
    useSessionStore.getState().resetSession()
  })

  it('promotes text and an Expression Control with typed commands, and the store follows the session', async () => {
    const sent = await openSession()

    const titleId = await addCompositionControl('tpl', { name: 'Title', targetItemId: 'title', property: 'text.text' })
    expect(sent.at(-1)).toEqual({
      op: 'setCompositionControls',
      composition_id: 'tpl',
      controls: [{ id: titleId, name: 'Title', targetItemId: 'title', property: 'text.text' }],
    })
    expect(template().compositionControls?.controls).toEqual([
      { id: titleId, name: 'Title', targetItemId: 'title', property: 'text.text', kind: 'text', defaultValue: 'Hello' },
    ])

    // A second promotion keeps the first (and its default) rather than an earlier view of the composition.
    const sizeId = await addCompositionControl('tpl', {
      name: 'Size',
      targetItemId: 'title',
      property: 'control:slider:size',
    })
    expect(template().compositionControls?.controls.map((c) => [c.id, c.kind, c.defaultValue])).toEqual([
      [titleId, 'text', 'Hello'],
      [sizeId, 'slider', 24],
    ])

    await renameCompositionControl('tpl', sizeId!, 'Font size')
    expect(template().compositionControls?.controls[1]?.name).toBe('Font size')
    expect(sent.at(-1)).toMatchObject({
      controls: [{ id: titleId, defaultValue: 'Hello' }, { id: sizeId, name: 'Font size', defaultValue: 24 }],
    })

    await removeCompositionControl('tpl', titleId!)
    expect(template().compositionControls?.controls.map((c) => c.id)).toEqual([sizeId])
    // The snapshot the next document patch diffs against carries the session's controls.
    expect(
      buildCanonicalProjectSnapshot()?.timeline.compositions?.find((c) => c.id === 'tpl')?.compositionControls
        ?.controls.length,
    ).toBe(1)
  })

  it('sets typed overrides on an instance and clears them with null', async () => {
    const sent = await openSession()
    const sizeId = await addCompositionControl('tpl', {
      name: 'Size',
      targetItemId: 'title',
      property: 'control:slider:size',
    })

    await setCompositionControlOverride('inst', sizeId!, 48)
    expect(sent.at(-1)).toEqual({ op: 'setCompositionControlOverride', item_id: 'inst', control_id: sizeId, value: 48 })
    expect(instance().compositionControlOverrides).toEqual({ [sizeId!]: 48 })

    await setCompositionControlOverride('inst', sizeId!, null)
    expect(sent.at(-1)).toMatchObject({ value: null })
    expect(instance().compositionControlOverrides).toBeUndefined()
  })

  it('imports a package as a named motion composition that can be added to the timeline', async () => {
    await openSession()
    const packageJson = JSON.stringify({
      format: 'video-editor-template',
      version: 1,
      name: 'Lower third',
      root: 'tpl',
      compositions: [{ ...buildCanonicalProjectSnapshot()!.timeline.compositions![0], name: 'tpl' }],
      media: {},
    })

    const rootId = await importTemplatePackage(packageJson, 'Imported third')
    expect(rootId).toBe('tpl-2')
    await useSessionStore.getState().flush()
    expect(useSessionStore.getState().undoDepth).toBe(1)
    const imported = useCompositionsStore.getState().getComposition('tpl-2')
    expect(imported?.editorKind).toBe('composite-2d')
    expect(imported?.name).toBe('Imported third')

    const added = insertCompositionIntoMain('tpl-2')
    expect(added).toMatchObject({ type: 'composition', compositionId: 'tpl-2' })
  })
})

describe('template controls in saved projects and document patches', () => {
  const PROMOTED = {
    version: 1 as const,
    controls: [
      { id: 'title', name: 'Title', targetItemId: 'title', property: 'text.text' as const, kind: 'text' as const, defaultValue: 'Hello' },
      { id: 'size', name: 'Size', targetItemId: 'title', property: 'control:slider:size' as const, kind: 'slider' as const, defaultValue: 24 },
      { id: 'pos', name: 'Position', targetItemId: 'title', property: 'control:point:pos' as const, kind: 'point' as const, defaultValue: [0, 0] },
      { id: 'show', name: 'Show', targetItemId: 'title', property: 'control:checkbox:show' as const, kind: 'checkbox' as const, defaultValue: true },
    ],
  }
  const OVERRIDES = { title: 'Bye', size: 48, pos: [12, -4], show: false }

  beforeEach(() => {
    resetTimelineCompositionTestState()
    useSessionStore.getState().resetSession()
  })

  it('saves and opens Expression Control promotions and typed overrides without loss', async () => {
    const project = {
      id: 'proj-templates',
      name: 'Templates',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 3,
      metadata: { width: 1920, height: 1080, fps: 30 },
      timeline: {
        tracks: [makeTimelineTrack({ id: 'v1', name: 'V1', order: 0 })],
        items: [{ ...INSTANCE, compositionControlOverrides: OVERRIDES }],
        compositions: [{ ...templateComposition(), compositionControls: PROMOTED }],
      },
    } as unknown as Project

    await hydrateTimelineStoresFromProject(project)
    expect(template().compositionControls).toEqual(PROMOTED)
    expect(instance().compositionControlOverrides).toEqual(OVERRIDES)

    const saved = buildTimelineFromStores()
    expect(saved.compositions?.find((c) => c.id === 'tpl')?.compositionControls).toEqual(PROMOTED)
    expect(saved.items.find((item) => item.id === 'inst')?.compositionControlOverrides).toEqual(OVERRIDES)

    await hydrateTimelineStoresFromProject({ ...project, timeline: saved } as Project)
    expect(template().compositionControls).toEqual(PROMOTED)
    expect(instance().compositionControlOverrides).toEqual(OVERRIDES)
  })

  it('carries typed overrides unchanged in a document patch', async () => {
    await openSession()
    const before = buildCanonicalProjectSnapshot()!
    useItemsStore.getState()._updateItem('inst', { compositionControlOverrides: OVERRIDES })
    const after = buildCanonicalProjectSnapshot()!
    const ops = buildMinimalSessionPatch(before, after)?.ops ?? []
    const upsert = ops.find(
      (op) => op.op === 'upsert' && 'value' in op && (op.value as { id?: string }).id === 'inst',
    ) as { value: Record<string, unknown> } | undefined
    expect(upsert?.value.compositionControlOverrides).toEqual(OVERRIDES)
  })
})
