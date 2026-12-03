import type { Project } from '@/types/project'

export const CURRENT_SCHEMA_VERSION = 15

export type MigrationFn = (project: Project) => Project

export interface Migration {
  version: number
  description: string
  migrate: MigrationFn
}

export interface ProjectWarning {
  code: 'TRACK_OVERLAP_REPAIRED' | 'SHAPE_MISSING_TYPE'
  message: string
  itemIds?: string[]
  trackId?: string
  compositionId?: string
}

export interface MigrationResult {
  project: Project
  migrated: boolean
  appliedMigrations: number[]
  fromVersion: number
  toVersion: number
  warnings: ProjectWarning[]
}
