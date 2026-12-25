import type { ReactNode } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import type { ColorConfigDescription, HostBridge } from '@editor/host-bridge'
import type { ColorManagement } from '@/types/project'
import { CUSTOM_CONFIG_VALUE, DEFAULT_COLOR_MANAGEMENT } from '../color-management'
import {
  ColorManagementFields,
  ColorManagementPanel,
  type ColorManagementFieldsProps,
  type ConfigDescriptionState,
} from './color-management-panel'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

interface SelectProps {
  value: string
  disabled?: boolean
  onValueChange: (value: string) => void
  children?: ReactNode
}

// Each render records its selects (config, working space, display, view, HDR view) and its switch,
// and draws every option, so the markup shows what an open select would offer.
const selects: SelectProps[] = []
const switches: Array<{ checked: boolean; disabled?: boolean; onCheckedChange: (on: boolean) => void }> = []
vi.mock('@/components/ui/select', () => ({
  Select: (props: SelectProps) => {
    selects.push(props)
    return <div>{props.children}</div>
  },
  SelectTrigger: ({ children, ...rest }: { children?: ReactNode }) => <div {...rest}>{children}</div>,
  SelectValue: () => null,
  SelectContent: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  SelectItem: ({ value, children }: { value: string; children?: ReactNode }) => (
    <div data-item={value}>{children}</div>
  ),
}))
vi.mock('@/components/ui/switch', () => ({
  Switch: (props: (typeof switches)[number] & { 'data-testid'?: string }) => {
    switches.push(props)
    return <button data-testid={props['data-testid']} aria-checked={props.checked} />
  },
}))

// Server rendering reads a zustand store's initial state, so the open project and the session
// come from fixed values instead of the live stores.
const dispatchCommand = vi.fn<(command: unknown, meta?: unknown) => Promise<null>>(async () => null)
const project: {
  current: { metadata: { colorManagement?: ColorManagement; workingFormat?: 'float16' | 'float32' } } | null
} = { current: null }
vi.mock('../deps/project-session', () => ({
  useProjectStore: (selector: (state: { currentProject: unknown }) => unknown) =>
    selector({ currentProject: project.current }),
  useSessionStore: { getState: () => ({ dispatchCommand }) },
}))

const STUDIO = DEFAULT_COLOR_MANAGEMENT.config
const CG = 'ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5'
const PQ_VIEWS = ['ACES 2.0 - HDR 500 nits (P3 D65)', 'ACES 2.0 - HDR 1000 nits (P3 D65)']

const studio: ColorConfigDescription = {
  config: STUDIO,
  workingSpaces: ['ACES2065-1', 'ACEScg', 'ACEScct'],
  displays: [
    { name: 'sRGB - Display', views: ['ACES 2.0 - SDR 100 nits (Rec.709)', 'Un-tone-mapped'] },
    { name: 'Display P3 - Display', views: ['ACES 2.0 - SDR 100 nits (P3 D65)', 'Un-tone-mapped'] },
    { name: 'Rec.2100-PQ - Display', views: PQ_VIEWS },
  ],
  pq: true,
  hlg: true,
}

const sdrOnly: ColorConfigDescription = {
  config: '/Volumes/SSD/looks/sdr-only.ocio',
  workingSpaces: ['scene_linear'],
  displays: [{ name: 'sRGB', views: ['Film', 'Raw'] }],
  pq: false,
  hlg: false,
}

const ready = (description: ColorConfigDescription): ConfigDescriptionState => ({
  state: 'ready',
  description,
})

function renderFields(overrides: Partial<ColorManagementFieldsProps> = {}) {
  selects.length = 0
  switches.length = 0
  const props: ColorManagementFieldsProps = {
    settings: DEFAULT_COLOR_MANAGEMENT,
    workingFormat: 'float16',
    builtins: [STUDIO, CG],
    described: ready(studio),
    pending: false,
    error: null,
    onApply: vi.fn(),
    onWorkingFormat: vi.fn(),
    onConfig: vi.fn(),
    onPickConfigFile: vi.fn(),
    ...overrides,
  }
  return { html: renderToStaticMarkup(<ColorManagementFields {...props} />), props }
}

