import type { SceneCut } from '@/_legacy/infrastructure/analysis/scene-detection-types'
import { createLogger } from '@/shared/logging/logger'

import { writeAiOutput, deleteAiOutput } from './ai-outputs'
import type { ScenesPayload, SceneCutPayload } from './ai-outputs'

const logger = createLogger('WorkspaceFS:Scenes')

export interface SavedScenes {
  method: 'histogram' | 'adaptive'
  detectorVersion: number
  sampleIntervalMs?: number
  verificationModel?: string
  cuts: SceneCut[]
}

interface SaveScenesInput extends SavedScenes {
  mediaId: string
  service: string
  model: string
}

function cutsToPayload(cuts: SceneCut[]): SceneCutPayload[] {
  return cuts.map((cut) => ({
    time: cut.time,
    score: cut.score,
    confidence: cut.confidence,
    type: cut.type,
    metrics: cut.metrics,
    verified: cut.verified,
  }))
}

export async function saveScenes(input: SaveScenesInput): Promise<SavedScenes> {
  try {
    const payload: ScenesPayload = {
      method: input.method,
      detectorVersion: input.detectorVersion,
      sampleIntervalMs: input.sampleIntervalMs,
      verificationModel: input.verificationModel,
      cuts: cutsToPayload(input.cuts),
    }
    await writeAiOutput({
      mediaId: input.mediaId,
      kind: 'scenes',
      service: input.service,
      model: input.model,
      params: {
        method: input.method,
        detectorVersion: input.detectorVersion,
        sampleIntervalMs: input.sampleIntervalMs ?? null,
        verificationModel: input.verificationModel ?? null,
      },
      data: payload,
    })
    return {
      method: input.method,
      detectorVersion: input.detectorVersion,
      sampleIntervalMs: input.sampleIntervalMs,
      verificationModel: input.verificationModel,
      cuts: input.cuts,
    }
  } catch (error) {
    logger.error(`saveScenes(${input.mediaId}) failed`, error)
    throw new Error(`Failed to save scenes: ${input.mediaId}`)
  }
}

export async function deleteScenes(mediaId: string): Promise<void> {
  try {
    await deleteAiOutput(mediaId, 'scenes')
  } catch (error) {
    logger.error(`deleteScenes(${mediaId}) failed`, error)
    throw new Error(`Failed to delete scenes: ${mediaId}`)
  }
}
