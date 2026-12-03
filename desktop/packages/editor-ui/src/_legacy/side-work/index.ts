import { cpuLaneWidth, decodeLaneWidth, motionLaneWidth, SideWorkScheduler } from './scheduler'
import { probeEngineLanes } from './engine-probe'
import { startActivityHolds } from './activity-holds'

function machine(): { cores: number; memoryGb: number } {
  const nav = typeof navigator === 'undefined' ? undefined : navigator
  const cores = nav?.hardwareConcurrency || 4
  const memoryGb = (nav as (Navigator & { deviceMemory?: number }) | undefined)?.deviceMemory ?? 4
  return { cores, memoryGb }
}

let instance: SideWorkScheduler | null = null

export function getSideWork(): SideWorkScheduler {
  if (instance) return instance
  const { cores, memoryGb } = machine()
  const scheduler = new SideWorkScheduler({
    transcode: 1,
    decode: decodeLaneWidth(cores),
    cpu: cpuLaneWidth(cores, memoryGb),
    motion: motionLaneWidth(memoryGb),
  })
  instance = scheduler
  void probeEngineLanes().then((probe) => {
    scheduler.setWidth('transcode', probe.transcode)
  })
  startActivityHolds(scheduler)
  return scheduler
}
