export interface MaskVertex {
  position: [number, number]
  inHandle: [number, number]
  outHandle: [number, number]
  tangentMode?: 'corner' | 'smooth' | 'continuous' | 'broken'
}
