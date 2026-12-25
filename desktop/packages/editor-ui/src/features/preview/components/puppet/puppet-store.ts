import { create } from 'zustand'
import type { EditorCommand } from '@editor/host-bridge'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import {
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
} from '../../deps/timeline-store'
import {
  BEZIER_HANDLE_KEYS,
  createDefaultPuppetPin,
  createIdentityBezierWarp,
  createIdentityMeshWarpGrid,
  type BezierHandleKey,
  type BezierWarpState,
  type LiquifyBrushKind,
  type LiquifyBrushSettings,
  type LiquifyStrokeItem,
  type MeshWarpControlPoint,
  type MeshWarpGridState,
  type PuppetMeshPreview,
  type PuppetMeshSettings,
  type PuppetPinItem,
  type PuppetPinKind,
  type WarpToolMode,
} from './puppet-types'

const WARP_EFFECT_KIND_BY_MODE: Record<WarpToolMode, string> = {
  puppet: 'gpu-puppet',
  'mesh-warp': 'gpu-mesh-warp',
  'bezier-warp': 'gpu-bezier-warp',
  liquify: 'gpu-liquify',
}

const WARP_ALIASES_BY_MODE: Record<WarpToolMode, ReadonlySet<string>> = {
  puppet: new Set(['gpu-puppet', 'gpu-puppet-pin', 'puppet', 'puppet-pin']),
  'mesh-warp': new Set(['gpu-mesh-warp', 'mesh-warp']),
  'bezier-warp': new Set(['gpu-bezier-warp', 'bezier-warp']),
  liquify: new Set(['gpu-liquify', 'liquify']),
}

function toRustLiquifyBrush(brush: LiquifyBrushKind): string {
  switch (brush) {
    case 'twirl-cw':
      return 'twirlCw'
    case 'twirl-ccw':
      return 'twirlCcw'
    default:
      return brush
  }
}

function fromRustLiquifyBrush(raw: unknown): LiquifyBrushKind {
  switch (raw) {
    case 'push':
    case 'bloat':
    case 'pucker':
    case 'reconstruct':
      return raw
    case 'twirlCw':
    case 'twirl-cw':
      return 'twirl-cw'
    case 'twirlCcw':
    case 'twirl-ccw':
      return 'twirl-ccw'
    default:
      return 'push'
  }
}

function asPair(raw: unknown, fallback: [number, number]): [number, number] {
  if (
    Array.isArray(raw) &&
    raw.length >= 2 &&
    typeof raw[0] === 'number' &&
    typeof raw[1] === 'number' &&
    Number.isFinite(raw[0]) &&
    Number.isFinite(raw[1])
  ) {
    return [raw[0], raw[1]]
  }
  return [fallback[0], fallback[1]]
}

function findWarpEffectOnList(
  effects: readonly ItemEffect[] | undefined,
  mode: WarpToolMode,
): (ItemEffect & { effect: GpuEffect }) | null {
  if (!effects) return null
  const aliases = WARP_ALIASES_BY_MODE[mode]
  for (const entry of effects) {
    if (entry.effect.type === 'gpu-effect' && aliases.has(entry.effect.gpuEffectType)) {
      return entry as ItemEffect & { effect: GpuEffect }
    }
  }
  return null
}

function resolveEffectsForLayer(layerId: string): readonly ItemEffect[] | undefined {
  const item = useItemsStore.getState().itemById[layerId]
  if (item?.effects) return item.effects
  const doc = useSessionStore.getState().lastCommittedDoc
  if (!doc) return undefined
  const compId = useCompositionNavigationStore.getState().activeCompositionId
  const scopeItems = compId
    ? doc.timeline.compositions?.find((c) => c.id === compId)?.items
    : doc.timeline.items
  const docItem = scopeItems?.find((entry) => entry.id === layerId)
  return docItem?.effects
}

