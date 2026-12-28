import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTree } from '@/i18n/test-locale-trees'
import { useEditorStore } from '@/shared/state/editor'
import {
  BUILTIN_WORKSPACE_PRESETS,
  DOCK_PANEL_IDS,
  WORKSPACE_PRESET_IDS,
  findPanelZone,
  movePanelToZone,
  normalizeDockLayout,
  togglePanelVisibility,
  updateDockSizes,
  useWorkspacesStore,
  WORKSPACES_STORAGE_KEY,
} from './index'

function createMemoryStorage(): Storage {
  const map = new Map<string, string>()
  return {
    get length() {
      return map.size
    },
    clear() {
      map.clear()
    },
    getItem(key: string) {
      return map.has(key) ? (map.get(key) ?? null) : null
    },
    key(index: number) {
      return Array.from(map.keys())[index] ?? null
    },
    removeItem(key: string) {
      map.delete(key)
    },
    setItem(key: string, value: string) {
      map.set(key, String(value))
    },
  }
}

function collectLeafKeys(node: unknown, prefix = ''): string[] {
  if (!node || typeof node !== 'object' || Array.isArray(node)) {
    return prefix ? [prefix] : []
  }
  const out: string[] = []
  for (const [k, v] of Object.entries(node as Record<string, unknown>)) {
    const next = prefix ? `${prefix}.${k}` : k
    if (v && typeof v === 'object' && !Array.isArray(v)) {
      out.push(...collectLeafKeys(v, next))
    } else {
      out.push(next)
    }
  }
  return out.sort()
}

