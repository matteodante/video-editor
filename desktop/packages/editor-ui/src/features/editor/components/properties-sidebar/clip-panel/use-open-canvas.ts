import { useMemo } from 'react'
import { useProjectStore } from '@/features/editor/deps/projects'
import {
  useCompositionNavigationStore,
  useCompositionsStore,
} from '@/features/editor/deps/timeline-store'
import {
  DEFAULT_PROJECT_FPS,
  DEFAULT_PROJECT_HEIGHT,
  DEFAULT_PROJECT_WIDTH,
} from '@/shared/projects/defaults'
import type { CanvasSettings } from '@/types/transform'

/** The canvas the selected clips are placed on: the open composition's, or the project's. */
export function useOpenCanvas(): CanvasSettings {
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const composition = useCompositionsStore((s) =>
    compositionId ? s.getComposition(compositionId) : undefined,
  )
  const project = useProjectStore((s) => s.currentProject?.metadata)
  const width = composition?.width ?? project?.width ?? DEFAULT_PROJECT_WIDTH
  const height = composition?.height ?? project?.height ?? DEFAULT_PROJECT_HEIGHT
  const fps = composition?.fps ?? project?.fps ?? DEFAULT_PROJECT_FPS
  return useMemo(() => ({ width, height, fps }), [width, height, fps])
}
