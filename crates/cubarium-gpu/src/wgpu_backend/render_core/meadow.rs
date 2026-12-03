//! Per-support paint for the painted meadow specimen. The table is an optional
//! tail of the core's shared read-only scene words, so the terrain and fine
//! passes see the same wind without another storage binding.
use super::{RenderCore, fine_sun};
use crate::wgpu_backend::Gpu;
use anyhow::{Result, ensure};

/// Colour is sRGB in the low three bytes; the high byte mixes it into the terrain.
#[derive(Clone, Copy)]
pub struct GroundPaint {
    pub site: [u32; 3],
    pub rgba: u32,
}

/// A prefix table over columns followed by height/colour pairs. Detailed
/// colour tiles follow all pairs and are addressed relative to this table.
fn pack<const N: usize>(
    faces: impl Iterator<Item = ([u32; 3], [u32; N])>,
    (w, h, d): (u32, u32, u32),
) -> Result<Vec<u32>> {
    let mut sorted: Vec<_> = faces
        .filter(|(_, paint)| paint.iter().any(|v| v >> 24 != 0))
        .collect();
    sorted.sort_unstable_by_key(|([x, y, z], _)| (*z, *x, *y));
    let mut words = Vec::new();
    if !sorted.is_empty() {
        let columns = w as usize * d as usize;
        words.resize(columns + 1, 0u32);
        for &([x, y, z], _) in &sorted {
            ensure!(x < w && y < h && z < d, "paint outside terrain");
            words[(z * w + x) as usize + 1] += 2;
        }
        let mut end = (columns + 1) as u32;
        for offset in &mut words {
            end += *offset;
            *offset = end;
        }
        // The ordinary meadow stores its colour inline. A quarter-painted
        // face points past the same column index into its sixteen samples.
        for (i, (site, paint)) in sorted.iter().enumerate() {
            if N == 1 {
                words.extend([site[1], paint[0]]);
            } else {
                words.extend([site[1] | 0x8000_0000, end + (i * N) as u32]);
            }
        }
        if N > 1 {
            for (_, paint) in sorted {
                words.extend(paint);
            }
        }
    }
    Ok(words)
}

impl RenderCore {
    pub fn set_meadow(&mut self, gpu: &Gpu, faces: &[GroundPaint], wind: f32) -> Result<()> {
        self.set_ground_words(gpu, faces.iter().map(|f| (f.site, [f.rgba])), wind)
    }

    /// Sixteen terrain paint samples per support, x fastest, at quarter-voxel centres.
    pub fn set_ground_quarters(
        &mut self,
        gpu: &Gpu,
        faces: impl Iterator<Item = ([u32; 3], [u32; 16])>,
    ) -> Result<()> {
        self.set_ground_words(gpu, faces, 0.)
    }

    fn set_ground_words<const N: usize>(
        &mut self,
        gpu: &Gpu,
        faces: impl Iterator<Item = ([u32; 3], [u32; N])>,
        wind: f32,
    ) -> Result<()> {
        let words = pack(faces, self.world_size)?;
        if self.fine_sun.set_meadow(gpu, &words, wind)? {
            let (cells, generation) = self.sky_cut.cells();
            let extra = &self.fine_sun.buffer;
            self.cam_group = Self::cam_group_of(
                gpu,
                &self.cam_layout,
                &self.cam_buffer,
                (&self.bricks.l1.view, &self.bricks.l2.view),
                &cells,
                extra,
            );
            self.sky_cut_gen = generation;
            self.life.set_scene_words(gpu, &cells, generation, extra);
            if let Some(mesh) = &mut self.mesh {
                mesh.set_extra(gpu, extra);
            }
        }
        Ok(())
    }
}

pub(super) const WORDS_AT: u64 = fine_sun::HEIGHTS_AT
    + fine_sun::MAP as u64 * fine_sun::MAP as u64 * 2
    + super::fine::MAX_ENTRIES as u64 * 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_shelves_share_a_column_and_address_their_own_quarters() {
        let purple = 0xff7b5cf0;
        let lilac = 0xffdabbfd;
        let high = std::array::from_fn::<_, 16, _>(|i| lilac + i as u32);
        let low = [purple; 16];
        let words = pack(
            [([1, 7, 0], high), ([0, 2, 0], [0; 16]), ([1, 3, 0], low)].into_iter(),
            (2, 8, 1),
        )
        .unwrap();
        assert_eq!(&words[..7], &[3, 3, 7, 0x80000003, 7, 0x80000007, 23]);
        assert_eq!(&words[7..23], &low);
        assert_eq!(&words[23..], &high);
        let flat = pack([([1, 3, 0], [purple])].into_iter(), (2, 8, 1)).unwrap();
        assert_eq!(flat, [3, 3, 5, 3, purple]);
    }
}
