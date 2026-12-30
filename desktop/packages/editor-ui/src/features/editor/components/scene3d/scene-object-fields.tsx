import { useTranslation } from 'react-i18next'
import { dropSceneEdit } from '@/features/editor/deps/preview'
import { NumberInput } from '@/shared/ui/property-controls/number-input'
import { evaluateMathExpression } from '@/shared/ui/property-controls/slider-input'
import { formatTimecodeCompact, parseTimecode } from '@/shared/utils/time-utils'
import { useOpenCanvas } from '../properties-sidebar/clip-panel/use-open-canvas'

/** A 3D layer that can carry a camera or a light. */
export interface SceneParent {
  readonly id: string
  readonly label: string
}

interface SceneParentSelectProps {
  /** `''` for none. */
  value: string
  parents: readonly SceneParent[]
  testId: string
  onChange: (parentId: string) => void
}

export function SceneParentSelect({ value, parents, testId, onChange }: SceneParentSelectProps) {
  const { t } = useTranslation()
  if (parents.length === 0 && !value) return null

  return (
    <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
      <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.parent')}</span>
      <select
        data-testid={testId}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="h-6 min-w-0 rounded border border-border bg-background px-1.5 text-[11px]"
      >
        <option value="">{t('scene3dLights.light.noParent')}</option>
        {value && !parents.some((parent) => parent.id === value) ? (
          <option value={value}>{value}</option>
        ) : null}
        {parents.map((parent) => (
          <option key={parent.id} value={parent.id}>
            {parent.label}
          </option>
        ))}
      </select>
    </label>
  )
}

interface SceneSpan {
  from: number
  durationInFrames: number
}

interface SceneSpanFieldsProps {
  span: SceneSpan
  testIdPrefix: string
  onChange: (span: SceneSpan, preview?: boolean) => void
}

/** When a camera or a light is there, as a time or a frame number. */
export function SceneSpanFields({ span, testIdPrefix, onChange }: SceneSpanFieldsProps) {
  const { t } = useTranslation()
  const { fps } = useOpenCanvas()
  const { from, durationInFrames } = span
  const field = {
    onCancel: dropSceneEdit,
    formatInputValue: (frame: number) => formatTimecodeCompact(Math.round(frame), fps),
    parseInputValue: (text: string) =>
      parseTimecode(text, fps) ?? Math.round(evaluateMathExpression(text) ?? Number.NaN),
    className: 'min-w-0! h-6 w-full',
  }
  const start = t('editor.clipTiming.start')
  const duration = t('editor.clipTiming.duration')

  return (
    <div
      className="grid grid-cols-2 gap-1 text-[11px] text-muted-foreground"
      title={t('editor.clipTiming.hint')}
    >
      {start}
      <span>{duration}</span>
      <NumberInput
        {...field}
        aria-label={start}
        data-testid={`${testIdPrefix}-start`}
        value={from}
        min={0}
        onChange={(frame) => onChange({ from: Math.round(frame), durationInFrames })}
        onLiveChange={(frame) => onChange({ from: Math.round(frame), durationInFrames }, true)}
      />
      <NumberInput
        {...field}
        aria-label={duration}
        data-testid={`${testIdPrefix}-duration`}
        value={durationInFrames}
        min={1}
        onChange={(frames) => onChange({ from, durationInFrames: Math.round(frames) })}
        onLiveChange={(frames) => onChange({ from, durationInFrames: Math.round(frames) }, true)}
      />
    </div>
  )
}
