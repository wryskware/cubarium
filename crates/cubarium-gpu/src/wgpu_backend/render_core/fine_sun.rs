//! **MODELS-SHADOW: the fine models' sun map and the cells a building model stands in for**,
//! one storage buffer every pass that shades with the core's sun reads (`rcore.wgsl`'s group 1,
//! [`BINDING`]: `rcExtra`).
//!
//! - **The sun map.** The fine models (buildings and fine animals; [`super::fine`]) drawn
//!   along the sun into a height map, as the walk's figure sun map is laid out
//!   (`crate::figures::sun_map`): a texel is the sun ray that meets y = 0 there, and it holds
//!   the highest fine voxel on that ray. A point lower than its ray's height has a fine model
//!   between it and the sun. The map covers a window round the models that can shade the view
//!   ([`SunWindow`]), at most [`MAX_TEXELS_PER_VOXEL`] texels a voxel; it is drawn into a depth
//!   image and copied into this buffer each frame the models are drawn. `rcFineSun` reads it
//!   in the core's sun (`rcSun`, the march's and the hardware's), so terrain, plants, figures,
//!   water and the fine models themselves are shaded by it.
//! - **The hidden cells.** World cells the meshes leave out ([`super::super::mesh_core::MeshCore::set_hidden`])
//!   read as open in the ray primary's walk and in the sun march too (`rcHidden`): neither
//!   drawn nor casting. The volume, its bricks and the terrain feed keep them.
#![forbid(unsafe_code)]

use super::super::Gpu;

/// The binding `rcore.wgsl` reads the buffer at, in every pass's group 1.
pub const BINDING: u32 = 10;
/// The map's texels a side.
pub const MAP: u32 = 2048;
/// The finest the map draws: 16 texels a world voxel (a building model's finest voxel).
pub const MAX_TEXELS_PER_VOXEL: f32 = 16.0;
/// The most hidden cells the buffer holds (past them the rest draw and cast as before).
pub const HIDDEN_CAP: usize = 16384;
/// Header words, then the hidden cells from word [`HEADER_WORDS`].
pub const HEADER_WORDS: usize = 64;
/// The plant visibility pass reads the hand-over list after the hidden cells
/// (`rcore_plant.wgsl`'s `plantHand`), sharing this buffer with the shade.
pub const HAND_AT: usize = HEADER_WORDS + HIDDEN_CAP;
/// Count, then a slot and sample count, x and z for every possible drawn plant.
/// Each listed plant has at least one entry in the plant layer.
pub const HAND_WORDS: usize = 1 + 3 * super::fine::PLANT_ENTRIES as usize;
/// The byte the heights start at (two unorm16 a word, rows of [`MAP`] texels): past the
/// hidden cells and the hand-over list, at a copy's 256-byte alignment.
pub const HEIGHTS_AT: u64 = (((HAND_AT + HAND_WORDS) * 4) as u64).next_multiple_of(256);
/// The map's format: a voxel's height over the world's height.
pub const MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth16Unorm;
/// How far above a point (voxels) a model must reach on its sun ray to shade it.
pub const HEIGHT_BIAS: f32 = 0.03;

/// The group-1 layout entry for the buffer, in `stages`.
pub fn layout_entry(stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: BINDING,
        visibility: stages,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// A buffer for a pass drawn without the core (a mesh core of its own, the core's tests):
/// the header alone, nothing on.
pub fn placeholder(gpu: &Gpu) -> wgpu::Buffer {
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core fine sun (none)"),
        size: (HEADER_WORDS * 4) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&[0u32; HEADER_WORDS]));
    buffer
}

/// **Where the map lies this frame**: the sun (`a`, `b`: its x and z over its y), the window's
/// first point on the y = 0 plane (`x0`, `z0`: x round the ring, z round a torus), its texels
/// a voxel each way, and how strong the models' shadow is (the low sun's ease).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunWindow {
    pub a: f32,
    pub b: f32,
    pub x0: f32,
    pub z0: f32,
    pub kx: f32,
    pub kz: f32,
    pub strength: f32,
}

