import { buildAudioConstraints } from './mic-recorder'
import { createMicLevelMeter } from './meter'

export interface MicMonitorHandle {
  stop: () => void
}

export interface MicMonitorOptions {
  deviceId?: string
  noiseSuppression?: boolean
  autoGainControl?: boolean
  onLevel: (level: number) => void
}

export async function startMicLevelMonitor(options: MicMonitorOptions): Promise<MicMonitorHandle> {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: buildAudioConstraints(options),
    video: false,
  })

  const stopMeter = createMicLevelMeter(stream, options.onLevel)
  let stopped = false

  return {
    stop() {
      if (stopped) return
      stopped = true
      stopMeter()
      for (const track of stream.getTracks()) {
        track.stop()
      }
    },
  }
}
