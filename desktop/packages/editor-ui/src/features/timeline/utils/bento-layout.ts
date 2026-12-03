import type { TransformProperties } from '@/types/transform'
import type { ClipTransitionIndex } from '@/types/transition'

export function buildTransitionChains(
  itemIds: string[],
  transitionsByClipId: Map<string, ClipTransitionIndex>,
): string[][] {
  const itemIdSet = new Set(itemIds)
  const visited = new Set<string>()
  const chains: string[][] = []

  for (const id of itemIds) {
    if (visited.has(id)) continue

    let start = id
    const backwardVisited = new Set<string>()
    while (true) {
      const index = transitionsByClipId.get(start)
      if (
        index?.incoming &&
        itemIdSet.has(index.incoming.leftClipId) &&
        !visited.has(index.incoming.leftClipId) &&
        !backwardVisited.has(index.incoming.leftClipId)
      ) {
        backwardVisited.add(start)
        start = index.incoming.leftClipId
      } else {
        break
      }
    }

    const chain: string[] = []
    let current: string | undefined = start
    while (current && itemIdSet.has(current) && !visited.has(current)) {
      visited.add(current)
      chain.push(current)
      const index = transitionsByClipId.get(current)
      current = index?.outgoing?.rightClipId
    }

    if (chain.length > 0) {
      chains.push(chain)
    }
  }

  return chains
}

export type LayoutPresetType = 'auto' | 'row' | 'column' | 'pip' | 'focus-sidebar' | 'grid'

export interface LayoutConfig {
  preset: LayoutPresetType
  cols?: number
  rows?: number
  gap?: number
  padding?: number
}

export interface BentoLayoutOptions {
  gap?: number
  padding?: number
}

export interface BentoLayoutItem {
  id: string
  sourceWidth: number
  sourceHeight: number
}

export function computeGridDimensions(count: number): { cols: number; rows: number } {
  if (count <= 0) return { cols: 0, rows: 0 }
  const cols = Math.ceil(Math.sqrt(count))
  const rows = Math.ceil(count / cols)
  return { cols, rows }
}

function fitContain(
  sourceW: number,
  sourceH: number,
  cellW: number,
  cellH: number,
): { width: number; height: number } {
  const scale = Math.min(cellW / sourceW, cellH / sourceH)
  return {
    width: Math.round(sourceW * scale),
    height: Math.round(sourceH * scale),
  }
}

function createLayoutFrame(
  items: BentoLayoutItem[],
  canvasWidth: number,
  canvasHeight: number,
  config: LayoutConfig,
): {
  result: Map<string, TransformProperties>
  gap: number
  padding: number
  availableWidth: number
  availableHeight: number
  canvasCenterX: number
  canvasCenterY: number
} | null {
  const result = new Map<string, TransformProperties>()
  if (items.length === 0) return null

  const gap = config.gap ?? 0
  const padding = config.padding ?? 0
  return {
    result,
    gap,
    padding,
    availableWidth: canvasWidth - padding * 2,
    availableHeight: canvasHeight - padding * 2,
    canvasCenterX: canvasWidth / 2,
    canvasCenterY: canvasHeight / 2,
  }
}

type LayoutFrame = NonNullable<ReturnType<typeof createLayoutFrame>>

export function computeBentoLayout(
  items: BentoLayoutItem[],
  canvasWidth: number,
  canvasHeight: number,
  options?: BentoLayoutOptions,
): Map<string, TransformProperties> {
  return computeLayout(items, canvasWidth, canvasHeight, {
    preset: 'auto',
    gap: options?.gap,
    padding: options?.padding,
  })
}

function computeGridLayout(
  items: BentoLayoutItem[],
  config: LayoutConfig,
  frame: LayoutFrame,
): Map<string, TransformProperties> {
  const { result, gap, padding, availableWidth, availableHeight, canvasCenterX, canvasCenterY } =
    frame

  let cols: number
  let rows: number

  switch (config.preset) {
    case 'row':
      cols = items.length
      rows = 1
      break
    case 'column':
      cols = 1
      rows = items.length
      break
    case 'grid':
      cols = config.cols ?? 2
      rows = config.rows ?? 2
      break
    default: {
      const dims = computeGridDimensions(items.length)
      cols = dims.cols
      rows = dims.rows
      break
    }
  }

  const cellWidth = (availableWidth - gap * (cols - 1)) / cols
  const cellHeight = (availableHeight - gap * (rows - 1)) / rows

  for (let i = 0; i < items.length; i++) {
    const item = items[i]!
    const col = i % cols
    const row = Math.floor(i / cols)

    const cellX = padding + col * (cellWidth + gap)
    const cellY = padding + row * (cellHeight + gap)

    const fit = fitContain(item.sourceWidth, item.sourceHeight, cellWidth, cellHeight)

    const itemCenterX = cellX + cellWidth / 2
    const itemCenterY = cellY + cellHeight / 2

    result.set(item.id, {
      x: itemCenterX - canvasCenterX,
      y: itemCenterY - canvasCenterY,
      width: fit.width,
      height: fit.height,
      rotation: 0,
    })
  }

  return result
}

