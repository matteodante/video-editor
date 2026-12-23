import { useCallback, useMemo, useRef, useEffect, memo, lazy, Suspense, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Film,
  Layers,
  Type,
  Square,
  Circle,
  Triangle,
  Star,
  Hexagon,
  Heart,
  Pentagon,
  Blend,
  Pen,
  Captions,
  Sticker,
  LayoutTemplate,
  Cpu,
  Search,
  X,
  Gauge,
  Wind,
} from 'lucide-react'
import { motion, useReducedMotion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { cn } from '@/shared/ui/cn'
import { useEditorStore } from '@/shared/state/editor'
import {
  addEffect,
  addItemOnNewTrack,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { useProjectStore } from '@/features/editor/deps/projects'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import {
  clearMediaDragData,
  MediaLibrary,
  setMediaDragData,
} from '@/features/editor/deps/media-library'
import { importTranscriptEditorPanel } from '@/features/editor/deps/timeline-panels'
import { LottieBrowserPanel } from '@/features/editor/deps/lottie-browser'
import { TemplateBrowserPanel } from '@/features/editor/deps/templates'
import { TransitionsPanel } from './transitions-panel'
import {
  createDefaultGradientItem,
  createDefaultShapeItem,
  createDefaultSolidColorItem,
  createOverlayLayerTrack,
  createTextTemplateItem,
  getDefaultGeneratedLayerDurationInFrames,
} from '@/features/editor/deps/timeline-utils'
import { addAdjustmentLayer } from '../utils/add-adjustment-layer'
import type { TextItem, ShapeItem, ShapeType } from '@/types/timeline'
import { useMaskEditorStore } from '@/features/editor/deps/preview'
import type { VisualEffect, GpuEffect } from '@/types/effects'
import { EFFECT_PRESETS } from '@/types/effects'
import { getGpuEffectDefaultParams } from '@/infrastructure/gpu-effects'
import {
  EffectThumbnail,
  getEffectDefinitionName,
  useGpuEffectPreviewData,
} from '@/features/editor/deps/effects-contract'
import { createLogger } from '@/shared/logging/logger'
import { useSettingsStore } from '@/features/editor/deps/settings'
import { resolveGeneratedLayerCanvasSize } from '../utils/generated-layer-canvas-size'
import {
  rememberedMotionBlur,
  setMotionBlur,
  type RememberedMotionBlur,
} from '@/studio/motion-blur/ui/actions'
import {
  canHoldMotionBlur,
  DEFAULT_SHUTTER_DEGREES,
  flowSettingsOf,
} from '@/studio/motion-blur/settings'
import type { MotionBlurSettings } from '@/studio/motion-blur/types'
import type { VideoItem } from '@/types/timeline'
const LazyAiPanel = lazy(() => import('./ai-tab').then((m) => ({ default: m.AiTab })))
const LazyTranscriptEditorPanel = lazy(() =>
  importTranscriptEditorPanel().then(({ TranscriptEditorPanel }) => ({
    default: TranscriptEditorPanel,
  })),
)
import {
  TEXT_STYLE_PRESETS,
  type TextStylePresetLayout,
  type TextStylePreset,
} from '@/shared/typography/text-style-presets'
import {
  EDITOR_LAYOUT_CSS_VALUES,
  clampLeftEditorSidebarWidth,
  getEditorLayout,
} from '@/config/editor-layout'

const logger = createLogger('MediaSidebar')
const TEXT_TEMPLATE_PREVIEW_SHELL =
  'w-full aspect-video rounded-sm border border-border bg-slate-950'

function renderTextTemplatePreview(preset?: TextStylePreset) {
  if (!preset) {
    return (
      <div
        className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex flex-col items-center justify-center gap-1`}
      >
        <Type className="w-3.5 h-3.5 text-muted-foreground/80" />
        <div className="text-[9px] leading-none tracking-wide text-muted-foreground/80 uppercase">
          Text
        </div>
      </div>
    )
  }

  const copy = preset.sample

  if (preset.previewKind === 'clean') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex items-center justify-center px-1.5`}>
        <div className="text-[10px] font-bold tracking-[-0.05em] text-white uppercase leading-none">
          {copy.title}
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'lower-third') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} relative overflow-hidden`}>
        <div className="absolute inset-x-1.5 bottom-1.5 rounded-sm bg-slate-800/95 px-1.5 py-1 text-left">
          <div className="text-[8px] font-semibold leading-none text-slate-50">{copy.title}</div>
          <div className="mt-0.5 text-[7px] leading-none text-slate-300">{copy.subtitle}</div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'poster') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex items-center justify-center px-1.5`}>
        <div className="text-[12px] tracking-[-0.05em] text-amber-100 uppercase leading-none [text-shadow:0_2px_10px_rgba(127,29,29,0.85)]">
          {copy.title}
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'outline-pill') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex items-center justify-center px-1.5`}>
        <div className="rounded-full border border-sky-400/70 bg-slate-900 px-2 py-1 text-[7px] font-bold tracking-[0.18em] text-slate-100 uppercase leading-none">
          {copy.title}
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'cinematic') {
    return (
      <div
        className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex flex-col items-center justify-center px-1`}
      >
        <div className="text-[11px] tracking-[0.28em] text-amber-100 uppercase leading-none [text-shadow:0_2px_8px_rgba(17,24,39,0.9)]">
          {copy.title}
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'quote') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} p-1.5 flex items-center justify-center`}>
        <div className="w-full rounded-sm bg-slate-800 px-2 py-1.5 text-center">
          <div className="text-[8px] italic leading-tight text-slate-50">{copy.title}</div>
          <div className="mt-0.5 text-[7px] leading-none tracking-[0.08em] text-slate-300">
            {copy.subtitle}
          </div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'speaker') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} px-1.5 py-1 flex flex-col justify-end`}>
        <div className="rounded-sm bg-slate-800/95 px-1.5 py-1">
          <div className="text-[8px] font-bold leading-none text-slate-50">{copy.title}</div>
          <div className="mt-0.5 text-[7px] leading-none text-slate-300">{copy.subtitle}</div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'neon') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} p-1.5 flex items-center justify-center`}>
        <div className="w-full rounded-sm bg-cyan-950 px-1.5 py-1.5 text-center">
          <div className="text-[10px] font-semibold tracking-[0.16em] text-cyan-300 drop-shadow-[0_0_6px_rgba(34,211,238,0.85)] uppercase">
            {copy.title}
          </div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'stacked') {
    return (
      <div
        className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex flex-col items-center justify-center px-1.5`}
      >
        <div className="text-[6px] font-semibold tracking-[0.2em] text-amber-300 uppercase">
          {copy.eyebrow}
        </div>
        <div className="mt-1 text-[10px] font-bold tracking-[-0.04em] text-white leading-none">
          {copy.title}
        </div>
        <div className="mt-0.5 text-[7px] leading-none text-slate-300">{copy.subtitle}</div>
      </div>
    )
  }

  if (preset.previewKind === 'breaking') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} p-1.5 flex items-center justify-center`}>
        <div className="w-full rounded-sm bg-slate-900 px-1.5 py-1 text-left">
          <div className="text-[6px] font-bold tracking-[0.18em] text-red-300 uppercase leading-none">
            {copy.eyebrow}
          </div>
          <div className="mt-1 text-[9px] font-bold tracking-[-0.04em] text-slate-50 leading-none">
            {copy.title}
          </div>
          <div className="mt-0.5 text-[7px] font-semibold leading-none text-amber-200">
            {copy.subtitle}
          </div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'launch') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} p-1.5 flex items-center justify-center`}>
        <div className="w-full rounded-sm border border-blue-800/80 bg-slate-900 px-1.5 py-1 text-center">
          <div className="text-[6px] font-bold tracking-[0.22em] text-cyan-300 uppercase">
            {copy.eyebrow}
          </div>
          <div className="mt-1 text-[9px] font-bold tracking-[-0.04em] text-slate-50 leading-tight">
            {copy.title}
          </div>
          <div className="mt-0.5 text-[7px] leading-none text-blue-200">{copy.subtitle}</div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'event') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} p-1.5 flex items-center justify-center`}>
        <div className="w-full rounded-sm bg-slate-900 px-1.5 py-1 text-center">
          <div className="text-[6px] font-bold tracking-[0.22em] text-rose-300 uppercase">
            {copy.eyebrow}
          </div>
          <div className="mt-1 text-[9px] font-bold text-slate-50 leading-tight">{copy.title}</div>
          <div className="mt-0.5 text-[7px] text-blue-200 leading-none uppercase">
            {copy.subtitle}
          </div>
        </div>
      </div>
    )
  }

  if (preset.previewKind === 'badge') {
    return (
      <div className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex items-center justify-center px-1.5`}>
        <div className="rounded-full border border-slate-600 bg-slate-800 px-2 py-1 text-[7px] font-bold tracking-[0.18em] text-slate-50 uppercase leading-none">
          {copy.title}
        </div>
      </div>
    )
  }

  return (
    <div
      className={`${TEXT_TEMPLATE_PREVIEW_SHELL} flex flex-col items-center justify-center px-1.5`}
    >
      <div className="text-[10px] font-bold tracking-[-0.04em] text-white uppercase leading-none">
        {copy.title}
      </div>
      <div className="mt-0.5 text-[7px] leading-none text-slate-300 uppercase">{copy.subtitle}</div>
    </div>
  )
}

