//! Deterministic in-tree WebAssembly 1.0 module builder for reference plugins and sandbox
//! security tests.
//!
//! Emits minimal valid `.wasm` binaries directly in pure Rust so `cargo test` needs no external
//! `wasm32` compiler toolchain and produces byte-identical SHA-256 fingerprints across platforms.

/// Built-in reference WASM Tint & Gain image effect plugin ID.
pub const BUILTIN_WASM_TINT_GAIN_ID: &str = "org.editor.wasm.tint_gain";
/// Built-in reference WASM animated linear gradient generator plugin ID.
pub const BUILTIN_WASM_GRADIENT_ID: &str = "org.editor.wasm.gradient";
/// Minimal ABI-compliant no-op WASM effect used to isolate pure Wasmtime host-call overhead.
pub const BUILTIN_WASM_NOOP_BENCH_ID: &str = "org.editor.wasm.noop_bench";

const MANIFEST_OFFSET: u32 = 1024;

// WebAssembly binary format constants.
const WASM_MAGIC_VERSION: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
const SEC_TYPE: u8 = 1;
const SEC_IMPORT: u8 = 2;
const SEC_FUNCTION: u8 = 3;
const SEC_MEMORY: u8 = 5;
const SEC_EXPORT: u8 = 7;
const SEC_CODE: u8 = 10;
const SEC_DATA: u8 = 11;

const VAL_I32: u8 = 0x7f;
const VAL_F32: u8 = 0x7d;

const OP_UNREACHABLE: u8 = 0x00;
const OP_BLOCK: u8 = 0x02;
const OP_LOOP: u8 = 0x03;
const OP_IF: u8 = 0x04;
const OP_END: u8 = 0x0b;
const OP_BR: u8 = 0x0c;
const OP_BR_IF: u8 = 0x0d;
const OP_RETURN: u8 = 0x0f;
const OP_DROP: u8 = 0x1a;
const OP_LOCAL_GET: u8 = 0x20;
const OP_LOCAL_SET: u8 = 0x21;
const OP_LOCAL_TEE: u8 = 0x22;
const OP_F32_LOAD: u8 = 0x2a;
const OP_F32_STORE: u8 = 0x38;
const OP_MEMORY_GROW: u8 = 0x40;
const OP_I32_CONST: u8 = 0x41;
const OP_F32_CONST: u8 = 0x43;
const OP_I32_EQZ: u8 = 0x45;
const OP_I32_LT_S: u8 = 0x48;
const OP_I32_LT_U: u8 = 0x49;
const OP_I32_LE_S: u8 = 0x4c;
const OP_I32_GT_S: u8 = 0x4a;
const OP_I32_ADD: u8 = 0x6a;
const OP_I32_SUB: u8 = 0x6b;
const OP_I32_MUL: u8 = 0x6c;
const OP_I32_SHL: u8 = 0x74;
const OP_F32_FLOOR: u8 = 0x8e;
const OP_F32_ADD: u8 = 0x92;
const OP_F32_SUB: u8 = 0x93;
const OP_F32_MUL: u8 = 0x94;
const OP_F32_DIV: u8 = 0x95;
const OP_F32_CONVERT_I32_S: u8 = 0xb2;

