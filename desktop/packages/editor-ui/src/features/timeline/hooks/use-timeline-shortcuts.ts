import { usePlaybackShortcuts } from './shortcuts/use-playback-shortcuts'
import { useEditingShortcuts } from './shortcuts/use-editing-shortcuts'
import { useToolShortcuts } from './shortcuts/use-tool-shortcuts'
import { useMarkerShortcuts } from './shortcuts/use-marker-shortcuts'
import { useInOutShortcuts } from './shortcuts/use-in-out-shortcuts'
import { useUIShortcuts } from './shortcuts/use-ui-shortcuts'
import { useClipboardShortcuts } from './shortcuts/use-clipboard-shortcuts'
import { useSourceMonitorShortcuts } from './shortcuts/use-source-monitor-shortcuts'

export interface TimelineShortcutCallbacks {
  onPlay?: () => void
  onPause?: () => void
  onSplit?: () => void
  onDelete?: () => void
  onUndo?: () => void
  onRedo?: () => void
  onZoomToFit?: () => void
}

export function useTimelineShortcuts(callbacks: TimelineShortcutCallbacks = {}) {
  usePlaybackShortcuts(callbacks)
  useEditingShortcuts(callbacks)
  useToolShortcuts(callbacks)
  useMarkerShortcuts()
  useInOutShortcuts()
  useUIShortcuts(callbacks)
  useClipboardShortcuts()
  useSourceMonitorShortcuts()
}