const TEXT_TEMPLATE_GROUPS: ReadonlyArray<{
  key: TextStylePresetLayout
  labelKey: string
}> = [
  { key: 'single', labelKey: 'editor.mediaSidebar.textGroupSingle' },
  { key: 'two', labelKey: 'editor.mediaSidebar.textGroupTwoSpans' },
  { key: 'three', labelKey: 'editor.mediaSidebar.textGroupThreeSpans' },
]

const DEFAULT_TEXT_TEMPLATE_LABEL = 'Text'
const ADD_TEXT_TEMPLATE_LABEL = 'Add Text'

type EffectsQuickActionId = 'adjustment-layer' | 'twixtor-optical-flow' | 'rsmb-motion-blur'

const QUICK_ACTION_SEARCH_TERMS: Record<EffectsQuickActionId, readonly string[]> = {
  'adjustment-layer': [
    'adjustment',
    'adjustment layer',
    'blank adjustment layer',
    'null',
    'effect layer',
  ],
  'twixtor-optical-flow': [
    'twixtor',
    'optical flow',
    'slow motion',
    'slow-mo',
    'slowmo',
    'smooth slow motion',
    'retimer',
    'retiming',
    'frame interpolation',
  ],
  'rsmb-motion-blur': [
    'rsmb',
    'reel smart',
    'reelsmart',
    'vector blur',
    'vector motion blur',
    'motion blur',
    'blur',
    'shutter',
  ],
}

const GPU_EFFECT_SEARCH_ALIASES: Record<string, readonly string[]> = {
  'gpu-motion-blur': ['motion blur', 'blur', 'directional blur', 'linear blur'],
  'gpu-gaussian-blur': ['blur', 'gaussian', 'fast blur', 'defocus', 'soften'],
  'gpu-box-blur': ['blur', 'box blur', 'fast box blur'],
  'gpu-radial-blur': ['blur', 'radial', 'spin blur'],
  'gpu-zoom-blur': ['blur', 'zoom', 'radial zoom'],
  'gpu-glow': ['glow', 'bloom', 'optical glow', 'deep glow'],
  'gpu-sharpen': ['sharpen', 'unsharp', 'detail', 'clarity'],
  'gpu-lut': ['lut', 'color', 'lumetri', 'cube', 'look', 'grade'],
  'gpu-color-wheels': ['color', 'lumetri', 'wheels', 'lift', 'gamma', 'gain', 'grade'],
  'gpu-curves': ['color', 'curves', 'lumetri', 'grade'],
  'gpu-brightness': ['color', 'brightness', 'exposure', 'grade'],
  'gpu-contrast': ['color', 'contrast', 'grade'],
  'gpu-exposure': ['color', 'exposure', 'grade'],
  'gpu-hue-shift': ['color', 'hue', 'tint', 'grade'],
  'gpu-invert': ['color', 'invert', 'negative'],
  'gpu-levels': ['color', 'levels', 'grade'],
  'gpu-saturation': ['color', 'saturation', 'grade'],
  'gpu-temperature': ['color', 'temperature', 'white balance', 'warm', 'cool'],
  'gpu-grayscale': ['color', 'grayscale', 'monochrome', 'black and white'],
  'gpu-sepia': ['color', 'sepia', 'vintage', 'warm'],
  'gpu-vibrance': ['color', 'vibrance', 'saturation', 'grade'],
  'gpu-gradient-map': ['color', 'gradient', 'tint', 'duotone'],
  'gpu-secondary-qualifier': ['color', 'qualifier', 'hsl', 'key'],
  'gpu-power-window': ['color', 'power window', 'vignette', 'mask'],
  'gpu-vignette': ['vignette', 'lens', 'dark edges'],
  'gpu-grain': ['grain', 'film grain', 'noise'],
  'gpu-color-glitch': ['glitch', 'chromatic', 'rgb split', 'distortion'],
  'gpu-block-glitch': ['glitch', 'digital', 'artifacts', 'distortion'],
  'gpu-rgb-split': ['glitch', 'rgb split', 'chromatic aberration', 'prism'],
  'gpu-scanlines': ['scanlines', 'crt', 'retro', 'glitch'],
  'gpu-crt': ['crt', 'retro', 'scanlines', 'vhs'],
  'gpu-vhs': ['vhs', 'retro', 'tape', 'glitch'],
  'gpu-chroma-key': ['chroma key', 'keying', 'green screen', 'matte'],
  'gpu-displacement-map': ['displacement', 'displace', 'warp', 'layer', 'map'],
  'gpu-set-matte': ['set matte', 'matte', 'track matte', 'alpha', 'layer'],
  'gpu-compound-blur': ['compound blur', 'blur', 'depth of field', 'layer'],
  'gpu-calculations': ['calculations', 'blend', 'channel', 'composite', 'layer'],
}

