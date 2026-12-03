import { transitionRegistry } from './registry'
import {
  registerBasicTransitions,
  registerMotionTransitions,
  registerWipeTransitions,
  registerSlideTransitions,
  registerFlipTransitions,
  registerMaskTransitions,
  registerIrisTransitions,
  registerShapeTransitions,
  registerGpuTransitions,
} from './renderers'

let registered = false

export function registerBuiltinTransitions(): void {
  if (registered) return
  registered = true

  registerBasicTransitions(transitionRegistry)
  registerMotionTransitions(transitionRegistry)
  registerWipeTransitions(transitionRegistry)
  registerSlideTransitions(transitionRegistry)
  registerFlipTransitions(transitionRegistry)
  registerMaskTransitions(transitionRegistry)
  registerIrisTransitions(transitionRegistry)
  registerShapeTransitions(transitionRegistry)
  registerGpuTransitions(transitionRegistry)
}
