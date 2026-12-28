import type { Project } from '@/types/project'
import {
  ProjectSnapshot,
  SnapshotImportOptions,
  SnapshotImportResult,
  SnapshotValidationResult,
  SnapshotValidationError,
  SnapshotValidationWarning,
  SNAPSHOT_VERSION,
} from '../types/snapshot'
import {
  validateSnapshot,
  formatValidationErrors,
  isVersionCompatible,
} from '../schemas/project-schema'
import { verifySnapshotChecksum } from './json-export-service'
import { getSnapshotJsonExtension } from '../types/bundle'
import { createProject, getAllMedia, associateMediaWithProject } from '@/infrastructure/storage'
import { migrateProject } from '@/shared/projects/migrations'
import { remapSubclipFields } from '@/studio/subclips/remap'

export async function validateSnapshotData(data: unknown): Promise<SnapshotValidationResult> {
  const errors: SnapshotValidationError[] = []
  const warnings: SnapshotValidationWarning[] = []

  if (!data || typeof data !== 'object') {
    errors.push({
      path: '',
      message: 'Snapshot must be a valid JSON object',
      code: 'invalid_type',
    })
    return { valid: false, errors, warnings }
  }

  const snapshot = data as Record<string, unknown>

  if (typeof snapshot.version !== 'string') {
    errors.push({
      path: 'version',
      message: 'Missing or invalid version field',
      code: 'missing_field',
    })
  } else if (!isVersionCompatible(snapshot.version)) {
    warnings.push({
      path: 'version',
      message: `Snapshot version ${snapshot.version} may not be fully compatible with current version ${SNAPSHOT_VERSION}`,
      code: 'version_mismatch',
    })
  }

  const validation = validateSnapshot(data)
  if (!validation.success && validation.errors) {
    const formattedErrors = formatValidationErrors(validation.errors)
    for (const msg of formattedErrors) {
      errors.push({
        path: msg.split(':')[0] || '',
        message: msg,
        code: 'schema_mismatch',
      })
    }
  }

  if (validation.success) {
    try {
      const validSnapshot = validation.data
      if (!validSnapshot) {
        throw new Error('Validation succeeded without snapshot data')
      }
      const migrationResult = migrateProject(validSnapshot.project as Project)
      if (migrationResult.migrated) {
        const appliedRange =
          migrationResult.appliedMigrations.length > 0
            ? `v${migrationResult.fromVersion} to v${migrationResult.toVersion}`
            : 'current normalized format'
        warnings.push({
          path: 'project.schemaVersion',
          message: `Snapshot will be upgraded from ${appliedRange} during import`,
          code: 'version_mismatch',
        })
      }
    } catch (error) {
      errors.push({
        path: 'project',
        message: `Snapshot migration failed: ${error instanceof Error ? error.message : 'Unknown error'}`,
        code: 'schema_mismatch',
      })
    }
  }

  if (validation.success && validation.data?.checksum) {
    const checksumValid = await verifySnapshotChecksum(validation.data as ProjectSnapshot)
    if (!checksumValid) {
      warnings.push({
        path: 'checksum',
        message: 'Snapshot checksum does not match - data may have been modified',
        code: 'unknown_field',
      })
    }
  }

  return {
    valid: errors.length === 0,
    errors,
    warnings,
  }
}

function parseSnapshotJson(jsonString: string): unknown {
  try {
    return JSON.parse(jsonString)
  } catch (e) {
    throw new Error(`Invalid JSON: ${e instanceof Error ? e.message : 'Parse error'}`)
  }
}

