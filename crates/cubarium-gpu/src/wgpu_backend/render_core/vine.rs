//! Fine latticevine uses the mesh primary's visibility and depth targets. Each brick-level
//! holds packed quads once, regardless of how many visible laps or fade layers reference it.
use super::RenderCore;
use crate::Gpu;
use std::sync::Arc;

pub type Faces = Arc<Vec<[u32; 2]>>;
pub struct CopyDraw {
    pub origin: [i32; 3],
    pub lap: (i32, i32),
    /// None denotes the plain mark. B takes a fraction of samples as its fade advances.
    pub layers: [Option<Faces>; 2],
    pub weight_b: f32,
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
                self.haze_full(),
            ),
            ..*view
        }
    }

    pub fn upload_vine(&mut self, gpu: &Gpu, faces: &Faces, budget: usize) -> (bool, usize) {
        self.mesh.as_mut().map_or((false, 0), |mesh| mesh.upload_vine(gpu, faces, budget))
    }

    pub fn set_vine_draws(&mut self, gpu: &Gpu, copies: Vec<CopyDraw>) {
        if let Some(mesh) = &mut self.mesh {
            mesh.set_vines(gpu, copies);
        }
    }
}
