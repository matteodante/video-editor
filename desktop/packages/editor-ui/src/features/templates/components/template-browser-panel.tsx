import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { Download, LayoutTemplate, Loader2, PackageOpen, Plus, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { getHostBridge } from '@/studio/desktop/bridge'
import {
  importTemplatePackage,
  insertCompositionIntoMain,
  useCompositionsStore,
  useSessionStore,
} from '../deps/timeline'
import {
  importTemplatePackageFile,
  listProjectTemplates,
  listTemplatePackages,
  saveTemplatePackage,
  type TemplatePackageEntry,
} from '../utils/template-library'

type PackageStatus = 'loading' | 'ready' | 'error'

const actionClass =
  'flex h-6 items-center gap-1 rounded-md px-2 text-[11px] font-medium text-muted-foreground transition-colors hover:bg-secondary/60 hover:text-foreground disabled:pointer-events-none disabled:opacity-40'

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function TemplateRow({
  testId,
  name,
  controlCount,
  children,
}: {
  testId: string
  name: string
  controlCount: number
  children: React.ReactNode
}) {
  const { t } = useTranslation()
  return (
    <li
      className="@container flex items-center gap-2 rounded-md border border-border/60 px-2 py-1.5"
      data-testid={testId}
    >
      <LayoutTemplate className="h-4 w-4 shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-xs text-foreground" title={name}>{name}</div>
        <div className="text-[10px] tabular-nums text-muted-foreground">
          {t('templates.controlCount', { count: controlCount })}
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-0.5">{children}</div>
    </li>
  )
}

function TemplateBrowserPanelComponent() {
  const { t } = useTranslation()
  const compositions = useCompositionsStore((state) => state.compositions)
  const projectTemplates = useMemo(() => listProjectTemplates(compositions), [compositions])
  const host = getHostBridge()
  const workspace = host?.workspace
  const session = host?.session
  const templatePackage = session?.templatePackage?.bind(session)

  const [packages, setPackages] = useState<TemplatePackageEntry[]>([])
  const [packageStatus, setPackageStatus] = useState<PackageStatus>('loading')
  const [busyKey, setBusyKey] = useState<string | null>(null)

  const refreshPackages = useCallback(async () => {
    if (!workspace) return
    setPackageStatus('loading')
    try {
      const listing = await listTemplatePackages(workspace)
      setPackages(listing.packages)
      setPackageStatus('ready')
    } catch (error) {
      setPackageStatus('error')
      toast.error(t('templates.errors.listFailed'), { description: errorText(error) })
    }
  }, [t, workspace])

  useEffect(() => {
    void refreshPackages()
  }, [refreshPackages])

  const run = async (key: string, action: () => Promise<void>) => {
    setBusyKey(key)
    try {
      await action()
    } finally {
      setBusyKey(null)
    }
  }

  const addToTimeline = (compositionId: string, name: string) => {
    if (insertCompositionIntoMain(compositionId)) {
      toast.success(t('templates.added', { name }))
    } else {
      toast.error(t('templates.errors.addFailed'))
    }
  }

  const saveAsPackage = (compositionId: string, name: string) =>
    run(`save:${compositionId}`, async () => {
      if (!workspace || !templatePackage) return
      try {
        // The package is read from the session: let the edits still queued for it land first.
        await useSessionStore.getState().flush()
        const fileName = await saveTemplatePackage({
          session: { templatePackage },
          workspace,
          compositionId,
          name,
        })
        toast.success(t('templates.saved', { file: fileName }))
        await refreshPackages()
      } catch (error) {
        toast.error(t('templates.errors.saveFailed'), { description: errorText(error) })
      }
    })

  const importPackage = (entry: TemplatePackageEntry) =>
    run(`import:${entry.fileName}`, async () => {
      if (!workspace) return
      try {
        const compositionId = await importTemplatePackageFile({
          workspace,
          fileName: entry.fileName,
          importPackage: importTemplatePackage,
        })
        if (compositionId) toast.success(t('templates.imported', { name: entry.name }))
      } catch (error) {
        toast.error(t('templates.errors.importFailed'), { description: errorText(error) })
      }
    })

  return (
    <div className="flex h-full flex-col" data-testid="template-browser">
      <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-3">
        <section data-testid="template-browser-project">
          <h3 className="pb-1.5 text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
            {t('templates.projectSection')}
          </h3>
          {projectTemplates.length === 0 ? (
            <p className="text-[11px] leading-snug text-muted-foreground">{t('templates.projectEmpty')}</p>
          ) : (
            <ul className="space-y-1.5">
              {projectTemplates.map((template) => (
                <TemplateRow
                  key={template.compositionId}
                  testId={`template-entry-${template.compositionId}`}
                  name={template.name}
                  controlCount={template.controlCount}
                >
                  <button
                    type="button"
                    className={actionClass}
                    onClick={() => addToTimeline(template.compositionId, template.name)}
                    aria-label={t('templates.addToTimeline')}
                    title={t('templates.addToTimeline')}
                    data-testid={`template-add-${template.compositionId}`}
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span className="hidden @min-[340px]:inline">{t('templates.addToTimeline')}</span>
                  </button>
                  {workspace && templatePackage && (
                    <button
                      type="button"
                      className={actionClass}
                      disabled={busyKey !== null}
                      onClick={() => void saveAsPackage(template.compositionId, template.name)}
                      aria-label={t('templates.saveAsPackage')}
                      title={t('templates.saveAsPackage')}
                      data-testid={`template-save-${template.compositionId}`}
                    >
                      {busyKey === `save:${template.compositionId}` ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                    </button>
                  )}
                </TemplateRow>
              ))}
            </ul>
          )}
        </section>

        {workspace && (
          <section data-testid="template-browser-packages">
            <div className="flex items-center justify-between pb-1.5">
              <h3 className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
                {t('templates.packagesSection')}
              </h3>
              <button
                type="button"
                className="flex h-6 w-6 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-secondary/60 hover:text-foreground"
                onClick={() => void refreshPackages()}
                aria-label={t('templates.refresh')}
                title={t('templates.refresh')}
                data-testid="template-browser-refresh"
              >
                <RefreshCw className={packageStatus === 'loading' ? 'h-3.5 w-3.5 animate-spin' : 'h-3.5 w-3.5'} />
              </button>
            </div>
            {packageStatus === 'error' ? (
              <p className="text-[11px] leading-snug text-muted-foreground">{t('templates.errors.listFailed')}</p>
            ) : packageStatus === 'ready' && packages.length === 0 ? (
              <p className="text-[11px] leading-snug text-muted-foreground">{t('templates.packagesEmpty')}</p>
            ) : (
              <ul className="space-y-1.5">
                {packages.map((entry) => (
                  <TemplateRow
                    key={entry.fileName}
                    testId={`template-entry-${entry.fileName}`}
                    name={entry.name}
                    controlCount={entry.controlCount}
                  >
                    <button
                      type="button"
                      className={actionClass}
                      disabled={busyKey !== null}
                      onClick={() => void importPackage(entry)}
                      aria-label={t('templates.import')}
                      title={t('templates.import')}
                      data-testid={`template-import-${entry.fileName}`}
                    >
                      {busyKey === `import:${entry.fileName}` ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <PackageOpen className="h-3.5 w-3.5" />
                      )}
                      <span className="hidden @min-[340px]:inline">{t('templates.import')}</span>
                    </button>
                  </TemplateRow>
                ))}
              </ul>
            )}
          </section>
        )}
      </div>
    </div>
  )
}

export const TemplateBrowserPanel = memo(TemplateBrowserPanelComponent)
