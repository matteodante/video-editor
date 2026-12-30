import { create } from 'zustand'
import { devtools } from 'zustand/middleware'
import type { Project } from '@/types/project'
import { projectRetime } from '../utils/project-fps'
import type { ProjectFormData } from '../utils/validation'
import {
  getAllProjects,
  getProject,
  createProject as createProjectDB,
  updateProject as updateProjectDB,
  deleteProject as deleteProjectDB,
  getProjectMediaIds,
  associateMediaWithProject,
  softDeleteProject,
  restoreProject as restoreProjectDB,
  getTrashedProjectMediaIds,
} from '@/infrastructure/storage'
import { createProjectObject, duplicateProject } from '../utils/project-helpers'
import { importMediaLibraryService } from '@/features/projects/deps/media-library-contract'
import { createLogger } from '@/shared/logging/logger'
import { getEditorExtensions } from '@/extensions'

const logger = createLogger('ProjectStore')

interface ProjectState {
  projects: Project[]
  currentProject: Project | null

  isLoading: boolean
  error: string | null

  searchQuery: string
  sortField: 'name' | 'createdAt' | 'updatedAt' | 'resolution'
  sortDirection: 'asc' | 'desc'
  filterResolution?: string
  filterFps?: number
}

interface ProjectActions {
  loadProjects: () => Promise<void>
  loadProject: (id: string) => Promise<Project | null>
  createProject: (data: ProjectFormData) => Promise<Project>
  updateProject: (id: string, data: Partial<ProjectFormData>) => Promise<Project>
  deleteProject: (
    id: string,
    clearLocalFiles?: boolean,
  ) => Promise<{
    localFilesDeleted: boolean
    trashed: true
    deletedAt: number
    originalName: string
  }>
  restoreProject: (id: string) => Promise<void>
  permanentlyDeleteProject: (id: string) => Promise<void>
  duplicateProject: (id: string) => Promise<Project>

  setProjectRootFolder: (id: string, folderPath: string, folderName?: string) => Promise<void>
  clearProjectRootFolder: (id: string) => Promise<void>

  setCurrentProject: (project: Project | null) => void
  setSearchQuery: (query: string) => void
  setSortField: (field: ProjectState['sortField']) => void
  setSortDirection: (direction: ProjectState['sortDirection']) => void
  setFilterResolution: (resolution: string | undefined) => void
  setFilterFps: (fps: number | undefined) => void
  clearFilters: () => void

  clearError: () => void
}

