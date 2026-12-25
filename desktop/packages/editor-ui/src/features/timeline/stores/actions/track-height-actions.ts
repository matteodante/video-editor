import type { TimelineTrack } from '@/types/timeline'
import { useEditorStore, type TrackSizePreset } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore } from '../items-store'
import {
  clearAllTrackHeightOverrides,
  clearTrackHeightOverride,
  setTrackHeightOverride,
} from '../../utils/track-heights'

export function refreshTrackHeights(): void {
  useItemsStore.getState().setTracks(useItemsStore.getState().tracks)
}

export function commitTrackHeights(nextTracks: TimelineTrack[]): void {
  const previousById = new Map(useItemsStore.getState().tracks.map((track) => [track.id, track]))

  for (const track of nextTracks) {
    if (previousById.get(track.id)?.height === track.height) continue
    setTrackHeightOverride(track.id, track.height)
  }

  useItemsStore.getState().setTracks(nextTracks)
}

export function applyTrackSizePreset(preset: TrackSizePreset): void {
  usePlaybackStore.getState().setPreviewFrame(null)
  useEditorStore.getState().setTrackSizePreset(preset)
  clearAllTrackHeightOverrides()
  refreshTrackHeights()
}

export function resetTrackHeights(trackId: string, applyToAll: boolean): void {
  usePlaybackStore.getState().setPreviewFrame(null)

  if (applyToAll) {
    clearAllTrackHeightOverrides()
  } else {
    clearTrackHeightOverride(trackId)
  }

  refreshTrackHeights()
}
