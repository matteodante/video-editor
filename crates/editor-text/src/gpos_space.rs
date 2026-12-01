//! Whether a face's GPOS touches its space glyph, as Blink asks before shaping text word by word
//! (`HarfBuzzFace::HasSpaceInLigaturesOrKerning`, kerning on: the glyphs every GPOS lookup collects through HarfBuzz's
//! `hb_ot_layout_lookup_collect_glyphs`, before, input and after together, hold the space). HarfBuzz's collection is
//! followed as it is, quirk included: a format-1 class definition adds, with each run of glyphs of a class, the glyph
//! after the run (its ranges are inclusive at an exclusive end), which is how Mulish's kerning reaches its space.
//! Contextual lookups do not recurse (HarfBuzz collects GPOS without its nested lookups). Formats past 64K glyphs are
//! not read: no face v2 loads has them.

use skrifa::raw::TableProvider;
use skrifa::raw::tables::gpos::{
    CursivePos, MarkBasePos, MarkLigPos, MarkMarkPos, PairPos, PositionSubtables, SinglePos,
};
use skrifa::raw::tables::layout::{
    ChainedSequenceContext, ClassDef, CoverageTable, SequenceContext,
};
use std::collections::HashSet;

/// Whether any GPOS lookup of `font` collects `space`.
pub(crate) fn space_in_gpos(font: &skrifa::FontRef, space: u32) -> bool {
    let Ok(gpos) = font.gpos() else {
        return false;
    };
    let Ok(lookups) = gpos.lookup_list() else {
        return false;
    };
    let mut glyphs = HashSet::new();
    for lookup in lookups.lookups().iter().flatten() {
        let Ok(subtables) = lookup.subtables() else {
            continue;
        };
        collect(&subtables, &mut glyphs);
        if glyphs.contains(&space) {
            return true;
        }
    }
    false
}

fn coverage(c: Result<CoverageTable, skrifa::raw::ReadError>, out: &mut HashSet<u32>) {
    if let Ok(c) = c {
        out.extend(c.iter().map(|g| g.to_u32()));
    }
}

/// `ClassDef::collect_coverage`: the glyphs of every class above 0, format 1 with the glyph after each run.
fn class_coverage(c: Result<ClassDef, skrifa::raw::ReadError>, out: &mut HashSet<u32>) {
    match c {
        Ok(ClassDef::Format1(f)) => {
            let first = f.start_glyph_id().to_u32();
            let values = f.class_value_array();
            let mut start = 0;
            for (i, v) in values.iter().enumerate() {
                if v.get() != 0 {
                    continue;
                }
                if start != i {
                    out.extend(first + start as u32..=first + i as u32);
                }
                start = i + 1;
            }
            if start != values.len() {
                out.extend(first + start as u32..=first + values.len() as u32);
            }
        }
        Ok(ClassDef::Format2(f)) => {
            for r in f.class_range_records() {
                if r.class() != 0 {
                    out.extend(r.start_glyph_id().to_u32()..=r.end_glyph_id().to_u32());
                }
            }
        }
        _ => {}
    }
}

/// `ClassDef::collect_class`: the glyphs a class definition lists with `class`.
fn class_glyphs(c: &Result<ClassDef, skrifa::raw::ReadError>, class: u16, out: &mut HashSet<u32>) {
    match c {
        Ok(ClassDef::Format1(f)) => {
            let first = f.start_glyph_id().to_u32();
            for (i, v) in f.class_value_array().iter().enumerate() {
                if v.get() == class {
                    out.insert(first + i as u32);
                }
            }
        }
        Ok(ClassDef::Format2(f)) => {
            for r in f.class_range_records() {
                if r.class() == class {
                    out.extend(r.start_glyph_id().to_u32()..=r.end_glyph_id().to_u32());
                }
            }
        }
        _ => {}
    }
}

fn sequence(c: &SequenceContext, out: &mut HashSet<u32>) {
    match c {
        SequenceContext::Format1(f) => {
            coverage(f.coverage(), out);
            for set in f.seq_rule_sets().iter().flatten().flatten() {
                for rule in set.seq_rules().iter().flatten() {
                    out.extend(rule.input_sequence().iter().map(|g| g.get().to_u32()));
                }
            }
        }
        SequenceContext::Format2(f) => {
            coverage(f.coverage(), out);
            let classes = f.class_def();
            for set in f.class_seq_rule_sets().iter().flatten().flatten() {
                for rule in set.class_seq_rules().iter().flatten() {
                    for c in rule.input_sequence() {
                        class_glyphs(&classes, c.get(), out);
                    }
                }
            }
        }
        SequenceContext::Format3(f) => {
            for c in f.coverages().iter() {
                coverage(c, out);
            }
        }
        _ => {}
    }
}

