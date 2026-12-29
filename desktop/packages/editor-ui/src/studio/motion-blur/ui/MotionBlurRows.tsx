import { useTranslation } from 'react-i18next'
import { Switch } from '@/components/ui/switch'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { PropertyRow, SliderInput } from '@/shared/ui/property-controls'
import { isFeatureShown } from '@/studio/feature-switches'
import type { TimelineItem, VideoItem } from '@/types/timeline'
import { rememberedMotionBlur, setMotionBlur } from './actions'
import { OpticalFlowRows } from './OpticalFlowRows'
import {
  amountOfShutter,
  AMOUNT_STEP,
  canHoldMotionBlur,
  DEFAULT_SHUTTER_DEGREES,
  flowSettingsOf,
  isSmoothSlowMotion,
  shutterOfAmount,
  SMOOTH_SLOW_MOTION,
} from '../settings'
import type { FlowDetail, FlowEdges, MotionBlurSettings, ShutterDegrees, SmoothSlowMotion } from '../types'

const SMOOTH_OFF = 'off'

const SMOOTH_CHOICES: readonly (SmoothSlowMotion | typeof SMOOTH_OFF)[] = [SMOOTH_OFF, ...SMOOTH_SLOW_MOTION]

const NO_LIVE_CHANGE = () => {}

interface MotionBlurRowsProps {
  items: TimelineItem[]
}

function peakSpeed(item: VideoItem): number {
  const keys = item.speedCurve?.keys
  if (keys !== undefined && keys.length > 0) return Math.max(...keys.map((key) => key.speed))
  return item.speed ?? 1
}

export function MotionBlurRows({ items }: MotionBlurRowsProps) {
  const { t } = useTranslation()
  if (!isFeatureShown('motionBlur')) return null
  const targets = items.filter(
    (item): item is VideoItem => item.type === 'video' && canHoldMotionBlur(item),
  )
  if (targets.length === 0) return null

  const ids = targets.map((item) => item.id)
  const enabled = targets.every((item) => item.motionBlur !== undefined)
  const shutter =
    targets.find((item) => item.motionBlur !== undefined)?.motionBlur?.shutterDegrees ??
    DEFAULT_SHUTTER_DEGREES
  const fastest = Math.max(...targets.map(peakSpeed))
  const shown = targets.find((item) => item.motionBlur !== undefined)?.motionBlur
  const smooth: SmoothSlowMotion | undefined = shown?.smoothSlowMotion
  const flowDetail: FlowDetail = shown?.flowDetail ?? 'normal'
  const flowEdges: FlowEdges = shown?.flowEdges ?? 'mix'
  const smoothLabels: Record<SmoothSlowMotion | typeof SMOOTH_OFF, string> = {
    off: t('editor.videoSection.smoothSlowMotionOff', { defaultValue: 'Off' }),
    blend: t('editor.videoSection.smoothSlowMotionBlend', { defaultValue: 'Frame blending' }),
    'optical-flow': t('editor.videoSection.smoothSlowMotionFlow', { defaultValue: 'Optical flow' }),
  }
  const settingsWith = (change: {
    shutterDegrees?: ShutterDegrees
    smoothSlowMotion?: SmoothSlowMotion | typeof SMOOTH_OFF
    flowDetail?: FlowDetail
    flowEdges?: FlowEdges
  }): MotionBlurSettings => {
    const shutterDegrees = change.shutterDegrees ?? shutter
    const mode = change.smoothSlowMotion ?? smooth ?? SMOOTH_OFF
    if (mode === SMOOTH_OFF) return { shutterDegrees }
    const flow = flowSettingsOf(mode, {
      flowDetail: change.flowDetail ?? flowDetail,
      flowEdges: change.flowEdges ?? flowEdges,
    })
    return { shutterDegrees, smoothSlowMotion: mode, ...flow }
  }

  return (
    <div className="space-y-1" data-testid="motion-blur-rows">
      <PropertyRow
        label={t('editor.videoSection.motionBlur', { defaultValue: 'Motion blur' })}
        layout="inline"
      >
        <Switch
          checked={enabled}
          onCheckedChange={(checked) =>
            setMotionBlur(ids, checked ? (rememberedMotionBlur(ids[0]).settings ?? settingsWith({})) : null)
          }
          aria-label={t('editor.videoSection.motionBlur', { defaultValue: 'Motion blur' })}
          data-testid="motion-blur-enabled"
        />
      </PropertyRow>
      {!enabled && fastest >= 2 && (
        <p className="text-xs text-muted-foreground" data-testid="motion-blur-hint">
          {t('editor.videoSection.motionBlurHint', {
            speed: Math.round(fastest),
            defaultValue: 'At {{speed}}x this removes the strobe',
          })}
        </p>
      )}
      {enabled && (
        <>
          <PropertyRow label={t('editor.videoSection.motionBlurAmount', { defaultValue: 'Amount' })}>
            <div className="flex-1 min-w-0" data-testid="motion-blur-amount">
              <SliderInput
                value={amountOfShutter(shutter)}
                min={0}
                max={1}
                step={AMOUNT_STEP}
                onLiveChange={NO_LIVE_CHANGE}
                onChange={(amount) => setMotionBlur(ids, settingsWith({ shutterDegrees: shutterOfAmount(amount) }))}
                formatValue={(amount) =>
                  t('editor.videoSection.motionBlurAmountValue', {
                    amount: amount.toFixed(2),
                    degrees: Math.round(shutterOfAmount(amount)),
                    defaultValue: '{{amount}} · {{degrees}}°',
                  })
                }
                className="flex-1 min-w-0"
              />
            </div>
          </PropertyRow>
          <PropertyRow
            label={t('editor.videoSection.motionBlurBlendSlow', { defaultValue: 'Smooth slow motion' })}
          >
            <Select
              value={smooth ?? SMOOTH_OFF}
              onValueChange={(value) => {
                if (value === SMOOTH_OFF || isSmoothSlowMotion(value)) {
                  setMotionBlur(
                    ids,
                    settingsWith({ ...rememberedMotionBlur(ids[0]).flow, smoothSlowMotion: value }),
                  )
                }
              }}
            >
              <SelectTrigger
                className="h-7 text-xs"
                aria-label={t('editor.videoSection.motionBlurBlendSlow', { defaultValue: 'Smooth slow motion' })}
                data-testid="motion-blur-smooth-slow"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {SMOOTH_CHOICES.map((mode) => (
                  <SelectItem key={mode} value={mode} className="text-xs">
                    {smoothLabels[mode]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </PropertyRow>
          {smooth === 'optical-flow' && (
            <OpticalFlowRows
              detail={flowDetail}
              edges={flowEdges}
              onDetail={(detail) => setMotionBlur(ids, settingsWith({ flowDetail: detail }))}
              onEdges={(edges) => setMotionBlur(ids, settingsWith({ flowEdges: edges }))}
            />
          )}
        </>
      )}
    </div>
  )
}
