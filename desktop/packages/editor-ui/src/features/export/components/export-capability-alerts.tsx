import { useTranslation } from 'react-i18next'
import { AlertCircle } from 'lucide-react'
import { Alert, AlertDescription } from '@/components/ui/alert'

export interface ExportCapabilityAlertsProps {
  isCheckingSupport: boolean
  supportError: string | null
  hasSupportedPath: boolean
  width: number
  height: number
}

export function ExportCapabilityAlerts({
  isCheckingSupport,
  supportError,
  hasSupportedPath,
  width,
  height,
}: ExportCapabilityAlertsProps) {
  const { t } = useTranslation()

  if (isCheckingSupport) return null

  if (supportError) {
    return (
      <Alert>
        <AlertCircle className="h-4 w-4" />
        <AlertDescription>{t('export.settings.codecSupportUnverified')}</AlertDescription>
      </Alert>
    )
  }

  if (hasSupportedPath) return null

  return (
    <Alert>
      <AlertCircle className="h-4 w-4" />
      <AlertDescription>{t('export.settings.cannotEncode', { width, height })}</AlertDescription>
    </Alert>
  )
}
