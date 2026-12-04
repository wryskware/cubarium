//! Per-support paint for the painted meadow specimen. The table is an optional
//! tail of the core's shared read-only scene words, so the terrain and fine
//! passes see the same wind without another storage binding.
use super::{fine_sun, RenderCore};
use crate::wgpu_backend::Gpu;
use anyhow::{ensure, Result};

/// Colour is sRGB in the low three bytes; the high byte mixes it into the terrain.
#[derive(Clone, Copy)]
pub struct GroundPaint { pub site: [u32; 3], pub rgba: u32 }

/// GRASS-5: the meadow's weather-driven wind strength and its light sheen; the knobs and
/// their meaning are `[render.meadow]` (`cubarium_voxel::registry::MeadowWindConfig`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeadowLook {
    /// Wind strength at the weather's calm, lake (breezy) and lively anchors.
    pub strength: [f32; 3],
    /// Sheen per unit strength at the gust crest; 0 off.
    pub sheen: f32,
    pub sheen_lift: f32,
    pub sheen_desaturate: f32,
    /// Band breadth as a share of the gust wavelength.
    pub sheen_width: f32,
}

impl MeadowLook {
    pub const DEFAULT: Self = Self { strength: [0.4, 1.0, 2.0], sheen: 0.5, sheen_lift: 0.6, sheen_desaturate: 0.3, sheen_width: 0.6 };

    /// Strength at a weather position (0 calm, 1 lake, 2 lively; `WeatherWater::position`),
    /// linear between anchors, so an eased, continuous position never pops.
    pub fn strength_at(&self, position: f32) -> f32 {
        let [calm, lake, lively] = self.strength;
        let p = position.clamp(0.0, 2.0);
        if p <= 1.0 { calm + (lake - calm) * p } else { lake + (lively - lake) * (p - 1.0) }
    }

}

