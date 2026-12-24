type UnitRgb = readonly [number, number, number, ...number[]]

/** `#rrggbb` of a colour whose channels go from 0 to 1. */
export function rgbUnitToHex(color: UnitRgb): string {
  const byte = (channel: number) =>
    Math.round(Math.max(0, Math.min(1, channel)) * 255)
      .toString(16)
      .padStart(2, '0')
  return `#${byte(color[0])}${byte(color[1])}${byte(color[2])}`
}

/** Channels from 0 to 1 of `#rgb` or `#rrggbb`. Anything else is white. */
export function hexToRgbUnit(hex: string): [number, number, number] {
  const digits = hex.trim().replace(/^#/, '')
  const full = digits.length === 3 ? digits.replace(/./g, '$&$&') : digits
  if (!/^[0-9a-f]{6}$/i.test(full)) return [1, 1, 1]
  const channel = (at: number) => Number.parseInt(full.slice(at, at + 2), 16) / 255
  return [channel(0), channel(2), channel(4)]
}
