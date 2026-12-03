import type { VerificationModel } from './verification/registry'

export const SCENE_DETECTOR_VERSION = 2

export type SceneDetectionMethod = 'histogram' | 'adaptive'

export interface AdaptiveSceneCutMetrics {
  kind: 'adaptive'
  contentScore: number
  adaptiveRatio: number
  hueDelta: number
  saturationDelta: number
  lumaDelta: number
  returnScore?: number
}

export interface HistogramSceneCutMetrics {
  kind: 'histogram'
  histogramDistance: number
}

export type SceneCutMetrics = AdaptiveSceneCutMetrics | HistogramSceneCutMetrics

export interface SceneCut {
  time: number
  score: number
  confidence: number
  type: 'cut'
  metrics: SceneCutMetrics
  verified?: boolean
}

export type SceneDetectionStage = 'analyzing' | 'classifying' | 'loading-model' | 'verifying'

export interface SceneDetectionProgress {
  percent: number
  completed: number
  total: number
  sceneCuts: number
  stage: SceneDetectionStage
  verificationModel?: VerificationModel
}
