import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'

const execFileAsync = promisify(execFile)

const LOW_PASS_HZ = 150
const HOP_SECONDS = 0.005
const MIN_GAP_SECONDS = 0.2
const REFERENCE_HOPS = 6
const ADAPTIVE_WINDOW_SECONDS = 1
const DEFAULT_BEAT_STRENGTH = 0.5
const MIN_LOW_BAND_SHARE = 0.4
const SHARE_HOPS = 3
const NATIVE_DECODE_SAMPLE_RATE = 16000
const MIN_BPM = 40
const MAX_BPM = 220
const TYPICAL_BPM = 120
const TYPICAL_SPREAD_OCTAVES = 1.4
const TEMPO_BEATS = 8
const OFF_BEAT_PENALTY = 0.3

function normalizeBeatStrength(strength) {
  if (strength === undefined || !Number.isFinite(strength)) return DEFAULT_BEAT_STRENGTH
  return Math.min(1, Math.max(0, strength))
}

function envelopes(samples, sampleRate) {
  const hop = Math.max(1, Math.round(sampleRate * HOP_SECONDS))
  const hops = Math.floor(samples.length / hop)
  const low = new Float32Array(hops)
  const full = new Float32Array(hops)
  const alpha = 1 - Math.exp((-2 * Math.PI * LOW_PASS_HZ) / sampleRate)
  let first = 0
  let second = 0
  let index = 0
  for (let h = 0; h < hops; h += 1) {
    let lowSum = 0
    let fullSum = 0
    for (let i = 0; i < hop; i += 1, index += 1) {
      const sample = samples[index]
      first += alpha * (sample - first)
      second += alpha * (first - second)
      lowSum += second * second
      fullSum += sample * sample
    }
    low[h] = Math.sqrt(lowSum / hop)
    full[h] = Math.sqrt(fullSum / hop)
  }
  return { low, full, hopSeconds: hop / sampleRate }
}

function isLowBandHit({ low, full }, h) {
  let lowPeak = 0
  let fullPeak = 0
  for (let k = h; k < Math.min(low.length, h + SHARE_HOPS); k += 1) {
    lowPeak = Math.max(lowPeak, low[k])
    fullPeak = Math.max(fullPeak, full[k])
  }
  return lowPeak >= MIN_LOW_BAND_SHARE * fullPeak
}

function onsetStrength(envelope) {
  const onset = new Float32Array(envelope.length)
  let window = 0
  for (let h = 0; h < envelope.length; h += 1) {
    const count = Math.min(h, REFERENCE_HOPS)
    const reference = count > 0 ? window / count : envelope[h]
    onset[h] = Math.max(0, envelope[h] - reference)
    window += envelope[h]
    if (h >= REFERENCE_HOPS) window -= envelope[h - REFERENCE_HOPS]
  }
  return onset
}

function prefixSums(values) {
  const sums = new Float64Array(values.length + 1)
  for (let i = 0; i < values.length; i += 1) {
    sums[i + 1] = sums[i] + values[i]
  }
  return sums
}

function isLocalMaximum(onset, h, neighbourhood) {
  const value = onset[h]
  const lo = Math.max(0, h - neighbourhood)
  const hi = Math.min(onset.length - 1, h + neighbourhood)
  for (let k = lo; k <= hi; k += 1) {
    const other = onset[k]
    if (other > value || (other === value && k < h)) return false
  }
  return true
}

function pickCandidates(bands, onset, strength) {
  let peak = 0
  for (let h = 0; h < onset.length; h += 1) peak = Math.max(peak, onset[h])
  if (peak < 1e-4) return []

  const sums = prefixSums(onset)
  const around = Math.max(1, Math.round(ADAPTIVE_WINDOW_SECONDS / bands.hopSeconds))
  const neighbourhood = Math.max(1, Math.round(MIN_GAP_SECONDS / 2 / bands.hopSeconds))
  const adaptiveFactor = 1.5 + 3 * strength
  const shareOfPeak = 0.05 + 0.55 * strength

  const candidates = []
  for (let h = 0; h < onset.length; h += 1) {
    const value = onset[h]
    if (value < shareOfPeak * peak) continue
    const from = Math.max(0, h - around)
    const to = Math.min(onset.length, h + around + 1)
    const mean = (sums[to] - sums[from]) / (to - from)
    if (value < adaptiveFactor * mean) continue
    if (isLocalMaximum(onset, h, neighbourhood) && isLowBandHit(bands, h)) candidates.push(h)
  }
  return candidates
}

