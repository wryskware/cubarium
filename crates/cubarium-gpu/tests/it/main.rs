//! Integration tests share one executable; keep new suites as modules here.

mod fine_pose_contract;
mod golden;
mod live_style_contract;
mod live_warm_contract;
mod shader_inline;
mod window_present;

// The source-under-test modules use crate-root paths, as in the library.
#[cfg(not(feature = "rtx"))]
pub use shader_inline::*;

mod core_3070_independent;
mod rb_untangle_mesh_core;

mod rb3_mesh_cpu;

mod rtx3070_eval;
mod rtx3070_indep;
