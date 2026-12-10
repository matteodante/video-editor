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
    SpeechSegment, SpeechTranscript, SpeechWord, TranscribeOptions, TranscriptProvider,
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

/// Last-position logits, then the present decoder and (first step only) encoder key/values.
type StepOutput = (Vec<f32>, Vec<DynValue>, Vec<DynValue>);

struct DecodedWindow {
    tokens: Vec<u32>,
    probs: Vec<f32>,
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
        let logits = {
            let (shape, data) = out["logits"].try_extract_tensor::<f32>()?;
            let v = shape.last().copied().unwrap_or(0) as usize;
            if v != vocab || data.len() < v {
                return Err(VisionError::InvalidModel(format!(
                    "logits width {v}, expected {vocab}"
                )));
            }
            data[data.len() - v..].to_vec()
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
        Ok((logits, present_dec, present_enc))
    }

    fn detect_language(&mut self, encoder_states: &DynValue) -> Result<(String, u32), VisionError> {
        let (logits, _, _) = self.step(
            &[self.generation.decoder_start_token_id],
            encoder_states,
            None,
        )?;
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

    fn decode_window(
        &mut self,
        encoder_states: &DynValue,
        language: u32,
    ) -> Result<DecodedWindow, VisionError> {
        let transcribe = self
            .generation
            .task_to_id
            .get("transcribe")
            .copied()
            .ok_or_else(|| VisionError::InvalidModel("no transcribe task token".into()))?;
        let prompt = [self.generation.decoder_start_token_id, language, transcribe];
        let (mut logits, mut past_dec, past_enc) = self.step(&prompt, encoder_states, None)?;
        let mut tokens = Vec::new();
        let mut probs = Vec::new();
        while tokens.len() < MAX_WINDOW_TOKENS {
            self.apply_rules(&mut logits, &tokens);
            let (next, prob) = argmax_with_prob(&logits);
            if next == self.generation.eos_token_id {
                break;
            }
            tokens.push(next);
            probs.push(prob);
            let (l, dec, _) = self.step(&[next], encoder_states, Some((&past_dec, &past_enc)))?;
            logits = l;
            past_dec = dec;
        }
        Ok(DecodedWindow { tokens, probs })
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
        let (mut logits, mut past_dec, past_enc) = self.step(&prompt, &states, None)?;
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
            let (l, dec, _) = self.step(&[next], &states, Some((&past_dec, &past_enc)))?;
            logits = l;
            past_dec = dec;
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
        // If timestamps together are likelier than any text token, emit a timestamp.
        let max = logits.iter().copied().fold(ninf, f32::max);
        if max.is_finite() {
            let sum_exp = |range: &[f32]| range.iter().map(|&l| (l - max).exp()).sum::<f32>();
            let total = sum_exp(logits);
            let ts_logprob = (sum_exp(&logits[ts_begin..]) / total).ln();
            let max_text = logits[..ts_begin].iter().copied().fold(ninf, f32::max);
            let max_text_logprob = (max_text - max).exp().ln() - total.ln();
            if ts_logprob > max_text_logprob {
                for l in logits.iter_mut().take(ts_begin) {
                    *l = ninf;
                }
            }
        }
    }

    /// Words of a run of text tokens: a token whose bytes start with a space opens a new word.
    fn words_of(&self, tokens: &[u32], probs: &[f32]) -> Vec<(String, f32)> {
        let mut words: Vec<(Vec<u8>, f32, usize)> = Vec::new();
        for (&t, &p) in tokens.iter().zip(probs) {
            let bytes = self.tokenizer.token_bytes(t);
            if bytes.is_empty() {
                continue;
            }
            let opens = bytes.first() == Some(&b' ') || words.is_empty();
            if opens {
                words.push((bytes.to_vec(), p, 1));
            } else if let Some(w) = words.last_mut() {
                w.0.extend_from_slice(bytes);
                w.1 += p;
                w.2 += 1;
            }
        }
        words
            .into_iter()
            .map(|(b, p, n)| (String::from_utf8_lossy(&b).trim().to_owned(), p / n as f32))
            .filter(|(w, _)| !w.is_empty())
            .collect()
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
        let text = words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        Some(SpeechSegment {
            text,
            start,
            end,
            words,
        })
    }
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
        let mut segments = Vec::new();
        let mut seek = 0usize;
        while seek < total_frames {
            if !progress(seek as f32 / total_frames as f32) {
                return Err(VisionError::Cancelled);
            }
            let window_frames = (total_frames - seek).min(WINDOW_FRAMES);
            let from = seek * HOP;
            let to = (from + window_frames * HOP).min(samples.len());
            let offset = seek as f64 / 100.0;
            let window_seconds = window_frames as f64 / 100.0;
            let states = self.encode(&samples[from..to])?;
            let lang_id = match &language {
                Some((_, id)) => *id,
                None => {
                    let detected = self.detect_language(&states)?;
                    let id = detected.1;
                    language = Some(detected);
                    id
                }
            };
            let DecodedWindow { tokens, probs } = self.decode_window(&states, lang_id)?;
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
                let duration = tokens
                    .iter()
                    .rev()
                    .find(|&&t| t > ts_begin)
                    .map_or(window_seconds, |&t| ts(t).min(window_seconds));
                if let Some(s) = self.segment(&tokens, &probs, offset, offset + duration, &voicing)
                {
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
            language: language.map(|(code, _)| code).unwrap_or_default(),
            segments,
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
