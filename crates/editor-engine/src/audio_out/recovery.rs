use super::{AudioClock, MixInterval, lower_for_headless, raise_for_device};
use crate::audio_ring::RingProducer;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(super) const INITIAL_RETRY_BACKOFF: Duration = Duration::from_millis(250);
pub(super) const MAX_RETRY_BACKOFF: Duration = Duration::from_millis(2_000);
pub(super) const STABLE_STREAM_DURATION: Duration = Duration::from_secs(1);

pub(super) trait PlayableStream: Send + 'static {
    fn start(&self) -> Result<(), String>;
}

impl PlayableStream for cpal::Stream {
    fn start(&self) -> Result<(), String> {
        use cpal::traits::StreamTrait;
        self.play().map_err(|err| err.to_string())
    }
}

pub(super) struct BuiltStream<S> {
    pub(super) stream: S,
    pub(super) prod: RingProducer,
    pub(super) disconnected: Arc<AtomicBool>,
    pub(super) rate: u32,
    pub(super) channels: u16,
}

pub(super) struct LiveStream<S = cpal::Stream> {
    _stream: S,
    pub(super) prod: RingProducer,
    pub(super) disconnected: Arc<AtomicBool>,
    pub(super) opened_at: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BackoffConfig {
    pub(super) initial: Duration,
    pub(super) max: Duration,
    pub(super) stable_reset: Duration,
}

impl Default for BackoffConfig {
    fn default() -> Self {
        Self {
            initial: INITIAL_RETRY_BACKOFF,
            max: MAX_RETRY_BACKOFF,
            stable_reset: STABLE_STREAM_DURATION,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecoveryEvent {
    Unchanged,
    EnteredLive,
    ReplacedLive,
    EnteredDeviceLost,
}

pub(super) enum AudioOutputState<S = cpal::Stream> {
    Live {
        stream: LiveStream<S>,
        flap_backoff: Option<Duration>,
    },
    DeviceLost {
        next_retry_at: Instant,
        backoff: Duration,
    },
    IntentionalHeadless,
}

pub(super) struct RecoveryPlaybackState {
    pub(super) epoch: u64,
    pub(super) pending_start_clock: bool,
    pub(super) prefilled_frames: usize,
    pub(super) next_headless_tick: Instant,
    pub(super) draining_end_since: Option<Instant>,
}

pub(super) fn next_backoff(current: Duration, max: Duration) -> Duration {
    current.saturating_mul(2).min(max)
}

pub(super) fn is_env_headless() -> bool {
    std::env::var_os("EDITOR_AUDIO_HEADLESS").is_some_and(|v| v != "0" && !v.is_empty())
}

pub(super) fn activate_stream<S: PlayableStream>(
    built: BuiltStream<S>,
    clock: &AudioClock,
    now: Instant,
) -> Result<LiveStream<S>, String> {
    if let Err(err) = built.stream.start() {
        drop(built.stream);
        return Err(err);
    }
    clock.headless.store(false, Ordering::Relaxed);
    clock.set_output(built.rate, built.channels);
    Ok(LiveStream {
        _stream: built.stream,
        prod: built.prod,
        disconnected: built.disconnected,
        opened_at: now,
    })
}

impl<S> AudioOutputState<S> {
    pub(super) fn initialize<F>(
        intentional_headless: bool,
        clock: &Arc<AudioClock>,
        opener: &mut F,
        config: BackoffConfig,
        now: Instant,
    ) -> Self
    where
        F: FnMut(&Arc<AudioClock>) -> Result<LiveStream<S>, String>,
    {
        if intentional_headless {
            clock.headless.store(true, Ordering::Relaxed);
            clock.set_output(0, 0);
            return Self::IntentionalHeadless;
        }
        match opener(clock) {
            Ok(stream) => Self::Live {
                stream,
                flap_backoff: None,
            },
            Err(err) => {
                eprintln!("[rust-diag] audio_device_open_err {err}");
                clock.headless.store(true, Ordering::Relaxed);
                clock.set_output(0, 0);
                Self::DeviceLost {
                    next_retry_at: now + config.initial,
                    backoff: config.initial,
                }
            }
        }
    }

    pub(super) fn is_live(&self) -> bool {
        matches!(self, Self::Live { .. })
    }

    pub(super) fn live(&self) -> Option<&LiveStream<S>> {
        match self {
            Self::Live { stream, .. } => Some(stream),
            Self::DeviceLost { .. } | Self::IntentionalHeadless => None,
        }
    }

    pub(super) fn live_mut(&mut self) -> Option<&mut LiveStream<S>> {
        match self {
            Self::Live { stream, .. } => Some(stream),
            Self::DeviceLost { .. } | Self::IntentionalHeadless => None,
        }
    }

    pub(super) fn poll_recovery<F>(
        &mut self,
        clock: &Arc<AudioClock>,
        opener: &mut F,
        config: BackoffConfig,
        now: Instant,
    ) -> RecoveryEvent
    where
        F: FnMut(&Arc<AudioClock>) -> Result<LiveStream<S>, String>,
    {
        match self {
            Self::IntentionalHeadless => RecoveryEvent::Unchanged,
            Self::Live {
                stream,
                flap_backoff,
            } => {
                if !stream.disconnected.load(Ordering::Acquire) {
                    return RecoveryEvent::Unchanged;
                }
                let was_stable = flap_backoff.is_none()
                    || now.saturating_duration_since(stream.opened_at) >= config.stable_reset;
                let flap_delay = flap_backoff.unwrap_or(config.initial);
                // Drop the dead stream before asking the OS/host to open a replacement.
                *self = Self::DeviceLost {
                    next_retry_at: now + flap_delay,
                    backoff: flap_delay,
                };
                if !was_stable {
                    return RecoveryEvent::EnteredDeviceLost;
                }
                match opener(clock) {
                    Ok(new_stream) => {
                        *self = Self::Live {
                            stream: new_stream,
                            flap_backoff: Some(config.initial),
                        };
                        RecoveryEvent::ReplacedLive
                    }
                    Err(err) => {
                        eprintln!("[rust-diag] audio_device_reopen_err {err}");
                        *self = Self::DeviceLost {
                            next_retry_at: now + config.initial,
                            backoff: config.initial,
                        };
                        RecoveryEvent::EnteredDeviceLost
                    }
                }
            }
            Self::DeviceLost {
                next_retry_at,
                backoff,
            } => {
                if now < *next_retry_at {
                    return RecoveryEvent::Unchanged;
                }
                let cur_backoff = *backoff;
                match opener(clock) {
                    Ok(new_stream) => {
                        *self = Self::Live {
                            stream: new_stream,
                            flap_backoff: Some(next_backoff(cur_backoff, config.max)),
                        };
                        RecoveryEvent::EnteredLive
                    }
                    Err(err) => {
                        let next = next_backoff(cur_backoff, config.max);
                        eprintln!(
                            "[rust-diag] audio_device_reopen_err retry_in_ms={} {err}",
                            next.as_millis()
                        );
                        *self = Self::DeviceLost {
                            next_retry_at: now + next,
                            backoff: next,
                        };
                        RecoveryEvent::Unchanged
                    }
                }
            }
        }
    }

    pub(super) fn retry_immediately<F>(
        &mut self,
        clock: &Arc<AudioClock>,
        opener: &mut F,
        config: BackoffConfig,
        now: Instant,
    ) -> RecoveryEvent
    where
        F: FnMut(&Arc<AudioClock>) -> Result<LiveStream<S>, String>,
    {
        match self {
            Self::IntentionalHeadless => RecoveryEvent::Unchanged,
            Self::Live { stream, .. } => {
                if !stream.disconnected.load(Ordering::Acquire) {
                    return RecoveryEvent::Unchanged;
                }
                *self = Self::DeviceLost {
                    next_retry_at: now + config.initial,
                    backoff: config.initial,
                };
                match opener(clock) {
                    Ok(new_stream) => {
                        *self = Self::Live {
                            stream: new_stream,
                            flap_backoff: Some(config.initial),
                        };
                        RecoveryEvent::ReplacedLive
                    }
                    Err(err) => {
                        eprintln!("[rust-diag] audio_device_reopen_err {err}");
                        *self = Self::DeviceLost {
                            next_retry_at: now + config.initial,
                            backoff: config.initial,
                        };
                        RecoveryEvent::EnteredDeviceLost
                    }
                }
            }
            Self::DeviceLost { .. } => match opener(clock) {
                Ok(new_stream) => {
                    *self = Self::Live {
                        stream: new_stream,
                        flap_backoff: Some(config.initial),
                    };
                    RecoveryEvent::EnteredLive
                }
                Err(err) => {
                    eprintln!(
                        "[rust-diag] audio_device_reopen_err retry_in_ms={} {err}",
                        config.initial.as_millis()
                    );
                    *self = Self::DeviceLost {
                        next_retry_at: now + config.initial,
                        backoff: config.initial,
                    };
                    RecoveryEvent::Unchanged
                }
            },
        }
    }

    pub(super) fn drop_if_disconnected(
        &mut self,
        config: BackoffConfig,
        now: Instant,
    ) -> RecoveryEvent {
        match self {
            Self::Live {
                stream,
                flap_backoff,
            } if stream.disconnected.load(Ordering::Acquire) => {
                let delay = flap_backoff.unwrap_or(config.initial);
                *self = Self::DeviceLost {
                    next_retry_at: now + delay,
                    backoff: delay,
                };
                RecoveryEvent::EnteredDeviceLost
            }
            _ => RecoveryEvent::Unchanged,
        }
    }
}

pub(super) fn apply_recovery_event(
    event: RecoveryEvent,
    playing: bool,
    clock: &AudioClock,
    interval: &mut MixInterval,
    state: &mut RecoveryPlaybackState,
) {
    match event {
        RecoveryEvent::Unchanged => {}
        RecoveryEvent::EnteredLive => {
            *interval = raise_for_device(clock);
            state.draining_end_since = None;
            if playing {
                state.epoch = clock.bump_epoch_keep_sample();
                state.pending_start_clock = true;
                state.prefilled_frames = 0;
                clock.playing.store(false, Ordering::Release);
            }
        }
        RecoveryEvent::ReplacedLive => {
            if !clock.realtime() {
                *interval = raise_for_device(clock);
            }
            state.draining_end_since = None;
            if playing {
                state.epoch = clock.bump_epoch_keep_sample();
                state.pending_start_clock = true;
                state.prefilled_frames = 0;
                clock.playing.store(false, Ordering::Release);
            }
        }
        RecoveryEvent::EnteredDeviceLost => {
            clock.headless.store(true, Ordering::Relaxed);
            clock.set_output(0, 0);
            lower_for_headless(clock, interval);
            state.next_headless_tick = Instant::now();
            state.draining_end_since = None;
            if playing && state.pending_start_clock {
                state.pending_start_clock = false;
                state.prefilled_frames = 0;
                clock.playing.store(true, Ordering::Release);
            }
        }
    }
}
