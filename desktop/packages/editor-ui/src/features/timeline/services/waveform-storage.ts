import { createLogger } from '@/shared/logging/logger'
import {
  exists as workspaceExists,
  listDirectory,
  readArrayBuffer,
  removeEntry,
  writeBlob,
} from '@/infrastructure/storage/workspace-fs/fs-primitives'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { waveformDir, waveformMultiResPath } from '@/infrastructure/storage/workspace-fs/paths'

const logger = createLogger('WaveformStorage')

const MAGIC = 'WFORM'
const RANGE_MAGIC = 'WFRNG'
const BINARY_VERSION = 1
const HEADER_SIZE = 48
const RANGE_HEADER_SIZE = 64
const LEVEL_INDEX_SIZE = 12

export const WAVEFORM_LEVELS = [500, 100, 25, 10] as const

function getFloatsPerSample(channels: number): number {
  return channels >= 2 ? 2 : 1
}

interface WaveformHeader {
  duration: number
  channels: number
  levelCount: number
}

interface LevelIndex {
  sampleRate: number
  sampleCount: number
  offset: number
}

interface RangeIndex {
  fileName: string
  sampleRate: number
  startSample: number
  sampleCount: number
}

export interface MultiResolutionWaveform {
  duration: number
  channels: number
  levels: {
    sampleRate: number
    peaks: Float32Array
  }[]
}

interface WaveformRange {
  duration: number
  channels: number
  sampleRate: number
  startSample: number
  peaks: Float32Array
}

export function chooseLevelForZoom(pixelsPerSecond: number): number {
  const desiredSamplesPerSecond = pixelsPerSecond / 3

  for (let i = 0; i < WAVEFORM_LEVELS.length; i++) {
    if (WAVEFORM_LEVELS[i]! <= desiredSamplesPerSecond * 2) {
      return i
    }
  }
  return WAVEFORM_LEVELS.length - 1
}

const DISPLAY_FULL_RES_MIN_PIXELS_PER_SECOND = 16

export function chooseDisplayLevelForZoom(pixelsPerSecond: number): number {
  if (pixelsPerSecond >= DISPLAY_FULL_RES_MIN_PIXELS_PER_SECOND) {
    return 0
  }

  const neededSamplesPerSecond = Math.max(1, pixelsPerSecond * 1.5)
  for (let i = WAVEFORM_LEVELS.length - 1; i >= 0; i--) {
    if (WAVEFORM_LEVELS[i]! >= neededSamplesPerSecond) {
      return i
    }
  }
  return 0
}

class WaveformStorage {
  private writeHeader(view: DataView, header: WaveformHeader): void {
    let offset = 0

    for (let i = 0; i < MAGIC.length; i++) {
      view.setUint8(offset++, MAGIC.charCodeAt(i))
    }

    view.setUint8(offset++, BINARY_VERSION)

    view.setFloat32(offset, header.duration, true)
    offset += 4

    view.setUint8(offset++, header.channels)

    view.setUint8(offset++, header.levelCount)
  }

  private readHeader(view: DataView): WaveformHeader | null {
    if (view.byteLength < HEADER_SIZE) {
      return null
    }

    let offset = 0
    let magic = ''
    for (let i = 0; i < MAGIC.length; i++) {
      magic += String.fromCharCode(view.getUint8(offset++))
    }
    if (magic !== MAGIC) {
      logger.warn('Invalid waveform magic bytes')
      return null
    }

    const version = view.getUint8(offset++)
    if (version !== BINARY_VERSION) {
      return null
    }

    const duration = view.getFloat32(offset, true)
    offset += 4

    const channels = view.getUint8(offset++)
    const levelCount = view.getUint8(offset)

    return { duration, channels, levelCount }
  }

  private writeLevelIndex(view: DataView, index: number, entry: LevelIndex): void {
    const offset = HEADER_SIZE + index * LEVEL_INDEX_SIZE
    view.setUint16(offset, entry.sampleRate, true)
    view.setUint32(offset + 2, entry.sampleCount, true)
    view.setUint32(offset + 6, entry.offset, true)
  }

