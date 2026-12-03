import type { KeyframeMeta } from './dopesheet-types'

export interface DopesheetSelectedFrameSummary {
  hasSelection: boolean
  hasMixedFrames: boolean
  localFrame: number | null
  globalFrame: number | null
}

export function collectSelectedFrames(
  selectedKeyframeIds: Set<string>,
  keyframeMetaById: Map<string, KeyframeMeta>,
): number[] {
  const frames: number[] = []
  for (const keyframeId of selectedKeyframeIds) {
    const meta = keyframeMetaById.get(keyframeId)
    if (meta) {
      frames.push(meta.keyframe.frame)
    }
  }
  return frames
}

export function buildSelectedFrameSummary(
  selectedFrames: number[],
  globalFrame: number | null,
  currentFrame: number,
): DopesheetSelectedFrameSummary {
  const firstFrame = selectedFrames[0] ?? null
  const hasMixedFrames = selectedFrames.some((frame) => frame !== firstFrame)
  const isSingleFrame = !hasMixedFrames && firstFrame !== null
  const frameOffset = globalFrame === null ? null : globalFrame - currentFrame

  return {
    hasSelection: selectedFrames.length > 0,
    hasMixedFrames,
    localFrame: isSingleFrame ? firstFrame : null,
    globalFrame: isSingleFrame && frameOffset !== null ? firstFrame + frameOffset : null,
  }
}
