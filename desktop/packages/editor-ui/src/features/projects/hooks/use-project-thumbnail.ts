import { useState, useEffect } from 'react'
import { loadProjectThumbnail } from '@/_legacy/infrastructure/storage'
import type { Project } from '@/types/project'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('ProjectThumbnail')

export function useProjectThumbnail(project: Project): string | undefined {
  const [thumbnailUrl, setThumbnailUrl] = useState<string | undefined>(undefined)

  useEffect(() => {
    let objectUrl: string | undefined
    let cancelled = false

    async function loadThumbnail() {
      if (project.thumbnailId) {
        try {
          const blob = await loadProjectThumbnail(project.id)
          if (blob && !cancelled) {
            objectUrl = URL.createObjectURL(blob)
            setThumbnailUrl(objectUrl)
            return
          }
        } catch (error) {
          logger.warn('Failed to load thumbnail from workspace storage:', error)
        }
      }

      if (project.thumbnail && !cancelled) {
        setThumbnailUrl(project.thumbnail)
      }
    }

    loadThumbnail()

    return () => {
      cancelled = true
      if (objectUrl) {
        URL.revokeObjectURL(objectUrl)
      }
    }
  }, [project.id, project.thumbnailId, project.thumbnail, project.updatedAt])

  return thumbnailUrl
}
