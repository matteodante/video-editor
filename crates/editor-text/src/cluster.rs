//! Grapheme clusters: whether a face covers one (as the shaper draws it, composed or decomposed), which characters
//! a face may lack without drawing `.notdef`, and which clusters are emoji.

use harfrust::Script;
use harfrust::unicode::{Decomposed, combining_class, compose, decompose, script};

/// `Default_Ignorable_Code_Point` (Unicode 16): characters a face may lack, which shaping hides.
pub fn is_default_ignorable(c: u32) -> bool {
    matches!(
        c,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFF8
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
    )
}

fn is_variation_selector(c: u32) -> bool {
    matches!(c, 0x180B..=0x180F | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

/// Characters below U+1F000 whose default presentation is emoji (`Emoji_Presentation=Yes`, Unicode 16).
fn is_emoji_presentation_below_1f000(c: u32) -> bool {
    matches!(
        c,
        0x231A..=0x231B
            | 0x23E9..=0x23EC
            | 0x23F0
            | 0x23F3
            | 0x25FD..=0x25FE
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267F
            | 0x2693
            | 0x26A1
            | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE
            | 0x26C4..=0x26C5
            | 0x26CE
            | 0x26D4
            | 0x26EA
            | 0x26F2..=0x26F3
            | 0x26F5
            | 0x26FA
            | 0x26FD
            | 0x2705
            | 0x270A..=0x270B
            | 0x2728
            | 0x274C
            | 0x274E
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27B0
            | 0x27BF
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
    )
}

/// A cluster drawn as an emoji: one with the emoji presentation selector (U+FE0F), a zero width joiner, a character
/// at or above U+1F000, or a character whose default presentation is emoji. A text-style character such as "©" or a
/// digit is not, even though emoji faces map it.
pub fn is_emoji_cluster(cluster: &str) -> bool {
    cluster.chars().map(u32::from).any(|c| {
        c == 0xFE0F
            || c == 0x200D
            || (0x1F000..0xE0000).contains(&c)
            || is_emoji_presentation_below_1f000(c)
    })
}

/// The script of a cluster: its first character's that is neither Common nor Inherited, else Common.
pub fn cluster_script(cluster: &str) -> Script {
    cluster
        .chars()
        .map(|c| script(u32::from(c)))
        .find(|s| *s != Script::COMMON && *s != Script::INHERITED && *s != Script::UNKNOWN)
        .unwrap_or(Script::COMMON)
}

fn decompose_into(c: u32, out: &mut Vec<u32>) {
    match decompose(c) {
        Some(Decomposed::Singleton(a)) => decompose_into(a, out),
        Some(Decomposed::Pair(a, b)) => {
            decompose_into(a, out);
            decompose_into(b, out);
        }
        None => out.push(c),
    }
}

fn decomposed(cps: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(cps.len() + 2);
    for &c in cps {
        decompose_into(c, &mut out);
    }
    out
}

/// Canonical composition of a decomposed sequence (marks assumed in canonical order).
fn composed(cps: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(cps.len());
    let mut starter: Option<usize> = None;
    let mut last_class = 0u8;
    for &c in cps {
        let class = combining_class(c);
        if let Some(at) = starter {
            let adjacent = out.len() == at + 1;
            let blocked = !adjacent && (last_class == 0 || last_class >= class);
            if !blocked && let Some(pair) = compose(out[at], c) {
                out[at] = pair;
                continue;
            }
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last_class = class;
        out.push(c);
    }
    out
}

/// Whether a face maps every character of `cps` that it must draw: `map` says whether a character maps to a glyph,
/// `map_variant` whether a variation sequence does (a format 14 `cmap` entry). Control characters (a tab) need no
/// glyph: no face is expected to have one, and switching faces for one would split the text around it.
fn maps_all(
    cps: &[u32],
    map: &dyn Fn(u32) -> bool,
    map_variant: &dyn Fn(u32, u32) -> bool,
) -> bool {
    cps.iter().enumerate().all(|(i, &c)| {
        if is_default_ignorable(c) || c < 0x20 || (0x7F..0xA0).contains(&c) {
            return true;
        }
        match cps
            .get(i + 1)
            .copied()
            .filter(|&v| is_variation_selector(v))
        {
            Some(selector) => map(c) || map_variant(c, selector),
            None => map(c),
        }
    })
}

/// Whether a face covers the grapheme `cluster`: every character it must draw maps to a glyph, as written, composed
/// (the shaper composes "o" + U+0308 into "ö" where the face has it) or decomposed (and "ğ" into "g" + U+0306).
pub fn cluster_covered(
    cluster: &str,
    map: &dyn Fn(u32) -> bool,
    map_variant: &dyn Fn(u32, u32) -> bool,
) -> bool {
    let cps: Vec<u32> = cluster.chars().map(u32::from).collect();
    if maps_all(&cps, map, map_variant) {
        return true;
    }
    let apart = decomposed(&cps);
    let together = composed(&apart);
    (together != cps && maps_all(&together, map, map_variant))
        || (apart != cps && maps_all(&apart, map, map_variant))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_and_decomposition_round_trip_latin_marks() {
        assert_eq!(composed(&decomposed(&[0x00F6])), vec![0x00F6]);
        assert_eq!(decomposed(&[0x011F]), vec![0x67, 0x306]);
        assert_eq!(composed(&[0x73, 0x327]), vec![0x15F]);
        // a mark that does not compose stays apart
        assert_eq!(composed(&[0x78, 0x301]), vec![0x78, 0x301]);
    }

    #[test]
    fn coverage_accepts_composed_and_decomposed_forms_and_skips_ignorables() {
        let has = |set: &'static [u32]| move |c: u32| set.contains(&c);
        let none = |_: u32, _: u32| false;
        // "o" + U+0308 where only "ö" exists
        assert!(cluster_covered("o\u{308}", &has(&[0x6F, 0xF6]), &none));
        // "ğ" where only "g" and U+0306 exist
        assert!(cluster_covered("\u{11F}", &has(&[0x67, 0x306]), &none));
        // a mark nothing composes with and the face lacks
        assert!(!cluster_covered("e\u{301}", &has(&[0x65]), &none));
        // ZWJ and VS16 need no glyph of their own
        assert!(cluster_covered("\u{2764}\u{FE0F}", &has(&[0x2764]), &none));
        assert!(cluster_covered("\u{200D}", &has(&[]), &none));
        // a variation sequence the face maps through format 14 alone
        assert!(cluster_covered("\u{845B}\u{E0100}", &has(&[]), &|c, v| c
            == 0x845B
            && v == 0xE0100));
    }

    #[test]
    fn emoji_clusters_are_told_from_text_symbols() {
        assert!(is_emoji_cluster("\u{1F600}"));
        assert!(is_emoji_cluster("\u{2764}\u{FE0F}"));
        assert!(is_emoji_cluster("\u{2B50}"));
        assert!(is_emoji_cluster("#\u{FE0F}\u{20E3}"));
        assert!(!is_emoji_cluster("\u{2764}"));
        assert!(!is_emoji_cluster("\u{A9}"));
        assert!(!is_emoji_cluster("7"));
    }
}
