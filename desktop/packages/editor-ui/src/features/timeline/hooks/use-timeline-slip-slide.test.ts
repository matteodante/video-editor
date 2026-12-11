import { describe, expect, it } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { makeTimelineAudioItem, makeTimelineVideoItem } from '../test-helpers'
import {
  clampSlideDeltaToPreserveTransitionsWithContextImpl,
  computeJointSlideSlips,
  type SlideParticipantConstraintContext,
} from './use-timeline-slip-slide'

const FPS = 30

function makeCrossfade(
  id: string,
  leftClipId: string,
  rightClipId: string,
  trackId: string,
  durationInFrames: number,
  alignment: number = 0.5,
): Transition {
  return {
    id,
    type: 'crossfade',
    presentation: 'fade',
    timing: 'linear',
    leftClipId,
    rightClipId,
    trackId,
    durationInFrames,
    alignment,
  } as Transition
}

function makeParticipantContext(
  participant: TimelineItem,
  leftAdjacent: TimelineItem | null,
  rightAdjacent: TimelineItem | null,
): SlideParticipantConstraintContext {
  return {
    participant,
    leftAdjacent,
    rightAdjacent,
    nearestNeighbors: { leftNeighbor: leftAdjacent, rightNeighbor: rightAdjacent },
    excludeIds: new Set<string>(),
    leftAdjacentNearestStart: null,
    rightAdjacentNearestEnd: null,
  }
}

