import { useEffect, useMemo, useState } from 'react'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  DEFAULT_PROJECT_FPS,
  DEFAULT_PROJECT_HEIGHT,
  DEFAULT_PROJECT_WIDTH,
} from '@/shared/projects/defaults'
import type { AnimatableProperty } from '@/types/keyframe'
import type { CanvasSettings } from '@/types/transform'
import type { KeyframeEditorSurface } from './keyframe-graph-panel-model'

export type KeyframeEditorMode = 'graph' | 'dopesheet' | 'split'
const KEYFRAME_EDITOR_MODE_STORAGE_KEY = 'timeline:keyframeEditorMode'

function loadKeyframeEditorMode(): KeyframeEditorMode {
  try {
    const value = localStorage.getItem(KEYFRAME_EDITOR_MODE_STORAGE_KEY)
    if (value === 'graph' || value === 'dopesheet' || value === 'split') {
      return value
    }
  } catch {
    // ignore localStorage read errors
  }
  return 'split'
}

interface UseKeyframeGraphPanelViewStateParams {
  surface: KeyframeEditorSurface
  splitView: boolean
}

export function useKeyframeGraphPanelViewState({
  surface,
  splitView,
}: UseKeyframeGraphPanelViewStateParams) {
  const currentProject = useProjectStore((s) => s.currentProject)
  const canvas = useMemo<CanvasSettings>(
    () => ({
      width: currentProject?.metadata.width ?? DEFAULT_PROJECT_WIDTH,
      height: currentProject?.metadata.height ?? DEFAULT_PROJECT_HEIGHT,
      fps: currentProject?.metadata.fps ?? DEFAULT_PROJECT_FPS,
    }),
    [currentProject],
  )
  const [selectedProperty, setSelectedProperty] = useState<AnimatableProperty | null>(null)
  const [editorMode, setEditorMode] = useState<KeyframeEditorMode>(() => loadKeyframeEditorMode())
  const [vectorGraphMode, setVectorGraphMode] = useState<'value' | 'speed'>('value')
  useEffect(() => {
    try {
      localStorage.setItem(KEYFRAME_EDITOR_MODE_STORAGE_KEY, editorMode)
    } catch {
      // ignore localStorage write errors
    }
  }, [editorMode])

  const effectiveEditorMode: KeyframeEditorMode =
    surface === 'motion'
      ? 'graph'
      : surface === 'edit'
        ? 'dopesheet'
        : !splitView && editorMode === 'split'
          ? 'dopesheet'
          : editorMode

  return {
    canvas,
    selectedProperty,
    setSelectedProperty,
    setEditorMode,
    vectorGraphMode,
    setVectorGraphMode,
    effectiveEditorMode,
  }
}
