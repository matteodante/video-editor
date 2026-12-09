interface StorageEnvironment {
  brave: boolean
  brands: string | null
  userAgent: string | null
}

type NavigatorWithHints = Navigator & {
  brave?: unknown
  userAgentData?: { brands?: Array<{ brand: string; version: string }> }
}

export function describeStorageEnvironment(): StorageEnvironment {
  if (typeof navigator === 'undefined') {
    return { brave: false, brands: null, userAgent: null }
  }
  const nav = navigator as NavigatorWithHints
  const brands = nav.userAgentData?.brands
  return {
    brave: 'brave' in nav,
    brands: brands?.map((entry) => `${entry.brand} ${entry.version}`).join('; ') ?? null,
    userAgent: nav.userAgent || null,
  }
}
