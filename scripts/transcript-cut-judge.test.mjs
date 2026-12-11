import assert from 'node:assert/strict'
import test from 'node:test'
import { judgeTranscriptCut, sentenceSpans } from './transcript-cut-judge.mjs'

function makeWords(sentences) {
  const words = []
  let t = 0
  for (const sentence of sentences) {
    for (const token of sentence.split(' ')) {
      words.push({ text: token, start: t, end: t + 0.4 })
      t += 0.5
    }
  }
  return words
}

function makeSrt(cues) {
  const fmt = (sec) => {
    const ms = Math.round(sec * 1000)
    const s = Math.floor(ms / 1000)
    const rem = ms % 1000
    return `00:00:${String(s).padStart(2, '0')},${String(rem).padStart(3, '0')}`
  }
  return cues.map((c, i) => `${i + 1}\n${fmt(c.start)} --> ${fmt(c.end)}\n${c.text}`).join('\n\n')
}

const SOURCE_SENTENCES = [
  'Alpha bravo charlie delta echo.',
  'Quantum mechanics explains subatomic particles.',
  'Foxtrot golf hotel india juliet.',
  'Kilo lima mike november oscar.',
  'Papa quebec romeo sierra tango.',
]

test('clean cut passes all tightened checks', () => {
  const words = makeWords(SOURCE_SENTENCES)
  const spans = sentenceSpans(words)
  const deleted = [spans[1]]
  const kept = [spans[0], spans[2], spans[3], spans[4]]
  const heard = makeWords([
    SOURCE_SENTENCES[0],
    SOURCE_SENTENCES[2],
    SOURCE_SENTENCES[3],
    SOURCE_SENTENCES[4],
  ])
  const srt = makeSrt([
    { start: 0.0, end: 2.4, text: SOURCE_SENTENCES[0] },
    { start: 2.5, end: 4.9, text: SOURCE_SENTENCES[2] },
    { start: 5.0, end: 7.4, text: SOURCE_SENTENCES[3] },
    { start: 7.5, end: 9.9, text: SOURCE_SENTENCES[4] },
  ])

  const result = judgeTranscriptCut({
    words,
    deleted,
    kept,
    heard,
    srt,
    keptSeconds: 10.0,
    exportSeconds: 10.02,
  })
  assert.equal(result.pass, true)
  assert.deepEqual(result.deleted_sentences_still_heard, [])
  assert.equal(result.kept_sentences_heard, 4)
})

test('missing half the kept sentences fails (#46)', () => {
  const words = makeWords(SOURCE_SENTENCES)
  const spans = sentenceSpans(words)
  const deleted = [spans[1]]
  const kept = [spans[0], spans[2], spans[3], spans[4]]
  // Only 2 of 4 kept sentences survive in the export.
  const heard = makeWords([SOURCE_SENTENCES[0], SOURCE_SENTENCES[2]])
  const srt = makeSrt([
    { start: 0.0, end: 2.4, text: SOURCE_SENTENCES[0] },
    { start: 2.5, end: 4.9, text: SOURCE_SENTENCES[2] },
  ])

  const result = judgeTranscriptCut({
    words,
    deleted,
    kept,
    heard,
    srt,
    keptSeconds: 5.0,
    exportSeconds: 5.0,
  })
  assert.equal(result.checks.keptSentencesHeard, false)
  assert.equal(result.pass, false)
})

test('leaving deleted words behind fails even when fewer than four consecutive words remain (#46)', () => {
  const words = makeWords(SOURCE_SENTENCES)
  const spans = sentenceSpans(words)
  const deleted = [spans[1]]
  const kept = [spans[0], spans[2], spans[3], spans[4]]
  // Two deleted words ("Quantum mechanics") leaked into the export.
  const heard = makeWords([
    SOURCE_SENTENCES[0],
    'Quantum mechanics.',
    SOURCE_SENTENCES[2],
    SOURCE_SENTENCES[3],
    SOURCE_SENTENCES[4],
  ])
  const srt = makeSrt([
    { start: 0.0, end: 2.4, text: SOURCE_SENTENCES[0] },
    { start: 3.5, end: 5.9, text: SOURCE_SENTENCES[2] },
    { start: 6.0, end: 8.4, text: SOURCE_SENTENCES[3] },
    { start: 8.5, end: 10.9, text: SOURCE_SENTENCES[4] },
  ])

  const result = judgeTranscriptCut({
    words,
    deleted,
    kept,
    heard,
    srt,
    keptSeconds: 11.0,
    exportSeconds: 11.0,
  })
  assert.equal(result.checks.deletedSentencesGone, false)
  assert.equal(result.pass, false)
})

test('missing half the captions or severe p90 caption drift fails (#46)', () => {
  const words = makeWords(SOURCE_SENTENCES)
  const spans = sentenceSpans(words)
  const deleted = [spans[1]]
  const kept = [spans[0], spans[2], spans[3], spans[4]]
  const heard = makeWords([
    SOURCE_SENTENCES[0],
    SOURCE_SENTENCES[2],
    SOURCE_SENTENCES[3],
    SOURCE_SENTENCES[4],
  ])
  // Only 2 of 4 cues match, and one has > 1s drift.
  const srt = makeSrt([
    { start: 0.0, end: 2.4, text: SOURCE_SENTENCES[0] },
    { start: 3.8, end: 5.0, text: SOURCE_SENTENCES[2] },
    { start: 5.0, end: 7.4, text: 'Unmatched caption alpha.' },
    { start: 7.5, end: 9.9, text: 'Unmatched caption beta.' },
  ])

  const result = judgeTranscriptCut({
    words,
    deleted,
    kept,
    heard,
    srt,
    keptSeconds: 10.0,
    exportSeconds: 10.0,
  })
  assert.equal(result.checks.captionsFoundInExport, false)
  assert.equal(result.checks.captionsStartWhereHeard, false)
  assert.equal(result.pass, false)
})
