import { memo, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronDown, ChevronRight, Diamond, RotateCw } from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import { defaultOfxParamValue, ofxParamPropertyKey } from './ofx-commands'
import type { OfxEffectInstanceView, OfxParamDescriptor, OfxParamValue } from './types'

export interface OfxParamInspectorProps {
  readonly instance: OfxEffectInstanceView
  readonly onChangeParam: (paramName: string, value: OfxParamValue) => void
  readonly onToggleKeyframe?: (propertyKey: string, paramName: string) => void
  readonly onToggleEnabled?: (enabled: boolean) => void
  readonly onReload?: () => void
}

function clampByte(v: number): number {
  return Math.max(0, Math.min(255, Math.round(v * 255)))
}

function rgbToHex(r: number, g: number, b: number): string {
  const hex = (n: number) => clampByte(n).toString(16).padStart(2, '0')
  return `#${hex(r)}${hex(g)}${hex(b)}`
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace(/^#/, '')
  if (clean.length !== 6) return [1, 1, 1]
  const r = Number.parseInt(clean.slice(0, 2), 16)
  const g = Number.parseInt(clean.slice(2, 4), 16)
  const b = Number.parseInt(clean.slice(4, 6), 16)
  if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) return [1, 1, 1]
  return [r / 255, g / 255, b / 255]
}

interface ParamRowProps {
  readonly pluginId: string
  readonly instanceId: string
  readonly param: OfxParamDescriptor
  readonly value: OfxParamValue | null
  readonly keyframed: boolean
  readonly onChange: (value: OfxParamValue) => void
  readonly onToggleKeyframe?: (propertyKey: string, paramName: string) => void
}

