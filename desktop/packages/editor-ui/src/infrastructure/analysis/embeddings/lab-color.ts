export interface LabColor {
  l: number
  a: number
  b: number
}

const REF_X = 0.95047
const REF_Y = 1.0
const REF_Z = 1.08883

function sRgbCompand(v: number): number {
  const normalized = v / 255
  return normalized <= 0.04045 ? normalized / 12.92 : Math.pow((normalized + 0.055) / 1.055, 2.4)
}

function labFTransform(t: number): number {
  const epsilon = 216 / 24389
  const kappa = 24389 / 27
  return t > epsilon ? Math.cbrt(t) : (kappa * t + 16) / 116
}

export function rgbToLab(r: number, g: number, b: number): LabColor {
  const rLin = sRgbCompand(r)
  const gLin = sRgbCompand(g)
  const bLin = sRgbCompand(b)

  const x = rLin * 0.4124564 + gLin * 0.3575761 + bLin * 0.1804375
  const y = rLin * 0.2126729 + gLin * 0.7151522 + bLin * 0.072175
  const z = rLin * 0.0193339 + gLin * 0.119192 + bLin * 0.9503041

  const fx = labFTransform(x / REF_X)
  const fy = labFTransform(y / REF_Y)
  const fz = labFTransform(z / REF_Z)

  return {
    l: 116 * fy - 16,
    a: 500 * (fx - fy),
    b: 200 * (fy - fz),
  }
}

export function deltaE76(a: LabColor, b: LabColor): number {
  const dL = a.l - b.l
  const dA = a.a - b.a
  const dB = a.b - b.b
  return Math.sqrt(dL * dL + dA * dA + dB * dB)
}

export function deltaE2000(c1: LabColor, c2: LabColor): number {
  const { l: l1, a: a1, b: b1 } = c1
  const { l: l2, a: a2, b: b2 } = c2

  const avgL = (l1 + l2) / 2
  const c1ab = Math.sqrt(a1 * a1 + b1 * b1)
  const c2ab = Math.sqrt(a2 * a2 + b2 * b2)
  const avgC = (c1ab + c2ab) / 2

  const g = 0.5 * (1 - Math.sqrt(Math.pow(avgC, 7) / (Math.pow(avgC, 7) + Math.pow(25, 7))))
  const a1p = a1 * (1 + g)
  const a2p = a2 * (1 + g)

  const c1p = Math.sqrt(a1p * a1p + b1 * b1)
  const c2p = Math.sqrt(a2p * a2p + b2 * b2)
  const avgCp = (c1p + c2p) / 2

  const h1p = Math.atan2(b1, a1p) >= 0 ? Math.atan2(b1, a1p) : Math.atan2(b1, a1p) + 2 * Math.PI
  const h2p = Math.atan2(b2, a2p) >= 0 ? Math.atan2(b2, a2p) : Math.atan2(b2, a2p) + 2 * Math.PI

  const dHp = (() => {
    if (c1p * c2p === 0) return 0
    const diff = h2p - h1p
    if (Math.abs(diff) <= Math.PI) return diff
    return diff > Math.PI ? diff - 2 * Math.PI : diff + 2 * Math.PI
  })()

  const dLp = l2 - l1
  const dCp = c2p - c1p
  const dHpFinal = 2 * Math.sqrt(c1p * c2p) * Math.sin(dHp / 2)

  const avgHp = (() => {
    if (c1p * c2p === 0) return h1p + h2p
    if (Math.abs(h1p - h2p) <= Math.PI) return (h1p + h2p) / 2
    return h1p + h2p < 2 * Math.PI ? (h1p + h2p + 2 * Math.PI) / 2 : (h1p + h2p - 2 * Math.PI) / 2
  })()

  const t =
    1 -
    0.17 * Math.cos(avgHp - Math.PI / 6) +
    0.24 * Math.cos(2 * avgHp) +
    0.32 * Math.cos(3 * avgHp + Math.PI / 30) -
    0.2 * Math.cos(4 * avgHp - (63 * Math.PI) / 180)

  const sl = 1 + (0.015 * Math.pow(avgL - 50, 2)) / Math.sqrt(20 + Math.pow(avgL - 50, 2))
  const sc = 1 + 0.045 * avgCp
  const sh = 1 + 0.015 * avgCp * t

  const dTheta =
    ((30 * Math.PI) / 180) * Math.exp(-Math.pow(((avgHp * 180) / Math.PI - 275) / 25, 2))
  const rc = 2 * Math.sqrt(Math.pow(avgCp, 7) / (Math.pow(avgCp, 7) + Math.pow(25, 7)))
  const rt = -rc * Math.sin(2 * dTheta)

  return Math.sqrt(
    Math.pow(dLp / sl, 2) +
      Math.pow(dCp / sc, 2) +
      Math.pow(dHpFinal / sh, 2) +
      rt * (dCp / sc) * (dHpFinal / sh),
  )
}
