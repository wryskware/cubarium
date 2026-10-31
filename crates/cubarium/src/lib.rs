//! Cubarium host library: clock, deterministic fixture scenes, output sinks, the
//! preview's cube ray-caster, and the persistent M2 world loop (state directory,
//! checkpoint worker, presentation). The binary in `src/main.rs` is a thin wrapper
//! around [`run`]; everything else lives here so the integration tests can exercise it
//! without a subprocess.
//!
//! See `crates/cubarium/README.md` for the command contract this implements. The host
//! owns no geometry: every spatial operation goes through `cubarium-surface` and every
//! pixel through `cubarium-render`.

#![forbid(unsafe_code)]

pub mod art;
pub mod art_present;
pub mod care;
pub(crate) mod care_effects;
pub mod cli;
pub mod clock;
pub mod hunter_present;
pub mod lanternjaw;
pub mod meal_present;
pub(crate) mod memory;
pub mod net;
pub mod present;
pub mod raycast;
pub mod rng;
pub mod runner;
pub mod scene;
pub mod sink;
pub mod state;
pub mod voxel;

mod run;

pub use run::run;
pub use runner::{RunOutcome, run_world, run_world_until};

/// This crate's directory: the running checkout's when cargo set `CARGO_MANIFEST_DIR` at
/// run time (`cargo test`, `cargo nextest`, `cargo run`), else the one it was built in. A
/// test binary cargo did not rebuild keeps the baked path of an older checkout, which may
/// be gone.
pub fn manifest_dir() -> std::path::PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

mod render_meter;