const ParamRow = memo(function ParamRow({
  pluginId,
  instanceId,
  param,
  value,
  keyframed,
  onChange,
  onToggleKeyframe,
}: ParamRowProps) {
  const { t } = useTranslation()
  const propertyKey = ofxParamPropertyKey(pluginId, instanceId, param.name)
  const effective = value ?? defaultOfxParamValue(param)
  const disabled = !param.enabled

  if (!effective) return null

  return (
    <div
      data-ofx-param-row={param.name}
      data-ofx-param-type={param.paramType}
      data-ofx-property-key={propertyKey}
      className="flex flex-col gap-1 rounded bg-muted/20 px-2 py-1.5"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="truncate text-[11px] font-medium text-foreground" title={param.hint}>
          {param.label}
        </span>
        {param.animatable && onToggleKeyframe && (
          <button
            type="button"
            aria-label={t('plugins.inspector.toggleKeyframe', { name: param.label })}
            aria-pressed={keyframed}
            data-ofx-keyframe-toggle={propertyKey}
            onClick={() => onToggleKeyframe(propertyKey, param.name)}
            className={cn(
              'inline-flex h-5 w-5 items-center justify-center rounded transition-colors',
              keyframed
                ? 'bg-sky-600 text-white'
                : 'text-muted-foreground hover:bg-muted hover:text-foreground',
            )}
          >
            <Diamond className="h-3 w-3" />
          </button>
        )}
      </div>

      {effective.kind === 'double' && (
        <div className="flex items-center gap-2">
          <input
            type="range"
            disabled={disabled}
            min={param.displayMin ?? param.min ?? 0}
            max={param.displayMax ?? param.max ?? 10}
            step={param.increment ?? 0.01}
            value={effective.value}
            aria-label={param.label}
            onChange={(e) => onChange({ kind: 'double', value: Number(e.currentTarget.value) })}
            className="h-1.5 flex-1 accent-sky-500"
          />
          <input
            type="number"
            disabled={disabled}
            step={param.increment ?? 0.01}
            value={effective.value}
            aria-label={param.label}
            onChange={(e) => onChange({ kind: 'double', value: Number(e.currentTarget.value) })}
            className="h-6 w-16 rounded border border-input bg-background px-1.5 font-mono tabular-nums text-[11px]"
          />
        </div>
      )}

      {effective.kind === 'int' && (
        <input
          type="number"
          disabled={disabled}
          min={param.min ?? undefined}
          max={param.max ?? undefined}
          step={1}
          value={effective.value}
          aria-label={param.label}
          onChange={(e) => onChange({ kind: 'int', value: Math.round(Number(e.currentTarget.value)) })}
          className="h-6 w-24 rounded border border-input bg-background px-1.5 font-mono tabular-nums text-[11px]"
        />
      )}

      {effective.kind === 'boolean' && (
        <label className="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
          <input
            type="checkbox"
            disabled={disabled}
            checked={effective.value}
            aria-label={param.label}
            onChange={(e) => onChange({ kind: 'boolean', value: e.currentTarget.checked })}
            className="h-3.5 w-3.5 accent-sky-500"
          />
          <span>
            {effective.value ? t('plugins.inspector.booleanOn') : t('plugins.inspector.booleanOff')}
          </span>
        </label>
      )}

      {effective.kind === 'rgba' && (
        <div className="flex items-center gap-1.5">
          <input
            type="color"
            disabled={disabled}
            value={rgbToHex(effective.value[0], effective.value[1], effective.value[2])}
            aria-label={param.label}
            onChange={(e) => {
              const [r, g, b] = hexToRgb(e.currentTarget.value)
              onChange({ kind: 'rgba', value: [r, g, b, effective.value[3]] })
            }}
            className="h-6 w-8 cursor-pointer rounded border border-input bg-transparent p-0.5"
          />
          <label className="flex items-center gap-1 text-[10px] text-muted-foreground">
            <span>{t('plugins.inspector.alphaLabel')}</span>
            <input
              type="number"
              disabled={disabled}
              min={0}
              max={1}
              step={0.05}
              value={effective.value[3]}
              onChange={(e) =>
                onChange({
                  kind: 'rgba',
                  value: [
                    effective.value[0],
                    effective.value[1],
                    effective.value[2],
                    Number(e.currentTarget.value),
                  ],
                })
              }
              className="h-6 w-14 rounded border border-input bg-background px-1 font-mono tabular-nums text-[11px]"
            />
          </label>
        </div>
      )}

      {effective.kind === 'rgb' && (
        <div className="flex items-center gap-1.5">
          <input
            type="color"
            disabled={disabled}
            value={rgbToHex(effective.value[0], effective.value[1], effective.value[2])}
            aria-label={param.label}
            onChange={(e) => {
              const [r, g, b] = hexToRgb(e.currentTarget.value)
              onChange({ kind: 'rgb', value: [r, g, b] })
            }}
            className="h-6 w-8 cursor-pointer rounded border border-input bg-transparent p-0.5"
          />
          <span className="font-mono tabular-nums text-[10px] text-muted-foreground">
            {rgbToHex(effective.value[0], effective.value[1], effective.value[2])}
          </span>
        </div>
      )}

      {effective.kind === 'double2d' && (
        <div className="flex items-center gap-2">
          <label className="flex items-center gap-1 text-[10px] text-muted-foreground">
            <span>{t('plugins.inspector.axisX')}</span>
            <input
              type="number"
              disabled={disabled}
              step={0.01}
              value={effective.value[0]}
              onChange={(e) =>
                onChange({
                  kind: 'double2d',
                  value: [Number(e.currentTarget.value), effective.value[1]],
                })
              }
              className="h-6 w-16 rounded border border-input bg-background px-1 font-mono tabular-nums text-[11px]"
            />
          </label>
          <label className="flex items-center gap-1 text-[10px] text-muted-foreground">
            <span>{t('plugins.inspector.axisY')}</span>
            <input
              type="number"
              disabled={disabled}
              step={0.01}
              value={effective.value[1]}
              onChange={(e) =>
                onChange({
                  kind: 'double2d',
                  value: [effective.value[0], Number(e.currentTarget.value)],
                })
              }
              className="h-6 w-16 rounded border border-input bg-background px-1 font-mono tabular-nums text-[11px]"
            />
          </label>
        </div>
      )}

      {effective.kind === 'choice' && (
        <select
          disabled={disabled}
          value={effective.value}
          aria-label={param.label}
          onChange={(e) => onChange({ kind: 'choice', value: Number(e.currentTarget.value) })}
          className="h-6 rounded border border-input bg-background px-1.5 text-[11px]"
        >
          {param.choices.map((choice, index) => (
            <option key={`${choice}-${index}`} value={index}>
              {choice}
            </option>
          ))}
        </select>
      )}

      {effective.kind === 'string' && (
        <input
          type="text"
          disabled={disabled}
          value={effective.value}
          aria-label={param.label}
          onChange={(e) => onChange({ kind: 'string', value: e.currentTarget.value })}
          className="h-6 w-full rounded border border-input bg-background px-1.5 text-[11px]"
        />
      )}
    </div>
  )
})

/**
 * Auto-generated OpenFX 1.5 parameter inspector bound to Session effect parameters and
 * `PropertyId::Effect` keyframe lanes.
 */
