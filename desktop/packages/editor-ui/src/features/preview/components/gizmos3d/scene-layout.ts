import { useEffect, useRef } from 'react'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useSessionStore } from '@/features/preview/deps/timeline-store'
import type { CameraViewPreset, CustomCameraOrbit } from './math3d'
import { useScene3DViewportStore, type LiveEdit } from './scene3d-viewport-store'

/** Runs one job at a time and, of those that come meanwhile, only the newest. */
export function createLatestRunner(): (job: () => Promise<void>) => void {
  let busy = false
  let waiting: (() => Promise<void>) | null = null
  const run = (job: () => Promise<void>): void => {
    if (busy) {
      waiting = job
      return
    }
    busy = true
    void job().finally(() => {
      busy = false
      const next = waiting
      waiting = null
      if (next) run(next)
    })
  }
  return run
}

/** The edit in the picture, unless the session has gone on without it. */
function currentEdit(
  edit: LiveEdit | null,
  revision: number,
  compositionId: string | null,
): LiveEdit | null {
  return edit?.revision === revision && edit.compositionId === compositionId ? edit : null
}

/** Keeps the store on the engine's layout of the frame the paused preview shows. */
export function useScene3dLayouts(options: {
  enabled: boolean
  paused: boolean
  frame: number
  compositionId: string | null
  viewPreset: CameraViewPreset
  orbit: CustomCameraOrbit | undefined
}): void {
  const { enabled, paused, frame, compositionId, viewPreset, orbit } = options
  const revision = useSessionStore((s) => s.revision)
  const edit = useScene3DViewportStore((s) => currentEdit(s.liveEdit, revision, compositionId))
  const runRef = useRef<ReturnType<typeof createLatestRunner> | null>(null)
  runRef.current ??= createLatestRunner()
  /** Another object once the answer on its way is about a composition nobody looks at. */
  const viewRef = useRef({})

  useEffect(() => {
    const query = getHostBridge()?.session?.scene3dLayout
    if (!enabled || !query) return
    viewRef.current = {}
    return () => {
      viewRef.current = {}
      useScene3DViewportStore.getState().clearLayout()
    }
  }, [compositionId, enabled])

  useEffect(() => {
    const query = getHostBridge()?.session?.scene3dLayout
    if (!enabled || !paused || !query) return
    const view = viewRef.current
    const source = { compositionId, viewPreset, revision, edit }
    runRef.current!(async () => {
      const layout = await query(
        frame,
        { viewPreset, customOrbit: orbit },
        compositionId,
        edit?.command,
      ).catch(() => null)
      if (viewRef.current === view) useScene3DViewportStore.getState().setLayout(layout, source)
    })
  }, [compositionId, edit, enabled, frame, orbit, paused, revision, viewPreset])
}

/**
 * True from an edit of the layer until the engine has placed it again: its layout still has the
 * values from before the edit, and showing them would make the edit jump back for a moment.
 */
export function useIsLayoutOutdated(itemId: string | null): boolean {
  const revision = useSessionStore((s) => s.revision)
  return useScene3DViewportStore(
    ({ layoutsByItemId, layoutSource, liveEdit }) =>
      itemId !== null &&
      layoutsByItemId[itemId] !== undefined &&
      (layoutSource?.revision !== revision ||
        layoutSource.edit !== currentEdit(liveEdit, revision, layoutSource.compositionId)),
  )
}

// The views and the edits of one project say nothing about the next one.
useSessionStore.subscribe((state, before) => {
  if (before.sessionOpen && !state.sessionOpen) useScene3DViewportStore.getState().forgetProject()
  else if (before.activeContextKey !== state.activeContextKey) {
    // Keep each composition's inspection orbits, but never steer another camera by accident.
    useScene3DViewportStore.getState().clearViewTool()
  }
})