impl SunWindow {
    /// The window over `casters` (each a model's centre in the world, any lap, and its radius,
    /// voxels) under the sun `toward` (unit, toward it), in a world `w` wide and `d` deep
    /// (`wrap_z`: a torus): `None` for no caster or a sun on or under the horizon.
    /// DUSK-SHADOWS: no floor on the sun's height and no ease of its own: a low sun's shadow
    /// loses its contrast with the sun's light (`weather::look`), as everything else's does.
    pub fn over(casters: &[([f32; 3], f32)], toward: [f32; 3], w: u32, d: u32, wrap_z: bool) -> Option<SunWindow> {
        if casters.is_empty() || !(toward[1] > 0.0) {
            return None;
        }
        let (a, b) = (toward[0] / toward[1], toward[2] / toward[1]);
        // Each caster's footprint on the plane: its centre's ray, and as far either way as the
        // sphere reaches along the plane (its radius, stretched by the slant).
        let ex = |r: f32| r * (1.0 + a.abs());
        let ez = |r: f32| r * (1.0 + b.abs());
        let xs: Vec<(f32, f32)> = casters.iter().map(|&(c, r)| (c[0] - c[1] * a - ex(r), 2.0 * ex(r))).collect();
        let zs: Vec<(f32, f32)> = casters.iter().map(|&(c, r)| (c[2] - c[1] * b - ez(r), 2.0 * ez(r))).collect();
        let (x0, wide) = round_span(&xs, w as f32);
        let (z0, deep) = if wrap_z {
            round_span(&zs, d as f32)
        } else {
            let lo = zs.iter().map(|s| s.0).fold(f32::INFINITY, f32::min);
            let hi = zs.iter().map(|s| s.0 + s.1).fold(f32::NEG_INFINITY, f32::max);
            (lo, hi - lo)
        };
        // Texels a voxel a power of two, and the window's start on that grid: a shadow stays
        // the same texels while casters come and go and the window moves (whole texels).
        let k = |extent: f32| {
            let fit = (MAP as f32 / (extent + 2.0).max(1.0)).min(MAX_TEXELS_PER_VOXEL);
            if fit >= 1.0 { 2f32.powi(fit.log2().floor() as i32) } else { fit }
        };
        let (kx, kz) = (k(wide), k(deep));
        let snap = |v: f32, k: f32| if k >= 1.0 { (v * k).floor() / k } else { v };
        Some(SunWindow { a, b, x0: snap(x0, kx), z0: snap(z0, kz), kx, kz, strength: 1.0 })
    }

    /// The x (and, on a torus, z) a caster centred at `centre` (any lap) with radius `r` is
    /// moved by so its footprint lies in the window: whole laps.
    pub fn shift(&self, centre: [f32; 3], r: f32, w: u32, d: u32, wrap_z: bool) -> (f32, f32) {
        let (wf, df) = (w as f32, d as f32);
        let ex = r * (1.0 + self.a.abs());
        let fx = centre[0] - centre[1] * self.a - ex;
        let sx = self.x0 + (fx - self.x0).rem_euclid(wf) - fx;
        let sz = if wrap_z {
            let ez = r * (1.0 + self.b.abs());
            let fz = centre[2] - centre[1] * self.b - ez;
            self.z0 + (fz - self.z0).rem_euclid(df) - fz
        } else {
            0.0
        };
        (sx, sz)
    }

    /// Every shift (whole laps) the caster is drawn at so its whole footprint is read:
    /// [`SunWindow::shift`] first, then, where the footprint runs past the window's end
    /// (`x0` plus the ring; on a torus `z0` plus its depth, the read wrapping each into its
    /// first lap), the same a lap back, and so on while it still reaches the window's start.
    /// Only a window that is the whole ring (footprints leaving no gap) has such a footprint;
    /// a narrower one holds each footprint inside it, one shift. Pushed onto `out`.
    pub fn laps(&self, centre: [f32; 3], r: f32, w: u32, d: u32, wrap_z: bool, out: &mut Vec<(f32, f32)>) {
        let (wf, df) = (w as f32, d as f32);
        let (sx, sz) = self.shift(centre, r, w, d, wrap_z);
        // Lap shifts on one axis: the footprint `start .. start + len` once it is shifted by
        // `s`, then by a lap less while its end still lies past the window's start.
        let axis = |start: f32, len: f32, s: f32, from: f32, period: f32| {
            let mut v = vec![s];
            let mut n = 1.0;
            while start + s - n * period + len > from && n < 64.0 {
                v.push(s - n * period);
                n += 1.0;
            }
            v
        };
        let ex = r * (1.0 + self.a.abs());
        let xs = axis(centre[0] - centre[1] * self.a - ex, 2.0 * ex, sx, self.x0, wf);
        let zs = if wrap_z {
            let ez = r * (1.0 + self.b.abs());
            axis(centre[2] - centre[1] * self.b - ez, 2.0 * ez, sz, self.z0, df)
        } else {
            vec![sz]
        };
        for &x in &xs {
            for &z in &zs {
                out.push((x, z));
            }
        }
    }
}