impl Default for MeadowLook {
    fn default() -> Self { Self::DEFAULT }
}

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
    /// Paint the meadow. `wind`: a fixed strength (0 still air), or `None` for the weather's
    /// (GRASS-5: eased with the water's `[water.weather]` and mapped by [`MeadowLook`]).
    pub fn set_meadow(&mut self, gpu: &Gpu, faces: &[GroundPaint], wind: Option<f32>, layered: bool) -> Result<()> {
        let words = pack(faces, self.world_size)?;
        self.meadow_wind = wind;
        if self.fine_sun.set_meadow(gpu, &words, wind.unwrap_or(1.0), layered)? {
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

    /// The meadow strength the last frame drew (diagnostics and captures).
    pub fn meadow_strength(&self) -> f32 {
        self.meadow_strength
    }

    /// GRASS-5: this frame's meadow wind. The same signal the screen water follows (the
    /// weather's sustained wind plus the plants' breeze packet at the camera's focus, eased
    /// over `wind_ease_s` on the presentation clock), placed on the calm, lake and lively
    /// anchors and mapped to a strength. Without the weather water, the breezy strength.
    pub(super) fn meadow_frame(&mut self, renderer: &crate::wgpu_backend::voxel::VoxelRenderer,
                               view: &super::CoreView, look: &super::CoreLook) {
        let strength = match (self.meadow_wind, look.water_weather) {
            (Some(fixed), _) => fixed,
            (None, None) => look.meadow.strength[1],
            (None, Some(weather)) => {
                let p = renderer.params();
                let f = super::screen_water::ScreenFrame {
                    seconds: renderer.frame_clock().seconds,
                    breeze: p.plants.map_or_else(crate::plants::Breeze::default, |m| m.breeze),
                    rain: renderer.look().rain,
                    world: [p.width, p.depth],
                    wrap_z: p.wrap_z,
                };
                let focus_x = view.eye[0] + view.forward[0] * view.camera_focus_depth.unwrap_or(0.0);
                let ring = f64::from(focus_x) / f64::from(p.width.max(1));
                let (wind, _) = self.meadow_weather.frame(weather.inputs, &f, ring, self.water_weather_wind,
                    renderer.look().rings, self.presentation_clock.seconds());
                look.meadow.strength_at(weather.position(wind))
            }
        };
        self.meadow_strength = strength;
        self.fine_sun.set_meadow_wind(strength, &look.meadow);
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

    /// GRASS-5: the sheen is the shader's own function of the travelling gust phase. With
    /// no wind or a zero knob it is nothing; in wind it rides the field without a step from
    /// one 60 fps frame to the next (8 s wraps included), grows with strength and only ever
    /// lightens, toward the colour's own paler tone and never past `1 + lift` of it.
    #[test]
    fn sheen_is_off_at_zero_and_moves_smoothly_with_the_gust() {
        use crate::wgpu_backend::{life_feed::read_words, upload::buffer};
        use wgpu::BufferUsages as U;
        let Ok(gpu) = Gpu::open() else { return };
        let field = include_str!("../../../shaders/rcore.wgsl");
        let sheen = &field[field.find("fn rcMeadowPhase(").unwrap()..field.find("fn rcMeadowGround(").unwrap()];
        let (frames, cases, points) = (960u32, 4u32, 64u32);
        let source = format!("{}\n{sheen}", r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @group(0) @binding(1) var<storage, read> head: array<u32, 64>;
            var<private> rcExtra: array<u32, 64>;
            fn rxF(i: u32) -> f32 { return bitcast<f32>(rcExtra[i]); }
            const CASES = array<vec2f, 4>(vec2f(0.0, 0.5), vec2f(2.0, 0.0), vec2f(2.0, 0.5), vec2f(1.0, 0.5));
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                rcExtra = head;
                let arm = CASES[id.y];
                // The presenter's clock word: frame seconds modulo the gust's 8 s.
                rcExtra[27] = bitcast<u32>((f32(id.x) / 60.0) % 8.0);
                rcExtra[28] = bitcast<u32>(arm.x);
                rcExtra[32] = bitcast<u32>(arm.y);
                let p = vec2f(f32(id.z) * 56.0 / 64.0, 7.5);
                let s = rcMeadowSheen(p);
                out[(id.x * 4u + id.y) * 64u + id.z] = vec4f(s, rcMeadowSheenColour(vec3f(0.10, 0.30, 0.05), s));
            }");
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meadow sheen test"), source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipe = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("probe"),
            compilation_options: Default::default(), cache: None,
        });
        let lift = 0.6f32;
        let mut words = [0u32; 64];
        words[29] = 512;
        words[30] = 512;
        words[31] = 1;
        words[33] = lift.to_bits();
        words[34] = 0.3f32.to_bits();
        words[35] = 0.6f32.to_bits();
        let head = buffer(&gpu, "sheen head", 256, U::STORAGE | U::COPY_DST);
        gpu.queue.write_buffer(&head, 0, bytemuck::cast_slice(&words));
        let size = u64::from(frames * cases * points) * 16;
        let out = buffer(&gpu, "sampled sheen", size, U::STORAGE | U::COPY_SRC);
        let bind = super::super::group(&gpu, "sheen test", &pipe.get_bind_group_layout(0),
            &[(0, out.as_entire_binding()), (1, head.as_entire_binding())]);
        let mut enc = gpu.encoder("sheen test");
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(frames, cases, points);
        }
        gpu.queue.submit([enc.finish()]);
        let words = read_words(&gpu, &out, size).unwrap();
        let got: &[[f32; 4]] = bytemuck::cast_slice(&words);
        let at = |f: u32, c: u32, p: u32| got[((f * cases + c) * points + p) as usize];
        let input = [0.10f32, 0.30, 0.05];
        let luma = |c: [f32; 4]| 0.2126 * c[1] + 0.7152 * c[2] + 0.0722 * c[3];
        for f in 0..frames {
            for p in 0..points {
                for c in [0, 1] {
                    let v = at(f, c, p);
                    assert_eq!(v, [0.0, input[0], input[1], input[2]], "no wind or no knob, no sheen");
                }
                let (strong, half) = (at(f, 2, p), at(f, 3, p));
                assert!((0.0..=1.0).contains(&strong[0]) && half[0] <= strong[0] + 1e-6, "grows with strength");
                assert!(luma(strong) >= luma(half) - 1e-6 && luma(half) >= 0.2126 * 0.1 + 0.7152 * 0.3 + 0.0722 * 0.05 - 1e-6);
                assert!(strong[1..].iter().all(|&ch| ch <= 0.30 * (1.0 + lift) + 1e-5), "never brighter than the lifted tone");
                if f + 1 < frames {
                    // Band slope bound: smoothstep's 1.5/(2*width) times 2*pi per wavelength,
                    // at 1/480 wavelength a frame, times sheen x strength = 1: about 0.016.
                    assert!((at(f + 1, 2, p)[0] - strong[0]).abs() < 0.025, "step at frame {f} point {p}");
                }
            }
        }
        // The band travels: every point sees the crest and the trough within 8 s.
        for p in 0..points {
            let series: Vec<f32> = (0..480).map(|f| at(f, 2, p)[0]).collect();
            assert!(series.iter().cloned().fold(0.0, f32::max) > 0.9 && series.iter().cloned().fold(1.0, f32::min) < 0.05);
        }
        assert!(gpu.take_errors().is_empty());
    }

    #[test]
    fn strength_follows_the_weather_anchors_without_a_step() {
        let look = MeadowLook { strength: [0.3, 1.1, 2.5], ..MeadowLook::DEFAULT };
        assert_eq!(look.strength_at(0.0), 0.3);
        assert_eq!(look.strength_at(1.0), 1.1);
        assert_eq!(look.strength_at(2.0), 2.5);
        assert_eq!(look.strength_at(-1.0), 0.3);
        assert_eq!(look.strength_at(9.0), 2.5);
        let mut prev = look.strength_at(0.0);
        for i in 1..=2000 {
            let next = look.strength_at(i as f32 / 1000.0);
            assert!(next >= prev && next - prev <= 1.4 / 1000.0 + 1e-6);
            prev = next;
        }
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