describe('ColorManagementFields', () => {
  it('shows the switch and unlocked working precision while not colour managed, and turns it on with the default config', () => {
    const { html, props } = renderFields({ settings: null, described: null })

    expect(html).toContain('data-testid="color-management-switch"')
    expect(html).toContain('data-testid="color-management-working-format-select"')
    expect(html).toContain('data-testid="color-management-working-format-fallback"')
    expect(html).not.toContain('data-testid="color-management-working-format-locked"')
    expect(html).toContain('colorManagement.description')
    expect(html).toContain('colorManagement.hdrHint')
    expect(selects).toHaveLength(1)
    expect(selects[0]!.value).toBe('float16')
    expect(selects[0]!.disabled).toBe(false)
    selects[0]!.onValueChange('float32')
    expect(props.onWorkingFormat).toHaveBeenCalledWith('float32')
    expect(switches[0]!.checked).toBe(false)

    switches[0]!.onCheckedChange(true)
    expect(props.onConfig).toHaveBeenCalledWith(STUDIO)
  })

  it('turns colour management off with null', () => {
    const { props } = renderFields()
    expect(switches[0]!.checked).toBe(true)
    switches[0]!.onCheckedChange(false)
    expect(props.onApply).toHaveBeenCalledWith(null)
  })

  it('fills working precision (locked at 32-bit), config, working space, display, view and HDR view from the description', () => {
    const { html } = renderFields()

    expect(selects.map((select) => select.value)).toEqual([
      'float32',
      STUDIO,
      'ACEScg',
      'sRGB - Display',
      'ACES 2.0 - SDR 100 nits (Rec.709)',
      'ACES 2.0 - HDR 1000 nits (P3 D65)',
    ])
    expect(selects[0]!.disabled).toBe(true)
    expect(html).toContain('data-testid="color-management-working-format-locked"')
    for (const testId of [
      'color-management-working-format-select',
      'color-management-config-select',
      'color-management-working-space-select',
      'color-management-display-select',
      'color-management-view-select',
      'color-management-hdr-view-select',
    ]) {
      expect(html).toContain(`data-testid="${testId}"`)
    }
    expect(html).toContain('colorManagement.config.studio')
    expect(html).toContain(`data-item="${CUSTOM_CONFIG_VALUE}"`)
    expect(html).toContain('data-item="Rec.2100-PQ - Display"')
    expect(html).toContain(`data-item="${PQ_VIEWS[0]}"`)
    expect(html).not.toContain('color-management-config-path')
    expect(html).not.toContain('color-management-no-hdr')
  })

  it('applies a display change with all five fields, keeping the view the new display has', () => {
    const { props } = renderFields({ settings: { ...DEFAULT_COLOR_MANAGEMENT, view: 'Un-tone-mapped' } })
    selects[3]!.onValueChange('Display P3 - Display')
    expect(props.onApply).toHaveBeenCalledWith({
      ...DEFAULT_COLOR_MANAGEMENT,
      display: 'Display P3 - Display',
      view: 'Un-tone-mapped',
    })
  })

  it('applies a display change that takes the new display first view when the old one is missing', () => {
    const { props } = renderFields()
    selects[3]!.onValueChange('Display P3 - Display')
    expect(props.onApply).toHaveBeenCalledWith({
      ...DEFAULT_COLOR_MANAGEMENT,
      display: 'Display P3 - Display',
      view: 'ACES 2.0 - SDR 100 nits (P3 D65)',
    })
  })

  it('applies working space, view and HDR view changes as whole settings', () => {
    const { props } = renderFields()
    selects[2]!.onValueChange('ACEScct')
    selects[4]!.onValueChange('Un-tone-mapped')
    selects[5]!.onValueChange(PQ_VIEWS[0]!)
    expect(vi.mocked(props.onApply).mock.calls).toEqual([
      [{ ...DEFAULT_COLOR_MANAGEMENT, workingSpace: 'ACEScct' }],
      [{ ...DEFAULT_COLOR_MANAGEMENT, view: 'Un-tone-mapped' }],
      [{ ...DEFAULT_COLOR_MANAGEMENT, hdrView: PQ_VIEWS[0] }],
    ])
  })

  it('moves to another built-in through onConfig and opens the file picker for the custom item', () => {
    const { props } = renderFields()
    selects[1]!.onValueChange(CG)
    selects[1]!.onValueChange(CUSTOM_CONFIG_VALUE)
    expect(props.onConfig).toHaveBeenCalledTimes(1)
    expect(props.onConfig).toHaveBeenCalledWith(CG)
    expect(props.onPickConfigFile).toHaveBeenCalledTimes(1)
  })

  it('hides the custom item where the host cannot pick a file', () => {
    const { html } = renderFields({ onPickConfigFile: undefined })
    expect(html).not.toContain(`data-item="${CUSTOM_CONFIG_VALUE}"`)
  })

  it('lists a config file as its own item, shows its path, and says it offers no HDR', () => {
    const settings: ColorManagement = {
      config: sdrOnly.config,
      workingSpace: 'scene_linear',
      display: 'sRGB',
      view: 'Film',
      hdrView: 'Film',
    }
    const { html, props } = renderFields({ settings, described: ready(sdrOnly) })

    expect(html).toContain(`data-item="${sdrOnly.config}"`)
    expect(html).toContain('data-testid="color-management-config-path"')
    expect(html).toContain('data-testid="color-management-no-hdr"')
    expect(selects).toHaveLength(5)

    selects[4]!.onValueChange('Raw')
    expect(props.onApply).toHaveBeenCalledWith({ ...settings, view: 'Raw', hdrView: 'Raw' })
  })

  it('shows loading and read errors in place of the fields', () => {
    const loading = renderFields({ described: { state: 'loading' } })
    expect(loading.html).toContain('data-testid="color-management-loading"')
    expect(selects).toHaveLength(2)

    const failed = renderFields({ described: { state: 'error', message: 'no such file' } })
    expect(failed.html).toContain('data-testid="color-management-config-error"')
    expect(failed.html).toContain('colorManagement.errors.describe')
    expect(selects).toHaveLength(2)
  })

  it('shows an apply error and disables every control while a change is pending', () => {
    const { html } = renderFields({ pending: true, error: 'view not on display' })
    expect(html).toContain('data-testid="color-management-error"')
    expect(html).toContain('view not on display')
    expect(switches[0]!.disabled).toBe(true)
    expect(selects.every((select) => select.disabled)).toBe(true)
  })
})

