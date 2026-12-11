import type { OfxParamDescriptor, OfxParamValue, OfxPluginDescriptor } from './types'

export interface SetOfxEffectParamCommand {
  readonly op: 'updateEffectParam'
  readonly item_id: string
  readonly effect_id: string
  readonly param_key: string
  readonly value: number | boolean | string
}

export interface ToggleOfxEffectCommand {
  readonly op: 'setEffectEnabled'
  readonly item_id: string
  readonly effect_id: string
  readonly enabled: boolean
}

/**
 * Sanitizes an OpenFX plugin identifier into the colon-free `gpu_effect_type` segment matching
 * Rust's `editor_plugins::ofx_effect_type_key` and `PropertyRegistry::parse_id`.
 */
export function ofxEffectTypeKey(pluginId: string): string {
  const sanitized = pluginId.replace(/[^A-Za-z0-9._-]/g, '_')
  return sanitized.length > 0 ? `ofx.${sanitized}` : 'ofx.unknown'
}

/**
 * Builds the canonical `PropertyRegistry` key (`effect:<gpu_effect_type>:<effect_id>:<param_key>`)
 * so any OpenFX parameter can be keyframed or targeted by expressions.
 */
export function ofxParamPropertyKey(
  pluginId: string,
  effectId: string,
  paramName: string,
): string {
  const cleanEffectId = effectId.replace(/:/g, '_')
  const cleanParam = paramName.replace(/:/g, '_') || 'param'
  return `effect:${ofxEffectTypeKey(pluginId)}:${cleanEffectId}:${cleanParam}`
}

/**
 * Serializes a typed [`OfxParamValue`] into a Session-compatible effect parameter value.
 */
export function serializeOfxParamForSession(value: OfxParamValue): number | boolean | string {
  switch (value.kind) {
    case 'double':
    case 'int':
    case 'choice':
      return value.value
    case 'boolean':
      return value.value
    case 'string':
      return value.value
    case 'rgba':
    case 'rgb':
    case 'double2d':
      return JSON.stringify(value.value)
  }
}

export function buildSetOfxParamCommand(
  itemId: string,
  effectId: string,
  paramName: string,
  value: OfxParamValue,
): SetOfxEffectParamCommand {
  return {
    op: 'updateEffectParam',
    item_id: itemId,
    effect_id: effectId,
    param_key: paramName,
    value: serializeOfxParamForSession(value),
  }
}

export function buildToggleOfxEffectCommand(
  itemId: string,
  effectId: string,
  enabled: boolean,
): ToggleOfxEffectCommand {
  return {
    op: 'setEffectEnabled',
    item_id: itemId,
    effect_id: effectId,
    enabled,
  }
}

export function defaultOfxParamValue(param: OfxParamDescriptor): OfxParamValue | null {
  if (param.defaultValue) return param.defaultValue
  switch (param.paramType) {
    case 'double':
      return { kind: 'double', value: param.min ?? 0 }
    case 'int':
      return { kind: 'int', value: Math.round(param.min ?? 0) }
    case 'boolean':
      return { kind: 'boolean', value: false }
    case 'rgba':
      return { kind: 'rgba', value: [1, 1, 1, 1] }
    case 'rgb':
      return { kind: 'rgb', value: [1, 1, 1] }
    case 'double2d':
      return { kind: 'double2d', value: [0, 0] }
    case 'choice':
      return { kind: 'choice', value: 0 }
    case 'string':
      return { kind: 'string', value: '' }
    case 'group':
      return null
  }
}

export function buildInitialOfxParamMap(
  plugin: OfxPluginDescriptor,
): Record<string, OfxParamValue> {
  const out: Record<string, OfxParamValue> = {}
  for (const param of plugin.parameters) {
    const def = defaultOfxParamValue(param)
    if (def) {
      out[param.name] = def
    }
  }
  return out
}

export function activeGpuBackends(plugin: OfxPluginDescriptor): string[] {
  const backends: string[] = []
  if (plugin.gpu.metal) backends.push('metal')
  if (plugin.gpu.cuda) backends.push('cuda')
  if (plugin.gpu.opencl) backends.push('opencl')
  if (plugin.gpu.opengl) backends.push('opengl')
  return backends
}
