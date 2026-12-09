import type { TransitionCategory } from '@/types/transition'

export interface GpuTransitionDefinition {
  id: string
  name: string
  category: TransitionCategory
  shader: string
  entryPoint: string
  uniformSize: number
  hasDirection: boolean
  directions?: string[]
  packUniforms: (
    progress: number,
    width: number,
    height: number,
    direction: number,
    properties?: Record<string, unknown>,
  ) => Float32Array
}
