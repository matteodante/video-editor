import type { Rgb } from './types'

export interface Chromaticity {
  readonly x: number
  readonly y: number
}

export type Matrix3 = readonly [
  number,
  number,
  number,
  number,
  number,
  number,
  number,
  number,
  number,
]

export const D_GAMUT_PRIMARIES = {
  red: { x: 0.71, y: 0.31 },
  green: { x: 0.21, y: 0.88 },
  blue: { x: 0.09, y: -0.08 },
} as const satisfies Record<'red' | 'green' | 'blue', Chromaticity>

export const D65: Chromaticity = { x: 0.3127, y: 0.329 }

export const D_GAMUT_TO_REC709 = [
  1.6746, -0.5797, -0.0949, -0.0981, 1.334, -0.2359, -0.041, -0.243, 1.284,
] as const satisfies Matrix3

export const DLOG_M_TO_REC709 = [
  1.3312, -0.3467, 0.0155, -0.0811, 1.1176, -0.0365, -0.0577, -0.3179, 1.3756,
] as const satisfies Matrix3

export function applyMatrix(matrix: Matrix3, rgb: Rgb): Rgb {
  return [
    matrix[0] * rgb[0] + matrix[1] * rgb[1] + matrix[2] * rgb[2],
    matrix[3] * rgb[0] + matrix[4] * rgb[1] + matrix[5] * rgb[2],
    matrix[6] * rgb[0] + matrix[7] * rgb[1] + matrix[8] * rgb[2],
  ]
}
