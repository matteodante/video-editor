import { previewWithLayers } from '@/shared/state/preview-bridge/preview-layers'
import { useRef } from 'react'
import type { EditorCommand } from '@editor/host-bridge'
import { SliderInput } from '@/shared/ui/property-controls/slider-input'
import { getHostBridge } from '@/studio/desktop/bridge'
import { runMixerCommand } from '../mixer-commands'

export interface MixerParamEdit {
  command: Extract<EditorCommand, { op: 'updateStripDsp' | 'setAudioPluginParam' | 'setAudioSend' }>
  label: string
  onSubmitted?: (result: Promise<boolean>) => void
}

export function commitMixerParam({ command, label, onSubmitted }: MixerParamEdit) {
  const result = runMixerCommand(command, label)
  onSubmitted?.(result)
  return result
}

interface MixerParamSliderProps {
  label: string
  ariaLabel?: string
  value: number
  min: number
  max: number
  step: number
  typedStep?: number
  format: (value: number) => string
  edit: (value: number) => MixerParamEdit
  compact?: boolean
}

// Playback has a single document preview. A late refusal must not clear a newer drag.
let activePreview: symbol | null = null

export function MixerParamSlider({
  label, ariaLabel, value, min, max, step, typedStep, format, edit, compact,
}: MixerParamSliderProps) {
  const preview = useRef<symbol | null>(null)
  const clear = (token: symbol | null) => {
    if (!token || token !== activePreview) return
    activePreview = null
    previewWithLayers(getHostBridge()?.document, null)
  }
  const bounded = (next: number) => Math.max(min, Math.min(max, next))

  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className={compact ? 'truncate text-[8px] text-muted-foreground' : 'truncate text-[10px] text-muted-foreground'}>
        {label}
      </span>
      <SliderInput
        aria-label={ariaLabel ?? label}
        className={compact ? '[&_[role=slider]]:h-5' : undefined}
        value={value}
        min={min}
        max={max}
        step={step}
        typedStep={typedStep}
        formatValue={format}
        formatInputValue={String}
        onLiveChange={(next) => {
          const document = getHostBridge()?.document
          if (!document?.previewCommand) return
          preview.current ??= Symbol()
          activePreview = preview.current
          previewWithLayers(document, edit(bounded(next)).command)
        }}
        onCancel={() => {
          clear(preview.current)
          preview.current = null
        }}
        onChange={(next) => {
          const token = preview.current
          preview.current = null
          const amount = bounded(next)
          if (amount === value) return clear(token)
          void commitMixerParam(edit(amount)).then((stored) => {
            // A successful session command already synchronized playback.
            if (!stored) clear(token)
            else if (activePreview === token) activePreview = null
          })
        }}
      />
    </div>
  )
}
