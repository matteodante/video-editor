import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

type Picture = { source: string; picture: HTMLCanvasElement }
const PictureContext = createContext<{ current: Picture | undefined } | null>(null)

export function ProgramPictureScope({ children }: { children: ReactNode }) {
  const handoff = useRef<Picture | undefined>(undefined)
  return <PictureContext.Provider value={handoff}>{children}</PictureContext.Provider>
}

function takePicture(previous: HTMLCanvasElement | null) {
  if (!previous?.width || !previous.height) return
  const still = document.createElement('canvas')
  const scale = Math.min(1, 1280 / previous.width, 720 / previous.height)
  still.width = Math.max(1, Math.round(previous.width * scale))
  still.height = Math.max(1, Math.round(previous.height * scale))
  const context = still.getContext('2d')
  if (!context) return
  context.drawImage(previous, 0, 0, still.width, still.height)
  still.className = 'pointer-events-none absolute inset-0 size-full'
  still.setAttribute('aria-hidden', 'true')
  return still
}

export function ProgramSurface({
  source, children,
}: {
  source: string
  children: (reveal: () => void) => ReactNode
}) {
  const { t } = useTranslation()
  const handoff = useContext(PictureContext)
  const ref = useRef<HTMLDivElement>(null)
  const still = useRef<HTMLCanvasElement | undefined>(undefined)
  const [pending, setPending] = useState(true)

  useLayoutEffect(() => {
    if (!handoff) return
    const holder = ref.current!
    still.current = handoff.current?.source === source ? handoff.current.picture : undefined
    handoff.current = undefined
    if (still.current) holder.appendChild(still.current)
    return () => {
      const picture = still.current ?? takePicture(holder.querySelector('canvas'))
      still.current?.remove()
      if (!picture) return
      handoff.current = { source, picture }
    }
  }, [handoff, source])

  function reveal() {
    if (!pending) return
    still.current?.remove()
    still.current = undefined
    setPending(false)
  }

  return (
    <div ref={ref} className="relative size-full">
      {children(reveal)}
      {pending && (
        <span role="status" data-preview-pending className="pointer-events-none absolute bottom-1 right-1 z-10 rounded bg-black/70 px-2 py-1 text-xs text-white">
          {t('common.loading')}
        </span>
      )}
    </div>
  )
}
