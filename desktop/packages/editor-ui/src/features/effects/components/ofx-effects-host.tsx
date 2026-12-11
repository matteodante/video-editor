import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import type { EditorCommand, OfxParamDescriptorInfo } from '@editor/host-bridge'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { getHostBridge } from '@/studio/desktop/bridge'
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
}

export const OfxEffectsHost = memo(function OfxEffectsHost({
  itemId,
  effects,
  onParamChange,
  onToggleEnabled,
}: OfxEffectsHostProps) {
  const ofxEffects = useMemo(
    () =>
      effects.filter(
        (entry): entry is ItemEffect & { effect: GpuEffect } =>
          entry.effect.type === 'gpu-effect' && entry.effect.gpuEffectType.startsWith('ofx.'),
      ),
    [effects],
  )

  const [paramsByPluginId, setParamsByPluginId] = useState<Record<string, readonly OfxParamDescriptor[]>>({})
  const [crashEvents, setCrashEvents] = useState<OfxCrashEvent[]>([])

  useEffect(() => {
    if (ofxEffects.length === 0) return
    const bridge = getHostBridge()?.plugins
    if (!bridge) return
    let active = true

    for (const entry of ofxEffects) {
      const pluginId = entry.effect.gpuEffectType.slice(4)
      if (paramsByPluginId[pluginId]) continue
      void bridge
        .getOfxPluginParams(pluginId)
        .then((params) => {
          if (!active) return
          setParamsByPluginId((prev) => ({
            ...prev,
            [pluginId]: params.map(mapParamInfo),
          }))
        })
        .catch(() => {})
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
      .catch(() => {})

    return () => {
      active = false
    }
  }, [ofxEffects, paramsByPluginId])

  const handleReloadCrash = useCallback((instanceId: string) => {
    const bridge = getHostBridge()?.plugins
    if (bridge) {
      void bridge.reloadOfxPlugin(instanceId).catch(() => {})
    }
    setCrashEvents((prev) => prev.filter((ev) => ev.instanceId !== instanceId))
  }, [])

  const handleDismissCrash = useCallback((instanceId: string) => {
    setCrashEvents((prev) => prev.filter((ev) => ev.instanceId !== instanceId))
  }, [])

  if (ofxEffects.length === 0 && crashEvents.length === 0) return null

  return (
    <div className="space-y-2" data-testid="ofx-effects-host">
      {crashEvents.length > 0 && (
        <OfxCrashBanner
          events={crashEvents}
          onReload={handleReloadCrash}
          onDismiss={handleDismissCrash}
        />
      )}
      {ofxEffects.map((entry) => {
        const pluginId = entry.effect.gpuEffectType.slice(4)
        const descriptors: readonly OfxParamDescriptor[] =
          paramsByPluginId[pluginId] ??
          Object.entries(entry.effect.params).map(([key, val]) => ({
            name: key,
            label: key,
            scriptName: key,
            hint: '',
            paramType:
              typeof val === 'boolean' ? 'boolean' : typeof val === 'string' ? 'string' : 'double',
            choices: [],
            animatable: true,
            secret: false,
            enabled: true,
          }))

        const plugin: OfxPluginDescriptor = {
          id: pluginId,
          name: pluginId,
          grouping: 'OpenFX',
          description: '',
          version: '1.5',
          apiVersion: 1,
          bundlePath: '',
          supportedContexts: [],
          gpu: { metal: false, cuda: false, opencl: false, opengl: false },
          parameters: descriptors,
          builtin: false,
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
            onReload={() => handleReloadCrash(entry.id)}
          />
        )
      })}
    </div>
  )
})
