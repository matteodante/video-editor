import { describe, expect, it } from 'vitest'
import {
  extractMatroskaTextSubtitleTracks,
  extractMatroskaTextSubtitleTracksFromBlob,
} from './matroska-subtitles'

function concatBytes(...parts: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const total = parts.reduce((sum, p) => sum + p.length, 0)
  const out = new Uint8Array(new ArrayBuffer(total))
  let offset = 0
  for (const p of parts) {
    out.set(p, offset)
    offset += p.length
  }
  return out
}

function encodeSizeVint(len: number): Uint8Array {
  if (len < 0x7f) return new Uint8Array([0x80 | len])
  if (len < 0x3fff) return new Uint8Array([0x40 | (len >> 8), len & 0xff])
  throw new Error('length too large for test helper')
}

function encodeElement(idBytes: number[], payload: Uint8Array, unknownSize = false): Uint8Array {
  const sizeBytes = unknownSize ? new Uint8Array([0xff]) : encodeSizeVint(payload.length)
  return concatBytes(new Uint8Array(idBytes), sizeBytes, payload)
}

function encodeAscii(text: string): Uint8Array {
  return new TextEncoder().encode(text)
}

function makeSimpleBlock(trackNum: number, relTimecodeMs: number, text: string): Uint8Array {
  const payload = encodeAscii(text)
  const header = new Uint8Array([
    0x80 | trackNum,
    (relTimecodeMs >> 8) & 0xff,
    relTimecodeMs & 0xff,
    0x00,
  ])
  return encodeElement([0xa3], concatBytes(header, payload))
}

function buildUnknownSizeMkv(): Uint8Array<ArrayBuffer> {
  const ebml = encodeElement([0x1a, 0x45, 0xdf, 0xa3], new Uint8Array([0x42, 0x86, 0x81, 0x01]))
  const info = encodeElement(
    [0x15, 0x49, 0xa9, 0x66],
    encodeElement([0x2a, 0xd7, 0xb1], new Uint8Array([0x0f, 0x42, 0x40])), // 1_000_000 ns = 1 ms
  )
  const trackEntry = encodeElement(
    [0xae],
    concatBytes(
      encodeElement([0xd7], new Uint8Array([1])), // TrackNumber = 1
      encodeElement([0x83], new Uint8Array([17])), // TrackType = subtitle (17)
      encodeElement([0x86], encodeAscii('S_TEXT/UTF8')), // CodecID
      encodeElement([0x22, 0xb5, 0x9c], encodeAscii('eng')), // Language
    ),
  )
  const tracks = encodeElement([0x16, 0x54, 0xae, 0x6b], trackEntry)

  // Cluster 1: unknown-size 1-byte VINT (0xFF), timecode 1000 ms, cue "First line"
  const cluster1 = encodeElement(
    [0x1f, 0x43, 0xb6, 0x75],
    concatBytes(
      encodeElement([0xe7], new Uint8Array([0x03, 0xe8])), // Timecode = 1000
      makeSimpleBlock(1, 0, 'First line'),
    ),
    true,
  )
  // Cluster 2: unknown-size 1-byte VINT (0xFF), timecode 5000 ms, cue "Second line"
  const cluster2 = encodeElement(
    [0x1f, 0x43, 0xb6, 0x75],
    concatBytes(
      encodeElement([0xe7], new Uint8Array([0x13, 0x88])), // Timecode = 5000
      makeSimpleBlock(1, 500, 'Second line'),
    ),
    true,
  )

  // Segment with 8-byte unknown-size VINT (0x01 FF FF FF FF FF FF FF)
  const segmentHeader = new Uint8Array([
    0x18, 0x53, 0x80, 0x67,
    0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
  ])
  return concatBytes(ebml, segmentHeader, info, tracks, cluster1, cluster2)
}

describe('matroska-subtitles unknown-size VINT support (DATA-67)', () => {
  it('extracts subtitle cues across unknown-size Segment and multiple unknown-size Clusters from ArrayBuffer and Blob', async () => {
    const mkv = buildUnknownSizeMkv()
    const buf = mkv.buffer.slice(mkv.byteOffset, mkv.byteOffset + mkv.byteLength)

    const fromBuffer = extractMatroskaTextSubtitleTracks(buf)
    expect(fromBuffer).toHaveLength(1)
    expect(fromBuffer[0]?.language).toBe('eng')
    expect(fromBuffer[0]?.cues.map((c) => [c.startSeconds, c.text])).toEqual([
      [1, 'First line'],
      [5.5, 'Second line'],
    ])

    const fromBlob = await extractMatroskaTextSubtitleTracksFromBlob(new Blob([mkv]))
    expect(fromBlob).toHaveLength(1)
    expect(fromBlob[0]?.cues.map((c) => [c.startSeconds, c.text])).toEqual([
      [1, 'First line'],
      [5.5, 'Second line'],
    ])
  })
})
