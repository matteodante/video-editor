//! Expressions: compile any UTF-8 input and, when it compiles, evaluate it against the stub project
//! the replay test uses (`crates/editor-core/tests/expression_fuzz_replay.rs`). Seeds live in
//! `fuzz/seeds/expression_parser/`; pass that directory after the corpus directory.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/editor-core/tests/expression_harness/mod.rs"]
mod expression_harness;

/// A sixteenth of the real budget, so inputs that loop until the budget runs out still execute
/// thousands of times a second. The replay test runs the full budget.
const BUDGET: u64 = 1 << 16;

fuzz_target!(|data: &[u8]| {
    if let Ok(source) = std::str::from_utf8(data) {
        let _ = expression_harness::exercise(source, BUDGET);
    }
});
