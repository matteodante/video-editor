import type { Project, ProjectTimeline } from '@/types/project'
import type { ItemKeyframes } from '@/types/keyframe'
import { uiKeyframesToCanonical21 } from './canonical-keyframes'
import type { MigrationResult, ProjectSchemaVersion, ProjectWarning } from './types'
import {
  CANONICAL_SCHEMA_VERSION,
  CURRENT_SCHEMA_VERSION,
  isCanonicalSchemaVersion,
} from './types'
import { getMigrationsToApply } from './migrations'
import { normalizeProject, didNormalizationChange } from './normalize'
import { createLogger } from '@/shared/logging/logger'

const log = createLogger('Migrations')

export {
  CANONICAL_SCHEMA_VERSION,
  CURRENT_SCHEMA_VERSION,
  isCanonicalSchemaVersion,
  requiresLegacyUpgrade,
} from './types'
export type { ProjectSchemaVersion, ProjectWarning } from './types'

function getNumericSchemaVersion(project: Project): number {
  const version = (project as Project & { schemaVersion?: ProjectSchemaVersion }).schemaVersion
  return typeof version === 'number' ? version : 1
}

function setSchemaVersion(project: Project, version: ProjectSchemaVersion): Project {
  return {
    ...project,
    schemaVersion: version,
  } as Project & { schemaVersion: ProjectSchemaVersion }
}

function convertTimelineKeyframesToCanonical21(timeline: ProjectTimeline): ProjectTimeline {
  const keyframes = timeline.keyframes
    ? (uiKeyframesToCanonical21(timeline.keyframes) as unknown as ItemKeyframes[])
    : timeline.keyframes
  const compositions = timeline.compositions?.map((comp) => ({
    ...comp,
    ...(comp.keyframes
      ? { keyframes: uiKeyframesToCanonical21(comp.keyframes) as unknown as ItemKeyframes[] }
      : {}),
  }))
  return {
    ...timeline,
    ...(keyframes !== undefined ? { keyframes } : {}),
    ...(compositions !== undefined ? { compositions } : {}),
  }
}

/**
 * Before mask boolean modes, every mask on a layer narrowed it (the masks intersected), so a mask
 * from a numeric-version project keeps that meaning as `intersect`. A mask with no mode in a 2.1
 * project is `add`.
 */
function markLegacyMasksIntersect(timeline: ProjectTimeline): ProjectTimeline {
  const mark = (items: ProjectTimeline['items']): ProjectTimeline['items'] =>
    items.map((item) =>
      item.type === 'shape' && item.isMask === true && item.maskMode === undefined
        ? { ...item, maskMode: 'intersect' }
        : item,
    )
  return {
    ...timeline,
    items: mark(timeline.items),
    ...(timeline.compositions
      ? { compositions: timeline.compositions.map((comp) => ({ ...comp, items: mark(comp.items) })) }
      : {}),
  }
}

function runLegacyMigrations(project: Project): {
  project: Project
  appliedMigrations: number[]
  fromVersion: number
} {
  const fromVersion = getNumericSchemaVersion(project)
  const appliedMigrations: number[] = []

  if (fromVersion >= CURRENT_SCHEMA_VERSION) {
    return { project, appliedMigrations, fromVersion }
  }

  const migrationsToApply = getMigrationsToApply(fromVersion, CURRENT_SCHEMA_VERSION)
  let migratedProject = project

  for (const migration of migrationsToApply) {
    if (import.meta.env.DEV) {
      log.warn(`Running migration v${migration.version}: ${migration.description}`)
    }
    try {
      migratedProject = migration.migrate(migratedProject)
      appliedMigrations.push(migration.version)
    } catch (error) {
      log.error(`Migration v${migration.version} failed:`, error)
      throw new Error(
        `Failed to migrate project from v${fromVersion} to v${migration.version}: ${error}`,
      )
    }
  }

  migratedProject = setSchemaVersion(migratedProject, CURRENT_SCHEMA_VERSION)

  return { project: migratedProject, appliedMigrations, fromVersion }
}

export function migrateProject(project: Project): MigrationResult {
  const warnings: ProjectWarning[] = []
  if (isCanonicalSchemaVersion(project.schemaVersion)) {
    const normalized = normalizeProject(project, warnings)
    const canonicalProject: Project = {
      ...normalized,
      schemaVersion: CANONICAL_SCHEMA_VERSION,
      revision: normalized.revision ?? project.revision ?? 1,
    }
    return {
      project: canonicalProject,
      migrated: didNormalizationChange(project, canonicalProject),
      appliedMigrations: [],
      fromVersion: CANONICAL_SCHEMA_VERSION,
      toVersion: CANONICAL_SCHEMA_VERSION,
      warnings,
    }
  }

  const { project: migrated, appliedMigrations, fromVersion } = runLegacyMigrations(project)
  const normalized = normalizeProject(migrated, warnings)
  const upgraded: Project = {
    ...normalized,
    ...(normalized.timeline
      ? {
          timeline: markLegacyMasksIntersect(
            convertTimelineKeyframesToCanonical21(normalized.timeline),
          ),
        }
      : {}),
    schemaVersion: CANONICAL_SCHEMA_VERSION,
    revision: normalized.revision ?? project.revision ?? 1,
  }

  return {
    project: upgraded,
    migrated: true,
    appliedMigrations,
    fromVersion,
    toVersion: CANONICAL_SCHEMA_VERSION,
    warnings,
  }
}