export function buildWarpEffectParams(
  mode: WarpToolMode,
  state: Pick<
    PuppetWarpStoreState,
    'pins' | 'meshSettings' | 'meshWarpGrid' | 'bezierWarp' | 'liquifySettings' | 'liquifyStrokes'
  >,
): { primaryParamKey: string; params: Record<string, number | boolean | string> } {
  switch (mode) {
    case 'puppet':
      return {
        primaryParamKey: 'pins',
        params: {
          pins: JSON.stringify(state.pins),
          density: state.meshSettings.density,
          expansionPx: state.meshSettings.expansionPx,
          alphaThreshold: state.meshSettings.alphaThreshold,
          opacity: 1,
        },
      }
    case 'mesh-warp':
      return {
        primaryParamKey: 'grid',
        params: {
          grid: JSON.stringify(state.meshWarpGrid),
          rows: state.meshWarpGrid.rows,
          cols: state.meshWarpGrid.cols,
          opacity: 1,
        },
      }
    case 'bezier-warp':
      return {
        primaryParamKey: 'spec',
        params: {
          spec: JSON.stringify(state.bezierWarp),
          opacity: 1,
        },
      }
    case 'liquify': {
      const spec = {
        gridWidth: 128,
        gridHeight: 72,
        strokes: state.liquifyStrokes.map((stroke) => ({
          brush: toRustLiquifyBrush(stroke.brush),
          points: stroke.points,
          radius: stroke.radius,
          pressure: stroke.pressure,
          feather: stroke.feather,
        })),
        distortionScale: state.liquifySettings.distortionPct / 100,
      }
      return {
        primaryParamKey: 'spec',
        params: {
          spec: JSON.stringify(spec),
          distortionPct: state.liquifySettings.distortionPct,
        },
      }
    }
  }
}

export interface HydratedWarpState {
  pins: PuppetPinItem[]
  nextPinSeq: number
  meshSettings: PuppetMeshSettings
  meshWarpGrid: MeshWarpGridState
  bezierWarp: BezierWarpState
  liquifySettings: LiquifyBrushSettings
  liquifyStrokes: LiquifyStrokeItem[]
  detectedMode: WarpToolMode | null
  effectIds: Partial<Record<WarpToolMode, string>>
}

const DEFAULT_MESH_SETTINGS: PuppetMeshSettings = {
  expansionPx: 2,
  density: 12,
  alphaThreshold: 0.1,
  showMesh: true,
}

const DEFAULT_LIQUIFY_SETTINGS: LiquifyBrushSettings = {
  brush: 'push',
  radius: 0.12,
  pressure: 0.65,
  feather: 0.5,
  distortionPct: 100,
}

