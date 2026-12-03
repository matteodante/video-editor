export const FEATURE_SWITCHES = {
  shadowRemovalClean: true,
  looks: true,
  stabilization: true,
  colorPresets: true,
  motionBlur: true,
} as const

export type FeatureSwitchId = keyof typeof FEATURE_SWITCHES

const overrides: Partial<Record<FeatureSwitchId, boolean>> = {}

export function setFeatureOverride(id: FeatureSwitchId, shown: boolean | undefined): void {
  if (shown === undefined) delete overrides[id]
  else overrides[id] = shown
}

export function isFeatureShown(id: FeatureSwitchId): boolean {
  return overrides[id] ?? FEATURE_SWITCHES[id]
}