fn push_u32_leb(out: &mut Vec<u8>, mut val: u32) {
    loop {
        let mut byte = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn push_i32_leb(out: &mut Vec<u8>, mut val: i32) {
    loop {
        let byte = (val & 0x7f) as u8;
        val >>= 7;
        let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
        if done {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    push_u32_leb(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn push_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
    out.push(id);
    push_u32_leb(out, payload.len() as u32);
    out.extend_from_slice(payload);
}

fn push_i32_const(code: &mut Vec<u8>, v: i32) {
    code.push(OP_I32_CONST);
    push_i32_leb(code, v);
}

fn push_f32_const(code: &mut Vec<u8>, v: f32) {
    code.push(OP_F32_CONST);
    code.extend_from_slice(&v.to_le_bytes());
}

fn push_local_get(code: &mut Vec<u8>, idx: u32) {
    code.push(OP_LOCAL_GET);
    push_u32_leb(code, idx);
}

fn push_local_set(code: &mut Vec<u8>, idx: u32) {
    code.push(OP_LOCAL_SET);
    push_u32_leb(code, idx);
}

fn push_local_tee(code: &mut Vec<u8>, idx: u32) {
    code.push(OP_LOCAL_TEE);
    push_u32_leb(code, idx);
}

fn push_f32_load(code: &mut Vec<u8>, offset: u32) {
    code.push(OP_F32_LOAD);
    push_u32_leb(code, 2); // align = 4 bytes (2^2)
    push_u32_leb(code, offset);
}

fn push_f32_store(code: &mut Vec<u8>, offset: u32) {
    code.push(OP_F32_STORE);
    push_u32_leb(code, 2); // align = 4 bytes (2^2)
    push_u32_leb(code, offset);
}

fn encode_func_body(locals: &[(u32, u8)], body: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(body.len() + 16);
    push_u32_leb(&mut inner, locals.len() as u32);
    for &(count, ty) in locals {
        push_u32_leb(&mut inner, count);
        inner.push(ty);
    }
    inner.extend_from_slice(body);
    inner.push(OP_END);
    let mut out = Vec::with_capacity(inner.len() + 5);
    push_u32_leb(&mut out, inner.len() as u32);
    out.extend_from_slice(&inner);
    out
}

/// Builds a complete ABI v1 `.wasm` module exporting:
/// - `memory` (`initial_pages` pages)
/// - `effect_manifest_ptr() -> i32`
/// - `effect_manifest_len() -> i32`
/// - `render_frame(i32, i32, f32, i32, i32, i32) -> i32`
fn build_abi_v1_module(
    manifest_json: &str,
    initial_pages: u32,
    render_locals: &[(u32, u8)],
    render_body: &[u8],
    extra_wasi_import: bool,
) -> Vec<u8> {
    let mut wasm = Vec::with_capacity(1024);
    wasm.extend_from_slice(&WASM_MAGIC_VERSION);

    // Section 1: Type section
    // type 0: () -> i32
    // type 1: (i32, i32, f32, i32, i32, i32) -> i32
    // type 2 (optional WASI import): (i32, i32, i32, i32) -> i32
    let mut types = Vec::new();
    push_u32_leb(&mut types, if extra_wasi_import { 3 } else { 2 });
    // type 0
    types.extend_from_slice(&[0x60, 0x00, 0x01, VAL_I32]);
    // type 1
    types.extend_from_slice(&[
        0x60, 0x06, VAL_I32, VAL_I32, VAL_F32, VAL_I32, VAL_I32, VAL_I32, 0x01, VAL_I32,
    ]);
    if extra_wasi_import {
        types.extend_from_slice(&[
            0x60, 0x04, VAL_I32, VAL_I32, VAL_I32, VAL_I32, 0x01, VAL_I32,
        ]);
    }
    push_section(&mut wasm, SEC_TYPE, &types);

    // Optional Section 2: Import section (for negative sandbox test)
    let fn_offset = if extra_wasi_import {
        let mut imp = Vec::new();
        push_u32_leb(&mut imp, 1);
        push_str(&mut imp, "wasi_snapshot_preview1");
        push_str(&mut imp, "fd_write");
        imp.push(0x00); // func import
        push_u32_leb(&mut imp, 2); // type 2
        push_section(&mut wasm, SEC_IMPORT, &imp);
        1u32
    } else {
        0u32
    };

    // Section 3: Function section (3 defined functions: manifest_ptr, manifest_len, render_frame)
    let mut funcs = Vec::new();
    push_u32_leb(&mut funcs, 3);
    push_u32_leb(&mut funcs, 0);
    push_u32_leb(&mut funcs, 0);
    push_u32_leb(&mut funcs, 1);
    push_section(&mut wasm, SEC_FUNCTION, &funcs);

    // Section 5: Memory section (1 linear memory, min = initial_pages, no static max so host limiter enforces cap)
    let mut mem = Vec::new();
    push_u32_leb(&mut mem, 1);
    mem.push(0x00); // min only
    push_u32_leb(&mut mem, initial_pages);
    push_section(&mut wasm, SEC_MEMORY, &mem);

    // Section 7: Export section
    let mut exports = Vec::new();
    push_u32_leb(&mut exports, 4);
    push_str(&mut exports, "memory");
    exports.push(0x02); // memory
    push_u32_leb(&mut exports, 0);
    push_str(&mut exports, "effect_manifest_ptr");
    exports.push(0x00); // func
    push_u32_leb(&mut exports, fn_offset);
    push_str(&mut exports, "effect_manifest_len");
    exports.push(0x00); // func
    push_u32_leb(&mut exports, fn_offset + 1);
    push_str(&mut exports, "render_frame");
    exports.push(0x00); // func
    push_u32_leb(&mut exports, fn_offset + 2);
    push_section(&mut wasm, SEC_EXPORT, &exports);

    // Section 10: Code section
    let mut ptr_body = Vec::new();
    push_i32_const(&mut ptr_body, MANIFEST_OFFSET as i32);
    let mut len_body = Vec::new();
    push_i32_const(&mut len_body, manifest_json.len() as i32);

    let mut code = Vec::new();
    push_u32_leb(&mut code, 3);
    code.extend_from_slice(&encode_func_body(&[], &ptr_body));
    code.extend_from_slice(&encode_func_body(&[], &len_body));
    code.extend_from_slice(&encode_func_body(render_locals, render_body));
    push_section(&mut wasm, SEC_CODE, &code);

    // Section 11: Data section (places manifest UTF-8 JSON at MANIFEST_OFFSET)
    let mut data = Vec::new();
    push_u32_leb(&mut data, 1);
    data.push(0x00); // active segment, memory 0
    push_i32_const(&mut data, MANIFEST_OFFSET as i32);
    data.push(OP_END);
    push_u32_leb(&mut data, manifest_json.len() as u32);
    data.extend_from_slice(manifest_json.as_bytes());
    push_section(&mut wasm, SEC_DATA, &data);

    wasm
}

/// Generates the built-in **WASM Tint & Gain** effect module (`org.editor.wasm.tint_gain`).
///
/// For each linear RGBA `f32` pixel, blends `rgb` with `rgb * gain * tint.rgb` by `mix`
/// while preserving alpha.
pub fn builtin_tint_gain_wasm() -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.tint_gain","name":"WASM Tint & Gain","#,
        r#""version":"1.0.0","author":"Video Editor","description":"Sandboxed linear RGBA float32 gain and tint effect","#,
        r#""kind":"effect","parameters":["#,
        r#"{"name":"gain","label":"Gain","paramType":"float","defaultValue":{"kind":"float","value":1.0},"min":0.0,"max":8.0,"step":0.05,"animatable":true},"#,
        r#"{"name":"tint","label":"Tint","paramType":"color","defaultValue":{"kind":"color","value":[1.0,1.0,1.0,1.0]},"animatable":true},"#,
        r#"{"name":"mix","label":"Mix","paramType":"float","defaultValue":{"kind":"float","value":1.0},"min":0.0,"max":1.0,"step":0.01,"animatable":true}"#,
        r#"]}"#
    );

    // Params:
    //   local 0: width (i32)
    //   local 1: height (i32)
    //   local 2: time_sec (f32)
    //   local 3: params_ptr (i32)
    //   local 4: params_len (i32)
    //   local 5: rgba_ptr (i32)
    // Extra locals:
    //   local 6: ptr (i32)
    //   local 7: end_ptr (i32)
    //   local 8: gain_r (f32) = gain * tint_r * mix
    //   local 9: gain_g (f32) = gain * tint_g * mix
    //   local 10: gain_b (f32) = gain * tint_b * mix
    //   local 11: inv_mix (f32) = 1.0 - mix
    //   local 12: gain (f32)
    //   local 13: mix (f32)
    //   local 14: ch (f32)
    let locals = [(2, VAL_I32), (7, VAL_F32)];
    let mut b = Vec::new();

    // Guard: if width <= 0 -> return 1
    push_local_get(&mut b, 0);
    push_i32_const(&mut b, 0);
    b.push(OP_I32_LE_S);
    b.push(OP_IF);
    b.push(0x40);
    push_i32_const(&mut b, 1);
    b.push(OP_RETURN);
    b.push(OP_END);

    // Guard: if height <= 0 -> return 1
    push_local_get(&mut b, 1);
    push_i32_const(&mut b, 0);
    b.push(OP_I32_LE_S);
    b.push(OP_IF);
    b.push(0x40);
    push_i32_const(&mut b, 1);
    b.push(OP_RETURN);
    b.push(OP_END);

    // Guard: if params_len < 24 -> return 2
    push_local_get(&mut b, 4);
    push_i32_const(&mut b, 24);
    b.push(OP_I32_LT_S);
    b.push(OP_IF);
    b.push(0x40);
    push_i32_const(&mut b, 2);
    b.push(OP_RETURN);
    b.push(OP_END);

    // gain = f32.load(params_ptr + 0)
    push_local_get(&mut b, 3);
    push_f32_load(&mut b, 0);
    push_local_set(&mut b, 12);

    // mix = f32.load(params_ptr + 20)
    push_local_get(&mut b, 3);
    push_f32_load(&mut b, 20);
    push_local_set(&mut b, 13);

    // inv_mix = 1.0 - mix
    push_f32_const(&mut b, 1.0);
    push_local_get(&mut b, 13);
    b.push(OP_F32_SUB);
    push_local_set(&mut b, 11);

    // gain_r = gain * tint_r * mix + inv_mix (effective linear RGB scale!)
    // Since out = ch * inv_mix + (ch * gain * tint) * mix = ch * (inv_mix + gain * tint * mix)
    for (chan_idx, dst_local) in [(0u32, 8u32), (1u32, 9u32), (2u32, 10u32)] {
        push_local_get(&mut b, 11); // inv_mix
        push_local_get(&mut b, 12); // gain
        push_local_get(&mut b, 3);
        push_f32_load(&mut b, 4 + chan_idx * 4); // tint_c
        b.push(OP_F32_MUL);
        push_local_get(&mut b, 13); // mix
        b.push(OP_F32_MUL);
        b.push(OP_F32_ADD);
        push_local_set(&mut b, dst_local);
    }

    // ptr = rgba_ptr
    push_local_get(&mut b, 5);
    push_local_set(&mut b, 6);

    // end_ptr = rgba_ptr + ((width * height) << 4)
    push_local_get(&mut b, 5);
    push_local_get(&mut b, 0);
    push_local_get(&mut b, 1);
    b.push(OP_I32_MUL);
    push_i32_const(&mut b, 4);
    b.push(OP_I32_SHL);
    b.push(OP_I32_ADD);
    push_local_set(&mut b, 7);

    // loop over pixels
    b.push(OP_BLOCK);
    b.push(0x40);
    b.push(OP_LOOP);
    b.push(0x40);

    // if !(ptr < end_ptr) break
    push_local_get(&mut b, 6);
    push_local_get(&mut b, 7);
    b.push(OP_I32_LT_U);
    b.push(OP_I32_EQZ);
    b.push(OP_BR_IF);
    push_u32_leb(&mut b, 1); // break out of block

    // R, G, B in-place multiply
    for (offset, scale_local) in [(0u32, 8u32), (4u32, 9u32), (8u32, 10u32)] {
        push_local_get(&mut b, 6);
        push_local_get(&mut b, 6);
        push_f32_load(&mut b, offset);
        push_local_get(&mut b, scale_local);
        b.push(OP_F32_MUL);
        push_local_tee(&mut b, 14);
        b.push(OP_DROP);
        push_local_get(&mut b, 14);
        push_f32_store(&mut b, offset);
    }

    // ptr += 16
    push_local_get(&mut b, 6);
    push_i32_const(&mut b, 16);
    b.push(OP_I32_ADD);
    push_local_set(&mut b, 6);

    b.push(OP_BR);
    push_u32_leb(&mut b, 0); // continue loop

    b.push(OP_END); // end loop
    b.push(OP_END); // end block

    push_i32_const(&mut b, 0);

    build_abi_v1_module(manifest, 2, &locals, &b, false)
}

/// Generates the built-in **WASM Animated Gradient Generator** module (`org.editor.wasm.gradient`).
///
/// Synthesizes a smooth animated horizontal linear gradient between `colorA` and `colorB`
/// modulated by `time_sec * speed`.
pub fn builtin_gradient_generator_wasm() -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.gradient","name":"WASM Linear Gradient","#,
        r#""version":"1.0.0","author":"Video Editor","description":"Sandboxed procedural RGBA float32 animated gradient generator","#,
        r#""kind":"generator","parameters":["#,
        r#"{"name":"speed","label":"Scroll Speed","paramType":"float","defaultValue":{"kind":"float","value":0.25},"min":-4.0,"max":4.0,"step":0.05,"animatable":true},"#,
        r#"{"name":"colorA","label":"Start Color","paramType":"color","defaultValue":{"kind":"color","value":[0.1,0.2,0.8,1.0]},"animatable":true},"#,
        r#"{"name":"colorB","label":"End Color","paramType":"color","defaultValue":{"kind":"color","value":[0.9,0.4,0.1,1.0]},"animatable":true}"#,
        r#"]}"#
    );

    // Params: 0=width, 1=height, 2=time_sec, 3=params_ptr, 4=params_len, 5=rgba_ptr
    // Extra i32 locals:
    //   6: ptr
    //   7: y
    //   8: x
    //   9: denom_i32 = max(width - 1, 1)
    // Extra f32 locals:
    //   10: inv_denom
    //   11: phase_shift = time_sec * speed
    //   12: t (wrapped [0, 1))
    //   13..16: r1, g1, b1, a1
    //   17..20: dr, dg, db, da
    let locals = [(4, VAL_I32), (11, VAL_F32)];
    let mut b = Vec::new();

    // Guard width/height/params_len
    push_local_get(&mut b, 0);
    push_i32_const(&mut b, 0);
    b.push(OP_I32_LE_S);
    b.push(OP_IF);
    b.push(0x40);
    push_i32_const(&mut b, 1);
    b.push(OP_RETURN);
    b.push(OP_END);

    push_local_get(&mut b, 1);
    push_i32_const(&mut b, 0);
    b.push(OP_I32_LE_S);
    b.push(OP_IF);
    b.push(0x40);
    push_i32_const(&mut b, 1);
    b.push(OP_RETURN);
    b.push(OP_END);

    push_local_get(&mut b, 4);
    push_i32_const(&mut b, 36);
    b.push(OP_I32_LT_S);
    b.push(OP_IF);
    b.push(0x40);
    push_i32_const(&mut b, 2);
    b.push(OP_RETURN);
    b.push(OP_END);

    // denom_i32 = width > 1 ? width - 1 : 1
    push_i32_const(&mut b, 1);
    push_local_set(&mut b, 9);
    push_local_get(&mut b, 0);
    push_i32_const(&mut b, 1);
    b.push(OP_I32_GT_S);
    b.push(OP_IF);
    b.push(0x40);
    push_local_get(&mut b, 0);
    push_i32_const(&mut b, 1);
    b.push(OP_I32_SUB);
    push_local_set(&mut b, 9);
    b.push(OP_END);

    // inv_denom = 1.0 / f32(denom_i32)
    push_f32_const(&mut b, 1.0);
    push_local_get(&mut b, 9);
    b.push(OP_F32_CONVERT_I32_S);
    b.push(OP_F32_DIV);
    push_local_set(&mut b, 10);

    // phase_shift = time_sec * speed
    push_local_get(&mut b, 2);
    push_local_get(&mut b, 3);
    push_f32_load(&mut b, 0);
    b.push(OP_F32_MUL);
    push_local_set(&mut b, 11);

    // Load colorA (13..16) and delta = colorB - colorA (17..20)
    for c in 0u32..4 {
        push_local_get(&mut b, 3);
        push_f32_load(&mut b, 4 + c * 4);
        push_local_set(&mut b, 13 + c);

        push_local_get(&mut b, 3);
        push_f32_load(&mut b, 20 + c * 4);
        push_local_get(&mut b, 13 + c);
        b.push(OP_F32_SUB);
        push_local_set(&mut b, 17 + c);
    }

    // ptr = rgba_ptr, y = 0
    push_local_get(&mut b, 5);
    push_local_set(&mut b, 6);
    push_i32_const(&mut b, 0);
    push_local_set(&mut b, 7);

    // Outer loop: y < height
    b.push(OP_BLOCK);
    b.push(0x40);
    b.push(OP_LOOP);
    b.push(0x40);

    push_local_get(&mut b, 7);
    push_local_get(&mut b, 1);
    b.push(OP_I32_LT_S);
    b.push(OP_I32_EQZ);
    b.push(OP_BR_IF);
    push_u32_leb(&mut b, 1);

    // x = 0
    push_i32_const(&mut b, 0);
    push_local_set(&mut b, 8);

    // Inner loop: x < width
    b.push(OP_BLOCK);
    b.push(0x40);
    b.push(OP_LOOP);
    b.push(0x40);

    push_local_get(&mut b, 8);
    push_local_get(&mut b, 0);
    b.push(OP_I32_LT_S);
    b.push(OP_I32_EQZ);
    b.push(OP_BR_IF);
    push_u32_leb(&mut b, 1);

    // raw = f32(x) * inv_denom + phase_shift; t = raw - floor(raw)
    push_local_get(&mut b, 8);
    b.push(OP_F32_CONVERT_I32_S);
    push_local_get(&mut b, 10);
    b.push(OP_F32_MUL);
    push_local_get(&mut b, 11);
    b.push(OP_F32_ADD);
    push_local_tee(&mut b, 12);
    push_local_get(&mut b, 12);
    b.push(OP_F32_FLOOR);
    b.push(OP_F32_SUB);
    push_local_set(&mut b, 12);

    // Store r, g, b, a
    for c in 0u32..4 {
        push_local_get(&mut b, 6);
        push_local_get(&mut b, 13 + c);
        push_local_get(&mut b, 17 + c);
        push_local_get(&mut b, 12);
        b.push(OP_F32_MUL);
        b.push(OP_F32_ADD);
        push_f32_store(&mut b, c * 4);
    }

    // ptr += 16; x += 1
    push_local_get(&mut b, 6);
    push_i32_const(&mut b, 16);
    b.push(OP_I32_ADD);
    push_local_set(&mut b, 6);

    push_local_get(&mut b, 8);
    push_i32_const(&mut b, 1);
    b.push(OP_I32_ADD);
    push_local_set(&mut b, 8);

    b.push(OP_BR);
    push_u32_leb(&mut b, 0);
    b.push(OP_END); // end inner loop
    b.push(OP_END); // end inner block

    // y += 1
    push_local_get(&mut b, 7);
    push_i32_const(&mut b, 1);
    b.push(OP_I32_ADD);
    push_local_set(&mut b, 7);

    b.push(OP_BR);
    push_u32_leb(&mut b, 0);
    b.push(OP_END); // end outer loop
    b.push(OP_END); // end outer block

    push_i32_const(&mut b, 0);

    build_abi_v1_module(manifest, 2, &locals, &b, false)
}

/// Generates a minimal ABI-compliant no-op WASM effect that validates arguments and reads one
/// parameter, isolating pure Wasmtime host-call + fuel-refill invocation overhead.
pub fn builtin_noop_bench_wasm() -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.noop_bench","name":"WASM ABI Probe","#,
        r#""version":"1.0.0","author":"Video Editor","description":"Minimal ABI v1 effect for host-call latency measurement","#,
        r#""kind":"effect","parameters":["#,
        r#"{"name":"gain","label":"Gain","paramType":"float","defaultValue":{"kind":"float","value":1.0},"min":0.0,"max":4.0,"step":0.1,"animatable":true}"#,
        r#"]}"#
    );
    let mut b = Vec::new();
    // Touch params_ptr and first pixel to prove live memory access without full-frame CPU loop.
    push_local_get(&mut b, 5);
    push_local_get(&mut b, 5);
    push_f32_load(&mut b, 0);
    push_local_get(&mut b, 3);
    push_f32_load(&mut b, 0);
    b.push(OP_F32_MUL);
    push_f32_store(&mut b, 0);
    push_i32_const(&mut b, 0);
    build_abi_v1_module(manifest, 2, &[], &b, false)
}

