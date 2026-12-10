import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('sonner', () => ({ toast: { warning: vi.fn(), error: vi.fn(), success: vi.fn(), info: vi.fn() } }))

import { renderToStaticMarkup } from 'react-dom/server'
import type { MouseEvent as ReactMouseEvent } from 'react'
import { toast } from 'sonner'
import type { EditorCommand, HostBridge, SessionBridge } from '@editor/host-bridge'
import { i18n, i18nReady } from '@/i18n'
import { useSelectionStore } from '@/shared/state/selection'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import { useTimelineTrim } from '../hooks/use-timeline-trim'
import { useTimelineSlipSlide } from '../hooks/use-timeline-slip-slide'
import { useItemsStore } from './items-store'
import { useSessionStore } from './session-store'
import { buildCanonicalProjectSnapshot, type CanonicalProjectDoc } from './session-projection'
import { refusedItemId, sessionRefusalReason } from './session-refusal'
import { isReversingVideoRefused, moveItem, removeItems, reverseItems, updateItem } from './actions/item-actions'
import { useReverseConformDialogStore } from './reverse-conform-dialog-store'
import { rippleTrimItem, rollingTrimItems, slideItem, slipItem } from './actions/edit/trim-actions'
import { performInsertEdit, performOverwriteEdit } from './actions/source-edit-actions'
import type { TimelineItem, VideoItem } from '@/types/timeline'

/** The reader's sentence for a reversed video item, as the renderer receives it over IPC. */
const REASON = 'the item `clip-b` is reversed, which v2 does not draw yet'
const OPEN_REFUSAL = `Error invoking remote method 'editor:session:openWithJournal': Error: ${REASON}`
const APPLY_REFUSAL = `Error invoking remote method 'editor:session:applyCommand': Error: ${REASON}`
const NO_SESSION = "Error invoking remote method 'editor:session:applyCommand': Error: no session yet: open a project first"

const clip = (id: string, from: number, extra: Partial<VideoItem> = {}) =>
  makeTimelineVideoItem({ id, trackId: 'v1', from, durationInFrames: 30, sourceStart: 10, sourceEnd: 40, label: `Label ${id}`, ...extra })

interface RefusingSession {
  applied: EditorCommand[]
  /** Open calls started, including one still waiting for `gate`. */
  openCalls: number
  opened: CanonicalProjectDoc[]
  /** While set, an open waits for it. */
  gate: Promise<void> | null
  isOpen: () => boolean
}

/**
 * The test session, made to behave as the engine does with a reversed video item: the open refuses
 * such a project with the reader's sentence, and nothing applies while no session is open.
 */
function installRefusingSession(): RefusingSession {
  installTestSessionBridge()
  const g = globalThis as unknown as { window: { editorHost: Partial<HostBridge> } }
  const base = g.window.editorHost.session as SessionBridge
  let open = false
  const state: RefusingSession = { applied: [], openCalls: 0, opened: [], gate: null, isOpen: () => open }
  const bridge: SessionBridge = {
    ...base,
    openWithJournal: async (json, journalPath, media) => {
      state.openCalls += 1
      if (state.gate) await state.gate
      const doc = JSON.parse(json) as CanonicalProjectDoc
      state.opened.push(doc)
      const reversed = (doc.timeline.items as Array<{ id: string; type: string; isReversed?: boolean }>).find(
        (i) => i.type === 'video' && i.isReversed,
      )
      if (reversed) {
        open = false
        throw new Error(OPEN_REFUSAL.replace('clip-b', reversed.id))
      }
      open = true
      return base.openWithJournal(json, journalPath, media)
    },
    applyCommand: async (command, baseRevision, media) => {
      if (!open) throw new Error(NO_SESSION)
      const cmd = typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command
      // The reader runs on every patch: one that would leave a reversed video item is refused.
      const patched = cmd.op === 'applyJsonPatch' ? (JSON.parse(cmd.patch_json) as { ops: Array<{ value?: { id?: string; type?: string; isReversed?: boolean } }> }) : null
      const reversed = patched?.ops.find((op) => op.value?.type === 'video' && op.value.isReversed)
      if (reversed) throw new Error(APPLY_REFUSAL.replace('clip-b', String(reversed.value!.id)))
      state.applied.push(cmd)
      return base.applyCommand(command, baseRevision, media)
    },
    projectJson: async () => {
      if (!open) throw new Error(NO_SESSION)
      return base.projectJson()
    },
  }
  g.window.editorHost = { ...g.window.editorHost, session: bridge }
  return state
}

async function openRefusedProject(): Promise<RefusingSession> {
  useItemsStore.getState().setItems([clip('clip-a', 0), clip('clip-b', 30, { isReversed: true }), clip('clip-c', 60)])
  const session = installRefusingSession()
  useSessionStore.getState().resetSession()
  const doc = buildCanonicalProjectSnapshot()!
  await expect(useSessionStore.getState().openSessionForProject('p', doc, '/journal', {})).rejects.toThrow(REASON)
  return session
}

