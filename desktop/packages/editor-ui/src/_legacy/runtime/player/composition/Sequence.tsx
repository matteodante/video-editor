import React, { useCallback, useMemo, memo } from 'react'
import { useClockFrameSelector } from '../clock'
import { SequenceContext, type SequenceContextValue, useSequenceContext } from './sequence-context'

interface SequenceProps {
  children: React.ReactNode
  from: number
  durationInFrames: number
  name?: string
  useDisplayNone?: boolean
  layout?: 'absolute-fill' | 'none'
  style?: React.CSSProperties
  className?: string
  premountFor?: number
}

export const Sequence = memo<SequenceProps>(
  ({
    children,
    from,
    durationInFrames,
    name,
    useDisplayNone = false,
    layout = 'absolute-fill',
    style,
    className,
    premountFor = 0,
  }) => {
    const parentContext = useSequenceContext()
    const parentFrom = parentContext?.from ?? 0

    const absoluteFrom = parentFrom + from
    const endFrame = absoluteFrom + durationInFrames
    const premountStart = absoluteFrom - premountFor

    const selectRelevantFrame = useCallback(
      (frame: number): number | null => {
        if (frame < premountStart || frame >= endFrame) return null
        if (frame < absoluteFrom) return absoluteFrom - 1
        return frame
      },
      [absoluteFrom, endFrame, premountStart],
    )
    const relevantFrame = useClockFrameSelector(selectRelevantFrame)

    const isVisible = relevantFrame !== null && relevantFrame >= absoluteFrom
    const shouldMount = relevantFrame !== null

    const localFrame = (relevantFrame ?? absoluteFrom) - absoluteFrom

    const contextValue = useMemo<SequenceContextValue>(
      () => ({
        from: absoluteFrom,
        durationInFrames,
        localFrame,
        parentFrom,
      }),
      [absoluteFrom, durationInFrames, localFrame, parentFrom],
    )

    const computedStyle = useMemo<React.CSSProperties>(() => {
      const baseStyle: React.CSSProperties = {
        ...style,
      }

      if (layout === 'absolute-fill') {
        baseStyle.position = 'absolute'
        baseStyle.top = 0
        baseStyle.left = 0
        baseStyle.right = 0
        baseStyle.bottom = 0
        baseStyle.width = '100%'
        baseStyle.height = '100%'
      }

      if (!isVisible) {
        if (useDisplayNone && !shouldMount) {
          baseStyle.display = 'none'
        } else {
          baseStyle.visibility = 'hidden'
          baseStyle.pointerEvents = 'none'
        }
      }

      return baseStyle
    }, [style, layout, isVisible, shouldMount, useDisplayNone])

    if (!shouldMount) {
      return null
    }

    return (
      <SequenceContext.Provider value={contextValue}>
        <div
          data-sequence-name={name}
          data-sequence-from={from}
          data-sequence-duration={durationInFrames}
          className={className}
          style={computedStyle}
        >
          {children}
        </div>
      </SequenceContext.Provider>
    )
  },
)

Sequence.displayName = 'Sequence'
