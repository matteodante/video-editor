type MixedValue<T> = T | 'mixed'

const NUMERIC_TOLERANCE = 0.01

export function demixValue<T>(value: T | 'mixed', fallback: T): T {
  return value === 'mixed' ? fallback : value
}

export function getMixedValue<TItem, TValue>(
  items: TItem[],
  getter: (item: TItem) => TValue | undefined,
  defaultValue: TValue,
): MixedValue<TValue> {
  if (items.length === 0) return defaultValue

  const values = items.map((item) => getter(item) ?? defaultValue)
  const firstValue = values[0]!

  const areEqual = values.every((v) => {
    if (typeof v === 'number' && typeof firstValue === 'number') {
      return Math.abs(v - firstValue) < NUMERIC_TOLERANCE
    }
    return v === firstValue
  })

  return areEqual ? firstValue : 'mixed'
}
