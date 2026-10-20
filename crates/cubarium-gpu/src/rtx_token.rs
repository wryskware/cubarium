//! The one approved `unsafe` (Wrysk, 2026-10-20: "i approve" for RTX-TRIAL's headless device,
//! then "yes enable in app" for the app's own; WORKING_POLICY.md's no-unsafe rule): the token
//! that lets a device ask for wgpu's experimental features, here `EXPERIMENTAL_RAY_QUERY`
//! alone. Used by [`crate::Gpu::open_ray_query_trial`] and, where the adapter has ray queries
//! and the app allows them ([`crate::wgpu_backend::allow_ray_queries`]), by the app's device.
//! Built only with the `rtx` feature (off by default). Nothing else in this module, or for
//! ray queries anywhere, is `unsafe`.
#![deny(unsafe_code)]

/// The experimental-features token for a device that asks for `EXPERIMENTAL_RAY_QUERY`.
#[allow(unsafe_code)]
pub(crate) fn experimental_features() -> wgpu::ExperimentalFeatures {
    // SAFETY: wgpu's contract for `ExperimentalFeatures::enabled` is an acknowledgement, not
    // a precondition on the caller: its experimental APIs may hold UB bugs that otherwise
    // safe code can hit, and we agree to report them. Wrysk approved exactly this call for
    // the headless RTX trial and for the app's device (2026-10-20); a device given the token
    // asks for `EXPERIMENTAL_RAY_QUERY` alone.
    unsafe { wgpu::ExperimentalFeatures::enabled() }
}
