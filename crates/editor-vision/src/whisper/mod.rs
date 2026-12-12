//! Whisper over ONNX Runtime: encoder + merged decoder (KV cache), greedy decoding with OpenAI's timestamp rules,
//! 30 s windows advanced by the last timestamp, word timing from [`timing`].

pub mod mel;
pub mod timing;
pub mod tokenizer;

use std::collections::HashMap;

use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde::Deserialize;

use crate::VisionError;
use crate::manifest::{ModelManifest, ModelStore};
use crate::provider::{
    SpeechSegment, SpeechSpan, SpeechTranscript, SpeechWord, TranscribeOptions, TranscriptProvider,
};
use crate::runtime::{SessionMemory, open_session};
use mel::{HOP, MelFrontEnd, N_MELS, WINDOW_FRAMES};
use timing::{Voicing, place_words};
use tokenizer::Tokenizer;

/// Seconds per timestamp token.
const TIME_PRECISION: f64 = 0.02;
/// Mel frames per encoder output position.
const INPUT_STRIDE: usize = 2;
/// Most tokens decoded in one 30 s window (half the text context, as OpenAI's decoder).
const MAX_WINDOW_TOKENS: usize = 224;
/// OpenAI's decoding fallback: a window is decoded greedily, then sampled at rising temperatures while the text
/// repeats itself (gzip compression ratio above 2.4) or the decoder is unsure of it (mean log probability below
/// -1), unless the window is judged silent (no-speech probability above 0.6).
const TEMPERATURES: [f32; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];
const COMPRESSION_RATIO_THRESHOLD: f32 = 2.4;
const LOGPROB_THRESHOLD: f32 = -1.0;
const NO_SPEECH_THRESHOLD: f32 = 0.6;
/// Shortest stretch of quiet audio recorded as a silence.
const MIN_SILENCE_SECONDS: f64 = 0.1;

#[derive(Deserialize)]
struct GenerationConfig {
    decoder_start_token_id: u32,
    eos_token_id: u32,
    no_timestamps_token_id: u32,
    max_initial_timestamp_index: usize,
    lang_to_id: HashMap<String, u32>,
    task_to_id: HashMap<String, u32>,
    #[serde(default)]
    suppress_tokens: Vec<u32>,
    #[serde(default)]
    begin_suppress_tokens: Vec<u32>,
}

#[derive(Deserialize)]
struct ModelConfig {
    decoder_layers: usize,
    decoder_attention_heads: usize,
    d_model: usize,
    vocab_size: usize,
}

pub struct Whisper {
    encoder: Session,
    decoder: Session,
    tokenizer: Tokenizer,
    generation: GenerationConfig,
    layers: usize,
    heads: usize,
    head_dim: usize,
    vocab: usize,
    front: MelFrontEnd,
}

/// One decoder pass: the last position's logits, the first position's logits (first pass only, empty otherwise),
/// then the present decoder and (first pass only) encoder key/values.
struct StepOutput {
    logits: Vec<f32>,
    first_logits: Vec<f32>,
    present_dec: Vec<DynValue>,
    present_enc: Vec<DynValue>,
}

struct DecodedWindow {
    tokens: Vec<u32>,
    /// Probability of each chosen token at temperature 1.
    probs: Vec<f32>,
    /// Mean log probability of the chosen tokens and the end of text, as OpenAI's `avg_logprob`.
    avg_logprob: f32,
    /// Probability of `<|nospeech|>` at the start-of-transcript position.
    no_speech_prob: f32,
    compression_ratio: f32,
}

impl DecodedWindow {
    fn needs_fallback(&self) -> bool {
        if self.no_speech_prob > NO_SPEECH_THRESHOLD {
            return false;
        }
        self.compression_ratio > COMPRESSION_RATIO_THRESHOLD || self.avg_logprob < LOGPROB_THRESHOLD
    }

    /// OpenAI skips a window that is probably silence and decoded with low confidence.
    fn is_silent(&self) -> bool {
        self.no_speech_prob > NO_SPEECH_THRESHOLD && self.avg_logprob < LOGPROB_THRESHOLD
    }

    /// Suppress a window that is either silent or still fails fallback quality thresholds
    /// (repetitive looping or low confidence) after exhausting all fallback temperatures.
    fn should_suppress(&self) -> bool {
        self.is_silent() || self.needs_fallback()
    }
}

/// Computes `(start, end)` bounds (in seconds) for a single-segment window where `slices` is empty,
/// honoring the leading timestamp token (`tokens.first()`) when present.
fn single_segment_bounds(
    tokens: &[u32],
    ts_begin: u32,
    offset: f64,
    window_seconds: f64,
) -> (f64, f64) {
    let ts = |t: u32| f64::from(t - ts_begin) * TIME_PRECISION;
    let start_rel = tokens
        .first()
        .copied()
        .filter(|&t| t >= ts_begin)
        .map_or(0.0, |t| ts(t).min(window_seconds));
    let end_rel = tokens
        .iter()
        .rev()
        .find(|&&t| t >= ts_begin)
        .map_or(window_seconds, |&t| ts(t).min(window_seconds));
    let end_rel = if end_rel > start_rel {
        end_rel
    } else {
        window_seconds.max(start_rel)
    };
    (offset + start_rel, offset + end_rel)
}

