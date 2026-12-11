export {
  MulticamSyncDialog,
  type MulticamSyncDialogProps,
} from './components/multicam-sync-dialog'
export {
  MulticamGridMonitor,
  createMulticamKeyDownHandler,
  type MulticamGridMonitorProps,
  type MulticamKeyDownOptions,
} from './components/multicam-grid-monitor'
export { useMulticamStore, type MulticamStoreState } from './store'
export {
  angleAtNormalizedPoint,
  angleIndexFromKeyEvent,
  computeMulticamGridCells,
  getMulticamGridDimensions,
  layoutForAngleCount,
  resolveActiveAngleAtFrame,
  upsertMulticamCut,
  type MulticamGridCellRect,
  type MulticamGridDimensions,
} from './grid-layout'
export {
  MAX_MULTICAM_ANGLES,
  MULTICAM_STREAM_KEY,
  buildCreateMulticamCommand,
  buildFlattenMulticamCommand,
  buildSwitchMulticamAngleCommand,
  type CreateMulticamSequenceCommand,
  type FlattenMulticamCommand,
  type MulticamAngle,
  type MulticamAudioMode,
  type MulticamCut,
  type MulticamGridLayout,
  type MulticamSequence,
  type MulticamSessionCommand,
  type MulticamSyncAngleResult,
  type MulticamSyncMethod,
  type MulticamSyncResult,
  type SwitchMulticamAngleCommand,
} from './types'
