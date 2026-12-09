const AC3_CODEC_PATTERN = /(^|[^a-z0-9])(ac-?3|ec-?3|e-?ac-?3|eac3)([^a-z0-9]|$)/i
const VORBIS_CODEC_PATTERN = /(^|[^a-z0-9])vorbis([^a-z0-9]|$)/i

const PCM_ENDIAN_CODEC_PATTERN =
  /(^|[^a-z0-9])pcm[-_](?:[su](?:8|16|24|32|64)|f(?:32|64))(?:be|le)([^a-z0-9]|$)/i

const PCM_ALIAS_CODEC_PATTERN = /(^|[^a-z0-9])(lpcm|twos|sowt|in24|in32|fl32|fl64)([^a-z0-9]|$)/i

export function needsCustomAudioDecoder(audioCodec: string | undefined): boolean {
  if (!audioCodec) return false

  const normalized = audioCodec.toLowerCase().trim()

  if (AC3_CODEC_PATTERN.test(normalized)) return true
  if (VORBIS_CODEC_PATTERN.test(normalized)) return true
  if (PCM_ENDIAN_CODEC_PATTERN.test(normalized)) return true
  if (PCM_ALIAS_CODEC_PATTERN.test(normalized)) return true

  const separatorNormalized = normalized.replace(/[_-]+/g, ' ')
  if (separatorNormalized.includes('dolby digital')) return true
  if (
    normalized.includes('pcm') &&
    (separatorNormalized.includes('little endian') || separatorNormalized.includes('big endian'))
  ) {
    return true
  }

  return false
}
