//! **The whole food web as stocks and flows** (`design/webmodel/README.md`): a fast
//! mean-field model of the voxel ecology. It reads rule-level numbers from the same
//! config the sim reads, and fits only behaviour-emergent rates from sim telemetry.
//!
//! Two halves meet at [`exchange`]: the producers and the detritus offer a [`Supply`];
//! the animals return a [`Take`] and what they give back ([`Returns`]). Each half can run
//! on its own against the other half's recorded sim values (open loop), then together.

pub mod blueprint;
pub mod exchange;
pub mod fauna;
pub mod flora;
pub mod lint;
/// The food pyramid's arithmetic now lives beside the arrival rule that uses it.
pub use cubarium_voxel_sim::pyramid;
pub mod pyramid_tool;
pub mod solve;
pub mod web;

pub use exchange::{Returns, Supply, Take};

/// This crate's directory: the running checkout's when cargo set `CARGO_MANIFEST_DIR` at
/// run time (`cargo test`, `cargo nextest`, `cargo run`), else the one it was built in. A
/// test binary cargo did not rebuild keeps the baked path of an older checkout, which may
/// be gone.
pub fn manifest_dir() -> std::path::PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}
