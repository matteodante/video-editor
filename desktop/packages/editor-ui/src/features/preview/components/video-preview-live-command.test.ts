import { previewWithLayers } from '@/shared/state/preview-bridge/preview-layers'
import { afterEach, expect, it, vi } from 'vitest'
import type { HostBridge } from '@editor/host-bridge'
import { useCompositionNavigationStore, useSessionStore } from '@/features/preview/deps/timeline-store'
import { createPreviewOpenSession } from './video-preview-open-session'
import type { CanonicalProjectDoc } from '@/features/preview/deps/timeline-store'
import { useGizmoStore } from '@/features/preview/stores/gizmo-store'
import { makeTimelineTrack } from '@/features/timeline/test-helpers'
import type { TimelineItem } from '@/types/timeline'
import { createCaptionPreviewCommands } from './video-preview-live-command'

afterEach(() => {
  useGizmoStore.getState().clearPreview()
  useCompositionNavigationStore.setState({ activeCompositionId: null })
})

it('renders temporary transcript layers in each scope and restores the original on cancellation', () => {
  const captions = {
    type: 'transcript' as const, mediaId: 'voice', enabled: true, updatedAt: 1,
    cues: [{ id: 'cue', startSeconds: 0, endSeconds: 1, text: 'Hello' }],
    style: { fontSize: 64 },
  }
  const track = makeTimelineTrack({ id: 'a', kind: 'audio' })
  const clip: TimelineItem = {
    id: 'root', type: 'audio', src: 'voice.wav', mediaId: 'voice', from: 0, durationInFrames: 60,
    trackId: track.id, label: 'Audio', transcriptCaptions: captions,
  }
  const metadata = { width: 1920, height: 1080, fps: 30 }
  const doc: CanonicalProjectDoc = {
    schemaVersion: '2.1', metadata, timeline: {
      tracks: [track], items: [clip], compositions: [{
        ...metadata, fps: 24, id: 'nested', name: 'Nested', durationInFrames: 60,
        tracks: [track], items: [{ ...clip }], transitions: [], keyframes: [],
      }],
    },
  }
  useCompositionNavigationStore.setState({ activeCompositionId: 'nested' })
  const build = createCaptionPreviewCommands()
  const extract = (commands: ReturnType<typeof build>) => commands.flatMap(c =>
    c.op === 'insertItems' ? [[c.composition_id, ...JSON.parse(c.items_json)]] : [])
  const original = build(doc)
  expect(extract(original)).toMatchObject([
    [null, { fontSize: 64, durationInFrames: 30 }],
    ['nested', { fontSize: 64, durationInFrames: 24 }],
  ])
  useGizmoStore.getState().setPropertiesPreviewNew({
    root: { transcriptCaptions: { ...captions, style: { fontSize: 44 } } },
  })
  expect(extract(build(doc))).toMatchObject([
    [null, { fontSize: 64 }],
    ['nested', { fontSize: 44 }],
  ])
  useGizmoStore.getState().clearPreview()
  expect(build(doc)).toBe(original)
  expect(doc.timeline.items).toEqual([clip])
  expect(doc.timeline.tracks).toEqual([track])
  expect(build({ ...doc, timeline: { tracks: [track], items: [] } })).toEqual([])
})

it('resends committed captions when a transaction patch is cancelled without advancing revision', () => {
  const box = { width: 640, height: 360, scale: 1, projectWidth: 640, projectHeight: 360, projectFps: 30, quality: 1 }
  const doc: CanonicalProjectDoc = {
    schemaVersion: '2.1', metadata: { width: 640, height: 360, fps: 30 },
    timeline: { tracks: [makeTimelineTrack({ id: 'a', kind: 'audio' })], items: [{
      id: 'voice', type: 'audio', mediaId: 'voice', src: 'voice.wav', label: 'Voice',
      trackId: 'a', from: 0, durationInFrames: 60,
      transcriptCaptions: {
        type: 'transcript', mediaId: 'voice', enabled: true, updatedAt: 1,
        cues: [{ id: 'cue', startSeconds: 0, endSeconds: 1, text: 'Hello' }],
      },
    }] },
  }
  const previewCommand = vi.fn()
  const patch = vi.fn()
  const host = { session: {}, document: { previewCommand, patch } } as unknown as HostBridge
  const initial = useSessionStore.getState()
  useSessionStore.setState({
    sessionOpen: true, hasPendingBridgeTasks: false, lastCommittedDoc: doc, transactionDepth: 0,
  })
  const session = createPreviewOpenSession({
    host, box, openEngine: vi.fn(), openedRef: { current: { host, box } }, openInFlightRef: { current: null },
    buildDocument: () => ({ ...doc, timeline: { ...doc.timeline, masterBusDb: -6 } }),
    isTimelineLoading: () => false, getActiveGizmoItemId: () => undefined,
    getStreamInfoOnOpen: vi.fn(), onRedraw: vi.fn(), log: vi.fn(), record: vi.fn(),
  })
  try {
    session.push()
    session.push()
    expect(previewCommand).toHaveBeenCalledTimes(1)
    useSessionStore.setState({ transactionDepth: 1 })
    session.push()
    expect(patch).toHaveBeenCalledTimes(1)
    useSessionStore.setState({ transactionDepth: 0 })
    session.push()
    expect(previewCommand).toHaveBeenCalledTimes(2)
    expect(previewCommand.mock.calls[0]).toEqual(previewCommand.mock.calls[1])
    const edit = { op: 'batch' as const, commands: [], cross_scope: false }
    previewWithLayers(host.document, edit, 'nested')
    expect(previewCommand).toHaveBeenLastCalledWith({
      op: 'batch', cross_scope: true, commands: [edit, ...previewCommand.mock.calls[0]![0].commands],
    }, 'nested')
    previewWithLayers(host.document, null, 'nested')
    expect(previewCommand).toHaveBeenLastCalledWith(previewCommand.mock.calls[0]![0], 'nested')
  } finally {
    session.dispose()
    useSessionStore.setState(initial)
  }
})
