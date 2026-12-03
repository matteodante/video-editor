import { createLogger } from '@/shared/logging/logger'
import { frameToSeconds, secondsToFrame, toRate, type Rate } from '@/studio/time'

const logger = createLogger('Clock')

let _devJitterMonitor: {
  recordClockFrame: (frame: number, inTransition: boolean) => void
  setFps: (fps: number) => void
  onPlaybackStart: () => void
} | null = null

type ClockEventType =
  | 'framechange'
  | 'play'
  | 'pause'
  | 'seek'
  | 'ratechange'
  | 'ended'
  | 'timeupdate'

interface ClockEvent {
  type: ClockEventType
  frame: number
  time: number
  isPlaying: boolean
  playbackRate: number
}

type ClockEventCallback = (event: ClockEvent) => void

export interface ClockConfig {
  fps: number
  durationInFrames: number
  initialFrame?: number
  loop?: boolean
  onEnded?: () => void
}

export class Clock {
  private _fps: number
  private _rate: Rate
  private _durationInFrames: number
  private _loop: boolean
  private _onEnded?: () => void

  private _currentFrame: number
  private _isPlaying: boolean = false
  private _playbackRate: number = 1

  private _animationFrameId: number | null = null
  private _playbackStartTime: number = 0
  private _playbackStartFrame: number = 0

  private _audioContext: AudioContext | null = null
  private _activeTimeSource: AudioContext | null | undefined
  private _timeSourceOffsetMs = 0
  private _lastNowMs: number | null = null

  private _inFrame: number | null = null
  private _outFrame: number | null = null

  private _listeners: Map<ClockEventType, Set<ClockEventCallback>> = new Map()

  private _lastTimeUpdateEmit: number = 0
  private readonly TIME_UPDATE_INTERVAL_MS = 100
  private readonly _handleVisibilityChange = (): void => {
    if (typeof document !== 'undefined' && !document.hidden) {
      this._catchUpToCurrentTime()
    }
  }
  private readonly _handleWindowFocus = (): void => {
    this._catchUpToCurrentTime()
  }
  private readonly _handlePageShow = (): void => {
    this._catchUpToCurrentTime()
  }

