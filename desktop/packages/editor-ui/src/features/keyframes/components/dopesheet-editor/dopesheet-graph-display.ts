import { isTextField } from '@/shared/utils/text-field'
import type { AnimatableProperty, KeyframeRef } from '@/types/keyframe'

export interface PaneKeyEvent {
  target?: unknown
  key: string
  shiftKey: boolean
  ctrlKey: boolean
  metaKey: boolean
  altKey: boolean
  preventDefault: () => void
  stopPropagation: () => void
}

type GraphPaneKeyCommand = { kind: 'remove' } | { kind: 'nudge'; deltaFrames: number }

const GRAPH_PANE_REMOVE_KEYS: Record<string, true> = { Delete: true, Backspace: true }
const GRAPH_PANE_NUDGE_DIRECTION: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1 }
const GRAPH_PANE_SHIFT_STEP = 10

export function resolveGraphDisplayProperty(
  graphVisibleProperties: Set<AnimatableProperty>,
  graphableProperties: AnimatableProperty[],
  activeSelectedProperty: AnimatableProperty | null,
): AnimatableProperty | null {
  if (graphVisibleProperties.size === 0) return null

  const isVisibleSelection =
    activeSelectedProperty !== null && graphVisibleProperties.has(activeSelectedProperty)

  if (isVisibleSelection && graphableProperties.includes(activeSelectedProperty)) {
    return activeSelectedProperty
  }

  const graphableVisible = [...graphVisibleProperties].find((property) =>
    graphableProperties.includes(property),
  )
  if (graphableVisible) return graphableVisible

  return isVisibleSelection ? activeSelectedProperty : null
}

function resolveGraphPaneKeyCommand(
  event: PaneKeyEvent,
  canRemove: boolean,
): GraphPaneKeyCommand | null {
  if (event.ctrlKey || event.metaKey || event.altKey) return null
  if (GRAPH_PANE_REMOVE_KEYS[event.key] === true) return canRemove ? { kind: 'remove' } : null

  const direction = GRAPH_PANE_NUDGE_DIRECTION[event.key]
  if (direction === undefined) return null

  return { kind: 'nudge', deltaFrames: direction * (event.shiftKey ? GRAPH_PANE_SHIFT_STEP : 1) }
}

export function handleGraphPaneKeyDown(
  event: PaneKeyEvent,
  options: {
    disabled: boolean
    propertyLocked: boolean
    selectedRefs: KeyframeRef[]
    onRemoveKeyframes?: (refs: KeyframeRef[]) => void
    onNudge: (deltaFrames: number) => void
  },
): void {
  // In a field these keys edit what is typed.
  if (isTextField(event.target)) return
  const { disabled, propertyLocked, selectedRefs, onRemoveKeyframes, onNudge } = options
  if (disabled || propertyLocked || selectedRefs.length === 0) return

  const command = resolveGraphPaneKeyCommand(event, Boolean(onRemoveKeyframes))
  if (!command) return

  event.preventDefault()
  event.stopPropagation()

  if (command.kind === 'nudge') {
    onNudge(command.deltaFrames)
    return
  }
  onRemoveKeyframes?.(selectedRefs)
}
