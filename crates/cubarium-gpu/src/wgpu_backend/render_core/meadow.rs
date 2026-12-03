//! Per-support paint for the painted meadow specimen. The table is an optional
//! tail of the core's shared read-only scene words, so the terrain and fine
//! passes see the same wind without another storage binding.
use super::{fine_sun, RenderCore};
use crate::wgpu_backend::Gpu;
use anyhow::{ensure, Result};

/// Colour is sRGB in the low three bytes; the high byte mixes it into the terrain.
#[derive(Clone, Copy)]
pub struct GroundPaint { pub site: [u32; 3], pub rgba: u32 }

/// Relief grows continuously from a terrain-only meadow to full-size blades.
pub fn relief(px_per_voxel: f32) -> f32 {
    let t = ((px_per_voxel - 10.0) / 8.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A prefix table over columns followed by (support height, paint) pairs.
fn pack(faces: &[GroundPaint], (w, h, d): (u32, u32, u32)) -> Result<Vec<u32>> {
    let mut sorted: Vec<_> = faces.iter().filter(|f| f.rgba >> 24 != 0).collect();
    if sorted.is_empty() { return Ok(Vec::new()); }
    sorted.sort_unstable_by_key(|f| (f.site[2], f.site[0], f.site[1]));
    let columns = w as usize * d as usize;
    let mut words = vec![0; columns + 1];
    for f in &sorted {
        let [x, y, z] = f.site;
        ensure!(x < w && y < h && z < d, "paint outside terrain");
        words[(z*w+x) as usize + 1] += 2;
    }
    let mut end = (columns + 1) as u32;
    for offset in &mut words {
        end += *offset;
        *offset = end;
    }
    for f in sorted { words.extend([f.site[1], f.rgba]); }
    Ok(words)
}

impl RenderCore {
    pub fn set_meadow(&mut self, gpu: &Gpu, faces: &[GroundPaint], wind: f32) -> Result<()> {
        let words = pack(faces, self.world_size)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mid_camera_sees_only_paint_and_relief_opens_smoothly_toward_close() {
        assert_eq!(relief(7.0), 0.0);
        assert_eq!(relief(22.0), 1.0);
        let mut prev = 0.0;
        for tenth in 71..220 {
            let next = relief(tenth as f32 / 10.0);
            assert!(next >= prev && next - prev < 0.1);
            prev = next;
        }
    }

    #[test]
    fn paint_at_two_heights_shares_a_column_and_skips_bare_supports() {
        let at = |x, y, rgba| GroundPaint { site: [x, y, 0], rgba };
        let green = 0xff008040;
        let straw = 0x80705040;
        let words = pack(&[at(2, 5, straw), at(1, 2, 0), at(2, 3, green)], (3, 6, 1)).unwrap();
        assert_eq!(words, [4, 4, 4, 8, 3, green, 5, straw]);
        assert!(pack(&[at(1, 2, 0)], (3, 6, 1)).unwrap().is_empty());
    }
}
