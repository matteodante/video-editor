import type { EditorCommand } from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { getHostBridge } from '@/studio/desktop/bridge'
import { useSessionStore, useTimelineSettingsStore } from './deps/timeline'
import type { StripDspCommand } from './model/dsp-model'
import type { AutomationLane } from './model/mixer-model'

/**
 * Applies a mixer command in the engine (the session re-projects the stores, undo comes with it). The
 * engine's refusal reaches the user as a toast; resolves whether the command applied.
 */
export async function runMixerCommand(command: EditorCommand, label: string): Promise<boolean> {
  try {
    await useSessionStore.getState().dispatchCommand(command, { type: label })
    useTimelineSettingsStore.getState().markDirty()
    return true
  } catch (error) {
    toast.error(i18n.t('audioMixer.errors.commandFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
    return false
  }
}

/** Dispatches a single command or an atomic batch of mixer commands as one undo step. */
export function runMixerCommands(commands: readonly EditorCommand[], label: string): Promise<boolean> {
  if (commands.length === 0) return Promise.resolve(true)
  if (commands.length === 1) return runMixerCommand(commands[0]!, label)
  return runMixerCommand({ op: 'batch', commands: [...commands] }, label)
}

/** Dispatches a typed channel-strip DSP command through the authoritative Rust session. */
export function runDspCommand(command: StripDspCommand, label: string): Promise<boolean> {
  return runMixerCommand(command as unknown as EditorCommand, label)
}

/** Plays a fader or pan move on a strip ahead of the command that commits it. */
export function setStripLive(stripId: string, lane: AutomationLane, value: number): void {
  const audio = getHostBridge()?.audio
  if (lane === 'volume') audio?.setMixerLive?.(stripId, value, undefined)
  else audio?.setMixerLive?.(stripId, undefined, value)
}

export function releaseStripLive(stripId: string): void {
  getHostBridge()?.audio?.releaseMixerLive?.(stripId)
}

/** Commits a fader or pan value as the strip's static value. */
export function commitStripValue(stripId: string, lane: AutomationLane, value: number): Promise<boolean> {
  const command: EditorCommand =
    lane === 'volume'
      ? { op: 'updateMixerStrip', strip_id: stripId, volume: value }
      : { op: 'updateMixerStrip', strip_id: stripId, pan: value }
  return runMixerCommand(command, lane === 'volume' ? 'SET_MIXER_VOLUME' : 'SET_MIXER_PAN')
}

/** Writes a touch pass (`[frame, value]` in frame order) over the lane. */
export function commitTouchPass(
  stripId: string,
  lane: AutomationLane,
  points: readonly (readonly [number, number])[],
): Promise<boolean> {
  if (points.length === 0) return Promise.resolve(false)
  return runMixerCommand(
    { op: 'recordAutomation', strip_id: stripId, lane, points: points.map(([f, v]) => [f, v]) },
    'RECORD_MIXER_AUTOMATION',
  )
}

export function clearAutomationLane(stripId: string, lane: AutomationLane): void {
  void runMixerCommand(
    { op: 'setAutomation', strip_id: stripId, lane, keyframes: [] },
    'CLEAR_MIXER_AUTOMATION',
  )
}
