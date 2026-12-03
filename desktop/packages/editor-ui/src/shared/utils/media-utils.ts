export function isGifUrl(url: string): boolean {
  if (!url) return false
  const lowerUrl = url.toLowerCase()
  return lowerUrl.endsWith('.gif') || lowerUrl.includes('.gif')
}

export function isWebpUrl(url: string): boolean {
  if (!url) return false
  const lowerUrl = url.toLowerCase()
  return lowerUrl.endsWith('.webp') || lowerUrl.includes('.webp')
}
