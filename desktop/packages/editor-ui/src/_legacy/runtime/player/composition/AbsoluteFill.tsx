import React, { memo, forwardRef } from 'react'

interface AbsoluteFillProps {
  children?: React.ReactNode
  style?: React.CSSProperties
  className?: string
}

const absoluteFillStyle: React.CSSProperties = {
  position: 'absolute',
  top: 0,
  left: 0,
  right: 0,
  bottom: 0,
  width: '100%',
  height: '100%',
  display: 'flex',
  flexDirection: 'column',
}

export const AbsoluteFill = memo(
  forwardRef<HTMLDivElement, AbsoluteFillProps>(({ children, style, className }, ref) => {
    const mergedStyle = style ? { ...absoluteFillStyle, ...style } : absoluteFillStyle

    return (
      <div ref={ref} className={className} style={mergedStyle}>
        {children}
      </div>
    )
  }),
)

AbsoluteFill.displayName = 'AbsoluteFill'