async function importProjectFromSnapshot(
  snapshot: ProjectSnapshot,
  options: SnapshotImportOptions = {},
): Promise<SnapshotImportResult> {
  const {
    generateNewIds = true,
    newProjectName,
    skipValidation = false,
    matchMediaByHash = true,
    matchMediaByName = true,
  } = options

  const warnings: string[] = []

  if (!skipValidation) {
    const validation = await validateSnapshotData(snapshot)
    if (!validation.valid) {
      throw new Error(`Invalid snapshot: ${validation.errors.map((e) => e.message).join(', ')}`)
    }
    warnings.push(...validation.warnings.map((w) => w.message))
  }

  const migrationResult = migrateProject(snapshot.project as Project)
  let project: Project = { ...migrationResult.project }
  if (migrationResult.migrated) {
    const appliedRange =
      migrationResult.appliedMigrations.length > 0
        ? `Migrated project from v${migrationResult.fromVersion} to v${migrationResult.toVersion}`
        : 'Normalized project to current format'
    warnings.push(appliedRange)
  }

  if (generateNewIds) {
    project = {
      ...project,
      id: crypto.randomUUID(),
      createdAt: Date.now(),
      updatedAt: Date.now(),
    }

    if (project.timeline) {
      const trackIdMap = new Map<string, string>()
      const itemIdMap = new Map<string, string>()

      const newTracks = project.timeline.tracks.map((track) => {
        const newId = crypto.randomUUID()
        trackIdMap.set(track.id, newId)
        return { ...track, id: newId }
      })

      const newItems = project.timeline.items.map((item) => {
        const newId = crypto.randomUUID()
        itemIdMap.set(item.id, newId)
        return {
          ...item,
          id: newId,
          trackId: trackIdMap.get(item.trackId) || item.trackId,
          originId: newId,
        }
      })

      const newMarkers = project.timeline.markers?.map((marker) => ({
        ...marker,
        id: crypto.randomUUID(),
      }))

      const newTransitions = project.timeline.transitions?.map((transition) => ({
        ...transition,
        id: crypto.randomUUID(),
        trackId: trackIdMap.get(transition.trackId) || transition.trackId,
        leftClipId: itemIdMap.get(transition.leftClipId) || transition.leftClipId,
        rightClipId: itemIdMap.get(transition.rightClipId) || transition.rightClipId,
      }))

      const newKeyframes = project.timeline.keyframes?.map((itemKeyframes) => ({
        ...itemKeyframes,
        itemId: itemIdMap.get(itemKeyframes.itemId) || itemKeyframes.itemId,
        expressions: itemKeyframes.expressions?.map((expression) => ({
          ...expression,
          ...(expression.type === 'link' && {
            sourceItemId: itemIdMap.get(expression.sourceItemId) || expression.sourceItemId,
          }),
        })),
        propertyLinks: itemKeyframes.propertyLinks?.map((link) => ({
          ...link,
          sourceItemId: itemIdMap.get(link.sourceItemId) || link.sourceItemId,
        })),
        ...(itemKeyframes.controls && {
          controls: itemKeyframes.controls.map((control) =>
            control.kind === 'layer'
              ? { ...control, value: itemIdMap.get(control.value) || control.value }
              : { ...control },
          ),
        }),
        properties: itemKeyframes.properties.map((prop) => ({
          ...prop,
          keyframes: prop.keyframes.map((kf) => ({
            ...kf,
            id: crypto.randomUUID(),
          })),
        })),
        vectorProperties: itemKeyframes.vectorProperties?.map((property) => ({
          ...property,
          keyframes: property.keyframes.map((keyframe) => ({
            ...keyframe,
            id: crypto.randomUUID(),
            value: { ...keyframe.value },
            temporalEase: keyframe.temporalEase
              ? {
                  ...(keyframe.temporalEase.in && { in: { ...keyframe.temporalEase.in } }),
                  ...(keyframe.temporalEase.out && { out: { ...keyframe.temporalEase.out } }),
                }
              : undefined,
            spatial: keyframe.spatial
              ? {
                  ...keyframe.spatial,
                  inTangent: { ...keyframe.spatial.inTangent },
                  outTangent: { ...keyframe.spatial.outTangent },
                }
              : undefined,
          })),
        })),
      }))

      project.timeline = {
        ...project.timeline,
        tracks: newTracks,
        items: newItems,
        markers: newMarkers,
        transitions: newTransitions,
        keyframes: newKeyframes,
      }
    }
  }

  if (newProjectName) {
    project.name = newProjectName
  }

  const matchedMedia: SnapshotImportResult['matchedMedia'] = []
  const unmatchedMedia: string[] = []

  if (snapshot.mediaReferences.length > 0) {
    const existingMedia = await getAllMedia()

    for (const ref of snapshot.mediaReferences) {
      let matched = false

      const exactMatch = existingMedia.find((m) => m.id === ref.id)
      if (exactMatch) {
        matchedMedia.push({
          snapshotMediaId: ref.id,
          localMediaId: exactMatch.id,
          matchType: 'exact',
        })
        matched = true
        continue
      }

      if (matchMediaByHash && ref.contentHash) {
        const hashMatch = existingMedia.find(
          (m) => m.contentHash && m.contentHash === ref.contentHash,
        )
        if (hashMatch) {
          matchedMedia.push({
            snapshotMediaId: ref.id,
            localMediaId: hashMatch.id,
            matchType: 'hash',
          })
          matched = true
          continue
        }
      }

      if (matchMediaByName) {
        const nameMatch = existingMedia.find(
          (m) =>
            m.fileName === ref.fileName &&
            m.fileSize === ref.fileSize &&
            m.mimeType === ref.mimeType,
        )
        if (nameMatch) {
          matchedMedia.push({
            snapshotMediaId: ref.id,
            localMediaId: nameMatch.id,
            matchType: 'name',
          })
          matched = true
          continue
        }
      }

      if (!matched) {
        unmatchedMedia.push(ref.id)
      }
    }

    if (project.timeline && matchedMedia.length > 0) {
      const mediaIdMap = new Map(matchedMedia.map((m) => [m.snapshotMediaId, m.localMediaId]))

      const { subclips, sourceMarks } = remapSubclipFields(project.timeline, mediaIdMap)
      delete project.timeline.subclips
      delete project.timeline.sourceMarks
      if (subclips) project.timeline.subclips = subclips
      if (sourceMarks) project.timeline.sourceMarks = sourceMarks

      project.timeline.items = project.timeline.items.map((item) => {
        if (item.mediaId && mediaIdMap.has(item.mediaId)) {
          return {
            ...item,
            mediaId: mediaIdMap.get(item.mediaId),
            src: undefined,
            thumbnailUrl: undefined,
          }
        }
        return item
      })
    }

    if (unmatchedMedia.length > 0) {
      warnings.push(`${unmatchedMedia.length} media file(s) could not be matched to existing media`)
    }
  }

  await createProject(project)

  for (const match of matchedMedia) {
    await associateMediaWithProject(project.id, match.localMediaId)
  }

  return {
    project,
    matchedMedia,
    unmatchedMedia,
    warnings,
  }
}