export function hydrateWarpStateFromEffects(
  effects: readonly ItemEffect[] | undefined,
  currentLiquifySettings: LiquifyBrushSettings = DEFAULT_LIQUIFY_SETTINGS,
  currentMeshSettings: PuppetMeshSettings = DEFAULT_MESH_SETTINGS,
): HydratedWarpState {
  let pins: PuppetPinItem[] = []
  let nextPinSeq = 1
  const meshSettings: PuppetMeshSettings = { ...currentMeshSettings }
  let meshWarpGrid = createIdentityMeshWarpGrid(4, 4)
  let bezierWarp = createIdentityBezierWarp()
  const liquifySettings: LiquifyBrushSettings = { ...currentLiquifySettings }
  let liquifyStrokes: LiquifyStrokeItem[] = []
  let detectedMode: WarpToolMode | null = null
  const effectIds: Partial<Record<WarpToolMode, string>> = {}

  const puppetFx = findWarpEffectOnList(effects, 'puppet')
  if (puppetFx) {
    effectIds.puppet = puppetFx.id
    detectedMode = detectedMode ?? 'puppet'
    const rawPins = puppetFx.effect.params.pins
    if (typeof rawPins === 'string' && rawPins.length > 0) {
      try {
        const parsed: unknown = JSON.parse(rawPins)
        if (Array.isArray(parsed)) {
          pins = parsed.filter(
            (p): p is PuppetPinItem =>
              p !== null && typeof p === 'object' && typeof (p as { id?: unknown }).id === 'string',
          )
          nextPinSeq = pins.length + 1
        }
      } catch {
        // Ignore malformed persisted pins JSON and keep empty default.
      }
    }
    const d = puppetFx.effect.params.density
    if (typeof d === 'number' && Number.isFinite(d)) {
      meshSettings.density = Math.max(2, Math.min(64, Math.round(d)))
    }
    const exp = puppetFx.effect.params.expansionPx
    if (typeof exp === 'number' && Number.isFinite(exp)) {
      meshSettings.expansionPx = Math.max(0, Math.min(64, exp))
    }
    const alpha = puppetFx.effect.params.alphaThreshold
    if (typeof alpha === 'number' && Number.isFinite(alpha)) {
      meshSettings.alphaThreshold = Math.max(0.01, Math.min(0.99, alpha))
    }
  }

  const meshFx = findWarpEffectOnList(effects, 'mesh-warp')
  if (meshFx) {
    effectIds['mesh-warp'] = meshFx.id
    detectedMode = detectedMode ?? 'mesh-warp'
    const rawGrid = meshFx.effect.params.grid
    if (typeof rawGrid === 'string' && rawGrid.length > 0) {
      try {
        const parsed = JSON.parse(rawGrid) as Partial<MeshWarpGridState>
        if (
          typeof parsed.rows === 'number' &&
          typeof parsed.cols === 'number' &&
          Array.isArray(parsed.points)
        ) {
          const points: MeshWarpControlPoint[] = parsed.points.map((pt) => ({
            position: asPair(pt?.position, [0, 0]),
            tangentRight: asPair(pt?.tangentRight, [0, 0]),
            tangentLeft: asPair(pt?.tangentLeft, [0, 0]),
            tangentDown: asPair(pt?.tangentDown, [0, 0]),
            tangentUp: asPair(pt?.tangentUp, [0, 0]),
          }))
          meshWarpGrid = {
            rows: Math.max(1, Math.min(16, Math.round(parsed.rows))),
            cols: Math.max(1, Math.min(16, Math.round(parsed.cols))),
            points,
          }
        }
      } catch {
        // Ignore malformed grid JSON.
      }
    }
  }

  const bezierFx = findWarpEffectOnList(effects, 'bezier-warp')
  if (bezierFx) {
    effectIds['bezier-warp'] = bezierFx.id
    detectedMode = detectedMode ?? 'bezier-warp'
    const rawSpec = bezierFx.effect.params.spec ?? bezierFx.effect.params.points
    if (typeof rawSpec === 'string' && rawSpec.length > 0) {
      try {
        const parsed = JSON.parse(rawSpec) as Partial<Record<BezierHandleKey, unknown>>
        const next = createIdentityBezierWarp()
        for (const key of BEZIER_HANDLE_KEYS) {
          next[key] = asPair(parsed[key], next[key])
        }
        bezierWarp = next
      } catch {
        // Ignore malformed bezier spec JSON.
      }
    }
  }

  const liquifyFx = findWarpEffectOnList(effects, 'liquify')
  if (liquifyFx) {
    effectIds.liquify = liquifyFx.id
    detectedMode = detectedMode ?? 'liquify'
    const rawSpec = liquifyFx.effect.params.spec
    if (typeof rawSpec === 'string' && rawSpec.length > 0) {
      try {
        const parsed = JSON.parse(rawSpec) as {
          strokes?: Array<{
            brush?: unknown
            points?: unknown
            radius?: unknown
            pressure?: unknown
            feather?: unknown
          }>
          distortionScale?: unknown
        }
        if (Array.isArray(parsed.strokes)) {
          liquifyStrokes = parsed.strokes.map((stroke, idx) => ({
            id: `liq-${idx + 1}`,
            brush: fromRustLiquifyBrush(stroke.brush),
            points: Array.isArray(stroke.points)
              ? stroke.points
                  .filter(
                    (pt): pt is [number, number] =>
                      Array.isArray(pt) &&
                      pt.length >= 2 &&
                      typeof pt[0] === 'number' &&
                      typeof pt[1] === 'number',
                  )
                  .map((pt) => [pt[0], pt[1]] as [number, number])
              : [],
            radius: typeof stroke.radius === 'number' ? stroke.radius : DEFAULT_LIQUIFY_SETTINGS.radius,
            pressure:
              typeof stroke.pressure === 'number' ? stroke.pressure : DEFAULT_LIQUIFY_SETTINGS.pressure,
            feather:
              typeof stroke.feather === 'number' ? stroke.feather : DEFAULT_LIQUIFY_SETTINGS.feather,
          }))
        }
        if (typeof parsed.distortionScale === 'number' && Number.isFinite(parsed.distortionScale)) {
          liquifySettings.distortionPct = Math.max(0, Math.min(200, parsed.distortionScale * 100))
        }
      } catch {
        // Ignore malformed liquify spec JSON.
      }
    }
    const pct = liquifyFx.effect.params.distortionPct
    if (typeof pct === 'number' && Number.isFinite(pct)) {
      liquifySettings.distortionPct = Math.max(0, Math.min(200, pct))
    }
  }

  return {
    pins,
    nextPinSeq,
    meshSettings,
    meshWarpGrid,
    bezierWarp,
    liquifySettings,
    liquifyStrokes,
    detectedMode,
    effectIds,
  }
}

