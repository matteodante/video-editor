import { describe, expect, it } from 'vitest'
import { getMediaType } from '../utils/validation'
import { mediaSelectionRange, supportsSourceMonitor } from './media-grid-actions'

describe('media grid double click', () => {
  it.each(['model/gltf-binary', 'model/gltf+json', 'application/octet-stream'])(
    'does not open unsupported %s in the source monitor',
    (mime) => expect(supportsSourceMonitor(getMediaType(mime))).toBe(false),
  )
  it.each(['video/mp4', 'audio/wav', 'image/png', 'application/lottie+json'])(
    'opens %s in the source monitor',
    (mime) => expect(supportsSourceMonitor(getMediaType(mime))).toBe(true),
  )
})

it('rejects a filtered-out Shift anchor and allows a range from the new click', () => {
  const visible = [{ id: 'b' }, { id: 'c' }, { id: 'd' }]
  const first = mediaSelectionRange(visible, 'a', 'd')
  expect(first).toEqual({ mediaIds: ['d'], anchor: 'd' })
  expect(mediaSelectionRange(visible, first.anchor, 'b')).toEqual({
    mediaIds: ['b', 'c', 'd'],
    anchor: 'd',
  })
})
