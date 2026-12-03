import type { ShapeItem } from '@/types/timeline'
import { buildBezierPathData } from '@/shared/graphics/shapes/bezier-path'
import {
  makeRect,
  makeCircle,
  makeTriangle,
  makeEllipse,
  makeStar,
  makePolygon,
  makeHeart,
} from '@/shared/graphics/shapes/shape-generators'
import { scalePath, translatePath } from '@/shared/graphics/shapes/path-utils'

interface ShapePathOptions {
  canvasWidth: number
  canvasHeight: number
  aspectLocked?: boolean
}

interface ShapeTransform {
  x: number
  y: number
  width: number
  height: number
  rotation: number
  opacity: number
  cornerRadius?: number
  aspectRatioLocked?: boolean
}

export function getShapePath(
  shape: ShapeItem,
  transform: ShapeTransform,
  options: ShapePathOptions,
): string {
  const { canvasWidth, canvasHeight } = options
  const aspectLocked = options.aspectLocked ?? shape.transform?.aspectRatioLocked ?? true

  const centerX = canvasWidth / 2
  const centerY = canvasHeight / 2

  const width = transform.width
  const height = transform.height
  const cornerRadius = shape.cornerRadius ?? 0

  const boxLeft = centerX + transform.x - width / 2
  const boxTop = centerY + transform.y - height / 2

  const baseSize = Math.min(width, height)

  let path: string

  switch (shape.shapeType) {
    case 'rectangle': {
      const result = makeRect({ width, height, cornerRadius })
      path = translatePath(result.path, boxLeft, boxTop)
      break
    }

    case 'circle': {
      const radius = baseSize / 2
      const result = makeCircle({ radius })
      const shapeWidth = result.width
      const shapeHeight = result.height

      if (aspectLocked) {
        const offsetX = (width - shapeWidth) / 2
        const offsetY = (height - shapeHeight) / 2
        path = translatePath(result.path, boxLeft + offsetX, boxTop + offsetY)
      } else {
        const scaleX = width / shapeWidth
        const scaleY = height / shapeHeight
        const scaledPath = scalePath(result.path, scaleX, scaleY)
        path = translatePath(scaledPath, boxLeft, boxTop)
      }
      break
    }

    case 'ellipse': {
      const rx = width / 2
      const ry = height / 2
      const result = makeEllipse({ rx, ry })
      path = translatePath(result.path, boxLeft, boxTop)
      break
    }

    case 'triangle': {
      const direction = shape.direction ?? 'up'
      const result = makeTriangle({ length: baseSize, direction, cornerRadius })
      const shapeWidth = result.width
      const shapeHeight = result.height

      if (aspectLocked) {
        const offsetX = (width - shapeWidth) / 2
        const offsetY = (height - shapeHeight) / 2
        path = translatePath(result.path, boxLeft + offsetX, boxTop + offsetY)
      } else {
        const scaleX = width / shapeWidth
        const scaleY = height / shapeHeight
        const scaledPath = scalePath(result.path, scaleX, scaleY)
        path = translatePath(scaledPath, boxLeft, boxTop)
      }
      break
    }

    case 'star': {
      const outerRadius = baseSize / 2
      const innerRadiusRatio = shape.innerRadius ?? 0.5
      const innerRadius = outerRadius * innerRadiusRatio
      const points = shape.points ?? 5

      const result = makeStar({
        points,
        outerRadius,
        innerRadius,
        cornerRadius,
      })
      const shapeWidth = result.width
      const shapeHeight = result.height

      if (aspectLocked) {
        const offsetX = (width - shapeWidth) / 2
        const offsetY = (height - shapeHeight) / 2
        path = translatePath(result.path, boxLeft + offsetX, boxTop + offsetY)
      } else {
        const scaleX = width / shapeWidth
        const scaleY = height / shapeHeight
        const scaledPath = scalePath(result.path, scaleX, scaleY)
        path = translatePath(scaledPath, boxLeft, boxTop)
      }
      break
    }

    case 'polygon': {
      const radius = baseSize / 2
      const points = shape.points ?? 6

      const result = makePolygon({ points, radius, cornerRadius })
      const shapeWidth = result.width
      const shapeHeight = result.height

      if (aspectLocked) {
        const offsetX = (width - shapeWidth) / 2
        const offsetY = (height - shapeHeight) / 2
        path = translatePath(result.path, boxLeft + offsetX, boxTop + offsetY)
      } else {
        const scaleX = width / shapeWidth
        const scaleY = height / shapeHeight
        const scaledPath = scalePath(result.path, scaleX, scaleY)
        path = translatePath(scaledPath, boxLeft, boxTop)
      }
      break
    }

    case 'heart': {
      const heartHeight = baseSize / 1.1
      const result = makeHeart({ height: heartHeight })
      const shapeWidth = result.width
      const shapeHeight = result.height

      if (aspectLocked) {
        const offsetX = (width - shapeWidth) / 2
        const offsetY = (height - shapeHeight) / 2
        path = translatePath(result.path, boxLeft + offsetX, boxTop + offsetY)
      } else {
        const scaleX = width / shapeWidth
        const scaleY = height / shapeHeight
        const scaledPath = scalePath(result.path, scaleX, scaleY)
        path = translatePath(scaledPath, boxLeft, boxTop)
      }
      break
    }

    case 'path': {
      path = buildBezierPathData(shape.pathVertices ?? [], width, height, shape.pathClosed ?? true)
      path = translatePath(path, boxLeft, boxTop)
      break
    }

    default: {
      const fallbackResult = makeRect({ width, height, cornerRadius: 0 })
      path = translatePath(fallbackResult.path, boxLeft, boxTop)
      break
    }
  }

  return path
}

