import { afterEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import type { ColorBridge, ColorConfigDescription, HostBridge } from '@editor/host-bridge'
import type { ColorManagement } from '@/types/project'
import { DEFAULT_COLOR_MANAGEMENT } from '../color-management'
import { describeHdrCapabilities, useHdrCapabilities } from './use-hdr-capabilities'

// Server rendering reads a zustand store's initial state, so the open project comes from a fixed value.
const project: { current: { metadata: { colorManagement?: ColorManagement } } | null } = { current: null }
vi.mock('../deps/project-session', () => ({
  useProjectStore: (selector: (state: { currentProject: unknown }) => unknown) =>
    selector({ currentProject: project.current }),
}))

function Probe() {
  const { pq, hlg } = useHdrCapabilities()
  return <i data-pq={pq} data-hlg={hlg} />
}

function rendered(): { pq: boolean; hlg: boolean } {
  const html = renderToStaticMarkup(<Probe />)
  return { pq: html.includes('data-pq="true"'), hlg: html.includes('data-hlg="true"') }
}

// The capability cache lives for the session, so each case names its own config.
function openProject(config: string) {
  project.current = { metadata: { colorManagement: { ...DEFAULT_COLOR_MANAGEMENT, config } } }
}

function colorHost(describeConfig: ColorBridge['describeConfig']): ColorBridge {
  const color: ColorBridge = { builtinConfigs: async () => [], describeConfig }
  vi.stubGlobal('window', { editorHost: { color } as unknown as HostBridge })
  return color
}

function description(config: string, pq: boolean, hlg: boolean): ColorConfigDescription {
  return { config, workingSpaces: ['ACEScg'], displays: [], pq, hlg }
}

describe('useHdrCapabilities', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    project.current = null
  })

  it('reports no HDR without a colour host, even for a described config', async () => {
    const color = colorHost(async (config) => description(config, true, true))
    await describeHdrCapabilities(color, '/configs/no-host.ocio')
    vi.stubGlobal('window', { editorHost: {} as HostBridge })
    openProject('/configs/no-host.ocio')

    expect(rendered()).toEqual({ pq: false, hlg: false })
  })

  it('reports no HDR without a project or while the project is not colour managed', () => {
    const describeConfig = vi.fn(async (config: string) => description(config, true, true))
    colorHost(describeConfig)

    expect(rendered()).toEqual({ pq: false, hlg: false })
    project.current = { metadata: {} }
    expect(rendered()).toEqual({ pq: false, hlg: false })
  })

  it("reports the described config's PQ and HLG once its description arrives", async () => {
    const color = colorHost(async (config) => description(config, true, false))
    openProject('/configs/pq-only.ocio')
    expect(rendered()).toEqual({ pq: false, hlg: false })

    await expect(describeHdrCapabilities(color, '/configs/pq-only.ocio')).resolves.toEqual({
      pq: true,
      hlg: false,
    })
    expect(rendered()).toEqual({ pq: true, hlg: false })
  })

  it('asks the host once per config, and keeps another config from showing its answer', async () => {
    const describeConfig = vi.fn(async (config: string) => description(config, true, true))
    const color = colorHost(describeConfig)

    await Promise.all([
      describeHdrCapabilities(color, '/configs/cached.ocio'),
      describeHdrCapabilities(color, '/configs/cached.ocio'),
    ])
    await describeHdrCapabilities(color, '/configs/cached.ocio')
    expect(describeConfig).toHaveBeenCalledTimes(1)

    openProject('/configs/cached.ocio')
    expect(rendered()).toEqual({ pq: true, hlg: true })
    openProject('/configs/not-described-yet.ocio')
    expect(rendered()).toEqual({ pq: false, hlg: false })
  })

  it('reports no HDR when the describe fails, and asks again next time', async () => {
    const describeConfig = vi
      .fn<ColorBridge['describeConfig']>()
      .mockRejectedValueOnce(new Error('unreadable config'))
      .mockImplementation(async (config) => description(config, true, true))
    const color = colorHost(describeConfig)
    openProject('/configs/flaky.ocio')

    await expect(describeHdrCapabilities(color, '/configs/flaky.ocio')).resolves.toEqual({
      pq: false,
      hlg: false,
    })
    expect(rendered()).toEqual({ pq: false, hlg: false })

    await describeHdrCapabilities(color, '/configs/flaky.ocio')
    expect(describeConfig).toHaveBeenCalledTimes(2)
    expect(rendered()).toEqual({ pq: true, hlg: true })
  })
})
