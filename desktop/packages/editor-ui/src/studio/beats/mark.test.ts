import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toast } from 'sonner'
import type { SongBeats } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import type { AudioItem } from '@/types/timeline'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { markBeats } from './mark'
import { markBeatsFromMenu } from './menu-action'

const song: AudioItem = {
  id: 'song',
  type: 'audio',
  trackId: 'a1',
  from: 100,
  durationInFrames: 60,
  label: 'Song',
  mediaId: 'm-song',
  src: '',
  sourceStart: 30,
  sourceEnd: 90,
  sourceDuration: 300,
  sourceFps: 30,
  speed: 1,
}

const heard: SongBeats = {
  bpm: 120,
  beatsPerBar: 2,
  beatSeconds: 0.5,
  firstDownbeatSeconds: 0.5,
  downbeatConfidence: 1,
  driftSeconds: 0,
  steady: true,
  beats: [0.5, 1, 1.5, 2, 2.5, 3, 3.5],
  bars: [0.5, 1.5, 2.5, 3.5],
  strengths: [0.9, 0.4, 0.95, 0.3, 0.8, 0.2, 0.9],
}

function installEngine(songBeats: (path: string) => Promise<SongBeats | null>): void {
  vi.stubGlobal('window', { editorHost: { ai: { songBeats } } })
}

describe('markBeats', () => {
  beforeEach(() => {
    useTimelineSettingsStore.setState({ fps: 30 })
    useItemsStore.getState().setItems([song])
    useMarkersStore.getState().setMarkers([])
    const media = { id: 'm-song', storageType: 'path', filePath: '/music/song.wav', fileName: 'song.wav' }
    useMediaLibraryStore.setState({ mediaById: { 'm-song': media as MediaMetadata } })
  })

  afterEach(() => vi.unstubAllGlobals())

  it('marks the beats the clip plays, with the bars in their own colour', async () => {
    const asked: string[] = []
    installEngine(async (path) => {
      asked.push(path)
      return heard
    })

    // The clip plays seconds 1 to 3 of the song from frame 100; the beat at 3 s is past its last frame.
    expect(await markBeats('song')).toEqual({
      beats: [100, 115, 130, 145],
      bars: [115, 145],
      strengths: [0.4, 0.95, 0.3, 0.8],
    })

    expect(asked).toEqual(['/music/song.wav'])
    const { markers } = useMarkersStore.getState()
    expect(markers.map((marker) => marker.frame)).toEqual([100, 115, 130, 145])
    expect(markers[0]!.color).toBe(markers[2]!.color)
    expect(markers[1]!.color).toBe(markers[3]!.color)
    expect(markers[1]!.color).not.toBe(markers[0]!.color)
  })

  it('keeps the marker a frame already has', async () => {
    installEngine(async () => heard)
    useMarkersStore.getState().setMarkers([{ id: 'mine', frame: 115, color: '#FFFFFF', label: 'drop' }])

    await markBeats('song')

    const { markers } = useMarkersStore.getState()
    expect(markers).toHaveLength(4)
    expect(markers.find((marker) => marker.frame === 115)).toMatchObject({ id: 'mine', label: 'drop' })
  })

  it('marks nothing in a sound without a beat, and reports an analysis that failed', async () => {
    installEngine(async () => null)
    expect(await markBeats('song')).toEqual({ beats: [], bars: [], strengths: [] })

    installEngine(async () => {
      throw new Error('model missing: beat-this-small')
    })
    await expect(markBeats('song')).rejects.toThrow('beat-this-small')
    expect(useMarkersStore.getState().markers).toEqual([])
  })

  it('marks only strong beats (strength >= 0.65) or bars only when requested, including on reversed clips', async () => {
    installEngine(async () => heard)

    await markBeats('song', 'strong')
    expect(useMarkersStore.getState().markers.map((m) => m.frame)).toEqual([115, 145])

    // Reversed clip: seconds 3.0 down to 1.0 -> beats at 3.0s (0.2), 2.5s (0.8), 2.0s (0.3), 1.5s (0.95).
    useMarkersStore.getState().setMarkers([])
    useItemsStore.getState().setItems([{ ...song, isReversed: true }])
    const rev = await markBeats('song', 'strong')
    expect(rev.beats).toEqual([100, 115, 130, 145])
    expect(rev.strengths).toEqual([0.2, 0.8, 0.3, 0.95])
    expect(useMarkersStore.getState().markers.map((m) => m.frame)).toEqual([115, 145])
  })

  it('shows distinct empty-selection toasts for Bars Only vs Strong Beats in markBeatsFromMenu', async () => {
    const infoSpy = vi.spyOn(toast, 'info').mockImplementation(() => '')
    const loadingSpy = vi.spyOn(toast, 'loading').mockImplementation(() => 'toast-1')
    const dismissSpy = vi.spyOn(toast, 'dismiss').mockImplementation(() => '')
    try {
      // Clip has beats, but no bar starts inside its trimmed window, and all beats are soft (< 0.65).
      installEngine(async () => ({
        ...heard,
        bars: [0.5],
        strengths: heard.beats.map(() => 0.2),
      }))

      await markBeatsFromMenu('song', 'bars')
      expect(infoSpy).toHaveBeenLastCalledWith('No bar starts found in this clip')

      await markBeatsFromMenu('song', 'strong')
      expect(infoSpy).toHaveBeenLastCalledWith('No strong beats found in this clip')
    } finally {
      infoSpy.mockRestore()
      loadingSpy.mockRestore()
      dismissSpy.mockRestore()
    }
  })
})
