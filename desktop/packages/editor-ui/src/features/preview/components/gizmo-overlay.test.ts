import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it } from 'vitest'
import { GizmoOverlay } from './gizmo-overlay'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { getResolvedPlaybackFrame } from '@/shared/state/playback/frame-resolution'

describe('GizmoOverlay paused/playback frame behavior (Bugs 3 & 4)', () => {
  beforeEach(() => {
    usePlaybackStore.setState({
      currentFrame: 0,
      currentFrameEpoch: 0,
      isPlaying: false,
      playbackRate: 1,
      previewFrame: null,
      previewFrameEpoch: 0,
      frameUpdateEpoch: 0,
    })
    usePreviewBridgeStore.getState().setDisplayedFrame(null)
  })

  it('renders cleanly and does not leave displayedFrame pinned when paused frame changes', () => {
    const html = renderToStaticMarkup(
      createElement(GizmoOverlay, {
        itemsSnapshot: [],
        containerRect: {
          left: 0,
          top: 0,
          width: 640,
          height: 360,
          right: 640,
          bottom: 360,
          x: 0,
          y: 0,
          toJSON: () => ({}),
        } as DOMRect,
        playerSize: { width: 640, height: 360 },
        projectSize: { width: 1920, height: 1080 },
        zoom: 1,
      }),
    )

    expect(html).toContain('z-40')

    usePreviewBridgeStore.getState().setDisplayedFrame(18)
    usePlaybackStore.getState().setCurrentFrame(25)
    expect(usePreviewBridgeStore.getState().displayedFrame).toBeNull()
    expect(
      getResolvedPlaybackFrame({
        ...usePlaybackStore.getState(),
        displayedFrame: usePreviewBridgeStore.getState().displayedFrame,
      }),
    ).toBe(25)
  })
})
