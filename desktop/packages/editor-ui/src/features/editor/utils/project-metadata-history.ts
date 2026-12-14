import type { EditorCommand } from '@editor/host-bridge'
import { useProjectStore } from '@/features/editor/deps/projects'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import type { Project } from '@/types/project'

type ProjectMetadataUpdates = {
  width?: number
  height?: number
  fps?: number
  backgroundColor?: string
}

interface CommitProjectMetadataChangeParams {
  project: Project
  updates: ProjectMetadataUpdates
  command: {
    type: string
    payload?: Record<string, unknown>
  }
  updateProject: (id: string, data: ProjectMetadataUpdates) => Promise<Project>
  markDirty: () => void
  onApplied?: (project: Project) => void
}

function normalizeColor(value: string | undefined): string {
  return value ?? '#000000'
}

function parseHexRgb(hex: string): [number, number, number] | undefined {
  const trimmed = hex.trim()
  const full = /^#([0-9a-f]{6})$/i.exec(trimmed)
  if (full) {
    const value = Number.parseInt(full[1]!, 16)
    return [(value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff]
  }
  const short = /^#([0-9a-f]{3})$/i.exec(trimmed)
  if (short) {
    const digits = short[1]!
    return [
      Number.parseInt(digits[0]! + digits[0]!, 16),
      Number.parseInt(digits[1]! + digits[1]!, 16),
      Number.parseInt(digits[2]! + digits[2]!, 16),
    ]
  }
  return undefined
}

function hasProjectMetadataChanges(project: Project, updates: ProjectMetadataUpdates): boolean {
  const metadata = project.metadata

  return (
    (updates.width !== undefined && updates.width !== metadata.width) ||
    (updates.height !== undefined && updates.height !== metadata.height) ||
    (updates.fps !== undefined && updates.fps !== metadata.fps) ||
    (updates.backgroundColor !== undefined &&
      normalizeColor(updates.backgroundColor) !== normalizeColor(metadata.backgroundColor))
  )
}

export async function commitProjectMetadataChange({
  project,
  updates,
  command,
  updateProject,
  markDirty,
  onApplied,
}: CommitProjectMetadataChangeParams): Promise<Project | null> {
  if (!hasProjectMetadataChanges(project, updates)) {
    return null
  }

  const bg =
    updates.backgroundColor !== undefined
      ? parseHexRgb(normalizeColor(updates.backgroundColor))
      : undefined
  const metaCmd: EditorCommand = {
    op: 'setProjectMetadata',
    ...(updates.width !== undefined ? { width: updates.width } : {}),
    ...(updates.height !== undefined ? { height: updates.height } : {}),
    ...(updates.fps !== undefined ? { fps: updates.fps } : {}),
    ...(bg !== undefined ? { background: bg } : {}),
  }

  const session = useSessionStore.getState()
  if (session.sessionOpen) {
    const delta = await session.dispatchCommand(metaCmd, command)
    if (!delta) {
      return null
    }
    const updatedProject = useProjectStore.getState().currentProject ?? {
      ...project,
      metadata: { ...project.metadata, ...updates },
      updatedAt: Date.now(),
    }
    onApplied?.(updatedProject)
    markDirty()
    return updatedProject
  }

  const updatedProject = await updateProject(project.id, updates)
  session.runInTransaction('project-metadata', command, () => {
    onApplied?.(updatedProject)
    markDirty()
    session.submitTypedCommand(metaCmd, command)
  })
  return updatedProject
}
