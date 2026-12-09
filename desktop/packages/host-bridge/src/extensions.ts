import type { ComponentType } from 'react'
import type { EditorCommand, SessionDelta, ViewportKey } from './session'

export interface LogoProps {
  variant?: 'full' | 'icon'
  size?: 'sm' | 'md' | 'lg'
  className?: string
}

export interface BrandExtension {
  readonly appName: string
  readonly Logo: ComponentType<LogoProps>
  readonly mcpServerName?: string
  readonly themeVars?: Readonly<Record<string, string>>
  readonly extraLicenseNotices?: ComponentType
}

export interface PreviewOverlayProps {
  readonly viewportKey?: ViewportKey
  readonly containerRect: { readonly left: number; readonly top: number; readonly width: number; readonly height: number } | null
  readonly playerSize: { readonly width: number; readonly height: number }
  readonly projectSize: { readonly width: number; readonly height: number }
  readonly zoom: number
}

export interface ClipPropertySectionProps {
  readonly items: readonly unknown[]
}

export interface MediaLifecycleExtension {
  readonly useDeletionWarningCount?: (mediaIds: readonly string[]) => number | null
  readonly DeletionWarningNotice?: ComponentType<{ readonly count: number | null }>
  readonly withDeletionApproved?: <T>(mediaIds: readonly string[], fn: () => Promise<T>) => Promise<T>
  readonly removeMediaFolder?: (workspacePath: string, mediaId: string) => Promise<void>
  readonly hydrateTimelineItems?: <T>(items: T[]) => Promise<T[]>
  readonly onTimelineHydrated?: (items: readonly unknown[]) => void
  readonly registerProjectSaver?: (saver: () => Promise<void>) => void
  readonly addBundleExtras?: (
    timeline: unknown,
    addFile: (relativePath: string, contents: Uint8Array) => void,
  ) => Promise<unknown[]>
  readonly stripTimelineForBundle?: <T>(timeline: T) => T
  readonly restoreBundleExtras?: (
    entries: unknown,
    files: Record<string, Uint8Array>,
    mediaIdMap: Map<string, string>,
  ) => Promise<void>
  readonly remapTimelineAfterImport?: <T>(timeline: T, mediaIdMap: Map<string, string>) => T
  readonly hasCleanedSourceAtFrame?: (record: unknown, sourceFrame: number) => boolean
}

export interface AnimatablePropertiesExtension {
  readonly extraVideoProperties?: readonly string[]
  readonly offersExtraProperties?: (item: unknown) => boolean
  readonly isExtraProperty?: (property: string) => boolean
  readonly getExtraBaseValue?: (item: unknown, property: string) => number
}

export interface ColorProfileOption {
  readonly id: string
  readonly label: string
}

export interface ColorProfilesExtension {
  readonly profiles: readonly ColorProfileOption[]
}

export interface TelemetryExtension {
  readonly install?: () => void
  readonly reportError?: (error: unknown, context?: string) => void
  readonly track?: (event: string, props?: Record<string, unknown>) => void
  readonly trackExportFinished?: (
    surface: string,
    path: string,
    format: unknown,
    durationSec?: number,
  ) => void
  readonly exportedFormat?: (settings: unknown) => unknown
  readonly hasPrivacySettings?: boolean
  readonly PrivacyPanel?: ComponentType
  readonly AppNotices?: ComponentType
}

export interface SdkExtension {
  readonly createShadowApi?: () => unknown
  readonly getStabilization?: (id: string) => unknown
  readonly setStabilization?: (id: string, patch: unknown) => Promise<unknown>
  readonly dispatchCommand?: (command: EditorCommand, baseRevision?: number) => Promise<SessionDelta>
  readonly onSessionDelta?: (delta: SessionDelta) => void
  readonly onInstall?: () => void
}

export interface EditorExtensions {
  readonly brand?: Partial<BrandExtension>
  readonly i18nOverrides?: Readonly<Record<string, Record<string, unknown>>>
  readonly previewOverlays?: readonly ComponentType<PreviewOverlayProps>[]
  readonly clipPropertySections?: readonly ComponentType<ClipPropertySectionProps>[]
  readonly mediaLifecycle?: MediaLifecycleExtension
  readonly animatableProperties?: AnimatablePropertiesExtension
  readonly colorProfiles?: ColorProfilesExtension
  readonly telemetry?: TelemetryExtension
  readonly sdk?: SdkExtension
  readonly onSessionDelta?: (delta: SessionDelta) => void
  readonly onStartup?: () => void
}
