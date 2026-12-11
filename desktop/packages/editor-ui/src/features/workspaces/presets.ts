import type {
  DockLayout,
  DockPanelId,
  DockZoneId,
  DockZoneSizes,
  SavedWorkspace,
  WorkspacePresetId,
} from './types'

export const WORKSPACE_PRESET_IDS: readonly WorkspacePresetId[] = ['edit', 'color', 'motion', 'audio']
export const DOCK_ZONE_IDS: readonly DockZoneId[] = ['left', 'center', 'right', 'bottom']
export const DOCK_PANEL_IDS: readonly DockPanelId[] = [
  'media',
  'preview',
  'properties',
  'timeline',
  'scopes',
  'audio-mixer',
]

const MIN_SIDEBAR_WIDTH = 220
const MAX_SIDEBAR_WIDTH = 560
const MIN_BOTTOM_PERCENT = 15
const MAX_BOTTOM_PERCENT = 65

export const BUILTIN_WORKSPACE_PRESETS: Record<WorkspacePresetId, DockLayout> = {
  edit: {
    zones: {
      left: ['media'],
      center: ['preview'],
      right: ['properties'],
      bottom: ['timeline'],
    },
    hiddenPanels: ['scopes', 'audio-mixer'],
    sizes: {
      leftWidth: 300,
      rightWidth: 320,
      bottomPercent: 36,
    },
  },
  color: {
    zones: {
      left: [],
      center: ['preview', 'scopes'],
      right: ['properties'],
      bottom: ['timeline'],
    },
    hiddenPanels: ['media', 'audio-mixer'],
    sizes: {
      leftWidth: 260,
      rightWidth: 340,
      bottomPercent: 22,
    },
  },
  motion: {
    zones: {
      left: ['media'],
      center: ['preview'],
      right: ['properties'],
      bottom: ['timeline'],
    },
    hiddenPanels: ['scopes', 'audio-mixer'],
    sizes: {
      leftWidth: 280,
      rightWidth: 340,
      bottomPercent: 40,
    },
  },
  audio: {
    zones: {
      left: ['media'],
      center: ['preview'],
      right: ['audio-mixer', 'properties'],
      bottom: ['timeline'],
    },
    hiddenPanels: ['scopes'],
    sizes: {
      leftWidth: 260,
      rightWidth: 380,
      bottomPercent: 42,
    },
  },
}

export function isWorkspacePresetId(value: unknown): value is WorkspacePresetId {
  return typeof value === 'string' && (WORKSPACE_PRESET_IDS as readonly string[]).includes(value)
}

export function isDockZoneId(value: unknown): value is DockZoneId {
  return typeof value === 'string' && (DOCK_ZONE_IDS as readonly string[]).includes(value)
}

export function isDockPanelId(value: unknown): value is DockPanelId {
  return typeof value === 'string' && (DOCK_PANEL_IDS as readonly string[]).includes(value)
}

export function cloneDockLayout(layout: DockLayout): DockLayout {
  return {
    zones: {
      left: [...layout.zones.left],
      center: [...layout.zones.center],
      right: [...layout.zones.right],
      bottom: [...layout.zones.bottom],
    },
    hiddenPanels: [...layout.hiddenPanels],
    sizes: { ...layout.sizes },
  }
}

function clampNumber(value: unknown, min: number, max: number, fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback
  return Math.min(max, Math.max(min, Math.round(value)))
}

export function normalizeDockLayout(raw: unknown, fallbackPreset: WorkspacePresetId): DockLayout {
  const fallback = BUILTIN_WORKSPACE_PRESETS[fallbackPreset]
  if (!raw || typeof raw !== 'object') {
    return cloneDockLayout(fallback)
  }
  const candidate = raw as {
    zones?: Partial<Record<DockZoneId, unknown>>
    hiddenPanels?: unknown
    sizes?: Partial<Record<keyof DockZoneSizes, unknown>>
  }

  const seen = new Set<DockPanelId>()
  const zones: Record<DockZoneId, DockPanelId[]> = {
    left: [],
    center: [],
    right: [],
    bottom: [],
  }

  for (const zoneId of DOCK_ZONE_IDS) {
    const rawList = candidate.zones?.[zoneId]
    const sourceList = Array.isArray(rawList) ? rawList : fallback.zones[zoneId]
    for (const item of sourceList) {
      if (isDockPanelId(item) && !seen.has(item)) {
        seen.add(item)
        zones[zoneId].push(item)
      }
    }
  }

  const hiddenPanels: DockPanelId[] = []
  if (Array.isArray(candidate.hiddenPanels)) {
    for (const item of candidate.hiddenPanels) {
      if (isDockPanelId(item) && item !== 'preview' && !seen.has(item)) {
        seen.add(item)
        hiddenPanels.push(item)
      }
    }
  }

  // Ensure preview is always docked somewhere (defaults to center).
  if (!seen.has('preview')) {
    zones.center.unshift('preview')
    seen.add('preview')
  }

  // Any remaining panels default to hidden so the layout accounts for every known panel.
  for (const panelId of DOCK_PANEL_IDS) {
    if (!seen.has(panelId)) {
      hiddenPanels.push(panelId)
    }
  }

  return {
    zones,
    hiddenPanels,
    sizes: {
      leftWidth: clampNumber(
        candidate.sizes?.leftWidth,
        MIN_SIDEBAR_WIDTH,
        MAX_SIDEBAR_WIDTH,
        fallback.sizes.leftWidth,
      ),
      rightWidth: clampNumber(
        candidate.sizes?.rightWidth,
        MIN_SIDEBAR_WIDTH,
        MAX_SIDEBAR_WIDTH,
        fallback.sizes.rightWidth,
      ),
      bottomPercent: clampNumber(
        candidate.sizes?.bottomPercent,
        MIN_BOTTOM_PERCENT,
        MAX_BOTTOM_PERCENT,
        fallback.sizes.bottomPercent,
      ),
    },
  }
}

