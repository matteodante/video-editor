import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowLeftRight, LayoutDashboard, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  formatProjectFps,
  getProjectFpsOptions,
  useProjectStore,
} from '@/features/editor/deps/projects'
import {
  renameCompoundClip,
  setCompositionCanvasSettings,
  setCompositionDuration,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
} from '@/features/editor/deps/timeline-store'
import {
  DEFAULT_PROJECT_BACKGROUND,
  DEFAULT_PROJECT_HEIGHT,
  DEFAULT_PROJECT_WIDTH,
} from '@/shared/projects/defaults'
import { NameField } from '@/shared/ui/property-controls'
import { formatTimecodeCompact } from '@/shared/utils/time-utils'
import { ColorPicker, LinkedDimensions, NumberInput, PropertyRow, PropertySection } from './components'

const COMPOSITION_SIZE_LIMITS = {
  min: { width: 2, height: 2 },
  max: { width: 7680, height: 4320 },
}

function CompositionDurationInput({
  compositionId,
  durationInFrames,
  fps,
}: {
  compositionId: string
  durationInFrames: number
  fps: number
}) {
  const { t } = useTranslation()
  const [inSeconds, setInSeconds] = useState(false)
  return (
    <NumberInput
      data-testid="composition-duration"
      aria-label={t('editor.canvasPanel.compositionDuration')}
      className="flex-1 min-w-0!"
      {...(inSeconds
        ? { value: durationInFrames / fps, min: 1 / fps, step: 0.1, unit: 's' }
        : { value: durationInFrames, min: 1, step: 1, unit: 'fr' })}
      onChange={(value) => setCompositionDuration(compositionId, inSeconds ? value * fps : value)}
      onUnitClick={() => setInSeconds((current) => !current)}
      unitTitle={t(
        inSeconds ? 'editor.canvasPanel.switchToFrames' : 'editor.canvasPanel.switchToSeconds',
      )}
    />
  )
}

/** Name, size, background and length of a composition: the open one, or the one a selected clip shows. */
export function CompositionSettingsSection({ compositionId }: { compositionId: string }) {
  const { t } = useTranslation()
  const composition = useCompositionsStore((s) => s.compositionById[compositionId])
  const isOpen = useCompositionNavigationStore((s) => s.activeCompositionId === compositionId)
  const openContentEnd = useItemsStore((s) => (isOpen ? s.maxItemEndFrame : 0))
  const project = useProjectStore((s) => s.currentProject?.metadata)
  if (!composition) return null

  const { width, height, fps } = composition
  const projectWidth = project?.width ?? DEFAULT_PROJECT_WIDTH
  const projectHeight = project?.height ?? DEFAULT_PROJECT_HEIGHT
  const projectBackground = project?.backgroundColor ?? DEFAULT_PROJECT_BACKGROUND
  const setCanvas = (updates: Parameters<typeof setCompositionCanvasSettings>[1]) =>
    setCompositionCanvasSettings(compositionId, updates)

  // Only a Motion composition has a length of its own: any other ends with its last clip.
  const hasOwnLength = composition.editorKind === 'composite-2d'
  const durationInFrames =
    isOpen && !hasOwnLength ? openContentEnd : composition.durationInFrames

  return (
    <PropertySection
      title={t('editor.canvasPanel.composition')}
      icon={LayoutDashboard}
      defaultOpen
    >
      <div data-testid="composition-settings">
        <PropertyRow label={t('editor.compositionSettings.name')}>
          <NameField
            aria-label={t('editor.compositionSettings.name')}
            data-testid="composition-name"
            name={composition.name}
            onRename={(name) => renameCompoundClip(compositionId, name)}
            className="h-7 min-w-0 flex-1 rounded-md border border-input bg-secondary px-2 text-xs outline-none focus:ring-1 focus:ring-ring"
          />
        </PropertyRow>

        <div className="mt-1" data-testid="composition-size">
          <LinkedDimensions
            width={width}
            height={height}
            limits={COMPOSITION_SIZE_LIMITS}
            onChange={setCanvas}
          />
        </div>
        <div className="my-2 flex gap-2">
          <Button
            variant="outline"
            size="sm"
            className="h-7 flex-1 text-xs"
            data-testid="composition-swap-size"
            onClick={() => setCanvas({ width: height, height: width })}
          >
            <ArrowLeftRight className="mr-1.5 h-3 w-3" />
            {t('editor.canvasPanel.swap')}
          </Button>
          <Button
            variant="outline"
            size="sm"
            className="h-7 flex-1 text-xs"
            data-testid="composition-match-project"
            onClick={() => setCanvas({ width: projectWidth, height: projectHeight })}
          >
            <RotateCcw className="mr-1.5 h-3 w-3" />
            {t('editor.canvasPanel.matchProject')}
          </Button>
        </div>

        <PropertyRow
          label={t('editor.canvasPanel.background')}
          tooltip={t('editor.compositionSettings.backgroundHint')}
        >
          <div className="min-w-0 flex-1" data-testid="composition-background">
            <ColorPicker
              color={composition.backgroundColor ?? projectBackground}
              onChange={(backgroundColor) => setCanvas({ backgroundColor })}
              onReset={() => setCanvas({ backgroundColor: projectBackground })}
              defaultColor={projectBackground}
            />
          </div>
        </PropertyRow>

        <PropertyRow layout={hasOwnLength ? 'field' : 'inline'} label={t('editor.canvasPanel.compositionDuration')}>
          {hasOwnLength ? (
            <CompositionDurationInput
              compositionId={compositionId}
              durationInFrames={durationInFrames}
              fps={fps}
            />
          ) : (
            <span
              className="text-xs tabular-nums text-muted-foreground"
              data-testid="composition-content-duration"
            >
              {durationInFrames} fr
            </span>
          )}
        </PropertyRow>
        {!hasOwnLength && (
          <p className="pb-1 text-[11px] leading-snug text-muted-foreground">
            {t('editor.compositionSettings.contentDurationHint')}
          </p>
        )}

        <PropertyRow layout="inline" label={t('editor.canvasPanel.timecode')}>
          <span className="text-xs tabular-nums text-muted-foreground">
            {formatTimecodeCompact(durationInFrames, fps)}
          </span>
        </PropertyRow>

        <PropertyRow label={t('editor.canvasPanel.frameRate')}>
          {(() => {
            const baseOptions = getProjectFpsOptions(fps)
            const matched = baseOptions.find((opt) => Math.abs(opt.value - fps) < 1e-3)
            const options = matched
              ? baseOptions
              : [...baseOptions, { label: `${formatProjectFps(fps)} fps`, value: fps }]
            const selectedValue = String(matched ? matched.value : fps)
            return (
              <Select
                value={selectedValue}
                onValueChange={(value) => {
                  const parsed = Number(value)
                  if (Number.isFinite(parsed) && parsed > 0) {
                    setCanvas({ fps: parsed })
                  }
                }}
              >
                <SelectTrigger
                  className="h-7 text-xs"
                  data-testid="composition-fps-select"
                  aria-label={t('editor.canvasPanel.frameRate')}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {options.map((opt) => (
                    <SelectItem
                      key={opt.value}
                      value={String(opt.value)}
                      className="text-xs"
                    >
                      {opt.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )
          })()}
        </PropertyRow>
      </div>
    </PropertySection>
  )
}
