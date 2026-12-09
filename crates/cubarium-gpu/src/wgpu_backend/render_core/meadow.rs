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
    /// GRASS-6: sheen per unit of the blades' displacement (the lean at unit strength); 0 off.
    pub sheen: f32,
    pub sheen_lift: f32,
    pub sheen_desaturate: f32,
    /// COVER-MERGE: the most sheen a lean past a unit-strength crest eases toward (0..1).
    pub sheen_ceiling: f32,
    /// FAR-LOOKS: output pixels per world voxel below which ground-cover bricks switch from
    /// half-voxel tufts to coarser one-voxel blocks (`0` off: today's three levels unchanged).
    pub cover_far_px: f32,
}

/// The meadow's wind clock wraps every this many seconds; every wave of the gust field makes
/// whole turns in it (`MEADOW_CLOCK_S` in rcore.wgsl).
pub const CLOCK_S: f64 = 4096.0;

impl MeadowLook {
    pub const DEFAULT: Self = Self {
        strength: [0.4, 1.0, 2.0],
        sheen: 0.8,
        sheen_lift: 0.5,
        sheen_desaturate: 0.3,
        sheen_ceiling: 0.9,
        cover_far_px: 0.0,
    };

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

/// FAR-LOOKS: the lower end of the far ground-cover crossover as a share of `cover_far_px`
/// (below `far_px * FAR_LO_RATIO` finer levels have zero weight and are omitted).
pub const FAR_LO_RATIO: f32 = 0.65;

/// FAR-LOOKS: `[lo, hi]` pixels per world voxel over which ground-cover bricks blend from
/// their finer levels into coarser one-voxel blocks (`1.0`). Zero when off.
pub fn far_band(far_px: f32) -> [f32; 2] {
    if far_px > 0.0 && far_px.is_finite() {
        [far_px * FAR_LO_RATIO, far_px]
    } else {
        [0.0, 0.0]
    }
}

/// A brick may straddle a whole crossover. A level is omitted only when
/// every root in its bounding sphere has zero height at that level.
pub fn visible(cell: f32, min_px: f32, max_px: f32) -> bool {
    visible_with_far(cell, min_px, max_px, 0.0)
}

/// [`visible`] with FAR-LOOKS' optional fourth, one-voxel level (`far_px > 0`).
/// When `far_px <= 0`, levels with `cell >= 1.0` are omitted and the three base levels
/// behave identically to today.
pub fn visible_with_far(cell: f32, min_px: f32, max_px: f32, far_px: f32) -> bool {
    if far_px > 0.0 && far_px.is_finite() {
        let [far_lo, far_hi] = far_band(far_px);
        if cell < 0.25 {
            max_px > BANDS[2].max(far_lo)
        } else if cell < 0.5 {
            max_px > BANDS[0].max(far_lo) && min_px < BANDS[3]
        } else if cell < 1.0 {
            min_px < BANDS[1] && max_px > far_lo
        } else {
            min_px < far_hi
        }
    } else if cell < 0.25 {
        max_px > BANDS[2]
    } else if cell < 0.5 {
        max_px > BANDS[0] && min_px < BANDS[3]
    } else if cell < 1.0 {
        min_px < BANDS[1]
    } else {
        false
    }
}

/// LOOK-MOSS: sixteen paint samples for one support, x fastest, at quarter-voxel centres
/// (moss paint; never swayed by the meadow wind).
#[derive(Clone, Copy)]
pub struct GroundQuarters { pub site: [u32; 3], pub rgba: [u32; 16] }

/// FINE-SPIKE: the ground table ([`RenderCore::set_ground`]'s) packed ahead, off the
/// presenter, for a world of `world` cells (width, height, depth): sorting and laying out the
/// whole world's paint took ~9 ms of the picture that took a cover build in. Set with
/// [`RenderCore::set_ground_words`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundWords {
    pub world: (u32, u32, u32),
    pub words: Vec<u32>,
}

