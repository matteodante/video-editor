import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import { getAnimatablePropertiesForItem } from '@/features/keyframes/utils/animatable-properties'
import { useItemsStore } from '@/features/editor/deps/timeline-store'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import type { TextItem, TimelineItem } from '@/types/timeline'
import type { NumberInput } from '../components'
import { FillSection } from './fill-section'

const radius: ComponentProps<typeof NumberInput>[] = []
vi.mock('../components', () => ({
  PropertySection: ({ children }: React.PropsWithChildren) => children,
  PropertyRow: ({ children }: React.PropsWithChildren) => children,
  SliderInput: () => null,
  NumberInput: (props: ComponentProps<typeof NumberInput>) => {
    radius.push(props)
    return null
  },
}))

const video = makeTimelineVideoItem({ id: 'v' })
const text = {
  ...makeTimelineVideoItem({ id: 't' }),
  type: 'text',
  text: 'Hi',
  color: '#ffffff',
} as unknown as TextItem

function open(items: TimelineItem[]) {
  useItemsStore.getState().setItems(items)
  const onTransformChange = vi.fn()
  renderToStaticMarkup(
    <TooltipProvider>
      <FillSection
        items={items}
        canvas={{ width: 1920, height: 1080, fps: 30 }}
        onTransformChange={onTransformChange}
      />
    </TooltipProvider>,
  )
  return onTransformChange
}

describe('corner radius row', () => {
  beforeEach(() => {
    radius.length = 0
  })

  it('is not offered for text, which has no box to round', () => {
    open([text])
    expect(radius).toHaveLength(0)
    expect(getAnimatablePropertiesForItem(text)).not.toContain('cornerRadius')
    expect(getAnimatablePropertiesForItem(video)).toContain('cornerRadius')
  })

  it('rounds only the other layers of a mixed selection', () => {
    const onTransformChange = open([text, video])
    expect(radius).toHaveLength(1)
    radius[0]!.onChange(20)
    expect(onTransformChange).toHaveBeenCalledWith(['v'], { cornerRadius: 20 })
  })
})