const warnings = () => vi.mocked(toast.warning).mock.calls.map((call) => String(call[0]))
const event = (mods: { shiftKey?: boolean; altKey?: boolean } = {}) =>
  ({ button: 0, clientX: 100, clientY: 10, shiftKey: false, altKey: false, ...mods, stopPropagation() {}, preventDefault() {} }) as unknown as ReactMouseEvent

/** Renders a hook once on the server and hands back what it returned. */
function hookResult<T>(useHook: () => T): T {
  let result: T | undefined
  function Harness() {
    result = useHook()
    return null
  }
  renderToStaticMarkup(<Harness />)
  return result!
}

describe('a project the engine refuses to open', () => {
  beforeAll(async () => {
    await i18nReady
  })

  beforeEach(() => {
    vi.mocked(toast.warning).mockClear()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useSelectionStore.getState().setDragState(null)
  })

  afterEach(() => {
    useSessionStore.getState().resetSession()
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    if (g.window?.editorHost) g.window.editorHost = { ...g.window.editorHost, session: undefined }
  })

  it('reads the reader\'s own sentence out of the IPC error and the item it names', () => {
    expect(sessionRefusalReason(new Error(OPEN_REFUSAL))).toBe(REASON)
    expect(sessionRefusalReason(`Error: ${REASON}`)).toBe(REASON)
    expect(refusedItemId(REASON)).toBe('clip-b')
    expect(refusedItemId('a project of no frames')).toBeNull()
  })

  it('records the refusal with the reader\'s reason and leaves the session closed', async () => {
    await openRefusedProject()
    expect(useSessionStore.getState().sessionRefusal).toBe(REASON)
    expect(useSessionStore.getState().sessionOpen).toBe(false)
  })

  it('refuses ripple, roll, slip, slide, insert and overwrite with the reason, sending nothing to the session', async () => {
    const session = await openRefusedProject()
    const before = useItemsStore.getState().items
    await rippleTrimItem('clip-a', 'end', -4)
    await rollingTrimItems('clip-a', 'clip-b', -4)
    await slipItem('clip-c', 4)
    await slideItem('clip-c', 4)
    await performInsertEdit()
    await performOverwriteEdit()
    await useSessionStore.getState().flush()
    expect(warnings()).toEqual(
      (['ripple', 'roll', 'slip', 'slide', 'insert', 'overwrite'] as const).map((kind) =>
        i18n.t(`sessionRefusal.edit.${kind}`, { reason: REASON }),
      ),
    )
    expect(session.applied).toEqual([])
    expect(useItemsStore.getState().items).toBe(before)
  })

  it('refuses ripple and roll drags, and slip and slide drags, before they start', async () => {
    await openRefusedProject()
    const item = useItemsStore.getState().itemById['clip-a']!
    const trim = hookResult(() => useTimelineTrim(item, 300))
    trim.handleTrimStart(event({ shiftKey: true }), 'end')
    trim.handleTrimStart(event({ altKey: true }), 'end')
    const slipSlide = hookResult(() => useTimelineSlipSlide(item, 300))
    slipSlide.handleSlipSlideStart(event(), 'slip')
    slipSlide.handleSlipSlideStart(event(), 'slide')
    expect(warnings()).toEqual(
      (['ripple', 'roll', 'slip', 'slide'] as const).map((kind) => i18n.t(`sessionRefusal.edit.${kind}`, { reason: REASON })),
    )
    expect(useSelectionStore.getState().dragState?.isDragging ?? false).toBe(false)

    // A plain trim is a store edit and still starts.
    trim.handleTrimStart(event(), 'end')
    expect(useSelectionStore.getState().dragState?.isDragging).toBe(true)
  })

  it('opens the session once the offending clip is deleted, drops the refusal and the undo steps the session cannot undo', async () => {
    const session = await openRefusedProject()
    moveItem('clip-c', 90)
    await useSessionStore.getState().flush()
    expect(useSessionStore.getState().sessionRefusal).toBe(REASON)

    removeItems(['clip-b'])
    await useSessionStore.getState().flush()
    const state = useSessionStore.getState()
    expect(state.sessionOpen).toBe(true)
    expect(state.sessionRefusal).toBeNull()
    expect(session.opened.at(-1)!.timeline.items.map((i) => (i as { id: string }).id)).toEqual(['clip-a', 'clip-c'])
    expect(state.canUndo).toBe(false)

    await rippleTrimItem('clip-a', 'end', -4)
    expect(session.applied.map((c) => c.op)).toEqual(['rippleTrim'])
  })

  it('opens the session when the offending clip is unreversed', async () => {
    await openRefusedProject()
    reverseItems(['clip-b'])
    await useSessionStore.getState().flush()
    expect(useSessionStore.getState().sessionOpen).toBe(true)
    expect(useSessionStore.getState().sessionRefusal).toBeNull()
  })

  it('keeps the reason up to date while edits still leave something the engine refuses', async () => {
    await openRefusedProject()
    useItemsStore.getState()._updateItem('clip-a', { isReversed: true } as Partial<TimelineItem>)
    removeItems(['clip-b'])
    await useSessionStore.getState().flush()
    expect(useSessionStore.getState().sessionOpen).toBe(false)
    expect(useSessionStore.getState().sessionRefusal).toBe(REASON.replace('clip-b', 'clip-a'))
  })

  it('applies an edit made while the session opens once, on top of the timeline it opened with', async () => {
    const session = await openRefusedProject()
    let release!: () => void
    session.gate = new Promise((resolve) => (release = resolve))
    removeItems(['clip-b'])
    await vi.waitFor(() => expect(session.openCalls).toBe(2), { timeout: 1000, interval: 1 })
    moveItem('clip-c', 120)
    release()
    session.gate = null
    await useSessionStore.getState().flush()
    expect(session.opened.length).toBe(2)
    expect(session.opened[1]!.timeline.items.map((i) => (i as { id: string }).id)).toEqual(['clip-a', 'clip-c'])
    expect(session.applied.length).toBe(1)
    const sessionDoc = JSON.parse(await window.editorHost!.session!.projectJson()) as CanonicalProjectDoc
    expect((sessionDoc.timeline.items as Array<{ id: string; from: number }>).find((i) => i.id === 'clip-c')?.from).toBe(120)
    expect(useSessionStore.getState().canUndo).toBe(true)
  })

  it('opens once, from the latest timeline, after two edits made before the open runs', async () => {
    const session = await openRefusedProject()
    removeItems(['clip-b'])
    moveItem('clip-c', 120)
    await useSessionStore.getState().flush()
    expect(session.opened.length).toBe(2)
    expect((session.opened[1]!.timeline.items as Array<{ id: string; from: number }>).map((i) => `${i.id}@${i.from}`)).toEqual(['clip-a@0', 'clip-c@120'])
    expect(session.applied).toEqual([])
    expect(useSessionStore.getState().sessionOpen).toBe(true)
  })
})

