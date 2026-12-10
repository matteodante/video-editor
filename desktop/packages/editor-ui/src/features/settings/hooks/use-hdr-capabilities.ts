import { useEffect, useSyncExternalStore } from 'react'
import type { ColorBridge } from '@editor/host-bridge'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useProjectStore } from '../deps/project-session'

/** What the open project's OpenColorIO config allows: HDR viewing and PQ export (`pq`), HLG export (`hlg`). */
export interface HdrCapabilities {
  readonly pq: boolean
  readonly hlg: boolean
}

const NO_HDR: HdrCapabilities = { pq: false, hlg: false }

interface DescribedConfig {
  readonly request: Promise<HdrCapabilities>
  /** `null` until the request resolves. */
  capabilities: HdrCapabilities | null
}

/** One describe per config for the session; a rejected one is dropped, so the next mount asks again. */
const described = new Map<string, DescribedConfig>()
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** `config`'s HDR capabilities, asked of the colour host once per config; false/false when it cannot describe it. */
export function describeHdrCapabilities(color: ColorBridge, config: string): Promise<HdrCapabilities> {
  const cached = described.get(config)
  if (cached) return cached.request
  const entry: DescribedConfig = {
    capabilities: null,
    request: color.describeConfig(config).then(
      ({ pq, hlg }) => {
        const capabilities = { pq, hlg }
        entry.capabilities = capabilities
        for (const listener of listeners) listener()
        return capabilities
      },
      () => {
        described.delete(config)
        return NO_HDR
      },
    ),
  }
  described.set(config, entry)
  return entry.request
}

/** The open project's HDR capabilities: false/false without a colour host, a project or colour management. */
export function useHdrCapabilities(): HdrCapabilities {
  const color = getHostBridge()?.color
  const config = useProjectStore(
    (state) => state.currentProject?.metadata.colorManagement?.config ?? null,
  )
  useEffect(() => {
    if (color && config !== null) void describeHdrCapabilities(color, config)
  }, [color, config])
  const read = () =>
    color && config !== null ? (described.get(config)?.capabilities ?? NO_HDR) : NO_HDR
  return useSyncExternalStore(subscribe, read, read)
}
