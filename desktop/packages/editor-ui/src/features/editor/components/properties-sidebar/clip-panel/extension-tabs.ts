import type { ClipInspectorTabExtension } from '@editor/host-bridge'
import { isExtensionClipInspectorTab } from '@/config/editor-workspaces'
import type { ClipInspectorTab } from '@/shared/state/editor'
import type { TimelineItem } from '@/types/timeline'

export type BuiltinInspectorIconTab =
  | 'transform'
  | 'content'
  | 'effects'
  | 'vfx3d'
  | 'motion'
  | 'audio'

export type ExtensionInspectorIconTab = `ext:${string}`
export type InspectorIconTab = BuiltinInspectorIconTab | ExtensionInspectorIconTab

export function toExtensionTabValue(id: string): ExtensionInspectorIconTab {
  return `ext:${id}`
}

export function isExtensionTab(tab: InspectorIconTab): tab is ExtensionInspectorIconTab {
  return isExtensionClipInspectorTab(tab)
}

export function extensionTabId(tab: InspectorIconTab): string | null {
  return isExtensionTab(tab) ? tab.slice(4) : null
}

export function tabTestIdSuffix(tab: InspectorIconTab): string {
  return extensionTabId(tab) ?? tab
}

export function mapStoreTabToIconTab(storeTab: ClipInspectorTab): InspectorIconTab {
  if (isExtensionClipInspectorTab(storeTab)) return storeTab
  switch (storeTab) {
    case 'video':
      return 'transform'
    case 'effects':
      return 'effects'
    case 'motion':
      return 'motion'
    case 'audio':
      return 'audio'
  }
}

export function mapIconTabToStoreTab(iconTab: InspectorIconTab): ClipInspectorTab {
  if (isExtensionTab(iconTab)) return iconTab
  switch (iconTab) {
    case 'transform':
    case 'content':
      return 'video'
    case 'effects':
    case 'vfx3d':
      return 'effects'
    case 'motion':
      return 'motion'
    case 'audio':
      return 'audio'
  }
}

export function visibleExtensionTabs(
  tabs: readonly ClipInspectorTabExtension[] | undefined,
  items: readonly TimelineItem[],
): ClipInspectorTabExtension[] {
  if (!tabs || tabs.length === 0) return []
  const seen = new Set<string>()
  const visible: ClipInspectorTabExtension[] = []
  for (const tab of tabs) {
    if (!tab.id || seen.has(tab.id)) continue
    seen.add(tab.id)
    if (tab.isShown(items)) visible.push(tab)
  }
  return visible
}

export function insertExtensionTabs(
  builtinTabs: readonly BuiltinInspectorIconTab[],
  extTabs: readonly ClipInspectorTabExtension[],
): InspectorIconTab[] {
  if (extTabs.length === 0) return [...builtinTabs]
  const extValues = extTabs.map((tab) => toExtensionTabValue(tab.id))
  const vfxIndex = builtinTabs.indexOf('vfx3d')
  if (vfxIndex !== -1) {
    return [
      ...builtinTabs.slice(0, vfxIndex + 1),
      ...extValues,
      ...builtinTabs.slice(vfxIndex + 1),
    ]
  }
  const effectsIndex = builtinTabs.indexOf('effects')
  if (effectsIndex !== -1) {
    return [
      ...builtinTabs.slice(0, effectsIndex + 1),
      ...extValues,
      ...builtinTabs.slice(effectsIndex + 1),
    ]
  }
  const audioIndex = builtinTabs.indexOf('audio')
  if (audioIndex !== -1) {
    return [
      ...builtinTabs.slice(0, audioIndex),
      ...extValues,
      ...builtinTabs.slice(audioIndex),
    ]
  }
  return [...builtinTabs, ...extValues]
}

export function resolveTimingTab(
  availableTabs: readonly InspectorIconTab[],
): InspectorIconTab | undefined {
  return availableTabs.find((tab) => tab !== 'content' && tab !== 'motion' && !isExtensionTab(tab))
}

export function resolveActiveClipTab(
  selectedIconTab: InspectorIconTab,
  availableTabs: readonly InspectorIconTab[],
): InspectorIconTab {
  const fallbackTab: InspectorIconTab = availableTabs[0] ?? 'transform'
  return availableTabs.includes(selectedIconTab) ? selectedIconTab : fallbackTab
}

export function shouldSyncStoreTab(
  clipInspectorTab: ClipInspectorTab,
  activeTab: InspectorIconTab,
  selectedIconTab: InspectorIconTab,
  availableTabs: readonly InspectorIconTab[],
): boolean {
  // Keep a remembered extension tab choice when selecting a clip that does not show that tab,
  // or when an unknown ext: id falls back visually to the first available tab.
  if (isExtensionClipInspectorTab(clipInspectorTab)) return false
  if (!availableTabs.includes(selectedIconTab) && isExtensionTab(selectedIconTab)) return false
  return clipInspectorTab !== mapIconTabToStoreTab(activeTab)
}