describe('a change the open session refuses', () => {
  beforeAll(async () => {
    await i18nReady
  })

  beforeEach(async () => {
    vi.mocked(toast.warning).mockClear()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([clip('clip-a', 0), clip('clip-c', 60)])
    installRefusingSession()
    useSessionStore.getState().resetSession()
    await useSessionStore.getState().openSessionForProject('p', buildCanonicalProjectSnapshot()!, '/journal', {})
    useReverseConformDialogStore.getState().close()
  })

  afterEach(() => {
    useSessionStore.getState().resetSession()
    const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }
    if (g.window?.editorHost) g.window.editorHost = { ...g.window.editorHost, session: undefined }
  })

  it('brings the timeline back to the session at once, drops its undo step and tells the user why', async () => {
    expect(useSessionStore.getState().sessionOpen).toBe(true)
    updateItem('clip-a', { isReversed: true } as Partial<TimelineItem>)
    moveItem('clip-c', 90)
    await useSessionStore.getState().flush()
    const items = useItemsStore.getState().itemById
    expect((items['clip-a'] as { isReversed?: boolean }).isReversed ?? false).toBe(false)
    expect(items['clip-c']!.from).toBe(90)
    expect(useSessionStore.getState().undoEntries.map((e) => e.command.type)).toEqual(['MOVE_ITEM'])
    expect(warnings()).toEqual([i18n.t('sessionRefusal.changeRefused', { reason: REASON.replace('clip-b', 'clip-a') })])
    const stored = useSessionStore.getState().lastCommittedDoc!.timeline.items as Array<{ id: string; isReversed?: boolean }>
    expect(stored.find((i) => i.id === 'clip-a')?.isReversed ?? false).toBe(false)
  })

  it('refuses to reverse a video clip up front, before the conform, and lets audio and unreverse through', () => {
    expect(isReversingVideoRefused(['clip-a'])).toBe(true)
    reverseItems(['clip-a'])
    expect(warnings()).toEqual([i18n.t('sessionRefusal.reverseVideoUnavailable')])
    expect(useReverseConformDialogStore.getState().request).toBeNull()
    expect((useItemsStore.getState().itemById['clip-a'] as { isReversed?: boolean }).isReversed ?? false).toBe(false)

    useItemsStore.getState().setItems([
      clip('clip-a', 0, { isReversed: true }),
      { id: 'aud', type: 'audio', trackId: 'v1', from: 30, durationInFrames: 30, label: 'aud', src: 'blob:a', mediaId: 'm' } as TimelineItem,
    ])
    expect(isReversingVideoRefused(['clip-a'])).toBe(false)
    expect(isReversingVideoRefused(['aud'])).toBe(false)
  })
})