/// The shortest span round a ring of `period` holding every `(start, length)`: its first
/// point (in `0..period`) and its length (the whole ring when they leave no gap).
fn round_span(spans: &[(f32, f32)], period: f32) -> (f32, f32) {
    let mut s: Vec<(f32, f32)> = spans.iter().map(|&(a, l)| (a.rem_euclid(period), l)).collect();
    s.sort_by(|x, y| x.0.total_cmp(&y.0));
    // Sweep once round from the first start, tracking how far the covered run reaches; the
    // largest gap between that reach and the next start is where the window begins.
    let mut best_gap = 0.0f32;
    let mut best_start = s[0].0;
    let mut reach = s[0].0 + s[0].1;
    for i in 1..=s.len() {
        let (next, len) = if i == s.len() { (s[0].0 + period, 0.0) } else { s[i] };
        if next - reach > best_gap {
            best_gap = next - reach;
            best_start = next.rem_euclid(period);
        }
        reach = reach.max(next + len);
    }
    if best_gap <= 0.0 {
        return (0.0, period);
    }
    (best_start, period - best_gap)
}

/// The buffer, the map it is copied from, and what was last written.
pub(crate) struct FineSun {
    pub(crate) buffer: wgpu::Buffer,
    pub(super) map: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    world: [u32; 3],
    /// The hidden cells (texture-order indices, ascending) and whether they are owed a write.
    hidden: Vec<u32>,
    hidden_owed: bool,
    casting_plants: Vec<u32>,
    header: [u32; HEADER_WORDS],
    header_written: bool,
}

fn depth_usage(allowed: wgpu::TextureUsages) -> wgpu::TextureUsages {
    use wgpu::TextureUsages as U;
    U::RENDER_ATTACHMENT | U::COPY_SRC | (allowed & U::COPY_DST)
}

