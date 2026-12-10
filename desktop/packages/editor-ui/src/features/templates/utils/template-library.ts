import type { SessionBridge, WorkspaceBridge } from '@editor/host-bridge'
import type { CompositionControlSchema } from '@/types/composition-controls'
import { parseCompositionControlSchema } from '@/shared/utils/composition-controls'

/** The workspace folder template packages are saved in and imported from. */
export const TEMPLATES_DIR = 'templates'
const PACKAGE_FORMAT = 'video-editor-template'

export interface ProjectTemplateEntry {
  compositionId: string
  name: string
  controlCount: number
}

export interface TemplatePackageEntry {
  /** The file's name inside {@link TEMPLATES_DIR}. */
  fileName: string
  name: string
  controlCount: number
}

export interface TemplatePackageListing {
  packages: TemplatePackageEntry[]
  /** Files in the folder that are not readable template packages. */
  unreadable: string[]
}

type WorkspaceReader = Pick<WorkspaceBridge, 'stat' | 'list' | 'readText'>
type WorkspaceWriter = Pick<WorkspaceBridge, 'ensureDir' | 'writeText'>

const byName = <T extends { name: string }>(a: T, b: T) =>
  a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })

/** The project's templates: compositions that promote at least one control. */
export function listProjectTemplates(
  compositions: readonly {
    id: string
    name: string
    compositionControls?: CompositionControlSchema
  }[],
): ProjectTemplateEntry[] {
  return compositions
    .flatMap((composition) => {
      const controlCount = composition.compositionControls?.controls.length ?? 0
      return controlCount > 0
        ? [{ compositionId: composition.id, name: composition.name, controlCount }]
        : []
    })
    .sort(byName)
}

/** A package's name and its template's control count, or `null` when the text is not a package. */
export function readTemplatePackageSummary(
  fileName: string,
  json: string,
): TemplatePackageEntry | null {
  let value: unknown
  try {
    value = JSON.parse(json)
  } catch {
    return null
  }
  if (!value || typeof value !== 'object') return null
  const pkg = value as Record<string, unknown>
  if (pkg.format !== PACKAGE_FORMAT || pkg.version !== 1) return null
  if (typeof pkg.name !== 'string' || typeof pkg.root !== 'string' || !Array.isArray(pkg.compositions)) {
    return null
  }
  const root = pkg.compositions.find(
    (composition): composition is Record<string, unknown> =>
      !!composition && typeof composition === 'object' && (composition as { id?: unknown }).id === pkg.root,
  )
  if (!root) return null
  return {
    fileName,
    name: pkg.name.trim() || fileName.replace(/\.json$/i, ''),
    controlCount: parseCompositionControlSchema(root.compositionControls)?.controls.length ?? 0,
  }
}

/** The packages in the workspace's `templates/` folder; a folder that is not there holds none. */
export async function listTemplatePackages(workspace: WorkspaceReader): Promise<TemplatePackageListing> {
  const folder = await workspace.stat(TEMPLATES_DIR)
  if (!folder.exists || !folder.isDirectory) return { packages: [], unreadable: [] }
  const files = (await workspace.list(TEMPLATES_DIR)).filter(
    (entry) => entry.kind === 'file' && entry.name.toLowerCase().endsWith('.json'),
  )
  const read = await Promise.all(
    files.map(async ({ name }) => {
      try {
        return { name, summary: readTemplatePackageSummary(name, await workspace.readText(`${TEMPLATES_DIR}/${name}`)) }
      } catch {
        return { name, summary: null }
      }
    }),
  )
  return {
    packages: read.flatMap(({ summary }) => (summary ? [summary] : [])).sort(byName),
    unreadable: read.flatMap(({ name, summary }) => (summary ? [] : [name])),
  }
}

/** A file name for a package: the name without characters Windows or macOS refuse, as `.json`. */
export function templatePackageFileName(name: string): string {
  const base = name
    .replace(/[<>:"/\\|?*\u0000-\u001f]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/^\.+|\.+$/g, '')
    .trim()
  return `${base || 'template'}.json`
}

/** Writes a project template as a package into the workspace's `templates/` folder; resolves the file name. */
export async function saveTemplatePackage(params: {
  session: Required<Pick<SessionBridge, 'templatePackage'>>
  workspace: WorkspaceWriter
  compositionId: string
  name: string
}): Promise<string> {
  const json = await params.session.templatePackage(params.compositionId, params.name)
  const fileName = templatePackageFileName(params.name)
  await params.workspace.ensureDir(TEMPLATES_DIR)
  await params.workspace.writeText(`${TEMPLATES_DIR}/${fileName}`, json)
  return fileName
}

/** Reads a saved package and hands it to `importPackage`; resolves what that resolves. */
export async function importTemplatePackageFile<T>(params: {
  workspace: Pick<WorkspaceBridge, 'readText'>
  fileName: string
  importPackage: (packageJson: string, name: string) => Promise<T>
}): Promise<T> {
  const json = await params.workspace.readText(`${TEMPLATES_DIR}/${params.fileName}`)
  const summary = readTemplatePackageSummary(params.fileName, json)
  if (!summary) throw new Error(`${params.fileName} is not a template package`)
  return params.importPackage(json, summary.name)
}
