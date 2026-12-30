import { memo, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  Plug,
  Plus,
  Power,
  RotateCw,
  Settings2,
  Trash2,
} from 'lucide-react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { cn } from '@/shared/ui/cn'
import { getHostBridge } from '@/studio/desktop/bridge'
import { MixerParamSlider } from '../mixer-param-slider'
import {
  buildSetAudioPluginParamCommand,
  formatPdcLatencyMs,
  moveSlotInOrder,
  totalActiveStripLatency,
} from './plugin-commands'
import type { AudioPluginSlotView, ScannedAudioPlugin } from './types'

export interface PluginInsertRackProps {
  readonly stripId: string
  readonly stripName: string
  readonly slots: readonly AudioPluginSlotView[]
  readonly catalog: readonly ScannedAudioPlugin[]
  readonly compensatedBusLatencySamples?: number
  readonly onAddPlugin: (stripId: string, plugin: ScannedAudioPlugin) => void
  readonly onRemovePlugin: (stripId: string, slotId: string) => void
  readonly onToggleBypass: (stripId: string, slotId: string, bypassed: boolean) => void
  readonly onReorderPlugins: (stripId: string, order: string[]) => void
  readonly onToggleGui: (stripId: string, slot: AudioPluginSlotView) => void
  readonly onReloadSlot: (stripId: string, slotId: string) => void
  readonly onOpenScanner: () => void
}

/**
 * Channel-strip audio plugin insert rack control with compact PDC latency badge, per-slot bypass,
 * native GUI toggle, parameter automation sliders, and inline crash recovery.
 */