export function findPanelZone(layout: DockLayout, panelId: DockPanelId): DockZoneId | null {
  for (const zoneId of DOCK_ZONE_IDS) {
    if (layout.zones[zoneId].includes(panelId)) {
      return zoneId
    }
  }
  return null
}

/**
 * Reassigns `panelId` to `targetZone` (optionally at `targetIndex`), removing it from any
 * previous zone and un-hiding it if it was hidden.
 */
export function movePanelToZone(
  layout: DockLayout,
  panelId: DockPanelId,
  targetZone: DockZoneId,
  targetIndex?: number,
): DockLayout {
  const nextZones: Record<DockZoneId, DockPanelId[]> = {
    left: layout.zones.left.filter((id) => id !== panelId),
    center: layout.zones.center.filter((id) => id !== panelId),
    right: layout.zones.right.filter((id) => id !== panelId),
    bottom: layout.zones.bottom.filter((id) => id !== panelId),
  }
  const dest = nextZones[targetZone]
  const clampedIndex =
    typeof targetIndex === 'number' && Number.isFinite(targetIndex)
      ? Math.max(0, Math.min(dest.length, Math.round(targetIndex)))
      : dest.length
  dest.splice(clampedIndex, 0, panelId)

  return {
    zones: nextZones,
    hiddenPanels: layout.hiddenPanels.filter((id) => id !== panelId),
    sizes: { ...layout.sizes },
  }
}

const DEFAULT_PANEL_ZONE: Record<DockPanelId, DockZoneId> = {
  media: 'left',
  preview: 'center',
  properties: 'right',
  timeline: 'bottom',
  scopes: 'center',
  'audio-mixer': 'right',
}

export function togglePanelVisibility(
  layout: DockLayout,
  panelId: DockPanelId,
  preferredZone?: DockZoneId,
): DockLayout {
  if (panelId === 'preview') {
    return layout
  }
  const isHidden = layout.hiddenPanels.includes(panelId)
  if (isHidden) {
    return movePanelToZone(layout, panelId, preferredZone ?? DEFAULT_PANEL_ZONE[panelId])
  }
  return {
    zones: {
      left: layout.zones.left.filter((id) => id !== panelId),
      center: layout.zones.center.filter((id) => id !== panelId),
      right: layout.zones.right.filter((id) => id !== panelId),
      bottom: layout.zones.bottom.filter((id) => id !== panelId),
    },
    hiddenPanels: [...layout.hiddenPanels, panelId],
    sizes: { ...layout.sizes },
  }
}

export function updateDockSizes(
  layout: DockLayout,
  partial: Partial<DockZoneSizes>,
): DockLayout {
  return {
    ...layout,
    sizes: {
      leftWidth:
        partial.leftWidth !== undefined
          ? clampNumber(partial.leftWidth, MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, layout.sizes.leftWidth)
          : layout.sizes.leftWidth,
      rightWidth:
        partial.rightWidth !== undefined
          ? clampNumber(partial.rightWidth, MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, layout.sizes.rightWidth)
          : layout.sizes.rightWidth,
      bottomPercent:
        partial.bottomPercent !== undefined
          ? clampNumber(
              partial.bottomPercent,
              MIN_BOTTOM_PERCENT,
              MAX_BOTTOM_PERCENT,
              layout.sizes.bottomPercent,
            )
          : layout.sizes.bottomPercent,
    },
  }
}

export function createUniqueCustomWorkspaceName(
  rawName: string,
  existing: readonly SavedWorkspace[],
): string {
  const base = rawName.trim().slice(0, 48) || 'Custom Workspace'
  const lowerSet = new Set(existing.map((w) => w.name.toLowerCase()))
  if (!lowerSet.has(base.toLowerCase())) return base
  let index = 2
  while (lowerSet.has(`${base} ${index}`.toLowerCase())) {
    index += 1
  }
  return `${base} ${index}`
}