fn chained(c: &ChainedSequenceContext, out: &mut HashSet<u32>) {
    match c {
        ChainedSequenceContext::Format1(f) => {
            coverage(f.coverage(), out);
            for set in f.chained_seq_rule_sets().iter().flatten().flatten() {
                for rule in set.chained_seq_rules().iter().flatten() {
                    for s in [
                        rule.backtrack_sequence(),
                        rule.input_sequence(),
                        rule.lookahead_sequence(),
                    ] {
                        out.extend(s.iter().map(|g| g.get().to_u32()));
                    }
                }
            }
        }
        ChainedSequenceContext::Format2(f) => {
            coverage(f.coverage(), out);
            let (back, input, ahead) = (
                f.backtrack_class_def(),
                f.input_class_def(),
                f.lookahead_class_def(),
            );
            for set in f.chained_class_seq_rule_sets().iter().flatten().flatten() {
                for rule in set.chained_class_seq_rules().iter().flatten() {
                    for (classes, seq) in [
                        (&back, rule.backtrack_sequence()),
                        (&input, rule.input_sequence()),
                        (&ahead, rule.lookahead_sequence()),
                    ] {
                        for c in seq {
                            class_glyphs(classes, c.get(), out);
                        }
                    }
                }
            }
        }
        ChainedSequenceContext::Format3(f) => {
            for list in [
                f.backtrack_coverages(),
                f.input_coverages(),
                f.lookahead_coverages(),
            ] {
                for c in list.iter() {
                    coverage(c, out);
                }
            }
        }
        _ => {}
    }
}

fn collect(subtables: &PositionSubtables, out: &mut HashSet<u32>) {
    match subtables {
        PositionSubtables::Single(s) => {
            for t in s.iter().flatten() {
                match t {
                    SinglePos::Format1(f) => coverage(f.coverage(), out),
                    SinglePos::Format2(f) => coverage(f.coverage(), out),
                    _ => {}
                }
            }
        }
        PositionSubtables::Pair(s) => {
            for t in s.iter().flatten() {
                match t {
                    PairPos::Format1(f) => {
                        coverage(f.coverage(), out);
                        for set in f.pair_sets().iter().flatten() {
                            out.extend(
                                set.pair_value_records()
                                    .iter()
                                    .flatten()
                                    .map(|r| r.second_glyph().to_u32()),
                            );
                        }
                    }
                    PairPos::Format2(f) => {
                        coverage(f.coverage(), out);
                        class_coverage(f.class_def2(), out);
                    }
                    _ => {}
                }
            }
        }
        PositionSubtables::Cursive(s) => {
            for t in s.iter().flatten() {
                if let CursivePos::Format1(f) = t {
                    coverage(f.coverage(), out);
                }
            }
        }
        PositionSubtables::MarkToBase(s) => {
            for t in s.iter().flatten() {
                if let MarkBasePos::Format1(f) = t {
                    coverage(f.mark_coverage(), out);
                    coverage(f.base_coverage(), out);
                }
            }
        }
        PositionSubtables::MarkToLig(s) => {
            for t in s.iter().flatten() {
                if let MarkLigPos::Format1(f) = t {
                    coverage(f.mark_coverage(), out);
                    coverage(f.ligature_coverage(), out);
                }
            }
        }
        PositionSubtables::MarkToMark(s) => {
            for t in s.iter().flatten() {
                if let MarkMarkPos::Format1(f) = t {
                    coverage(f.mark1_coverage(), out);
                    coverage(f.mark2_coverage(), out);
                }
            }
        }
        PositionSubtables::Contextual(s) => {
            for t in s.iter().flatten() {
                sequence(&t, out);
            }
        }
        PositionSubtables::ChainContextual(s) => {
            for t in s.iter().flatten() {
                chained(&t, out);
            }
        }
        PositionSubtables::EmptyExtension => {}
    }
}
