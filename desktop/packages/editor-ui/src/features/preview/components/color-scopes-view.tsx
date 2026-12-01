import { memo, useCallback, useEffect, useRef, useState } from 'react'
import { Activity } from 'lucide-react'
import type { ScopeModeId } from '@editor/host-bridge'
import { cn } from '@/shared/ui/cn'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { ScopeViewport } from '@/viewport/ScopeViewport'
import { ScopeCanvasFrame } from './color-scope-overlays'

const STACK_LAYOUT_STORAGE_KEY = 'timeline:scopes:stackLayout'

type ScopeViewMode = 'rgb' | 'r' | 'g' | 'b' | 'luma'
type StackScopeView = 'waveform' | 'parade' | 'vectorscope' | 'histogram'

const STACK_SCOPE_VIEWS: ReadonlyArray<{ value: StackScopeView; label: string }> = [
  { value: 'waveform', label: 'Waveform' },
  { value: 'parade', label: 'Parade' },
  { value: 'vectorscope', label: 'Vectorscope' },
  { value: 'histogram', label: 'Histogram' },
]

function loadStackView(): StackScopeView {
  try {
    const v = localStorage.getItem(STACK_LAYOUT_STORAGE_KEY)
    if (STACK_SCOPE_VIEWS.some((view) => view.value === v)) return v as StackScopeView
  } catch {
    /* ignore */
  }
  return 'parade'
}

function resolveScopeMode(
  isStack: boolean,
  stackView: StackScopeView,
  waveformMode: ScopeViewMode,
  histogramMode: ScopeViewMode,
): ScopeModeId {
  if (!isStack) {
    return 'quad'
  }
  switch (stackView) {
    case 'waveform':
      return `waveform-${waveformMode}`
    case 'parade':
      return 'parade'
    case 'vectorscope':
      return 'vectorscope'
    case 'histogram':
      return `histogram-${histogramMode}`
  }
}

function ScopeModeBar({
  mode,
  onChange,
}: {
  mode: ScopeViewMode
  onChange: (m: ScopeViewMode) => void
}) {
  const modes: Array<{ value: ScopeViewMode; label: string; activeColor?: string }> = [
    { value: 'rgb', label: 'RGB' },
    { value: 'r', label: 'R', activeColor: '#ff6666' },
    { value: 'g', label: 'G', activeColor: '#66cc66' },
    { value: 'b', label: 'B', activeColor: '#6688ff' },
    { value: 'luma', label: 'Y', activeColor: '#ccccaa' },
  ]
  return (
    <div className="flex items-center gap-0.5">
      {modes.map((m) => (
        <button
          key={m.value}
          className={cn(
            'h-4 px-1 text-[9px] font-semibold font-mono rounded transition-colors',
            mode === m.value ? 'text-white' : 'text-muted-foreground hover:text-foreground',
          )}
          style={
            mode === m.value
              ? {
                  backgroundColor: `${m.activeColor ?? '#888'}33`,
                  borderBottom: `1.5px solid ${m.activeColor ?? '#888'}`,
                }
              : undefined
          }
          onClick={() => onChange(m.value)}
          aria-pressed={mode === m.value}
        >
          {m.label}
        </button>
      ))}
    </div>
  )
}

interface ColorScopesViewProps {
  open: boolean
  embedded?: boolean
  embeddedLayout?: 'grid' | 'stack'
}