export function rotatePath(
  pathString: string,
  angleDegrees: number,
  centerX: number,
  centerY: number,
): string {
  if (!angleDegrees || angleDegrees === 0) {
    return pathString
  }

  const angleRadians = (angleDegrees * Math.PI) / 180
  const cos = Math.cos(angleRadians)
  const sin = Math.sin(angleRadians)

  const rotatePoint = (x: number, y: number): [number, number] => {
    const dx = x - centerX
    const dy = y - centerY
    return [centerX + dx * cos - dy * sin, centerY + dx * sin + dy * cos]
  }

  const result: string[] = []
  const commands = pathString.match(/[MLHVCSQTAZ][^MLHVCSQTAZ]*/gi) || []

  for (const cmd of commands) {
    const type = cmd[0]!.toUpperCase()
    const args = cmd
      .slice(1)
      .trim()
      .split(/[\s,]+/)
      .map(Number)
      .filter((n) => !isNaN(n))

    switch (type) {
      case 'M':
      case 'L': {
        for (let i = 0; i < args.length; i += 2) {
          const [rx, ry] = rotatePoint(args[i]!, args[i + 1]!)
          result.push(`${i === 0 ? type : 'L'} ${rx} ${ry}`)
        }
        break
      }
      case 'H': {
        const [rx, ry] = rotatePoint(args[0]!, centerY)
        result.push(`L ${rx} ${ry}`)
        break
      }
      case 'V': {
        const [rx, ry] = rotatePoint(centerX, args[0]!)
        result.push(`L ${rx} ${ry}`)
        break
      }
      case 'C': {
        for (let i = 0; i < args.length; i += 6) {
          const [rx1, ry1] = rotatePoint(args[i]!, args[i + 1]!)
          const [rx2, ry2] = rotatePoint(args[i + 2]!, args[i + 3]!)
          const [rx, ry] = rotatePoint(args[i + 4]!, args[i + 5]!)
          result.push(`C ${rx1} ${ry1} ${rx2} ${ry2} ${rx} ${ry}`)
        }
        break
      }
      case 'Q': {
        for (let i = 0; i < args.length; i += 4) {
          const [rx1, ry1] = rotatePoint(args[i]!, args[i + 1]!)
          const [rx, ry] = rotatePoint(args[i + 2]!, args[i + 3]!)
          result.push(`Q ${rx1} ${ry1} ${rx} ${ry}`)
        }
        break
      }
      case 'A': {
        for (let i = 0; i < args.length; i += 7) {
          const [rx, ry] = rotatePoint(args[i + 5]!, args[i + 6]!)
          const newXAxisRotation = (args[i + 2]! + angleDegrees) % 360
          result.push(
            `A ${args[i]} ${args[i + 1]} ${newXAxisRotation} ${args[i + 3]} ${args[i + 4]} ${rx} ${ry}`,
          )
        }
        break
      }
      case 'Z': {
        result.push('Z')
        break
      }
      default: {
        result.push(cmd)
      }
    }
  }

  return result.join(' ')
}