export const PluginInsertRack = memo(function PluginInsertRack({
  stripId,
  stripName,
  slots,
  catalog,
  compensatedBusLatencySamples,
  onAddPlugin,
  onRemovePlugin,
  onToggleBypass,
  onReorderPlugins,
  onToggleGui,
  onReloadSlot,
  onOpenScanner,
}: PluginInsertRackProps) {
  const { t } = useTranslation()
  const [expandedSlotId, setExpandedSlotId] = useState<string | null>(slots[0]?.id ?? null)

  const stripLatency = totalActiveStripLatency(slots)
  const pdcSamples = compensatedBusLatencySamples ?? stripLatency
  const hasCrash = slots.some((slot) => slot.runtimeState?.state === 'crashed')
  const activeCount = slots.filter(
    (slot) => !slot.bypassed && slot.runtimeState?.state !== 'crashed',
  ).length

  return (
    <div className="flex flex-col gap-0.5" data-strip-plugin-rack={stripId}>
      <Popover>
        <PopoverTrigger asChild>
          <button
            type="button"
            aria-label={t('audioPlugins.rack.openRack', { name: stripName })}
            data-tooltip={t('audioPlugins.rack.openRack', { name: stripName })}
            data-strip-plugin-trigger={stripId}
            className={cn(
              'flex h-4 items-center justify-between rounded-sm px-1 text-[9px] font-semibold uppercase tracking-wide transition-colors',
              hasCrash
                ? 'bg-amber-600/80 text-white hover:bg-amber-600'
                : activeCount > 0
                  ? 'bg-indigo-600/80 text-white hover:bg-indigo-600'
                  : 'bg-muted/40 text-muted-foreground hover:bg-muted/70 hover:text-foreground',
            )}
          >
            <span className="flex items-center gap-0.5">
              <Plug className="h-2.5 w-2.5" />
              {t('audioPlugins.rack.button')}
            </span>
            {slots.length > 0 && <span className="font-mono text-[8px]">{slots.length}</span>}
          </button>
        </PopoverTrigger>
        <PopoverContent
          side="right"
          align="start"
          className="w-[340px] p-2.5 text-xs"
          data-strip-plugin-popover={stripId}
        >
          <div className="mb-2 flex items-center justify-between gap-2 border-b border-border/60 pb-1.5">
            <div className="min-w-0">
              <div className="truncate font-semibold text-foreground">
                {stripName} — {t('audioPlugins.rack.title')}
              </div>
              <div
                className="font-mono text-[10px] text-muted-foreground"
                title={t('audioPlugins.pdc.busCompensation')}
              >
                {pdcSamples > 0
                  ? t('audioPlugins.pdc.badge', {
                      samples: pdcSamples,
                      ms: formatPdcLatencyMs(pdcSamples),
                    })
                  : t('audioPlugins.pdc.zeroLatency')}
              </div>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                onClick={onOpenScanner}
                aria-label={t('audioPlugins.rack.openScanner')}
                data-tooltip={t('audioPlugins.rack.openScanner')}
                className="flex h-6 w-6 items-center justify-center rounded-sm bg-muted/60 text-muted-foreground hover:bg-muted hover:text-foreground"
              >
                <Settings2 className="h-3.5 w-3.5" />
              </button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <button
                    type="button"
                    data-plugin-add-trigger={stripId}
                    className="inline-flex h-6 items-center gap-1 rounded-sm bg-sky-600 px-2 text-[11px] font-semibold text-white hover:bg-sky-500"
                  >
                    <Plus className="h-3 w-3" />
                    {t('audioPlugins.rack.addPlugin')}
                  </button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="max-h-[260px] w-[240px] overflow-y-auto">
                  {catalog.length === 0 ? (
                    <div className="p-2 text-[11px] text-muted-foreground">
                      {t('audioPlugins.rack.noPluginsInstalled')}
                    </div>
                  ) : (
                    catalog.map((plugin) => (
                      <DropdownMenuItem
                        key={`${plugin.format}:${plugin.id}`}
                        onClick={() => onAddPlugin(stripId, plugin)}
                        className="flex items-center justify-between gap-2 text-xs"
                      >
                        <span className="truncate">{plugin.name}</span>
                        <span className="shrink-0 font-mono text-[9px] uppercase text-muted-foreground">
                          {t(`audioPlugins.formats.${plugin.format}`)}
                        </span>
                      </DropdownMenuItem>
                    ))
                  )}
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={onOpenScanner} className="text-xs">
                    {t('audioPlugins.rack.openScanner')}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </div>

          <div className="max-h-[min(380px,calc(var(--radix-popover-content-available-height)-72px))] overflow-y-auto pr-1">
            {slots.length === 0 ? (
              <p className="py-5 text-center text-[11px] text-muted-foreground">
                {t('audioPlugins.rack.emptyStrip')}
              </p>
            ) : (
              <div className="flex flex-col gap-1.5">
                {slots.map((slot, idx) => {
                  const isCrashed = slot.runtimeState?.state === 'crashed'
                  const isExpanded = expandedSlotId === slot.id

                  return (
                    <div
                      key={slot.id}
                      data-plugin-slot={slot.id}
                      className={cn(
                        'rounded border bg-background/80',
                        isCrashed
                          ? 'border-amber-500/70'
                          : slot.bypassed
                            ? 'border-border/50 opacity-65'
                            : 'border-border/70',
                      )}
                    >
                      <div className="flex items-center gap-1 px-1.5 py-1">
                        <button
                          type="button"
                          onClick={() => setExpandedSlotId(isExpanded ? null : slot.id)}
                          className="flex min-w-0 flex-1 items-center gap-1 text-left"
                        >
                          {isExpanded ? (
                            <ChevronDown className="h-3 w-3 shrink-0 text-muted-foreground" />
                          ) : (
                            <ChevronRight className="h-3 w-3 shrink-0 text-muted-foreground" />
                          )}
                          <span className="truncate text-[11px] font-medium">{slot.name}</span>
                          <span className="shrink-0 rounded bg-muted px-1 text-[8px] font-mono uppercase text-muted-foreground">
                            {t(`audioPlugins.formats.${slot.format}`)}
                          </span>
                        </button>

                        <button
                          type="button"
                          disabled={idx === 0}
                          aria-label={t('audioPlugins.rack.moveUp')}
                          onClick={() =>
                            onReorderPlugins(stripId, moveSlotInOrder(slots, slot.id, 'up'))
                          }
                          className="flex h-4 w-4 items-center justify-center rounded text-muted-foreground hover:bg-muted disabled:opacity-30"
                        >
                          <ArrowUp className="h-2.5 w-2.5" />
                        </button>
                        <button
                          type="button"
                          disabled={idx === slots.length - 1}
                          aria-label={t('audioPlugins.rack.moveDown')}
                          onClick={() =>
                            onReorderPlugins(stripId, moveSlotInOrder(slots, slot.id, 'down'))
                          }
                          className="flex h-4 w-4 items-center justify-center rounded text-muted-foreground hover:bg-muted disabled:opacity-30"
                        >
                          <ArrowDown className="h-2.5 w-2.5" />
                        </button>
                        <button
                          type="button"
                          aria-pressed={Boolean(slot.guiOpen)}
                          aria-label={
                            slot.guiOpen
                              ? t('audioPlugins.rack.closeGui')
                              : t('audioPlugins.rack.openGui')
                          }
                          onClick={() => onToggleGui(stripId, slot)}
                          className={cn(
                            'flex h-5 w-5 items-center justify-center rounded',
                            slot.guiOpen
                              ? 'bg-sky-600 text-white'
                              : 'text-muted-foreground hover:bg-muted hover:text-foreground',
                          )}
                        >
                          <ExternalLink className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          aria-pressed={!slot.bypassed}
                          aria-label={t('audioPlugins.rack.bypass', { name: slot.name })}
                          onClick={() => onToggleBypass(stripId, slot.id, !slot.bypassed)}
                          className={cn(
                            'flex h-5 w-5 items-center justify-center rounded',
                            slot.bypassed
                              ? 'bg-muted text-muted-foreground'
                              : 'bg-emerald-600/80 text-white hover:bg-emerald-600',
                          )}
                        >
                          <Power className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          aria-label={t('audioPlugins.rack.remove', { name: slot.name })}
                          onClick={() => onRemovePlugin(stripId, slot.id)}
                          className="flex h-5 w-5 items-center justify-center rounded text-muted-foreground hover:bg-destructive/20 hover:text-destructive"
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </div>

                      {isCrashed && (
                        <div className="flex items-center justify-between gap-2 border-t border-amber-500/40 bg-amber-950/50 px-2 py-1 text-[10px] text-amber-200">
                          <span className="flex items-center gap-1">
                            <AlertTriangle className="h-3 w-3 text-amber-400" />
                            {t('audioPlugins.rack.crashedBadge')}
                          </span>
                          <button
                            type="button"
                            data-plugin-slot-reload={slot.id}
                            onClick={() => onReloadSlot(stripId, slot.id)}
                            className="inline-flex items-center gap-1 rounded bg-amber-500 px-1.5 py-0.5 text-[10px] font-semibold text-black hover:bg-amber-400"
                          >
                            <RotateCw className="h-2.5 w-2.5" />
                            {t('audioPlugins.rack.reloadSlot')}
                          </button>
                        </div>
                      )}

                      {isExpanded && (
                        <div className="flex flex-col gap-1.5 border-t border-border/40 px-2 py-2">
                          <div className="flex items-center justify-between text-[10px] text-muted-foreground">
                            <span>{t('audioPlugins.rack.parameters')}</span>
                            <span className="font-mono">
                              {t('audioPlugins.pdc.stripLatency', {
                                samples: slot.bypassed || isCrashed ? 0 : slot.reportedLatencySamples,
                              })}
                            </span>
                          </div>
                          <PluginParameters key={slot.pluginId} stripId={stripId} slot={slot} />
                        </div>
                      )}
                    </div>
                  )
                })}
              </div>
            )}
          </div>
        </PopoverContent>
      </Popover>

      {pdcSamples > 0 && (
        <div
          data-strip-pdc-badge={stripId}
          title={t('audioPlugins.pdc.busCompensation')}
          className="truncate rounded-sm bg-sky-950/60 px-1 py-0.5 text-center font-mono text-[8px] text-sky-300"
        >
          {t('audioPlugins.pdc.badge', {
            samples: pdcSamples,
            ms: formatPdcLatencyMs(pdcSamples),
          })}
        </div>
      )}
    </div>
  )
})