function applyMinimumGap(candidates, onset, gapHops) {
  const byStrength = [...candidates].sort((a, b) => onset[b] - onset[a] || a - b)
  const kept = []
  for (const h of byStrength) {
    if (kept.every((other) => Math.abs(other - h) >= gapHops)) kept.push(h)
  }
  return kept.sort((a, b) => a - b)
}

/**
 * Pure-JS low-band onset beat detector ported from studio/beats/detect.ts.
 * @param {Float32Array} samples Mono audio samples in [-1, 1]
 * @param {number} sampleRate Sample rate in Hz
 * @param {{ strength?: number }} [options]
 * @returns {number[]} Detected beat timestamps in seconds
 */
export function detectBeats(samples, sampleRate, options = {}) {
  if (!(sampleRate > 0) || !samples || samples.length === 0) return []
  const bands = envelopes(samples, sampleRate)
  const onset = onsetStrength(bands.low)
  const candidates = pickCandidates(bands, onset, normalizeBeatStrength(options.strength))
  const gapHops = Math.max(1, Math.round(MIN_GAP_SECONDS / bands.hopSeconds))
  return applyMinimumGap(candidates, onset, gapHops).map((h) => h * bands.hopSeconds)
}

function decodeWavSample(buf, offset, audioFormat, bitsPerSample) {
  if (audioFormat === 3) {
    if (bitsPerSample === 32) return buf.readFloatLE(offset)
    if (bitsPerSample === 64) return buf.readDoubleLE(offset)
    throw new Error(`Unsupported IEEE float WAV bit depth: ${bitsPerSample}`)
  }
  if (audioFormat === 1) {
    if (bitsPerSample === 16) return buf.readInt16LE(offset) / 32768
    if (bitsPerSample === 24) {
      let val = buf[offset] | (buf[offset + 1] << 8) | (buf[offset + 2] << 16)
      if (val & 0x800000) val |= ~0xffffff
      return val / 8388608
    }
    if (bitsPerSample === 32) return buf.readInt32LE(offset) / 2147483648
    if (bitsPerSample === 8) return (buf[offset] - 128) / 128
  }
  throw new Error(`Unsupported WAV format=${audioFormat} bitsPerSample=${bitsPerSample}`)
}

/**
 * Parse a RIFF/WAVE buffer into mono Float32Array samples (16/24/32-bit PCM & IEEE float).
 * Returns null if the buffer is not a WAV file.
 */
export function parseWavBuffer(buf) {
  if (buf.length < 12) return null
  if (buf.toString('ascii', 0, 4) !== 'RIFF' || buf.toString('ascii', 8, 12) !== 'WAVE') {
    return null
  }
  let audioFormat = null
  let channels = 0
  let sampleRate = 0
  let bitsPerSample = 0
  let dataStart = -1
  let dataEnd = -1

  let pos = 12
  while (pos + 8 <= buf.length) {
    const id = buf.toString('ascii', pos, pos + 4)
    const size = buf.readUInt32LE(pos + 4)
    const bodyStart = pos + 8
    const bodyEnd = Math.min(buf.length, bodyStart + size)
    if (id === 'fmt ' && bodyStart + 16 <= buf.length) {
      audioFormat = buf.readUInt16LE(bodyStart)
      channels = buf.readUInt16LE(bodyStart + 2)
      sampleRate = buf.readUInt32LE(bodyStart + 4)
      bitsPerSample = buf.readUInt16LE(bodyStart + 14)
      if (audioFormat === 0xfffe && bodyStart + 26 <= buf.length) {
        audioFormat = buf.readUInt16LE(bodyStart + 24)
      }
    } else if (id === 'data' && dataStart === -1) {
      dataStart = bodyStart
      dataEnd = bodyEnd
    }
    pos = bodyStart + size + (size & 1)
  }

  if (audioFormat === null || channels < 1 || sampleRate <= 0 || dataStart === -1) {
    throw new Error('Malformed WAV header: missing fmt or data chunk.')
  }
  const bytesPerSample = bitsPerSample / 8
  const frameStride = bytesPerSample * channels
  if (!Number.isInteger(bytesPerSample) || frameStride <= 0) {
    throw new Error(`Invalid WAV bit depth: ${bitsPerSample}`)
  }
  const frameCount = Math.floor((dataEnd - dataStart) / frameStride)
  const samples = new Float32Array(frameCount)
  for (let i = 0; i < frameCount; i += 1) {
    let sum = 0
    const frameOffset = dataStart + i * frameStride
    for (let ch = 0; ch < channels; ch += 1) {
      sum += decodeWavSample(buf, frameOffset + ch * bytesPerSample, audioFormat, bitsPerSample)
    }
    samples[i] = sum / channels
  }
  return { samples, sampleRate }
}

