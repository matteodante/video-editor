// Judges a text-based cut by what its export says, for `check-transcript-cuts.mjs` (the `editor` CLI) and
// `desktop/scripts/live-transcript.mjs` (the desktop app): the deleted sentences are gone, the kept ones are still
// heard, the export lasts as long as the kept spans, and each caption starts where its words are heard in the export.

/** The [first, last] word indices of each sentence: a word ending in `.`, `?`, `!`, `…`, `。`, `！`, or `？` closes one. */
export function sentenceSpans(words) {
  const spans = []
  let start = 0
  words.forEach((w, i) => {
    if (/[.?!…。！？]["'”’)\]»」』）】》〉]*$/.test(w.text)) {
      spans.push([start, i])
      start = i + 1
    }
  })
  return spans
}

/** Sentences of five words or more: a one-word sentence ("1.") cannot be told apart in the export's transcript. */
export function longSentences(words) {
  return sentenceSpans(words).filter(([a, b]) => b - a + 1 >= 5)
}

export const normalizeText = (s) =>
  s
    .toLowerCase()
    .replace(/[^\p{L}\p{N}' ]/gu, '')
    .replace(/\s+/g, ' ')
    .trim()

/** The cues of an SRT file: start in seconds and normalized text. */
export function parseSrtCues(srt) {
  return srt
    .replace(/\r/g, '')
    .split(/\n\s*\n/)
    .map((block) => block.trim().split('\n'))
    .filter((lines) => lines.length >= 3)
    .map((lines) => {
      const [a] = lines[1].split(' --> ')
      const [h, m, rest] = a.split(':')
      const [s, ms] = rest.split(',')
      return { start: +h * 3600 + +m * 60 + +s + +ms / 1000, text: normalizeText(lines.slice(2).join(' ')) }
    })
}

const KEPT_SENTENCE_MIN_RATIO = 0.85
const CAPTION_MATCH_MIN_RATIO = 0.8
const CAPTION_MEDIAN_MAX_SECONDS = 0.25
const CAPTION_P90_MAX_SECONDS = 0.5

function ngrams(words, size) {
  const set = new Set()
  for (let i = 0; i + size <= words.length; i++) {
    set.add(words.slice(i, i + size).join(' '))
  }
  return set
}

/**
 * `words`: the source transcript's words ({ text, start, end }); `deleted` and `kept`: sentence spans into them;
 * `heard`: the words of the export's own transcript; `srt`: the captions written for the cut; `keptSeconds`: what
 * the cut timeline keeps; `exportSeconds`: the export's probed duration.
 */
export function judgeTranscriptCut({ words, deleted, kept, heard, srt, keptSeconds, exportSeconds }) {
  const heardText = normalizeText(heard.map((w) => w.text).join(' '))
  const heardWordSet = new Set(heardText ? heardText.split(' ') : [])
  const paddedHeard = ` ${heardText} `
  const sentenceText = ([a, b]) => normalizeText(words.slice(a, b + 1).map((w) => w.text).join(' '))

  // A kept sentence counts as heard when any four consecutive words (or all words if shorter) appear in the export.
  const keptHeardIn = (text) => {
    const w = text ? text.split(' ') : []
    if (w.length === 0) return false
    const spanLen = Math.min(4, w.length)
    for (let i = 0; i + spanLen <= w.length; i++) {
      if (paddedHeard.includes(` ${w.slice(i, i + spanLen).join(' ')} `)) return true
    }
    return false
  }

  const keptSentences = kept.map(sentenceText)
  const keptWordSet = new Set(keptSentences.flatMap((s) => (s ? s.split(' ') : [])))
  const keptBigrams = new Set(keptSentences.flatMap((s) => [...ngrams(s ? s.split(' ') : [], 2)]))
  const keptTrigrams = new Set(keptSentences.flatMap((s) => [...ngrams(s ? s.split(' ') : [], 3)]))

  // Deleted leak detection is intentionally strict: any 4-gram match, any deleted-only trigram or bigram,
  // or leaving distinctive deleted words behind fails the cut.
  const deletedLeakedIn = (text) => {
    const w = text ? text.split(' ') : []
    if (w.length === 0) return false
    for (let i = 0; i + 4 <= w.length; i++) {
      if (paddedHeard.includes(` ${w.slice(i, i + 4).join(' ')} `)) return true
    }
    for (let i = 0; i + 3 <= w.length; i++) {
      const gram = w.slice(i, i + 3).join(' ')
      if (!keptTrigrams.has(gram) && paddedHeard.includes(` ${gram} `)) return true
    }
    for (let i = 0; i + 2 <= w.length; i++) {
      const gram = w.slice(i, i + 2).join(' ')
      if (!keptBigrams.has(gram) && paddedHeard.includes(` ${gram} `)) return true
    }
    const distinctive = Array.from(new Set(w.filter((tok) => tok.length >= 4 && !keptWordSet.has(tok))))
    if (distinctive.length > 0) {
      const leaked = distinctive.filter((tok) => heardWordSet.has(tok))
      if (leaked.length >= Math.max(1, Math.ceil(distinctive.length * 0.35))) return true
    }
    return false
  }

  const deletedSentences = deleted.map(sentenceText)
  const deletedStillHeard = deletedSentences.filter(deletedLeakedIn)
  const keptHeard = keptSentences.filter(keptHeardIn)

  const cues = parseSrtCues(srt)
  // Each cue's first two words, found in the export's own transcript nearest the cue time.
  const offsets = []
  for (const cue of cues) {
    const key = cue.text.split(' ').filter(Boolean).slice(0, 2)
    if (key.length < 2) continue
    let best = null
    for (let i = 0; i + 1 < heard.length; i++) {
      if (normalizeText(heard[i].text) === key[0] && normalizeText(heard[i + 1].text) === key[1]) {
        const d = heard[i].start - cue.start
        if (best === null || Math.abs(d) < Math.abs(best)) best = d
      }
    }
    if (best !== null) offsets.push(best)
  }
  const abs = offsets.map(Math.abs).sort((x, y) => x - y)
  const median = abs.length ? abs[Math.floor(abs.length / 2)] : null
  const p90 = abs.length ? abs[Math.min(abs.length - 1, Math.floor(abs.length * 0.9))] : null
  const checks = {
    deletedSentencesGone: deletedStillHeard.length === 0,
    keptSentencesHeard: kept.length === 0 || keptHeard.length >= Math.ceil(kept.length * KEPT_SENTENCE_MIN_RATIO),
    exportLastsAsLongAsTheKeptSpans: Number.isFinite(exportSeconds) && Math.abs(exportSeconds - keptSeconds) <= 0.1,
    captionsFoundInExport: cues.length > 0 && offsets.length >= Math.ceil(cues.length * CAPTION_MATCH_MIN_RATIO),
    captionsStartWhereHeard:
      median !== null &&
      median <= CAPTION_MEDIAN_MAX_SECONDS &&
      p90 !== null &&
      p90 <= CAPTION_P90_MAX_SECONDS,
  }
  return {
    deleted_sentences: deletedSentences,
    deleted_sentences_still_heard: deletedStillHeard,
    kept_sentences: kept.length,
    kept_sentences_heard: keptHeard.length,
    kept_seconds: keptSeconds,
    export_probe_duration: exportSeconds,
    cues: cues.length,
    cues_matched_in_export: offsets.length,
    caption_offset_median_s: median,
    caption_offset_p90_s: p90,
    caption_offset_max_s: abs.length ? abs[abs.length - 1] : null,
    checks,
    pass: Object.values(checks).every(Boolean),
  }
}