const GPU_CATEGORY_SEARCH_ALIASES: Record<string, readonly string[]> = {
  color: ['color', 'lumetri', 'grade'],
  blur: ['blur'],
  distort: ['distort', 'warp'],
  stylize: ['stylize', 'fx'],
  keying: ['keying', 'matte'],
}

const PRESET_SEARCH_ALIASES: Record<string, readonly string[]> = {
  'trigger-wave-layer': ['trigger wave', 'wave', 'glitch', 'scanlines', 'grain'],
  crt: ['crt', 'retro', 'scanlines', 'vignette', 'grain', 'color'],
  'retro-tv': ['retro', 'tv', 'vhs', 'crt', 'scanlines', 'grain', 'glitch'],
  vintage: ['vintage', 'sepia', 'retro', 'color'],
  noir: ['noir', 'grayscale', 'monochrome', 'color'],
  cold: ['cold', 'cool', 'color'],
  warm: ['warm', 'sepia', 'color'],
  dramatic: ['dramatic', 'contrast', 'color'],
  faded: ['faded', 'matte', 'color'],
}

function matchesSearchTokens(tokens: readonly string[], terms: readonly string[]): boolean {
  if (tokens.length === 0) return true
  const haystack = terms.join(' ').toLowerCase()
  return tokens.every((token) => haystack.includes(token))
}

export interface EffectsCatalogueFilterInput<
  TPreset extends { id: string; name: string; effects?: readonly VisualEffect[] } = {
    id: string
    name: string
    effects?: readonly VisualEffect[]
  },
  TEffect extends { id: string; name: string; category: string } = {
    id: string
    name: string
    category: string
  },
> {
  query: string
  presets: readonly TPreset[]
  gpuCategories: readonly { category: string; effects: readonly TEffect[] }[]
}

export interface FilteredEffectsCatalogue<
  TPreset extends { id: string; name: string; effects?: readonly VisualEffect[] },
  TEffect extends { id: string; name: string; category: string },
> {
  quickActions: readonly EffectsQuickActionId[]
  presets: readonly TPreset[]
  gpuCategories: readonly { category: string; effects: readonly TEffect[] }[]
  totalMatches: number
}

const ALL_QUICK_ACTIONS: readonly EffectsQuickActionId[] = [
  'adjustment-layer',
  'twixtor-optical-flow',
  'rsmb-motion-blur',
]

/**
 * Pure filter for the Effects & Presets catalogue across quick actions, presets,
 * and GPU effects using names, categories, and AE/editor aliases.
 */
export function filterEffectsCatalogue<
  TPreset extends { id: string; name: string; effects?: readonly VisualEffect[] },
  TEffect extends { id: string; name: string; category: string },
>({
  query,
  presets,
  gpuCategories,
}: EffectsCatalogueFilterInput<TPreset, TEffect>): FilteredEffectsCatalogue<TPreset, TEffect> {
  const normalized = query.trim().toLowerCase()
  const tokens = normalized.length > 0 ? normalized.split(/\s+/).filter(Boolean) : []

  if (tokens.length === 0) {
    const effectCount = gpuCategories.reduce((sum, group) => sum + group.effects.length, 0)
    return {
      quickActions: ALL_QUICK_ACTIONS,
      presets,
      gpuCategories,
      totalMatches: ALL_QUICK_ACTIONS.length + presets.length + effectCount,
    }
  }

  const quickActions = ALL_QUICK_ACTIONS.filter((actionId) =>
    matchesSearchTokens(tokens, [actionId, ...QUICK_ACTION_SEARCH_TERMS[actionId]]),
  )

  const filteredPresets = presets.filter((preset) => {
    const childEffectAliases = (preset.effects ?? []).flatMap((effect) => [
      effect.gpuEffectType,
      ...(GPU_EFFECT_SEARCH_ALIASES[effect.gpuEffectType] ?? []),
    ])
    return matchesSearchTokens(tokens, [
      preset.id,
      preset.name,
      'preset',
      ...(PRESET_SEARCH_ALIASES[preset.id] ?? []),
      ...childEffectAliases,
    ])
  })

  const filteredCategories = gpuCategories
    .map(({ category, effects }) => ({
      category,
      effects: effects.filter((def) =>
        matchesSearchTokens(tokens, [
          def.id,
          def.name,
          def.category,
          category,
          ...(GPU_EFFECT_SEARCH_ALIASES[def.id] ?? []),
          ...(GPU_CATEGORY_SEARCH_ALIASES[def.category] ?? []),
        ]),
      ),
    }))
    .filter((group) => group.effects.length > 0)

  const filteredEffectCount = filteredCategories.reduce((sum, group) => sum + group.effects.length, 0)
  return {
    quickActions,
    presets: filteredPresets,
    gpuCategories: filteredCategories,
    totalMatches: quickActions.length + filteredPresets.length + filteredEffectCount,
  }
}

export function computeNextMotionBlurForQuickAction(
  existing: MotionBlurSettings | undefined,
  mode: 'optical-flow' | 'rsmb',
  isCurrentlyActive: boolean,
  remembered: RememberedMotionBlur = {},
): MotionBlurSettings | null {
  if (mode === 'optical-flow') {
    if (isCurrentlyActive) {
      return existing && existing.shutterDegrees > 0
        ? { shutterDegrees: existing.shutterDegrees }
        : null
    }
    return {
      shutterDegrees: existing?.shutterDegrees ?? 0,
      smoothSlowMotion: 'optical-flow',
      ...flowSettingsOf('optical-flow', remembered.flow ?? existing ?? {}),
    }
  }

  if (isCurrentlyActive) {
    if (existing?.smoothSlowMotion) {
      return {
        shutterDegrees: 0,
        smoothSlowMotion: existing.smoothSlowMotion,
        ...flowSettingsOf(existing.smoothSlowMotion, existing),
      }
    }
    return null
  }

  return {
    shutterDegrees:
      existing && existing.shutterDegrees > 0
        ? existing.shutterDegrees
        : (remembered.shutterDegrees ?? DEFAULT_SHUTTER_DEGREES),
    ...(existing?.smoothSlowMotion
      ? {
          smoothSlowMotion: existing.smoothSlowMotion,
          ...flowSettingsOf(existing.smoothSlowMotion, existing),
        }
      : {}),
  }
}