interface PuppetWarpStoreState {
  isActive: boolean
  activeLayerId: string | null
  toolMode: WarpToolMode
  activePinKind: PuppetPinKind
  selectedPinId: string | null
  pins: PuppetPinItem[]
  nextPinSeq: number
  meshSettings: PuppetMeshSettings
  meshPreview: PuppetMeshPreview | null
  meshWarpGrid: MeshWarpGridState
  bezierWarp: BezierWarpState
  liquifySettings: LiquifyBrushSettings
  liquifyStrokes: LiquifyStrokeItem[]
  effectIdsByMode: Partial<Record<WarpToolMode, string>>

  startSession: (layerId: string, initialMode?: WarpToolMode) => void
  hydrateFromItem: (layerId: string, effects?: readonly ItemEffect[]) => void
  stopSession: () => void
  setToolMode: (mode: WarpToolMode) => void
  setActivePinKind: (kind: PuppetPinKind) => void
  selectPin: (pinId: string | null) => void
  addPin: (pos: [number, number], kind?: PuppetPinKind) => PuppetPinItem
  movePin: (pinId: string, pos: [number, number]) => void
  updatePin: (pinId: string, patch: Partial<PuppetPinItem>, options?: { live?: boolean }) => void
  removePin: (pinId: string) => void
  resetPins: () => void
  setMeshSettings: (patch: Partial<PuppetMeshSettings>, options?: { live?: boolean }) => void
  setMeshPreview: (preview: PuppetMeshPreview | null) => void

  setMeshWarpSize: (rows: number, cols: number, options?: { live?: boolean }) => void
  moveMeshWarpPoint: (index: number, position: [number, number]) => void
  resetMeshWarp: () => void

  setBezierHandle: (key: BezierHandleKey, position: [number, number]) => void
  resetBezierWarp: () => void

  setLiquifyBrush: (brush: LiquifyBrushKind) => void
  setLiquifySettings: (patch: Partial<LiquifyBrushSettings>, options?: { live?: boolean }) => void
  addLiquifyStroke: (points: [number, number][]) => void
  reconstructLiquify: () => void
}

function persistWarpMode(
  mode: WarpToolMode,
  get: () => PuppetWarpStoreState,
  set: (partial: Partial<PuppetWarpStoreState>) => void,
  extraParamKeys: readonly string[] = [],
): void {
  const state = get()
  const layerId = state.activeLayerId
  if (!layerId) return

  const hasLayerInStore = Boolean(useItemsStore.getState().itemById[layerId])
  const sessionOpen = useSessionStore.getState().sessionOpen
  if (!hasLayerInStore && !sessionOpen) return

  const compositionId = useCompositionNavigationStore.getState().activeCompositionId ?? undefined
  const existingEffects = resolveEffectsForLayer(layerId)
  const existingFx = findWarpEffectOnList(existingEffects, mode)
  const knownEffectId = existingFx?.id ?? state.effectIdsByMode[mode]
  const { primaryParamKey, params } = buildWarpEffectParams(mode, state)
  const kind = WARP_EFFECT_KIND_BY_MODE[mode]

  if (!knownEffectId) {
    const newEffectId = `warp-${mode}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`
    set({
      effectIdsByMode: { ...state.effectIdsByMode, [mode]: newEffectId },
    })
    const addCmd: EditorCommand = {
      op: 'addEffect',
      ...(compositionId ? { composition_id: compositionId } : {}),
      item_id: layerId,
      effect_id: newEffectId,
      kind,
      params,
    }
    void useSessionStore
      .getState()
      .dispatchCommand(addCmd, { type: 'ADD_WARP_EFFECT', payload: { itemId: layerId, mode } })
    return
  }

  const keysToUpdate = Array.from(new Set([primaryParamKey, ...extraParamKeys]))
  for (const paramKey of keysToUpdate) {
    const value = params[paramKey]
    if (value === undefined) continue
    const updateCmd: EditorCommand = {
      op: 'updateEffectParam',
      ...(compositionId ? { composition_id: compositionId } : {}),
      item_id: layerId,
      effect_id: knownEffectId,
      param: paramKey,
      value,
    }
    void useSessionStore.getState().dispatchCommand(updateCmd, {
      type: 'UPDATE_WARP_EFFECT',
      payload: { itemId: layerId, mode, param: paramKey },
    })
  }
}

