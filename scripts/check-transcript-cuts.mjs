#!/usr/bin/env node
// End-to-end check of text-based cutting through the `editor` CLI (no desktop UI):
//   1. cut a 60 s spoken clip (320x180 h264 + AAC) from a speech recording with `editor export`,
//   2. transcribe it locally (`editor transcribe`, Whisper base over ONNX Runtime),
//   3. delete two sentences and every pause over 0.5 s (gaps between words where the audio is quiet) with the
//      `deleteSourceRanges` Session command (`editor apply`),
//   4. write the captions as the cut timeline plays them (`editor captions` -> .srt) and export the cut (`editor export`),
//   5. transcribe the export again and check that the deleted sentences are gone, the duration matches the kept
//      spans, and each caption starts where its words are heard in the export.
// Usage: node scripts/check-transcript-cuts.mjs --speech <file> --models <dir> --runtime <onnxruntime library>
//          --cli <editor binary> --out-dir <dir>
// Run it under ./scripts/heavy.sh (it encodes video and runs inference).
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'

const argv = process.argv.slice(2)
const arg = (name) => {
  const i = argv.indexOf(name)
  if (i < 0 || i + 1 >= argv.length) throw new Error(`missing ${name}`)
  return argv[i + 1]
}
const speech = path.resolve(arg('--speech'))
const models = path.resolve(arg('--models'))
const runtime = path.resolve(arg('--runtime'))
const cli = path.resolve(arg('--cli'))
const outDir = path.resolve(arg('--out-dir'))
fs.mkdirSync(outDir, { recursive: true })
const FPS = 30
const CLIP_FRAMES = 60 * FPS
const out = (name) => path.join(outDir, name)
const run = (args) => execFileSync(cli, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] })
const writeJson = (name, value) => fs.writeFileSync(out(name), JSON.stringify(value, null, 2))

const project = (items) => ({
  schemaVersion: '2.1',
  id: 'p',
  name: 'p',
  metadata: { width: 320, height: 180, fps: FPS },
  timeline: { tracks: [{ id: 'v0', order: 0 }, { id: 'a0', order: 1 }], items },
})

// 1. A 60-second spoken clip, encoded by the vendored FFmpeg through the engine's exporter.
writeJson(
  'clip-source.json',
  project([
    { id: 'card', trackId: 'v0', from: 0, durationInFrames: CLIP_FRAMES, type: 'text', text: 'Speech' },
    { id: 'voice', trackId: 'a0', from: 0, durationInFrames: CLIP_FRAMES, type: 'audio', mediaId: 'src', sourceStart: 0, sourceFps: FPS },
  ]),
)
const clip = out('clip60.mp4')
run(['export', out('clip-source.json'), '--out', clip, '--media', `src=${speech}`, '--codec', 'h264', '--audio-codec', 'aac'])

