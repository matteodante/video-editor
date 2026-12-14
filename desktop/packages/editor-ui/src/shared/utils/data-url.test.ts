import { describe, expect, it } from 'vitest'
import { dataUrlToBlob } from './data-url'

describe('dataUrlToBlob', () => {
  it('decodes base64 PNG data URLs without fetch', async () => {
    const raw = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    const base64 = btoa(String.fromCharCode(...raw))
    const blob = dataUrlToBlob(`data:image/png;base64,${base64}`)

    expect(blob.type).toBe('image/png')
    expect(new Uint8Array(await blob.arrayBuffer())).toEqual(raw)
  })

  it('decodes percent-encoded UTF-8 data URLs with default MIME type', async () => {
    const blob = dataUrlToBlob('data:,hello%20world')

    expect(blob.type).toBe('text/plain;charset=us-ascii')
    expect(await blob.text()).toBe('hello world')
  })

  it('rejects non-data URLs and malformed data URLs', () => {
    expect(() => dataUrlToBlob('https://example.com/a.png')).toThrow('Expected a data: URL')
    expect(() => dataUrlToBlob('data:image/png;base64')).toThrow('missing comma separator')
  })
})