  private readLevelIndex(view: DataView, index: number): LevelIndex {
    const offset = HEADER_SIZE + index * LEVEL_INDEX_SIZE
    return {
      sampleRate: view.getUint16(offset, true),
      sampleCount: view.getUint32(offset + 2, true),
      offset: view.getUint32(offset + 6, true),
    }
  }

  private getRangeFileName(
    sampleRate: number,
    startSample: number,
    sampleCount: number,
  ): string {
    return `range.${sampleRate}.${startSample}.${sampleCount}.bin`
  }

  private parseRangeFileName(fileName: string): RangeIndex | null {
    const match = /^range\.(\d+)\.(\d+)\.(\d+)\.bin$/.exec(fileName)
    if (!match) return null

    const [, sampleRateValue, startSampleValue, sampleCountValue] = match
    const sampleRate = Number(sampleRateValue)
    const startSample = Number(startSampleValue)
    const sampleCount = Number(sampleCountValue)
    if (
      !Number.isFinite(sampleRate) ||
      !Number.isFinite(startSample) ||
      !Number.isFinite(sampleCount) ||
      sampleRate <= 0 ||
      startSample < 0 ||
      sampleCount <= 0
    ) {
      return null
    }

    return { fileName, sampleRate, startSample, sampleCount }
  }

  private writeRangeHeader(
    view: DataView,
    range: {
      duration: number
      channels: number
      sampleRate: number
      startSample: number
      sampleCount: number
    },
  ): void {
    let offset = 0
    for (let i = 0; i < RANGE_MAGIC.length; i++) {
      view.setUint8(offset++, RANGE_MAGIC.charCodeAt(i))
    }
    view.setUint8(offset++, BINARY_VERSION)
    view.setFloat32(offset, range.duration, true)
    offset += 4
    view.setUint8(offset++, range.channels)
    view.setUint16(offset, range.sampleRate, true)
    offset += 2
    view.setUint32(offset, range.startSample, true)
    offset += 4
    view.setUint32(offset, range.sampleCount, true)
  }

  private readRangeHeader(view: DataView): {
    duration: number
    channels: number
    sampleRate: number
    startSample: number
    sampleCount: number
  } | null {
    if (view.byteLength < RANGE_HEADER_SIZE) {
      return null
    }

    let offset = 0
    let magic = ''
    for (let i = 0; i < RANGE_MAGIC.length; i++) {
      magic += String.fromCharCode(view.getUint8(offset++))
    }
    if (magic !== RANGE_MAGIC) return null

    const version = view.getUint8(offset++)
    if (version !== BINARY_VERSION) return null

    const duration = view.getFloat32(offset, true)
    offset += 4
    const channels = view.getUint8(offset++)
    const sampleRate = view.getUint16(offset, true)
    offset += 2
    const startSample = view.getUint32(offset, true)
    offset += 4
    const sampleCount = view.getUint32(offset, true)

    return { duration, channels, sampleRate, startSample, sampleCount }
  }

  generateMultiResolution(
    sourcePeaks: Float32Array,
    sourceSampleRate: number,
    duration: number,
    channels: number = 1,
  ): { sampleRate: number; peaks: Float32Array }[] {
    const stereo = channels >= 2
    const levels: { sampleRate: number; peaks: Float32Array }[] = []

    for (const targetRate of WAVEFORM_LEVELS) {
      if (targetRate >= sourceSampleRate) {
        levels.push({ sampleRate: sourceSampleRate, peaks: sourcePeaks })
        continue
      }

      const numSamples = Math.ceil(duration * targetRate)
      const ratio = sourceSampleRate / targetRate

      if (stereo) {
        const downsampled = new Float32Array(numSamples * 2)
        const sourcePerChannel = sourcePeaks.length / 2

        for (let i = 0; i < numSamples; i++) {
          const startIdx = Math.floor(i * ratio)
          const endIdx = Math.min(Math.floor((i + 1) * ratio), sourcePerChannel)

          let maxL = 0
          let maxR = 0
          for (let j = startIdx; j < endIdx; j++) {
            const lVal = sourcePeaks[j * 2] ?? 0
            const rVal = sourcePeaks[j * 2 + 1] ?? 0
            if (lVal > maxL) maxL = lVal
            if (rVal > maxR) maxR = rVal
          }
          downsampled[i * 2] = maxL
          downsampled[i * 2 + 1] = maxR
        }

        levels.push({ sampleRate: targetRate, peaks: downsampled })
      } else {
        const downsampled = new Float32Array(numSamples)

        for (let i = 0; i < numSamples; i++) {
          const startIdx = Math.floor(i * ratio)
          const endIdx = Math.min(Math.floor((i + 1) * ratio), sourcePeaks.length)

          let maxPeak = 0
          for (let j = startIdx; j < endIdx; j++) {
            const val = sourcePeaks[j] ?? 0
            if (val > maxPeak) maxPeak = val
          }
          downsampled[i] = maxPeak
        }

        levels.push({ sampleRate: targetRate, peaks: downsampled })
      }
    }

    return levels
  }

