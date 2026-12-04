# The input colour stage on the GPU (task 5.1, slices 5.1c and 5.2a; drawn by the stage pipeline, design 3.6)

One full-screen pass that turns a source frame's code values into display-referred Rec.709: the
decode of the clip's profile (`dlog-m`, `dlog`, or `none` for a pass-through), the gamut matrix in
linear light, the profile's shoulder, and the sRGB transfer function, in that order. The shader is
`transform()` of `../display.ts` in WGSL, and the constants are `../profiles.ts`' and `../gamut.ts`'.

| File                 | What                                                                                                    |
| -------------------- | ------------------------------------------------------------------------------------------------------- |
| `pass.ts`            | What both colour passes share: the full-screen triangle, `createPassPipeline`, `assertPassSize`        |
| `input-color-pass.ts`| `createInputColorPass(device, formats)`: the pipeline, the profiles' uniforms and `encode`              |
| `look-pass.ts`       | The `LookPass` (task 5.2b), same shape with a 3D texture                                                 |
| `input-color-pass.test.ts` | The uniforms' 16 floats, the shader's properties, the two target formats                           |
| `probe.mjs`, `probe-page.*` | The pass on the bench's ramp in Chromium (5.1c's measurement)                                     |

## Where the engine runs it

In v2 native playback and export, input color transforms run in the Rust `editor-gpu` staging pipeline via `InputColorSpace` + `ColorSpaceRegistry` (called from `editor-engine`), operating in `Rgba16Float` display-referred space after any downstream stabilization stage and before look LUTs and effects. These TypeScript modules remain only for reference/compatibility and UI metadata.

## Checking the Rust stage

```sh
cargo test -p editor-gpu                        # checks InputColorSpace & GPU color staging against CPU reference
```

For historical context from the 0.1.x WebGPU prototype, look-pass staging previously ran under `stages/input-colour.ts` in the legacy renderer.