  constructor(config: ClockConfig) {
    this._fps = config.fps
    this._rate = toRate(config.fps)
    this._durationInFrames = config.durationInFrames
    this._currentFrame = config.initialFrame ?? 0
    this._loop = config.loop ?? false
    this._onEnded = config.onEnded

    const eventTypes: ClockEventType[] = [
      'framechange',
      'play',
      'pause',
      'seek',
      'ratechange',
      'ended',
      'timeupdate',
    ]
    eventTypes.forEach((type) => {
      this._listeners.set(type, new Set())
    })

    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', this._handleVisibilityChange)
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('focus', this._handleWindowFocus)
      window.addEventListener('pageshow', this._handlePageShow)
    }
  }

  get fps(): number {
    return this._fps
  }

  get durationInFrames(): number {
    return this._durationInFrames
  }

  get durationInSeconds(): number {
    return frameToSeconds(this._rate, this._durationInFrames)
  }

  get currentFrame(): number {
    return this._currentFrame
  }

  get currentTime(): number {
    return this.frameToTime(this._currentFrame)
  }

  get isPlaying(): boolean {
    return this._isPlaying
  }

  get playbackRate(): number {
    return this._playbackRate
  }

  get loop(): boolean {
    return this._loop
  }

  get inFrame(): number {
    return this._inFrame ?? 0
  }

  get outFrame(): number {
    return this._outFrame ?? this._durationInFrames - 1
  }

  get actualFirstFrame(): number {
    return this._inFrame ?? 0
  }

  get actualLastFrame(): number {
    return this._outFrame ?? this._durationInFrames - 1
  }

  set fps(value: number) {
    if (value <= 0) {
      throw new Error('FPS must be positive')
    }
    this._fps = value
    this._rate = toRate(value)
  }

  set durationInFrames(value: number) {
    if (value <= 0) {
      throw new Error('Duration must be positive')
    }
    this._durationInFrames = value
    if (this._currentFrame >= value) {
      this.seekToFrame(value - 1)
    }
  }

  set loop(value: boolean) {
    this._loop = value
  }

  setAudioContext(ctx: AudioContext | null): void {
    this._audioContext = ctx
    if (this._isPlaying) {
      this._playbackStartTime = this._now()
      this._playbackStartFrame = this._currentFrame
    }
  }

  set playbackRate(value: number) {
    if (value === 0) {
      throw new Error('Playback rate cannot be zero')
    }
    const oldRate = this._playbackRate
    this._playbackRate = value

    if (this._isPlaying) {
      this._playbackStartTime = this._now()
      this._playbackStartFrame = this._currentFrame
    }

    if (oldRate !== value) {
      this._emit('ratechange')
    }
  }

  setInPoint(frame: number | null): void {
    if (frame !== null) {
      this._inFrame = Math.max(0, Math.min(frame, this._durationInFrames - 1))
    } else {
      this._inFrame = null
    }
  }

  setOutPoint(frame: number | null): void {
    if (frame !== null) {
      this._outFrame = Math.max(0, Math.min(frame, this._durationInFrames - 1))
    } else {
      this._outFrame = null
    }
  }

  clearInOutPoints(): void {
    this._inFrame = null
    this._outFrame = null
  }

  play(): void {
    if (this._isPlaying) {
      return
    }

    if (this._playbackRate >= 0 && this._currentFrame >= this.actualLastFrame) {
      this._currentFrame = this.actualFirstFrame
    } else if (
      this._playbackRate < 0 &&
      this._currentFrame <= this.actualFirstFrame
    ) {
      this._currentFrame = this.actualLastFrame
    }

    this._isPlaying = true
    this._playbackStartTime = this._now()
    this._playbackStartFrame = this._currentFrame

    if (import.meta.env.DEV) {
      void import('@/shared/logging/frame-jitter-monitor').then((m) => {
        _devJitterMonitor = m.getFrameJitterMonitor()
        _devJitterMonitor.setFps(this._fps)
        _devJitterMonitor.onPlaybackStart()
      })
    }

    this._emit('play')
    this._startAnimationLoop()
  }

  pause(): void {
    if (!this._isPlaying) {
      return
    }

    this._isPlaying = false
    this._stopAnimationLoop()
    this._emit('pause')
  }

  toggle(): void {
    if (this._isPlaying) {
      this.pause()
    } else {
      this.play()
    }
  }

  seekToFrame(frame: number): void {
    const clampedFrame = this._clampFrame(frame)
    const frameChanged = clampedFrame !== this._currentFrame

    this._currentFrame = clampedFrame

    if (this._isPlaying) {
      this._playbackStartTime = this._now()
      this._playbackStartFrame = clampedFrame
    }

    if (frameChanged) {
      this._emit('seek')
      this._emit('framechange')
    }
  }

  seekToTime(time: number): void {
    this.seekToFrame(secondsToFrame(this._rate, time))
  }

  stepForward(frames: number = 1): void {
    if (this._isPlaying) return
    this.seekToFrame(this._currentFrame + frames)
  }

  stepBackward(frames: number = 1): void {
    if (this._isPlaying) return
    this.seekToFrame(this._currentFrame - frames)
  }

  goToStart(): void {
    this.seekToFrame(this.actualFirstFrame)
  }

  goToEnd(): void {
    this.seekToFrame(this.actualLastFrame)
  }

  addEventListener(type: ClockEventType, callback: ClockEventCallback): void {
    const listeners = this._listeners.get(type)
    if (listeners) {
      listeners.add(callback)
    }
  }

  removeEventListener(type: ClockEventType, callback: ClockEventCallback): void {
    const listeners = this._listeners.get(type)
    if (listeners) {
      listeners.delete(callback)
    }
  }

  onFrameChange(callback: (frame: number) => void): () => void {
    const wrappedCallback: ClockEventCallback = (event) => {
      callback(event.frame)
    }
    this.addEventListener('framechange', wrappedCallback)
    return () => this.removeEventListener('framechange', wrappedCallback)
  }

  onPlayStateChange(callback: (isPlaying: boolean) => void): () => void {
    const playCallback: ClockEventCallback = () => callback(true)
    const pauseCallback: ClockEventCallback = () => callback(false)

    this.addEventListener('play', playCallback)
    this.addEventListener('pause', pauseCallback)

    return () => {
      this.removeEventListener('play', playCallback)
      this.removeEventListener('pause', pauseCallback)
    }
  }

  frameToTime(frame: number): number {
    return frameToSeconds(this._rate, frame)
  }

  timeToFrame(time: number): number {
    return secondsToFrame(this._rate, time)
  }

  isFrameInRange(frame: number): boolean {
    return frame >= this.actualFirstFrame && frame <= this.actualLastFrame
  }

  getState(): ClockEvent {
    return {
      type: 'timeupdate',
      frame: this._currentFrame,
      time: this.currentTime,
      isPlaying: this._isPlaying,
      playbackRate: this._playbackRate,
    }
  }

  dispose(): void {
    this._stopAnimationLoop()
    this._listeners.forEach((listeners) => listeners.clear())
    if (typeof document !== 'undefined') {
      document.removeEventListener('visibilitychange', this._handleVisibilityChange)
    }
    if (typeof window !== 'undefined') {
      window.removeEventListener('focus', this._handleWindowFocus)
      window.removeEventListener('pageshow', this._handlePageShow)
    }
  }

  private _now(): number {
    const ctx = this._audioContext
    const nextTimeSource = ctx?.state === 'running' ? ctx : null
    const rawNow = nextTimeSource ? nextTimeSource.currentTime * 1000 : performance.now()

    if (nextTimeSource !== this._activeTimeSource) {
      this._timeSourceOffsetMs = this._lastNowMs === null ? 0 : this._lastNowMs - rawNow
      this._activeTimeSource = nextTimeSource
    }

    const normalizedNow = rawNow + this._timeSourceOffsetMs
    this._lastNowMs = Math.max(this._lastNowMs ?? normalizedNow, normalizedNow)
    return this._lastNowMs
  }

  private _clampFrame(frame: number): number {
    const minFrame = this.actualFirstFrame
    const maxFrame = this.actualLastFrame
    return Math.max(minFrame, Math.min(Math.round(frame), maxFrame))
  }

  private _emit(type: ClockEventType): void {
    const event: ClockEvent = {
      type,
      frame: this._currentFrame,
      time: this.currentTime,
      isPlaying: this._isPlaying,
      playbackRate: this._playbackRate,
    }

    const listeners = this._listeners.get(type)
    if (listeners) {
      listeners.forEach((callback) => {
        try {
          callback(event)
        } catch (error) {
          logger.error(`Error in clock event listener (${type}):`, error)
        }
      })
    }
  }

  private _computeFrameAtTime(now: number): number {
    const elapsedMs = now - this._playbackStartTime
    const framesElapsed =
      ((elapsedMs * this._rate.num) / (1000 * this._rate.den)) * this._playbackRate

    if (this._playbackRate >= 0) {
      return Math.floor(this._playbackStartFrame + framesElapsed)
    }

    return Math.ceil(this._playbackStartFrame + framesElapsed)
  }

  private _advancePlaybackTo(now: number): boolean {
    const newFrame = this._computeFrameAtTime(now)

    const hasReachedEnd =
      this._playbackRate >= 0 ? newFrame > this.actualLastFrame : newFrame < this.actualFirstFrame

    if (hasReachedEnd) {
      if (this._loop) {
        const targetFrame = this._playbackRate >= 0 ? this.actualFirstFrame : this.actualLastFrame
        this._currentFrame = targetFrame
        this._playbackStartTime = now
        this._playbackStartFrame = targetFrame
        this._emit('framechange')
      } else {
        this._currentFrame = this._playbackRate >= 0 ? this.actualLastFrame : this.actualFirstFrame
        this._isPlaying = false
        this._emit('framechange')
        this._emit('ended')
        this._onEnded?.()
        this._stopAnimationLoop()
        return true
      }
    } else if (newFrame !== this._currentFrame) {
      this._currentFrame = newFrame
      if (import.meta.env.DEV) {
        _devJitterMonitor?.recordClockFrame(newFrame, false)
      }
      this._emit('framechange')
    }

    if (now - this._lastTimeUpdateEmit >= this.TIME_UPDATE_INTERVAL_MS) {
      this._lastTimeUpdateEmit = now
      this._emit('timeupdate')
    }

    return false
  }

  private _catchUpToCurrentTime(): void {
    if (!this._isPlaying) {
      return
    }

    const now = this._now()
    const playbackEnded = this._advancePlaybackTo(now)
    if (playbackEnded) {
      return
    }

    this._playbackStartTime = now
    this._playbackStartFrame = this._currentFrame
  }

  private _startAnimationLoop(): void {
    if (this._animationFrameId !== null) {
      return
    }

    const tick = (): void => {
      if (!this._isPlaying) {
        this._animationFrameId = null
        return
      }

      const now = this._now()

      if (this._advancePlaybackTo(now)) {
        this._animationFrameId = null
        return
      }

      this._animationFrameId = requestAnimationFrame(tick)
    }

    this._animationFrameId = requestAnimationFrame(tick)
  }

  private _stopAnimationLoop(): void {
    if (this._animationFrameId !== null) {
      cancelAnimationFrame(this._animationFrameId)
      this._animationFrameId = null
    }
  }
}

export function createClock(config: ClockConfig): Clock {
  return new Clock(config)
}
