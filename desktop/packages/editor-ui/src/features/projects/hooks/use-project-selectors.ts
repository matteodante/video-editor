import { useProjectStore } from '../stores/project-store'
import { useMemo } from 'react'
import {
  filterProjects,
  sortProjects,
  filterByResolution,
  filterByFps,
} from '../utils/project-helpers'
import type { Project } from '@/types/project'

export const useProjects = () => useProjectStore((s) => s.projects)

export const useFilteredProjects = (): Project[] => {
  const projects = useProjectStore((s) => s.projects)
  const searchQuery = useProjectStore((s) => s.searchQuery)
  const sortField = useProjectStore((s) => s.sortField)
  const sortDirection = useProjectStore((s) => s.sortDirection)
  const filterResolution = useProjectStore((s) => s.filterResolution)
  const filterFps = useProjectStore((s) => s.filterFps)

  return useMemo(() => {
    let filtered = projects

    if (searchQuery.trim()) {
      filtered = filterProjects(filtered, searchQuery)
    }

    if (filterResolution) {
      filtered = filterByResolution(filtered, filterResolution)
    }

    if (filterFps) {
      filtered = filterByFps(filtered, filterFps)
    }

    filtered = sortProjects(filtered, sortField, sortDirection)

    return filtered
  }, [projects, searchQuery, sortField, sortDirection, filterResolution, filterFps])
}

export const useProjectsLoading = () => useProjectStore((s) => s.isLoading)

export const useProjectsError = () => useProjectStore((s) => s.error)

export const useSortField = () => useProjectStore((s) => s.sortField)

export const useSortDirection = () => useProjectStore((s) => s.sortDirection)

export const useFilterResolution = () => useProjectStore((s) => s.filterResolution)

export const useFilterFps = () => useProjectStore((s) => s.filterFps)

export const useHasActiveFilters = (): boolean => {
  const searchQuery = useProjectStore((s) => s.searchQuery)
  const filterResolution = useProjectStore((s) => s.filterResolution)
  const filterFps = useProjectStore((s) => s.filterFps)

  return Boolean(searchQuery.trim() || filterResolution || filterFps)
}
