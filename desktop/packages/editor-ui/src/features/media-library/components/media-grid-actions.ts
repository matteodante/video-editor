import type { getMediaType } from '../utils/validation'

export function supportsSourceMonitor(
  type: ReturnType<typeof getMediaType>,
): type is 'video' | 'audio' | 'image' | 'lottie' {
  return type === 'video' || type === 'audio' || type === 'image' || type === 'lottie'
}

export function mediaSelectionRange(
  items: readonly { id: string }[],
  anchor: string,
  clicked: string,
) {
  const start = items.findIndex((item) => item.id === anchor)
  const end = items.findIndex((item) => item.id === clicked)
  if (start < 0 || end < 0) return { mediaIds: [clicked], anchor: clicked }
  const range = items.slice(Math.min(start, end), Math.max(start, end) + 1)
  return { mediaIds: range.map((item) => item.id), anchor }
}
