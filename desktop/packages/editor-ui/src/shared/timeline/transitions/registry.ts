import type {
  TransitionDefinition,
  WipeDirection,
  SlideDirection,
  FlipDirection,
} from '@/types/transition'
import { createLogger } from '@/shared/logging/logger'

const log = createLogger('TransitionRegistry')

export interface TransitionRenderer {
  renderCanvas?(
    ctx: OffscreenCanvasRenderingContext2D,
    leftCanvas: OffscreenCanvas,
    rightCanvas: OffscreenCanvas,
    progress: number,
    direction?: WipeDirection | SlideDirection | FlipDirection,
    canvas?: { width: number; height: number },
    properties?: Record<string, unknown>,
  ): void

  gpuTransitionId?: string
}

interface TransitionRegistryEntry {
  definition: TransitionDefinition
  renderer: TransitionRenderer
}

export class TransitionRegistry {
  private entries: Map<string, TransitionRegistryEntry> = new Map()

  register(id: string, definition: TransitionDefinition, renderer: TransitionRenderer): void {
    if (this.entries.has(id)) {
      log.warn(`Transition "${id}" is being overwritten`)
    }
    this.entries.set(id, { definition, renderer })
  }

  unregister(id: string): boolean {
    return this.entries.delete(id)
  }

  getRenderer(id: string): TransitionRenderer | undefined {
    return this.entries.get(id)?.renderer
  }

  getDefinition(id: string): TransitionDefinition | undefined {
    return this.entries.get(id)?.definition
  }

  has(id: string): boolean {
    return this.entries.has(id)
  }

  getDefinitions(): TransitionDefinition[] {
    return Array.from(this.entries.values()).map((e) => e.definition)
  }

  getIds(): string[] {
    return Array.from(this.entries.keys())
  }

  get size(): number {
    return this.entries.size
  }
}

export const transitionRegistry = new TransitionRegistry()
