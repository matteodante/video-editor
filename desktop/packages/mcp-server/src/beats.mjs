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
const GRID_TEMPO_RANGE = 0.015
/** The model hears in steps of this length; within one step the sound places the grid. */
const MODEL_STEP_SECONDS = 0.02
/** A song straying further than this from its grid is heard off the beat. */
const STEADY_SECONDS = 0.05
const MIN_HEARD_BEATS = 4
/** Beats in a bar, the usual ones first. */
const METERS = [4, 3]
const GRID_MAX_SECONDS = 600
const DRIFT_WINDOW_SECONDS = 20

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
function estimateBpm(onset, hopSeconds) {
  const longestLag = Math.ceil((TEMPO_BEATS * 60) / MIN_BPM / hopSeconds) + 1
  const maxLag = Math.min(Math.floor(onset.length / 2), longestLag)
  const correlation = onsetAutocorrelation(onset, maxLag)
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

/** How clearly `onset` pulses at `bpm` (0 to 1) between two hops, and where in the beat, in seconds. */
function pulseAt(onset, hopSeconds, bpm, from = 0, to = onset.length) {
  const turn = (2 * Math.PI * hopSeconds * bpm) / 60
  let re = 0
  let im = 0
  let total = 0
  for (let h = from; h < to; h += 1) {
    if (onset[h] === 0) continue
    re += onset[h] * Math.cos(turn * h)
    im += onset[h] * Math.sin(turn * h)
    total += onset[h]
  }
  if (total === 0) return { clarity: 0, phase: 0 }
  const beat = 60 / bpm
  const phase = (Math.atan2(im, re) / (2 * Math.PI)) * beat
  return { clarity: Math.hypot(re, im) / total, phase: phase < 0 ? phase + beat : phase }
}

function refineTempo(onset, hopSeconds, bpm, range = bpm * GRID_TEMPO_RANGE) {
  if (!(bpm > 0) || !Number.isFinite(bpm) || !(range >= 0) || !Number.isFinite(range)) {
    return { bpm: 0, clarity: 0, phase: 0 }
  }
  // Two tempos closer than one beat over the whole length peak together, so this step cannot miss the peak.
  let step = Math.min(range, 60 / (onset.length * hopSeconds) / 8)
  let best = { bpm, ...pulseAt(onset, hopSeconds, bpm) }
  if (!(step > 0)) return best
  const consider = (candidate) => {
    if (Math.abs(candidate - bpm) > range) return
    const pulse = pulseAt(onset, hopSeconds, candidate)
    if (pulse.clarity > best.clarity) best = { bpm: candidate, ...pulse }
  }
  for (let offset = step; offset <= range; offset += step) {
    consider(bpm - offset)
    consider(bpm + offset)
  }
  for (; step > 0.0005; step /= 2) {
    const centre = best.bpm
    consider(centre - step / 2)
    consider(centre + step / 2)
  }
  return best
}

/** Mean onset found every `period` seconds from `phase`, each time the strongest within `reach` seconds. */
function meanOnsetEvery(onset, hopSeconds, phase, period, reach = 0) {
  const around = Math.round(reach / hopSeconds)
  const start = phase < 0 ? ((phase % period) + period) % period : phase
  let sum = 0
  let count = 0
  for (let time = start; time < (onset.length - 1) * hopSeconds; time += period) {
    const hop = Math.round(time / hopSeconds)
    let strongest = 0
    for (let h = Math.max(0, hop - around); h <= Math.min(onset.length - 1, hop + around); h += 1) {
      strongest = Math.max(strongest, onset[h])
    }
    sum += strongest
    count += 1
  }
  return count > 0 ? sum / count : 0
}

/** The furthest the pulse of any stretch lies from the steady grid, leaving out stretches without a clear pulse. */
function gridDrift(onset, hopSeconds, { bpm, clarity, phase }) {
  const beat = 60 / bpm
  const window = Math.max(1, Math.round(Math.min(DRIFT_WINDOW_SECONDS / hopSeconds, onset.length / 3)))
  let drift = 0
  for (let from = 0; from + window <= onset.length; from += Math.ceil(window / 2)) {
    const local = pulseAt(onset, hopSeconds, bpm, from, from + window)
    if (local.clarity < clarity / 2) continue
    const offset = local.phase - phase
    drift = Math.max(drift, Math.abs(offset - Math.round(offset / beat) * beat))
  }
  return drift
}

/** Beats as impulses, so they can be folded like onsets. A downbeat also being a beat counts twice. */
function beatImpulses({ beats, downbeats }, length, hopSeconds) {
  const impulses = new Float32Array(length)
  for (const time of [...beats, ...downbeats]) {
    const hop = Math.floor(time / hopSeconds)
    if (hop >= 0 && hop < length) impulses[hop] += 1
  }
  return impulses
}

/** Mean tempo of the beats heard, leaving out the gaps where one was missed or added. */
function tempoOfBeats(beats) {
  const gaps = beats
    .slice(1)
    .map((time, i) => time - beats[i])
    .filter((gap) => gap > 0 && Number.isFinite(gap))
  if (gaps.length === 0) return null
  const median = [...gaps].sort((a, b) => a - b)[gaps.length >> 1]
  const usual = gaps.filter((gap) => Math.abs(gap - median) <= 0.15 * median)
  const sum = usual.reduce((acc, gap) => acc + gap, 0)
  return sum > 0 ? (60 * usual.length) / sum : null
}

/** Time between `from` and `to` where the onsets pile up once the song is folded on itself beat by beat. */
function foldedPhase(onset, hopSeconds, beat, from, to) {
  let phase = from
  let strongest = -1
  for (let candidate = from; candidate < to; candidate += hopSeconds) {
    const strength = meanOnsetEvery(onset, hopSeconds, candidate, beat)
    if (strength > strongest) [phase, strongest] = [candidate, strength]
  }
  return phase
}

/** Index of the largest value and its lead over the next one, 0 to 1. */
function leader(values) {
  const [first, second = 0] = [...values].sort((a, b) => b - a)
  return { index: values.indexOf(first), lead: first > 0 ? 1 - second / first : 0 }
}

/** The bass or the whole band, whichever pulses more clearly around `bpm`. */
function clearestPulse({ bass, band, hopSeconds }, bpm, range) {
  const [inBass, inBand] = [bass, band].map((onset) => ({ onset, ...refineTempo(onset, hopSeconds, bpm, range) }))
  return inBand.clarity > inBass.clarity ? inBand : inBass
}

/**
 * Tempo, beat and bar from the onsets alone: the beat is where they pile up, and the bar starts on the beat with the
 * strongest bass, which is often wrong.
 */
function pulseOfSound(sound, bpm, beatsPerBar = 4) {
  const { bass, hopSeconds } = sound
  const pulse = clearestPulse(sound, bpm)
  const beat = 60 / pulse.bpm
  const phase = foldedPhase(pulse.onset, hopSeconds, beat, 0, beat)
  const bassOfBeat = (k) => meanOnsetEvery(bass, hopSeconds, phase + k * beat, beatsPerBar * beat, beat / 8)
  return {
    ...pulse,
    phase,
    beatsPerBar,
    bar: leader(Array.from({ length: beatsPerBar }, (_, k) => bassOfBeat(k))),
    drift: gridDrift(pulse.onset, hopSeconds, pulse),
  }
}

/** Tempo, beat and bar from the beats and downbeats a model heard; the sound places them within one model step. */
function pulseOfBeats(heard, sound, bpm, beatsPerBar, bpmOverride) {
  const { bass, hopSeconds } = sound
  const impulses = beatImpulses(heard, bass.length, hopSeconds)
  const near = refineTempo(impulses, hopSeconds, bpm)
  // When the caller overrides a double-speed model reading with half the tempo, even and odd beats cancel in
  // `impulses`, so fit from the sound at the requested tempo instead of locking onto a sidelobe.
  if (bpmOverride && near.clarity < 0.3) return pulseOfSound(sound, bpm, beatsPerBar)
  const pulse = clearestPulse(sound, near.bpm, (near.bpm * MODEL_STEP_SECONDS) / (bass.length * hopSeconds))
  const beat = 60 / pulse.bpm
  const heardPulse = { bpm: pulse.bpm, ...pulseAt(impulses, hopSeconds, pulse.bpm) }
  const [from, to] = [heardPulse.phase - MODEL_STEP_SECONDS, heardPulse.phase + MODEL_STEP_SECONDS]
  const phase = foldedPhase(pulse.onset, hopSeconds, beat, from, to)

  const downbeats = heard.downbeats.map((time) => Math.round((time - phase) / beat))
  const votesFor = (length) => {
    const votes = Array(length).fill(0)
    for (const n of downbeats) votes[((n % length) + length) % length] += 1
    return votes
  }
  // Scattered downbeats agree by chance more often in a short bar, so only the agreement beyond chance counts.
  const agreement = (length) => (Math.max(...votesFor(length)) * length - downbeats.length) / (length - 1)
  const meter = beatsPerBar ?? METERS.reduce((best, length) => (agreement(length) > agreement(best) ? length : best))
  return {
    ...pulse,
    phase,
    beatsPerBar: meter,
    bar: leader(votesFor(meter)),
    drift: gridDrift(impulses, hopSeconds, heardPulse),
  }
}

/**
 * The steady beats and bars under a song, from `heard` (the beats and downbeats of a beat model) when there is one and
 * from the sound alone otherwise. `downbeatConfidence` is the lead of the beat the bar starts on over the next one, 0
 * to 1. `steady` is false when the song strays from the grid enough to hear it.
 * @param {Float32Array} samples Mono audio samples in [-1, 1]
 * @param {number} sampleRate Sample rate in Hz
 * @param {{ bpm?: number, firstDownbeat?: number, beatsPerBar?: number, heard?: { beats: number[], downbeats: number[] } | null }} [known]
 *   What is already known of the song. `bpm` is refined by up to 1.5%; `firstDownbeat` (seconds) is kept.
 */
export function fitBeatGrid(samples, sampleRate, { bpm, firstDownbeat, beatsPerBar, heard } = {}) {
  const { low, full, hopSeconds } = envelopes(samples.subarray(0, GRID_MAX_SECONDS * sampleRate), sampleRate)
  if (low.length < 2) return null
  const sound = { bass: onsetStrength(low), band: onsetStrength(full), hopSeconds }
  const inReach = (time) => time >= 0 && time < low.length * hopSeconds
  const beats = heard?.beats.filter(inReach) ?? []
  const about = bpm ?? (beats.length >= MIN_HEARD_BEATS ? tempoOfBeats(beats) : estimateBpm(sound.band, hopSeconds))
  if (!(about > 0) || !Number.isFinite(about)) return null
  const pulse =
    beats.length >= MIN_HEARD_BEATS
      ? pulseOfBeats({ beats, downbeats: (heard.downbeats ?? []).filter(inReach) }, sound, about, beatsPerBar, bpm !== undefined)
      : pulseOfSound(sound, about, beatsPerBar)
  if (pulse.clarity === 0) return null
  const beat = 60 / pulse.bpm
  const bar = pulse.beatsPerBar * beat
  const start = firstDownbeat ?? pulse.phase + pulse.bar.index * beat
  return {
    bpm: pulse.bpm,
    beatsPerBar: pulse.beatsPerBar,
    beatSeconds: beat,
    firstDownbeatSeconds: ((start % bar) + bar) % bar,
    downbeatConfidence: firstDownbeat === undefined ? pulse.bar.lead : 1,
    driftSeconds: pulse.drift,
    steady: pulse.drift <= STEADY_SECONDS,
  }
}

/** Times of every beat of a grid from the start of the song to `duration`, `every` beats apart. */
export function gridTimes(grid, duration, every = 1) {
  const step = every * grid.beatSeconds
  const first = grid.firstDownbeatSeconds % step
  return Array.from({ length: Math.max(0, Math.ceil((duration - first) / step)) }, (_, n) => first + n * step)
}

/**
 * When every beat and every bar of a song starts. A song that strays from its grid gets the beats heard one by one,
 * unless the caller described the grid.
 */
function songTimes(grid, durationSeconds, { heard, bpm, firstDownbeat, beatsPerBar }) {
  if (!grid) return { beatTimes: [], barTimes: [] }
  const described = [bpm, firstDownbeat, beatsPerBar].some((known) => known !== undefined)
  if (heard?.beats.length >= MIN_HEARD_BEATS && !grid.steady && !described) {
    return { beatTimes: heard.beats, barTimes: heard.downbeats }
  }
  return {
    beatTimes: gridTimes(grid, durationSeconds),
    barTimes: gridTimes(grid, durationSeconds, grid.beatsPerBar),
  }
}

/**
 * Find the bass hits, the tempo, the beats and the bars of a WAV, audio, or video file.
 * @param {string} filePath
 * @param {{ strength?: number, fps?: number, bpm?: number, firstDownbeat?: number, beatsPerBar?: number, heard?: { beats: number[], downbeats: number[] }, addon?: { decodeAudioMono16k?: Function }, editorCliBin?: string, resolveEditorCliBin?: Function }} [options]
 *   `heard` is what the beat model heard in the same file.
 * @returns {Promise<{ bpm: number | null, count: number, timesSeconds: number[], frames: number[], grid: ReturnType<typeof fitBeatGrid>, beatTimes: number[], barTimes: number[] }>}
 */
export async function detectBeatsFromFile(filePath, options = {}) {
  const { samples, sampleRate } = await loadMonoAudioFromFile(filePath, {
    addon: options.addon,
    editorCliBin: options.editorCliBin,
    resolveEditorCliBin: options.resolveEditorCliBin,
  })
  const timesSeconds = detectBeats(samples, sampleRate, { strength: options.strength })
  const hasTempo = timesSeconds.length >= 2 || options.bpm !== undefined || options.heard?.beats.length >= MIN_HEARD_BEATS
  const grid = hasTempo ? fitBeatGrid(samples, sampleRate, options) : null
  const fps = typeof options.fps === 'number' && Number.isFinite(options.fps) && options.fps > 0 ? options.fps : null
  const frames = fps
    ? Array.from(new Set(timesSeconds.map((t) => Math.round(t * fps)))).sort((a, b) => a - b)
    : []
  return {
    bpm: grid && Math.round(grid.bpm * 100) / 100,
    count: timesSeconds.length,
    timesSeconds,
    frames,
    grid,
    ...songTimes(grid, samples.length / sampleRate, options),
  }
}