export const useProjectStore = create<ProjectState & ProjectActions>()(
  devtools(
    (set, get) => ({
      projects: [],
      currentProject: null,
      isLoading: false,
      error: null,
      searchQuery: '',
      sortField: 'updatedAt',
      sortDirection: 'desc',
      filterResolution: undefined,
      filterFps: undefined,

      loadProjects: async () => {
        set({ isLoading: true, error: null })

        try {
          const projects = await getAllProjects()
          set({ projects, isLoading: false })
        } catch (error) {
          const errorMessage = error instanceof Error ? error.message : 'Failed to load projects'
          set({ error: errorMessage, isLoading: false })
          throw error
        }
      },

      loadProject: async (id: string) => {
        set({ isLoading: true, error: null })

        try {
          const project = await getProject(id)

          if (!project) {
            set({ error: `Project not found: ${id}`, isLoading: false })
            return null
          }

          set({ currentProject: project, isLoading: false })
          return project
        } catch (error) {
          const errorMessage = error instanceof Error ? error.message : 'Failed to load project'
          set({ error: errorMessage, isLoading: false })
          throw error
        }
      },

      createProject: async (data: ProjectFormData) => {
        set({ error: null })

        const newProject = createProjectObject(data)

        const previousProjects = get().projects
        set({ projects: [...previousProjects, newProject] })

        try {
          await createProjectDB(newProject)
          set({ currentProject: newProject })
          getEditorExtensions().telemetry?.track?.('project_created', { width: data.width, height: data.height, fps: data.fps })
          return newProject
        } catch (error) {
          set({ projects: previousProjects })

          const errorMessage = error instanceof Error ? error.message : 'Failed to create project'
          set({ error: errorMessage })
          throw error
        }
      },

      updateProject: async (id: string, data: Partial<ProjectFormData>) => {
        set({ error: null })

        const previousProjects = get().projects
        const currentProject = get().currentProject
        const projectIndex = previousProjects.findIndex((p) => p.id === id)

        let existingProject: Project | null = null
        if (projectIndex !== -1) {
          existingProject = previousProjects[projectIndex] ?? null
        } else if (currentProject?.id === id) {
          existingProject = currentProject
        }

        if (!existingProject) {
          set({ error: `Project not found: ${id}` })
          throw new Error(`Project not found: ${id}`)
        }

        const fps = data.fps ?? existingProject.metadata.fps
        const retime = projectRetime(existingProject, fps)
        const updatedProject: Project = {
          ...existingProject,
          duration: retime?.after ?? existingProject.duration,
          name: data.name ?? existingProject.name,
          description: data.description ?? existingProject.description,
          metadata: {
            ...existingProject.metadata,
            width: data.width ?? existingProject.metadata.width,
            height: data.height ?? existingProject.metadata.height,
            fps,
            backgroundColor: data.backgroundColor ?? existingProject.metadata.backgroundColor,
          },
          updatedAt: Date.now(),
        }

        if (projectIndex !== -1) {
          const optimisticProjects = [...previousProjects]
          optimisticProjects[projectIndex] = updatedProject
          set({ projects: optimisticProjects })
        }

        if (currentProject?.id === id) {
          set({ currentProject: updatedProject })
        }

        try {
          const updated = await updateProjectDB(id, updatedProject)

          if (get().currentProject?.id === id) {
            set({ currentProject: updated })
          }

          return updated
        } catch (error) {
          if (projectIndex !== -1) {
            set({ projects: previousProjects })
          }
          if (currentProject?.id === id) {
            set({ currentProject: currentProject })
          }

          const errorMessage = error instanceof Error ? error.message : 'Failed to update project'
          set({ error: errorMessage })
          throw error
        }
      },

      deleteProject: async (id: string, _clearLocalFiles?: boolean) => {
        set({ error: null })

        const previousProjects = get().projects
        const localFilesDeleted = false
        const partialLocalDeletion = false

        const optimisticProjects = previousProjects.filter((p) => p.id !== id)
        set({ projects: optimisticProjects })

        const previousCurrentProject = get().currentProject
        if (previousCurrentProject?.id === id) {
          set({ currentProject: null })
        }

        try {

          const marker = await softDeleteProject(id)
          set((state) => ({
            projects: state.projects.filter((project) => project.id !== id),
            currentProject: state.currentProject?.id === id ? null : state.currentProject,
          }))

          return {
            localFilesDeleted,
            trashed: true as const,
            deletedAt: marker.deletedAt,
            originalName: marker.originalName,
          }
        } catch (error) {
          if (localFilesDeleted || partialLocalDeletion) {
            const scope = localFilesDeleted ? 'All local files deleted' : 'Some local files deleted'
            const errorMessage = `${scope} but soft-delete failed — project may be inconsistent`
            logger.error(errorMessage, error)
            set({ error: errorMessage })
            throw new Error(errorMessage, { cause: error })
          }
          set({ projects: previousProjects, currentProject: previousCurrentProject })

          const errorMessage = error instanceof Error ? error.message : 'Failed to delete project'
          set({ error: errorMessage })
          throw error
        }
      },

      restoreProject: async (id: string) => {
        set({ error: null })
        try {
          await restoreProjectDB(id)
          const projects = await getAllProjects()
          set({ projects })
        } catch (error) {
          const errorMessage = error instanceof Error ? error.message : 'Failed to restore project'
          logger.error(`restoreProject(${id}) failed`, error)
          set({ error: errorMessage })
          throw error
        }
      },

      permanentlyDeleteProject: async (id: string) => {
        try {
          const mediaIds = await getTrashedProjectMediaIds(id)
          const { mediaLibraryService } = await importMediaLibraryService()
          for (const mediaId of mediaIds) {
            try {
              await mediaLibraryService.deleteMediaFromProject(id, mediaId)
            } catch (mediaError) {
              logger.warn(
                `permanentlyDeleteProject(${id}): media cleanup for ${mediaId} failed`,
                mediaError,
              )
            }
          }
          await deleteProjectDB(id)
        } catch (error) {
          logger.error(`permanentlyDeleteProject(${id}) failed`, error)
          throw error
        }
      },

      duplicateProject: async (id: string) => {
        set({ error: null })

        const originalProject = get().projects.find((p) => p.id === id)

        if (!originalProject) {
          set({ error: `Project not found: ${id}` })
          throw new Error(`Project not found: ${id}`)
        }

        const newProject = duplicateProject(originalProject)

        const previousProjects = get().projects
        set({ projects: [...previousProjects, newProject] })

        try {
          await createProjectDB(newProject)

          const mediaIds = await getProjectMediaIds(id)
          for (const mediaId of mediaIds) {
            await associateMediaWithProject(newProject.id, mediaId)
          }

          return newProject
        } catch (error) {
          set({ projects: previousProjects })

          const errorMessage =
            error instanceof Error ? error.message : 'Failed to duplicate project'
          set({ error: errorMessage })
          throw error
        }
      },

      setProjectRootFolder: async (id: string, folderPath: string, folderName?: string) => {
        const previousProjects = get().projects
        const currentProject = get().currentProject

        const cleanName =
          folderName ?? folderPath.replace(/[/\\]+$/, '').split(/[/\\]/).pop() ?? folderPath
        const updateProjectInList = (project: Project) => ({
          ...project,
          rootFolderPath: folderPath,
          rootFolderName: cleanName,
          updatedAt: Date.now(),
        })

        if (currentProject?.id === id) {
          set({ currentProject: updateProjectInList(currentProject) })
        }

        const projectIndex = previousProjects.findIndex((p) => p.id === id)
        if (projectIndex !== -1) {
          const optimisticProjects = [...previousProjects]
          optimisticProjects[projectIndex] = updateProjectInList(previousProjects[projectIndex]!)
          set({ projects: optimisticProjects })
        }

        try {
          await updateProjectDB(id, {
            rootFolderPath: folderPath,
            rootFolderName: cleanName,
          })
        } catch (error) {
          set({ projects: previousProjects, currentProject })
          throw error
        }
      },

      clearProjectRootFolder: async (id: string) => {
        const previousProjects = get().projects
        const currentProject = get().currentProject

        const updateProjectInList = (project: Project) => ({
          ...project,
          rootFolderPath: undefined,
          rootFolderName: undefined,
          updatedAt: Date.now(),
        })

        if (currentProject?.id === id) {
          set({ currentProject: updateProjectInList(currentProject) })
        }

        const projectIndex = previousProjects.findIndex((p) => p.id === id)
        if (projectIndex !== -1) {
          const optimisticProjects = [...previousProjects]
          optimisticProjects[projectIndex] = updateProjectInList(previousProjects[projectIndex]!)
          set({ projects: optimisticProjects })
        }

        try {
          await updateProjectDB(id, {
            rootFolderPath: undefined,
            rootFolderName: undefined,
          })
        } catch (error) {
          set({ projects: previousProjects, currentProject })
          throw error
        }
      },

      setCurrentProject: (project) => set({ currentProject: project }),
      setSearchQuery: (query) => set({ searchQuery: query }),
      setSortField: (field) => set({ sortField: field }),
      setSortDirection: (direction) => set({ sortDirection: direction }),
      setFilterResolution: (resolution) => set({ filterResolution: resolution }),
      setFilterFps: (fps) => set({ filterFps: fps }),
      clearFilters: () =>
        set({
          searchQuery: '',
          filterResolution: undefined,
          filterFps: undefined,
        }),
      clearError: () => set({ error: null }),
    }),
    {
      name: 'ProjectStore',
      enabled: import.meta.env.DEV,
    },
  ),
)
