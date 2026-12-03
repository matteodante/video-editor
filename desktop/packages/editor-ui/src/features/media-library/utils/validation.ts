import { parseLottieFileBytes } from '@/_legacy/infrastructure/lottie/lottie-metadata'

const SUPPORTED_VIDEO_TYPES = [
  'video/mp4',
  'video/webm',
  'video/quicktime',
  'video/x-matroska',
  'video/matroska',
  'video/x-msvideo',
]

const SUPPORTED_AUDIO_TYPES = [
  'audio/mp3',
  'audio/mpeg',
  'audio/wav',
  'audio/aac',
  'audio/x-m4a',
  'audio/mp4',
  'audio/ogg',
  'audio/webm',
]

const SUPPORTED_IMAGE_TYPES = [
  'image/jpeg',
  'image/jpg',
  'image/png',
  'image/gif',
  'image/webp',
  'image/svg+xml',
]

const SUPPORTED_LOTTIE_TYPES = ['application/lottie+json']

const GENERIC_BROWSER_MIME_TYPES = new Set(['', 'application/octet-stream', 'binary/octet-stream'])
const EXTENSION_PREFERRED_MIME_TYPES = new Set(['.mkv', '.m4a', '.json'])

const EXTENSION_TO_MIME: Record<string, string> = {
  '.mp4': 'video/mp4',
  '.webm': 'video/webm',
  '.mov': 'video/quicktime',
  '.mkv': 'video/x-matroska',
  '.avi': 'video/x-msvideo',
  '.mp3': 'audio/mpeg',
  '.wav': 'audio/wav',
  '.aac': 'audio/aac',
  '.m4a': 'audio/x-m4a',
  '.ogg': 'audio/ogg',
  '.opus': 'audio/ogg',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.png': 'image/png',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
  '.json': 'application/lottie+json',
  '.lottie': 'application/lottie+json',
}

type MimeTypeSource = Pick<File, 'name' | 'type'>

export function getMimeType(file: MimeTypeSource): string {
  const ext = file.name.toLowerCase().match(/\.[^.]+$/)?.[0]
  const extensionMimeType = ext ? EXTENSION_TO_MIME[ext] : undefined

  if (ext && extensionMimeType && EXTENSION_PREFERRED_MIME_TYPES.has(ext)) {
    return extensionMimeType
  }

  if (!GENERIC_BROWSER_MIME_TYPES.has(file.type)) {
    return file.type
  }

  return extensionMimeType || ''
}

interface ValidationResult {
  valid: boolean
  error?: string
}

type MediaFileDescriptor = Pick<File, 'name' | 'size' | 'type'>

export function validateMediaFile(file: MediaFileDescriptor): ValidationResult {
  if (file.size === 0) {
    return { valid: false, error: 'File is empty' }
  }

  const allSupportedTypes = [
    ...SUPPORTED_VIDEO_TYPES,
    ...SUPPORTED_AUDIO_TYPES,
    ...SUPPORTED_IMAGE_TYPES,
    ...SUPPORTED_LOTTIE_TYPES,
  ]

  const mimeType = getMimeType(file)
  if (!allSupportedTypes.includes(mimeType)) {
    return {
      valid: false,
      error: `Unsupported file type: ${mimeType || file.name.split('.').pop()}. Supported types: video (mp4, webm, mov, mkv, avi), audio (mp3, wav, aac, m4a, ogg/opus), image (jpg/jpeg, png, gif, webp, svg), lottie (json, lottie)`,
    }
  }

  if (file.name.length > 255) {
    return {
      valid: false,
      error: 'Filename too long (max 255 characters)',
    }
  }

  return { valid: true }
}

export async function validateMediaFileContent(file: File): Promise<ValidationResult> {
  const base = validateMediaFile(file)
  if (!base.valid) {
    return base
  }

  if (isLottieMime(getMimeType(file))) {
    const bytes = new Uint8Array(await file.arrayBuffer())
    if (!parseLottieFileBytes(bytes)) {
      return { valid: false, error: `Not a valid Lottie animation: ${file.name}` }
    }
  }

  return base
}

export function getMediaType(mimeType: string): 'video' | 'audio' | 'image' | 'lottie' | 'unknown' {
  const baseType = mimeType.split(';')[0]?.trim() ?? mimeType
  if (SUPPORTED_VIDEO_TYPES.includes(baseType)) {
    return 'video'
  }
  if (SUPPORTED_AUDIO_TYPES.includes(baseType)) {
    return 'audio'
  }
  if (SUPPORTED_IMAGE_TYPES.includes(baseType)) {
    return 'image'
  }
  if (SUPPORTED_LOTTIE_TYPES.includes(baseType)) {
    return 'lottie'
  }
  return 'unknown'
}

export function isLottieMime(mimeType: string): boolean {
  return SUPPORTED_LOTTIE_TYPES.includes(mimeType)
}

export function formatDuration(seconds: number): string {
  if (isNaN(seconds) || seconds < 0) {
    return '0:00'
  }

  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)
  const secs = Math.floor(seconds % 60)

  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`
  }

  return `${minutes}:${String(secs).padStart(2, '0')}`
}
