import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Plus } from 'lucide-react'
import type {
  EditorCommand,
  OfxParamDescriptorInfo,
  WasmPluginDescriptorInfo,
} from '@editor/host-bridge'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { getHostBridge } from '@/studio/desktop/bridge'
import { createLogger } from '@/shared/logging/logger'
import {
  OfxCrashBanner,
  OfxParamInspector,
  buildSetOfxParamCommand,
  buildToggleOfxEffectCommand,
  defaultOfxParamValue,
  type OfxCrashEvent,
  type OfxEffectInstanceView,
  type OfxParamDescriptor,
  type OfxParamType,
  type OfxParamValue,
  type OfxPluginDescriptor,
} from '@/features/plugins'

const log = createLogger('OfxEffectsHost')

const INTERNAL_PLUGIN_PARAM_KEYS = new Set([
  'pluginId',
  'pluginName',
  'bundlePath',
  'wasmPath',
  'bypassed',
  'enabled',
])

function normalizeParamType(raw: string): OfxParamType {
  switch (raw) {
    case 'double':
    case 'int':
    case 'boolean':
    case 'rgba':
    case 'rgb':
    case 'double2d':
    case 'choice':
    case 'string':
    case 'group':
      return raw
    default:
      return 'double'
  }
}

function mapParamInfo(param: OfxParamDescriptorInfo): OfxParamDescriptor {
  const paramType = normalizeParamType(param.paramType)
  return {
    name: param.name,
    label: param.label,
    scriptName: param.scriptName,
    hint: param.hint,
    paramType,
    parentGroup: param.parentGroup,
    defaultValue: null,
    min: param.min,
    max: param.max,
    displayMin: param.displayMin,
    displayMax: param.displayMax,
    increment: param.increment,
    choices: param.choices,
    animatable: param.animatable,
    secret: param.secret,
    enabled: param.enabled,
  }
}

function mapWasmParamToOfxDescriptor(
  param: WasmPluginDescriptorInfo['parameters'][number],
): OfxParamDescriptor {
  const paramType: OfxParamType =
    param.paramType === 'bool'
      ? 'boolean'
      : param.paramType === 'int'
        ? 'int'
        : param.paramType === 'color'
          ? 'rgba'
          : 'double'
  return {
    name: param.name,
    label: param.label,
    scriptName: param.name,
    hint: '',
    paramType,
    defaultValue: null,
    min: param.min,
    max: param.max,
    displayMin: param.min,
    displayMax: param.max,
    increment: param.step,
    choices: [],
    animatable: param.animatable,
    secret: false,
    enabled: true,
  }
}

function decodeOfxParamValue(
  param: OfxParamDescriptor,
  raw: number | boolean | string | undefined,
): OfxParamValue {
  if (raw === undefined) {
    return defaultOfxParamValue(param) ?? { kind: 'double', value: 0 }
  }
  switch (param.paramType) {
    case 'double':
      return { kind: 'double', value: typeof raw === 'number' ? raw : Number(raw) || 0 }
    case 'int':
      return { kind: 'int', value: typeof raw === 'number' ? Math.round(raw) : Math.round(Number(raw) || 0) }
    case 'choice':
      return { kind: 'choice', value: typeof raw === 'number' ? Math.round(raw) : Math.round(Number(raw) || 0) }
    case 'boolean':
      return { kind: 'boolean', value: Boolean(raw) }
    case 'string':
      return { kind: 'string', value: String(raw) }
    case 'rgba': {
      try {
        const arr = typeof raw === 'string' ? (JSON.parse(raw) as number[]) : []
        if (arr.length >= 4) return { kind: 'rgba', value: [arr[0]!, arr[1]!, arr[2]!, arr[3]!] }
      } catch {
        // Fallback to default below.
      }
      return { kind: 'rgba', value: [1, 1, 1, 1] }
    }
    case 'rgb': {
      try {
        const arr = typeof raw === 'string' ? (JSON.parse(raw) as number[]) : []
        if (arr.length >= 3) return { kind: 'rgb', value: [arr[0]!, arr[1]!, arr[2]!] }
      } catch {
        // Fallback to default below.
      }
      return { kind: 'rgb', value: [1, 1, 1] }
    }
    case 'double2d': {
      try {
        const arr = typeof raw === 'string' ? (JSON.parse(raw) as number[]) : []
        if (arr.length >= 2) return { kind: 'double2d', value: [arr[0]!, arr[1]!] }
      } catch {
        // Fallback to default below.
      }
      return { kind: 'double2d', value: [0, 0] }
    }
    case 'group':
      return { kind: 'double', value: 0 }
  }
}

export interface OfxEffectsHostProps {
  readonly itemId: string
  readonly effects: readonly ItemEffect[]
  readonly onParamChange: (effectId: string, paramKey: string, value: number | boolean | string) => void
  readonly onToggleEnabled: (effectId: string) => void
  readonly onApplyWasmPlugin?: (plugin: WasmPluginDescriptorInfo) => void
}

