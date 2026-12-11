import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, RotateCw, X } from 'lucide-react'
import type { AudioPluginCrashEvent } from './types'

export interface PluginCrashBannerProps {
  readonly events: readonly AudioPluginCrashEvent[]
  readonly onReload: (stripId: string, slotId: string) => void
  readonly onDismiss: (stripId: string, slotId: string) => void
}

/**
 * Non-blocking crash-recovery banner surfaced whenever an isolated out-of-process audio plugin
 * worker crashes (`SIGSEGV` / access violation / watchdog timeout). The audio engine continues
 * uninterrupted with the crashed slot bypassed while offering one-click reload.
 */
export const PluginCrashBanner = memo(function PluginCrashBanner({
  events,
  onReload,
  onDismiss,
}: PluginCrashBannerProps) {
  const { t } = useTranslation()
  if (events.length === 0) return null

  return (
    <div
      role="alert"
      data-plugin-crash-banner="true"
      className="flex flex-col gap-1.5 rounded-md border border-amber-500/50 bg-amber-950/70 px-3 py-2 text-xs text-amber-100"
    >
      <div className="flex items-center gap-1.5 font-semibold text-amber-200">
        <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-400" />
        <span>{t('audioPlugins.crashBanner.title')}</span>
      </div>
      <div className="flex flex-col gap-1">
        {events.map((ev) => {
          const key = `${ev.stripId}::${ev.slotId}`
          return (
            <div
              key={key}
              data-plugin-crash-item={key}
              className="flex flex-wrap items-center justify-between gap-2 rounded bg-black/25 px-2 py-1"
            >
              <div className="min-w-0 flex-1">
                <span className="text-[11px] leading-snug text-amber-100/95">
                  {t('audioPlugins.crashBanner.detail', {
                    plugin: ev.pluginName,
                    strip: ev.stripName,
                    reason: ev.reason,
                  })}
                </span>
                {ev.crashCount > 1 && (
                  <span className="ml-1.5 inline-block rounded bg-amber-500/20 px-1 py-0.5 font-mono text-[10px] text-amber-200">
                    {t('audioPlugins.crashBanner.crashCount', { count: ev.crashCount })}
                  </span>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  data-plugin-crash-reload={key}
                  onClick={() => onReload(ev.stripId, ev.slotId)}
                  className="inline-flex h-6 items-center gap-1 rounded bg-amber-500 px-2 text-[11px] font-semibold text-black hover:bg-amber-400"
                >
                  <RotateCw className="h-3 w-3" />
                  {t('audioPlugins.crashBanner.reload')}
                </button>
                <button
                  type="button"
                  data-plugin-crash-dismiss={key}
                  aria-label={t('audioPlugins.crashBanner.dismiss')}
                  onClick={() => onDismiss(ev.stripId, ev.slotId)}
                  className="inline-flex h-6 w-6 items-center justify-center rounded text-amber-200/80 hover:bg-amber-500/20 hover:text-amber-100"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          )
        })}
      </div>
    </div>
  )
})