function PluginParameters({ stripId, slot }: { stripId: string; slot: AudioPluginSlotView }) {
  const { t } = useTranslation()
  const [builtInParams, setBuiltInParams] = useState<AudioPluginSlotView['paramDescriptors']>()
  const { format, pluginId, paramDescriptors } = slot
  useEffect(() => {
    // Built-in inserts have no on-disk bundle or scan entry. Ask the worker only for its
    // own descriptors, never probe a library path read from a project.
    if (format !== 'builtinTest' || paramDescriptors?.length) return
    let active = true
    void getHostBridge()?.audioPlugins?.probe('', { format: 'builtinTest', outOfProcess: true })
      .then((plugins) => {
        if (!active) return
        const descriptor = plugins.find((plugin) => plugin.id === pluginId)
        setBuiltInParams(descriptor?.parameters.filter((param) => param.automatable))
      })
      .catch(() => {
        if (active) setBuiltInParams(undefined)
      })
    return () => { active = false }
  }, [format, pluginId, paramDescriptors])

  const params = paramDescriptors?.length
    ? paramDescriptors
    : format === 'builtinTest'
      ? builtInParams?.filter((param) => slot.parameters[param.id] !== undefined)
      : undefined
  if (!params?.length) {
    return <p className="text-[10px] text-muted-foreground">{t('audioPlugins.rack.noParameters')}</p>
  }
  return params.map((param) => (
    <MixerParamSlider
      key={param.id}
      label={param.name}
      min={param.min}
      max={param.max}
      step={Math.max((param.max - param.min) / 100, 0.01)}
      typedStep={0.01}
      value={slot.parameters[param.id] ?? param.defaultValue}
      format={(v) => `${v.toFixed(2)}${param.unit ? ' ' + param.unit : ''}`}
      edit={(value) => ({
        command: buildSetAudioPluginParamCommand(stripId, slot.id, param.id, value),
        label: 'SET_AUDIO_PLUGIN_PARAM',
      })}
    />
  ))
}
