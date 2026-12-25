import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import { Loader2 } from 'lucide-react'
import type { ColorBridge, ColorConfigDescription, NativeFilesBridge } from '@editor/host-bridge'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { getHostBridge } from '@/studio/desktop/bridge'
import type { ColorManagement, WorkingFormat } from '@/types/project'
import { useProjectStore, useSessionStore } from '../deps/project-session'
import {
  CUSTOM_CONFIG_VALUE,
  DEFAULT_COLOR_MANAGEMENT,
  configChoices,
  configLabel,
  hdrViewOptions,
  isBuiltinConfig,
  resolveColorManagement,
  viewsOf,
} from '../color-management'

export type ConfigDescriptionState =
  | { readonly state: 'loading' }
  | { readonly state: 'ready'; readonly description: ColorConfigDescription }
  | { readonly state: 'error'; readonly message: string }

const LOADING: ConfigDescriptionState = { state: 'loading' }

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function configText(t: TFunction, config: string): string {
  const label = configLabel(config)
  return 'key' in label ? t(label.key, { aces: label.aces, ocio: label.ocio }) : label.text
}

async function applyColorManagement(next: ColorManagement | null): Promise<void> {
  await useSessionStore.getState().dispatchCommand(
    { op: 'setProjectMetadata', color_management: next },
    { type: 'UPDATE_PROJECT_METADATA', payload: { fields: ['colorManagement'] } },
  )
}

async function applyWorkingFormat(next: WorkingFormat): Promise<void> {
  await useSessionStore.getState().dispatchCommand(
    { op: 'setProjectMetadata', working_format: next },
    { type: 'UPDATE_PROJECT_METADATA', payload: { fields: ['workingFormat'] } },
  )
}

/** Whether this host can colour manage a project; the settings dialog lists the section only then. */
export function hasColorManagementHost(): boolean {
  return Boolean(getHostBridge()?.color)
}

/** The open project's colour management, applied through the session; absent without a colour host or a project. */
export function ColorManagementPanel() {
  const host = getHostBridge()
  const hasProject = useProjectStore((state) => state.currentProject !== null)
  if (!host?.color || !hasProject) return null
  return <ColorManagementSection color={host.color} files={host.files} />
}

function ColorManagementSection({
  color,
  files,
}: {
  color: ColorBridge
  files: NativeFilesBridge | undefined
}) {
  const { t } = useTranslation()
  const settings = useProjectStore((state) => state.currentProject?.metadata.colorManagement ?? null)
  const workingFormat = useProjectStore(
    (state) => state.currentProject?.metadata.workingFormat ?? 'float16',
  )
  const [builtins, setBuiltins] = useState<readonly string[]>([])
  const [descriptions, setDescriptions] = useState<Readonly<Record<string, ConfigDescriptionState>>>({})
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const requests = useRef(new Map<string, Promise<ColorConfigDescription>>())
  const config = settings?.config

  const remember = useCallback((target: string, entry: ConfigDescriptionState) => {
    setDescriptions((previous) => ({ ...previous, [target]: entry }))
  }, [])

  const describe = useCallback(
    (target: string): Promise<ColorConfigDescription> => {
      const cached = requests.current.get(target)
      if (cached) return cached
      const request = color.describeConfig(target)
      requests.current.set(target, request)
      request.then(
        (description) => remember(target, { state: 'ready', description }),
        () => requests.current.delete(target),
      )
      return request
    },
    [color, remember],
  )

  useEffect(() => {
    color.builtinConfigs().then(setBuiltins, (err: unknown) =>
      setError(t('colorManagement.errors.builtins', { message: errorText(err) })),
    )
  }, [color, t])

  useEffect(() => {
    if (config === undefined) return
    describe(config).catch((err: unknown) =>
      remember(config, { state: 'error', message: errorText(err) }),
    )
  }, [config, describe, remember])

  const run = useCallback(
    async (task: () => Promise<void>) => {
      setPending(true)
      setError(null)
      try {
        await task()
      } catch (err) {
        setError(t('colorManagement.errors.apply', { message: errorText(err) }))
      } finally {
        setPending(false)
      }
    },
    [t],
  )

  const switchConfig = useCallback(
    async (target: string) => {
      const description = await describe(target)
      const next = resolveColorManagement(
        { ...(settings ?? DEFAULT_COLOR_MANAGEMENT), config: target },
        description,
      )
      if (!next) throw new Error(t('colorManagement.errors.unusable'))
      await applyColorManagement(next)
    },
    [describe, settings, t],
  )

  return (
    <ColorManagementFields
      settings={settings}
      workingFormat={workingFormat}
      builtins={builtins}
      described={settings ? (descriptions[settings.config] ?? LOADING) : null}
      pending={pending}
      error={error}
      onApply={(next) => void run(() => applyColorManagement(next))}
      onWorkingFormat={(next) => void run(() => applyWorkingFormat(next))}
      onConfig={(target) => void run(() => switchConfig(target))}
      onPickConfigFile={
        files
          ? () =>
              void run(async () => {
                const path = await files.pickOpenFile({
                  filters: [{ name: t('colorManagement.config.fileFilter'), extensions: ['ocio'] }],
                })
                if (path) await switchConfig(path)
              })
          : undefined
      }
    />
  )
}