export const usePuppetWarpStore = create<PuppetWarpStoreState>((set, get) => ({
  isActive: false,
  activeLayerId: null,
  toolMode: 'puppet',
  activePinKind: 'position',
  selectedPinId: null,
  pins: [],
  nextPinSeq: 1,
  meshSettings: { ...DEFAULT_MESH_SETTINGS },
  meshPreview: null,
  meshWarpGrid: createIdentityMeshWarpGrid(4, 4),
  bezierWarp: createIdentityBezierWarp(),
  liquifySettings: { ...DEFAULT_LIQUIFY_SETTINGS },
  liquifyStrokes: [],
  effectIdsByMode: {},

  hydrateFromItem: (layerId, explicitEffects) => {
    const effects = explicitEffects ?? resolveEffectsForLayer(layerId)
    const state = get()
    const hydrated = hydrateWarpStateFromEffects(
      effects,
      state.liquifySettings,
      state.meshSettings,
    )
    set({
      pins: hydrated.pins,
      nextPinSeq: hydrated.nextPinSeq,
      meshSettings: hydrated.meshSettings,
      meshWarpGrid: hydrated.meshWarpGrid,
      bezierWarp: hydrated.bezierWarp,
      liquifySettings: hydrated.liquifySettings,
      liquifyStrokes: hydrated.liquifyStrokes,
      effectIdsByMode: hydrated.effectIds,
      selectedPinId:
        state.selectedPinId && hydrated.pins.some((p) => p.id === state.selectedPinId)
          ? state.selectedPinId
          : null,
    })
  },

  startSession: (layerId, initialMode) => {
    const effects = resolveEffectsForLayer(layerId)
    const state = get()
    const hasLayerInStore = Boolean(useItemsStore.getState().itemById[layerId]) || Boolean(effects)
    if (hasLayerInStore) {
      const hydrated = hydrateWarpStateFromEffects(
        effects,
        state.liquifySettings,
        state.meshSettings,
      )
      set({
        isActive: true,
        activeLayerId: layerId,
        toolMode: initialMode ?? hydrated.detectedMode ?? 'puppet',
        selectedPinId: null,
        pins: hydrated.pins,
        nextPinSeq: hydrated.nextPinSeq,
        meshSettings: hydrated.meshSettings,
        meshWarpGrid: hydrated.meshWarpGrid,
        bezierWarp: hydrated.bezierWarp,
        liquifySettings: hydrated.liquifySettings,
        liquifyStrokes: hydrated.liquifyStrokes,
        effectIdsByMode: hydrated.effectIds,
      })
      return
    }

    set({
      isActive: true,
      activeLayerId: layerId,
      toolMode: initialMode ?? 'puppet',
      effectIdsByMode: state.activeLayerId === layerId ? state.effectIdsByMode : {},
    })
  },

  stopSession: () =>
    set({
      isActive: false,
      activeLayerId: null,
      selectedPinId: null,
      effectIdsByMode: {},
    }),

  setToolMode: (toolMode) => set({ toolMode }),

  setActivePinKind: (activePinKind) => set({ activePinKind }),

  selectPin: (selectedPinId) => set({ selectedPinId }),

  addPin: (pos, kind) => {
    const state = get()
    const pinKind = kind ?? state.activePinKind
    const pin = createDefaultPuppetPin(pinKind, pos, state.nextPinSeq)
    set({
      pins: [...state.pins, pin],
      selectedPinId: pin.id,
      nextPinSeq: state.nextPinSeq + 1,
    })
    persistWarpMode('puppet', get, set)
    return pin
  },

  movePin: (pinId, pos) => {
    set((state) => ({
      pins: state.pins.map((pin) => {
        if (pin.id !== pinId) return pin
        if (pin.kind === 'position') {
          return { ...pin, targetPos: [pos[0], pos[1]] }
        }
        return { ...pin, restPos: [pos[0], pos[1]], targetPos: [pos[0], pos[1]] }
      }),
    }))
    persistWarpMode('puppet', get, set)
  },

  updatePin: (pinId, patch, options) => {
    set((state) => ({
      pins: state.pins.map((pin) => (pin.id === pinId ? { ...pin, ...patch } : pin)),
    }))
    if (!options?.live) persistWarpMode('puppet', get, set)
  },

  removePin: (pinId) => {
    set((state) => ({
      pins: state.pins.filter((pin) => pin.id !== pinId),
      selectedPinId: state.selectedPinId === pinId ? null : state.selectedPinId,
    }))
    persistWarpMode('puppet', get, set)
  },

  resetPins: () => {
    set((state) => ({
      pins: state.pins.map((pin) => ({
        ...pin,
        targetPos: [pin.restPos[0], pin.restPos[1]],
        rotationDeg: 0,
        scale: 1,
      })),
    }))
    persistWarpMode('puppet', get, set)
  },

  setMeshSettings: (patch, options) => {
    set((state) => ({
      meshSettings: {
        ...state.meshSettings,
        ...patch,
        expansionPx: Math.max(0, Math.min(64, patch.expansionPx ?? state.meshSettings.expansionPx)),
        density: Math.max(2, Math.min(64, Math.round(patch.density ?? state.meshSettings.density))),
        alphaThreshold: Math.max(
          0.01,
          Math.min(0.99, patch.alphaThreshold ?? state.meshSettings.alphaThreshold),
        ),
      },
    }))
    if (
      !options?.live &&
      (patch.density !== undefined ||
        patch.expansionPx !== undefined ||
        patch.alphaThreshold !== undefined)
    ) {
      persistWarpMode('puppet', get, set, ['density', 'expansionPx', 'alphaThreshold'])
    }
  },

  setMeshPreview: (meshPreview) => set({ meshPreview }),

  setMeshWarpSize: (rows, cols, options) => {
    set({
      meshWarpGrid: createIdentityMeshWarpGrid(rows, cols),
    })
    if (!options?.live) persistWarpMode('mesh-warp', get, set, ['rows', 'cols'])
  },

  moveMeshWarpPoint: (index, position) => {
    set((state) => {
      const points = state.meshWarpGrid.points.map((pt, i) =>
        i === index ? { ...pt, position: [position[0], position[1]] as [number, number] } : pt,
      )
      return { meshWarpGrid: { ...state.meshWarpGrid, points } }
    })
    persistWarpMode('mesh-warp', get, set)
  },

  resetMeshWarp: () => {
    set((state) => ({
      meshWarpGrid: createIdentityMeshWarpGrid(
        state.meshWarpGrid.rows,
        state.meshWarpGrid.cols,
      ),
    }))
    persistWarpMode('mesh-warp', get, set)
  },

  setBezierHandle: (key, position) => {
    set((state) => ({
      bezierWarp: {
        ...state.bezierWarp,
        [key]: [position[0], position[1]],
      },
    }))
    persistWarpMode('bezier-warp', get, set)
  },

  resetBezierWarp: () => {
    set({
      bezierWarp: createIdentityBezierWarp(),
    })
    persistWarpMode('bezier-warp', get, set)
  },

  setLiquifyBrush: (brush) =>
    set((state) => ({
      liquifySettings: { ...state.liquifySettings, brush },
    })),

  setLiquifySettings: (patch, options) => {
    set((state) => ({
      liquifySettings: {
        ...state.liquifySettings,
        ...patch,
        radius: Math.max(0.01, Math.min(0.6, patch.radius ?? state.liquifySettings.radius)),
        pressure: Math.max(0, Math.min(1, patch.pressure ?? state.liquifySettings.pressure)),
        feather: Math.max(0, Math.min(1, patch.feather ?? state.liquifySettings.feather)),
        distortionPct: Math.max(
          0,
          Math.min(200, patch.distortionPct ?? state.liquifySettings.distortionPct),
        ),
      },
    }))
    if (!options?.live && patch.distortionPct !== undefined) {
      persistWarpMode('liquify', get, set, ['distortionPct'])
    }
  },

  addLiquifyStroke: (points) => {
    if (points.length === 0) return
    set((state) => {
      const s = state.liquifySettings
      const item: LiquifyStrokeItem = {
        id: `liq-${state.liquifyStrokes.length + 1}`,
        brush: s.brush,
        points,
        radius: s.radius,
        pressure: s.pressure,
        feather: s.feather,
      }
      return { liquifyStrokes: [...state.liquifyStrokes, item] }
    })
    persistWarpMode('liquify', get, set)
  },

  reconstructLiquify: () => {
    set({
      liquifyStrokes: [],
    })
    persistWarpMode('liquify', get, set)
  },
}))
