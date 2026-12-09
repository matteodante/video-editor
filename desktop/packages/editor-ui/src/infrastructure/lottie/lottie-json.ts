export function parseLottieJsonObject(json: unknown): Record<string, unknown> | null {
  if (typeof json === 'string') {
    try {
      return JSON.parse(json) as Record<string, unknown>
    } catch {
      return null
    }
  }
  return json && typeof json === 'object' ? (json as Record<string, unknown>) : null
}
