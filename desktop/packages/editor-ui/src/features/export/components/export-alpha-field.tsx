import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { ALPHA_MODE_OPTIONS, type ExportAlphaMode } from '../utils/alpha-delivery'

export interface ExportAlphaFieldProps {
  supported: boolean
  value: ExportAlphaMode
  onChange: (value: ExportAlphaMode) => void
}

const OPTION_KEYS: Record<ExportAlphaMode, string> = {
  none: 'export.settings.alphaModeNone',
  straight: 'export.settings.alphaModeStraight',
  premultiplied: 'export.settings.alphaModePremultiplied',
}

export function ExportAlphaField({ supported, value, onChange }: ExportAlphaFieldProps) {
  const { t } = useTranslation()
  if (!supported) return null

  return (
    <div className="space-y-2">
      <Label htmlFor="alpha-mode">{t('export.settings.alphaMode')}</Label>
      <Select value={value} onValueChange={(v) => onChange(v as ExportAlphaMode)}>
        <SelectTrigger id="alpha-mode">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {ALPHA_MODE_OPTIONS.map((mode) => (
            <SelectItem key={mode} value={mode}>
              {t(OPTION_KEYS[mode])}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <p className="text-xs text-muted-foreground">{t('export.settings.alphaModeHint')}</p>
    </div>
  )
}
