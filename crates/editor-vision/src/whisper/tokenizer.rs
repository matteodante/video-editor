//! Decode-only view of Whisper's byte-level BPE vocabulary (`vocab.json`) plus its special-token layout.

use std::collections::HashMap;
use std::path::Path;

use crate::VisionError;

pub struct Tokenizer {
    /// Token id -> raw bytes, for ids below `eot`.
    bytes: Vec<Vec<u8>>,
}

impl Tokenizer {
    pub fn load(vocab_json: &Path) -> Result<Self, VisionError> {
        let raw = std::fs::read(vocab_json).map_err(|e| VisionError::io(vocab_json, e))?;
        let vocab: HashMap<String, u32> = serde_json::from_slice(&raw)
            .map_err(|e| VisionError::InvalidModel(format!("vocab.json: {e}")))?;
        let decoder = byte_decoder();
        let len = vocab.values().copied().max().map_or(0, |m| m as usize + 1);
        let mut bytes = vec![Vec::new(); len];
        for (token, id) in vocab {
            let mut out = Vec::with_capacity(token.len());
            for ch in token.chars() {
                match decoder.get(&ch) {
                    Some(b) => out.push(*b),
                    None => out.extend_from_slice(ch.to_string().as_bytes()),
                }
            }
            bytes[id as usize] = out;
        }
        Ok(Self { bytes })
    }

    /// Raw bytes of a text token (empty for special tokens).
    pub fn token_bytes(&self, id: u32) -> &[u8] {
        self.bytes.get(id as usize).map_or(&[], Vec::as_slice)
    }
}

/// GPT-2 `bytes_to_unicode`, inverted: the printable stand-in character for each byte.
fn byte_decoder() -> HashMap<char, u8> {
    let mut bs: Vec<u32> = (u32::from(b'!')..=u32::from(b'~'))
        .chain(0xA1..=0xAC)
        .chain(0xAE..=0xFF)
        .collect();
    let mut cs = bs.clone();
    let mut n = 0;
    for b in 0..256u32 {
        if !bs.contains(&b) {
            bs.push(b);
            cs.push(256 + n);
            n += 1;
        }
    }
    bs.iter()
        .zip(cs)
        .filter_map(|(&b, c)| char::from_u32(c).map(|ch| (ch, b as u8)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_decoder_maps_space_and_newline_stand_ins() {
        let d = byte_decoder();
        assert_eq!(d.len(), 256);
        assert_eq!(d.get(&'\u{120}'), Some(&b' '));
        assert_eq!(d.get(&'\u{10A}'), Some(&b'\n'));
        assert_eq!(d.get(&'a'), Some(&b'a'));
    }
}
