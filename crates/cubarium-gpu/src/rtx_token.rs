//! RTX-TRIAL's one approved `unsafe` (Wrysk, 2026-10-20: "i approve"; WORKING_POLICY.md's
//! no-unsafe rule): the token that lets a device ask for wgpu's experimental features, here
//! `EXPERIMENTAL_RAY_QUERY`, used only by [`crate::Gpu::open_ray_query_trial`]. Built only
//! with the `rtx-trial` feature (off by default). Nothing else in this module, or for the
//! trial anywhere, is `unsafe`.
#![deny(unsafe_code)]

/// The experimental-features token for the trial's own headless device.
#[allow(unsafe_code)]
pub(crate) fn experimental_features() -> wgpu::ExperimentalFeatures {
    // SAFETY: wgpu's contract for `ExperimentalFeatures::enabled` is an acknowledgement, not
    // a precondition on the caller: its experimental APIs may hold UB bugs that otherwise
    // safe code can hit, and we agree to report them. Wrysk approved exactly this call for
    // the headless RTX trial on 2026-10-20; the token reaches one device
    // (`Gpu::open_ray_query_trial`), which asks for `EXPERIMENTAL_RAY_QUERY` alone.
    unsafe { wgpu::ExperimentalFeatures::enabled() }
}
