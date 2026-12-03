import type { FrameResult, StudioErrorJson } from './protocol'
import { getExportableSequence } from '@/features/export/deps/timeline-compositions'
import { getActiveCompositionId } from '@/features/timeline/stores/composition-navigation-active'
import { useProjectStore } from '@/features/export/deps/projects'
import { writeBlob } from '@/_legacy/infrastructure/storage/workspace-fs/fs-primitives'
import { projectDir } from '@/_legacy/infrastructure/storage/workspace-fs/paths'
import { getWorkspaceRoot } from '@/_legacy/infrastructure/storage/workspace-fs/root'
import { invalidArgumentError, studioError, StudioError } from '@/studio/sdk/errors'

const FRAMES_DIR = 'frames'

export interface SingleFramePlan {
  readonly kind: 'frame'
  readonly frame: number
  readonly width: number
  readonly full: boolean
}

export interface ContactSheetPlan {
  readonly kind: 'sheet'
  readonly frames: readonly number[]
  readonly columns: number
  readonly rows: number
  readonly width: number
  readonly full: boolean
}

export type FramePlan = SingleFramePlan | ContactSheetPlan

export type FramePageAnswer =
  | { readonly result: FrameResult; readonly durationMs: number }
  | { readonly error: StudioErrorJson; readonly durationMs: number }

export interface FrameSequenceView {
  readonly projectId: string | null
  readonly frames: number
  readonly width: number
  readonly height: number
}

export interface FrameEnvironment {
  sequence(): FrameSequenceView
  render(frames: readonly number[], width: number, height: number): Promise<Blob[]>
  write(projectId: string, fileName: string, png: Blob): Promise<string>
  compose(
    cells: readonly Blob[],
    columns: number,
    rows: number,
    cellWidth: number,
    cellHeight: number,
  ): Promise<Blob>
}

export interface AgentFrame {
  render(plan: FramePlan): Promise<FramePageAnswer>
}

declare global {
  var studioAgentFrame: AgentFrame | undefined
}

interface PixelSize {
  readonly width: number
  readonly height: number
}

function fitToLongEdge(longEdge: number, width: number, height: number): PixelSize {
  if (width >= height) {
    return { width: longEdge, height: Math.max(1, Math.round((longEdge * height) / width)) }
  }
  return { width: Math.max(1, Math.round((longEdge * width) / height)), height: longEdge }
}

interface SheetGeometry {
  readonly cellWidth: number
  readonly cellHeight: number
  readonly width: number
  readonly height: number
}

function sheetGeometry(
  longEdge: number,
  columns: number,
  rows: number,
  width: number,
  height: number,
): SheetGeometry {
  let cellWidth = Math.max(1, Math.floor(longEdge / columns))
  let cellHeight = Math.max(1, Math.round((cellWidth * height) / width))
  const longest = Math.max(cellWidth * columns, cellHeight * rows)
  if (longest > longEdge) {
    const scale = longEdge / longest
    cellWidth = Math.max(1, Math.floor(cellWidth * scale))
    cellHeight = Math.max(1, Math.floor(cellHeight * scale))
  }
  return {
    cellWidth,
    cellHeight,
    width: cellWidth * columns,
    height: cellHeight * rows,
  }
}

let writtenFrames = 0

function frameFileName(frame: number, now: number = Date.now()): string {
  const name = `frame-${frame}-${now.toString(36)}-${writtenFrames}.png`
  writtenFrames += 1
  return name
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => {
      reject(reader.error ?? new Error('frame: the PNG could not be read'))
    }
    reader.onload = () => {
      const url = typeof reader.result === 'string' ? reader.result : ''
      const comma = url.indexOf(',')
      if (comma < 0) {
        reject(new Error('frame: the PNG could not be encoded as base64'))
        return
      }
      resolve(url.slice(comma + 1))
    }
    reader.readAsDataURL(blob)
  })
}

function errorJson(error: unknown): StudioErrorJson {
  if (error instanceof StudioError) return error.toJSON()
  if (
    typeof error === 'object' &&
    error !== null &&
    'toJSON' in error &&
    typeof error.toJSON === 'function'
  ) {
    return (error.toJSON as () => StudioErrorJson)()
  }
  return {
    name: 'StudioError',
    code: 'INTERNAL',
    message: error instanceof Error ? error.message : String(error),
  }
}

function planFrames(plan: FramePlan): readonly number[] {
  return plan.kind === 'frame' ? [plan.frame] : plan.frames
}

function frameArgument(plan: FramePlan): string {
  return plan.kind === 'frame' ? 'frame' : 'contactSheet'
}

function requireFramesInRange(plan: FramePlan, sequence: FrameSequenceView): void {
  const lastFrame = sequence.frames - 1
  for (const frame of planFrames(plan)) {
    if (!Number.isInteger(frame) || frame < 0) {
      throw invalidArgumentError({
        method: 'frame',
        argument: frameArgument(plan),
        expectation: 'an integer timeline frame from 0',
        value: frame,
      })
    }
    if (frame > lastFrame) {
      throw invalidArgumentError({
        method: 'frame',
        argument: frameArgument(plan),
        expectation:
          lastFrame < 0
            ? 'a frame of a timeline with at least one clip'
            : `an integer timeline frame from 0 to ${lastFrame}`,
        value: frame,
        hint:
          lastFrame < 0
            ? 'The timeline is empty: add a clip with studio.clips.add first.'
            : `The open project is ${sequence.frames} frames long; pass a frame in 0…${lastFrame}.`,
      })
    }
  }
}