export interface ColorManagementFieldsProps {
  readonly settings: ColorManagement | null
  readonly workingFormat?: WorkingFormat
  readonly builtins: readonly string[]
  /** The description of `settings.config`; `null` while colour management is off. */
  readonly described: ConfigDescriptionState | null
  readonly pending: boolean
  readonly error: string | null
  /** Settings the engine accepts, or `null` to turn colour management off. */
  readonly onApply: (next: ColorManagement | null) => void
  /** Switches the project's GPU working precision (`float16` or `float32`). */
  readonly onWorkingFormat?: (next: WorkingFormat) => void
  /** Moves the project to another config (turning colour management on from off). */
  readonly onConfig: (config: string) => void
  /** Absent where the host cannot pick a file, which hides the custom config item. */
  readonly onPickConfigFile?: () => void
}

type ResolvedField = Exclude<keyof ColorManagement, 'config'>

export function ColorManagementFields({
  settings,
  workingFormat = 'float16',
  builtins,
  described,
  pending,
  error,
  onApply,
  onWorkingFormat,
  onConfig,
  onPickConfigFile,
}: ColorManagementFieldsProps) {
  const { t } = useTranslation()
  const description = described?.state === 'ready' ? described.description : null
  const hdrViews = description ? hdrViewOptions(description) : null
  const effectiveWorkingFormat: WorkingFormat = settings !== null ? 'float32' : workingFormat
  const workingFormatLocked = settings !== null

  const change = (field: ResolvedField, value: string) => {
    if (!settings || !description) return
    const next = resolveColorManagement({ ...settings, [field]: value }, description)
    if (next) onApply(next)
  }

  return (
    <div className="space-y-3" data-testid="color-management-panel">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-0.5">
          <Label htmlFor="color-management-switch" className="text-sm">
            {t('colorManagement.title')}
          </Label>
          <p className="text-xs text-muted-foreground">{t('colorManagement.description')}</p>
          <p className="text-xs text-muted-foreground">{t('colorManagement.hdrHint')}</p>
        </div>
        <Switch
          id="color-management-switch"
          data-testid="color-management-switch"
          checked={settings !== null}
          disabled={pending}
          onCheckedChange={(on) => (on ? onConfig(DEFAULT_COLOR_MANAGEMENT.config) : onApply(null))}
        />
      </div>

      <div className="space-y-1">
        <SettingSelect
          label={t('colorManagement.workingFormat.label')}
          testId="color-management-working-format-select"
          value={effectiveWorkingFormat}
          disabled={pending || workingFormatLocked}
          options={[
            { value: 'float16', label: t('colorManagement.workingFormat.float16') },
            { value: 'float32', label: t('colorManagement.workingFormat.float32') },
          ]}
          onValueChange={(value) => {
            if (value === 'float16' || value === 'float32') onWorkingFormat?.(value)
          }}
        />
        {workingFormatLocked ? (
          <p
            className="text-xs text-muted-foreground"
            data-testid="color-management-working-format-locked"
          >
            {t('colorManagement.workingFormat.lockedByColorManagement')}
          </p>
        ) : null}
        <p
          className="text-xs text-muted-foreground"
          data-testid="color-management-working-format-fallback"
        >
          {t('colorManagement.workingFormat.gpuFallback')}
        </p>
      </div>

      {settings && (
        <>
          <SettingSelect
            label={t('colorManagement.config.label')}
            testId="color-management-config-select"
            value={settings.config}
            disabled={pending}
            options={[
              ...configChoices(builtins, settings.config).map((choice) => ({
                value: choice,
                label: configText(t, choice),
              })),
              ...(onPickConfigFile
                ? [{ value: CUSTOM_CONFIG_VALUE, label: t('colorManagement.config.custom') }]
                : []),
            ]}
            onValueChange={(value) =>
              value === CUSTOM_CONFIG_VALUE ? onPickConfigFile?.() : onConfig(value)
            }
          />
          {!isBuiltinConfig(settings.config) && (
            <p
              className="break-all text-xs text-muted-foreground"
              data-testid="color-management-config-path"
            >
              {t('colorManagement.config.file', { path: settings.config })}
            </p>
          )}

          {described?.state === 'loading' && (
            <p
              className="flex items-center gap-1.5 text-xs text-muted-foreground"
              data-testid="color-management-loading"
            >
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
              {t('colorManagement.loading')}
            </p>
          )}
          {described?.state === 'error' && (
            <p role="alert" className="text-xs text-amber-400" data-testid="color-management-config-error">
              {t('colorManagement.errors.describe', { message: described.message })}
            </p>
          )}
          {description && (
            <>
              <SettingSelect
                label={t('colorManagement.workingSpace')}
                testId="color-management-working-space-select"
                value={settings.workingSpace}
                disabled={pending}
                options={description.workingSpaces.map((name) => ({ value: name, label: name }))}
                onValueChange={(value) => change('workingSpace', value)}
              />
              <SettingSelect
                label={t('colorManagement.display')}
                testId="color-management-display-select"
                value={settings.display}
                disabled={pending}
                options={description.displays
                  .filter((display) => display.views.length > 0)
                  .map((display) => ({ value: display.name, label: display.name }))}
                onValueChange={(value) => change('display', value)}
              />
              <SettingSelect
                label={t('colorManagement.view')}
                testId="color-management-view-select"
                value={settings.view}
                disabled={pending}
                options={viewsOf(description, settings.display).map((name) => ({
                  value: name,
                  label: name,
                }))}
                onValueChange={(value) => change('view', value)}
              />
              {hdrViews ? (
                <SettingSelect
                  label={t('colorManagement.hdrView')}
                  testId="color-management-hdr-view-select"
                  value={settings.hdrView}
                  disabled={pending}
                  options={hdrViews.map((name) => ({ value: name, label: name }))}
                  onValueChange={(value) => change('hdrView', value)}
                />
              ) : (
                <p className="text-xs text-muted-foreground" data-testid="color-management-no-hdr">
                  {t('colorManagement.noHdr')}
                </p>
              )}
            </>
          )}
        </>
      )}

      {error && (
        <p role="alert" className="text-xs text-amber-400" data-testid="color-management-error">
          {error}
        </p>
      )}
    </div>
  )
}

function SettingSelect({
  label,
  testId,
  value,
  options,
  disabled,
  onValueChange,
}: {
  label: string
  testId: string
  value: string
  options: readonly { value: string; label: string }[]
  disabled: boolean
  onValueChange: (value: string) => void
}) {
  return (
    <div className="flex items-center justify-between gap-4">
      <Label className="shrink-0 text-sm text-muted-foreground">{label}</Label>
      <Select value={value} onValueChange={onValueChange} disabled={disabled}>
        <SelectTrigger className="h-8 w-64 min-w-0 text-xs" data-testid={testId} aria-label={label}>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map((option) => (
            <SelectItem
              key={option.value}
              value={option.value}
              data-value={option.value}
              className="text-xs"
            >
              {option.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  )
}
