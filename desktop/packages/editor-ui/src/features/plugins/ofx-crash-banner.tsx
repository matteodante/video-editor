import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, RotateCw, X } from 'lucide-react'
import type { OfxCrashEvent } from './types'

export interface OfxCrashBannerProps {
  readonly events: readonly OfxCrashEvent[]
  readonly onReload: (instanceId: string) => void
  readonly onDismiss: (instanceId: string) => void
}

/**
 * Non-blocking crash-isolation banner displayed when an out-of-process OpenFX 1.5 image effect
 * worker crashes (`SIGSEGV` / access violation / watchdog timeout). The compositor keeps rendering
 * unaffected layers and returns the unmodified input frame for the bypassed effect while offering
 * one-click reload.
 */
export const OfxCrashBanner = memo(function OfxCrashBanner({
  events,
  onReload,
  onDismiss,
}: OfxCrashBannerProps) {
  const { t } = useTranslation()
  if (events.length === 0) return null

  return (
    <div
      role="alert"
      data-ofx-crash-banner="true"
      className="flex flex-col gap-1.5 rounded-md border border-amber-500/50 bg-amber-950/70 px-3 py-2 text-xs text-amber-100"
    >
      <div className="flex items-center gap-1.5 font-semibold text-amber-200">
        <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-400" />
        <span>{t('plugins.crashBanner.title')}</span>
      </div>
      <div className="flex flex-col gap-1">
        {events.map((ev) => (
          <div
            key={ev.instanceId}
            data-ofx-crash-item={ev.instanceId}
            className="flex flex-wrap items-center justify-between gap-2 rounded bg-black/25 px-2 py-1"
          >
            <div className="min-w-0 flex-1">
              <span className="text-[11px] leading-snug text-amber-100/95">
                {t('plugins.crashBanner.detail', {
                  plugin: ev.pluginName,
                  layer: ev.layerName ?? ev.layerId,
                  reason: ev.reason,
                })}
              </span>
              {ev.crashCount > 1 && (
                <span className="ml-1.5 inline-block rounded bg-amber-500/20 px-1 py-0.5 font-mono text-[10px] text-amber-200">
                  {t('plugins.crashBanner.crashCount', { count: ev.crashCount })}
                </span>
              )}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              <button
                type="button"
                data-ofx-crash-reload={ev.instanceId}
                onClick={() => onReload(ev.instanceId)}
                className="inline-flex h-6 items-center gap-1 rounded bg-amber-500 px-2 text-[11px] font-semibold text-black hover:bg-amber-400"
              >
                <RotateCw className="h-3 w-3" />
                {t('plugins.crashBanner.reload')}
              </button>
              <button
                type="button"
                data-ofx-crash-dismiss={ev.instanceId}
                aria-label={t('plugins.crashBanner.dismiss')}
                onClick={() => onDismiss(ev.instanceId)}
                className="inline-flex h-6 w-6 items-center justify-center rounded text-amber-200/80 hover:bg-amber-500/20 hover:text-amber-100"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  )
})
