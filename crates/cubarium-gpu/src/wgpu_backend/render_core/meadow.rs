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

/// Projected world-voxel widths: far to mid, then mid to near. Also uploaded
/// verbatim to the vertex shader; overlapping bricks use the same camera depth.
pub const BANDS: [f32; 4] = [3.0, 6.5, 12.0, 20.0];

pub fn weights(px: f32) -> [f32; 3] {
    let [a,b,c,d] = BANDS;
    let smooth = |lo: f32, hi: f32| {
        let t = ((px-lo) / (hi-lo)).clamp(0.0, 1.0);
        t*t*(3.0-2.0*t)
    };
    let mid = smooth(a,b);
    let near = smooth(c,d);
    [near, mid-near, 1.0-mid]
}

/// A brick may straddle a whole crossover. A level is omitted only when
/// every root in its bounding sphere has zero height at that level.
pub fn visible(cell: f32, min_px: f32, max_px: f32) -> bool {
    if cell < 0.25 { max_px > BANDS[2] }
    else if cell < 0.5 { max_px > BANDS[0] && min_px < BANDS[3] }
    else { min_px < BANDS[1] }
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
    pub fn set_meadow(&mut self, gpu: &Gpu, faces: &[GroundPaint], wind: f32, layered: bool) -> Result<()> {
        let words = pack(faces, self.world_size)?;
        if self.fine_sun.set_meadow(gpu, &words, wind, layered)? {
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
    fn gust_slides_rigid_tiers_continuously_within_the_tip_budget() {
        use crate::wgpu_backend::{life_feed::read_words, upload::buffer};
        use wgpu::BufferUsages as U;
        let Ok(gpu) = Gpu::open() else { return };
        let fine = include_str!("../../../shaders/rcore_fine.wgsl");
        let field = include_str!("../../../shaders/rcore.wgsl");
        let bend = &fine[fine.find("const MEADOW_TIP_TRAVEL").unwrap()..fine.find("@vertex\nfn rcFineVert").unwrap()];
        let gust = &field[field.find("fn rcMeadowGust(").unwrap()..field.find("fn rcMeadowWind(").unwrap()];
        let source = format!("{gust}\n{bend}\n{}", r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                let tier = f32(id.x);
                let t = f32(id.y) / 128.0;
                let wind = rcMeadowGust(vec2f(0), vec2f(1), t);
                let h = tier / 8.0;
                out[id.y*9u + id.x] = vec4f(fineMeadowBend(tier, h, 0.125, wind),
                    fineMeadowBend(tier, h + 0.125, 0.125, wind),
                    fineMeadowBend(tier, h, 0.25, wind), MEADOW_TIP_TRAVEL);
            }");
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meadow wind test"), source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipe = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("probe"),
            compilation_options: Default::default(), cache: None,
        });
        let size = 9 * 1025 * 16;
        let out = buffer(&gpu, "sampled wind", size, U::STORAGE | U::COPY_SRC);
        let bind = super::super::group(&gpu, "wind test", &pipe.get_bind_group_layout(0), &[(0, out.as_entire_binding())]);
        let mut enc = gpu.encoder("wind test");
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(9, 1025, 1);
        }
        gpu.queue.submit([enc.finish()]);
        let words = read_words(&gpu, &out, size).unwrap();
        let frames: Vec<&[[f32; 4]]> = bytemuck::cast_slice(&words).chunks_exact(9).collect();
        let knob = frames[0][8][3];
        assert!(knob > 0.0 && (frames[0][8][0] - knob).abs() < 1e-5);
        for tiers in &frames {
            assert_eq!(tiers[0][0], 0.0);
            for (tier, &[base, top, crown, _]) in tiers.iter().enumerate() {
                assert_eq!(base, top, "all corners of a near tier move together");
                assert!(base.abs() <= knob && crown.abs() <= tier as f32 / 8.0);
            }
            assert!(tiers.windows(2).all(|w| w[0][0].abs() <= w[1][0].abs()));
        }
        assert!(frames.iter().any(|frame| frame[8][0].abs() < knob * 0.1));
        assert!(frames.windows(2).all(|f| (f[0][8][0] - f[1][8][0]).abs() < knob * 0.025));
        assert!((frames[0][8][0] - frames.last().unwrap()[8][0]).abs() < 1e-5);
        assert!(gpu.take_errors().is_empty());
    }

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
    fn heights_partition_the_distance_range_and_meet_at_each_knot() {
        for &knot in &BANDS {
            let (left, at, right) = (weights(knot-0.001), weights(knot), weights(knot+0.001));
            for i in 0..3 { assert!((left[i]-at[i]).abs() + (right[i]-at[i]).abs() < 0.001); }
        }
        for tick in 0..1000 {
            let px = tick as f32 * BANDS[3] / 800.0;
            let w = weights(px);
            assert!((w.iter().sum::<f32>()-1.0).abs() < 1e-5);
            for (i,size) in [0.125,0.25,0.5].into_iter().enumerate() {
                assert!((0.0..=1.0).contains(&w[i]));
                if w[i] > 0.0 { assert!(visible(size, px, px)); }
            }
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
