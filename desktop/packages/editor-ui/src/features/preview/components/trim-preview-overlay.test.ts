import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeAll, describe, expect, it } from 'vitest'
import type { AudioItem, VideoItem } from '@/types/timeline'
import { i18n, i18nReady } from '@/i18n'
import enTrimPreview from '@/i18n/locales/partials/en/trim-preview.json'
import { useItemsStore, useTimelineSettingsStore } from '@/features/preview/deps/timeline-store'
import {
  useRippleEditPreviewStore,
  useSlipEditPreviewStore,
} from '@/features/preview/deps/timeline-edit-preview'
import { TrimPreviewOverlay } from './trim-preview-overlay'

function video(fields: Partial<VideoItem> & Pick<VideoItem, 'id' | 'from' | 'durationInFrames'>): VideoItem {
  return { type: 'video', trackId: 't1', label: `${fields.id}.mp4`, mediaId: `m-${fields.id}`, src: '', ...fields }
}

const A = video({ id: 'a', from: 0, durationInFrames: 30, sourceStart: 100, sourceEnd: 220, speed: 2, sourceFps: 60 })
const B = video({ id: 'b', from: 30, durationInFrames: 60, sourceStart: 50, sourceEnd: 100, sourceFps: 25 })
const VOICE: AudioItem = { id: 's', type: 'audio', trackId: 't3', from: 0, durationInFrames: 30, label: 'voice.wav', mediaId: 'm-s', src: '' }

const render = () => renderToStaticMarkup(createElement(TrimPreviewOverlay))

function ripple(itemId: string, handle: 'start' | 'end', trimDelta: number) {
  useRippleEditPreviewStore.getState().setPreview({
    trimmedItemId: itemId,
    handle,
    trackId: 't1',
    downstreamItemIds: new Set(),
    delta: handle === 'end' ? trimDelta : -trimDelta,
    trimDelta,
  })
}

describe('TrimPreviewOverlay', () => {
  beforeAll(async () => {
    await i18nReady
    // The strings straight from this feature's partial, so a transform cache built before the partial existed
    // cannot hide them.
    i18n.addResourceBundle('en', 'translation', enTrimPreview, true, true)
    useTimelineSettingsStore.getState().setFps(30)
  })

  afterEach(() => {
    useRippleEditPreviewStore.getState().clearPreview()
    useSlipEditPreviewStore.getState().clearPreview()
    useItemsStore.getState().setItems([])
  })

  it('shows nothing while no trim drag is in progress', () => {
    useItemsStore.getState().setItems([A, B])
    expect(render()).toBe('')
  })

  it('labels both halves of a ripple with the clip name and the source timecode of the frame shown', () => {
    useItemsStore.getState().setItems([A, B])
    ripple('a', 'end', -10)
    const html = render()
    expect(html).toContain('data-trim-preview="ripple"')
    expect(html).toMatch(/data-trim-preview-side="outgoing" data-viewer-key="trim-out"[^>]*aria-label="Outgoing"/)
    expect(html).toMatch(/data-trim-preview-side="incoming" data-viewer-key="trim-in"[^>]*aria-label="Incoming"/)
    // A's last frame is source frame 100 + 4 * 19 = 176 of a 60 fps file; B starts on frame 50 of a 25 fps file.
    expect(html).toMatch(/data-trim-preview-label=""[^>]*>a\.mp4<\/span>/)
    expect(html).toMatch(/data-source-frame="176"[^>]*>00:00:02:56<\/span>/)
    expect(html).toMatch(/data-trim-preview-label=""[^>]*>b\.mp4<\/span>/)
    expect(html).toMatch(/data-source-frame="50"[^>]*>00:00:02:00<\/span>/)
  })

  it('says so when there is no clip after the edit', () => {
    useItemsStore.getState().setItems([A, B])
    ripple('b', 'end', 3)
    const html = render()
    expect(html).toContain('data-trim-preview-empty="no-clip-after"')
    expect(html).toContain('No clip after this edit')
  })

  it('names the halves of a slip after the clip’s first and last frames', () => {
    useItemsStore.getState().setItems([A, B])
    useSlipEditPreviewStore.getState().setPreview({ itemId: 'b', trackId: 't1', slipDelta: 4 })
    const html = render()
    expect(html).toContain('data-trim-preview="slip"')
    expect(html).toContain('aria-label="First frame"')
    expect(html).toContain('aria-label="Last frame"')
  })

  it('stays hidden when neither side of the edit is video', () => {
    useItemsStore.getState().setItems([VOICE])
    ripple('s', 'end', -3)
    expect(render()).toBe('')
  })
})
