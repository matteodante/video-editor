import { describe, expect, it } from 'vitest'
import type { MediaTranscript } from '@/types/storage'
import { classifyTranscriptionError, toNativeTranscript } from './native-transcript'

const stored: MediaTranscript = {
  id: 'm1',
  mediaId: 'm1',
  model: 'whisper-base',
  language: 'en',
  quantization: 'fp32',
  text: 'Hello there',
  segments: [
    {
      text: 'Hello there',
      start: 0.5,
      end: 1.6,
      words: [
        { text: 'Hello', start: 0.5, end: 0.9, confidence: 0.9 },
        { text: 'there', start: 1.1, end: 1.6 },
      ],
    },
    { text: 'untimed', start: 2, end: 3 },
  ],
  silences: [{ start: 0, end: 0.45 }],
  createdAt: 1,
  updatedAt: 2,
}

describe('toNativeTranscript', () => {
  it('keeps segments, word timings and silences and drops the storage fields', () => {
    expect(toNativeTranscript(stored)).toEqual({
      language: 'en',
      segments: [
        {
          text: 'Hello there',
          start: 0.5,
          end: 1.6,
          words: [
            { text: 'Hello', start: 0.5, end: 0.9, confidence: 0.9 },
            { text: 'there', start: 1.1, end: 1.6 },
          ],
        },
        { text: 'untimed', start: 2, end: 3, words: [] },
      ],
      silences: [{ start: 0, end: 0.45 }],
    })
  })

  it('leaves silences out of a transcript that has none, so pauses fall back to word gaps', () => {
    const { silences: _silences, ...older } = stored
    expect(toNativeTranscript(older)).not.toHaveProperty('silences')
  })
})

describe('classifyTranscriptionError', () => {
  it('reads the engine and shell rejections', () => {
    expect(classifyTranscriptionError(new Error('over budget: {"neededBytes":1300,"budgetBytes":1250}'))).toEqual({
      kind: 'over-budget',
      neededBytes: 1300,
      budgetBytes: 1250,
    })
    expect(classifyTranscriptionError(new Error('cancelled')).kind).toBe('cancelled')
    expect(classifyTranscriptionError(new Error('model download cancelled')).kind).toBe('download-cancelled')
    expect(
      classifyTranscriptionError(new Error('model missing: whisper-base (encoder_model.onnx is not installed)')).kind,
    ).toBe('model-missing')
    expect(
      classifyTranscriptionError(new Error('checksum mismatch for vocab.json: expected sha256 aa, got bb')).kind,
    ).toBe('checksum-mismatch')
    expect(classifyTranscriptionError(new Error('inference runtime missing: /x/libonnxruntime.dylib')).kind).toBe(
      'runtime-missing',
    )
    expect(classifyTranscriptionError(new Error('Error invoking remote method: boom'))).toEqual({
      kind: 'other',
      message: 'Error invoking remote method: boom',
    })
  })
})