/// Drives temperature fallback over `TEMPERATURES`, polling `should_continue` before each
/// temperature so cancellation returns `VisionError::Cancelled` immediately without executing
/// remaining temperatures.
fn run_temperature_fallback<F>(
    seed: u64,
    should_continue: &mut dyn FnMut() -> bool,
    mut decode_at: F,
) -> Result<DecodedWindow, VisionError>
where
    F: FnMut(f32, &mut Sampler, &mut dyn FnMut() -> bool) -> Result<DecodedWindow, VisionError>,
{
    let mut attempt = None;
    for (i, &temperature) in TEMPERATURES.iter().enumerate() {
        if !should_continue() {
            return Err(VisionError::Cancelled);
        }
        let mut sampler = Sampler::new(seed ^ ((i as u64) << 56));
        let decoded = decode_at(temperature, &mut sampler, should_continue)?;
        let done = !decoded.needs_fallback();
        attempt = Some(decoded);
        if done {
            break;
        }
    }
    attempt.ok_or_else(|| VisionError::InvalidModel("no decoding temperatures".into()))
}

/// Bytes of `text` over its zlib-compressed size: repetitive (looping) text compresses well.
fn compression_ratio(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(text.as_bytes(), 6);
    text.len() as f32 / packed.len().max(1) as f32
}

/// Deterministic xorshift64* stream for sampling, seeded per window and temperature.
struct Sampler(u64);