function computePipLayout(
  items: BentoLayoutItem[],
  frame: LayoutFrame,
): Map<string, TransformProperties> {
  const { result, gap, padding, availableWidth, availableHeight, canvasCenterX, canvasCenterY } =
    frame

  const main = items[0]!
  const mainFit = fitContain(main.sourceWidth, main.sourceHeight, availableWidth, availableHeight)
  result.set(main.id, {
    x: 0,
    y: 0,
    width: mainFit.width,
    height: mainFit.height,
    rotation: 0,
  })

  if (items.length < 2) return result

  const pipWidth = availableWidth / 4
  const pipItems = items.slice(1)

  const totalPipHeight =
    pipItems.reduce((acc, item) => {
      const fit = fitContain(item.sourceWidth, item.sourceHeight, pipWidth, pipWidth)
      return acc + fit.height
    }, 0) +
    gap * (pipItems.length - 1)

  const rightEdge = padding + availableWidth
  let currentBottom = padding + availableHeight

  const maxPipHeight = availableHeight
  const pipScale = totalPipHeight > maxPipHeight ? maxPipHeight / totalPipHeight : 1

  for (let i = pipItems.length - 1; i >= 0; i--) {
    const item = pipItems[i]!
    const effectivePipWidth = pipWidth * pipScale
    const fit = fitContain(
      item.sourceWidth,
      item.sourceHeight,
      effectivePipWidth,
      effectivePipWidth,
    )

    const itemCenterX = rightEdge - effectivePipWidth / 2 - gap
    const itemCenterY = currentBottom - fit.height / 2 - gap

    result.set(item.id, {
      x: itemCenterX - canvasCenterX,
      y: itemCenterY - canvasCenterY,
      width: fit.width,
      height: fit.height,
      rotation: 0,
    })

    currentBottom -= fit.height + gap * pipScale
  }

  return result
}

function computeFocusSidebarLayout(
  items: BentoLayoutItem[],
  frame: LayoutFrame,
): Map<string, TransformProperties> {
  const { result, gap, padding, availableWidth, availableHeight, canvasCenterX, canvasCenterY } =
    frame

  const focusWidth = ((availableWidth - gap) * 2) / 3
  const focusHeight = availableHeight

  const main = items[0]!
  const mainFit = fitContain(main.sourceWidth, main.sourceHeight, focusWidth, focusHeight)

  const focusCenterX = padding + focusWidth / 2
  const focusCenterY = padding + focusHeight / 2

  result.set(main.id, {
    x: focusCenterX - canvasCenterX,
    y: focusCenterY - canvasCenterY,
    width: mainFit.width,
    height: mainFit.height,
    rotation: 0,
  })

  if (items.length < 2) return result

  const sidebarWidth = (availableWidth - gap) / 3
  const sidebarX = padding + focusWidth + gap
  const sidebarItems = items.slice(1)

  const cellHeight = (availableHeight - gap * (sidebarItems.length - 1)) / sidebarItems.length

  for (let i = 0; i < sidebarItems.length; i++) {
    const item = sidebarItems[i]!
    const fit = fitContain(item.sourceWidth, item.sourceHeight, sidebarWidth, cellHeight)

    const cellY = padding + i * (cellHeight + gap)
    const itemCenterX = sidebarX + sidebarWidth / 2
    const itemCenterY = cellY + cellHeight / 2

    result.set(item.id, {
      x: itemCenterX - canvasCenterX,
      y: itemCenterY - canvasCenterY,
      width: fit.width,
      height: fit.height,
      rotation: 0,
    })
  }

  return result
}

export function computeLayout(
  items: BentoLayoutItem[],
  canvasWidth: number,
  canvasHeight: number,
  config: LayoutConfig,
): Map<string, TransformProperties> {
  const frame = createLayoutFrame(items, canvasWidth, canvasHeight, config)
  if (!frame) return new Map()

  switch (config.preset) {
    case 'pip':
      return computePipLayout(items, frame)
    case 'focus-sidebar':
      return computeFocusSidebarLayout(items, frame)
    case 'auto':
    case 'row':
    case 'column':
    case 'grid':
      return computeGridLayout(items, config, frame)
  }
}
