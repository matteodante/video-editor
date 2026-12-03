import {
  Blend,
  ArrowRight,
  ArrowLeft,
  ArrowUp,
  ArrowDown,
  Asterisk,
  Columns2,
  MoveRight,
  MoveLeft,
  MoveUp,
  MoveDown,
  FlipHorizontal,
  FlipVertical,
  Clock,
  Circle,
  Diamond,
  Eye,
  Hexagon,
  Heart,
  Pentagon,
  Plus,
  RectangleHorizontal,
  RotateCw,
  Rows3,
  Rows4,
  Square,
  Sparkles,
  Star,
  Triangle,
  Zap,
  Sun,
  Waves,
  ScanSearch,
  SplitSquareVertical,
  PanelTopOpen,
  X,
  Flame,
  Film,
  Droplet,
  Layers,
  Aperture,
  CircleDot,
  type LucideIcon,
} from 'lucide-react'
import { transitionRegistry } from '@/shared/timeline/transitions'
import type { PresentationConfig, TransitionCategory } from '@/types/transition'

export const TRANSITION_ICON_MAP: Record<string, LucideIcon> = {
  Blend,
  ArrowRight,
  ArrowLeft,
  ArrowDown,
  ArrowUp,
  Asterisk,
  Columns2,
  MoveRight,
  MoveLeft,
  MoveDown,
  MoveUp,
  FlipHorizontal,
  FlipHorizontal2: FlipHorizontal,
  FlipVertical,
  FlipVertical2: FlipVertical,
  Clock,
  Circle,
  Diamond,
  Eye,
  Hexagon,
  Heart,
  Pentagon,
  Plus,
  RectangleHorizontal,
  RotateCw,
  Rows3,
  Rows4,
  Square,
  Sparkles,
  Star,
  Triangle,
  Zap,
  Sun,
  Waves,
  ScanSearch,
  SplitSquareVertical,
  PanelTopOpen,
  X,
  Flame,
  Film,
  Droplet,
  Layers,
  Aperture,
  CircleDot,
}

export const TRANSITION_CATEGORY_INFO: Record<string, { titleKey: string }> = {
  basic: { titleKey: 'editor.transitions.category.basic' },
  dissolve: { titleKey: 'editor.transitions.category.dissolve' },
  motion: { titleKey: 'editor.transitions.category.motion' },
  wipe: { titleKey: 'editor.transitions.category.wipe' },
  slide: { titleKey: 'editor.transitions.category.slide' },
  flip: { titleKey: 'editor.transitions.category.flip' },
  mask: { titleKey: 'editor.transitions.category.mask' },
  iris: { titleKey: 'editor.transitions.category.iris' },
  shape: { titleKey: 'editor.transitions.category.shape' },
  light: { titleKey: 'editor.transitions.category.light' },
  chromatic: { titleKey: 'editor.transitions.category.chromatic' },
  custom: { titleKey: 'editor.transitions.category.custom' },
}

export const TRANSITION_CATEGORY_ORDER: TransitionCategory[] = [
  'basic',
  'dissolve',
  'motion',
  'wipe',
  'mask',
  'iris',
  'shape',
  'custom',
]

function createConfigsForDefinition(
  def: ReturnType<typeof transitionRegistry.getDefinitions>[number],
): PresentationConfig[] {
  return [
    {
      id: def.id,
      label: def.label,
      description: def.description,
      icon: def.icon,
      category: def.category,
      directions: def.hasDirection ? def.directions : undefined,
      defaultDirection: def.hasDirection ? def.directions?.[0] : undefined,
    },
  ]
}

function generateConfigsFromRegistry(): PresentationConfig[] {
  const groupedConfigs = new Map<string, PresentationConfig[]>()
  const uncategorizedConfigs: PresentationConfig[] = []
  const categoryOrder = new Set<string>(TRANSITION_CATEGORY_ORDER)

  for (const def of transitionRegistry.getDefinitions()) {
    const configs = createConfigsForDefinition(def)
    if (!categoryOrder.has(def.category)) {
      uncategorizedConfigs.push(...configs)
      continue
    }

    const existing = groupedConfigs.get(def.category) ?? []
    existing.push(...configs)
    groupedConfigs.set(def.category, existing)
  }

  return [
    ...TRANSITION_CATEGORY_ORDER.flatMap((category) => groupedConfigs.get(category) ?? []),
    ...uncategorizedConfigs,
  ]
}

let _presentationConfigs: PresentationConfig[] | null = null
let _configsByCategory: Record<string, PresentationConfig[]> | null = null
let _categoryStartIndices: Record<string, number> | null = null

function ensureInitialized(): void {
  if (_presentationConfigs) return

  _presentationConfigs = generateConfigsFromRegistry()
  _configsByCategory = {}
  _categoryStartIndices = {}

  for (const config of _presentationConfigs) {
    if (!_configsByCategory[config.category]) {
      _configsByCategory[config.category] = []
    }
    _configsByCategory[config.category]!.push(config)
  }

  let running = 0
  for (const category of TRANSITION_CATEGORY_ORDER) {
    _categoryStartIndices[category] = running
    running += _configsByCategory[category]?.length || 0
  }
}

export function getTransitionPresentationConfigs(): PresentationConfig[] {
  ensureInitialized()
  return _presentationConfigs!
}

export function getTransitionConfigsByCategory(): Record<string, PresentationConfig[]> {
  ensureInitialized()
  return _configsByCategory!
}

export function getTransitionCategoryStartIndices(): Record<string, number> {
  ensureInitialized()
  return _categoryStartIndices!
}