describe('ColorManagementPanel', () => {
  const describeConfig = vi.fn(async (config: string) => (config === STUDIO ? studio : sdrOnly))
  const host = {
    color: { builtinConfigs: vi.fn(async () => [STUDIO, CG]), describeConfig },
    files: { pickOpenFile: vi.fn(async () => sdrOnly.config) },
  } as unknown as HostBridge

  beforeEach(() => {
    dispatchCommand.mockClear()
    describeConfig.mockClear()
    vi.stubGlobal('window', { editorHost: host })
    project.current = { metadata: {} }
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  function renderPanel(): string {
    selects.length = 0
    switches.length = 0
    return renderToStaticMarkup(<ColorManagementPanel />)
  }

  it('renders nothing without a colour host or without an open project', () => {
    vi.stubGlobal('window', { editorHost: { ...host, color: undefined } })
    expect(renderPanel()).toBe('')
    vi.stubGlobal('window', { editorHost: host })
    project.current = null
    expect(renderPanel()).toBe('')
  })

  it('turns colour management on with the default settings resolved against the described config', async () => {
    renderPanel()
    switches[0]!.onCheckedChange(true)
    await vi.waitFor(() => expect(dispatchCommand).toHaveBeenCalledTimes(1))
    expect(describeConfig).toHaveBeenCalledWith(STUDIO)
    expect(dispatchCommand).toHaveBeenCalledWith(
      { op: 'setProjectMetadata', color_management: DEFAULT_COLOR_MANAGEMENT },
      { type: 'UPDATE_PROJECT_METADATA', payload: { fields: ['colorManagement'] } },
    )
  })

  it('turns colour management off with color_management null', async () => {
    project.current = { metadata: { colorManagement: DEFAULT_COLOR_MANAGEMENT } }
    renderPanel()
    switches[0]!.onCheckedChange(false)
    await vi.waitFor(() => expect(dispatchCommand).toHaveBeenCalledTimes(1))
    expect(dispatchCommand.mock.calls[0]![0]).toEqual({
      op: 'setProjectMetadata',
      color_management: null,
    })
  })

  it('moves to a picked config file with settings resolved against that file', async () => {
    project.current = { metadata: { colorManagement: DEFAULT_COLOR_MANAGEMENT } }
    renderPanel()
    selects[1]!.onValueChange(CUSTOM_CONFIG_VALUE)
    await vi.waitFor(() => expect(dispatchCommand).toHaveBeenCalledTimes(1))
    expect(host.files!.pickOpenFile).toHaveBeenCalledWith({
      filters: [{ name: 'colorManagement.config.fileFilter', extensions: ['ocio'] }],
    })
    expect(dispatchCommand.mock.calls[0]![0]).toEqual({
      op: 'setProjectMetadata',
      color_management: {
        config: sdrOnly.config,
        workingSpace: 'scene_linear',
        display: 'sRGB',
        view: 'Film',
        hdrView: 'Film',
      },
    })
  })

  it('dispatches setProjectMetadata working_format when changing precision', async () => {
    project.current = { metadata: { workingFormat: 'float32' } }
    renderPanel()
    selects[0]!.onValueChange('float16')
    await vi.waitFor(() => expect(dispatchCommand).toHaveBeenCalledTimes(1))
    expect(dispatchCommand).toHaveBeenCalledWith(
      { op: 'setProjectMetadata', working_format: 'float16' },
      { type: 'UPDATE_PROJECT_METADATA', payload: { fields: ['workingFormat'] } },
    )
  })

  it('sends nothing when the config cannot be read', async () => {
    describeConfig.mockRejectedValueOnce(new Error('unreadable'))
    renderPanel()
    switches[0]!.onCheckedChange(true)
    await vi.waitFor(() => expect(describeConfig).toHaveBeenCalledTimes(1))
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(dispatchCommand).not.toHaveBeenCalled()
  })
})