describe('use-timeline-slip-slide transition parity with Rust slide_preview_bounds', () => {
  it('slips linked counterpart along with a through-edit anchor even when counterpart neighbours are not a through-edit', () => {
    // Anchor on V1 is a 3-piece through-edit (same originId/mediaId, contiguous source frames).
    const vLeft = makeTimelineVideoItem({
      id: 'v-left',
      trackId: 'v1',
      from: 0,
      durationInFrames: 50,
      mediaId: 'm1',
      originId: 'orig-1',
      sourceStart: 0,
      sourceEnd: 50,
      sourceDuration: 200,
    })
    const vMid = makeTimelineVideoItem({
      id: 'v-mid',
      trackId: 'v1',
      from: 50,
      durationInFrames: 40,
      mediaId: 'm1',
      originId: 'orig-1',
      linkedGroupId: 'grp-1',
      sourceStart: 50,
      sourceEnd: 90,
      sourceDuration: 200,
    })
    const vRight = makeTimelineVideoItem({
      id: 'v-right',
      trackId: 'v1',
      from: 90,
      durationInFrames: 50,
      mediaId: 'm1',
      originId: 'orig-1',
      sourceStart: 90,
      sourceEnd: 140,
      sourceDuration: 200,
    })

    // Linked video counterpart on V2 sits between UNRELATED clips (not a through-edit on V2),
    // and carries a 20-frame centered transition at its left cut (needs 10 frames of head handle).
    // Counterpart starts at sourceStart = 15 (only 15 frames of head handle).
    // Sliding left by -10 slips BOTH anchor AND counterpart by -10 -> counterpart sourceStart becomes 5 (< 10 needed for transition!).
    // Rust's `slide_slips` slips the counterpart by -10 (clamped to -5 to preserve its 10-frame incoming handle).
    const v2Left = makeTimelineVideoItem({
      id: 'v2-left',
      trackId: 'v2',
      from: 0,
      durationInFrames: 50,
      mediaId: 'other-left',
      originId: 'orig-other-l',
      sourceStart: 0,
      sourceEnd: 50,
      sourceDuration: 200,
    })
    const v2Mid = makeTimelineVideoItem({
      id: 'v2-mid',
      trackId: 'v2',
      from: 50,
      durationInFrames: 40,
      mediaId: 'm2',
      originId: 'orig-2',
      linkedGroupId: 'grp-1',
      sourceStart: 15,
      sourceEnd: 55,
      sourceDuration: 200,
    })
    const v2Right = makeTimelineVideoItem({
      id: 'v2-right',
      trackId: 'v2',
      from: 90,
      durationInFrames: 50,
      mediaId: 'other-right',
      originId: 'orig-other-r',
      sourceStart: 20,
      sourceEnd: 70,
      sourceDuration: 200,
    })

    const transitionOnCounterpart = makeCrossfade('t-v2', 'v2-left', 'v2-mid', 'v2', 20, 0.5)
    const items = [vLeft, vMid, vRight, v2Left, v2Mid, v2Right]
    const itemsById = new Map(items.map((item) => [item.id, item]))

    // Verify joint slip applies to both vMid and v2Mid.
    const slips = computeJointSlideSlips(vMid, vLeft, vRight, [v2Mid], -10, FPS)
    expect(slips.get('v-mid')).toBe(-10)
    expect(slips.get('v2-mid')).toBe(-10)

    // With per-clip continuity, v2Mid would NOT have slipped, so delta = -10 would wrongly look valid.
    // With Rust-parity joint slips, delta = -10 leaves v2Mid with only 5 frames of head handle (< 10),
    // so the slide must clamp to -5 (leaving 10 frames of head handle).
    const clamped = clampSlideDeltaToPreserveTransitionsWithContextImpl(
      -10,
      {
        currentItem: vMid,
        leftNeighbor: vLeft,
        rightNeighbor: vRight,
        participantContexts: [makeParticipantContext(v2Mid, v2Left, v2Right)],
        relatedTransitions: [transitionOnCounterpart],
        itemsById,
      },
      FPS,
    )
    expect(clamped).toBe(-5)
  })

  it('clamps joint continuity slip against a tighter linked counterpart so anchor transitions stay valid', () => {
    // Anchor on V1 is a through-edit with 20 frames of tail handle (sourceEnd=180, sourceDuration=200),
    // and has a 20-frame centered transition at its right cut (needs 10 frames of tail handle on vMid).
    const vLeft = makeTimelineVideoItem({
      id: 'v-left',
      trackId: 'v1',
      from: 0,
      durationInFrames: 50,
      mediaId: 'm1',
      originId: 'orig-1',
      sourceStart: 90,
      sourceEnd: 140,
      sourceDuration: 200,
    })
    const vMid = makeTimelineVideoItem({
      id: 'v-mid',
      trackId: 'v1',
      from: 50,
      durationInFrames: 40,
      mediaId: 'm1',
      originId: 'orig-1',
      linkedGroupId: 'grp-1',
      sourceStart: 140,
      sourceEnd: 180,
      sourceDuration: 200,
    })
    const vRight = makeTimelineVideoItem({
      id: 'v-right',
      trackId: 'v1',
      from: 90,
      durationInFrames: 50,
      mediaId: 'm1',
      originId: 'orig-1',
      sourceStart: 180,
      sourceEnd: 230,
      sourceDuration: 300,
    })

    // Linked audio counterpart on A1 has ZERO remaining tail handle (sourceEnd=100, sourceDuration=100).
    // In Rust `slide_slips`, the audio counterpart clamps the joint slip to 0, so NEITHER vMid NOR aMid slips!
    // Because vMid does NOT slip on +15, vMid keeps its 20-frame tail handle, so the transition stays valid at +15!
    const aMid = makeTimelineAudioItem({
      id: 'a-mid',
      trackId: 'a1',
      from: 50,
      durationInFrames: 40,
      mediaId: 'm-audio',
      originId: 'orig-a',
      linkedGroupId: 'grp-1',
      sourceStart: 60,
      sourceEnd: 100,
      sourceDuration: 100,
      sourceFps: FPS,
    })

    const transitionOnAnchor = makeCrossfade('t-v1', 'v-mid', 'v-right', 'v1', 20, 0.5)
    const items = [vLeft, vMid, vRight, aMid]
    const itemsById = new Map(items.map((item) => [item.id, item]))

    // Counterpart clamps joint slip to 0.
    const slips = computeJointSlideSlips(vMid, vLeft, vRight, [aMid], 15, FPS)
    expect(slips.size).toBe(0)

    // Since vMid does not slip, its tail handle stays 20 (>= 10 needed) and vRight gains head handle (+15).
    const clamped = clampSlideDeltaToPreserveTransitionsWithContextImpl(
      15,
      {
        currentItem: vMid,
        leftNeighbor: vLeft,
        rightNeighbor: vRight,
        participantContexts: [makeParticipantContext(aMid, null, null)],
        relatedTransitions: [transitionOnAnchor],
        itemsById,
      },
      FPS,
    )
    expect(clamped).toBe(15)
  })

  it('does not slip a linked participant when the anchor itself is not a through-edit', () => {
    // Anchor on V1 is NOT a through-edit (different mediaId from its neighbours).
    const vLeft = makeTimelineVideoItem({
      id: 'v-left',
      trackId: 'v1',
      from: 0,
      durationInFrames: 50,
      mediaId: 'm-a',
      originId: 'orig-a',
      sourceStart: 0,
      sourceEnd: 50,
      sourceDuration: 200,
    })
    const vMid = makeTimelineVideoItem({
      id: 'v-mid',
      trackId: 'v1',
      from: 50,
      durationInFrames: 40,
      mediaId: 'm-b',
      originId: 'orig-b',
      linkedGroupId: 'grp-1',
      sourceStart: 50,
      sourceEnd: 90,
      sourceDuration: 200,
    })
    const vRight = makeTimelineVideoItem({
      id: 'v-right',
      trackId: 'v1',
      from: 90,
      durationInFrames: 50,
      mediaId: 'm-c',
      originId: 'orig-c',
      sourceStart: 50,
      sourceEnd: 100,
      sourceDuration: 200,
    })

    // Linked participant on V2 happens to be flanked by pieces of its own take, with only 12 frames of head handle
    // and a 20-frame transition at its left cut (needs 10 frames of head handle).
    const v2Left = makeTimelineVideoItem({
      id: 'v2-left',
      trackId: 'v2',
      from: 0,
      durationInFrames: 50,
      mediaId: 'm2',
      originId: 'orig-2',
      sourceStart: 0,
      sourceEnd: 50,
      sourceDuration: 200,
    })
    const v2Mid = makeTimelineVideoItem({
      id: 'v2-mid',
      trackId: 'v2',
      from: 50,
      durationInFrames: 40,
      mediaId: 'm2',
      originId: 'orig-2',
      linkedGroupId: 'grp-1',
      sourceStart: 12,
      sourceEnd: 52,
      sourceDuration: 200,
    })
    const v2Right = makeTimelineVideoItem({
      id: 'v2-right',
      trackId: 'v2',
      from: 90,
      durationInFrames: 50,
      mediaId: 'm2',
      originId: 'orig-2',
      sourceStart: 52,
      sourceEnd: 102,
      sourceDuration: 200,
    })

    const transition = makeCrossfade('t-v2', 'v2-left', 'v2-mid', 'v2', 20, 0.5)
    const items = [vLeft, vMid, vRight, v2Left, v2Mid, v2Right]
    const itemsById = new Map(items.map((item) => [item.id, item]))

    // Anchor is not a through-edit -> Rust `slide_slips` returns empty -> v2Mid does NOT slip,
    // keeping its 12 frames of head handle (>= 10 needed for the transition) at delta = -10.
    expect(computeJointSlideSlips(vMid, vLeft, vRight, [v2Mid], -10, FPS).size).toBe(0)

    const clamped = clampSlideDeltaToPreserveTransitionsWithContextImpl(
      -10,
      {
        currentItem: vMid,
        leftNeighbor: vLeft,
        rightNeighbor: vRight,
        participantContexts: [makeParticipantContext(v2Mid, v2Left, v2Right)],
        relatedTransitions: [transition],
        itemsById,
      },
      FPS,
    )
    expect(clamped).toBe(-10)
  })
})
