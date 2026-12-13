# sp-fidelity 0.3.4, patched (first for the fsr-spike branch, now on main)

Source: crates.io `sp-fidelity` 0.3.4 (MIT, LICENSE.txt kept), copied from the cargo registry on
2026-12-01 for the trial branch `fsr-spike` (its folder was `vendor-spike/`). Moved here unchanged on
2026-12-13 (FSR-PORT): the workspace Cargo.toml uses it through `[patch.crates-io]`, and
`cubarium-gpu` builds the FSR upscaler into the normal build (`render_core/fsr.rs`), chosen at run
time by `[light] smooth_resolve = "fsr"` (off by default). The patch markers in the shaders keep
their trial name.

Left out of the copy: `vendor/sdk-1.1.4/sdk/` and `vendor/sdk-1.1.4/docs/` (AMD's HLSL SDK tree and
docs, reference material the crate does not read at build time). `vendor/sdk-1.1.4/LICENSE.txt` and
`source-revision.txt` are kept. `.cargo-ok` dropped.

## Changed lines

All changes are in `shaders/wgsl/fsr3upscaler/ffx_fsr3upscaler_upsample.wgsl`, in
`ComputeUpsampledColorAndWeight`, and are marked `// SPIKE-PATCH n`.

1. Line 181 of the original (now 181-183):
   `RectificationBoxAddSample_b_RectificationBox_f32x3_f32(bInitialSample, &((*data).clippingBox), fSamples[iSampleIndex], fBoxSampleWeight);`
   became
   ```wgsl
   var spikeClippingBox: RectificationBox = (*data).clippingBox;
   RectificationBoxAddSample_b_RectificationBox_f32x3_f32(bInitialSample, &spikeClippingBox, fSamples[iSampleIndex], fBoxSampleWeight);
   (*data).clippingBox = spikeClippingBox;
   ```
2. Line 188 of the original (now 190-192):
   `RectificationBoxComputeVarianceBoxData_RectificationBox(&((*data).clippingBox));`
   became
   ```wgsl
   var spikeClippingBox: RectificationBox = (*data).clippingBox;
   RectificationBoxComputeVarianceBoxData_RectificationBox(&spikeClippingBox);
   (*data).clippingBox = spikeClippingBox;
   ```

## Why

Both calls pass a pointer to a struct member (`&((*data).clippingBox)`). WGSL allows only a whole
variable as a `ptr<function, T>` argument unless the `unrestricted_pointer_parameters` language
extension is enabled. Naga 30.0.1 accepts the call without the extension, and its SPIR-V writer then
panics (`Expression [265] is not cached!`, naga-30.0.1/src/back/spv/block.rs:3847), because it
defers pointer `AccessIndex` expressions (block.rs:900-908) and `Statement::Call` reads every
argument from the expression cache. The Metal backend passes the member by reference, which is why
the port worked on Metal.

## Why the result is unchanged

Copy in, call, copy out. The callee receives only the box pointer; the other arguments are values.
`data` points into the caller's function-address-space variable, which nothing else can reach during
the call, so the callee's writes through the pointer and the copy-back leave `(*data).clippingBox`
exactly as the original call did, with the same floating-point operations in the same order.