export const OfxParamInspector = memo(function OfxParamInspector({
  instance,
  onChangeParam,
  onToggleKeyframe,
  onToggleEnabled,
  onReload,
}: OfxParamInspectorProps) {
  const { t } = useTranslation()
  const [collapsedGroups, setCollapsedGroups] = useState<ReadonlySet<string>>(() => new Set())

  const visibleParams = useMemo(
    () => instance.plugin.parameters.filter((p) => !p.secret),
    [instance.plugin.parameters],
  )
  const groups = useMemo(
    () => visibleParams.filter((p) => p.paramType === 'group'),
    [visibleParams],
  )
  const topLevelParams = useMemo(
    () =>
      visibleParams.filter(
        (p) => p.paramType !== 'group' && (!p.parentGroup || !groups.some((g) => g.name === p.parentGroup)),
      ),
    [groups, visibleParams],
  )

  const toggleGroup = (name: string) => {
    setCollapsedGroups((prev) => {
      const next = new Set(prev)
      if (next.has(name)) next.delete(name)
      else next.add(name)
      return next
    })
  }

  const isCrashed = instance.runtimeState?.state === 'crashed'

  return (
    <div
      data-ofx-param-inspector={instance.instanceId}
      className="flex flex-col gap-2 rounded-md border border-border/70 bg-background/80 p-2.5 text-xs"
    >
      <div className="flex items-center justify-between gap-2 border-b border-border/50 pb-1.5">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="truncate font-semibold text-foreground">{instance.plugin.name}</span>
            <span className="rounded bg-muted px-1 py-0.5 font-mono text-[9px] text-muted-foreground">
              {t('plugins.inspector.ofxBadge')}
            </span>
            {isCrashed && (
              <span className="rounded bg-amber-500/20 px-1 py-0.5 font-mono text-[9px] text-amber-300">
                {t('plugins.inspector.crashedBadge')}
              </span>
            )}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {isCrashed && onReload && (
            <button
              type="button"
              data-ofx-inspector-reload={instance.instanceId}
              onClick={onReload}
              className="inline-flex h-6 items-center gap-1 rounded bg-amber-500 px-2 text-[10px] font-semibold text-black hover:bg-amber-400"
            >
              <RotateCw className="h-3 w-3" />
              {t('plugins.crashBanner.reload')}
            </button>
          )}
          {onToggleEnabled && (
            <button
              type="button"
              role="switch"
              aria-checked={instance.enabled}
              onClick={() => onToggleEnabled(!instance.enabled)}
              className={cn(
                'rounded px-2 py-0.5 text-[10px] font-semibold',
                instance.enabled
                  ? 'bg-sky-600 text-white'
                  : 'bg-muted text-muted-foreground',
              )}
            >
              {instance.enabled
                ? t('plugins.inspector.enabled')
                : t('plugins.inspector.bypassed')}
            </button>
          )}
        </div>
      </div>

      {visibleParams.length === 0 ? (
        <p className="py-2 text-[11px] text-muted-foreground">
          {t('plugins.inspector.noParameters')}
        </p>
      ) : (
        <div className="flex flex-col gap-1.5">
          {groups.map((group) => {
            const children = visibleParams.filter(
              (p) => p.paramType !== 'group' && p.parentGroup === group.name,
            )
            const collapsed = collapsedGroups.has(group.name)
            return (
              <div
                key={group.name}
                data-ofx-param-group={group.name}
                className="flex flex-col gap-1 rounded border border-border/50 p-1.5"
              >
                <button
                  type="button"
                  onClick={() => toggleGroup(group.name)}
                  className="flex items-center gap-1 text-left text-[11px] font-semibold text-foreground"
                >
                  {collapsed ? (
                    <ChevronRight className="h-3 w-3" />
                  ) : (
                    <ChevronDown className="h-3 w-3" />
                  )}
                  <span>{group.label}</span>
                </button>
                {!collapsed &&
                  children.map((child) => (
                    <ParamRow
                      key={child.name}
                      pluginId={instance.plugin.id}
                      instanceId={instance.instanceId}
                      param={child}
                      value={instance.values[child.name] ?? null}
                      keyframed={Boolean(instance.keyframedParams?.has(child.name))}
                      onChange={(val) => onChangeParam(child.name, val)}
                      onToggleKeyframe={onToggleKeyframe}
                    />
                  ))}
              </div>
            )
          })}

          {topLevelParams.map((param) => (
            <ParamRow
              key={param.name}
              pluginId={instance.plugin.id}
              instanceId={instance.instanceId}
              param={param}
              value={instance.values[param.name] ?? null}
              keyframed={Boolean(instance.keyframedParams?.has(param.name))}
              onChange={(val) => onChangeParam(param.name, val)}
              onToggleKeyframe={onToggleKeyframe}
            />
          ))}
        </div>
      )}
    </div>
  )
})