impl GroundWords {
    pub fn pack(flat: &[GroundPaint], quarters: &[GroundQuarters], world: (u32, u32, u32)) -> Result<Self> {
        Ok(Self { world, words: pack(flat, quarters, world)? })
    }
}

/// A prefix table over columns followed by (support height, paint) pairs. A quarter-painted
/// support sets the height's top bit and its paint word points (from the table's start) at
/// its sixteen samples, which follow all pairs.
fn pack(flat: &[GroundPaint], quarters: &[GroundQuarters], (w, h, d): (u32, u32, u32)) -> Result<Vec<u32>> {
    let mut sorted: Vec<([u32; 3], Result<u32, &[u32; 16]>)> = flat.iter()
        .filter(|f| f.rgba >> 24 != 0).map(|f| (f.site, Ok(f.rgba)))
        .chain(quarters.iter().filter(|q| q.rgba.iter().any(|v| v >> 24 != 0)).map(|q| (q.site, Err(&q.rgba))))
        .collect();
    if sorted.is_empty() { return Ok(Vec::new()); }
    sorted.sort_unstable_by_key(|(s, _)| (s[2], s[0], s[1]));
    let columns = w as usize * d as usize;
    let mut words = vec![0; columns + 1];
    for ([x, y, z], _) in &sorted {
        ensure!(*x < w && *y < h && *z < d, "paint outside terrain");
        words[(z*w+x) as usize + 1] += 2;
    }
    let mut end = (columns + 1) as u32;
    for offset in &mut words {
        end += *offset;
        *offset = end;
    }
    let mut tiles = Vec::new();
    for (site, paint) in &sorted {
        match paint {
            Ok(rgba) => words.extend([site[1], *rgba]),
            Err(q) => {
                words.extend([site[1] | 0x8000_0000, end + tiles.len() as u32]);
                tiles.extend_from_slice(*q);
            }
        }
    }
    words.extend(tiles);
    Ok(words)
}

impl RenderCore {
    /// Paint the meadow. `wind`: a fixed strength (0 still air), or `None` for the weather's
    /// (GRASS-5: eased with the water's `[water.weather]` and mapped by [`MeadowLook`]).
    pub fn set_meadow(&mut self, gpu: &Gpu, faces: &[GroundPaint], wind: Option<f32>, layered: bool) -> Result<()> {
        self.set_ground(gpu, faces, &[], wind, layered)
    }

    /// LOOK-MOSS: quarter-painted supports alone, in still air.
    pub fn set_ground_quarters(&mut self, gpu: &Gpu, faces: &[GroundQuarters]) -> Result<()> {
        self.set_ground(gpu, &[], faces, Some(0.0), false)
    }

    /// COVER-MERGE: one ground table for the meadow's flat paint and the mosses' quarter
    /// paint together (each call replaces the whole table). Only flat paint takes the wind.
    pub fn set_ground(&mut self, gpu: &Gpu, flat: &[GroundPaint], quarters: &[GroundQuarters],
                      wind: Option<f32>, layered: bool) -> Result<()> {
        let words = pack(flat, quarters, self.world_size)?;
        self.set_ground_table(gpu, &words, wind, layered)
    }

    /// FINE-SPIKE: [`Self::set_ground`] with the table packed ahead ([`GroundWords::pack`]),
    /// for this core's world.
    pub fn set_ground_words(&mut self, gpu: &Gpu, ground: &GroundWords, wind: Option<f32>, layered: bool) -> Result<()> {
        ensure!(ground.world == self.world_size, "ground paint packed for a world of {:?}, not {:?}", ground.world, self.world_size);
        self.set_ground_table(gpu, &ground.words, wind, layered)
    }

    /// The world (width, height, depth) this core draws.
    pub fn world_size(&self) -> (u32, u32, u32) {
        self.world_size
    }

