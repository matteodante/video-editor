import { create } from 'zustand'
import {
  createDefaultPuppetPin,
  createIdentityBezierWarp,
  createIdentityMeshWarpGrid,
  type BezierHandleKey,
  type BezierWarpState,
  type LiquifyBrushKind,
  type LiquifyBrushSettings,
  type LiquifyStrokeItem,
  type MeshWarpGridState,
  type PuppetMeshPreview,
  type PuppetMeshSettings,
  type PuppetPinItem,
  type PuppetPinKind,
  type WarpToolMode,
} from './puppet-types'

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

  startSession: (layerId: string, initialMode?: WarpToolMode) => void
  stopSession: () => void
  setToolMode: (mode: WarpToolMode) => void
  setActivePinKind: (kind: PuppetPinKind) => void
  selectPin: (pinId: string | null) => void
  addPin: (pos: [number, number], kind?: PuppetPinKind) => PuppetPinItem
  movePin: (pinId: string, pos: [number, number]) => void
  updatePin: (pinId: string, patch: Partial<PuppetPinItem>) => void
  removePin: (pinId: string) => void
  resetPins: () => void
  setMeshSettings: (patch: Partial<PuppetMeshSettings>) => void
  setMeshPreview: (preview: PuppetMeshPreview | null) => void

  setMeshWarpSize: (rows: number, cols: number) => void
  moveMeshWarpPoint: (index: number, position: [number, number]) => void
  resetMeshWarp: () => void

  setBezierHandle: (key: BezierHandleKey, position: [number, number]) => void
  resetBezierWarp: () => void

  setLiquifyBrush: (brush: LiquifyBrushKind) => void
  setLiquifySettings: (patch: Partial<LiquifyBrushSettings>) => void
  addLiquifyStroke: (points: [number, number][]) => void
  reconstructLiquify: () => void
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

  startSession: (layerId, initialMode = 'puppet') =>
    set({
      isActive: true,
      activeLayerId: layerId,
      toolMode: initialMode,
    }),

  stopSession: () =>
    set({
      isActive: false,
      activeLayerId: null,
      selectedPinId: null,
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
    return pin
  },

  movePin: (pinId, pos) =>
    set((state) => ({
      pins: state.pins.map((pin) => {
        if (pin.id !== pinId) return pin
        if (pin.kind === 'position') {
          return { ...pin, targetPos: [pos[0], pos[1]] }
        }
        return { ...pin, restPos: [pos[0], pos[1]], targetPos: [pos[0], pos[1]] }
      }),
    })),

  updatePin: (pinId, patch) =>
    set((state) => ({
      pins: state.pins.map((pin) => (pin.id === pinId ? { ...pin, ...patch } : pin)),
    })),

  removePin: (pinId) =>
    set((state) => ({
      pins: state.pins.filter((pin) => pin.id !== pinId),
      selectedPinId: state.selectedPinId === pinId ? null : state.selectedPinId,
    })),

  resetPins: () =>
    set((state) => ({
      pins: state.pins.map((pin) => ({
        ...pin,
        targetPos: [pin.restPos[0], pin.restPos[1]],
        rotationDeg: 0,
        scale: 1,
      })),
    })),

  setMeshSettings: (patch) =>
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
    })),

  setMeshPreview: (meshPreview) => set({ meshPreview }),

  setMeshWarpSize: (rows, cols) =>
    set({
      meshWarpGrid: createIdentityMeshWarpGrid(rows, cols),
    }),

  moveMeshWarpPoint: (index, position) =>
    set((state) => {
      const points = state.meshWarpGrid.points.map((pt, i) =>
        i === index ? { ...pt, position: [position[0], position[1]] as [number, number] } : pt,
      )
      return { meshWarpGrid: { ...state.meshWarpGrid, points } }
    }),

  resetMeshWarp: () =>
    set((state) => ({
      meshWarpGrid: createIdentityMeshWarpGrid(
        state.meshWarpGrid.rows,
        state.meshWarpGrid.cols,
      ),
    })),

  setBezierHandle: (key, position) =>
    set((state) => ({
      bezierWarp: {
        ...state.bezierWarp,
        [key]: [position[0], position[1]],
      },
    })),

  resetBezierWarp: () =>
    set({
      bezierWarp: createIdentityBezierWarp(),
    }),

  setLiquifyBrush: (brush) =>
    set((state) => ({
      liquifySettings: { ...state.liquifySettings, brush },
    })),

  setLiquifySettings: (patch) =>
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
    })),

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
  },

  reconstructLiquify: () =>
    set({
      liquifyStrokes: [],
    }),
}))