// 2. Transcribe.
const t0 = Date.now()
run(['transcribe', clip, '--models', models, '--runtime', runtime, '--language', 'en', '--out', out('transcript.json')])
const transcribeSeconds = (Date.now() - t0) / 1000
const transcript = JSON.parse(fs.readFileSync(out('transcript.json'), 'utf8'))
const words = transcript.segments.flatMap((s) => s.words)
const sentences = []
let start = 0
words.forEach((w, i) => {
  if (/[.?!…]["'”’)\]]*$/.test(w.text)) {
    sentences.push([start, i])
    start = i + 1
  }
})
// Sentences of five words or more: a one-word sentence ("1.") cannot be told apart in the export's transcript.
const long = sentences.filter(([a, b]) => b - a + 1 >= 5)
if (long.length < 3) throw new Error(`only ${long.length} sentences of five words or more in the 60 s clip`)

// 3. Two sentences (the 1st and the 3rd long one) and every pause over 0.5 s.
const picked = [long[0], long[2]]
const keptSentences = long.filter((s) => !picked.includes(s))
const ranges = picked.map(([a, b]) => ({ start: words[a].start, end: words[b].end }))
// Pauses as `Transcript::pauses` takes them: a gap between words, cut down to where the audio itself is quiet
// (`silences`, measured when the clip was transcribed), so a gap the decoder left in speech is never cut.
const pauses = []
for (let i = 1; i < words.length; i++) {
  const gap = { start: words[i - 1].end, end: words[i].start }
  for (const quiet of transcript.silences ?? [gap]) {
    const start = Math.max(gap.start, quiet.start)
    const end = Math.min(gap.end, quiet.end)
    if (end - start > 0.5) pauses.push({ start, end })
  }
}
ranges.push(...pauses)
writeJson(
  'clip.json',
  project([
    { id: 'cam', trackId: 'v0', from: 0, durationInFrames: CLIP_FRAMES, type: 'video', mediaId: 'm', src: clip, audioSrc: 'embedded', sourceStart: 0, sourceFps: FPS },
    { id: 'snd', trackId: 'a0', from: 0, durationInFrames: CLIP_FRAMES, type: 'audio', mediaId: 'm', sourceStart: 0, sourceFps: FPS },
  ]),
)
const command = { op: 'deleteSourceRanges', itemId: 'cam', ranges }
writeJson('command.json', command)
run(['apply', out('clip.json'), '--command', `@${out('command.json')}`, '--out', out('cut.json')])
const cut = JSON.parse(fs.readFileSync(out('cut.json'), 'utf8'))
const keptFrames = cut.timeline.items
  .filter((it) => it.trackId === 'v0')
  .reduce((n, it) => n + it.durationInFrames, 0)

// 4. Captions for the cut timeline, and the cut exported.
run(['captions', out('cut.json'), '--media-id', 'm', '--transcript', out('transcript.json'), '--out', out('cut.srt')])
const cutMp4 = out('cut.mp4')
run(['export', out('cut.json'), '--out', cutMp4, '--media', `m=${clip}`, '--codec', 'h264', '--audio-codec', 'aac'])
const probe = JSON.parse(run(['probe', cutMp4]))

// 5. What the export says.
run(['transcribe', cutMp4, '--models', models, '--runtime', runtime, '--language', 'en', '--out', out('cut-transcript.json')])
const heard = JSON.parse(fs.readFileSync(out('cut-transcript.json'), 'utf8')).segments.flatMap((s) => s.words)
const norm = (s) => s.toLowerCase().replace(/[^a-z0-9' ]/g, '').replace(/\s+/g, ' ').trim()
const heardText = norm(heard.map((w) => w.text).join(' '))
const sentenceText = ([a, b]) => norm(words.slice(a, b + 1).map((w) => w.text).join(' '))
// A sentence counts as heard when any four of its words in a row appear in the export's transcript, so a word the
// second pass hears differently neither hides a cut that failed nor flags one that worked.
const heardIn = (text) => {
  const w = text.split(' ')
  for (let i = 0; i + 4 <= w.length; i++) if (` ${heardText} `.includes(` ${w.slice(i, i + 4).join(' ')} `)) return true
  return false
}
const deletedSentences = picked.map(sentenceText)
const deletedStillHeard = deletedSentences.filter(heardIn)
const keptHeard = keptSentences.map(sentenceText).filter(heardIn)

const srt = fs.readFileSync(out('cut.srt'), 'utf8')
const cues = srt
  .split(/\n\s*\n/)
  .map((block) => block.trim().split('\n'))
  .filter((lines) => lines.length >= 3)
  .map((lines) => {
    const [a] = lines[1].split(' --> ')
    const [h, m, rest] = a.split(':')
    const [s, ms] = rest.split(',')
    return { start: +h * 3600 + +m * 60 + +s + +ms / 1000, text: norm(lines.slice(2).join(' ')) }
  })
// Each cue's first two words, found in the export's own transcript nearest the cue time.
const offsets = []
for (const cue of cues) {
  const key = cue.text.split(' ').slice(0, 2)
  if (key.length < 2) continue
  let best = null
  for (let i = 0; i + 1 < heard.length; i++) {
    if (norm(heard[i].text) === key[0] && norm(heard[i + 1].text) === key[1]) {
      const d = heard[i].start - cue.start
      if (best === null || Math.abs(d) < Math.abs(best)) best = d
    }
  }
  if (best !== null) offsets.push(best)
}
const abs = offsets.map(Math.abs).sort((x, y) => x - y)
const median = abs.length ? abs[Math.floor(abs.length / 2)] : null
const durationSeconds = Number(probe.duration ?? probe.durationSeconds ?? probe.format?.duration ?? NaN)
const result = {
  speech,
  clip: { path: clip, seconds: 60 },
  transcribe_seconds_60s: transcribeSeconds,
  words: words.length,
  sentences: sentences.length,
  deleted_sentences: deletedSentences,
  pauses_removed: pauses.length,
  ranges: ranges.length,
  kept_frames: keptFrames,
  kept_seconds: keptFrames / FPS,
  export_probe_duration: durationSeconds,
  deleted_sentences_still_heard: deletedStillHeard,
  kept_sentences: keptSentences.length,
  kept_sentences_heard: keptHeard.length,
  cues: cues.length,
  cues_matched_in_export: offsets.length,
  caption_offset_median_s: median,
  caption_offset_p90_s: abs.length ? abs[Math.floor(abs.length * 0.9)] : null,
  caption_offset_max_s: abs.length ? abs[abs.length - 1] : null,
}
const ok =
  deletedStillHeard.length === 0 &&
  keptHeard.length >= Math.ceil(keptSentences.length / 2) &&
  keptFrames < CLIP_FRAMES &&
  Number.isFinite(durationSeconds) &&
  Math.abs(durationSeconds - keptFrames / FPS) <= 0.1 &&
  offsets.length >= Math.ceil(cues.length / 2) &&
  median !== null &&
  median <= 0.3
result.pass = ok
writeJson('result.json', result)
console.log(JSON.stringify(result, null, 2))
process.exit(ok ? 0 : 1)
