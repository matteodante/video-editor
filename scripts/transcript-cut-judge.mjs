// Judges a text-based cut by what its export says, for `check-transcript-cuts.mjs` (the `editor` CLI) and
// `desktop/scripts/live-transcript.mjs` (the desktop app): the deleted sentences are gone, the kept ones are still
// heard, the export lasts as long as the kept spans, and each caption starts where its words are heard in the export.

/** The [first, last] word indices of each sentence: a word ending in `.`, `?`, `!` or `…` closes one. */
export function sentenceSpans(words) {
  const spans = []
  let start = 0
  words.forEach((w, i) => {
    if (/[.?!…]["'”’)\]]*$/.test(w.text)) {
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
    .replace(/[^a-z0-9' ]/g, '')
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

/**
 * `words`: the source transcript's words ({ text, start, end }); `deleted` and `kept`: sentence spans into them;
 * `heard`: the words of the export's own transcript; `srt`: the captions written for the cut; `keptSeconds`: what
 * the cut timeline keeps; `exportSeconds`: the export's probed duration.
 */
export function judgeTranscriptCut({ words, deleted, kept, heard, srt, keptSeconds, exportSeconds }) {
  const heardText = normalizeText(heard.map((w) => w.text).join(' '))
  const sentenceText = ([a, b]) => normalizeText(words.slice(a, b + 1).map((w) => w.text).join(' '))
  // A sentence counts as heard when any four of its words in a row appear in the export's transcript, so a word the
  // second pass hears differently neither hides a cut that failed nor flags one that worked.
  const heardIn = (text) => {
    const w = text.split(' ')
    for (let i = 0; i + 4 <= w.length; i++) if (` ${heardText} `.includes(` ${w.slice(i, i + 4).join(' ')} `)) return true
    return false
  }
  const deletedSentences = deleted.map(sentenceText)
  const deletedStillHeard = deletedSentences.filter(heardIn)
  const keptHeard = kept.map(sentenceText).filter(heardIn)

  const cues = parseSrtCues(srt)
  // Each cue's first two words, found in the export's own transcript nearest the cue time.
  const offsets = []
  for (const cue of cues) {
    const key = cue.text.split(' ').slice(0, 2)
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
  const checks = {
    deletedSentencesGone: deletedStillHeard.length === 0,
    keptSentencesHeard: keptHeard.length >= Math.ceil(kept.length / 2),
    exportLastsAsLongAsTheKeptSpans: Number.isFinite(exportSeconds) && Math.abs(exportSeconds - keptSeconds) <= 0.1,
    captionsFoundInExport: offsets.length >= Math.ceil(cues.length / 2),
    captionsStartWhereHeard: median !== null && median <= 0.3,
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
    caption_offset_p90_s: abs.length ? abs[Math.floor(abs.length * 0.9)] : null,
    caption_offset_max_s: abs.length ? abs[abs.length - 1] : null,
    checks,
    pass: Object.values(checks).every(Boolean),
  }
}
