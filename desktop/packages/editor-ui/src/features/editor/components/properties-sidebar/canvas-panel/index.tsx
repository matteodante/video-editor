import { useCallback, memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'
import { ArrowLeftRight, Box, RotateCcw, LayoutDashboard, Clock } from 'lucide-react'
import { formatProjectFps, useProjectStore } from '@/features/editor/deps/projects'
import {
  DEFAULT_PROJECT_BACKGROUND,
  DEFAULT_PROJECT_HEIGHT,
  DEFAULT_PROJECT_WIDTH,
} from '@/shared/projects/defaults'
import {
  markDirty,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useMarkersStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { toast } from 'sonner'
import { ColorPicker, PropertySection, PropertyRow, LinkedDimensions } from '../components'
import type { CanvasSize } from '../components/resize-canvas'
import { MarkerList } from '../marker-panel/marker-list'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { commitProjectMetadataChange } from '@/features/editor/utils/project-metadata-history'
import { SceneControls, useOpenScene3d } from '../../scene3d'
import { CompositionSettingsSection } from '../composition-settings-section'
import { CompositionControlsAuthoringSection } from './composition-controls-authoring-section'

const PROJECT_SIZE_LIMITS = {
  min: { width: 320, height: 240 },
  max: { width: 7680, height: 4320 },
}

function ProjectCanvasSection() {
  const { t } = useTranslation()
  const project = useProjectStore((s) => s.currentProject)
  const updateProject = useProjectStore((s) => s.updateProject)

  const width = project?.metadata.width ?? DEFAULT_PROJECT_WIDTH
  const height = project?.metadata.height ?? DEFAULT_PROJECT_HEIGHT
  const backgroundColor = project?.metadata.backgroundColor ?? DEFAULT_PROJECT_BACKGROUND

  const commit = useCallback(
    async (
      updates: Partial<CanvasSize> & { backgroundColor?: string },
      operation?: 'swap' | 'reset',
    ) => {
      if (!project) return
      try {
        await commitProjectMetadataChange({
          project,
          updates,
          command: {
            type: 'UPDATE_PROJECT_METADATA',
            payload: { fields: Object.keys(updates), ...(operation ? { operation } : {}) },
          },
          updateProject,
          markDirty,
        })
      } catch (error) {
        toast.error(t('editor.canvasPanel.updateFailed'), {
          description: error instanceof Error ? error.message : t('editor.canvasPanel.tryAgain'),
        })
      }
    },
    [project, updateProject, t],
  )

  return (
    <PropertySection title={t('editor.canvasPanel.canvas')} icon={LayoutDashboard} defaultOpen>
      <LinkedDimensions
        width={width}
        height={height}
        limits={PROJECT_SIZE_LIMITS}
        onChange={(size) => void commit(size)}
      />

      <div className="flex gap-2 mt-2">
        <Button
          variant="outline"
          size="sm"
          className="flex-1 h-7 text-xs"
          onClick={() => void commit({ width: height, height: width }, 'swap')}
        >
          <ArrowLeftRight className="w-3 h-3 mr-1.5" />
          {t('editor.canvasPanel.swap')}
        </Button>
        <Button
          variant="outline"
          size="sm"
          className="flex-1 h-7 text-xs"
          onClick={() =>
            void commit({ width: DEFAULT_PROJECT_WIDTH, height: DEFAULT_PROJECT_HEIGHT }, 'reset')
          }
        >
          <RotateCcw className="w-3 h-3 mr-1.5" />
          {t('common.reset')}
        </Button>
      </div>

      <PropertyRow label={t('editor.canvasPanel.background')}>
        <div className="min-w-0 flex-1" data-testid="project-background">
          <ColorPicker
            color={backgroundColor}
            onChange={(color) => void commit({ backgroundColor: color })}
            onReset={() => void commit({ backgroundColor: DEFAULT_PROJECT_BACKGROUND }, 'reset')}
            defaultColor={DEFAULT_PROJECT_BACKGROUND}
          />
        </div>
      </PropertyRow>
    </PropertySection>
  )
}

/** The length of the film, read from its clips. */
function ProjectDurationSection() {
  const { t } = useTranslation()
  const projectFps = useProjectStore((s) => s.currentProject?.metadata.fps)
  const fps = useTimelineSettingsStore((s) => s.fps)
  const durationInFrames = useItemsStore((s) => s.maxItemEndFrame)

  return (
    <PropertySection title={t('editor.canvasPanel.duration')} icon={Clock} defaultOpen>
      <PropertyRow label={t('editor.canvasPanel.duration')} layout="inline">
        <span className="text-xs text-muted-foreground tabular-nums">
          {formatTimecodeCompact(durationInFrames, fps)}
        </span>
      </PropertyRow>

      <PropertyRow label={t('editor.canvasPanel.frameRate')} layout="inline">
        <span className="text-xs text-muted-foreground tabular-nums">
          {formatProjectFps(projectFps ?? fps)} fps
        </span>
      </PropertyRow>

      <PropertyRow label={t('editor.canvasPanel.totalFrames')} layout="inline">
        <span className="text-xs text-muted-foreground tabular-nums">{durationInFrames} fr</span>
      </PropertyRow>
    </PropertySection>
  )
}

export const CanvasPanel = memo(function CanvasPanel() {
  const { t } = useTranslation()
  const hasProject = useProjectStore((s) => s.currentProject !== null)
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const activeComposition = useCompositionsStore((s) =>
    activeCompositionId ? s.compositionById[activeCompositionId] : undefined,
  )
  const isLayerComposition = activeComposition?.editorKind === 'composite-2d'
  const markerCount = useMarkersStore((s) => s.markers.length)
  const { hasScene } = useOpenScene3d()

  if (!hasProject) {
    return (
      <div className="flex flex-col items-center justify-center py-16 text-center">
        <p className="text-xs text-muted-foreground">{t('editor.canvasPanel.noProjectLoaded')}</p>
      </div>
    )
  }

  return (
    <div className="space-y-4">
      {activeComposition ? (
        <CompositionSettingsSection compositionId={activeComposition.id} />
      ) : (
        <ProjectCanvasSection />
      )}

      <CompositionControlsAuthoringSection defaultOpen={false} />

      {hasScene && (
        <PropertySection title={t('scene3d.inspector.sceneTitle')} icon={Box} defaultOpen={true}>
          <SceneControls />
        </PropertySection>
      )}

      {!activeComposition && (
        <>
          <Separator />
          <ProjectDurationSection />
        </>
      )}

      {(!isLayerComposition || markerCount > 0) && (
        <>
          <Separator />
          <MarkerList defaultOpen={!isLayerComposition} />
        </>
      )}
    </div>
  )
})