function requirePng(png: Blob | undefined): Blob {
  if (!png) {
    throw studioError({
      code: 'INTERNAL',
      method: 'frame',
      message: 'the renderer answered no PNG for the frame',
    })
  }
  return png
}

async function renderSingle(
  plan: SingleFramePlan,
  sequence: FrameSequenceView,
  projectId: string,
  environment: FrameEnvironment,
): Promise<FrameResult> {
  if (plan.full) {
    const [png] = await environment.render([plan.frame], sequence.width, sequence.height)
    const rendered = requirePng(png)
    const path = await environment.write(projectId, frameFileName(plan.frame), rendered)
    return {
      path,
      bytes: rendered.size,
      width: sequence.width,
      height: sequence.height,
    }
  }
  const size = fitToLongEdge(plan.width, sequence.width, sequence.height)
  const [png] = await environment.render([plan.frame], size.width, size.height)
  const rendered = requirePng(png)
  return {
    png: await blobToBase64(rendered),
    bytes: rendered.size,
    width: size.width,
    height: size.height,
  }
}

async function renderSheet(
  plan: ContactSheetPlan,
  sequence: FrameSequenceView,
  projectId: string,
  environment: FrameEnvironment,
): Promise<FrameResult> {
  const geometry = sheetGeometry(plan.width, plan.columns, plan.rows, sequence.width, sequence.height)
  const cells = await environment.render(plan.frames, geometry.cellWidth, geometry.cellHeight)
  if (cells.length !== plan.frames.length) {
    throw studioError({
      code: 'INTERNAL',
      method: 'frame',
      message: `the renderer answered ${cells.length} PNGs for ${plan.frames.length} sampled frames`,
    })
  }
  const sheet = await environment.compose(
    cells,
    plan.columns,
    plan.rows,
    geometry.cellWidth,
    geometry.cellHeight,
  )
  if (plan.full) {
    const path = await environment.write(projectId, frameFileName(plan.frames[0] ?? 0), sheet)
    return { path, bytes: sheet.size, width: geometry.width, height: geometry.height }
  }
  return {
    png: await blobToBase64(sheet),
    bytes: sheet.size,
    width: geometry.width,
    height: geometry.height,
  }
}

export async function renderFramePlan(
  plan: FramePlan,
  environment: FrameEnvironment = liveFrameEnvironment(),
): Promise<FramePageAnswer> {
  const startedAt = Date.now()
  try {
    const sequence = environment.sequence()
    const projectId = sequence.projectId
    if (projectId === null) {
      throw studioError({
        code: 'NOT_FOUND',
        method: 'frame',
        message: 'no project is open',
        hint: 'Open one with studio.project.open(id), or create one with studio.project.create.',
      })
    }
    if (!(sequence.width > 0) || !(sequence.height > 0)) {
      throw studioError({
        code: 'UNSUPPORTED',
        method: 'frame',
        message: 'the open project has no canvas size, so nothing can be rendered',
      })
    }
    requireFramesInRange(plan, sequence)
    const result =
      plan.kind === 'frame'
        ? await renderSingle(plan, sequence, projectId, environment)
        : await renderSheet(plan, sequence, projectId, environment)
    return { result, durationMs: Date.now() - startedAt }
  } catch (error) {
    return { error: errorJson(error), durationMs: Date.now() - startedAt }
  }
}

async function composeSheetCells(
  cells: readonly Blob[],
  columns: number,
  rows: number,
  cellWidth: number,
  cellHeight: number,
): Promise<Blob> {
  const sheet = new OffscreenCanvas(cellWidth * columns, cellHeight * rows)
  const context = sheet.getContext('2d')
  if (!context) {
    throw new Error('frame: a 2D context for the contact sheet could not be created')
  }
  context.imageSmoothingQuality = 'high'
  for (let index = 0; index < cells.length; index++) {
    const cell = cells[index]
    if (!cell) continue
    const bitmap = await createImageBitmap(cell)
    try {
      const column = index % columns
      const row = Math.floor(index / columns)
      context.drawImage(bitmap, column * cellWidth, row * cellHeight, cellWidth, cellHeight)
    } finally {
      bitmap.close()
    }
  }
  return sheet.convertToBlob({ type: 'image/png' })
}

function liveFrameEnvironment(): FrameEnvironment {
  return {
    sequence() {
      const sequence = getExportableSequence(getActiveCompositionId())
      return {
        projectId: useProjectStore.getState().currentProject?.id ?? null,
        frames: sequence.durationFrames,
        width: sequence.width,
        height: sequence.height,
      }
    },

    async render() {
      throw studioError({
        code: 'UNSUPPORTED',
        method: 'frame',
        message: 'Legacy browser frame renderer is retired in v2 desktop; use the native engine or MCP frame tool.',
      })
    },

    async write(projectId, fileName, png) {
      const root = getWorkspaceRoot()
      if (!root) {
        throw studioError({
          code: 'UNSUPPORTED',
          method: 'frame',
          message: 'no workspace folder is open, so the PNG has nowhere to go',
          hint: 'Choose the workspace folder in the app first, or drop full and take the PNG as base64.',
        })
      }
      const segments = [...projectDir(projectId), FRAMES_DIR, fileName]
      await writeBlob(root, segments, png)
      return segments.join('/')
    },

    compose: composeSheetCells,
  }
}

export function installAgentFrame(): AgentFrame {
  const agentFrame: AgentFrame = {
    render(plan) {
      return renderFramePlan(plan)
    },
  }
  globalThis.studioAgentFrame = agentFrame
  return agentFrame
}
