export function dataUrlToBlob(dataUrl: string): Blob {
  if (!dataUrl.startsWith('data:')) {
    throw new Error('Expected a data: URL')
  }

  const commaIndex = dataUrl.indexOf(',')
  if (commaIndex === -1) {
    throw new Error('Invalid data: URL (missing comma separator)')
  }

  const header = dataUrl.slice(5, commaIndex)
  const payload = dataUrl.slice(commaIndex + 1)
  const parts = header.split(';').filter(Boolean)
  const isBase64 = parts[parts.length - 1]?.toLowerCase() === 'base64'
  const mimeParts = isBase64 ? parts.slice(0, -1) : parts
  const mimeType =
    mimeParts.length > 0 && mimeParts[0]!.includes('/')
      ? mimeParts.join(';')
      : 'text/plain;charset=US-ASCII'

  if (isBase64) {
    const binary = atob(payload.replace(/\s+/g, ''))
    const bytes = new Uint8Array(binary.length)
    for (let i = 0; i < binary.length; i++) {
      bytes[i] = binary.charCodeAt(i)
    }
    return new Blob([bytes], { type: mimeType })
  }

  return new Blob([decodeURIComponent(payload)], { type: mimeType })
}
