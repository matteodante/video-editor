import { memo } from 'react'
import { createPortal } from 'react-dom'
import { useIoRangeReadoutStore } from './io-range-readout-store'

export const IoDragReadout = memo(function IoDragReadout() {
  const readout = useIoRangeReadoutStore((s) => s.readout)
  if (!readout) return null

  return createPortal(
    <div
      className="pointer-events-none fixed z-[10000] min-w-[58px] rounded-sm bg-neutral-950/90 px-1.5 py-0.5 text-center font-mono text-[11px] font-semibold leading-tight text-white shadow-[0_2px_8px_rgba(0,0,0,0.45)] ring-1 ring-white/15 tabular-nums"
      style={{
        left: readout.x,
        top: readout.y - 16,
        transform: 'translate(-50%, -100%)',
      }}
    >
      {readout.label}
    </div>,
    document.body,
  )
})
