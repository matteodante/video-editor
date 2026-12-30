import { parseLottieFileBytes } from '@/infrastructure/lottie/lottie-metadata'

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
  'audio/flac',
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

const SUPPORTED_GLTF_TYPES = ['model/gltf-binary', 'model/gltf+json']

const GENERIC_BROWSER_MIME_TYPES = new Set(['', 'application/octet-stream', 'binary/octet-stream'])
const EXTENSION_PREFERRED_MIME_TYPES = new Set(['.wav', '.mkv', '.m4a', '.json', '.glb', '.gltf'])

const EXTENSION_TO_MIME: Record<string, string> = {
  '.mp4': 'video/mp4',
  '.m4v': 'video/mp4',
  '.flac': 'audio/flac',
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
  '.glb': 'model/gltf-binary',
  '.gltf': 'model/gltf+json',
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

function validateMediaFile(file: MediaFileDescriptor): ValidationResult {
  if (file.size === 0) {
    return { valid: false, error: 'File is empty' }
  }

  const allSupportedTypes = [
    ...SUPPORTED_VIDEO_TYPES,
    ...SUPPORTED_AUDIO_TYPES,
    ...SUPPORTED_IMAGE_TYPES,
    ...SUPPORTED_LOTTIE_TYPES,
    ...SUPPORTED_GLTF_TYPES,
  ]

  const mimeType = getMimeType(file)
  if (!allSupportedTypes.includes(mimeType)) {
    return {
      valid: false,
      error: `Unsupported file type: ${mimeType || file.name.split('.').pop()}. Supported types: video (mp4, webm, mov, mkv, avi), audio (mp3, wav, aac, m4a, ogg/opus), image (jpg/jpeg, png, gif, webp, svg), lottie (json, lottie), 3D model (glb, gltf)`,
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

function validateGltfBytesFallback(bytes: Uint8Array, fileName: string, mimeType: string): ValidationResult {
  if (mimeType === 'model/gltf-binary') {
    if (bytes.byteLength < 12) {
      return { valid: false, error: `Invalid GLB file: ${fileName} is truncated` }
    }
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    const magic = view.getUint32(0, true)
    const version = view.getUint32(4, true)
    const totalLen = view.getUint32(8, true)
    if (magic !== 0x46546c67 || version !== 2 || totalLen < 12 || totalLen > bytes.byteLength) {
      return { valid: false, error: `Not a valid glTF 2.0 GLB model: ${fileName}` }
    }
    return { valid: true }
  }
  try {
    const parsed = JSON.parse(new TextDecoder().decode(bytes)) as {
      asset?: { version?: unknown }
      buffers?: Array<{ uri?: unknown }>
      images?: Array<{ uri?: unknown }>
    }
    if (typeof parsed?.asset?.version !== 'string' || !parsed.asset.version.startsWith('2')) {
      return { valid: false, error: `Unsupported glTF asset.version in ${fileName} (expected 2.x)` }
    }
    const externalRefs = [...(parsed.buffers ?? []), ...(parsed.images ?? [])]
      .map((entry) => (typeof entry?.uri === 'string' ? entry.uri : ''))
      .filter((uri) => uri.length > 0 && !uri.startsWith('data:'))
    if (externalRefs.length > 0) {
      return {
        valid: false,
        error: `Missing external file(s) referenced by ${fileName}: ${externalRefs.join(', ')}`,
      }
    }
    return { valid: true }
  } catch (error) {
    const msg = error instanceof Error ? error.message : 'invalid JSON'
    return { valid: false, error: `Invalid glTF JSON in ${fileName}: ${msg}` }
  }
}

export async function validateMediaFileContent(
  file: File,
  filePath?: string,
): Promise<ValidationResult> {
  const base = validateMediaFile(file)
  if (!base.valid) {
    return base
  }

  const mimeType = getMimeType(file)
  if (isLottieMime(mimeType)) {
    const bytes = new Uint8Array(await file.arrayBuffer())
    if (!parseLottieFileBytes(bytes)) {
      return { valid: false, error: `Not a valid Lottie animation: ${file.name}` }
    }
  } else if (isGltfMime(mimeType)) {
    const host = typeof window !== 'undefined' ? window.editorHost : undefined
    const absPath = filePath || host?.files?.getPathForFile(file)
    if (host?.media?.probe && absPath) {
      try {
        await host.media.probe(absPath)
      } catch (error) {
        return {
          valid: false,
          error: error instanceof Error ? error.message : `Invalid 3D model: ${file.name}`,
        }
      }
    } else {
      const bytes = new Uint8Array(await file.arrayBuffer())
      return validateGltfBytesFallback(bytes, file.name, mimeType)
    }
  }

  return base
}

export function getMediaType(
  mimeType: string,
): 'video' | 'audio' | 'image' | 'lottie' | 'gltf' | 'unknown' {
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
  if (SUPPORTED_GLTF_TYPES.includes(baseType)) {
    return 'gltf'
  }
  return 'unknown'
}

export function isLottieMime(mimeType: string): boolean {
  return SUPPORTED_LOTTIE_TYPES.includes(mimeType)
}

export function isGltfMime(mimeType: string): boolean {
  return SUPPORTED_GLTF_TYPES.includes(mimeType)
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