  async save(mediaId: string, waveform: MultiResolutionWaveform): Promise<void> {
    const root = getWorkspaceRoot()
    if (!root) return

    try {
      const levelCount = waveform.levels.length
      const indexSize = levelCount * LEVEL_INDEX_SIZE
      const headerAndIndexSize = HEADER_SIZE + indexSize

      let totalDataSize = 0
      for (const level of waveform.levels) {
        totalDataSize += level.peaks.byteLength
      }

      const totalSize = headerAndIndexSize + totalDataSize
      const buffer = new ArrayBuffer(totalSize)
      const view = new DataView(buffer)
      const uint8 = new Uint8Array(buffer)

      this.writeHeader(view, {
        duration: waveform.duration,
        channels: waveform.channels,
        levelCount,
      })

      let dataOffset = headerAndIndexSize
      for (let i = 0; i < levelCount; i++) {
        const level = waveform.levels[i]!
        const floatsPerSample = getFloatsPerSample(waveform.channels)

        this.writeLevelIndex(view, i, {
          sampleRate: level.sampleRate,
          sampleCount: level.peaks.length / floatsPerSample,
          offset: dataOffset,
        })

        uint8.set(
          new Uint8Array(level.peaks.buffer, level.peaks.byteOffset, level.peaks.byteLength),
          dataOffset,
        )
        dataOffset += level.peaks.byteLength
      }

      await writeBlob(root, waveformMultiResPath(mediaId), uint8)

      logger.debug(
        `Saved waveform ${mediaId}: ${levelCount} levels, ${(totalSize / 1024).toFixed(1)}KB`,
      )
    } catch (error) {
      logger.error(`Failed to save waveform ${mediaId}:`, error)
      throw error
    }
  }

  async saveRange(
    mediaId: string,
    range: {
      duration: number
      channels: number
      sampleRate: number
      startTime: number
      endTime: number
      peaks: Float32Array
    },
  ): Promise<void> {
    if (range.sampleRate <= 0 || range.endTime <= range.startTime || range.peaks.length === 0) {
      return
    }

    const root = getWorkspaceRoot()
    if (!root) return

    const floatsPerSample = getFloatsPerSample(range.channels)
    const availableSamples = Math.floor(range.peaks.length / floatsPerSample)
    const startSample = Math.max(0, Math.floor(range.startTime * range.sampleRate))
    const requestedEndSample = Math.max(startSample, Math.ceil(range.endTime * range.sampleRate))
    const sampleCount = Math.min(availableSamples, requestedEndSample - startSample)
    if (sampleCount <= 0) return

    const compactPeaks = range.peaks.subarray(0, sampleCount * floatsPerSample)
    const totalSize = RANGE_HEADER_SIZE + compactPeaks.byteLength
    const buffer = new ArrayBuffer(totalSize)
    const view = new DataView(buffer)
    const uint8 = new Uint8Array(buffer)

    this.writeRangeHeader(view, {
      duration: range.duration,
      channels: range.channels,
      sampleRate: range.sampleRate,
      startSample,
      sampleCount,
    })
    uint8.set(
      new Uint8Array(compactPeaks.buffer, compactPeaks.byteOffset, compactPeaks.byteLength),
      RANGE_HEADER_SIZE,
    )

    const fileName = this.getRangeFileName(range.sampleRate, startSample, sampleCount)
    await writeBlob(root, [...waveformDir(mediaId), fileName], uint8)
  }

