export interface MaskVertex {
  position: [number, number]
  inHandle: [number, number]
  outHandle: [number, number]
  tangentMode?: 'corner' | 'smooth' | 'continuous' | 'broken'
}

/**
 * How a mask combines with the masks above it on the same layer (Rust `MaskBooleanMode`).
 * Masks combine from the top track down; the first mask's mode decides the start: `subtract`
 * cuts a hole in the full layer, the other modes show the mask's inside.
 */
export const MASK_MODES = ['add', 'subtract', 'intersect', 'difference'] as const
export type MaskMode = (typeof MASK_MODES)[number]

/** Bound of the Mask Expansion slider and keyframe lane, in composition pixels, either sign. */
export const MASK_EXPANSION_LIMIT_PX = 500

/** Where a layer shows through its track matte: opaque, transparent, bright or dark matte pixels. */
export const TRACK_MATTE_MODES = ['alpha', 'alphaInverted', 'luma', 'lumaInverted'] as const
export type TrackMatteMode = (typeof TRACK_MATTE_MODES)[number]

/** Another visual layer of the same timeline or composition used as this layer's matte. */
export interface TrackMatte {
  layerId: string
  mode: TrackMatteMode
}
