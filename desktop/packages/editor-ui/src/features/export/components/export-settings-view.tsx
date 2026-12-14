import { ExportSequencePicker, type ExportSequencePickerProps } from './export-sequence-picker'
import { ExportModeToggle, type ExportModeToggleProps } from './export-mode-toggle'
import { ExportRangeSummary, type ExportRangeSummaryProps } from './export-range-summary'
import { ExportPreflightPanel } from './export-preflight-panel'
import { ExportVideoSettings, type ExportVideoSettingsProps } from './export-video-settings'
import { ExportAudioSettings, type ExportAudioSettingsProps } from './export-audio-settings'
import { ExportSettingsFooter, type ExportSettingsFooterProps } from './export-settings-footer'
import type { ExportPreflightResult } from '../utils/export-preflight'

export interface ExportSettingsViewProps {
  sequencePicker: ExportSequencePickerProps
  modeToggle?: ExportModeToggleProps
  rangeSummary: ExportRangeSummaryProps
  preflight: ExportPreflightResult | null
  video: ExportVideoSettingsProps
  audio?: ExportAudioSettingsProps
  footer: ExportSettingsFooterProps
}

export function ExportSettingsView(props: ExportSettingsViewProps) {
  const showAudio = Boolean(props.audio && props.modeToggle?.mode === 'audio')
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden" data-testid="export-settings-view">
      <div className="min-h-0 flex-1 overflow-y-auto py-3 pr-1">
        <div className="grid gap-5 lg:grid-cols-[310px_minmax(0,1fr)]">
          <div className="space-y-3.5">
            {props.sequencePicker.options.length > 1 && (
              <ExportSequencePicker {...props.sequencePicker} />
            )}

            {props.audio && props.modeToggle && <ExportModeToggle {...props.modeToggle} />}

            <ExportRangeSummary {...props.rangeSummary} />

            <ExportPreflightPanel preflight={props.preflight} />
          </div>

          <div className="space-y-4 min-w-0">
            {showAudio && props.audio ? (
              <ExportAudioSettings {...props.audio} />
            ) : (
              <ExportVideoSettings {...props.video} />
            )}
          </div>
        </div>
      </div>

      <ExportSettingsFooter {...props.footer} />
    </div>
  )
}
