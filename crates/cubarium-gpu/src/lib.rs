//! Portable safe GPU rendering of the ring and voxel worlds.
//! Maintained WGSL runs through wgpu on Vulkan, Metal and Direct3D.
#![deny(unsafe_code)]

#[forbid(unsafe_code)]
pub mod adapter;
#[forbid(unsafe_code)]
pub mod atlas;
#[forbid(unsafe_code)]
pub mod bloom;
#[forbid(unsafe_code)]
pub mod cord;
#[cfg(test)]
#[forbid(unsafe_code)]
mod cord_tests;
#[forbid(unsafe_code)]
pub mod figures;
/// FRAME-HANDOFF: the slots frames are handed to the app in (safe bookkeeping).
#[forbid(unsafe_code)]
pub mod handoff;
/// FRAME-HANDOFF's pool and its Vulkan side: the handoff's one `unsafe` module
/// (`handoff_vk`, approved by Wrysk 2026-10-24), behind the `frame-handoff` feature.
#[cfg(feature = "frame-handoff")]
#[forbid(unsafe_code)]
pub mod handoff_pool;
#[cfg(feature = "frame-handoff")]
pub mod handoff_vk;
#[forbid(unsafe_code)]
pub mod fine;
// FINE-RIG trial, Arm SKIN: rigged models' voxels bent by their skin (`fine_skin`), read from
// the engine's rig form (`frig`).
pub mod fine_skin;
// FINE-RIG Arm LIVE: the posed mesh voxelised afresh every frame, its CPU reference (the GPU
// side is `wgpu_backend::render_core::fine_live`).
pub mod fine_live;
pub mod frig;
// FINE-SKIN-APP: rigged fine animals' poses from the sim (rest, walk, graze), for any drawing.
pub mod fine_pose;
// BELLWING-LOOK: a fine model's colour rows, one per amount of two pigments.
pub mod fine_tint;
pub mod memory;
#[cfg(test)]
#[forbid(unsafe_code)]
mod figures_order_tests;
#[cfg(test)]
#[forbid(unsafe_code)]
mod ray_query_gate_tests;
#[forbid(unsafe_code)]
pub mod palette;
#[forbid(unsafe_code)]
pub mod particles;
pub mod pipeline_cache;
#[forbid(unsafe_code)]
pub mod plants;
#[forbid(unsafe_code)]
pub mod present;
#[forbid(unsafe_code)]
pub mod render;
#[cfg(feature = "rtx")]
mod rtx_token;
#[forbid(unsafe_code)]
pub mod scene;
#[forbid(unsafe_code)]
pub mod sunvis;
#[forbid(unsafe_code)]
pub mod synthetic;
#[forbid(unsafe_code)]
pub mod target;
#[forbid(unsafe_code)]
pub mod voxel;
#[forbid(unsafe_code)]
pub mod weather;
#[forbid(unsafe_code)]
pub mod wgpu_backend;

pub use adapter::{MAX_POSES, PoseRef, ScratchFrame, Stamp, StampMask, StampTone};
pub use atlas::{Atlas, Clip, FrameRect, PlantClip};
pub use present::{FrameSource, PresentPass, TargetSlot};
pub use render::{FrameTiming, PresentTransform, Renderer, TargetImage};
pub use scene::{
    Fields, LAYER_COUNT, LAYERS, Layer, MASK_AXIAL, MASK_RADIAL, NO_MASK_FLOOR, NO_MASK_REVEAL,
    RingLayout, Scene, SpriteInstance,
};
pub use voxel::{VoxelParams, VoxelRenderer, VoxelStyle, VoxelTexel};
pub use wgpu_backend::Gpu;

/// This crate's directory: the running checkout's when cargo set `CARGO_MANIFEST_DIR` at
/// run time (`cargo test`, `cargo nextest`, `cargo run`), else the one it was built in. A
/// test binary cargo did not rebuild keeps the baked path of an older checkout, which may
/// be gone.
pub fn manifest_dir() -> std::path::PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}
