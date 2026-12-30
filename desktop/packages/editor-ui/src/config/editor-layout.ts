export const INSPECTOR_OPEN_MS = 260
const EDIT_DOPESHEET_COLUMN_WIDTH = 288

const EDITOR_DENSITY_PRESETS = {
  compact: {
    toolbarHeight: 42,
    sidebarRailWidth: 38,
    sidebarHeaderHeight: 32,
    sidebarHeaderButtonSize: 20,
    toolbarButtonSize: 20,
    leftSidebarDefaultWidth: 260,
    leftSidebarMinWidth: 210,
    leftSidebarMaxWidth: 560,
    rightSidebarDefaultWidth: 296,
    rightSidebarMinWidth: 260,
    rightSidebarMaxWidth: 420,
    previewPadding: 14,
    previewSplitHeaderHeight: 32,
    previewControlsHeight: 32,
    previewControlButtonSize: 30,
    graphPanelSizeIncrease: 10,
    timelineHeaderHeight: 30,
    timelineTracksHeaderHeight: 24,
    timelineRulerHeight: 24,
    timelineSidebarWidth: EDIT_DOPESHEET_COLUMN_WIDTH,
    timelineMeterWidth: 84,
    timelineMixerWidth: 260,
    timelineTrackHeight: 44,
    timelineClipLabelRowHeight: 20,
    timelineWaveformRowHeight: 18,
  },
} as const

export type EditorDensityPresetName = keyof typeof EDITOR_DENSITY_PRESETS
export type EditorLayout = (typeof EDITOR_DENSITY_PRESETS)[EditorDensityPresetName]

export const DEFAULT_EDITOR_DENSITY_PRESET: EditorDensityPresetName = 'compact'

export function normalizeEditorDensityPreset(value: unknown): EditorDensityPresetName {
  return value === 'compact' ? value : DEFAULT_EDITOR_DENSITY_PRESET
}

export function getEditorLayout(preset: unknown = DEFAULT_EDITOR_DENSITY_PRESET): EditorLayout {
  return EDITOR_DENSITY_PRESETS[normalizeEditorDensityPreset(preset)]
}

export const EDITOR_LAYOUT = getEditorLayout()

const EDITOR_LAYOUT_CSS_VAR_NAMES = {
  toolbarHeight: '--editor-toolbar-height',
  sidebarRailWidth: '--editor-sidebar-rail-width',
  sidebarHeaderHeight: '--editor-sidebar-header-height',
  sidebarHeaderButtonSize: '--editor-sidebar-header-button-size',
  toolbarButtonSize: '--editor-toolbar-button-size',
  previewPadding: '--editor-preview-padding',
  previewSplitHeaderHeight: '--editor-preview-split-header-height',
  previewControlsHeight: '--editor-preview-controls-height',
  previewControlButtonSize: '--editor-preview-control-button-size',
  timelineHeaderHeight: '--editor-timeline-header-height',
  timelineTracksHeaderHeight: '--editor-timeline-tracks-header-height',
  timelineRulerHeight: '--editor-timeline-ruler-height',
  timelineSidebarWidth: '--editor-timeline-sidebar-width',
  timelineMeterWidth: '--editor-timeline-meter-width',
  timelineMixerWidth: '--editor-timeline-mixer-width',
  timelineTrackHeight: '--editor-timeline-track-height',
  timelineClipLabelRowHeight: '--editor-timeline-clip-label-row-height',
  timelineWaveformRowHeight: '--editor-timeline-waveform-row-height',
} as const