async function extractMonoF32ViaEditorCli(filePath, cliBin) {
  const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-audio-'))
  const outPath = path.join(tmpDir, 'mono16k.f32')
  try {
    const isJsScript = process.platform === 'win32' && /\.(mjs|cjs|js)$/i.test(cliBin)
    const cmd = isJsScript ? process.execPath : cliBin
    const cmdArgs = isJsScript ? [cliBin, 'audio-pcm', filePath, '--out', outPath] : ['audio-pcm', filePath, '--out', outPath]
    const { stdout } = await execFileAsync(cmd, cmdArgs, {
      maxBuffer: 4 * 1024 * 1024,
    })
    let sampleRate = NATIVE_DECODE_SAMPLE_RATE
    if (stdout && stdout.trim().length > 0) {
      try {
        const meta = JSON.parse(stdout)
        if (typeof meta?.sampleRate === 'number' && Number.isFinite(meta.sampleRate) && meta.sampleRate > 0) {
          sampleRate = meta.sampleRate
        }
      } catch {
        // Ignore malformed optional metadata and keep default sample rate.
      }
    }
    const raw = await fs.readFile(outPath)
    const alignedLen = Math.floor(raw.byteLength / 4)
    if (raw.byteOffset % 4 === 0) {
      return {
        samples: new Float32Array(raw.buffer, raw.byteOffset, alignedLen),
        sampleRate,
      }
    }
    const copy = Buffer.from(raw)
    return {
      samples: new Float32Array(copy.buffer, copy.byteOffset, alignedLen),
      sampleRate,
    }
  } finally {
    await fs.rm(tmpDir, { recursive: true, force: true })
  }
}

async function loadMonoAudioFromFile(filePath, options = {}) {
  const absPath = path.resolve(filePath)
  if (!existsSync(absPath)) {
    throw new Error(`Audio/media file does not exist: ${absPath}`)
  }
  const header = Buffer.alloc(12)
  const handle = await fs.open(absPath, 'r')
  let bytesRead = 0
  try {
    const res = await handle.read(header, 0, 12, 0)
    bytesRead = res.bytesRead
  } finally {
    await handle.close()
  }
  if (
    bytesRead === 12 &&
    header.toString('ascii', 0, 4) === 'RIFF' &&
    header.toString('ascii', 8, 12) === 'WAVE'
  ) {
    try {
      const fullWav = await fs.readFile(absPath)
      const parsed = parseWavBuffer(fullWav)
      if (parsed) return parsed
    } catch {
      // Compressed or exotic WAV formats fall through to native Rust audio decoding.
    }
  }

  if (typeof options.addon?.decodeAudioMono16k === 'function') {
    const decoded = await options.addon.decodeAudioMono16k(absPath)
    const samples = decoded instanceof Float32Array ? decoded : Float32Array.from(decoded)
    return { samples, sampleRate: NATIVE_DECODE_SAMPLE_RATE }
  }

  const cliBin =
    typeof options.editorCliBin === 'string' && options.editorCliBin.length > 0
      ? options.editorCliBin
      : typeof options.resolveEditorCliBin === 'function'
        ? options.resolveEditorCliBin()
        : null
  if (cliBin) {
    return extractMonoF32ViaEditorCli(absPath, cliBin)
  }

  throw new Error(
    'Native audio decoding requires the native addon (`decodeAudioMono16k`) or native `editor` CLI binary (`audio-pcm`).',
  )
}

