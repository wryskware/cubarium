//! Fine latticevine uses the mesh primary's visibility and depth targets. Each brick-level
//! holds packed quads once, regardless of how many visible laps or fade layers reference it.
use super::RenderCore;
use crate::Gpu;
use std::sync::Arc;

pub type Faces = Arc<Vec<[u32; 2]>>;
pub type Ranges = Arc<Vec<std::ops::Range<u32>>>;
pub struct CopyDraw {
    /// Surviving source faces while holding a stale, single-layer brick.
    pub ranges: Option<Ranges>,
    pub origin: [i32; 3],
    pub lap: (i32, i32),
    /// None denotes the plain mark. B takes a fraction of samples as its fade advances.
    pub layers: [Option<Faces>; 2],
    pub weight_b: f32,
}

/// VINE-PICK: one vine copy changed since the last set: set anew (or kept, when it comes
/// again the same), or taken away from its origin.
pub enum CopyChange {
    Set(CopyDraw),
    Gone([i32; 3]),
}

impl RenderCore {
    /// Count dominant vine picks after plants, figures and water. The probe changes only
    /// an unused vine texel coordinate and restores normal drawing even on readback failure.
    pub fn visible_vine_pixels(
        &mut self, gpu: &Gpu, renderer: &crate::VoxelRenderer,
        view: &super::CoreView, look: super::CoreLook, size: (u32, u32),
    ) -> anyhow::Result<usize> {
        let before = self.read_surface(gpu)?;
        self.mesh.as_mut().ok_or_else(|| anyhow::anyhow!("vine probe requires a mesh"))?.probe_vine_surface = true;
        let result = (|| {
            self.reset_history();
            for _ in 0..look.temporal.map_or(1, |settings| 2 * settings.phases()) {
                self.render(gpu, renderer, view, look, size)?;
            }
            let after = self.read_surface(gpu)?;
            anyhow::ensure!(after.len() == before.len(), "vine probe size changed");
            let mut visible = 0;
            for (a, b) in before.iter().zip(after) {
                if a[1] != b[1] {
                    anyhow::ensure!(a[0] == b[0] && a[2] == b[2] && a[1] ^ b[1] == 1 << 10,
                        "the frozen vine probe changed another surface");
                    visible += 1;
                }
            }
            Ok(visible)
        })();
        self.mesh.as_mut().unwrap().probe_vine_surface = false;
        result
    }

    /// Apply the mesh primary's full-haze cutoff before selecting visible vine copies.
    pub fn vine_view(&self, view: &super::CoreView, look: super::CoreLook) -> super::CoreView {
        super::CoreView {
            haze_full: super::haze_cull_depth(
                look,
                self.cull_haze_laps && self.sky_look.on,
                self.haze_full(&look),
            ),
            bend: self.bend(look.horizon, view.bend.at),
            ..*view
        }
    }

    pub fn submitted_vine_cells(&self) -> [[u64; 16]; 3] {
        self.mesh.as_ref().map_or([[0; 16]; 3], |m| m.submitted_vine_cells())
    }

    pub fn begin_vine_uploads(&mut self, cap: u32) {
        if let Some(m) = &mut self.mesh { m.begin_vine_uploads(cap as usize); }
    }
    pub fn upload_vine(&mut self, gpu: &Gpu, faces: &Faces, budget: usize) -> (bool, usize) {
        self.mesh.as_mut().map_or((false, 0), |mesh| mesh.upload_vine(gpu, faces, budget))
    }

    /// This frame's vine copies; the table bytes written. VINE-VRAM: `Err` when a larger copy
    /// table could not be made (the vines are then forgotten by the caller).
    pub fn set_vine_draws(&mut self, gpu: &Gpu, copies: Vec<CopyDraw>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        self.mesh.as_mut().map_or(Ok(0), |mesh| mesh.set_vines(gpu, copies))
    }

    /// VINE-PICK: only the vine copies that changed, and the packed meshes no longer wanted;
    /// the table bytes written. `Err` as [`Self::set_vine_draws`].
    pub fn change_vine_draws(&mut self, gpu: &Gpu, changes: Vec<CopyChange>, released: Vec<Faces>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        self.mesh.as_mut().map_or(Ok(0), |mesh| mesh.change_vines(gpu, changes, released))
    }

    /// PRESENTER-LEAN: the vine draw lists the core built afresh, and those it kept because
    /// the same copies came again (counters since the core's meshes were made).
    pub fn vine_builds(&self) -> (u64, u64) {
        self.mesh.as_ref().map_or((0, 0), |m| m.vine_builds())
    }

    /// PIC-VINES: the draw calls the vine pass records now, and the vine buffers (packed
    /// meshes, tables) made since the core's meshes were made.
    pub fn vine_meter(&self) -> (u64, u64, crate::wgpu_backend::mesh_core::VineSetCounts) {
        self.mesh.as_ref().map_or_else(Default::default, |m| m.vine_meter())
    }

    /// VINE-VRAM: the set of vine allocations the core holds (`None`: no meshes yet). It
    /// changes whenever they are gone: a new core, new meshes, or [`Self::forget_vines`].
    pub fn vine_epoch(&self) -> Option<u64> {
        self.mesh.as_ref().map(|m| m.vine_epoch())
    }

    /// VINE-VRAM: forget every staged and resident vine mesh and this frame's vine draws (a
    /// fault in their allocations or uploads): plain marks draw until they are uploaded again.
    pub fn forget_vines(&mut self) {
        if let Some(m) = &mut self.mesh { m.forget_vines(); }
    }
}