    fn set_ground_table(&mut self, gpu: &Gpu, words: &[u32], wind: Option<f32>, layered: bool) -> Result<()> {
        self.meadow_wind = wind;
        if self.fine_sun.set_meadow(gpu, words, wind.unwrap_or(1.0), layered)? {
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

/// Where the meadow's words start in the scene buffer: past the sun's heights and its casting
/// plants (a word each, at most [`super::fine::max_entries`]).
pub(super) fn words_at() -> u64 {
    fine_sun::HEIGHTS_AT + fine_sun::MAP as u64 * fine_sun::MAP as u64 * 2 + super::fine::max_entries() as u64 * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LOOK-MOSS: flat and quarter paint share a column; each quarter support addresses its
    /// own sixteen samples after all pairs, and bare paint is left out.
    #[test]
    fn two_shelves_share_a_column_and_address_their_own_quarters() {
        let purple = 0xff7b5cf0;
        let lilac = 0xffdabbfd;
        let high = std::array::from_fn::<_, 16, _>(|i| lilac + i as u32);
        let low = [purple; 16];
        let q = |site, rgba| GroundQuarters { site, rgba };
        let words = pack(&[], &[q([1, 7, 0], high), q([0, 2, 0], [0; 16]), q([1, 3, 0], low)], (2, 8, 1)).unwrap();
        assert_eq!(&words[..7], &[3, 3, 7, 0x80000003, 7, 0x80000007, 23]);
        assert_eq!(&words[7..23], &low);
        assert_eq!(&words[23..], &high);
        let flat = pack(&[GroundPaint { site: [1, 3, 0], rgba: purple }], &[], (2, 8, 1)).unwrap();
        assert_eq!(flat, [3, 3, 5, 3, purple]);
        let both = pack(&[GroundPaint { site: [1, 3, 0], rgba: purple }], &[q([1, 7, 0], high)], (2, 8, 1)).unwrap();
        assert_eq!(&both[..7], &[3, 3, 7, 3, purple, 0x80000007, 7]);
        assert_eq!(&both[7..], &high);
    }

    /// The shader's gust field (`MEADOW_CLOCK_S` .. `rcMeadowWind`), for compute probes.
    fn field_source() -> &'static str {
        let field = include_str!("../../../shaders/rcore.wgsl");
        &field[field.find("const MEADOW_CLOCK_S").unwrap()..field.find("// This frame's lean at `p`").unwrap()]
    }

    /// Runs `probe` over `groups` and returns its `vec4f` outputs; `head` is bound at 1 when given.
    fn run_probe(gpu: &Gpu, source: String, groups: [u32; 3], head: Option<&[u32; 64]>) -> Vec<[f32; 4]> {
        use crate::wgpu_backend::{life_feed::read_words, upload::buffer};
        use wgpu::BufferUsages as U;
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meadow probe"), source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipe = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("probe"),
            compilation_options: Default::default(), cache: None,
        });
        let size = u64::from(groups[0] * groups[1] * groups[2]) * 16;
        let out = buffer(gpu, "meadow probe out", size, U::STORAGE | U::COPY_SRC);
        let words = buffer(gpu, "meadow probe head", 256, U::STORAGE | U::COPY_DST);
        let mut entries = vec![(0, out.as_entire_binding())];
        if let Some(head) = head {
            gpu.queue.write_buffer(&words, 0, bytemuck::cast_slice(head));
            entries.push((1, words.as_entire_binding()));
        }
        let bind = super::super::group(gpu, "meadow probe", &pipe.get_bind_group_layout(0), &entries);
        let mut enc = gpu.encoder("meadow probe");
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
        }
        gpu.queue.submit([enc.finish()]);
        let got = read_words(gpu, &out, size).unwrap();
        assert!(gpu.take_errors().is_empty());
        bytemuck::cast_slice(&got).to_vec()
    }

    #[test]
    fn gust_slides_rigid_tiers_continuously_within_the_tip_budget() {
        let Ok(gpu) = Gpu::open() else { return };
        let fine = include_str!("../../../shaders/rcore_fine.wgsl");
        let bend = &fine[fine.find("const MEADOW_TIP_TRAVEL").unwrap()..fine.find("@vertex\nfn rcFineVert").unwrap()];
        let source = format!("{}\n{bend}\n{}", field_source(), r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                let tier = f32(id.x);
                let wind = length(rcMeadowField(vec2f(100.5, 37.5), vec2f(512.0), f32(id.y) / 60.0));
                let h = tier / 8.0;
                out[id.y*9u + id.x] = vec4f(fineMeadowBend(tier, h, 0.125, wind),
                    fineMeadowBend(tier, h + 0.125, 0.125, wind),
                    fineMeadowBend(tier, h, 0.25, wind), MEADOW_TIP_TRAVEL);
            }");
        // 30 s at 60 frames a second at one root.
        let got = run_probe(&gpu, source, [9, 1800, 1], None);
        let frames: Vec<&[[f32; 4]]> = got.chunks_exact(9).collect();
        let knob = frames[0][8][3];
        assert!(knob > 0.0);
        for tiers in &frames {
            assert_eq!(tiers[0][0], 0.0);
            for (tier, &[base, top, crown, _]) in tiers.iter().enumerate() {
                assert_eq!(base, top, "all corners of a near tier move together");
                assert!(base.abs() <= knob && crown.abs() <= tier as f32 / 8.0);
            }
            assert!(tiers.windows(2).all(|w| w[0][0].abs() <= w[1][0].abs()));
        }
        // Gusts come and go: the tip both nearly rests and leans well over.
        let tips: Vec<f32> = frames.iter().map(|f| f[8][0]).collect();
        let (lo, hi) = tips.iter().fold((f32::MAX, 0f32), |(lo, hi), &t| (lo.min(t), hi.max(t)));
        assert!(lo < knob * 0.2 && hi > knob * 0.5, "tip lean ranges {lo}..{hi}");
        // A gust swells over a fraction of a second, never in one frame.
        assert!(tips.windows(2).all(|w| (w[0] - w[1]).abs() < knob * 0.04));
    }

    /// GRASS-6: the gust field's requirements at the default settings: a lean of 0 to 1 at
    /// unit strength, no jump from one 60 fps frame to the next (nor across the world's seam
    /// or the clock's wrap), no exact repeat at any lag within a 13 s film, not the same lean
    /// over the whole field at once, and patches that drift downwind (+x).
    #[test]
    fn wind_field_is_continuous_drifts_downwind_and_never_repeats_within_a_film() {
        let Ok(gpu) = Gpu::open() else { return };
        let (frames, nx, nz) = (13 * 60 + 30, 24u32, 24u32);
        let source = format!("{}\n{}", field_source(), r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                let e = vec2f(512.0);
                let t = f32(id.z) / 60.0;
                let p = vec2f(200.0 + 3.5*f32(id.x), 300.0 + 3.0*f32(id.y));
                let w = rcMeadowField(p, e, t);
                // Seams: the world's (x = 512 is x = 0) and the clock's (MEADOW_CLOCK_S is 0).
                let seam = length(rcMeadowField(vec2f(511.999, p.y), e, t)) - length(rcMeadowField(vec2f(0.0, p.y), e, t));
                let wrap = length(rcMeadowField(p, e, MEADOW_CLOCK_S - 1.0/60.0)) - length(rcMeadowField(p, e, 0.0));
                out[(id.z*24u + id.y)*24u + id.x] = vec4f(length(w), atan2(w.y, w.x), seam, wrap);
            }");
        let got = run_probe(&gpu, source, [nx, nz, frames], None);
        let (nx, nz, n) = (nx as usize, nz as usize, (nx * nz) as usize);
        let lean = |f: usize, x: usize, z: usize| got[(f * nz + z) * nx + x][0];
        for v in &got {
            assert!((0.0..=1.0 + 1e-5).contains(&v[0]), "lean {}", v[0]);
            assert!(v[1].abs() < 0.5, "the lean stays within about 30 degrees of downwind: {}", v[1]);
            assert!(v[2].abs() < 0.01, "world seam step {}", v[2]);
            assert!(v[3].abs() < 0.04, "clock wrap step {}", v[3]);
        }
        let frame = |f: usize| &got[f * n..(f + 1) * n];
        for f in 0..frames as usize - 1 {
            let step = frame(f).iter().zip(frame(f + 1)).map(|(a, b)| (a[0] - b[0]).abs()).fold(0.0, f32::max);
            assert!(step < 0.04, "frame {f} steps {step}");
        }
        // Not one lean everywhere: within any frame the lean spreads over the field.
        for f in (0..frames as usize).step_by(30) {
            let (lo, hi) = frame(f).iter().fold((f32::MAX, 0f32), |(lo, hi), v| (lo.min(v[0]), hi.max(v[0])));
            assert!(hi - lo > 0.3, "frame {f} spans only {lo}..{hi}");
        }
        // No repeat: at every lag from 1 s to 13 s the field differs from itself by a good share
        // of its own spread (a field with an exact period P scores 0 at lag P).
        let mean = got.iter().map(|v| v[0]).sum::<f32>() / got.len() as f32;
        let spread = got.iter().map(|v| (v[0] - mean).abs()).sum::<f32>() / got.len() as f32;
        for lag in 60..=13 * 60 {
            let starts = frames as usize - lag;
            let mut diff = 0.0;
            for f in (0..starts).step_by(6) {
                diff += frame(f).iter().zip(frame(f + lag)).map(|(a, b)| (a[0] - b[0]).abs()).sum::<f32>();
            }
            let diff = diff / (starts.div_ceil(6) * n) as f32;
            assert!(diff > 0.3 * spread, "lag {lag} frames repeats: {diff} against spread {spread}");
        }
        // Downwind: half a second later the field looks more like itself moved +x than -x.
        let (mut ahead, mut behind) = (0.0, 0.0);
        for f in (0..frames as usize - 30).step_by(15) {
            for z in 0..nz {
                for x in 1..nx - 1 {
                    let later = lean(f + 30, x, z);
                    ahead += (later - lean(f, x - 1, z)).abs();
                    behind += (later - lean(f, x + 1, z)).abs();
                }
            }
        }
        assert!(ahead < 0.8 * behind, "drift: from upwind {ahead}, from downwind {behind}");
    }

    /// GRASS-6: the sheen falls out of the displacement. It is nothing where the grass stands
    /// upright or with the gain at 0, grows with the lean, is continuous in time on the gust
    /// field, and lightens each colour along its own hue: never past `1 + lift` of it, never
    /// darker, and two grass colours keep their hue order and difference.
    #[test]
    fn sheen_is_zero_without_displacement_and_follows_the_bend() {
        let Ok(gpu) = Gpu::open() else { return };
        let field = include_str!("../../../shaders/rcore.wgsl");
        let sheen = &field[field.find("fn rcMeadowSheen(").unwrap()..field.find("fn rcMeadowGround(").unwrap()];
        let (frames, cases, points) = (780u32, 4u32, 32u32);
        let source = format!("{}\n{}\n{sheen}", field_source(), r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @group(0) @binding(1) var<storage, read> head: array<u32, 64>;
            var<private> rcExtra: array<u32, 64>;
            fn rxF(i: u32) -> f32 { return bitcast<f32>(rcExtra[i]); }
            // (strength, gain, colour): the colours are a greener and a bluer grass.
            const CASES = array<vec3f, 4>(vec3f(0.0, 0.65, 0.0), vec3f(2.0, 0.0, 0.0), vec3f(2.0, 0.65, 0.0), vec3f(1.0, 0.65, 1.0));
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                rcExtra = head;
                let arm = CASES[id.y];
                rcExtra[32] = bitcast<u32>(arm.y);
                let p = vec2f(f32(id.z) * 11.0 + 3.0, 7.5 + f32(id.z) * 5.0);
                let w = rcMeadowField(p, vec2f(512.0), f32(id.x) / 60.0) * arm.x;
                let s = rcMeadowSheen(w);
                let colour = select(vec3f(0.10, 0.62, 0.40), vec3f(0.08, 0.45, 0.70), arm.z > 0.5);
                out[(id.x * 4u + id.y) * 32u + id.z] = vec4f(s, rcMeadowSheenColour(colour, s));
            }");
        let lift = 0.5f32;
        let mut words = [0u32; 64];
        words[33] = lift.to_bits();
        words[34] = 0.3f32.to_bits();
        words[35] = 1.0f32.to_bits();
        let got = run_probe(&gpu, source, [frames, cases, points], Some(&words));
        let at = |f: u32, c: u32, p: u32| got[((f * cases + c) * points + p) as usize];
        let green = [0.10f32, 0.62, 0.40];
        let blue = [0.08f32, 0.45, 0.70];
        let luma = |c: &[f32]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let mut lit = 0;
        for f in 0..frames {
            for p in 0..points {
                for c in [0, 1] {
                    assert_eq!(at(f, c, p), [0.0, green[0], green[1], green[2]], "no wind or no gain, no sheen");
                }
                let v = at(f, 2, p);
                assert!((0.0..=1.0).contains(&v[0]));
                assert!(luma(&v[1..]) >= luma(&green) - 1e-6, "never darker");
                assert!(v[1..].iter().all(|&o| o <= green[1] * (1.0 + lift) + 1e-5), "never past the lifted tone");
                if v[0] > 0.2 { lit += 1; }
                if f + 1 < frames {
                    assert!((at(f + 1, 2, p)[0] - v[0]).abs() < 0.04 * 2.0 * 0.65, "step at frame {f} point {p}");
                }
                // The same colour map for every colour: the bluer grass at its own sheen keeps
                // its blue-over-green lead, scaled the way the green grass's lead is.
                let b = at(f, 3, p);
                let k = |c: &[f32], i: [f32; 3]| (c[1] - c[2]) / (i[1] - i[2]);
                let gs = [green[0], green[1], green[2]];
                let mapped = {
                    let grey = luma(&gs);
                    let s = b[0];
                    gs.map(|ch| ch + s * ((ch + 0.3 * (grey - ch)) * (1.0 + lift) - ch))
                };
                assert!(b[3] > b[2] && (k(&b[1..], blue) - k(&mapped, gs)).abs() < 1e-3, "hue lead {b:?}");
            }
        }
        assert!(lit > 0, "the gusts light some blades in 13 s");
        // More displacement, more sheen: at one moment the sheen orders as the lean does.
        let probe = format!("{}\n{}\n{sheen}", field_source(), r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @group(0) @binding(1) var<storage, read> head: array<u32, 64>;
            var<private> rcExtra: array<u32, 64>;
            fn rxF(i: u32) -> f32 { return bitcast<f32>(rcExtra[i]); }
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                rcExtra = head;
                rcExtra[32] = bitcast<u32>(0.65);
                let w = vec2f(cos(0.2), sin(0.2)) * f32(id.x) / 64.0;
                out[id.x] = vec4f(rcMeadowSheen(w), length(w), 0.0, 0.0);
            }");
        let ramp = run_probe(&gpu, probe, [129, 1, 1], Some(&words));
        assert_eq!(ramp[0][0], 0.0);
        assert!(ramp.windows(2).all(|w| w[1][0] >= w[0][0]) && ramp[64][0] > ramp[32][0]);
    }

    /// COVER-MERGE: the sheen's soft knee. Up to a unit lean it is exactly gain times lean;
    /// past it, it rises with no step in value or slope and never passes the ceiling; a
    /// ceiling below the gain is a plain cap.
    #[test]
    fn sheen_is_linear_to_a_unit_lean_then_eases_under_its_ceiling() {
        let Ok(gpu) = Gpu::open() else { return };
        let field = include_str!("../../../shaders/rcore.wgsl");
        let sheen = &field[field.find("fn rcMeadowSheen(").unwrap()..field.find("fn rcMeadowSheenColour(").unwrap()];
        let probe = format!("{}\n{sheen}", r"
            @group(0) @binding(0) var<storage, read_write> out: array<vec4f>;
            @group(0) @binding(1) var<storage, read> head: array<u32, 64>;
            var<private> rcExtra: array<u32, 64>;
            fn rxF(i: u32) -> f32 { return bitcast<f32>(rcExtra[i]); }
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3u) {
                rcExtra = head;
                let lean = f32(id.x) / 256.0;
                let w = vec2f(cos(0.3), sin(0.3)) * lean;
                rcExtra[32] = bitcast<u32>(0.8);
                rcExtra[35] = bitcast<u32>(0.9);
                let soft = rcMeadowSheen(w);
                rcExtra[35] = bitcast<u32>(0.5);
                out[id.x] = vec4f(lean, soft, rcMeadowSheen(w), 0.0);
            }");
        let got = run_probe(&gpu, probe, [769, 1, 1], Some(&[0; 64]));
        for v in &got {
            let (lean, soft, capped) = (v[0], v[1], v[2]);
            if lean <= 1.0 { assert!((soft - 0.8 * lean).abs() < 1e-5, "linear below the knee: {v:?}"); }
            else { assert!(soft > 0.8 && soft <= 0.9, "between the knee and the ceiling: {v:?}"); }
            assert!((capped - (0.8 * lean).min(0.5)).abs() < 1e-5, "a ceiling under the gain caps: {v:?}");
        }
        let slope = |i: usize| (got[i + 1][1] - got[i][1]) * 256.0;
        assert!(got.windows(2).all(|w| w[1][1] >= w[0][1]) && got[512][1] > got[300][1], "never falls, still rising past the knee");
        assert!((slope(255) - slope(256)).abs() < 0.05, "no kink at the knee: {} vs {}", slope(255), slope(256));
        assert!(got[768][1] > 0.88, "a lean of 3 nears the ceiling: {}", got[768][1]);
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
    fn visible_with_far_switches_past_the_threshold_and_keeps_off_unchanged() {
        for px in [0.5f32, 1.5, 2.5, 3.0, 4.5, 6.5, 12.0, 20.0, 30.0] {
            for cell in [0.125f32, 0.25, 0.5] {
                assert_eq!(visible_with_far(cell, px, px, 0.0), visible(cell, px, px), "off at px {px} cell {cell}");
            }
            assert!(!visible_with_far(1.0, px, px, 0.0), "off omits 1-voxel level at px {px}");
        }
        let far_px = 4.5;
        let [far_lo, far_hi] = far_band(far_px);
        assert!(far_lo > 0.0 && far_lo < far_hi);
        // Far past the crossover: half-voxel dropped, one-voxel drawn.
        assert!(!visible_with_far(0.5, far_lo - 0.5, far_lo - 0.1, far_px));
        assert!(visible_with_far(1.0, far_lo - 0.5, far_lo - 0.1, far_px));
        // Inside the crossover: both drawn so they cross-fade.
        let mid = 0.5 * (far_lo + far_hi);
        assert!(visible_with_far(0.5, mid, mid, far_px));
        assert!(visible_with_far(1.0, mid, mid, far_px));
        // Nearer than the crossover: one-voxel dropped, half-voxel kept below BANDS[1].
        assert!(visible_with_far(0.5, far_hi + 0.5, far_hi + 0.5, far_px));
        assert!(!visible_with_far(1.0, far_hi + 0.5, far_hi + 0.5, far_px));
    }

    #[test]
    fn paint_at_two_heights_shares_a_column_and_skips_bare_supports() {
        let at = |x, y, rgba| GroundPaint { site: [x, y, 0], rgba };
        let green = 0xff008040;
        let straw = 0x80705040;
        let words = pack(&[at(2, 5, straw), at(1, 2, 0), at(2, 3, green)], &[], (3, 6, 1)).unwrap();
        assert_eq!(words, [4, 4, 4, 8, 3, green, 5, straw]);
        assert!(pack(&[at(1, 2, 0)], &[], (3, 6, 1)).unwrap().is_empty());
    }
}