export const EDITOR_LAYOUT_CSS_VALUES = {
  toolbarHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.toolbarHeight})`,
  sidebarRailWidth: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.sidebarRailWidth})`,
  sidebarHeaderHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.sidebarHeaderHeight})`,
  sidebarHeaderButtonSize: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.sidebarHeaderButtonSize})`,
  toolbarButtonSize: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.toolbarButtonSize})`,
  previewPadding: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.previewPadding})`,
  previewSplitHeaderHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.previewSplitHeaderHeight})`,
  previewControlsHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.previewControlsHeight})`,
  previewControlButtonSize: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.previewControlButtonSize})`,
  timelineHeaderHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineHeaderHeight})`,
  timelineTracksHeaderHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineTracksHeaderHeight})`,
  timelineRulerHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineRulerHeight})`,
  timelineSidebarWidth: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineSidebarWidth})`,
  timelineMeterWidth: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineMeterWidth})`,
  timelineMixerWidth: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineMixerWidth})`,
  timelineTrackHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineTrackHeight})`,
  timelineClipLabelRowHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineClipLabelRowHeight})`,
  timelineWaveformRowHeight: `var(${EDITOR_LAYOUT_CSS_VAR_NAMES.timelineWaveformRowHeight})`,
} as const

export function getEditorLayoutCssVars(layout = EDITOR_LAYOUT): Record<string, string> {
  return {
    [EDITOR_LAYOUT_CSS_VAR_NAMES.toolbarHeight]: `${layout.toolbarHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.sidebarRailWidth]: `${layout.sidebarRailWidth}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.sidebarHeaderHeight]: `${layout.sidebarHeaderHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.sidebarHeaderButtonSize]: `${layout.sidebarHeaderButtonSize}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.toolbarButtonSize]: `${layout.toolbarButtonSize}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.previewPadding]: `${layout.previewPadding}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.previewSplitHeaderHeight]: `${layout.previewSplitHeaderHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.previewControlsHeight]: `${layout.previewControlsHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.previewControlButtonSize]: `${layout.previewControlButtonSize}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineHeaderHeight]: `${layout.timelineHeaderHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineTracksHeaderHeight]: `${layout.timelineTracksHeaderHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineRulerHeight]: `${layout.timelineRulerHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineSidebarWidth]: `${layout.timelineSidebarWidth}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineMeterWidth]: `${layout.timelineMeterWidth}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineMixerWidth]: `${layout.timelineMixerWidth}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineTrackHeight]: `${layout.timelineTrackHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineClipLabelRowHeight]: `${layout.timelineClipLabelRowHeight}px`,
    [EDITOR_LAYOUT_CSS_VAR_NAMES.timelineWaveformRowHeight]: `${layout.timelineWaveformRowHeight}px`,
  }
}

export function clampLeftEditorSidebarWidth(width: number, layout = EDITOR_LAYOUT): number {
  const max = typeof window === 'undefined'
    ? layout.leftSidebarMaxWidth
    : Math.min(layout.leftSidebarMaxWidth, Math.floor(window.innerWidth * 0.45))
  return Math.max(layout.leftSidebarMinWidth, Math.min(max, width))
}

export function clampRightEditorSidebarWidth(width: number, layout = EDITOR_LAYOUT): number {
  return Math.max(layout.rightSidebarMinWidth, Math.min(layout.rightSidebarMaxWidth, width))
}

const MIN_TIMELINE_HEIGHT = EDITOR_LAYOUT.timelineHeaderHeight + 34 +
  EDITOR_LAYOUT.timelineRulerHeight + 24 + 2 * EDITOR_LAYOUT.timelineTrackHeight + 16
const MIN_PREVIEW_HEIGHT = 160
const MIN_PREVIEW_WIDTH = 272
const MIN_TIMELINE_WIDTH = EDITOR_LAYOUT.timelineSidebarWidth + EDITOR_LAYOUT.timelineMeterWidth + 160

export function timelineBounds(height: number, preferred: number) {
  // The split handle takes one CSS pixel out of the panel group.
  const available = Math.max(1, height - 1)
  const min = Math.min(60, Math.ceil(100 * MIN_TIMELINE_HEIGHT / available))
  const max = Math.max(min, Math.min(65, Math.floor(100 * (1 - MIN_PREVIEW_HEIGHT / available))))
  return { min, max, size: Math.max(min, Math.min(max, preferred)) }
}

export type EditorDockMode = 'split' | 'mixer' | 'color'

export function fitEditorPanels(
  width: number,
  panels: { left: number; right: number; mediaFull: boolean; propertiesFull: boolean },
  mode: EditorDockMode,
  priority: 'media' | 'properties' | null,
) {
  const available = width - EDITOR_LAYOUT.sidebarRailWidth
  const mixer = mode === 'mixer'
  const rightWidth = mode === 'color' ? 0 : panels.right
  const sidebarSpace = available - MIN_PREVIEW_WIDTH
  const sideBySide = sidebarSpace - EDITOR_LAYOUT.timelineMixerWidth
  const stackMixer = mixer && priority !== null && sideBySide < EDITOR_LAYOUT.rightSidebarMinWidth
  const space = Math.max(0, mixer && !stackMixer ? sideBySide : sidebarSpace)
  const left = Math.min(space, panels.left)
  const right = Math.min(space, rightWidth)
  const bothFit = panels.left + rightWidth <= space
  const showLeft = left >= EDITOR_LAYOUT.leftSidebarMinWidth &&
    (bothFit || priority === 'media' || right < EDITOR_LAYOUT.rightSidebarMinWidth)
  const showRight = right >= EDITOR_LAYOUT.rightSidebarMinWidth && (bothFit || !showLeft)
  const mediaFull = mode === 'color' || (panels.mediaFull && (!showLeft || available - left >= MIN_TIMELINE_WIDTH))
  const timelineWidth = available - (mediaFull && showLeft ? left : 0)
  const propertiesFull = panels.propertiesFull && (!showRight || timelineWidth - right >= MIN_TIMELINE_WIDTH)
  const center = available - (showLeft ? left : 0) - (showRight ? right : 0)
  const audioPreviewMin = stackMixer
    ? 48
    : Math.min(50, Math.max(28, 100 * MIN_PREVIEW_WIDTH / Math.max(1, center - 1)))
  return {
    leftSidebarOpen: showLeft,
    rightSidebarOpen: showRight,
    sidebarWidth: showLeft ? left : panels.left,
    rightSidebarWidth: showRight ? right : panels.right,
    mediaFull,
    propertiesFull,
    center,
    canExpandTimeline: mode === 'split' && center >= MIN_TIMELINE_WIDTH,
    stackMixer,
    audioPreviewMin,
  }
}