export async function importProjectFromJsonString(
  jsonString: string,
  options: SnapshotImportOptions = {},
): Promise<SnapshotImportResult> {
  const data = parseSnapshotJson(jsonString)
  const validation = await validateSnapshotData(data)

  if (!validation.valid) {
    throw new Error(`Invalid snapshot: ${validation.errors.map((e) => e.message).join(', ')}`)
  }

  return importProjectFromSnapshot(data as ProjectSnapshot, {
    ...options,
    skipValidation: true,
  })
}

async function importProjectFromFile(
  file: File,
  options: SnapshotImportOptions = {},
): Promise<SnapshotImportResult> {
  const text = await file.text()
  return importProjectFromJsonString(text, options)
}

async function readSnapshotFromClipboard(): Promise<ProjectSnapshot> {
  const text = await navigator.clipboard.readText()
  const data = parseSnapshotJson(text)
  const validation = await validateSnapshotData(data)

  if (!validation.valid) {
    throw new Error(
      `Invalid snapshot in clipboard: ${validation.errors.map((e) => e.message).join(', ')}`,
    )
  }

  return data as ProjectSnapshot
}

export async function importProjectFromClipboard(
  options: SnapshotImportOptions = {},
): Promise<SnapshotImportResult> {
  const snapshot = await readSnapshotFromClipboard()
  return importProjectFromSnapshot(snapshot, {
    ...options,
    skipValidation: true,
  })
}

export async function showImportFilePicker(
  options: SnapshotImportOptions = {},
): Promise<SnapshotImportResult | null> {
  const input = document.createElement('input')
  input.type = 'file'
  input.accept = Array.from(
    new Set(['.json', getSnapshotJsonExtension(), '.veproj.json', '.freecut.json']),
  ).join(',')

  return new Promise((resolve) => {
    input.onchange = async () => {
      const file = input.files?.[0]
      if (!file) {
        resolve(null)
        return
      }

      const result = await importProjectFromFile(file, options)
      resolve(result)
    }

    input.oncancel = () => resolve(null)
    input.click()
  })
}
