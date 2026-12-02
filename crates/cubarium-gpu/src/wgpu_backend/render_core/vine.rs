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

    pub fn set_vine_draws(&mut self, gpu: &Gpu, copies: Vec<CopyDraw>) {
        if let Some(mesh) = &mut self.mesh {
            mesh.set_vines(gpu, copies);
        }
    }
}
