export type {
  DroppableMediaType,
  DroppedSourceRange,
} from '@/features/timeline/contracts/preview'
export {
  addItem,
  addItemOnNewTrack,
  addItemWithLinkedAudio,
  applyAutoKeyframeOperations,
  applyKeyedAndStored,
  buildDroppedMediaTimelineItem,
  buildSubCompositionInput,
  buildSubCompositionPreviewSignature,
  commitMaskEdit,
  createClassicTrack,
  createOverlayLayerTrack,
  createScrubThrottleState,
  createTimelineTemplateItem,
  findBestCanvasDropPlacement,
  getDefaultGeneratedLayerDurationInFrames,
  getDroppedMediaDurationInFrames,
  readDroppedSourceRange,
  getTrackKind,
  isTimelineTemplateDragData,
  performInsertEdit,
  performOverwriteEdit,
  resolveEffectiveTrackStates,
  resolveSourceEditTrackTargets,
  setItemEffects,
  setTracks,
  shouldCommitScrubFrame,
  updateItem,
  updateItemTransform,
  updateItemsTransformMap,
  updateVectorKeyframe,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
  useMediaDependencyStore,
  useRippleEditPreviewStore,
  useRollingEditPreviewStore,
  useSlideEditPreviewStore,
  useSlipEditPreviewStore,
  useTimelineSettingsStore,
  useTimelineViewportStore,
  useTransitionsStore,
  useWaveform,
} from '@/features/timeline/contracts/preview'

export {
  buildMinimalSessionPatch,
  uiKeyframesToCanonical21,
  type CanonicalProjectDoc,
} from '@/features/timeline/stores/session-projection'
export { getActiveSessionCompositionId, useSessionStore } from '@/features/timeline/stores/session-store'
export { packTypedCommand } from '@/features/timeline/stores/session-store-helpers'
export {
  serializeItemKeyframesForSession,
  serializeItemPatchesForSession,
} from '@/features/timeline/stores/actions/shared'
export { refusedItemId } from '@/features/timeline/stores/session-refusal'
export { buildTimelineFromStores } from '@/features/timeline/stores/timeline-persistence'
export { useMarkersStore } from '@/features/timeline/stores/markers-store'