  async getCachedRange(
    mediaId: string,
    sampleRate: number,
    startTime: number,
    endTime: number,
  ): Promise<WaveformRange | null> {
    const root = getWorkspaceRoot()
    if (!root) return null

    try {
      const dirSegments = waveformDir(mediaId)
      const entries = await listDirectory(root, dirSegments)
      const requestedStartSample = Math.max(0, Math.floor(startTime * sampleRate))
      const requestedEndSample = Math.max(requestedStartSample + 1, Math.ceil(endTime * sampleRate))
      const candidates: RangeIndex[] = []

      for (const entry of entries) {
        if (entry.kind !== 'file') continue
        const parsed = this.parseRangeFileName(entry.name)
        if (
          parsed &&
          parsed.sampleRate === sampleRate &&
          parsed.startSample < requestedEndSample &&
          parsed.startSample + parsed.sampleCount > requestedStartSample
        ) {
          candidates.push(parsed)
        }
      }

      if (candidates.length === 0) return null
      candidates.sort((a, b) => a.startSample - b.startSample)

      let coveredUntil = requestedStartSample
      const covering: RangeIndex[] = []
      for (const candidate of candidates) {
        const candidateEnd = candidate.startSample + candidate.sampleCount
        if (candidateEnd <= coveredUntil) continue
        if (candidate.startSample > coveredUntil) break
        covering.push(candidate)
        coveredUntil = Math.max(coveredUntil, candidateEnd)
        if (coveredUntil >= requestedEndSample) break
      }

      if (coveredUntil < requestedEndSample) return null

      let duration = 0
      let channels = 1
      let floatsPerSample = 1
      let peaks: Float32Array | null = null

      for (const rangeFile of covering) {
        const buffer = await readArrayBuffer(root, [...dirSegments, rangeFile.fileName])
        if (!buffer || buffer.byteLength < RANGE_HEADER_SIZE) continue
        const header = this.readRangeHeader(new DataView(buffer, 0, RANGE_HEADER_SIZE))
        if (!header || header.sampleRate !== sampleRate) {
          continue
        }

        duration = Math.max(duration, header.duration)
        channels = header.channels
        floatsPerSample = getFloatsPerSample(channels)
        const rangeValues = new Float32Array(buffer.slice(RANGE_HEADER_SIZE))
        const offset = Math.max(0, header.startSample * floatsPerSample)
        const totalValues = Math.max(
          Math.ceil(header.duration * sampleRate) * floatsPerSample,
          offset + rangeValues.length,
        )
        if (!peaks) {
          peaks = new Float32Array(totalValues)
        } else if (peaks.length < totalValues) {
          const expanded = new Float32Array(totalValues)
          expanded.set(peaks)
          peaks = expanded
        }

        if (offset < peaks.length && rangeValues.length > 0) {
          const maxCopy = peaks.length - offset
          const valuesToCopy =
            rangeValues.length > maxCopy ? rangeValues.subarray(0, maxCopy) : rangeValues
          peaks.set(valuesToCopy, offset)
        }
      }

      if (!peaks) return null
      return {
        duration,
        channels,
        sampleRate,
        startSample: requestedStartSample,
        peaks,
      }
    } catch (error) {
      logger.warn(`Failed to read cached waveform range for ${mediaId}:`, error)
      return null
    }
  }

  async exists(mediaId: string): Promise<boolean> {
    const root = getWorkspaceRoot()
    if (!root) return false
    try {
      return await workspaceExists(root, waveformMultiResPath(mediaId))
    } catch {
      return false
    }
  }

  private async getWaveformBuffer(mediaId: string): Promise<ArrayBuffer | null> {
    const root = getWorkspaceRoot()
    if (!root) return null
    return readArrayBuffer(root, waveformMultiResPath(mediaId))
  }

