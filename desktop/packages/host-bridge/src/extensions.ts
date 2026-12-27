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

export interface ClipSourceMark {
  readonly startFrame: number
  readonly endFrame: number
  readonly label: string
}

export interface MissingExtensionFile {
  readonly id: string
  readonly label: string
  readonly clipName: string
  /** Optional source-frame range `[startFrame, endFrame)` covered by this file. */
  readonly startFrame?: number
  readonly endFrame?: number
}

export interface ClipInspectorTabIconProps {
  readonly className?: string
}

export interface ClipInspectorTabExtension {
  readonly id: string
  readonly labelKey: string
  readonly icon: ComponentType<ClipInspectorTabIconProps>
  readonly sections: readonly ComponentType<ClipPropertySectionProps>[]
  readonly isShown: (items: readonly unknown[]) => boolean
  readonly isActive?: (items: readonly unknown[]) => boolean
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

type RotoPromptKind = 'foreground' | 'background'

interface RotoPointPrompt {
  readonly x: number
  readonly y: number
  readonly kind: RotoPromptKind
}

interface RotoBrushStroke {
  readonly points: readonly (readonly [number, number])[]
  readonly radiusPx: number
  readonly kind: RotoPromptKind
}

interface RotoBoxPrompt {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
}

interface RotoPromptSet {
  readonly points: readonly RotoPointPrompt[]
  readonly strokes: readonly RotoBrushStroke[]
  readonly boxes: readonly RotoBoxPrompt[]
  readonly featherPx: number
  readonly choke: number
  readonly invert: boolean
}

interface RotoModelFileInfo {
  readonly name: string
  readonly url: string
  readonly sha256: string
  readonly bytes: number
}

interface RotoModelStatus {
  readonly id: string
  readonly label: string
  readonly licence: string
  readonly installed: boolean
  readonly missing: readonly string[]
  readonly downloadBytes: number
  readonly installedBytes: number
  readonly files?: readonly RotoModelFileInfo[]
}

interface RotoSegmentRequest {
  readonly mediaId: string
  readonly frame: number
  readonly prompts: RotoPromptSet
}

interface RotoPropagateRequest {
  readonly mediaId: string
  readonly startFrame: number
  readonly endFrame: number
  readonly anchorFrame: number
  readonly prompts: RotoPromptSet
}

interface RotoMatteResult {
  readonly mediaId: string
  readonly frame: number
  readonly width: number
  readonly height: number
  readonly promptHash: string
  readonly cached?: boolean
}

interface RotoProviderExtension {
  readonly id: string
  readonly label: string
  readonly isRemote?: boolean
  readonly getModelStatus?: () => Promise<RotoModelStatus>
  readonly downloadModel?: (onProgress?: (fraction: number) => void) => Promise<RotoModelStatus>
  readonly removeModel?: () => Promise<boolean>
  readonly segmentFrame: (
    request: RotoSegmentRequest,
    signal?: AbortSignal,
  ) => Promise<RotoMatteResult>
  readonly propagate?: (
    request: RotoPropagateRequest,
    onProgress?: (completed: number, total: number) => void,
    signal?: AbortSignal,
  ) => Promise<readonly RotoMatteResult[]>
  readonly clearCache?: (mediaId?: string) => Promise<void>
}

type InpaintQuality = 'draft' | 'balanced' | 'high'

interface InpaintRequest {
  readonly mediaId: string
  readonly startFrame: number
  readonly endFrame: number
  readonly promptHash: string
  readonly quality: InpaintQuality
  readonly temporalRadius?: number
}

interface InpaintProgress {
  readonly completedFrames: number
  readonly totalFrames: number
}

interface InpaintResult {
  readonly mediaId: string
  readonly startFrame: number
  readonly endFrame: number
  readonly jobId: string
}

interface InpaintProviderExtension {
  readonly id: string
  readonly label: string
  readonly isRemote?: boolean
  readonly removeObject: (
    request: InpaintRequest,
    onProgress?: (progress: InpaintProgress) => void,
    signal?: AbortSignal,
  ) => Promise<InpaintResult>
  readonly cancelJob?: (jobId: string) => Promise<void>
}

export interface ReplacedClipMediaInfo {
  readonly id: string
  readonly mimeType: string
  readonly width?: number
  readonly height?: number
}

export interface EditorExtensions {
  readonly appOverlays?: readonly ComponentType[]
  readonly headerActions?: readonly ComponentType[]
  readonly brand?: Partial<BrandExtension>
  readonly i18nOverrides?: Readonly<Record<string, Record<string, unknown>>>
  readonly previewOverlays?: readonly ComponentType<PreviewOverlayProps>[]
  readonly clipPropertySections?: readonly ComponentType<ClipPropertySectionProps>[]
  readonly clipInspectorTabs?: readonly ClipInspectorTabExtension[]
  readonly clipSourceMarks?: (item: unknown) => readonly ClipSourceMark[]
  readonly missingFilesOf?: (item: unknown) => readonly MissingExtensionFile[]
  readonly clearMediaBoundItemFields?: (
    item: Record<string, unknown>,
    nextMedia: ReplacedClipMediaInfo,
  ) => Record<string, unknown> | void
  readonly onClipMediaReplaced?: (
    replaced: readonly {
      readonly item: Record<string, unknown>
      readonly nextMedia: ReplacedClipMediaInfo
    }[],
  ) => void
  readonly mediaLifecycle?: MediaLifecycleExtension
  readonly animatableProperties?: AnimatablePropertiesExtension
  readonly colorProfiles?: ColorProfilesExtension
  readonly telemetry?: TelemetryExtension
  readonly sdk?: SdkExtension
  readonly rotoProvider?: RotoProviderExtension
  readonly inpaintProvider?: InpaintProviderExtension
  readonly onSessionDelta?: (delta: SessionDelta) => void
  readonly onStartup?: () => void
}
