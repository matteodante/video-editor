/**
 * The colour profile, look and stabilization methods of `studio.clips`: generic color profile & look live in core
 * `@editor/ui`, while Gyroflow stabilization delegates to `extensions.sdk`.
 */

import type { TimelineItem, VideoItem } from '@/types/timeline'
import type { ColorProfileId } from '@/studio/color/types'
import { updateClipsTogether } from '@/studio/presets/batch-update'
import { clipLookFrom } from '@/studio/looks/clip-look'
import { useLooksStore } from '@/studio/looks/store'
import { DEFAULT_LOOK_INTENSITY } from '@/studio/looks/types'
import { getEditorExtensions } from '@/extensions'
import { requireClip } from '../context'
import { invalidArgumentError, studioError } from '../errors'
import { transaction } from '../transaction'
import type {
  ClipId,
  ClipLookInfo,
  ClipLookRequest,
  ClipStabilization,
  ColorProfile,
  StabilizationPatch,
} from '../types'

const PROFILES: readonly ColorProfile[] = ['dlog-m', 'dlog', 'none']

function requireVideoClip(id: ClipId, method: string): VideoItem {
  const item: TimelineItem = requireClip(id, method, 'id')
  if (item.type === 'video') return item
  throw studioError({
    code: 'UNSUPPORTED',
    method,
    message: `a clip of kind "${item.type}" has no such setting`,
    entity: { kind: 'clip', id },
    hint: 'Colour profile, look and stabilization are for video clips.',
  })
}

export function getColorProfile(id: ClipId): ColorProfile | null {
  return requireVideoClip(id, 'clips.getColorProfile').inputColor ?? null
}

export function setColorProfile(id: ClipId, profile: ColorProfile | null): void {
  requireVideoClip(id, 'clips.setColorProfile')
  if (profile !== null && !PROFILES.includes(profile)) {
    throw invalidArgumentError({
      method: 'clips.setColorProfile',
      argument: 'profile',
      expectation: 'null, "dlog-m", "dlog" or "none"',
      value: profile,
      valid: PROFILES,
    })
  }
  transaction('CLIPS_SET_COLOR_PROFILE', () =>
    updateClipsTogether('SET_COLOR_PROFILE', [
      { id, updates: { inputColor: (profile ?? undefined) as ColorProfileId | undefined } },
    ]),
  )
}

export function getLook(id: ClipId): ClipLookInfo | null {
  const look = requireVideoClip(id, 'clips.getLook').look
  return look ? { id: look.id, intensity: look.intensity } : null
}

export async function setLook(id: ClipId, look: ClipLookRequest | null): Promise<void> {
  const method = 'clips.setLook'
  requireVideoClip(id, method)
  if (look === null) {
    transaction('CLIPS_SET_LOOK', () =>
      updateClipsTogether('SET_LOOK', [{ id, updates: { look: undefined } }]),
    )
    return
  }
  const shape = typeof look === 'object' && !Array.isArray(look) ? look : undefined
  const lookId = shape?.id
  if (typeof lookId !== 'string' || lookId.length === 0) {
    throw invalidArgumentError({
      method,
      argument: 'look',
      expectation: 'null, or an object with the id of a look of the library',
      value: look,
      validSource: 'studio.looks.list()',
    })
  }
  const intensity = shape?.intensity ?? DEFAULT_LOOK_INTENSITY
  if (
    typeof intensity !== 'number' ||
    !Number.isFinite(intensity) ||
    intensity < 0 ||
    intensity > 1
  ) {
    throw invalidArgumentError({
      method,
      argument: 'look.intensity',
      expectation: 'a number from 0 to 1',
      value: shape?.intensity,
    })
  }
  await useLooksStore.getState().load()
  requireVideoClip(id, method)
  const library = useLooksStore.getState()
  if (library.status !== 'ready') {
    throw studioError({
      code: 'INTERNAL',
      method,
      argument: 'look',
      message: 'the looks library could not be read from the workspace',
      hint: 'Open a workspace folder in the app; the library lives in it.',
    })
  }
  const entry = library.looks.find((candidate) => candidate.id === lookId)
  if (!entry) {
    throw invalidArgumentError({
      method,
      argument: 'look.id',
      expectation: 'the id of a look of the library',
      value: lookId,
      valid: library.looks.map((candidate) => candidate.id),
      validSource: 'studio.looks.list()',
    })
  }
  const stored = await clipLookFrom(entry, intensity).catch(() => {
    throw studioError({
      code: 'INTERNAL',
      method,
      argument: 'look',
      message: `the table file of the look "${entry.name}" could not be read from the workspace`,
      hint: 'Import the look again in the looks library.',
    })
  })
  requireVideoClip(id, method)
  transaction('CLIPS_SET_LOOK', () =>
    updateClipsTogether('SET_LOOK', [{ id, updates: { look: stored } }]),
  )
}

export function getStabilization(id: ClipId): ClipStabilization | null {
  const ext = getEditorExtensions().sdk?.getStabilization
  if (ext) return ext(id) as ClipStabilization | null
  const stored = requireVideoClip(id, 'clips.getStabilization').stabilization
  if (!stored) return null
  return {
    enabled: stored.enabled,
    method: stored.method,
    params: { ...stored.params },
    fov: stored.fov,
    horizonLockPercent: stored.horizonLockPercent,
    horizonLockRoll: stored.horizonLockRoll,
    adaptiveZoomSeconds: stored.adaptiveZoomSeconds,
    framingX: stored.framingX ?? 0,
    framingY: stored.framingY ?? 0,
    keepFullFrame: stored.keepFullFrame === true,
  }
}

export async function setStabilization(
  id: ClipId,
  patch: StabilizationPatch | null,
): Promise<void> {
  const ext = getEditorExtensions().sdk?.setStabilization
  if (!ext) {
    throw studioError({
      code: 'UNSUPPORTED',
      method: 'clips.setStabilization',
      message: 'stabilization is not enabled in this build',
    })
  }
  await ext(id, patch)
}
