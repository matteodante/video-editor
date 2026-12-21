import { afterEach, describe, expect, it, vi } from 'vitest'
import type { CanonicalProjectDoc } from '@/features/preview/deps/timeline-store'
import type { ItemEffect } from '@/types/effects'
import { createGradeFrameRenderer } from './grade-comparison-frame'

function documentWithGrade(): CanonicalProjectDoc {
  const effects: ItemEffect[] = ['gpu-color-wheels', 'gpu-gaussian-blur', 'gpu-curves'].map(
    (gpuEffectType, index) => ({
      id: String(index),
      effect: { type: 'gpu-effect', gpuEffectType, params: {} },
      enabled: index !== 2,
    }),
  )
  const item = {
    id: 'v1', type: 'video', inputColor: 'log', trackId: 't1', effects, livePreview: { effects },
  }
  return {
    schemaVersion: '2.1', id: 'test', metadata: { width: 256, height: 144, fps: 30 },
    media: { clip: '/media/source.mp4' },
    timeline: { tracks: [], items: [item], compositions: [{ id: 'c', items: [item] }] },
  } as unknown as CanonicalProjectDoc
}

describe('paused grade comparison', () => {
  afterEach(() => vi.useRealTimers())

  it('renders the same frame and source profile, bypassing only grade effects on a detached copy', async () => {
    vi.useFakeTimers()
    const doc = documentWithGrade()
    const original = JSON.stringify(doc)
    const render = vi.fn(async (_text: string, _frame: number, _media?: Record<string, string>) => 'png')
    const show = vi.fn()
    const request = createGradeFrameRenderer(render, () => doc, vi.fn())
    request(17, show)
    await vi.runAllTimersAsync()
    expect(render).toHaveBeenCalledWith(expect.any(String), 17, doc.media)
    const { timeline } = JSON.parse(render.mock.calls[0]![0])
    for (const item of [timeline.items[0], timeline.compositions[0].items[0]]) {
      expect(item.inputColor).toBe('log')
      for (const stack of [item.effects, item.livePreview.effects]) {
        expect(stack.map((entry: ItemEffect) => entry.enabled)).toEqual([false, true, false])
      }
    }
    expect(show).toHaveBeenCalledWith('png')
    expect(JSON.stringify(doc)).toEqual(original)
  })

  it('coalesces scrubs and discards late results after a seek or leaving comparison', async () => {
    vi.useFakeTimers()
    let finish!: (src: string) => void
    const slow = new Promise<string>((resolve) => { finish = resolve })
    const render = vi.fn().mockReturnValueOnce(slow).mockResolvedValue('latest')
    const show = vi.fn()
    const request = createGradeFrameRenderer(render, documentWithGrade, vi.fn())
    const cancelFirst = request(1, show)
    await vi.runAllTimersAsync()
    cancelFirst()
    request(2, show)()
    request(3, show)
    await vi.runAllTimersAsync()
    expect(render).toHaveBeenCalledTimes(1)
    finish('stale')
    await vi.runAllTimersAsync()
    expect(render.mock.calls.map((call) => call[1])).toEqual([1, 3])
    expect(show.mock.calls).toEqual([['latest']])
  })
})
