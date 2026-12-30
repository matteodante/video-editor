import { ExportSequencePicker, type ExportSequencePickerProps } from './export-sequence-picker'
import { ExportRangeSummary, type ExportRangeSummaryProps } from './export-range-summary'
import { ExportPreflightPanel } from './export-preflight-panel'
import { ExportVideoSettings, type ExportVideoSettingsProps } from './export-video-settings'
import { ExportSettingsFooter, type ExportSettingsFooterProps } from './export-settings-footer'
import type { ExportPreflightResult } from '../utils/export-preflight'

export interface ExportSettingsViewProps {
  sequencePicker: ExportSequencePickerProps
  rangeSummary: ExportRangeSummaryProps
  preflight: ExportPreflightResult | null
  video: ExportVideoSettingsProps
  footer: ExportSettingsFooterProps
}

export function ExportSettingsView(props: ExportSettingsViewProps) {
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden" data-testid="export-settings-view">
      <div className="min-h-0 flex-1 overflow-y-auto py-3 pr-1">
        <div className="grid gap-5 lg:grid-cols-[minmax(240px,32%)_minmax(0,1fr)]">
          <div className="min-w-0 space-y-3.5 [overflow-wrap:anywhere]">
            {props.sequencePicker.options.length > 1 && (
              <ExportSequencePicker {...props.sequencePicker} />
            )}

            <ExportRangeSummary {...props.rangeSummary} />

            <ExportPreflightPanel preflight={props.preflight} />
          </div>

          <div className="space-y-4 min-w-0">
            <ExportVideoSettings {...props.video} />
          </div>
        </div>
      </div>

      <ExportSettingsFooter {...props.footer} />
    </div>
  )
}
