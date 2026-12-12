import type {
  Transition,
  TransitionType,
  TransitionPresentation,
  WipeDirection,
  SlideDirection,
  FlipDirection,
} from '@/types/transition'
import { TRANSITION_CONFIGS } from '@/types/transition'
import { useItemsStore } from '../items-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTransitionsStore } from '../transitions-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import {
  canAddTransition,
  areFramesAligned,
  getMaxTransitionDurationForHandles,
} from '../../utils/transition-utils'
import {
  getLogger,
  submitTyped,
  toSessionTransitionProperties,
  transitionToNewSpec,
} from './shared'

export function addTransition(
  leftClipId: string,
  rightClipId: string,
  type: TransitionType = 'crossfade',
  durationInFrames?: number,
  presentation?: TransitionPresentation,
  direction?: WipeDirection | SlideDirection | FlipDirection,
  alignment: number = 0.5,
): boolean {
  const items = useItemsStore.getState().items
  const transitions = useTransitionsStore.getState().transitions
  const leftClip = items.find((i) => i.id === leftClipId)
  const rightClip = items.find((i) => i.id === rightClipId)

  if (!leftClip || !rightClip) {
    getLogger().warn('[addTransition] Clips not found')
    return false
  }

  const maxByClipDuration = Math.floor(
    Math.min(leftClip.durationInFrames, rightClip.durationInFrames) - 1,
  )
  if (maxByClipDuration < 1) {
    getLogger().warn('[addTransition] Cannot add transition: clips are too short')
    return false
  }

  const config = TRANSITION_CONFIGS[type]
  const requestedDuration = durationInFrames ?? config.defaultDuration
  let duration = Math.max(1, Math.min(Math.round(requestedDuration), maxByClipDuration))

  const leftEnd = leftClip.from + leftClip.durationInFrames
  const isAdjacent = areFramesAligned(leftEnd, rightClip.from)
  const timelineFps = useTimelineSettingsStore.getState().fps
  if (isAdjacent) {
    const maxHandleDuration = getMaxTransitionDurationForHandles(
      leftClip,
      rightClip,
      alignment,
      timelineFps,
    )
    if (maxHandleDuration < 1) {
      getLogger().warn(
        '[addTransition] Cannot add transition: insufficient source handle at cut',
      )
      return false
    }
    duration = Math.min(duration, maxHandleDuration)
  }

  const validation = canAddTransition(leftClip, rightClip, duration, alignment, timelineFps)
  if (!validation.canAdd) {
    getLogger().warn('[addTransition] Cannot add transition:', validation.reason)
    return false
  }

  const existingTransition = transitions.find(
    (t) => t.leftClipId === leftClipId && t.rightClipId === rightClipId,
  )
  if (existingTransition) {
    getLogger().warn('[addTransition] Transition already exists between these clips')
    return false
  }

  const normalizedAlignment =
    typeof alignment === 'number' && Number.isFinite(alignment)
      ? Math.max(0, Math.min(1, alignment))
      : 0.5
  const created: Transition = {
    id: crypto.randomUUID(),
    leftClipId,
    rightClipId,
    trackId: leftClip.trackId,
    type,
    durationInFrames: duration,
    presentation: presentation ?? 'fade',
    timing: 'linear',
    ...(direction !== undefined ? { direction } : {}),
    alignment: normalizedAlignment,
  }

  return submitTyped(
    'ADD_TRANSITION',
    {
      op: 'addTransition',
      composition_id: getActiveSessionCompositionId(),
      transition: transitionToNewSpec(created),
    },
    {
      payload: { leftClipId, rightClipId, type },
      optimisticApply: () => {
        const store = useTransitionsStore.getState()
        store.setTransitions([...store.transitions, created])
        useTimelineSettingsStore.getState().markDirty()
        return true
      },
    },
  )
}

type TransitionUpdates = Partial<
  Pick<
    Transition,
    | 'durationInFrames'
    | 'type'
    | 'presentation'
    | 'direction'
    | 'timing'
    | 'alignment'
    | 'bezierPoints'
    | 'presetId'
    | 'properties'
  >
>

export function updateTransition(id: string, updates: TransitionUpdates): void {
  const transitions = useTransitionsStore.getState().transitions
  const transition = transitions.find((t) => t.id === id)
  if (!transition) return

  const items = useItemsStore.getState().items
  const leftClip = items.find((i) => i.id === transition.leftClipId)
  const rightClip = items.find((i) => i.id === transition.rightClipId)
  const nextTransition = { ...transition, ...updates }

  if (leftClip && rightClip) {
    const validation = canAddTransition(
      leftClip,
      rightClip,
      nextTransition.durationInFrames,
      nextTransition.alignment,
      useTimelineSettingsStore.getState().fps,
    )
    if (!validation.canAdd) {
      getLogger().warn('[updateTransition] Cannot update transition:', validation.reason)
      return
    }
  }

  const normalizedDuration =
    updates.durationInFrames !== undefined
      ? Math.max(1, Math.round(updates.durationInFrames))
      : undefined
  const normalizedAlignment =
    updates.alignment !== undefined && Number.isFinite(updates.alignment)
      ? Math.max(0, Math.min(1, updates.alignment))
      : undefined
  const normalizedTiming =
    updates.timing !== undefined
      ? ((updates.timing as string) === 'spring' ? 'linear' : updates.timing)
      : undefined
  const bezier = updates.bezierPoints
  const props =
    updates.properties !== undefined
      ? toSessionTransitionProperties(updates.properties)
      : undefined

  submitTyped(
    'UPDATE_TRANSITION',
    {
      op: 'updateTransition',
      composition_id: getActiveSessionCompositionId(),
      transition_id: id,
      ...(normalizedDuration !== undefined ? { duration_in_frames: normalizedDuration } : {}),
      ...(updates.presentation !== undefined ? { presentation: updates.presentation } : {}),
      ...('direction' in updates ? { direction: updates.direction ?? null } : {}),
      ...(normalizedTiming !== undefined ? { timing: normalizedTiming } : {}),
      ...(normalizedAlignment !== undefined ? { alignment: normalizedAlignment } : {}),
      ...('bezierPoints' in updates
        ? { bezier_points: bezier ? [bezier.x1, bezier.y1, bezier.x2, bezier.y2] : null }
        : {}),
      ...(props !== undefined ? { properties: props } : {}),
    },
    {
      payload: { id, updates },
      optimisticApply: () => {
        useTransitionsStore.getState()._updateTransition(id, updates)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function removeTransition(id: string): void {
  const exists = useTransitionsStore.getState().transitions.some((t) => t.id === id)
  if (!exists) return
  submitTyped(
    'REMOVE_TRANSITION',
    {
      op: 'removeTransition',
      composition_id: getActiveSessionCompositionId(),
      transition_id: id,
    },
    {
      payload: { id },
      optimisticApply: () => {
        useTransitionsStore.getState()._removeTransition(id)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}
