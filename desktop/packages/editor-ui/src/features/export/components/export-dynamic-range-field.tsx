import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import type { ExportDynamicRange } from '../utils/export-dynamic-range'

export interface ExportDynamicRangeFieldProps {
  /** The ranges this export can choose; with SDR alone the field is absent. */
  options: readonly ExportDynamicRange[]
  value: ExportDynamicRange
  onChange: (value: ExportDynamicRange) => void
}

export function ExportDynamicRangeField({ options, value, onChange }: ExportDynamicRangeFieldProps) {
  const { t } = useTranslation()
  if (options.length < 2) return null

  return (
    <div className="grid gap-4 md:grid-cols-2">
      <div className="space-y-2">
        <Label htmlFor="dynamic-range">{t('colorManagement.export.dynamicRange')}</Label>
        <Select
          value={value}
          onValueChange={(next) => {
            const chosen = options.find((option) => option === next)
            if (chosen) onChange(chosen)
          }}
        >
          <SelectTrigger id="dynamic-range" data-testid="export-dynamic-range-select">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {options.map((option) => (
              <SelectItem key={option} value={option} data-value={option}>
                {t(`colorManagement.export.${option}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    </div>
  )
}