export const ColorScopesView = memo(function ColorScopesView({
  open,
  embedded = false,
  embeddedLayout = 'grid',
}: ColorScopesViewProps) {
  const host = window.editorHost
  const [status, setStatus] = useState<'idle' | 'live' | 'error'>('idle')
  const [waveformMode, setWaveformMode] = useState<ScopeViewMode>('luma')
  const [histogramMode, setHistogramMode] = useState<ScopeViewMode>('rgb')
  const [stackView, setStackView] = useState<StackScopeView>(() => loadStackView())

  const isEmbeddedStackLayout = embedded && embeddedLayout === 'stack'
  const stackShows = (scope: StackScopeView) => !isEmbeddedStackLayout || stackView === scope
  const showWaveform = stackShows('waveform')
  const showParade = embedded && stackShows('parade')
  const showVectorscope = stackShows('vectorscope')
  const showHistogram = embedded && stackShows('histogram')
  const activeScopeMode = resolveScopeMode(
    isEmbeddedStackLayout,
    stackView,
    waveformMode,
    histogramMode,
  )

  const waveformContainerRef = useRef<HTMLDivElement>(null)
  const paradeContainerRef = useRef<HTMLDivElement>(null)
  const vectorscopeContainerRef = useRef<HTMLDivElement>(null)
  const histogramContainerRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    try {
      localStorage.setItem(STACK_LAYOUT_STORAGE_KEY, stackView)
    } catch {
      /* ignore */
    }
  }, [stackView])

  useEffect(() => {
    const scopes = host?.scopes
    if (!scopes) {
      setStatus('idle')
      return
    }
    if (!open) {
      setStatus('idle')
      scopes.configure({ enabled: false, mode: activeScopeMode })
      return
    }
    scopes.configure({ enabled: true, mode: activeScopeMode, intensity: 1.0 })
  }, [host, open, activeScopeMode])

  useEffect(() => {
    return () => {
      host?.scopes?.configure({ enabled: false, mode: 'quad' })
    }
  }, [host])

  const handleFrameReceived = useCallback(() => {
    setStatus('live')
  }, [])

  if (!open) return null

  return (
    <div
      className={cn(
        embedded
          ? 'h-full rounded-md border border-border bg-background p-2'
          : 'absolute bottom-3 right-3 z-20 rounded-md border border-border bg-background/95 backdrop-blur-sm shadow-lg p-2 pointer-events-none',
      )}
    >
      <div className="flex items-center justify-between mb-2">
        <div className="flex items-center gap-2">
          <div className="text-[10px] uppercase tracking-wide text-muted-foreground">Scopes</div>
          {isEmbeddedStackLayout && (
            <Select
              value={stackView}
              onValueChange={(value) => setStackView(value as StackScopeView)}
            >
              <SelectTrigger
                aria-label="Scope"
                className="h-5 w-[104px] gap-1 rounded border-border/70 px-1.5 py-0 text-[10px]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {STACK_SCOPE_VIEWS.map((view) => (
                  <SelectItem key={view.value} value={view.value} className="text-xs">
                    {view.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
        </div>
        <div className="flex items-center gap-1 text-[10px] text-muted-foreground">
          <Activity
            className={`w-3 h-3 ${status === 'live' ? 'text-emerald-500' : status === 'error' ? 'text-red-500' : ''}`}
          />
          {status === 'live' ? 'gpu' : status === 'error' ? 'err' : 'idle'}
        </div>
      </div>
      {embedded ? (
        embeddedLayout === 'stack' ? (
          <div className="h-[calc(100%-22px)] min-h-0 flex flex-col gap-2">
            {showWaveform && (
              <div className="flex min-h-0 flex-1 flex-col">
                <div className="mb-1 flex items-center justify-between">
                  <div className="text-[10px] text-muted-foreground">Waveform</div>
                  <ScopeModeBar mode={waveformMode} onChange={setWaveformMode} />
                </div>
                <ScopeCanvasFrame
                  containerRef={waveformContainerRef}
                  kind="waveform"
                  className="min-h-0 flex-1"
                >
                  <ScopeViewport
                    host={host}
                    region="full"
                    onFrameReceived={handleFrameReceived}
                    className="w-full h-full"
                  />
                </ScopeCanvasFrame>
              </div>
            )}

            {showParade && (
              <div className="flex min-h-0 flex-1 flex-col">
                <div className="text-[10px] mb-1 text-muted-foreground">RGB Parade</div>
                <ScopeCanvasFrame
                  containerRef={paradeContainerRef}
                  kind="parade"
                  className="min-h-0 w-full aspect-[10/3]"
                >
                  <ScopeViewport
                    host={host}
                    region="full"
                    onFrameReceived={handleFrameReceived}
                    className="w-full h-full"
                  />
                </ScopeCanvasFrame>
              </div>
            )}

            {showVectorscope && (
              <div className="flex min-h-0 min-w-0 flex-1 flex-col">
                <div className="text-[10px] mb-1 text-muted-foreground">Vectorscope</div>
                <ScopeCanvasFrame
                  containerRef={vectorscopeContainerRef}
                  kind="vectorscope"
                  className="mx-auto flex min-h-0 min-w-0 w-full max-w-[420px] flex-1 items-center justify-center"
                >
                  <ScopeViewport
                    host={host}
                    region="vectorscope"
                    onFrameReceived={handleFrameReceived}
                    className="max-w-full max-h-full aspect-square"
                  />
                </ScopeCanvasFrame>
              </div>
            )}

            {showHistogram && (
              <div className="flex min-h-0 flex-1 flex-col">
                <div className="mb-1 flex items-center justify-between">
                  <div className="text-[10px] text-muted-foreground">Histogram</div>
                  <ScopeModeBar mode={histogramMode} onChange={setHistogramMode} />
                </div>
                <ScopeCanvasFrame
                  containerRef={histogramContainerRef}
                  kind="histogram"
                  className="min-h-0 flex-1"
                >
                  <ScopeViewport
                    host={host}
                    region="full"
                    onFrameReceived={handleFrameReceived}
                    className="w-full h-full"
                  />
                </ScopeCanvasFrame>
              </div>
            )}
          </div>
        ) : (
          <div className="h-[calc(100%-22px)] min-h-0 flex gap-3">
            <div className="min-w-0 flex-1 grid grid-cols-2 gap-3 auto-rows-fr">
              <div className="flex min-h-0 flex-col">
                <div className="flex items-center justify-between mb-1">
                  <div className="text-[10px] text-muted-foreground">Waveform</div>
                </div>
                <ScopeCanvasFrame
                  containerRef={waveformContainerRef}
                  kind="waveform"
                  className="flex-1 min-h-[160px]"
                >
                  <ScopeViewport
                    host={host}
                    region="quad-waveform"
                    onFrameReceived={handleFrameReceived}
                    className="w-full h-full"
                  />
                </ScopeCanvasFrame>
              </div>
              <div className="flex min-h-0 flex-col">
                <div className="text-[10px] mb-1 text-muted-foreground">RGB Parade</div>
                <ScopeCanvasFrame
                  containerRef={paradeContainerRef}
                  kind="parade"
                  className="w-full aspect-[10/3]"
                >
                  <ScopeViewport
                    host={host}
                    region="quad-parade"
                    onFrameReceived={handleFrameReceived}
                    className="w-full h-full"
                  />
                </ScopeCanvasFrame>
              </div>
              <div className="col-span-2 flex min-h-0 flex-col">
                <div className="flex items-center justify-between mb-1">
                  <div className="text-[10px] text-muted-foreground">Histogram</div>
                </div>
                <ScopeCanvasFrame
                  containerRef={histogramContainerRef}
                  kind="histogram"
                  className="flex-1 min-h-[160px]"
                >
                  <ScopeViewport
                    host={host}
                    region="quad-histogram"
                    onFrameReceived={handleFrameReceived}
                    className="w-full h-full"
                  />
                </ScopeCanvasFrame>
              </div>
            </div>
            <div className="basis-[32%] min-w-[220px] max-w-[380px] flex min-h-0 flex-col">
              <div className="text-[10px] mb-1 text-muted-foreground">Vectorscope</div>
              <ScopeCanvasFrame
                containerRef={vectorscopeContainerRef}
                kind="vectorscope"
                className="flex flex-1 min-h-0 items-center justify-center"
              >
                <ScopeViewport
                  host={host}
                  region="quad-vectorscope"
                  onFrameReceived={handleFrameReceived}
                  className="max-w-full max-h-full aspect-square"
                />
              </ScopeCanvasFrame>
            </div>
          </div>
        )
      ) : (
        <div className="grid grid-cols-2 gap-2">
          <div>
            <div className="flex items-center justify-between mb-1">
              <div className="text-[10px] text-muted-foreground">Waveform</div>
            </div>
            <ScopeCanvasFrame
              containerRef={waveformContainerRef}
              kind="waveform"
              className="w-[220px] h-[110px]"
            >
              <ScopeViewport
                host={host}
                region="quad-waveform"
                onFrameReceived={handleFrameReceived}
                className="w-full h-full"
              />
            </ScopeCanvasFrame>
          </div>
          <div>
            <div className="text-[10px] mb-1 text-muted-foreground">Vectorscope</div>
            <ScopeCanvasFrame
              containerRef={vectorscopeContainerRef}
              kind="vectorscope"
              className="w-[160px] h-[160px]"
            >
              <ScopeViewport
                host={host}
                region="quad-vectorscope"
                onFrameReceived={handleFrameReceived}
                className="w-full h-full"
              />
            </ScopeCanvasFrame>
          </div>
        </div>
      )}
    </div>
  )
})