export const MediaSidebar = memo(function MediaSidebar() {
  const { t } = useTranslation()
  const editorDensity = useSettingsStore((s) => s.editorDensity)
  const editorLayout = getEditorLayout(editorDensity)
  const leftSidebarOpen = useEditorStore((s) => s.leftSidebarOpen)
  const toggleLeftSidebar = useEditorStore((s) => s.toggleLeftSidebar)
  const mediaFullColumn = useEditorStore((s) => s.mediaFullColumn)
  const toggleMediaFullColumn = useEditorStore((s) => s.toggleMediaFullColumn)
  const activeTab = useEditorStore((s) => s.activeTab)
  const setActiveTab = useEditorStore((s) => s.setActiveTab)
  const sidebarWidth = useEditorStore((s) => s.sidebarWidth)
  const setSidebarWidth = useEditorStore((s) => s.setSidebarWidth)
  const prefersReducedMotion = useReducedMotion()

  const [aiTabActivated, setAiTabActivated] = useState(activeTab === 'ai')
  const [lottieTabActivated, setLottieTabActivated] = useState(activeTab === 'lottie')
  useEffect(() => {
    if (activeTab === 'ai') setAiTabActivated(true)
    if (activeTab === 'lottie') setLottieTabActivated(true)
  }, [activeTab])

  const [contentInert, setContentInert] = useState(!leftSidebarOpen)
  useEffect(() => {
    if (leftSidebarOpen) setContentInert(false)
  }, [leftSidebarOpen])

  const isResizingRef = useRef(false)
  const startXRef = useRef(0)
  const startWidthRef = useRef(0)
  const suppressGeneratedItemClickRef = useRef(false)

  const handleResizeStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault()
      isResizingRef.current = true
      startXRef.current = e.clientX
      startWidthRef.current = sidebarWidth
      document.body.style.cursor = 'col-resize'
      document.body.style.userSelect = 'none'
    },
    [sidebarWidth],
  )

  useEffect(() => {
    const handleMouseMove = (e: MouseEvent) => {
      if (!isResizingRef.current) return
      const delta = e.clientX - startXRef.current
      const newWidth = clampLeftEditorSidebarWidth(startWidthRef.current + delta, editorLayout)
      setSidebarWidth(newWidth)
    }

    const handleMouseUp = () => {
      if (!isResizingRef.current) return
      isResizingRef.current = false
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
    }

    document.addEventListener('mousemove', handleMouseMove)
    document.addEventListener('mouseup', handleMouseUp)
    return () => {
      document.removeEventListener('mousemove', handleMouseMove)
      document.removeEventListener('mouseup', handleMouseUp)
      isResizingRef.current = false
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
    }
  }, [editorLayout, setSidebarWidth])

  const handleAddText = useCallback(
    (presetId?: (typeof TEXT_STYLE_PRESETS)[number]['id']) => {
      const { tracks } = useItemsStore.getState()
      const { fps } = useTimelineSettingsStore.getState()
      const { activeTrackId, selectItems, setActiveTrack } = useSelectionStore.getState()
      const currentProject = useProjectStore.getState().currentProject

      const newTrack = createOverlayLayerTrack({ tracks, activeTrackId })

      if (!newTrack) {
        logger.warn('No available track for text item')
        return
      }

      const durationInFrames = getDefaultGeneratedLayerDurationInFrames(fps)

      const canvasWidth = currentProject?.metadata.width ?? DEFAULT_PROJECT_WIDTH
      const canvasHeight = currentProject?.metadata.height ?? DEFAULT_PROJECT_HEIGHT

      const textStylePreset = presetId
        ? TEXT_STYLE_PRESETS.find((preset) => preset.id === presetId)
        : undefined
      const textItem: TextItem = createTextTemplateItem({
        placement: {
          trackId: newTrack.trackId,
          from: Math.max(0, usePlaybackStore.getState().currentFrame),
          durationInFrames,
          canvasWidth,
          canvasHeight,
          fps,
        },
        label: textStylePreset?.label,
        text: t('editor.textSection.defaultText'),
        textStylePresetId: presetId,
      })

      addItemOnNewTrack(textItem, newTrack.tracks)
      setActiveTrack(newTrack.trackId)
      selectItems([textItem.id])
    },
    [t],
  )

  const handleAddShape = useCallback((shapeType: ShapeType, shapePreset?: 'solid' | 'gradient') => {
    const { tracks } = useItemsStore.getState()
    const { fps } = useTimelineSettingsStore.getState()
    const { activeTrackId, selectItems, setActiveTrack } = useSelectionStore.getState()
    const currentProject = useProjectStore.getState().currentProject
    const activeCompositionId =
      useCompositionNavigationStore.getState().activeCompositionId
    const activeComposition = activeCompositionId
      ? useCompositionsStore.getState().getComposition(activeCompositionId)
      : undefined

    const newTrack = createOverlayLayerTrack({ tracks, activeTrackId })

    if (!newTrack) {
      logger.warn('No available track for shape item')
      return
    }

    const { width: canvasWidth, height: canvasHeight } = resolveGeneratedLayerCanvasSize(
      activeComposition,
      currentProject?.metadata,
    )

    const placement = {
      trackId: newTrack.trackId,
      from: Math.max(0, usePlaybackStore.getState().currentFrame),
      durationInFrames: getDefaultGeneratedLayerDurationInFrames(fps),
      canvasWidth,
      canvasHeight,
      shapeType,
    }
    const shapeItem: ShapeItem =
      shapePreset === 'solid'
        ? createDefaultSolidColorItem(placement)
        : shapePreset === 'gradient'
          ? createDefaultGradientItem(placement)
          : createDefaultShapeItem(placement)

    addItemOnNewTrack(shapeItem, newTrack.tracks)
    setActiveTrack(newTrack.trackId)
    selectItems([shapeItem.id])
  }, [])

  const handleAddAdjustmentLayer = useCallback((effects?: VisualEffect[], label?: string) => {
    addAdjustmentLayer(effects, label)
  }, [])

  const handleAddPreset = useCallback(
    (presetId: string) => {
      const preset = EFFECT_PRESETS.find((p) => p.id === presetId)
      if (!preset) return
      handleAddAdjustmentLayer(preset.effects, preset.name)
    },
    [handleAddAdjustmentLayer],
  )

  const handleAddGpuEffect = useCallback(
    (gpuEffectId: string) => {
      const { selectedItemIds } = useSelectionStore.getState()
      const { items } = useItemsStore.getState()

      const visualIds = selectedItemIds.filter((id) => {
        const item = items.find((i) => i.id === id)
        return item && item.type !== 'audio'
      })

      if (visualIds.length > 0) {
        const defaults = getGpuEffectDefaultParams(gpuEffectId)
        const effect: GpuEffect = {
          type: 'gpu-effect',
          gpuEffectType: gpuEffectId,
          params: defaults,
        }
        visualIds.forEach((id) => addEffect(id, effect))
      } else {
        const defaults = getGpuEffectDefaultParams(gpuEffectId)
        handleAddAdjustmentLayer([
          { type: 'gpu-effect', gpuEffectType: gpuEffectId, params: defaults },
        ])
      }
    },
    [handleAddAdjustmentLayer],
  )

  const { gpuCategories, triggerPreviews } = useGpuEffectPreviewData()
  const [hoveredEffectKey, setHoveredEffectKey] = useState<string | null>(null)
  const [effectsSearchQuery, setEffectsSearchQuery] = useState('')
  const [quickActionHint, setQuickActionHint] = useState<string | null>(null)
  const effectsSearchInputRef = useRef<HTMLInputElement>(null)

  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const itemById = useItemsStore((s) => s.itemById)
  const selectedVideoTargets = useMemo(() => {
    const targets: VideoItem[] = []
    for (const id of selectedItemIds) {
      const item = itemById[id]
      if (item && item.type === 'video' && canHoldMotionBlur(item)) {
        targets.push(item)
      }
    }
    return targets
  }, [itemById, selectedItemIds])

  const hasSelectedVideoClip = selectedVideoTargets.length > 0
  const isTwixtorActive =
    hasSelectedVideoClip &&
    selectedVideoTargets.every((item) => item.motionBlur?.smoothSlowMotion === 'optical-flow')
  const isRsmbActive =
    hasSelectedVideoClip &&
    selectedVideoTargets.every((item) => (item.motionBlur?.shutterDegrees ?? 0) > 0)

  useEffect(() => {
    if (hasSelectedVideoClip && quickActionHint !== null) {
      setQuickActionHint(null)
    }
  }, [hasSelectedVideoClip, quickActionHint])

  const handleQuickApplyMotionBlur = useCallback(
    (mode: 'optical-flow' | 'rsmb') => {
      if (selectedVideoTargets.length === 0) {
        setQuickActionHint(
          mode === 'optical-flow'
            ? t('editor.mediaSidebar.selectVideoForTwixtor', {
                defaultValue: 'Select a video clip on the timeline to apply Twixtor / Optical Flow.',
              })
            : t('editor.mediaSidebar.selectVideoForRsmb', {
                defaultValue: 'Select a video clip on the timeline to apply RSMB / Motion Blur.',
              }),
        )
        return
      }

      setQuickActionHint(null)
      const ids = selectedVideoTargets.map((item) => item.id)
      const existing = selectedVideoTargets.find((item) => item.motionBlur !== undefined)?.motionBlur
      const isCurrentlyActive = mode === 'optical-flow' ? isTwixtorActive : isRsmbActive
      const next = computeNextMotionBlurForQuickAction(
        existing,
        mode,
        isCurrentlyActive,
        rememberedMotionBlur(ids[0]),
      )

      setMotionBlur(ids, next)
      if (!isCurrentlyActive) {
        const { rightSidebarOpen, setRightSidebarOpen, setClipInspectorTab } =
          useEditorStore.getState()
        if (!rightSidebarOpen) setRightSidebarOpen(true)
        setClipInspectorTab('effects')
      }
    },
    [isRsmbActive, isTwixtorActive, selectedVideoTargets, t],
  )

  const filteredEffects = useMemo(
    () =>
      filterEffectsCatalogue({
        query: effectsSearchQuery,
        presets: EFFECT_PRESETS,
        gpuCategories,
      }),
    [effectsSearchQuery, gpuCategories],
  )
  const textTemplatesByLayout = useMemo(() => {
    const grouped = {
      single: [] as TextStylePreset[],
      two: [] as TextStylePreset[],
      three: [] as TextStylePreset[],
    }

    for (const preset of TEXT_STYLE_PRESETS) {
      grouped[preset.layout].push(preset)
    }

    return grouped
  }, [])

  const categories = [
    { id: 'media' as const, icon: Film, label: t('editor.mediaSidebar.media') },
    { id: 'text' as const, icon: Type, label: t('editor.mediaSidebar.text') },
    { id: 'shapes' as const, icon: Pentagon, label: t('editor.mediaSidebar.shapes') },
    { id: 'effects' as const, icon: Layers, label: t('editor.mediaSidebar.effects') },
    { id: 'transitions' as const, icon: Blend, label: t('editor.mediaSidebar.transitions') },
    { id: 'lottie' as const, icon: Sticker, label: t('lottieBrowser.tabLabel') },
    { id: 'templates' as const, icon: LayoutTemplate, label: t('templates.tabLabel') },
    { id: 'transcript' as const, icon: Captions, label: t('transcript.tabLabel') },
    { id: 'ai' as const, icon: Cpu, label: t('editor.mediaSidebar.ai') },
  ]

  const shouldSuppressGeneratedItemClick = useCallback(() => {
    if (!suppressGeneratedItemClickRef.current) {
      return false
    }

    suppressGeneratedItemClickRef.current = false
    return true
  }, [])

  const handleTemplateDragStart = useCallback(
    (payload: {
      itemType: 'text' | 'shape' | 'adjustment'
      label: string
      textStylePresetId?: (typeof TEXT_STYLE_PRESETS)[number]['id']
      shapeType?: ShapeType
      shapePreset?: 'solid' | 'gradient'
      effects?: VisualEffect[]
    }) =>
      (event: React.DragEvent<HTMLButtonElement>) => {
        event.dataTransfer.effectAllowed = 'copy'
        const dragData = {
          type: 'timeline-template' as const,
          ...payload,
        }

        suppressGeneratedItemClickRef.current = true
        event.dataTransfer.setData('application/json', JSON.stringify(dragData))
        setMediaDragData(dragData)
      },
    [],
  )

  const handleTemplateDragEnd = useCallback(() => {
    clearMediaDragData()
    window.setTimeout(() => {
      suppressGeneratedItemClickRef.current = false
    }, 0)
  }, [])

  return (
    <div className="flex h-full flex-shrink-0">
      {/* Vertical Category Bar */}
      <div
        className="panel-header border-r border-border flex flex-col items-center flex-shrink-0"
        style={{ width: EDITOR_LAYOUT_CSS_VALUES.sidebarRailWidth }}
      >
        {/* Header row - aligned with content panel header */}
        <div
          className="flex items-center justify-center border-b border-border w-full"
          style={{ height: EDITOR_LAYOUT_CSS_VALUES.sidebarHeaderHeight }}
        >
          <button
            onClick={toggleLeftSidebar}
            className="rounded-lg flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-secondary/50 transition-colors"
            style={{
              width: EDITOR_LAYOUT_CSS_VALUES.sidebarHeaderButtonSize,
              height: EDITOR_LAYOUT_CSS_VALUES.sidebarHeaderButtonSize,
            }}
            data-tooltip={
              leftSidebarOpen
                ? t('editor.mediaSidebar.collapsePanel')
                : t('editor.mediaSidebar.expandPanel')
            }
            data-tooltip-side="right"
          >
            {leftSidebarOpen ? (
              <ChevronLeft className="w-3.5 h-3.5" />
            ) : (
              <ChevronRight className="w-3.5 h-3.5" />
            )}
          </button>
        </div>

        {/* Category Icons */}
        <div className="flex flex-col gap-1 py-1.5">
          {categories.map(({ id, icon: Icon, label }) => (
            <button
              key={id}
              onClick={() => {
                if (activeTab === id && leftSidebarOpen) {
                  toggleLeftSidebar()
                } else {
                  setActiveTab(id)
                  if (!leftSidebarOpen) toggleLeftSidebar()
                  if (id === 'effects') triggerPreviews()
                }
              }}
              className={`
                w-7 h-7 rounded-md flex items-center justify-center transition-[transform,background-color,color] duration-150 active:scale-95
                ${
                  activeTab === id && leftSidebarOpen
                    ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                    : 'text-muted-foreground hover:text-foreground hover:bg-secondary/50'
                }
              `}
              data-tooltip={label}
              data-tooltip-side="right"
              aria-label={label}
              data-testid={`sidebar-tab-${id}`}
            >
              <Icon className="w-4 h-4" />
            </button>
          ))}
        </div>
      </div>

      {/* Content Panel — width animated via motion for the open/close toggle.
          We intentionally animate `width` (a layout property, not the cheaper
          transform/opacity) because collapsing must reclaim layout space for the
          preview — transform can't do that. The heavy content is GPU-composited
          (translateZ below) so the clip reveal is compositor-only and does not
          repaint the subtree each frame — that's what previously churned. Close is
          a touch faster than open (exit < entrance). During a resize-drag we snap
          (duration 0) so width tracks the pointer instead of easing behind it. */}
      <motion.div
        className="panel-bg border-r border-border overflow-hidden relative"
        initial={false}
        animate={{ width: leftSidebarOpen ? sidebarWidth : 0 }}
        transition={
          isResizingRef.current || prefersReducedMotion
            ? { duration: 0 }
            : { type: 'tween', duration: leftSidebarOpen ? 0.26 : 0.2, ease: [0.32, 0.72, 0, 1] }
        }
        onAnimationComplete={() => {
          if (!leftSidebarOpen) setContentInert(true)
        }}
      >
        {/* Promote the content to its own GPU layer so the panel's width/clip
            animation reveals it without repainting the subtree each frame. The
            sidebar has no fixed-position descendants, so the containing block this
            establishes is harmless. */}
        <div
          className="h-full min-h-0 flex flex-col"
          style={{ width: sidebarWidth, transform: 'translateZ(0)' }}
          inert={contentInert}
        >
          <>
            {/* Panel Header — sits with the tab content */}
            <div
              className="flex items-center justify-between px-2.5 border-b border-border flex-shrink-0"
              style={{ height: EDITOR_LAYOUT_CSS_VALUES.sidebarHeaderHeight }}
            >
              <span className="truncate text-xs font-medium text-foreground">
                {categories.find((c) => c.id === activeTab)?.label}
              </span>
              <Button
                variant="ghost"
                size="icon"
                className="shrink-0"
                style={{
                  width: EDITOR_LAYOUT_CSS_VALUES.sidebarHeaderButtonSize,
                  height: EDITOR_LAYOUT_CSS_VALUES.sidebarHeaderButtonSize,
                }}
                onClick={toggleMediaFullColumn}
                aria-label={
                  mediaFullColumn
                    ? t('editor.propertiesSidebar.dockToPreview')
                    : t('editor.propertiesSidebar.expandFullColumn')
                }
                data-tooltip={
                  mediaFullColumn
                    ? t('editor.propertiesSidebar.dockToPreview')
                    : t('editor.propertiesSidebar.expandFullColumn')
                }
                data-tooltip-side="bottom"
              >
                {mediaFullColumn ? (
                  <ChevronUp className="w-3 h-3" />
                ) : (
                  <ChevronDown className="w-3 h-3" />
                )}
              </Button>
            </div>

            {/* Media Tab - Full Media Library */}
            <div
              className={`min-h-0 flex-1 overflow-hidden ${activeTab === 'media' ? 'block' : 'hidden'}`}
            >
              <MediaLibrary />
            </div>

            {/* Text Tab */}
            <div
              className={`min-h-0 flex-1 overflow-y-auto p-3 ${activeTab === 'text' ? 'block' : 'hidden'}`}
            >
              <div className="space-y-3">
                <div className="space-y-3">
                  <div className="text-[10px] font-medium text-muted-foreground uppercase tracking-wider">
                    {t('editor.mediaSidebar.templates')}
                  </div>
                  {TEXT_TEMPLATE_GROUPS.map((group) => {
                    const presets = textTemplatesByLayout[group.key]
                    const showAddText = group.key === 'single'

                    if (!showAddText && presets.length === 0) {
                      return null
                    }

                    return (
                      <div key={group.key} className="space-y-1.5">
                        <div className="text-[10px] font-medium text-muted-foreground uppercase tracking-wider">
                          {t(group.labelKey)}
                        </div>
                        <div className="grid grid-cols-3 gap-1.5">
                          {showAddText ? (
                            <button
                              draggable={true}
                              onDragStart={handleTemplateDragStart({
                                itemType: 'text',
                                label: DEFAULT_TEXT_TEMPLATE_LABEL,
                              })}
                              onDragEnd={handleTemplateDragEnd}
                              onClick={() => {
                                if (shouldSuppressGeneratedItemClick()) return
                                handleAddText()
                              }}
                              className="flex flex-col items-center gap-1 p-1.5 rounded-md border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                            >
                              {renderTextTemplatePreview()}
                              <span className="text-[9px] text-muted-foreground group-hover:text-foreground text-center leading-tight w-full">
                                {ADD_TEXT_TEMPLATE_LABEL}
                              </span>
                            </button>
                          ) : null}
                          {presets.map((preset) => (
                            <button
                              key={preset.id}
                              draggable={true}
                              onDragStart={handleTemplateDragStart({
                                itemType: 'text',
                                label: preset.label,
                                textStylePresetId: preset.id,
                              })}
                              onDragEnd={handleTemplateDragEnd}
                              onClick={() => {
                                if (shouldSuppressGeneratedItemClick()) return
                                handleAddText(preset.id)
                              }}
                              className={cn(
                                'flex flex-col items-center gap-1 p-1.5 rounded-md border border-border',
                                'bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50',
                                'transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group',
                              )}
                            >
                              {renderTextTemplatePreview(preset)}
                              <span className="text-[9px] text-muted-foreground group-hover:text-foreground text-center leading-tight w-full">
                                {preset.label}
                              </span>
                            </button>
                          ))}
                        </div>
                      </div>
                    )
                  })}
                </div>
              </div>
            </div>

            {/* Shapes Tab */}
            <div
              className={`min-h-0 flex-1 overflow-y-auto p-3 ${activeTab === 'shapes' ? 'block' : 'hidden'}`}
            >
              <div className="grid grid-cols-3 gap-1.5">
                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.solidColor'),
                    shapeType: 'rectangle',
                    shapePreset: 'solid',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('rectangle', 'solid')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-[#2d2d2d] shadow-inner group-hover:border-primary/50" />
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.solidColor')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.gradient'),
                    shapeType: 'rectangle',
                    shapePreset: 'gradient',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('rectangle', 'gradient')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-gradient-to-r from-blue-500 to-violet-500 shadow-inner group-hover:border-primary/50" />
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.gradient')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typeRectangle'),
                    shapeType: 'rectangle',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('rectangle')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Square className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typeRectangle')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typeCircle'),
                    shapeType: 'circle',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('circle')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Circle className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typeCircle')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typeTriangle'),
                    shapeType: 'triangle',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('triangle')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Triangle className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typeTriangle')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typeEllipse'),
                    shapeType: 'ellipse',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('ellipse')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Circle className="w-3.5 h-2.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typeEllipse')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typeStar'),
                    shapeType: 'star',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('star')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Star className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typeStar')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typePolygon'),
                    shapeType: 'polygon',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('polygon')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Hexagon className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typePolygon')}
                  </span>
                </button>

                <button
                  draggable={true}
                  onDragStart={handleTemplateDragStart({
                    itemType: 'shape',
                    label: t('editor.shapeSection.typeHeart'),
                    shapeType: 'heart',
                  })}
                  onDragEnd={handleTemplateDragEnd}
                  onClick={() => {
                    if (shouldSuppressGeneratedItemClick()) return
                    handleAddShape('heart')
                  }}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Heart className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.shapeSection.typeHeart')}
                  </span>
                </button>

                <button
                  onClick={() => useMaskEditorStore.getState().startShapePenMode()}
                  className="flex flex-col items-center justify-center gap-1 p-2 rounded-lg border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                  title={t('editor.mediaSidebar.penToolHint')}
                >
                  <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70">
                    <Pen className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                  </div>
                  <span className="text-[9px] text-muted-foreground group-hover:text-foreground">
                    {t('editor.mediaSidebar.pen')}
                  </span>
                </button>
              </div>
            </div>

            {/* Effects Tab */}
            <div
              className={`min-h-0 flex-1 overflow-y-auto p-2.5 ${activeTab === 'effects' ? 'block' : 'hidden'}`}
            >
              <div className="space-y-2.5">
                {/* Instant Effects & Presets Search */}
                <div className="relative">
                  <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
                  <input
                    ref={effectsSearchInputRef}
                    type="text"
                    data-testid="effects-search-input"
                    value={effectsSearchQuery}
                    onChange={(e) => setEffectsSearchQuery(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Escape' && effectsSearchQuery) {
                        e.stopPropagation()
                        setEffectsSearchQuery('')
                      }
                    }}
                    placeholder={t('editor.mediaSidebar.effectsSearchPlaceholder', {
                      defaultValue: 'Search Effects & Presets (Twixtor, RSMB, Blur...)',
                    })}
                    className="h-7 w-full rounded-md border border-input bg-secondary/60 pl-7 pr-7 text-xs text-foreground placeholder:text-muted-foreground focus:border-sky-400 focus:outline-none"
                  />
                  {effectsSearchQuery.length > 0 && (
                    <button
                      type="button"
                      data-testid="effects-search-clear"
                      aria-label={t('editor.mediaSidebar.clearSearch', { defaultValue: 'Clear search' })}
                      onClick={() => {
                        setEffectsSearchQuery('')
                        effectsSearchInputRef.current?.focus()
                      }}
                      className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground hover:text-foreground"
                    >
                      <X className="h-3 w-3" />
                    </button>
                  )}
                </div>

                {/* AE Quick Actions */}
                {filteredEffects.quickActions.length > 0 && (
                  <div className="space-y-1.5">
                    {filteredEffects.quickActions.includes('adjustment-layer') && (
                      <button
                        draggable={true}
                        onDragStart={handleTemplateDragStart({
                          itemType: 'adjustment',
                          label: t('editor.mediaSidebar.adjustmentLayer'),
                        })}
                        onDragEnd={handleTemplateDragEnd}
                        onClick={() => {
                          if (shouldSuppressGeneratedItemClick()) return
                          handleAddAdjustmentLayer()
                        }}
                        className="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-md border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                      >
                        <div className="w-7 h-7 rounded border border-border bg-secondary/50 flex items-center justify-center group-hover:bg-secondary/70 flex-shrink-0">
                          <Layers className="w-3.5 h-3.5 text-muted-foreground group-hover:text-foreground" />
                        </div>
                        <div className="text-left min-w-0">
                          <div className="text-xs text-muted-foreground group-hover:text-foreground truncate">
                            {t('editor.mediaSidebar.blankAdjustmentLayer')}
                          </div>
                        </div>
                      </button>
                    )}

                    {filteredEffects.quickActions.includes('twixtor-optical-flow') && (
                      <button
                        type="button"
                        data-testid="effects-quick-apply-twixtor"
                        aria-disabled={!hasSelectedVideoClip}
                        aria-pressed={isTwixtorActive}
                        onClick={() => handleQuickApplyMotionBlur('optical-flow')}
                        className={cn(
                          'w-full flex items-center justify-between gap-2 px-2.5 py-2 rounded-md border transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group text-left',
                          hasSelectedVideoClip
                            ? 'border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50'
                            : 'border-border/60 bg-secondary/15 opacity-75 hover:opacity-95',
                        )}
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          <div className="w-7 h-7 rounded border border-border bg-secondary flex items-center justify-center flex-shrink-0">
                            <Gauge className="w-3.5 h-3.5 text-muted-foreground" />
                          </div>
                          <div className="min-w-0">
                            <div className="text-xs font-medium text-foreground truncate">
                              {t('editor.mediaSidebar.twixtorQuickApply', {
                                defaultValue: 'Twixtor / Optical Flow',
                              })}
                            </div>
                            <div className="text-[10px] text-muted-foreground truncate">
                              {hasSelectedVideoClip
                                ? t('editor.mediaSidebar.twixtorSubtitle', {
                                    defaultValue: 'Smooth Slow-Mo on selected clip',
                                  })
                                : t('editor.mediaSidebar.selectVideoClipHint', {
                                    defaultValue: 'Select a video clip to apply',
                                  })}
                            </div>
                          </div>
                        </div>
                        {isTwixtorActive && (
                          <span className="shrink-0 rounded bg-primary/15 px-1.5 py-0.5 text-[9px] font-medium text-primary">
                            {t('editor.mediaSidebar.active', { defaultValue: 'Active' })}
                          </span>
                        )}
                      </button>
                    )}

                    {filteredEffects.quickActions.includes('rsmb-motion-blur') && (
                      <button
                        type="button"
                        data-testid="effects-quick-apply-rsmb"
                        aria-disabled={!hasSelectedVideoClip}
                        aria-pressed={isRsmbActive}
                        onClick={() => handleQuickApplyMotionBlur('rsmb')}
                        className={cn(
                          'w-full flex items-center justify-between gap-2 px-2.5 py-2 rounded-md border transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group text-left',
                          hasSelectedVideoClip
                            ? 'border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50'
                            : 'border-border/60 bg-secondary/15 opacity-75 hover:opacity-95',
                        )}
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          <div className="w-7 h-7 rounded border border-border bg-secondary flex items-center justify-center flex-shrink-0">
                            <Wind className="w-3.5 h-3.5 text-muted-foreground" />
                          </div>
                          <div className="min-w-0">
                            <div className="text-xs font-medium text-foreground truncate">
                              {t('editor.mediaSidebar.rsmbQuickApply', {
                                defaultValue: 'RSMB / Vector Motion Blur',
                              })}
                            </div>
                            <div className="text-[10px] text-muted-foreground truncate">
                              {hasSelectedVideoClip
                                ? t('editor.mediaSidebar.rsmbSubtitle', {
                                    defaultValue: '180° shutter on selected clip',
                                  })
                                : t('editor.mediaSidebar.selectVideoClipHint', {
                                    defaultValue: 'Select a video clip to apply',
                                  })}
                            </div>
                          </div>
                        </div>
                        {isRsmbActive && (
                          <span className="shrink-0 rounded bg-primary/15 px-1.5 py-0.5 text-[9px] font-medium text-primary">
                            {t('editor.mediaSidebar.active', { defaultValue: 'Active' })}
                          </span>
                        )}
                      </button>
                    )}

                    {quickActionHint && (
                      <div
                        data-testid="effects-quick-action-hint"
                        role="status"
                        className="rounded border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-[10px] text-amber-300"
                      >
                        {quickActionHint}
                      </div>
                    )}
                  </div>
                )}

                {/* Presets */}
                {filteredEffects.presets.length > 0 && (
                  <div>
                    <div className="text-[10px] font-medium text-muted-foreground uppercase tracking-wider mb-1.5">
                      {t('editor.mediaSidebar.presets')}
                    </div>
                    <div className="grid grid-cols-3 gap-1.5">
                      {filteredEffects.presets.map((preset) => (
                        <button
                          key={preset.id}
                          draggable={true}
                          onDragStart={handleTemplateDragStart({
                            itemType: 'adjustment',
                            label: preset.name,
                            effects: preset.effects,
                          })}
                          onDragEnd={handleTemplateDragEnd}
                          onMouseEnter={() => setHoveredEffectKey(`preset:${preset.id}`)}
                          onMouseLeave={() =>
                            setHoveredEffectKey((k) => (k === `preset:${preset.id}` ? null : k))
                          }
                          onClick={() => {
                            if (shouldSuppressGeneratedItemClick()) return
                            handleAddPreset(preset.id)
                          }}
                          className="flex flex-col items-center gap-1 p-1.5 rounded-md border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                        >
                          <EffectThumbnail
                            effects={preset.effects}
                            active={hoveredEffectKey === `preset:${preset.id}`}
                            className="w-full aspect-video rounded-sm"
                          />
                          <span className="text-[9px] text-muted-foreground group-hover:text-foreground text-center leading-tight">
                            {preset.name}
                          </span>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {/* GPU Effects by Category */}
                {filteredEffects.gpuCategories.map(({ category, effects: catEffects }) => (
                  <div key={category}>
                    <div className="text-[10px] font-medium text-muted-foreground uppercase tracking-wider mb-1.5">
                      {category}
                    </div>
                    <div className="grid grid-cols-3 gap-1.5">
                      {catEffects.map((def) => (
                        <button
                          key={def.id}
                          draggable={true}
                          onDragStart={handleTemplateDragStart({
                            itemType: 'adjustment',
                            label: getEffectDefinitionName(t, def),
                            effects: [
                              {
                                type: 'gpu-effect',
                                gpuEffectType: def.id,
                                params: getGpuEffectDefaultParams(def.id),
                              },
                            ],
                          })}
                          onDragEnd={handleTemplateDragEnd}
                          onMouseEnter={() => setHoveredEffectKey(def.id)}
                          onMouseLeave={() => setHoveredEffectKey((k) => (k === def.id ? null : k))}
                          onClick={() => {
                            if (shouldSuppressGeneratedItemClick()) return
                            handleAddGpuEffect(def.id)
                          }}
                          className="flex flex-col items-center gap-1 p-1.5 rounded-md border border-border bg-secondary/30 hover:bg-secondary/50 hover:border-primary/50 transition-[transform,background-color,border-color,color] duration-150 active:scale-[0.98] group"
                        >
                          <EffectThumbnail
                            effectId={def.id}
                            active={hoveredEffectKey === def.id}
                            className="w-full aspect-video rounded-sm"
                          />
                          <span className="text-[9px] text-muted-foreground group-hover:text-foreground text-center leading-tight truncate w-full">
                            {getEffectDefinitionName(t, def)}
                          </span>
                        </button>
                      ))}
                    </div>
                  </div>
                ))}

                {/* Empty Search State */}
                {filteredEffects.totalMatches === 0 && (
                  <div className="py-6 text-center space-y-2">
                    <div className="text-xs text-muted-foreground">
                      {t('editor.mediaSidebar.noEffectsFound', {
                        query: effectsSearchQuery.trim(),
                        defaultValue: 'No effects or presets matching "{{query}}"',
                      })}
                    </div>
                    <button
                      type="button"
                      onClick={() => {
                        setEffectsSearchQuery('')
                        effectsSearchInputRef.current?.focus()
                      }}
                      className="text-xs text-primary hover:underline"
                    >
                      {t('editor.mediaSidebar.clearSearch', { defaultValue: 'Clear search' })}
                    </button>
                  </div>
                )}
              </div>
            </div>

            {/* Transitions Tab */}
            <div
              className={`min-h-0 flex-1 overflow-hidden ${activeTab === 'transitions' ? 'block' : 'hidden'}`}
            >
              {activeTab === 'transitions' && <TransitionsPanel />}
            </div>

            {/* Lottie Browser Tab */}
            <div
              className={`min-h-0 flex-1 overflow-hidden ${activeTab === 'lottie' ? 'block' : 'hidden'}`}
            >
              {lottieTabActivated && <LottieBrowserPanel />}
            </div>

            {/* Templates Tab */}
            <div
              className={`min-h-0 flex-1 overflow-hidden ${activeTab === 'templates' ? 'block' : 'hidden'}`}
            >
              {activeTab === 'templates' && <TemplateBrowserPanel />}
            </div>

            {/* Transcript Tab */}
            <div
              className={`min-h-0 flex-1 overflow-hidden ${activeTab === 'transcript' ? 'block' : 'hidden'}`}
            >
              {activeTab === 'transcript' && (
                <Suspense fallback={null}>
                  <LazyTranscriptEditorPanel active />
                </Suspense>
              )}
            </div>

            {/* AI Tab */}
            <div
              className={`min-h-0 flex-1 overflow-hidden ${activeTab === 'ai' ? 'block' : 'hidden'}`}
            >
              {aiTabActivated && (
                <Suspense fallback={null}>
                  <LazyAiPanel />
                </Suspense>
              )}
            </div>
          </>
        </div>
        {/* Resize Handle */}
        {leftSidebarOpen && (
          <div
            data-resize-handle
            onMouseDown={handleResizeStart}
            className="absolute top-0 right-0 w-1 h-full cursor-col-resize hover:bg-primary/50 active:bg-primary/50 transition-colors z-10"
          />
        )}
      </motion.div>
    </div>
  )
})
