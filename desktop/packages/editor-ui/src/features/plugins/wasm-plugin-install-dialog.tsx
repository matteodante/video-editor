import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, Cpu, Fingerprint, Lock, ShieldCheck, WifiOff, X } from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import type { WasmPluginDescriptor } from './wasm-ae-types'

export interface WasmPluginInstallDialogProps {
  readonly open: boolean
  readonly plugin: WasmPluginDescriptor | null
  readonly installing?: boolean
  readonly errorMessage?: string | null
  readonly onInstall: (plugin: WasmPluginDescriptor) => void
  readonly onCancel: () => void
}

function formatMib(bytes: number): string {
  const mib = bytes / (1024 * 1024)
  return mib >= 1 ? `${Math.round(mib)}` : mib.toFixed(1)
}

function formatKib(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const kib = bytes / 1024
  return kib >= 100 ? `${Math.round(kib)} KiB` : `${kib.toFixed(1)} KiB`
}

function formatFuel(fuel: number): string {
  if (fuel >= 1_000_000) {
    return `${(fuel / 1_000_000).toFixed(1)}M`
  }
  if (fuel >= 1_000) {
    return `${Math.round(fuel / 1_000)}K`
  }
  return `${Math.round(fuel)}`
}

/**
 * Confirmation dialog shown before installing a third-party WebAssembly effect or generator plugin.
 * Presents verified Wasmtime sandbox guarantees (zero filesystem, zero network, memory ceiling,
 * per-frame fuel budget) and the module's SHA-256 fingerprint.
 */
export const WasmPluginInstallDialog = memo(function WasmPluginInstallDialog({
  open,
  plugin,
  installing = false,
  errorMessage,
  onInstall,
  onCancel,
}: WasmPluginInstallDialogProps) {
  const { t } = useTranslation()

  if (!open || !plugin) return null

  const sandboxReady =
    plugin.sandbox.zeroFilesystem && plugin.sandbox.zeroNetwork && plugin.sandbox.zeroImports

  return (
    <div
      role="dialog"
      aria-label={t('wasmAe.installDialog.title')}
      data-wasm-install-dialog="true"
      className="flex w-[500px] max-w-full flex-col gap-3 rounded-lg border border-border bg-background p-4 text-xs shadow-xl"
    >
      <div className="flex items-start justify-between gap-2 border-b border-border/60 pb-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <h3 className="truncate text-sm font-semibold text-foreground">
              {t('wasmAe.installDialog.title')}
            </h3>
            <span className="rounded bg-sky-500/20 px-1.5 py-0.5 font-mono text-[10px] uppercase text-sky-300">
              {plugin.kind === 'generator'
                ? t('wasmAe.installDialog.kindGenerator')
                : t('wasmAe.installDialog.kindEffect')}
            </span>
          </div>
          <p className="mt-0.5 text-[11px] text-muted-foreground">
            {t('wasmAe.installDialog.subtitle', {
              name: plugin.name,
              version: plugin.version,
            })}
          </p>
        </div>
        <button
          type="button"
          aria-label={t('wasmAe.installDialog.cancel')}
          onClick={onCancel}
          className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="rounded border border-border/60 bg-muted/20 p-2.5">
        <div className="flex items-center justify-between gap-2">
          <span className="font-medium text-foreground">{plugin.name}</span>
          <span className="inline-flex items-center gap-2 font-mono text-[10px] text-muted-foreground tabular-nums">
            <span>{formatKib(plugin.byteLen)}</span>
            <span>ABI v{plugin.abiVersion}</span>
          </span>
        </div>
        <div className="mt-0.5 flex flex-wrap items-center gap-x-2 font-mono text-[10px] text-muted-foreground">
          <span>{plugin.id}</span>
          {plugin.author && <span>{plugin.author}</span>}
        </div>
        {plugin.description && (
          <p className="mt-1.5 text-[11px] text-muted-foreground">{plugin.description}</p>
        )}
      </div>

      <div className="flex flex-col gap-1.5" data-wasm-sandbox-guarantees="true">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-emerald-300">
          <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
          <span>{t('wasmAe.installDialog.sandboxHeading')}</span>
        </div>
        <ul className="grid grid-cols-1 gap-1.5 rounded border border-emerald-500/30 bg-emerald-950/25 p-2.5 text-[11px] text-emerald-100">
          <li className="flex items-center gap-2">
            <Lock className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
            <span>{t('wasmAe.installDialog.zeroFilesystem')}</span>
          </li>
          <li className="flex items-center gap-2">
            <WifiOff className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
            <span>{t('wasmAe.installDialog.zeroNetwork')}</span>
          </li>
          <li className="flex items-center gap-2">
            <Cpu className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
            <span>
              {t('wasmAe.installDialog.resourceCaps', {
                memoryMib: formatMib(plugin.sandbox.maxMemoryBytes),
                fuel: formatFuel(plugin.sandbox.maxFuelPerFrame),
              })}
            </span>
          </li>
        </ul>
      </div>

      <div className="flex flex-col gap-1">
        <div className="flex items-center gap-1.5 text-[11px] font-medium text-muted-foreground">
          <Fingerprint className="h-3.5 w-3.5 shrink-0" />
          <span>{t('wasmAe.installDialog.sha256Label')}</span>
        </div>
        <code
          data-wasm-sha256="true"
          className="break-all rounded border border-border/60 bg-muted/40 px-2 py-1.5 font-mono text-[10px] text-foreground"
        >
          {plugin.sha256}
        </code>
      </div>

      {plugin.parameters.length > 0 && (
        <div className="flex flex-col gap-1">
          <span className="text-[11px] font-medium text-muted-foreground">
            {t('wasmAe.installDialog.parametersCount', { count: plugin.parameters.length })}
          </span>
          <div className="flex flex-wrap gap-1">
            {plugin.parameters.map((param) => (
              <span
                key={param.name}
                className="rounded bg-muted px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground"
              >
                {param.label} ({param.paramType})
              </span>
            ))}
          </div>
        </div>
      )}

      {errorMessage && (
        <div
          role="alert"
          className="flex items-center gap-1.5 rounded border border-destructive/40 bg-destructive/10 px-2.5 py-1.5 text-[11px] text-destructive"
        >
          <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
          <span>{errorMessage}</span>
        </div>
      )}

      <div className="flex items-center justify-end gap-2 border-t border-border/60 pt-2">
        <button
          type="button"
          data-wasm-install-cancel="true"
          onClick={onCancel}
          className="h-7 rounded border border-border bg-muted/40 px-3 text-[11px] font-medium text-foreground hover:bg-muted"
        >
          {t('wasmAe.installDialog.cancel')}
        </button>
        <button
          type="button"
          disabled={installing || !sandboxReady}
          data-wasm-install-confirm="true"
          onClick={() => onInstall(plugin)}
          className={cn(
            'h-7 rounded bg-sky-600 px-3 text-[11px] font-semibold text-white hover:bg-sky-500 disabled:opacity-50',
          )}
        >
          {installing ? t('wasmAe.installDialog.installing') : t('wasmAe.installDialog.install')}
        </button>
      </div>
    </div>
  )
})
