import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, Check, Copy, Info, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { formatWarningsReport, type InterchangeWarning } from './types'

export interface InterchangeWarningsSummaryProps {
  warnings: readonly InterchangeWarning[]
  onDismiss?: () => void
  onCopy?: (report: string) => void | Promise<void>
}

export function InterchangeWarningsSummary({
  warnings,
  onDismiss,
  onCopy,
}: InterchangeWarningsSummaryProps) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)

  if (warnings.length === 0) return null

  const warningCount = warnings.filter((w) => w.severity === 'warning').length
  const infoCount = warnings.length - warningCount

  const handleCopy = async () => {
    const report = formatWarningsReport(warnings)
    if (onCopy) {
      await onCopy(report)
      setCopied(true)
      return
    }
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(report)
        setCopied(true)
      } catch {
        setCopied(false)
      }
    }
  }

  return (
    <div
      data-testid="interchange-warnings-summary"
      data-warning-count={warningCount}
      data-info-count={infoCount}
      className="flex flex-col gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 p-3 text-sm"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-medium text-amber-200">
          <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" />
          <span>{t('interchange.warnings.heading', { count: warnings.length })}</span>
        </div>
        <div className="flex items-center gap-1">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="interchange-warnings-copy"
            className="h-7 px-2 text-xs"
            onClick={() => void handleCopy()}
          >
            {copied ? <Check className="mr-1 h-3.5 w-3.5" /> : <Copy className="mr-1 h-3.5 w-3.5" />}
            {copied ? t('interchange.warnings.copied') : t('interchange.warnings.copy')}
          </Button>
          {onDismiss && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="interchange-warnings-dismiss"
              className="h-7 px-2 text-xs"
              onClick={onDismiss}
              aria-label={t('interchange.warnings.dismiss')}
            >
              <X className="h-3.5 w-3.5" />
            </Button>
          )}
        </div>
      </div>

      <ul className="flex max-h-48 flex-col gap-1.5 overflow-y-auto pr-1 text-xs">
        {warnings.map((w, index) => (
          <li
            key={`${w.code}-${w.trackId ?? ''}-${w.clipId ?? ''}-${index}`}
            data-testid="interchange-warning-item"
            data-severity={w.severity}
            data-code={w.code}
            className="flex items-start gap-2 rounded bg-background/60 px-2 py-1.5"
          >
            {w.severity === 'warning' ? (
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
            ) : (
              <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-sky-400" />
            )}
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-mono text-[11px] font-medium text-foreground">{w.code}</span>
                {w.trackId && (
                  <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
                    {t('interchange.warnings.trackBadge', { trackId: w.trackId })}
                  </span>
                )}
                {w.clipId && (
                  <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
                    {t('interchange.warnings.clipBadge', { clipId: w.clipId })}
                  </span>
                )}
              </div>
              <p className="break-words text-muted-foreground">{w.message}</p>
            </div>
          </li>
        ))}
      </ul>
    </div>
  )
}
