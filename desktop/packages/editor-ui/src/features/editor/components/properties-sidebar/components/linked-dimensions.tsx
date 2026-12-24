import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link2, Link2Off } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/shared/ui/cn'
import { NumberInput } from './number-input'
import { resizeCanvas, type CanvasSize, type CanvasSizeLimits } from './resize-canvas'

interface LinkedDimensionsProps extends CanvasSize {
  limits: CanvasSizeLimits
  onChange: (size: CanvasSize) => void
}

/** Width and height of a canvas. The chain keeps its shape while one side is typed. */
export function LinkedDimensions({ width, height, limits, onChange }: LinkedDimensionsProps) {
  const { t } = useTranslation()
  const [linked, setLinked] = useState(false)
  const resize = (side: keyof CanvasSize, value: number) =>
    onChange(resizeCanvas({ width, height }, side, value, linked, limits))

  return (
    <div className="grid min-w-0 flex-1 grid-cols-[1fr_auto_1fr] items-center gap-1">
      <NumberInput
        value={width}
        onChange={(value) => resize('width', value)}
        label="W"
        unit="px"
        min={limits.min.width}
        max={limits.max.width}
        step={2}
        data-testid="canvas-width"
      />
      <Button
        variant="ghost"
        size="icon"
        className={cn('h-7 w-7', linked && 'text-primary')}
        onClick={() => setLinked((current) => !current)}
        aria-pressed={linked}
        title={t(linked ? 'editor.layoutSection.unlockAspect' : 'editor.layoutSection.lockAspect')}
        data-testid="canvas-link-sides"
      >
        {linked ? <Link2 className="h-3.5 w-3.5" /> : <Link2Off className="h-3.5 w-3.5" />}
      </Button>
      <NumberInput
        value={height}
        onChange={(value) => resize('height', value)}
        label="H"
        unit="px"
        min={limits.min.height}
        max={limits.max.height}
        step={2}
        data-testid="canvas-height"
      />
    </div>
  )
}