/// Generates an infinite-loop WASM module to prove Wasmtime fuel exhaustion traps cleanly.
pub fn malicious_infinite_loop_wasm() -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.malicious_loop","name":"Infinite Loop Test","#,
        r#""version":"1.0.0","author":"Test","description":"Non-terminating loop for fuel trap testing","#,
        r#""kind":"effect","parameters":[]}"#
    );
    let mut b = Vec::new();
    b.push(OP_LOOP);
    b.push(0x40);
    b.push(OP_BR);
    push_u32_leb(&mut b, 0);
    b.push(OP_END);
    push_i32_const(&mut b, 0);
    build_abi_v1_module(manifest, 2, &[], &b, false)
}

/// Generates a memory-bomb WASM module whose `render_frame` attempts `memory.grow(pages_to_grow)`
/// past the sandbox ceiling.
pub fn malicious_memory_bomb_grow_wasm(pages_to_grow: i32) -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.malicious_mem_grow","name":"Memory Grow Bomb Test","#,
        r#""version":"1.0.0","author":"Test","description":"Attempts unbounded memory.grow past sandbox cap","#,
        r#""kind":"effect","parameters":[]}"#
    );
    let mut b = Vec::new();
    push_i32_const(&mut b, pages_to_grow);
    b.push(OP_MEMORY_GROW);
    b.push(0x00); // memory 0
    // If memory.grow returns -1 (denied by StoreLimits), trap immediately.
    push_i32_const(&mut b, 0);
    b.push(OP_I32_LT_S);
    b.push(OP_IF);
    b.push(0x40);
    b.push(OP_UNREACHABLE);
    b.push(OP_END);
    push_i32_const(&mut b, 0);
    build_abi_v1_module(manifest, 2, &[], &b, false)
}

/// Generates a memory-bomb WASM module declaring `initial_pages` above the sandbox ceiling.
pub fn malicious_memory_bomb_initial_wasm(initial_pages: u32) -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.malicious_mem_init","name":"Initial Memory Bomb Test","#,
        r#""version":"1.0.0","author":"Test","description":"Declares initial linear memory above sandbox cap","#,
        r#""kind":"effect","parameters":[]}"#
    );
    let mut b = Vec::new();
    push_i32_const(&mut b, 0);
    build_abi_v1_module(manifest, initial_pages, &[], &b, false)
}

/// Generates a WASM module attempting to import `wasi_snapshot_preview1::fd_write`.
pub fn malicious_wasi_import_wasm() -> Vec<u8> {
    let manifest = concat!(
        r#"{"abiVersion":1,"id":"org.editor.wasm.malicious_wasi","name":"Forbidden WASI Import Test","#,
        r#""version":"1.0.0","author":"Test","description":"Attempts to import WASI filesystem capability","#,
        r#""kind":"effect","parameters":[]}"#
    );
    let mut b = Vec::new();
    push_i32_const(&mut b, 0);
    build_abi_v1_module(manifest, 2, &[], &b, true)
}