function onsetAutocorrelation(onset, maxLag) {
  const mean = onset.reduce((sum, value) => sum + value, 0) / onset.length
  const centred = onset.map((value) => value - mean)
  const correlation = new Float64Array(maxLag + 1)
  for (let lag = 0; lag <= maxLag; lag += 1) {
    let sum = 0
    for (let h = lag; h < centred.length; h += 1) sum += centred[h] * centred[h - lag]
    correlation[lag] = sum / (centred.length - lag)
  }
  return correlation
}

/**
 * Tempo at which the onsets repeat best over the next beats. Onsets halfway or a third of the way between two
 * beats count against it, or a half or a third of the true tempo would fit as well. Music often fits several
 * tempos, so the score also leans towards `TYPICAL_BPM`.
 */
function estimateBpm(samples, sampleRate) {
  const { full, hopSeconds } = envelopes(samples, sampleRate)
  const longestLag = Math.ceil((TEMPO_BEATS * 60) / MIN_BPM / hopSeconds) + 1
  const maxLag = Math.min(Math.floor(full.length / 2), longestLag)
  const correlation = onsetAutocorrelation(onsetStrength(full), maxLag)
  const at = (lag) => {
    const below = Math.floor(lag)
    return correlation[below] + (correlation[below + 1] - correlation[below]) * (lag - below)
  }

  let best = null
  let bestScore = 0
  for (let tenths = MIN_BPM * 10; tenths <= MAX_BPM * 10; tenths += 1) {
    const bpm = tenths / 10
    const beatHops = 60 / bpm / hopSeconds
    const beats = Math.min(TEMPO_BEATS, Math.ceil(maxLag / beatHops) - 1)
    if (beats < 1) continue
    let sum = 0
    for (let k = 1; k <= beats; k += 1) {
      const halfway = at((k - 0.5) * beatHops)
      const thirds = (at((k - 1 / 3) * beatHops) + at((k - 2 / 3) * beatHops)) / 2
      sum += at(k * beatHops) - OFF_BEAT_PENALTY * Math.max(halfway, thirds)
    }
    const octavesFromTypical = Math.log2(bpm / TYPICAL_BPM) / TYPICAL_SPREAD_OCTAVES
    const score = (sum / beats) * Math.exp(-0.5 * octavesFromTypical ** 2)
    if (score > bestScore) {
      best = bpm
      bestScore = score
    }
  }
  return best
}

/**
 * Detect music beats from a WAV, audio, or video file.
 * @param {string} filePath
 * @param {{ strength?: number, fps?: number, addon?: { decodeAudioMono16k?: Function }, editorCliBin?: string, resolveEditorCliBin?: Function }} [options]
 * @returns {Promise<{ bpm: number | null, count: number, timesSeconds: number[], frames: number[] }>}
 */
export async function detectBeatsFromFile(filePath, options = {}) {
  const { samples, sampleRate } = await loadMonoAudioFromFile(filePath, {
    addon: options.addon,
    editorCliBin: options.editorCliBin,
    resolveEditorCliBin: options.resolveEditorCliBin,
  })
  const timesSeconds = detectBeats(samples, sampleRate, { strength: options.strength })
  const bpm = timesSeconds.length < 2 ? null : estimateBpm(samples, sampleRate)
  const fps = typeof options.fps === 'number' && Number.isFinite(options.fps) && options.fps > 0 ? options.fps : null
  const frames = fps
    ? Array.from(new Set(timesSeconds.map((t) => Math.round(t * fps)))).sort((a, b) => a - b)
    : []
  return {
    bpm,
    count: timesSeconds.length,
    timesSeconds,
    frames,
  }
}
