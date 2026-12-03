export type ShutterDegrees = number

export interface MotionBlurSettings {
  shutterDegrees: ShutterDegrees
  smoothSlowMotion?: SmoothSlowMotion
  flowDetail?: FlowDetail
  flowEdges?: FlowEdges
}

export type SmoothSlowMotion = 'blend' | 'optical-flow'

export type FlowDetail = 'normal' | 'high'

export type FlowEdges = 'mix' | 'nearest'