export const OfxEffectsHost = memo(function OfxEffectsHost({
  itemId,
  effects,
  onParamChange,
  onToggleEnabled,
  onApplyWasmPlugin,
}: OfxEffectsHostProps) {
  const { t } = useTranslation()

  const pluginEffects = useMemo(
    () =>
      effects.filter(
        (entry): entry is ItemEffect & { effect: GpuEffect } =>
          entry.effect.type === 'gpu-effect' &&
          (entry.effect.gpuEffectType.startsWith('ofx.') ||
            entry.effect.gpuEffectType.startsWith('wasm.')),
      ),
    [effects],
  )

  const ofxEffects = useMemo(
    () => pluginEffects.filter((entry) => entry.effect.gpuEffectType.startsWith('ofx.')),
    [pluginEffects],
  )

  const [paramsByPluginId, setParamsByPluginId] = useState<Record<string, readonly OfxParamDescriptor[]>>({})
  const [wasmPlugins, setWasmPlugins] = useState<readonly WasmPluginDescriptorInfo[]>([])
  const [crashEvents, setCrashEvents] = useState<OfxCrashEvent[]>([])
  const [hostError, setHostError] = useState<string | null>(null)

  useEffect(() => {
    const bridge = getHostBridge()?.plugins
    if (!bridge || typeof bridge.listWasmPlugins !== 'function') return
    let active = true
    void bridge
      .listWasmPlugins()
      .then((plugins) => {
        if (!active) return
        setWasmPlugins(plugins)
      })
      .catch((err: unknown) => {
        log.warn('Failed to list installed WASM plugins:', err)
      })
    return () => {
      active = false
    }
  }, [itemId])

  useEffect(() => {
    if (ofxEffects.length === 0) return
    const bridge = getHostBridge()?.plugins
    if (!bridge) return
    let active = true

    for (const entry of ofxEffects) {
      const explicitPluginId =
        typeof entry.effect.params.pluginId === 'string' && entry.effect.params.pluginId.length > 0
          ? entry.effect.params.pluginId
          : entry.effect.gpuEffectType.slice(4)
      if (paramsByPluginId[explicitPluginId]) continue
      void bridge
        .getOfxPluginParams(explicitPluginId)
        .then((params) => {
          if (!active) return
          setParamsByPluginId((prev) => ({
            ...prev,
            [explicitPluginId]: params.map(mapParamInfo),
          }))
        })
        .catch((err: unknown) => {
          log.warn(`Failed to load OpenFX parameters for ${explicitPluginId}:`, err)
        })
    }

    void bridge
      .ofxCrashEvents(false)
      .then((events) => {
        if (!active) return
        setCrashEvents(
          events.map((ev) => ({
            instanceId: ev.instanceId,
            layerId: ev.layerId,
            pluginId: ev.pluginId,
            pluginName: ev.pluginName,
            reason: ev.reason,
            crashCount: ev.crashCount,
            exitCode: ev.exitCode,
            timestampMs: ev.timestampMs,
          })),
        )
      })
      .catch((err: unknown) => {
        log.warn('Failed to query OpenFX crash events:', err)
      })

    return () => {
      active = false
    }
  }, [ofxEffects, paramsByPluginId])

  const handleReloadCrash = useCallback((instanceId: string) => {
    const bridge = getHostBridge()?.plugins
    setHostError(null)
    if (bridge) {
      void bridge.reloadOfxPlugin(instanceId).catch((err: unknown) => {
        const message = err instanceof Error ? err.message : String(err)
        log.warn(`Failed to reload OpenFX plugin instance ${instanceId}:`, err)
        setHostError(message)
      })
    }
    setCrashEvents((prev) => prev.filter((ev) => ev.instanceId !== instanceId))
  }, [])

  const handleDismissCrash = useCallback((instanceId: string) => {
    setCrashEvents((prev) => prev.filter((ev) => ev.instanceId !== instanceId))
  }, [])

  const wasmPluginsById = useMemo(() => {
    const map = new Map<string, WasmPluginDescriptorInfo>()
    for (const plugin of wasmPlugins) {
      map.set(plugin.id, plugin)
    }
    return map
  }, [wasmPlugins])

  const customWasmPlugins = useMemo(
    () => wasmPlugins.filter((plugin) => !plugin.builtin),
    [wasmPlugins],
  )

  if (
    pluginEffects.length === 0 &&
    crashEvents.length === 0 &&
    !hostError &&
    !(onApplyWasmPlugin && customWasmPlugins.length > 0)
  ) {
    return null
  }

  return (
    <div className="space-y-2" data-testid="ofx-effects-host">
      {hostError && (
        <div
          role="alert"
          data-testid="ofx-host-error"
          className="rounded border border-destructive/40 bg-destructive/10 px-2 py-1 text-[11px] text-destructive"
        >
          {hostError}
        </div>
      )}
      {crashEvents.length > 0 && (
        <OfxCrashBanner
          events={crashEvents}
          onReload={handleReloadCrash}
          onDismiss={handleDismissCrash}
        />
      )}
      {onApplyWasmPlugin && customWasmPlugins.length > 0 && (
        <div
          className="flex flex-wrap items-center gap-1 rounded border border-border/60 bg-muted/20 px-2 py-1.5"
          data-testid="wasm-installed-plugins"
        >
          <span className="text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
            WASM
          </span>
          {customWasmPlugins.map((plugin) => (
            <button
              key={plugin.id}
              type="button"
              data-testid={`wasm-apply-plugin-${plugin.id}`}
              onClick={() => onApplyWasmPlugin(plugin)}
              className="inline-flex items-center gap-1 rounded bg-sky-600/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-300 hover:bg-sky-600/30"
              title={t('plugins.manager.applyEffect')}
            >
              <Plus className="h-2.5 w-2.5" />
              {plugin.name}
            </button>
          ))}
        </div>
      )}
      {pluginEffects.map((entry) => {
        const isWasm = entry.effect.gpuEffectType.startsWith('wasm.')
        const rawSuffix = entry.effect.gpuEffectType.slice(isWasm ? 5 : 4)
        const pluginId =
          typeof entry.effect.params.pluginId === 'string' &&
          entry.effect.params.pluginId.length > 0
            ? entry.effect.params.pluginId
            : rawSuffix
        const pluginName =
          typeof entry.effect.params.pluginName === 'string' &&
          entry.effect.params.pluginName.length > 0
            ? entry.effect.params.pluginName
            : pluginId
        const bundlePath =
          typeof entry.effect.params.bundlePath === 'string'
            ? entry.effect.params.bundlePath
            : ''

        const wasmMeta = isWasm ? wasmPluginsById.get(pluginId) : undefined
        const descriptors: readonly OfxParamDescriptor[] = isWasm
          ? wasmMeta
            ? wasmMeta.parameters.map(mapWasmParamToOfxDescriptor)
            : Object.entries(entry.effect.params)
                .filter(([key]) => !INTERNAL_PLUGIN_PARAM_KEYS.has(key))
                .map(([key, val]) => ({
                  name: key,
                  label: key,
                  scriptName: key,
                  hint: '',
                  paramType:
                    typeof val === 'boolean'
                      ? 'boolean'
                      : typeof val === 'string'
                        ? 'string'
                        : 'double',
                  choices: [],
                  animatable: true,
                  secret: false,
                  enabled: true,
                }))
          : (paramsByPluginId[pluginId] ??
            Object.entries(entry.effect.params)
              .filter(([key]) => !INTERNAL_PLUGIN_PARAM_KEYS.has(key))
              .map(([key, val]) => ({
                name: key,
                label: key,
                scriptName: key,
                hint: '',
                paramType:
                  typeof val === 'boolean'
                    ? 'boolean'
                    : typeof val === 'string'
                      ? 'string'
                      : 'double',
                choices: [],
                animatable: true,
                secret: false,
                enabled: true,
              })))

        const plugin: OfxPluginDescriptor = {
          id: pluginId,
          name: wasmMeta?.name ?? pluginName,
          grouping: isWasm ? 'WebAssembly' : 'OpenFX',
          description: wasmMeta?.description ?? '',
          version: wasmMeta?.version ?? '1.5',
          apiVersion: 1,
          bundlePath,
          supportedContexts: [],
          gpu: { metal: false, cuda: false, opencl: false, opengl: false },
          parameters: descriptors,
          builtin: wasmMeta?.builtin ?? false,
        }

        const values: Record<string, OfxParamValue> = {}
        for (const desc of descriptors) {
          values[desc.name] = decodeOfxParamValue(desc, entry.effect.params[desc.name])
        }

        const instance: OfxEffectInstanceView = {
          instanceId: entry.id,
          layerId: itemId,
          plugin,
          enabled: entry.enabled,
          values,
        }

        return (
          <OfxParamInspector
            key={entry.id}
            instance={instance}
            onChangeParam={(paramName, value) => {
              const cmd: EditorCommand = buildSetOfxParamCommand(itemId, entry.id, paramName, value)
              if (cmd.op === 'updateEffectParam') {
                onParamChange(entry.id, cmd.param, cmd.value)
              }
            }}
            onToggleEnabled={(enabled) => {
              const cmd: EditorCommand = buildToggleOfxEffectCommand(itemId, entry.id, enabled)
              if (cmd.op === 'setEffectEnabled') {
                onToggleEnabled(entry.id)
              }
            }}
            onReload={isWasm ? undefined : () => handleReloadCrash(entry.id)}
          />
        )
      })}
    </div>
  )
})