  async getMetadata(
    mediaId: string,
  ): Promise<{ header: WaveformHeader; levels: LevelIndex[] } | null> {
    try {
      const buffer = await this.getWaveformBuffer(mediaId)
      if (!buffer || buffer.byteLength < HEADER_SIZE) return null

      const view = new DataView(buffer)
      const header = this.readHeader(view)
      if (!header) return null

      const indexSize = header.levelCount * LEVEL_INDEX_SIZE
      if (buffer.byteLength < HEADER_SIZE + indexSize) return null

      const levels: LevelIndex[] = []
      for (let i = 0; i < header.levelCount; i++) {
        levels.push(this.readLevelIndex(view, i))
      }

      return { header, levels }
    } catch {
      return null
    }
  }

  async getLevel(
    mediaId: string,
    levelIndex: number,
  ): Promise<{ sampleRate: number; peaks: Float32Array; channels: number } | null> {
    try {
      const buffer = await this.getWaveformBuffer(mediaId)
      if (!buffer) return null

      const view = new DataView(buffer)
      const header = this.readHeader(view)
      if (!header || levelIndex >= header.levelCount) {
        return null
      }

      const level = this.readLevelIndex(view, levelIndex)
      const floatsPerSample = getFloatsPerSample(header.channels)
      const dataSize = level.sampleCount * floatsPerSample * 4
      const peaks = new Float32Array(buffer.slice(level.offset, level.offset + dataSize))
      return {
        sampleRate: level.sampleRate,
        peaks,
        channels: header.channels,
      }
    } catch (error) {
      if (error instanceof RangeError) {
        await this.delete(mediaId).catch((deleteError) => {
          logger.warn(`Failed to delete corrupted waveform cache for ${mediaId}`, deleteError)
        })
        return null
      }
      logger.error(`Failed to get waveform level ${levelIndex} for ${mediaId}:`, error)
      return null
    }
  }

  async getLevelRange(
    mediaId: string,
    levelIndex: number,
    startTime: number,
    endTime: number,
  ): Promise<{ sampleRate: number; peaks: Float32Array; startSample: number } | null> {
    try {
      const buffer = await this.getWaveformBuffer(mediaId)
      if (!buffer) return null

      const view = new DataView(buffer)
      const header = this.readHeader(view)
      if (!header || levelIndex >= header.levelCount) return null

      const level = this.readLevelIndex(view, levelIndex)
      const floatsPerSample = getFloatsPerSample(header.channels)

      const startSample = Math.max(0, Math.floor(startTime * level.sampleRate))
      const endSample = Math.min(level.sampleCount, Math.ceil(endTime * level.sampleRate))
      const sampleCount = endSample - startSample

      if (sampleCount <= 0) return null

      const rangeOffset = level.offset + startSample * floatsPerSample * 4
      const rangeSize = sampleCount * floatsPerSample * 4
      const peaks = new Float32Array(buffer.slice(rangeOffset, rangeOffset + rangeSize))

      return {
        sampleRate: level.sampleRate,
        peaks,
        startSample,
      }
    } catch (error) {
      if (error instanceof RangeError) {
        await this.delete(mediaId).catch((deleteError) => {
          logger.warn(`Failed to delete corrupted waveform cache for ${mediaId}`, deleteError)
        })
        return null
      }
      logger.error(`Failed to get waveform range for ${mediaId}:`, error)
      return null
    }
  }

  async delete(mediaId: string): Promise<void> {
    const root = getWorkspaceRoot()
    if (!root) return

    const dirSegments = waveformDir(mediaId)
    await removeEntry(root, waveformMultiResPath(mediaId)).catch(() => undefined)
    const entries = await listDirectory(root, dirSegments).catch(() => [])
    await Promise.all(
      entries
        .filter((entry) => entry.kind === 'file' && this.parseRangeFileName(entry.name) !== null)
        .map((entry) => removeEntry(root, [...dirSegments, entry.name]).catch(() => undefined)),
    )
  }
}

export const waveformStorage = new WaveformStorage()