impl FineSun {
    pub(crate) fn new(gpu: &Gpu, world: [u32; 3]) -> FineSun {
        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core fine sun"),
            size: super::meadow::words_at(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let map = gpu.texture(
            "core fine sun map",
            wgpu::Extent3d { width: MAP, height: MAP, depth_or_array_layers: 1 },
            wgpu::TextureDimension::D2,
            MAP_FORMAT,
            depth_usage(gpu.adapter.get_texture_format_features(MAP_FORMAT).allowed_usages),
        );
        let view = map.create_view(&Default::default());
        let mut sun = FineSun { buffer, map, view, world, hidden: Vec::new(), casting_plants: Vec::new(), hidden_owed: false, header: [0; HEADER_WORDS], header_written: false };
        sun.header[1] = MAP;
        sun.header[2] = MAP;
        sun.header[3] = (HEIGHTS_AT / 4) as u32;
        sun
    }

    pub(super) fn set_meadow(&mut self, gpu: &Gpu, words: &[u32], wind: f32, layered: bool) -> anyhow::Result<bool> {
        if words.is_empty() && self.header[26] == 0 { return Ok(false); }
        let base = super::meadow::words_at();
        let bytes = std::mem::size_of_val(words) as u64;
        let resize = base + bytes > self.buffer.size();
        if resize {
            let limit = u64::from(gpu.device.limits().max_storage_buffer_binding_size);
            anyhow::ensure!(base + bytes <= limit, "painted meadow exceeds the scene storage limit");
            // FINE-SPIKE: an eighth to spare, so a cover build whose paint grew a little writes
            // in place (a new buffer is bound afresh in three groups, on the presenter).
            let size = (base + bytes + bytes / 8).next_multiple_of(1 << 16).min(limit).max(base + bytes);
            let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("core scene words with meadow"),
                size, usage: self.buffer.usage(), mapped_at_creation: false,
            });
            let mut copy = gpu.encoder("extend core scene words");
            copy.copy_buffer_to_buffer(&self.buffer, 0, &buffer, 0, base);
            gpu.queue.submit([copy.finish()]);
            self.buffer = buffer;
        }
        if !words.is_empty() { gpu.queue.write_buffer(&self.buffer, base, bytemuck::cast_slice(words)); }
        self.header[26] = if words.is_empty() { 0 } else { (base / 4) as u32 };
        self.header[28] = wind.clamp(0.0, 4.0).to_bits();
        self.header[29] = self.world[0];
        self.header[30] = self.world[2];
        self.header[31] = u32::from(layered);
        self.header_written = false;
        Ok(resize)
    }

    /// GRASS-5: this frame's meadow wind strength and sheen knobs (words 28, 32..36).
    pub(super) fn set_meadow_wind(&mut self, strength: f32, look: &super::meadow::MeadowLook) {
        if self.header[26] == 0 { return; }
        let words = [look.sheen.max(0.0), look.sheen_lift.max(0.0), look.sheen_desaturate.clamp(0.0, 1.0),
            look.sheen_ceiling.clamp(0.0, 1.0)]
            .map(f32::to_bits);
        let strength = strength.clamp(0.0, 4.0).to_bits();
        if self.header[28] != strength || self.header[32..36] != words {
            self.header[28] = strength;
            self.header[32..36].copy_from_slice(&words);
            self.header_written = false;
        }
    }

    /// ROCK-LOOK: how bare rock is drawn (words 36..50, all zero for today's look).
    pub(super) fn set_rock_look(&mut self, look: super::rock_look::RockDraw) {
        let words = look.words();
        let at = super::rock_look::WORD..super::rock_look::WORD + super::rock_look::WORDS;
        if self.header[at.clone()] != words {
            self.header[at].copy_from_slice(&words);
            self.header_written = false;
        }
    }

    pub(super) fn layered_meadow(&self) -> bool {
        self.header[26] != 0 && self.header[31] != 0
    }

    pub(super) fn layered_wind(&self) -> bool {
        self.layered_meadow() && self.header[28] != 0
    }

    /// Bound rcMeadowWind from the exact words read by the vertex shader,
    /// including a scene with no ground table and the older wave field.
    pub(super) fn cover_wind(&self) -> Option<f32> {
        let strength = f32::from_bits(self.header[28]);
        if self.header[28] == 0 { return Some(0.0); }
        ((0.0..=4.0).contains(&strength) && f32::from_bits(self.header[27]).is_finite()
            && self.header[29] > 0 && self.header[30] > 0).then_some(strength)
    }

    pub(super) fn meadow_clock(&mut self, seconds: f64) {
        if self.header[26] != 0 && self.header[28] != 0 {
            // GRASS-6: the gust field turns whole times in this period (`MEADOW_CLOCK_S`).
            let time = (seconds.rem_euclid(super::meadow::CLOCK_S) as f32).to_bits();
            if self.header[27] != time { self.header[27] = time; self.header_written = false; }
        }
    }

    pub(crate) fn resize_map(&mut self, gpu: &Gpu, side: u32) {
        if self.map.width() == side { return; }
        self.map = gpu.texture("core sun map", wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            wgpu::TextureDimension::D2, MAP_FORMAT, depth_usage(gpu.adapter.get_texture_format_features(MAP_FORMAT).allowed_usages));
        self.view = self.map.create_view(&Default::default());
    }

    /// The device bytes it holds.
    pub(crate) fn bytes(&self) -> u64 {
        self.buffer.size() + u64::from(MAP) * u64::from(MAP) * 2
    }

    /// The cells (world cells, any order) that read as open from now on; the same set again
    /// writes nothing.
    pub(crate) fn set_hidden(&mut self, cells: &[[u32; 3]]) {
        let [w, h, d] = self.world;
        let mut list: Vec<u32> = cells.iter().filter(|c| c[0] < w && c[1] < h && c[2] < d).map(|c| (c[2] * h + c[1]) * w + c[0]).collect();
        list.sort_unstable();
        list.dedup();
        if list.len() > HIDDEN_CAP {
            eprintln!("cubarium render core: {} hidden cells, past the {HIDDEN_CAP} the sun and the ray primary hold; the rest draw", list.len());
            list.truncate(HIDDEN_CAP);
        }
        if list != self.hidden {
            self.hidden = list;
            self.hidden_owed = true;
        }
    }

    /// The hidden cells (texture-order indices, ascending).
    pub(crate) fn hidden(&self) -> &[u32] {
        &self.hidden
    }

    /// Write this frame's header (the map on in `window`, off for `None`) and the hidden
    /// cells when they changed.
    pub(crate) fn write(&mut self, gpu: &Gpu, window: Option<SunWindow>, casting_plants: &[u32], mode: u32, side: u32, still_plants: bool) {
        let [w, h, _] = self.world;
        let mut head = self.header;
        head[24] = mode;
        head[25] = u32::from(still_plants);
        head[1] = side;
        head[2] = side;
        head[0] = u32::from(window.is_some());
        head[22] = casting_plants.len() as u32;
        head[23] = (HEIGHTS_AT / 4) as u32 + MAP * MAP / 2;
        if casting_plants != self.casting_plants {
            self.casting_plants.clear();
            self.casting_plants.extend_from_slice(casting_plants);
            if !casting_plants.is_empty() {
                gpu.queue.write_buffer(&self.buffer, u64::from(head[23]) * 4, bytemuck::cast_slice(casting_plants));
            }
        }
        head[4] = self.hidden.len() as u32;
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for &i in &self.hidden {
            let c = [(i % w) as i32, ((i / w) % h) as i32, (i / (w * h)) as i32];
            for k in 0..3 {
                lo[k] = lo[k].min(c[k]);
                hi[k] = hi[k].max(c[k]);
            }
        }
        for k in 0..3 {
            head[5 + k] = lo[k] as u32;
            head[8 + k] = hi[k] as u32;
        }
        if let Some(win) = window {
            let lift = 1.5 / win.kx.min(win.kz) + 0.02;
            for (i, v) in [win.a, win.b, win.x0, win.z0, win.kx, win.kz, win.strength, HEIGHT_BIAS, h as f32, lift].into_iter().enumerate() {
                head[12 + i] = v.to_bits();
            }
        }
        if !self.header_written || head != self.header {
            gpu.queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&head));
            self.header = head;
            self.header_written = true;
        }
        if std::mem::take(&mut self.hidden_owed) && !self.hidden.is_empty() {
            gpu.queue.write_buffer(&self.buffer, (HEADER_WORDS * 4) as u64, bytemuck::cast_slice(&self.hidden));
        }
    }

    /// Copy the drawn map into the buffer's heights.
    pub(crate) fn record_copy(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.map, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::DepthOnly },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: HEIGHTS_AT, bytes_per_row: Some(self.map.width() * 2), rows_per_image: Some(self.map.height()) },
            },
            self.map.size(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_holds_every_footprint_round_the_ring_and_starts_after_the_largest_gap() {
        // Two casters either side of the ring's seam (x 2 and 98 of 100), a high sun straight
        // over: the window runs from before 98 across the seam to past 2, not round the rest.
        let win = SunWindow::over(&[([2.0, 0.0, 10.0], 1.0), ([98.0, 0.0, 10.0], 1.0)], [0.0, 1.0, 0.0], 100, 50, false).unwrap();
        assert!((win.x0 - 97.0).abs() < 1e-4, "{win:?}");
        assert!((win.x0 * win.kx).fract() == 0.0, "the window starts on its texel grid");
        // Each caster, shifted into the window, has its whole footprint inside it.
        for c in [[2.0, 0.0, 10.0], [98.0, 0.0, 10.0], [102.0, 0.0, 10.0], [-2.0, 0.0, 10.0]] {
            let (sx, _) = win.shift(c, 1.0, 100, 50, false);
            let lo = c[0] + sx - 1.0;
            assert!(lo >= win.x0 - 1e-3 && lo + 2.0 <= win.x0 + 6.0 + 1e-3, "{c:?} lands at {lo}");
            assert_eq!((sx / 100.0).round() * 100.0, sx, "a shift is whole laps");
        }
        // Texels a voxel: the finest, as the window is narrow.
        assert_eq!(win.kx, MAX_TEXELS_PER_VOXEL);
    }

    #[test]
    fn a_slanting_sun_moves_the_footprint_by_the_height_and_a_set_one_casts_nothing() {
        let toward = [0.6, 0.8, 0.0];
        let win = SunWindow::over(&[([50.0, 8.0, 10.0], 2.0)], toward, 400, 50, false).unwrap();
        // The centre's ray meets y = 0 at 50 - 8 * 0.75 = 44; the footprint reaches 2 * 1.75 either way.
        assert!(win.x0 <= 44.0 - 3.5 && win.x0 > 44.0 - 3.5 - 1.0 / win.kx, "{win:?}");
        assert_eq!(win.strength, 1.0);
        // DUSK-SHADOWS: a sun on the horizon or under it casts nothing; any sun above it does,
        // at full weight (its light, not the map, takes the contrast away at dusk).
        assert!(SunWindow::over(&[([50.0, 8.0, 10.0], 2.0)], [1.0, 0.0, 0.0], 400, 50, false).is_none());
        assert!(SunWindow::over(&[([50.0, 8.0, 10.0], 2.0)], [0.999, -0.04, 0.0], 400, 50, false).is_none());
        assert!(SunWindow::over(&[], toward, 400, 50, false).is_none());
        let dusk = SunWindow::over(&[([50.0, 8.0, 10.0], 2.0)], [0.9999, 0.01, 0.0], 400, 50, false).unwrap();
        assert_eq!(dusk.strength, 1.0);
        // The centre's ray meets y = 0 at 50 - 8 * 99.99 (round the 400 ring: 250.1); the window
        // starts no later than the footprint's near edge would put it.
        assert!((dusk.a - 99.99).abs() < 0.01, "{dusk:?}");
    }

    #[test]
    fn casters_all_round_the_ring_take_the_whole_ring() {
        // Footprints 50 wide every 40 round a ring of 400: no gap, the window is the ring.
        let casters: Vec<_> = (0..10).map(|i| ([i as f32 * 40.0, 0.0, 0.0], 25.0)).collect();
        let win = SunWindow::over(&casters, [0.0, 1.0, 0.0], 400, 50, false).unwrap();
        assert_eq!(win.x0, 0.0);
        assert_eq!(win.kx, 4.0, "the finest power of two whose window holds the ring: {win:?}");
    }

    #[test]
    fn on_a_whole_torus_window_every_footprint_point_is_drawn_in_the_first_lap() {
        // Casters every 10 both ways round a 40 x 40 torus, footprints 12 wide: no gap either
        // way, so the window is the whole torus. Every point of each footprint, wrapped into
        // the window's first lap as the read wraps it, lies in one of the caster's drawn laps.
        let casters: Vec<_> = (0..4).flat_map(|i| (0..4).map(move |j| ([i as f32 * 10.0 + 3.0, 0.0, j as f32 * 10.0 + 7.0], 6.0))).collect();
        let win = SunWindow::over(&casters, [0.0, 1.0, 0.0], 40, 40, true).unwrap();
        assert_eq!((win.x0, win.z0), (0.0, 0.0), "{win:?}");
        let mut crossed = 0;
        for &(c, r) in &casters {
            let mut laps = Vec::new();
            win.laps(c, r, 40, 40, true, &mut laps);
            crossed += usize::from(laps.len() > 1);
            for t in 0..=24 {
                for u in 0..=24 {
                    let (px, pz) = (c[0] - r + t as f32 * 0.5, c[2] - r + u as f32 * 0.5);
                    let (rx, rz) = ((px - win.x0).rem_euclid(40.0) + win.x0, (pz - win.z0).rem_euclid(40.0) + win.z0);
                    let held = laps.iter().any(|&(sx, sz)| {
                        let (lo_x, lo_z) = (c[0] - r + sx, c[2] - r + sz);
                        rx >= lo_x - 1e-3 && rx <= lo_x + 2.0 * r + 1e-3 && rz >= lo_z - 1e-3 && rz <= lo_z + 2.0 * r + 1e-3
                    });
                    assert!(held, "caster {c:?}: footprint point ({px}, {pz}) read at ({rx}, {rz}) is in none of {laps:?}");
                }
            }
        }
        assert!(crossed > 0, "fixture: some footprint crosses the window's end");
    }
}
