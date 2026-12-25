import { afterEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import { buildDroppedMediaTimelineItem, getDroppedMediaDurationInFrames } from '@/features/timeline/utils/dropped-media'
import { addItem } from '@/features/timeline/stores/actions/item-mutation-actions'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { getSupportedMediaFormatLabels } from './media-file-picker'
import { getLinkedFilePath, rememberHandleFilePath } from '../services/linked-media-source'
import { getMediaType, getMimeType, isGltfMime, validateMediaFileContent } from './validation'

afterEach(() => {
  vi.restoreAllMocks()
})

describe('glTF / GLB media import and timeline placement', () => {
  it('recognizes .glb and .gltf MIME types, media types, and picker labels', () => {
    expect(getMimeType({ name: 'hero.glb', type: '' })).toBe('model/gltf-binary')
    expect(getMimeType({ name: 'scene.gltf', type: 'application/json' })).toBe('model/gltf+json')
    expect(isGltfMime('model/gltf-binary')).toBe(true)
    expect(isGltfMime('model/gltf+json')).toBe(true)
    expect(getMediaType('model/gltf-binary')).toBe('gltf')
    expect(getMediaType('model/gltf+json')).toBe('gltf')

    const labels = getSupportedMediaFormatLabels()
    expect(labels).toContain('GLB')
    expect(labels).toContain('glTF')
  })

  it('accepts valid GLB headers and refuses broken GLB or .gltf with missing side files', async () => {
    const validGlb = new Uint8Array(12)
    const view = new DataView(validGlb.buffer)
    view.setUint32(0, 0x46546c67, true) // "glTF"
    view.setUint32(4, 2, true)
    view.setUint32(8, 12, true)
    const goodFile = new File([validGlb], 'cube.glb', { type: 'application/octet-stream' })
    expect(await validateMediaFileContent(goodFile)).toEqual({ valid: true })

    const brokenGlb = new File([new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])], 'bad.glb')
    const badGlbResult = await validateMediaFileContent(brokenGlb)
    expect(badGlbResult.valid).toBe(false)

    const missingSideGltf = new File(
      [
        JSON.stringify({
          asset: { version: '2.0' },
          buffers: [{ uri: 'mesh.bin', byteLength: 42 }],
          images: [{ uri: 'albedo.png' }],
        }),
      ],
      'scene.gltf',
    )
    const missingResult = await validateMediaFileContent(missingSideGltf)
    expect(missingResult.valid).toBe(false)
    expect(missingResult.error).toContain('mesh.bin')
    expect(missingResult.error).toContain('albedo.png')

    const fakeHandle = {} as FileSystemFileHandle
    rememberHandleFilePath(fakeHandle, '/models/scene.gltf')
    expect(getLinkedFilePath(goodFile, fakeHandle)).toBe('/models/scene.gltf')
  })

  it('builds a 3D GltfItem and dispatches addGltfModel when dropped onto the timeline', () => {
    const media: MediaMetadata = {
      id: 'm-cube',
      storageType: 'path',
      filePath: '/models/cube.glb',
      fileName: 'cube.glb',
      fileSize: 1024,
      mimeType: 'model/gltf-binary',
      duration: 0,
      width: 0,
      height: 0,
      fps: 30,
      codec: 'gltf',
      bitrate: 0,
      tags: [],
      createdAt: 0,
      updatedAt: 0,
    }
    const duration = getDroppedMediaDurationInFrames(media, 'gltf', 30)
    expect(duration).toBe(90)

    const item = buildDroppedMediaTimelineItem({
      media,
      mediaId: media.id,
      mediaType: 'gltf',
      label: 'cube.glb',
      timelineFps: 30,
      blobUrl: '',
      canvasWidth: 1280,
      canvasHeight: 720,
      placement: { trackId: 't0', from: 15, durationInFrames: duration },
    })
    expect(item.type).toBe('gltf')
    expect(item.mediaId).toBe('m-cube')
    expect((item as { transform3d?: { is3d?: boolean } }).transform3d?.is3d).toBe(true)

    useItemsStore.getState().setTracks([
      { id: 't0', name: 'V1', kind: 'video', height: 64, locked: false, visible: true, muted: false, solo: false, order: 0, items: [] },
    ])
    useItemsStore.getState().setItems([])

    const submitted: EditorCommand[] = []
    vi.spyOn(useSessionStore.getState(), 'submitTypedCommand').mockImplementation((cmd) => {
      if (Array.isArray(cmd)) submitted.push(...cmd)
      else submitted.push(cmd as EditorCommand)
      return undefined as never
    })

    addItem(item)
    expect(submitted).toHaveLength(1)
    expect(submitted[0]).toMatchObject({
      op: 'addGltfModel',
      id: item.id,
      track_id: 't0',
      from: 15,
      duration_in_frames: 90,
      media_id: 'm-cube',
      scale: 1,
      ibl_intensity: 1,
      casts_shadows: true,
      receives_shadows: true,
      position: [0, 0, 0],
      rotation: [0, 0, 0],
    })
  })
})
