//! Per-support paint for the painted meadow specimen. The table is an optional
//! tail of the core's shared read-only scene words, so the terrain and fine
//! passes see the same wind without another storage binding.
use super::{fine_sun, RenderCore};
use crate::wgpu_backend::Gpu;
use anyhow::{ensure, Result};

/// Colour is sRGB in the low three bytes; the high byte mixes it into the terrain.
#[derive(Clone, Copy)]
pub struct GroundPaint { pub site: [u32; 3], pub rgba: u32 }

impl RenderCore {
    pub fn set_meadow(&mut self, gpu: &Gpu, faces: &[GroundPaint], wind: f32) -> Result<()> {
        let (w, h, d) = self.world_size;
        let mut sorted = faces.to_vec();
        sorted.retain(|f| f.rgba >> 24 != 0);
        sorted.sort_unstable_by_key(|f| (f.site[2], f.site[0], f.site[1]));
        let mut words = Vec::new();
        if !sorted.is_empty() {
            let columns = w as usize * d as usize;
            words.resize(columns + 1, 0u32);
            for f in &sorted {
                let [x,y,z] = f.site;
                ensure!(x < w && y < h && z < d, "paint outside terrain");
                words[(z*w+x) as usize + 1] += 2;
            }
            let mut end = (columns + 1) as u32;
            for offset in &mut words {
                end += *offset;
                *offset = end;
            }
            for f in sorted { words.extend([f.site[1], f.rgba]); }
        }
        if self.fine_sun.set_meadow(gpu, &words, wind)? {
            let (cells, generation) = self.sky_cut.cells();
            let extra = &self.fine_sun.buffer;
            self.cam_group = Self::cam_group_of(gpu, &self.cam_layout, &self.cam_buffer,
                (&self.bricks.l1.view, &self.bricks.l2.view), &cells, extra);
            self.sky_cut_gen = generation;
            self.life.set_scene_words(gpu, &cells, generation, extra);
            if let Some(mesh) = &mut self.mesh { mesh.set_extra(gpu, extra); }
        }
        Ok(())
    }
}

pub(super) const WORDS_AT: u64 = fine_sun::HEIGHTS_AT + fine_sun::MAP as u64 * fine_sun::MAP as u64 * 2
    + super::fine::MAX_ENTRIES as u64 * 4;
