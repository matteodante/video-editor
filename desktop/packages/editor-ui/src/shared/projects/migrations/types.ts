import type { Project } from '@/types/project'

export const CURRENT_SCHEMA_VERSION = 15
export const CANONICAL_SCHEMA_VERSION = '2.1' as const
export type ProjectSchemaVersion = number | typeof CANONICAL_SCHEMA_VERSION

export function isCanonicalSchemaVersion(version: unknown): version is typeof CANONICAL_SCHEMA_VERSION {
  return version === CANONICAL_SCHEMA_VERSION
}

export function requiresLegacyUpgrade(version: unknown): boolean {
  if (isCanonicalSchemaVersion(version)) return false
  if (typeof version === 'number') return version < CURRENT_SCHEMA_VERSION
  return true
}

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
  fromVersion: ProjectSchemaVersion
  toVersion: ProjectSchemaVersion
  warnings: ProjectWarning[]
}