impl Sampler {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next_unit(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Suppresses text tokens in `logits[..ts_begin]` when the combined timestamp probability exceeds
/// the highest single text-token probability, using shifted log-sum-exp to avoid f32 underflow.
fn suppress_text_if_timestamps_dominate(logits: &mut [f32], ts_begin: usize) {
    let ninf = f32::NEG_INFINITY;
    let max = logits.iter().copied().fold(ninf, f32::max);
    if !max.is_finite() || ts_begin >= logits.len() {
        return;
    }
    let log_sum_exp = |range: &[f32]| -> f32 {
        let m = range.iter().copied().fold(ninf, f32::max);
        if !m.is_finite() {
            return ninf;
        }
        let s: f32 = range.iter().map(|&l| (l - m).exp()).sum();
        m + s.ln()
    };
    let log_total = log_sum_exp(logits);
    let ts_logprob = log_sum_exp(&logits[ts_begin..]) - log_total;
    let max_text = logits[..ts_begin].iter().copied().fold(ninf, f32::max);
    let max_text_logprob = if max_text.is_finite() {
        max_text - log_total
    } else {
        ninf
    };
    if ts_logprob > max_text_logprob {
        for l in logits.iter_mut().take(ts_begin) {
            *l = ninf;
        }
    }
}

/// Log of the softmax of `logits` at `index`.
fn log_softmax_at(logits: &[f32], index: usize) -> f32 {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !max.is_finite() {
        return f32::NEG_INFINITY;
    }
    let total: f32 = logits.iter().map(|&l| (l - max).exp()).sum();
    logits[index] - max - total.ln()
}

/// Draws an index from `softmax(logits / temperature)`.
fn sample(logits: &[f32], temperature: f32, sampler: &mut Sampler) -> u32 {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let weights: Vec<f32> = logits
        .iter()
        .map(|&l| ((l - max) / temperature).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    let mut target = sampler.next_unit() * total;
    let mut last_finite = 0;
    for (i, &w) in weights.iter().enumerate() {
        if w > 0.0 {
            last_finite = i;
            if target < w {
                return i as u32;
            }
            target -= w;
        }
    }
    last_finite as u32
}

impl Whisper {
    /// Opens an installed model. Fails with `ModelMissing` (and touches nothing else) when a file is absent.
    pub fn load(
        store: &ModelStore,
        manifest: &'static ModelManifest,
        intra_threads: usize,
        memory: SessionMemory,
    ) -> Result<Self, VisionError> {
        let dir = store.require(manifest)?;
        let read_json = |name: &str| -> Result<Vec<u8>, VisionError> {
            let p = dir.join(name);
            std::fs::read(&p).map_err(|e| VisionError::io(p, e))
        };
        let generation: GenerationConfig =
            serde_json::from_slice(&read_json("generation_config.json")?)
                .map_err(|e| VisionError::InvalidModel(format!("generation_config.json: {e}")))?;
        let cfg: ModelConfig = serde_json::from_slice(&read_json("config.json")?)
            .map_err(|e| VisionError::InvalidModel(format!("config.json: {e}")))?;
        if cfg.decoder_attention_heads == 0
            || !cfg.d_model.is_multiple_of(cfg.decoder_attention_heads)
        {
            return Err(VisionError::InvalidModel(
                "attention heads do not divide d_model".into(),
            ));
        }
        let tokenizer = Tokenizer::load(&dir.join("vocab.json"))?;
        let encoder = open_session(&dir.join("encoder_model.onnx"), intra_threads, memory)?;
        let decoder = open_session(
            &dir.join("decoder_model_merged.onnx"),
            intra_threads,
            memory,
        )?;
        Ok(Self {
            encoder,
            decoder,
            tokenizer,
            generation,
            layers: cfg.decoder_layers,
            heads: cfg.decoder_attention_heads,
            head_dim: cfg.d_model / cfg.decoder_attention_heads,
            vocab: cfg.vocab_size,
            front: MelFrontEnd::new(),
        })
    }

    fn timestamp_begin(&self) -> u32 {
        self.generation.no_timestamps_token_id + 1
    }

    fn encode(&mut self, samples: &[f32]) -> Result<DynValue, VisionError> {
        let features = self.front.features(samples);
        let input = Tensor::from_array(([1usize, N_MELS, WINDOW_FRAMES], features))?;
        let mut out = self.encoder.run(ort::inputs!["input_features" => input])?;
        out.remove("last_hidden_state")
            .ok_or_else(|| VisionError::InvalidModel("encoder has no last_hidden_state".into()))
    }

    fn empty_past(&self) -> Result<DynValue, VisionError> {
        Ok(
            Tensor::from_array(([1usize, self.heads, 0, self.head_dim], Vec::<f32>::new()))?
                .into_dyn(),
        )
    }

    /// One decoder pass. Returns the last position's logits and the present key/values.
    fn step(
        &mut self,
        ids: &[u32],
        encoder_states: &DynValue,
        past: Option<(&[DynValue], &[DynValue])>,
    ) -> Result<StepOutput, VisionError> {
        let ids_tensor = Tensor::from_array((
            [1usize, ids.len()],
            ids.iter().map(|&t| i64::from(t)).collect::<Vec<_>>(),
        ))?;
        let use_cache = Tensor::from_array(([1usize], vec![past.is_some()]))?;
        let empties: Vec<DynValue> = if past.is_none() {
            (0..self.layers * 4)
                .map(|_| self.empty_past())
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        let mut inputs: Vec<(String, SessionInputValue<'_>)> =
            Vec::with_capacity(3 + self.layers * 4);
        inputs.push(("input_ids".into(), ids_tensor.into()));
        inputs.push(("encoder_hidden_states".into(), encoder_states.into()));
        for l in 0..self.layers {
            let names = [
                format!("past_key_values.{l}.decoder.key"),
                format!("past_key_values.{l}.decoder.value"),
                format!("past_key_values.{l}.encoder.key"),
                format!("past_key_values.{l}.encoder.value"),
            ];
            match past {
                Some((dec, enc)) => {
                    let [dk, dv, ek, ev] = names;
                    inputs.push((dk, (&dec[2 * l]).into()));
                    inputs.push((dv, (&dec[2 * l + 1]).into()));
                    inputs.push((ek, (&enc[2 * l]).into()));
                    inputs.push((ev, (&enc[2 * l + 1]).into()));
                }
                None => {
                    for (i, name) in names.into_iter().enumerate() {
                        inputs.push((name, (&empties[4 * l + i]).into()));
                    }
                }
            }
        }
        inputs.push(("use_cache_branch".into(), use_cache.into()));
        let layers = self.layers;
        let vocab = self.vocab;
        let mut out = self.decoder.run(inputs)?;
        let (logits, first_logits) = {
            let (shape, data) = out["logits"].try_extract_tensor::<f32>()?;
            let v = shape.last().copied().unwrap_or(0) as usize;
            if v != vocab || data.len() < v {
                return Err(VisionError::InvalidModel(format!(
                    "logits width {v}, expected {vocab}"
                )));
            }
            let first = if past.is_none() {
                data[..v].to_vec()
            } else {
                Vec::new()
            };
            (data[data.len() - v..].to_vec(), first)
        };
        let mut present_dec = Vec::with_capacity(layers * 2);
        let mut present_enc = Vec::with_capacity(layers * 2);
        for l in 0..layers {
            for kind in ["key", "value"] {
                let name = format!("present.{l}.decoder.{kind}");
                present_dec.push(
                    out.remove(&name).ok_or_else(|| {
                        VisionError::InvalidModel(format!("decoder has no {name}"))
                    })?,
                );
            }
            if past.is_none() {
                for kind in ["key", "value"] {
                    let name = format!("present.{l}.encoder.{kind}");
                    present_enc.push(out.remove(&name).ok_or_else(|| {
                        VisionError::InvalidModel(format!("decoder has no {name}"))
                    })?);
                }
            }
        }
        Ok(StepOutput {
            logits,
            first_logits,
            present_dec,
            present_enc,
        })
    }

    fn detect_language(&mut self, encoder_states: &DynValue) -> Result<(String, u32), VisionError> {
        let logits = self
            .step(
                &[self.generation.decoder_start_token_id],
                encoder_states,
                None,
            )?
            .logits;
        self.generation
            .lang_to_id
            .iter()
            .filter_map(|(code, &id)| logits.get(id as usize).map(|&l| (code, id, l)))
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(code, id, _)| {
                (
                    code.trim_matches(|c| c == '<' || c == '>' || c == '|')
                        .to_owned(),
                    id,
                )
            })
            .ok_or_else(|| VisionError::InvalidModel("no language tokens".into()))
    }

    /// `<|nospeech|>`, which OpenAI's vocabulary places just before `<|notimestamps|>`.
    fn no_speech_token(&self) -> u32 {
        self.generation.no_timestamps_token_id - 1
    }

    /// One decode of a window at `temperature` (0 is greedy).
    fn decode_window(
        &mut self,
        encoder_states: &DynValue,
        language: u32,
        temperature: f32,
        sampler: &mut Sampler,
        should_continue: &mut dyn FnMut() -> bool,
    ) -> Result<DecodedWindow, VisionError> {
        if !should_continue() {
            return Err(VisionError::Cancelled);
        }
        let transcribe = self
            .generation
            .task_to_id
            .get("transcribe")
            .copied()
            .ok_or_else(|| VisionError::InvalidModel("no transcribe task token".into()))?;
        let prompt = [self.generation.decoder_start_token_id, language, transcribe];
        let first = self.step(&prompt, encoder_states, None)?;
        let no_speech_prob =
            log_softmax_at(&first.first_logits, self.no_speech_token() as usize).exp();
        let past_enc = first.present_enc;
        let mut past_dec = first.present_dec;
        let mut logits = first.logits;
        let mut tokens = Vec::new();
        let mut probs = Vec::new();
        let mut sum_logprob = 0.0f32;
        let eot = self.generation.eos_token_id;
        loop {
            if !should_continue() {
                return Err(VisionError::Cancelled);
            }
            self.apply_rules(&mut logits, &tokens);
            let next = if temperature > 0.0 {
                sample(&logits, temperature, sampler)
            } else {
                argmax_with_prob(&logits).0
            };
            let logprob = log_softmax_at(&logits, next as usize);
            sum_logprob += logprob;
            if next == eot || tokens.len() >= MAX_WINDOW_TOKENS {
                break;
            }
            tokens.push(next);
            probs.push(logprob.exp());
            let step = self.step(&[next], encoder_states, Some((&past_dec, &past_enc)))?;
            logits = step.logits;
            past_dec = step.present_dec;
        }
        let text: Vec<u8> = tokens
            .iter()
            .filter(|&&t| t < eot)
            .flat_map(|&t| self.tokenizer.token_bytes(t).iter().copied())
            .collect();
        Ok(DecodedWindow {
            avg_logprob: sum_logprob / (tokens.len() + 1) as f32,
            compression_ratio: compression_ratio(&String::from_utf8_lossy(&text)),
            no_speech_prob,
            tokens,
            probs,
        })
    }

    /// Decodes a window greedily, then at each higher temperature while the result loops or is unsure; keeps the
    /// last attempt, as OpenAI's `decode_with_fallback`. Polls `should_continue` before each temperature and each
    /// token step so cancellation aborts immediately without holding `ACTIVE_TRANSCRIPTION`.
    fn decode_with_fallback(
        &mut self,
        encoder_states: &DynValue,
        language: u32,
        seed: u64,
        should_continue: &mut dyn FnMut() -> bool,
    ) -> Result<DecodedWindow, VisionError> {
        run_temperature_fallback(seed, should_continue, |temperature, sampler, keep_going| {
            self.decode_window(encoder_states, language, temperature, sampler, keep_going)
        })
    }

    /// Memory diagnosis: decodes the first 30 s window of `samples` in stages and calls `after(stage, detail)` once
    /// the encoder has run, once the first decoder pass has run, every 16 greedy tokens, and at the end.
    #[doc(hidden)]
    pub fn stage_first_window(
        &mut self,
        samples: &[f32],
        language: &str,
        after: &mut dyn FnMut(&str, String),
    ) -> Result<(), VisionError> {
        let shape = |v: &DynValue| -> String {
            v.try_extract_tensor::<f32>()
                .map(|(s, _)| {
                    s.iter()
                        .map(|d| d.to_string())
                        .collect::<Vec<_>>()
                        .join("x")
                })
                .unwrap_or_default()
        };
        let lang = self
            .generation
            .lang_to_id
            .get(&format!("<|{language}|>"))
            .copied()
            .ok_or_else(|| {
                VisionError::InvalidModel(format!("language `{language}` is not supported"))
            })?;
        let transcribe = self
            .generation
            .task_to_id
            .get("transcribe")
            .copied()
            .ok_or_else(|| VisionError::InvalidModel("no transcribe task token".into()))?;
        let window = &samples[..samples.len().min(mel::WINDOW_SAMPLES)];
        let features = self.front.features(window);
        after("log-mel features", format!("{} values", features.len()));
        drop(features);
        let states = self.encode(window)?;
        after("encoder", format!("last_hidden_state {}", shape(&states)));
        drop(self.encode(window)?);
        after("encoder again", "same window, output dropped".into());
        let prompt = [self.generation.decoder_start_token_id, lang, transcribe];
        let first = self.step(&prompt, &states, None)?;
        let (mut logits, mut past_dec, past_enc) =
            (first.logits, first.present_dec, first.present_enc);
        after(
            "decoder first pass",
            format!(
                "{} decoder key/values {} and {} encoder key/values {} held",
                past_dec.len(),
                past_dec.first().map(&shape).unwrap_or_default(),
                past_enc.len(),
                past_enc.first().map(&shape).unwrap_or_default()
            ),
        );
        let mut tokens = Vec::new();
        while tokens.len() < MAX_WINDOW_TOKENS {
            self.apply_rules(&mut logits, &tokens);
            let (next, _) = argmax_with_prob(&logits);
            if next == self.generation.eos_token_id {
                break;
            }
            tokens.push(next);
            let step = self.step(&[next], &states, Some((&past_dec, &past_enc)))?;
            logits = step.logits;
            past_dec = step.present_dec;
            if tokens.len() % 16 == 0 {
                after(
                    "greedy step",
                    format!(
                        "token {}: {} decoder key/values {} held",
                        tokens.len(),
                        past_dec.len(),
                        past_dec.first().map(&shape).unwrap_or_default()
                    ),
                );
            }
        }
        after("greedy loop done", format!("{} tokens", tokens.len()));
        Ok(())
    }

    /// OpenAI's `SuppressTokens`, `SuppressBlank` and `ApplyTimestampRules` on one row of logits.
    fn apply_rules(&self, logits: &mut [f32], sampled: &[u32]) {
        let eot = self.generation.eos_token_id as usize;
        let ts_begin = self.timestamp_begin() as usize;
        let ninf = f32::NEG_INFINITY;
        // Special tokens between end-of-text and the first timestamp (start, languages, tasks, no-timestamps).
        for l in logits.iter_mut().take(ts_begin).skip(eot + 1) {
            *l = ninf;
        }
        for &t in &self.generation.suppress_tokens {
            if let Some(l) = logits.get_mut(t as usize) {
                *l = ninf;
            }
        }
        if sampled.is_empty() {
            for &t in &self.generation.begin_suppress_tokens {
                if let Some(l) = logits.get_mut(t as usize) {
                    *l = ninf;
                }
            }
            // The first token is a timestamp no later than max_initial_timestamp_index.
            for l in logits.iter_mut().take(ts_begin) {
                *l = ninf;
            }
            let last_allowed = ts_begin + self.generation.max_initial_timestamp_index + 1;
            for l in logits.iter_mut().skip(last_allowed) {
                *l = ninf;
            }
            return;
        }
        let is_ts = |t: u32| t as usize >= ts_begin;
        let last_was_ts = sampled.last().is_some_and(|&t| is_ts(t));
        let penultimate_was_ts = sampled.len() < 2 || is_ts(sampled[sampled.len() - 2]);
        if last_was_ts {
            if penultimate_was_ts {
                for l in logits.iter_mut().skip(ts_begin) {
                    *l = ninf;
                }
            } else {
                for l in logits.iter_mut().take(eot) {
                    *l = ninf;
                }
            }
        }
        if let Some(&last_ts) = sampled.iter().rev().find(|&&t| is_ts(t)) {
            let floor = if last_was_ts && !penultimate_was_ts {
                last_ts as usize
            } else {
                last_ts as usize + 1
            };
            for l in logits.iter_mut().take(floor).skip(ts_begin) {
                *l = ninf;
            }
        }
        suppress_text_if_timestamps_dominate(logits, ts_begin);
    }

    /// Words of a run of text tokens: whitespace splits space-delimited scripts, while CJK characters
    /// segment individually with full-width/trailing punctuation attached to the preceding unit.
    fn words_of(&self, tokens: &[u32], probs: &[f32]) -> Vec<(String, f32)> {
        let pieces: Vec<(&[u8], f32)> = tokens
            .iter()
            .zip(probs)
            .map(|(&t, &p)| (self.tokenizer.token_bytes(t), p))
            .filter(|(b, _)| !b.is_empty())
            .collect();
        split_words_from_tokens(&pieces)
    }

    fn segment(
        &self,
        tokens: &[u32],
        probs: &[f32],
        start: f64,
        end: f64,
        voicing: &Voicing,
    ) -> Option<SpeechSegment> {
        let ts_begin = self.timestamp_begin();
        let (text_tokens, text_probs): (Vec<u32>, Vec<f32>) = tokens
            .iter()
            .zip(probs)
            .filter(|(t, _)| **t < self.generation.eos_token_id && **t < ts_begin)
            .map(|(t, p)| (*t, *p))
            .unzip();
        let words = self.words_of(&text_tokens, &text_probs);
        if words.is_empty() {
            return None;
        }
        let weights: Vec<usize> = words.iter().map(|(w, _)| w.chars().count()).collect();
        let times = place_words(&weights, start, end, voicing);
        let words: Vec<SpeechWord> = words
            .into_iter()
            .zip(times)
            .map(|((text, confidence), (s, e))| SpeechWord {
                text,
                start: s,
                end: e,
                confidence,
            })
            .collect();
        let text = join_segment_words(&words);
        Some(SpeechSegment {
            text,
            start,
            end,
            words,
        })
    }
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{3100}'..='\u{312F}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF65}'..='\u{FF9F}'
            | '\u{20000}'..='\u{2FA1F}'
    )
}

fn is_cjk_punctuation(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

fn is_cjk_opening_punct(c: char) -> bool {
    matches!(c, '「' | '『' | '（' | '【' | '《' | '〈')
}

fn is_trailing_punct(c: char) -> bool {
    matches!(
        c,
        '。' | '！'
            | '？'
            | '，'
            | '、'
            | '；'
            | '：'
            | '．'
            | '」'
            | '』'
            | '）'
            | '】'
            | '》'
            | '〉'
            | '”'
            | '’'
            | '…'
            | '.'
            | ','
            | '!'
            | '?'
            | ';'
            | ':'
    )
}

fn needs_word_separator(previous: &str, next: &str) -> bool {
    let Some(prev_ch) = previous.trim_end().chars().last() else {
        return false;
    };
    let Some(next_ch) = next.trim_start().chars().next() else {
        return false;
    };
    !(is_cjk_char(prev_ch)
        || is_cjk_char(next_ch)
        || is_cjk_punctuation(prev_ch)
        || is_cjk_punctuation(next_ch))
}

fn join_segment_words(words: &[SpeechWord]) -> String {
    let mut out = String::new();
    for word in words {
        if !out.is_empty() && needs_word_separator(&out, &word.text) {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
}

/// Splits decoded token byte slices and probabilities into words. Concatenates bytes before UTF-8 decoding so
/// multi-byte characters split across byte-level BPE tokens stay intact, segments CJK characters individually,
/// and attaches opening/trailing punctuation cleanly.
fn split_words_from_tokens(pieces: &[(&[u8], f32)]) -> Vec<(String, f32)> {
    let total_bytes: usize = pieces.iter().map(|(b, _)| b.len()).sum();
    let mut all_bytes = Vec::with_capacity(total_bytes);
    let mut byte_source: Vec<(usize, f32)> = Vec::with_capacity(total_bytes);
    for (tok_idx, &(bytes, prob)) in pieces.iter().enumerate() {
        all_bytes.extend_from_slice(bytes);
        byte_source.extend(std::iter::repeat_n((tok_idx, prob), bytes.len()));
    }

    struct WordAcc {
        text: String,
        token_ids: Vec<(usize, f32)>,
        is_cjk: bool,
    }
    impl WordAcc {
        fn add_span(&mut self, byte_source: &[(usize, f32)], start: usize, end: usize) {
            for &(tid, prob) in &byte_source[start..end] {
                if !self.token_ids.iter().any(|&(id, _)| id == tid) {
                    self.token_ids.push((tid, prob));
                }
            }
        }
        fn finish(self) -> (String, f32) {
            let n = self.token_ids.len().max(1) as f32;
            let sum: f32 = self.token_ids.iter().map(|&(_, p)| p).sum();
            (self.text, sum / n)
        }
    }

    let mut finished: Vec<WordAcc> = Vec::new();
    let mut current: Option<WordAcc> = None;
    let mut pending_prefix: Option<WordAcc> = None;
    let mut saw_space = true;

    let mut byte_offset = 0usize;
    for chunk in all_bytes.utf8_chunks() {
        for ch in chunk.valid().chars() {
            let len = ch.len_utf8();
            let start = byte_offset;
            let end = byte_offset + len;
            byte_offset = end;

            if ch.is_whitespace() {
                if let Some(w) = current.take() {
                    finished.push(w);
                }
                saw_space = true;
                continue;
            }

            if is_cjk_opening_punct(ch) {
                if let Some(w) = current.take() {
                    finished.push(w);
                }
                let prefix = pending_prefix.get_or_insert_with(|| WordAcc {
                    text: String::new(),
                    token_ids: Vec::new(),
                    is_cjk: true,
                });
                prefix.text.push(ch);
                prefix.add_span(&byte_source, start, end);
                saw_space = false;
                continue;
            }

            if is_cjk_char(ch) {
                if let Some(w) = current.take() {
                    finished.push(w);
                }
                let mut w = pending_prefix.take().unwrap_or_else(|| WordAcc {
                    text: String::new(),
                    token_ids: Vec::new(),
                    is_cjk: true,
                });
                w.is_cjk = true;
                w.text.push(ch);
                w.add_span(&byte_source, start, end);
                current = Some(w);
                saw_space = false;
                continue;
            }

            if is_trailing_punct(ch) && !saw_space {
                if let Some(w) = current.as_mut() {
                    w.text.push(ch);
                    w.add_span(&byte_source, start, end);
                    continue;
                }
                if let Some(w) = finished.last_mut() {
                    w.text.push(ch);
                    w.add_span(&byte_source, start, end);
                    continue;
                }
            }

            // Non-CJK character: flush an open CJK word before starting a Latin/ASCII word.
            if current.as_ref().is_some_and(|w| w.is_cjk)
                && let Some(w) = current.take()
            {
                finished.push(w);
            }
            let w = current.get_or_insert_with(|| {
                pending_prefix.take().map_or_else(
                    || WordAcc {
                        text: String::new(),
                        token_ids: Vec::new(),
                        is_cjk: false,
                    },
                    |mut p| {
                        p.is_cjk = false;
                        p
                    },
                )
            });
            w.text.push(ch);
            w.add_span(&byte_source, start, end);
            saw_space = false;
        }
        let invalid_len = chunk.invalid().len();
        if invalid_len > 0 {
            let start = byte_offset;
            let end = byte_offset + invalid_len;
            byte_offset = end;
            let w = current.get_or_insert_with(|| WordAcc {
                text: String::new(),
                token_ids: Vec::new(),
                is_cjk: false,
            });
            w.text.push(char::REPLACEMENT_CHARACTER);
            w.add_span(&byte_source, start, end);
            saw_space = false;
        }
    }

    if let Some(w) = current.take() {
        finished.push(w);
    }
    if let Some(p) = pending_prefix.take() {
        finished.push(p);
    }

    finished
        .into_iter()
        .filter(|w| !w.text.is_empty())
        .map(WordAcc::finish)
        .collect()
}

impl TranscriptProvider for Whisper {
    fn transcribe(
        &mut self,
        samples: &[f32],
        options: &TranscribeOptions,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<SpeechTranscript, VisionError> {
        let voicing = Voicing::from_samples(samples);
        let total_frames = samples.len().div_ceil(HOP);
        let ts_begin = self.timestamp_begin();
        let mut language: Option<(String, u32)> = match &options.language {
            Some(code) => {
                let key = format!("<|{code}|>");
                let id = self
                    .generation
                    .lang_to_id
                    .get(&key)
                    .copied()
                    .ok_or_else(|| {
                        VisionError::InvalidModel(format!("language `{code}` is not supported"))
                    })?;
                Some((code.clone(), id))
            }
            None => None,
        };
        let mut fallback_language: Option<(String, u32)> = None;
        let mut segments = Vec::new();
        let mut seek = 0usize;
        while seek < total_frames {
            let base_progress = seek as f32 / total_frames as f32;
            if !progress(base_progress) {
                return Err(VisionError::Cancelled);
            }
            let window_frames = (total_frames - seek).min(WINDOW_FRAMES);
            let from = seek * HOP;
            let to = (from + window_frames * HOP).min(samples.len());
            let offset = seek as f64 / 100.0;
            let window_seconds = window_frames as f64 / 100.0;
            let states = self.encode(&samples[from..to])?;
            if !progress(base_progress) {
                return Err(VisionError::Cancelled);
            }
            let (lang_id, detected_lang) = match &language {
                Some((_, id)) => (*id, None),
                None => {
                    let detected = self.detect_language(&states)?;
                    let id = detected.1;
                    (id, Some(detected))
                }
            };
            let decoded =
                self.decode_with_fallback(&states, lang_id, seek as u64 + 1, &mut || {
                    progress(base_progress)
                })?;
            if decoded.should_suppress() {
                seek += window_frames;
                continue;
            }
            // Only lock auto-detected language on voiced non-silent windows so a quiet/silent
            // leading window cannot pin the entire clip to a misdetected language.
            if let Some(detected) = detected_lang {
                if voicing.has_voiced_in(seek, seek + window_frames) {
                    language = Some(detected);
                } else {
                    fallback_language.get_or_insert(detected);
                }
            }
            let DecodedWindow { tokens, probs, .. } = decoded;
            let ts = |t: u32| f64::from(t - ts_begin) * TIME_PRECISION;
            let is_ts: Vec<bool> = tokens.iter().map(|&t| t >= ts_begin).collect();
            let n = tokens.len();
            let single_ending = n >= 2 && !is_ts[n - 2] && is_ts[n - 1];
            let mut slices: Vec<usize> = (1..n).filter(|&i| is_ts[i - 1] && is_ts[i]).collect();
            let advance = if !slices.is_empty() {
                if single_ending {
                    slices.push(n);
                }
                let mut last = 0;
                for &cur in &slices {
                    let seg = &tokens[last..cur];
                    if let (Some(&a), Some(&b)) = (seg.first(), seg.last())
                        && a >= ts_begin
                        && b >= ts_begin
                    {
                        let start = offset + ts(a).min(window_seconds);
                        let end = offset + ts(b).min(window_seconds);
                        if let Some(s) = self.segment(seg, &probs[last..cur], start, end, &voicing)
                        {
                            segments.push(s);
                        }
                    }
                    last = cur;
                }
                if single_ending {
                    window_frames
                } else {
                    let last_ts = tokens[last - 1];
                    (last_ts - ts_begin) as usize * INPUT_STRIDE
                }
            } else {
                let (start, end) = single_segment_bounds(&tokens, ts_begin, offset, window_seconds);
                if let Some(s) = self.segment(&tokens, &probs, start, end, &voicing) {
                    segments.push(s);
                }
                window_frames
            };
            seek += if advance == 0 {
                window_frames
            } else {
                advance.min(window_frames)
            };
        }
        progress(1.0);
        Ok(SpeechTranscript {
            language: language
                .or(fallback_language)
                .map(|(code, _)| code)
                .unwrap_or_default(),
            segments,
            silences: voicing
                .silences(MIN_SILENCE_SECONDS)
                .into_iter()
                .map(|(start, end)| SpeechSpan { start, end })
                .collect(),
        })
    }
}

fn argmax_with_prob(logits: &[f32]) -> (u32, f32) {
    let (mut best, mut best_l) = (0usize, f32::NEG_INFINITY);
    for (i, &l) in logits.iter().enumerate() {
        if l > best_l {
            best = i;
            best_l = l;
        }
    }
    let total: f32 = logits.iter().map(|&l| (l - best_l).exp()).sum();
    (best as u32, if total > 0.0 { 1.0 / total } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looping_text_compresses_past_the_fallback_threshold() {
        let speech = "Sun Tzu said: The art of war is of vital importance to the State.";
        let looping =
            "the the the the the the the the the the the the the the the the the the the the";
        assert!(compression_ratio(speech) < COMPRESSION_RATIO_THRESHOLD);
        assert!(compression_ratio(looping) > COMPRESSION_RATIO_THRESHOLD);
        assert_eq!(compression_ratio(""), 0.0);
    }

    #[test]
    fn sampling_is_deterministic_and_follows_the_distribution() {
        let logits = [0.0f32, 2.0, f32::NEG_INFINITY, 1.0];
        let draw = |seed| {
            let mut sampler = Sampler::new(seed);
            (0..2_000)
                .map(|_| sample(&logits, 1.0, &mut sampler))
                .collect::<Vec<_>>()
        };
        assert_eq!(draw(7), draw(7));
        let picks = draw(7);
        let count = |i| picks.iter().filter(|&&p| p == i).count();
        assert_eq!(count(2), 0, "a suppressed token is never drawn");
        assert!(count(1) > count(3) && count(3) > count(0));
    }

    #[test]
    fn a_confident_window_needs_no_fallback_and_silence_is_skipped() {
        let window = |avg_logprob, no_speech_prob, compression_ratio| DecodedWindow {
            tokens: Vec::new(),
            probs: Vec::new(),
            avg_logprob,
            no_speech_prob,
            compression_ratio,
        };
        assert!(!window(-0.3, 0.01, 1.4).needs_fallback());
        assert!(window(-1.4, 0.01, 1.4).needs_fallback());
        assert!(window(-0.3, 0.01, 3.0).needs_fallback());
        assert!(!window(-1.4, 0.9, 1.4).needs_fallback());
        assert!(window(-1.4, 0.9, 1.4).is_silent());
        assert!(!window(-0.3, 0.9, 1.4).is_silent());
    }

    #[test]
    fn cjk_and_mixed_tokens_segment_cleanly_without_spurious_spaces() {
        // Multi-byte UTF-8 character "你" split across two BPE tokens + full-width punctuation.
        let ni = "你".as_bytes();
        let pieces: Vec<(&[u8], f32)> = vec![
            (&ni[..2], 0.8),
            (&ni[2..], 0.6),
            ("好世界。".as_bytes(), 0.9),
            ("今天很好！".as_bytes(), 0.95),
        ];
        let words = split_words_from_tokens(&pieces);
        assert_eq!(
            words.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            vec!["你", "好", "世", "界。", "今", "天", "很", "好！"]
        );
        assert!((words[0].1 - 0.7).abs() < 1e-5);

        let speech_words: Vec<SpeechWord> = words
            .iter()
            .map(|(text, confidence)| SpeechWord {
                text: text.clone(),
                start: 0.0,
                end: 1.0,
                confidence: *confidence,
            })
            .collect();
        assert_eq!(join_segment_words(&speech_words), "你好世界。今天很好！");

        // Mixed CJK + ASCII words keep ASCII words grouped and omit spaces around CJK.
        let mixed = split_words_from_tokens(&[("我用AI写代码。".as_bytes(), 1.0)]);
        assert_eq!(
            mixed.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            vec!["我", "用", "AI", "写", "代", "码。"]
        );
        let mixed_words: Vec<SpeechWord> = mixed
            .iter()
            .map(|(text, confidence)| SpeechWord {
                text: text.clone(),
                start: 0.0,
                end: 1.0,
                confidence: *confidence,
            })
            .collect();
        assert_eq!(join_segment_words(&mixed_words), "我用AI写代码。");

        // Japanese with quotes and full-width question mark.
        let ja = split_words_from_tokens(&[("「こんにちは。」元気ですか？".as_bytes(), 1.0)]);
        assert_eq!(
            ja.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            vec![
                "「こ",
                "ん",
                "に",
                "ち",
                "は。」",
                "元",
                "気",
                "で",
                "す",
                "か？"
            ]
        );

        // Space-delimited English stays unchanged.
        let en = split_words_from_tokens(&[(b" Hello", 0.9), (b" world", 0.8), (b".", 0.6)]);
        assert_eq!(
            en.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            vec!["Hello", "world."]
        );
        assert!((en[1].1 - 0.7).abs() < 1e-5);
    }

    #[test]
    fn single_segment_bounds_preserves_initial_timestamp_token() {
        let ts_begin = 50_364u32;
        // <|1.20|> (60 * 0.02s) .. <|4.80|> (240 * 0.02s)
        let tokens = [ts_begin + 60, 100, 101, ts_begin + 240];
        let (s, e) = single_segment_bounds(&tokens, ts_begin, 10.0, 30.0);
        assert!((s - 11.20).abs() < 1e-6, "start={s}");
        assert!((e - 14.80).abs() < 1e-6, "end={e}");

        // Leading timestamp only (no closing timestamp): end falls back to offset + window_seconds.
        let open_end = [ts_begin + 150, 100, 101];
        let (s2, e2) = single_segment_bounds(&open_end, ts_begin, 30.0, 20.0);
        assert!((s2 - 33.0).abs() < 1e-6, "start={s2}");
        assert!((e2 - 50.0).abs() < 1e-6, "end={e2}");
    }

    #[test]
    fn exhausted_fallback_windows_are_suppressed() {
        let window = |avg_logprob, no_speech_prob, compression_ratio| DecodedWindow {
            tokens: Vec::new(),
            probs: Vec::new(),
            avg_logprob,
            no_speech_prob,
            compression_ratio,
        };
        assert!(!window(-0.3, 0.05, 1.4).should_suppress());
        // Exhausted T=1.0 looping hallucination (high compression ratio, low no_speech_prob).
        assert!(window(-0.4, 0.1, 3.8).should_suppress());
        // Exhausted T=1.0 low-confidence hallucination.
        assert!(window(-1.8, 0.2, 1.5).should_suppress());
        // Silent window.
        assert!(window(-1.5, 0.85, 1.2).should_suppress());
    }

    #[test]
    fn voicing_sanitizes_non_finite_pcm_and_distinguishes_silent_vs_voiced_windows() {
        // Window 0 (30 s): silence + injected NaN / +/-Inf poison values.
        // Window 1 (2 s): clear voiced 440 Hz tone.
        let mut samples = vec![0.0_f32; mel::WINDOW_SAMPLES + 32_000];
        samples[10] = f32::NAN;
        samples[500] = f32::INFINITY;
        samples[900] = f32::NEG_INFINITY;
        for (i, s) in samples[mel::WINDOW_SAMPLES..].iter_mut().enumerate() {
            *s = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin();
        }
        let voicing = Voicing::from_samples(&samples);
        assert!(
            !voicing.has_voiced_in(0, mel::WINDOW_FRAMES),
            "silent window 0 with NaN/Inf must not be marked voiced"
        );
        assert!(
            voicing.has_voiced_in(mel::WINDOW_FRAMES, mel::WINDOW_FRAMES + 200),
            "voiced window 1 must be marked voiced"
        );
    }

    #[test]
    fn temperature_fallback_aborts_immediately_on_cooperative_cancellation() {
        let mut temps_tried = 0usize;
        let mut checks = 0usize;
        let mut should_continue = || {
            checks += 1;
            // Allow first temperature to run, cancel before second temperature begins.
            checks <= 1
        };
        let res = run_temperature_fallback(1, &mut should_continue, |_temp, _sampler, _| {
            temps_tried += 1;
            // Force needs_fallback() == true so fallback would normally continue to T=0.2..1.0.
            Ok(DecodedWindow {
                tokens: Vec::new(),
                probs: Vec::new(),
                avg_logprob: -2.0,
                no_speech_prob: 0.1,
                compression_ratio: 3.5,
            })
        });
        assert!(matches!(res, Err(VisionError::Cancelled)));
        assert_eq!(
            temps_tried, 1,
            "cancelled fallback must not execute remaining temperatures"
        );
    }

    #[test]
    fn timestamp_logprob_comparison_does_not_underflow_on_extreme_logit_spread() {
        let ninf = f32::NEG_INFINITY;
        let ts_begin = 4usize;

        // Text dominates by >120 logit units over timestamps: shifted log-sum-exp keeps text intact.
        let mut text_dominant = [20.0_f32, -100.0, ninf, ninf, -110.0, -110.0];
        suppress_text_if_timestamps_dominate(&mut text_dominant, ts_begin);
        assert_eq!(text_dominant[0], 20.0);
        assert_eq!(text_dominant[1], -100.0);

        // Timestamps dominate by >120 logit units over best text: old `(max_text - max).exp().ln()`
        // underflowed to -inf; shifted log-sum-exp cleanly suppresses text tokens.
        let mut ts_dominant = [-100.0_f32, ninf, ninf, ninf, 20.0, -110.0];
        suppress_text_if_timestamps_dominate(&mut ts_dominant, ts_begin);
        assert!(ts_dominant[..ts_begin].iter().all(|&l| l == ninf));
        assert_eq!(ts_dominant[4], 20.0);
    }
}