describe('dockable workspaces', () => {
  const originalDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  const memoryStorage = createMemoryStorage()

  beforeAll(() => {
    Object.defineProperty(globalThis, 'localStorage', {
      configurable: true,
      writable: true,
      value: memoryStorage,
    })
  })

  afterAll(() => {
    if (originalDescriptor) {
      Object.defineProperty(globalThis, 'localStorage', originalDescriptor)
    } else {
      delete (globalThis as { localStorage?: Storage }).localStorage
    }
  })

  beforeEach(() => {
    memoryStorage.clear()
    useWorkspacesStore.getState().hydrateFromStorage()
    useWorkspacesStore.getState().selectWorkspace('edit')
    useWorkspacesStore.getState().resetActiveWorkspace()
  })

  it('defines valid built-in preset schemas for Editing, Color, Motion, and Audio', () => {
    expect(WORKSPACE_PRESET_IDS).toEqual(['edit', 'color', 'motion', 'audio'])

    for (const presetId of WORKSPACE_PRESET_IDS) {
      const preset = BUILTIN_WORKSPACE_PRESETS[presetId]
      const normalized = normalizeDockLayout(preset, presetId)
      expect(normalized).toEqual(preset)

      // Every panel appears exactly once across zones + hiddenPanels, and preview is always visible.
      const docked = [
        ...preset.zones.left,
        ...preset.zones.center,
        ...preset.zones.right,
        ...preset.zones.bottom,
      ]
      expect(docked).toContain('preview')
      expect(preset.hiddenPanels).not.toContain('preview')

      const combined = [...docked, ...preset.hiddenPanels]
      expect(new Set(combined).size).toBe(DOCK_PANEL_IDS.length)
      expect(combined.length).toBe(DOCK_PANEL_IDS.length)
    }

    // Color opens scopes by default; Audio opens audio-mixer by default.
    expect(BUILTIN_WORKSPACE_PRESETS.color.zones.center).toContain('scopes')
    expect(BUILTIN_WORKSPACE_PRESETS.audio.zones.right).toContain('audio-mixer')
  })

  it('moves panels across dock zones and restores hidden preview to the center', () => {
    const start = BUILTIN_WORKSPACE_PRESETS.edit
    expect(findPanelZone(start, 'media')).toBe('left')

    // Drag media from left to right at index 0.
    const moved = movePanelToZone(start, 'media', 'right', 0)
    expect(moved.zones.left).not.toContain('media')
    expect(moved.zones.right[0]).toBe('media')
    expect(moved.zones.right[1]).toBe('properties')

    // Drag hidden scopes panel into bottom zone un-hides it automatically.
    const withScopes = movePanelToZone(moved, 'scopes', 'bottom')
    expect(withScopes.hiddenPanels).not.toContain('scopes')
    expect(withScopes.zones.bottom).toContain('scopes')

    const hiddenMedia = togglePanelVisibility(withScopes, 'media')
    expect(hiddenMedia.hiddenPanels).toContain('media')
    expect(findPanelZone(hiddenMedia, 'media')).toBeNull()

    const hidden = togglePanelVisibility(hiddenMedia, 'preview')
    expect(findPanelZone(hidden, 'preview')).toBeNull()
    expect(normalizeDockLayout(hidden, 'edit')).toEqual(hidden)
    expect(findPanelZone(togglePanelVisibility(hidden, 'preview'), 'preview')).toBe('center')

    // Clamps zone sizes safely.
    const resized = updateDockSizes(hiddenMedia, {
      leftWidth: 9999,
      rightWidth: 10,
      bottomPercent: 5,
    })
    expect(resized.sizes.leftWidth).toBe(560)
    expect(resized.sizes.rightWidth).toBe(220)
    expect(resized.sizes.bottomPercent).toBe(15)
  })

  it('keeps external-only mode transient and lets the panel menu restore the preview', () => {
    const store = useWorkspacesStore.getState()
    store.setExternalOnly(true)
    store.selectWorkspace('color')
    expect(useWorkspacesStore.getState().externalOnly).toBe(true)
    expect(memoryStorage.getItem(WORKSPACES_STORAGE_KEY)).not.toContain('externalOnly')
    store.togglePanel('preview')
    expect(useWorkspacesStore.getState().externalOnly).toBe(false)
    expect(store.getActiveLayout().hiddenPanels).not.toContain('preview')
    store.togglePanel('preview')
    store.hydrateFromStorage()
    expect(store.getActiveLayout().hiddenPanels).toContain('preview')
    store.setExternalOnly(true)
    store.togglePanel('preview')
    expect(store.getActiveLayout().hiddenPanels).not.toContain('preview')
    expect(useWorkspacesStore.getState().externalOnly).toBe(false)
  })

  it('persists layout modifications across storage reload and resets cleanly to preset', () => {
    const store = useWorkspacesStore.getState()
    store.selectWorkspace('motion')
    store.movePanel('properties', 'left', 0)
    store.setZoneSizes({ leftWidth: 360, bottomPercent: 45 })

    expect(memoryStorage.getItem(WORKSPACES_STORAGE_KEY)).toBeTruthy()

    // Re-hydrate from localStorage and verify full round-trip fidelity.
    useWorkspacesStore.setState({
      activeWorkspaceId: 'edit',
      customWorkspaces: [],
    })
    useWorkspacesStore.getState().hydrateFromStorage()

    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('motion')
    const active = useWorkspacesStore.getState().getActiveLayout()
    expect(active.zones.left[0]).toBe('properties')
    expect(active.sizes.leftWidth).toBe(360)
    expect(active.sizes.bottomPercent).toBe(45)

    // Reset restores factory Motion preset.
    useWorkspacesStore.getState().resetActiveWorkspace()
    expect(useWorkspacesStore.getState().getActiveLayout()).toEqual(
      BUILTIN_WORKSPACE_PRESETS.motion,
    )
  })

  it('saves, persists, deduplicates names, switches, and deletes custom workspaces', () => {
    const store = useWorkspacesStore.getState()
    store.selectWorkspace('audio')
    store.movePanel('media', 'right', 0)

    const savedA = useWorkspacesStore.getState().saveCustomWorkspace('Podcast Mix')
    expect(savedA.name).toBe('Podcast Mix')
    expect(savedA.basePreset).toBe('audio')
    expect(savedA.layout.zones.right[0]).toBe('media')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe(savedA.id)

    // Duplicate name gets disambiguated cleanly.
    const savedB = useWorkspacesStore.getState().saveCustomWorkspace('Podcast Mix')
    expect(savedB.name).toBe('Podcast Mix 2')
    expect(useWorkspacesStore.getState().customWorkspaces).toHaveLength(2)

    // Round-trip reload keeps custom workspaces.
    useWorkspacesStore.setState({ activeWorkspaceId: 'edit', customWorkspaces: [] })
    useWorkspacesStore.getState().hydrateFromStorage()
    expect(useWorkspacesStore.getState().customWorkspaces).toHaveLength(2)
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe(savedB.id)

    // Deleting active custom workspace falls back cleanly to 'edit'.
    useWorkspacesStore.getState().deleteCustomWorkspace(savedB.id)
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('edit')
    expect(useWorkspacesStore.getState().customWorkspaces.map((w) => w.id)).toEqual([savedA.id])
  })

  it('keeps activeWorkspaceId in sync when useEditorStore.setWorkspace switches without the tab bar', () => {
    useWorkspacesStore.getState().selectWorkspace('edit')
    expect(useEditorStore.getState().workspace).toBe('edit')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('edit')

    useEditorStore.getState().setWorkspace('motion')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('motion')

    useWorkspacesStore.getState().setZoneSizes({ leftWidth: 340 })
    expect(useEditorStore.getState().workspace).toBe('motion')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('motion')

    useEditorStore.getState().setWorkspace('edit')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('edit')

    useEditorStore.getState().setWorkspace('color')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('color')

    useEditorStore.getState().setWorkspace('audio')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('audio')

    const customAudio = useWorkspacesStore.getState().saveCustomWorkspace('Master Audio')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe(customAudio.id)
    useWorkspacesStore.getState().selectWorkspace(customAudio.id)
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe(customAudio.id)
    expect(useEditorStore.getState().workspace).toBe('audio')

    useEditorStore.getState().setWorkspace('motion')
    expect(useWorkspacesStore.getState().activeWorkspaceId).toBe('motion')
  })

  it('ships complete workspaces i18n keys across all 10 locales', () => {
    const enTree = localeTree('en')
    const enKeys = collectLeafKeys(enTree.workspaces, 'workspaces')
    expect(enKeys.length).toBeGreaterThanOrEqual(45)

    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const tree = localeTree(lang)
      const langKeys = collectLeafKeys(tree.workspaces, 'workspaces')
      expect(langKeys, `locale ${lang} workspaces keys mismatch`).toEqual(enKeys)
    }
  })
})
