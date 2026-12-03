/**
 * Machine load for the bench scripts: the busy share of all CPU cores from two `os.cpus()` snapshots (`os.loadavg()`
 * is always 0 on Windows), the NVIDIA GPU state, and the idle gate that holds each timed repetition until the
 * machine is quiet, so no repetition times someone else's work.
 *
 * Gate flags: --max-idle-load=PCT (default 5) is the highest CPU busy share a sample may show before a timed
 * repetition starts; --idle-attempts=N (default 40) bounds the samples, each 2 s long and 3 s apart, after which the
 * run fails.
 */
import { execFileSync } from 'node:child_process'
import os from 'node:os'

const SAMPLE_MS = 2000
const PAUSE_MS = 3000

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

export function gpuState() {
  let line = ''
  try {
    line = execFileSync(
      'nvidia-smi',
      ['--query-gpu=temperature.gpu,utilization.gpu,pstate,clocks.sm,encoder.stats.sessionCount', '--format=csv,noheader,nounits'],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] },
    ).split(/\r?\n/)[0]
  } catch {
    return null
  }
  if (!line) return null
  const [tempC, utilPct, pstate, smMhz, encoderSessions] = line.split(',').map((s) => s.trim())
  return { tempC: Number(tempC), utilPct: Number(utilPct), pstate, smMhz: Number(smMhz), encoderSessions: Number(encoderSessions) }
}

/** The busy share of all CPU cores over `ms` milliseconds, in percent with one decimal. */
export async function cpuBusyPct(ms = SAMPLE_MS) {
  const a = os.cpus()
  await sleep(ms)
  let busy = 0
  let total = 0
  os.cpus().forEach((c, i) => {
    for (const [k, v] of Object.entries(c.times)) {
      const d = v - a[i].times[k]
      total += d
      if (k !== 'idle') busy += d
    }
  })
  return Number(((100 * busy) / total).toFixed(1))
}

/** The CPU busy share and the GPU state, as a report's `machine.loadBefore` and `machine.loadAfter` hold them. */
export async function loadSnapshot() {
  return { cpuBusyPct: await cpuBusyPct(), gpu: gpuState() }
}

/** The gate the command line asks for, as the report's `idleGate` records it. */
export function idleGateFromArgs(argv = process.argv) {
  const value = (prefix) => argv.find((a) => a.startsWith(prefix))?.slice(prefix.length)
  const maxCpuBusyPct = Number(value('--max-idle-load=') ?? 5)
  const attempts = Number(value('--idle-attempts=') ?? 40)
  if (!(maxCpuBusyPct >= 0 && maxCpuBusyPct <= 100)) {
    throw new Error(`--max-idle-load must be a percent from 0 to 100, not ${value('--max-idle-load=')}`)
  }
  if (!Number.isInteger(attempts) || attempts < 1) {
    throw new Error(`--idle-attempts must be a whole number of at least 1, not ${value('--idle-attempts=')}`)
  }
  return { maxCpuBusyPct, attempts, sampleSec: SAMPLE_MS / 1000, pauseSec: PAUSE_MS / 1000 }
}

/**
 * Waits until one CPU sample is at or under the gate's limit and returns it: the load the repetition starts on, the
 * samples it took, and the seconds spent in the gate. Throws once `attempts` samples in a row were busy.
 */
export async function waitForIdle(gate, label) {
  const start = Date.now()
  const busy = []
  for (let attempt = 1; attempt <= gate.attempts; attempt++) {
    const pct = await cpuBusyPct(gate.sampleSec * 1000)
    if (pct <= gate.maxCpuBusyPct) {
      return { cpuBusyPct: pct, attempts: attempt, waitedSec: Number(((Date.now() - start) / 1000).toFixed(1)) }
    }
    busy.push(pct)
    console.log(`[${label}] machine busy: CPU ${pct}% > ${gate.maxCpuBusyPct}% (sample ${attempt}/${gate.attempts})`)
    if (attempt < gate.attempts) await sleep(gate.pauseSec * 1000)
  }
  throw new Error(
    `[${label}] the machine stayed busy for ${gate.attempts} samples in a row (last CPU ${busy.slice(-5).join('%, ')}%, ` +
      `limit ${gate.maxCpuBusyPct}%): close what is running and start again, or pass a higher --max-idle-load`,
  )
}
