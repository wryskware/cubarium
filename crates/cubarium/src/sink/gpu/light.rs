//! The lit tier's sky and canopy planes for `voxel.frag.wgsl` (package L,
//! `design/handoffs/presentation-plan-2026-09-24.md`).
//!
//! **The ecology's light model is the source of truth.** The picture may shade more
//! finely than the model's sky fan, never differently, so neither plane is a second
//! light model:
//!
//! * the **sky plane** matches the core's own [`VoxelView::sky_visibility`], baked on the
//!   GPU where possible, with CPU fallback and local re-bakes. Open cell `(x, y, z)` stores
//!   `sky_visibility(x, y − 1, z)`, the fan from the foot of the open cell: a top face
//!   (whose open cell is the one above it)
//!   reads exactly the model's number, and a wall reads the fan from the foot of the cell
//!   in front of it. It is a function of the terrain alone, so it is keyed on the terrain
//!   like the roof table and computed on a thread of its own ([`SkyWorker`]);
//! * the **canopy plane** is the flora model's foliage layers, attenuating straight down as
//!   the shade model applies them (`crates/cubarium-voxel-flora/src/step.rs`,
//!   `shade_layers_into`): each layer is a disc of `radius_v` cells about its stand's
//!   column at its own drawn cell, and lets `exp(−k · (1 − porosity) · stock / area)`
//!   through to anything under it. The live pack updates only columns whose discs moved
//!   ([`Canopy::update`]); the full pack rebuilds it ([`Canopy::build`]).
//!
//! And one that is not the model's, because the model has no emitters: the **glow
//! volume** ([`Glow`]), the local light of the parts the dossiers name as luminous. It is
//! built at a quarter of the world's resolution from the frame's emitter list, spread a
//! few cells through open terrain and stopped by solid terrain, and added to the ambient
//! before the shader snaps it to the ladder.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

use rayon::prelude::*;

use cubarium_gpu::voxel::{CANOPY_STEPS, GLOW_CELL};
use cubarium_voxel::edit_log::SkyCone;
use cubarium_voxel::{Config, Ledger, Material, VoxelView};
use cubarium_voxel_flora::FloraView;

#[inline]
fn quantise(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The sky plane of `material` into `out`, in the voxel texture's order
/// (`(z · height + y) · width + x`), over `threads` threads.
///
/// Every air cell gets its value; a solid cell is never an open cell and gets 0. A cell on
/// the floor row has no cell under it and takes its own top face's fan. A cell whose foot
/// is at or above the highest solid anywhere is open sky without asking: every ray in the
/// fan climbs, so none of them can meet a solid, and the answer is exactly 1.
#[cfg(test)]
pub(crate) fn sky_plane(config: &Config, material: &[Material], threads: usize, out: &mut [u8]) {
    sky_plane_until(config, material, threads, out, &AtomicBool::new(false));
}

/// The sky plane above, given up as soon as `cancel` is set: every thread looks at it before each
/// cell, so it stops within one cell's fan of being asked. Returns whether the plane is
/// whole (`false`: cancelled, and `out` is partly written).
pub(crate) fn sky_plane_until(
    config: &Config,
    material: &[Material],
    threads: usize,
    out: &mut [u8],
    cancel: &AtomicBool,
) -> bool {
    let (w, h, d) = (
        config.width as usize,
        config.height as usize,
        config.depth as usize,
    );
    assert_eq!(material.len(), w * h * d, "one material per voxel");
    assert_eq!(out.len(), w * h * d, "one sky byte per voxel");
    let ledger = Ledger::default();
    let view = VoxelView::of_terrain(config, material, &ledger);
    let top = material
        .iter()
        .enumerate()
        .filter(|(_, m)| m.is_solid())
        .map(|(i, _)| config.coords(i).1)
        .max();
    // Rows `y0..` of slab `z`, into `rows` (whole rows of that slab).
    let band = |z: u32, y0: usize, rows: &mut [u8]| -> bool {
        for (r, row) in rows.chunks_mut(w).enumerate() {
            let y = (y0 + r) as u32;
            for (x, cell) in row.iter_mut().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                if view.material_at(x as i64, y, z).is_solid() {
                    *cell = 0;
                    continue;
                }
                let foot = y.saturating_sub(1);
                *cell = if top.is_none_or(|t| foot >= t) {
                    255
                } else {
                    quantise(view.sky_visibility(x as i64, foot, z))
                };
            }
        }
        true
    };
    // The work is cut into bands of a few rows of one slab, and each thread takes the next
    // band left until none are: a slab's rows cost very differently (open sky above the
    // highest solid costs nothing), and whole slabs dealt out in turn left most threads
    // idle while the few with one slab more finished. The plane is the same either way.
    let threads = threads.max(1);
    let rows_per_band = SKY_BAND_ROWS.min(h.max(1));
    let mut bands: Vec<(u32, usize, &mut [u8])> = Vec::new();
    for (z, slab) in out.chunks_mut(w * h).enumerate() {
        for (b, rows) in slab.chunks_mut(w * rows_per_band).enumerate() {
            bands.push((z as u32, b * rows_per_band, rows));
        }
    }
    // Every plane of the process with this many threads shares one pool rather than each
    // spawning its own: a live world's edit and a preview's plane never take twice the
    // machine between them.
    sky_pool(threads).install(|| bands.into_par_iter().all(|(z, y0, rows)| band(z, y0, rows)))
}

/// The highest solid row of a terrain given as [`solid_bits`] (world order, so the row is the
/// index over a slab of `width · depth`), `None` with no solid at all.
fn top_row(config: &Config, solid: &[u64]) -> Option<u32> {
    let (i, word) = solid.iter().enumerate().rev().find(|(_, w)| **w != 0)?;
    let cell = i * 64 + 63 - word.leading_zeros() as usize;
    Some(config.coords(cell).1)
}

/// **The sky fan as whole-cell steps, for the GPU bake** (SKY-PLANES,
/// `cubarium_gpu::wgpu_backend::sky_bake`): what makes the GPU's plane the CPU's byte for byte.
///
/// [`VoxelView::sky_visibility`] marches ray `r` from the face's centre by `t = k · RAY_STEP`
/// in f64 and floors each sample: `⌊(x + ½) + dx·t⌋`, `⌊(y + 1) + dy·t⌋`, `⌊(z + ½) + dz·t⌋`.
/// For a given ray and step, each of those is the origin's own coordinate plus a whole number
/// that does not depend on the origin, unless a sum lands so close under a whole number that
/// its rounding depends on the origin's magnitude. That is checked here at every origin
/// coordinate the plane has (every `x`, face row and `z`), and where it fails for any of them
/// [`FanSteps::of`] is `None` and the plane is baked on the CPU. Each ray's steps stop at the
/// first one at which a ray from the floor row has left the top (every face's ray has left it by
/// then). A cell's byte is then the CPU's own sum of the escaping rays' weights, in the fan's
/// order, quantised: [`FanSteps::lut`] holds it for each of the `2^17` sets of escaping rays.
pub(crate) struct FanSteps {
    pub(crate) steps: Vec<[i32; 4]>,
    pub(crate) rays: [[u32; 4]; 17],
    pub(crate) lut: Vec<u32>,
}

impl FanSteps {
    pub(crate) fn of(config: &Config) -> Option<FanSteps> {
        use cubarium_voxel::world::{RAY_FAN, RAY_STEP};
        let (w, h, d) = (i64::from(config.width), i64::from(config.height), i64::from(config.depth));
        // `ray_escapes`'s own bound: a climbing ray never reaches it.
        let limit = 8 * h as u64 + 8 * d as u64 + 16;
        // The one offset of `⌊(c + half) + m⌋ − c` over `c` in `0..n`, if there is one.
        let offset = |half: f64, m: f64, n: i64| -> Option<i64> {
            let f = |c: i64| ((c as f64 + half) + m).floor() as i64 - c;
            let first = f(0);
            (1..n).all(|c| f(c) == first).then_some(first)
        };
        let mut steps = Vec::new();
        let mut rays = [[0u32; 4]; 17];
        for (r, &(dx, dy, dz, _)) in RAY_FAN.iter().enumerate() {
            let first = steps.len();
            let mut k = 1u64;
            loop {
                if k > limit {
                    return None;
                }
                let t = RAY_STEP * k as f64;
                let oy = offset(1.0, dy * t, h)?;
                steps.push([offset(0.5, dx * t, w)? as i32, oy as i32, offset(0.5, dz * t, d)? as i32, 0]);
                if oy >= h {
                    break;
                }
                k += 1;
            }
            rays[r] = [first as u32, (steps.len() - first) as u32, 0, 0];
        }
        let mut lut = vec![0u32; (1 << 17) / 4];
        for mask in 0..1u32 << 17 {
            let (mut total, mut open) = (0.0, 0.0);
            for (r, &(_, _, _, weight)) in RAY_FAN.iter().enumerate() {
                total += weight;
                if mask >> r & 1 != 0 {
                    open += weight;
                }
            }
            lut[(mask / 4) as usize] |= u32::from(quantise(open / total)) << (mask % 4 * 8);
        }
        Some(FanSteps { steps, rays, lut })
    }
}

/// The GPU's bake of the sky plane of `material` into `out` ([`FanSteps`]): `Ok(false)` when
/// cancelled, an error when this world's fan has no whole-cell steps or the device cannot take
/// the bake (the caller bakes on the CPU). `solid` is [`solid_bits`] of `material`.
fn gpu_plane(
    gpu: &cubarium_gpu::Gpu,
    baker: &cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake,
    config: &Config,
    solid: &[u64],
    out: &mut [u8],
    cancel: &AtomicBool,
) -> anyhow::Result<bool> {
    anyhow::ensure!(cfg!(target_endian = "little"), "the solid bits go up as little-endian words");
    let fan = fan_steps(config).ok_or_else(|| anyhow::anyhow!("this world's sky fan has no whole-cell steps"))?;
    let tables = cubarium_gpu::wgpu_backend::sky_bake::SkyBakeTables {
        steps: &fan.steps,
        rays: &fan.rays,
        lut: &fan.lut,
        wrap_z: config.wrap().wrap_z,
    };
    let words: &[u32] = bytemuck::cast_slice(solid);
    let n = config.cells();
    baker.bake(gpu, (config.width, config.height, config.depth), &words[..n.div_ceil(32)], top_row(config, solid), &tables, out, cancel)
}

/// [`FanSteps::of`] for this shape, kept for the next plane of it (the tables are a function of
/// the shape alone; a few tens of milliseconds to build at 512²).
pub(crate) fn fan_steps(config: &Config) -> Option<Arc<FanSteps>> {
    static KEPT: Mutex<Vec<(PlaneShape, Option<Arc<FanSteps>>)>> = Mutex::new(Vec::new());
    let dims = dims_of(config);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, f)) = kept.iter().find(|(d, _)| *d == dims) {
        return f.clone();
    }
    let f = FanSteps::of(config).map(Arc::new);
    if kept.len() >= 4 {
        kept.remove(0);
    }
    kept.push((dims, f.clone()));
    f
}

/// Whether whole sky planes are baked on the GPU where one is at hand: `CUBARIUM_SKY_BAKE=cpu`
/// keeps them on the CPU (the oracle).
fn gpu_bake_allowed() -> bool {
    std::env::var("CUBARIUM_SKY_BAKE").map_or(true, |v| v != "cpu")
}

/// Probe-only (`examples/sky_bake_capture.rs`): the sky plane of `material` baked on the GPU and
/// on the CPU over `threads` threads, and how far apart they are (`threads` 0: the GPU alone).
#[doc(hidden)]
pub struct SkyBakeCompare {
    pub gpu_ms: f64,
    pub cpu_ms: f64,
    /// The largest `|gpu − cpu|` of any byte, and how many bytes differ at all.
    pub max_diff: u8,
    pub off: usize,
    pub cells: usize,
}

#[doc(hidden)]
pub fn compare_sky_bakes(config: &Config, material: &[Material], threads: usize) -> anyhow::Result<SkyBakeCompare> {
    let gpu = super::voxel::warm::shared_gpu()?;
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu)?;
    let solid = solid_bits(material);
    let never = AtomicBool::new(false);
    let mut on_gpu = vec![0u8; material.len()];
    let at = std::time::Instant::now();
    anyhow::ensure!(gpu_plane(&gpu, &baker, config, &solid, &mut on_gpu, &never)?, "not cancelled");
    let gpu_ms = at.elapsed().as_secs_f64() * 1e3;
    if threads == 0 {
        // The GPU's time alone.
        return Ok(SkyBakeCompare { gpu_ms, cpu_ms: f64::NAN, max_diff: 0, off: usize::MAX, cells: material.len() });
    }
    let mut on_cpu = vec![0u8; material.len()];
    let at = std::time::Instant::now();
    sky_plane_until(config, material, threads, &mut on_cpu, &never);
    let cpu_ms = at.elapsed().as_secs_f64() * 1e3;
    let diffs = on_gpu.iter().zip(&on_cpu).map(|(a, b)| a.abs_diff(*b));
    let (max_diff, off) = diffs.fold((0, 0), |(m, n), d| (m.max(d), n + usize::from(d != 0)));
    Ok(SkyBakeCompare { gpu_ms, cpu_ms, max_diff, off, cells: material.len() })
}

/// **A sky plane re-baked only where an edit can change it** (SKY-BAKE-LOCAL): the plane of
/// terrain `old` ([`solid_bits`]) brought to the terrain `material`, every other cell kept.
///
/// A plane cell is a pure function of the terrain's solidity through its fan
/// ([`sky_plane_until`]), so it can change only when it flipped itself, or when a ray of its
/// fan samples a cell that flipped. The cells to look at are those of the flips' sky cone
/// ([`SkyCone`]: the faces whose sky a batch can change; plane cell `(x, y, z)` holds face
/// `(x, y − 1, z)`, and the floor row face 0 as well) plus the flipped cells themselves; of
/// those, a face whose rays sample no flipped cell ([`VoxelView::sky_rays_touch_in`]) keeps
/// its byte, and the rest cast their fan again. The open-sky shortcut above the highest solid
/// is exact (every ray of a face at or above it escapes, so its fan reads exactly 1), so a fill
/// that raises the top or a dig that lowers it changes no byte outside the cone: the shortcut is
/// taken against the new terrain's top, and what the old one gave is the same number.
///
/// `None` when a local bake would not pay ([`SKY_LOCAL_SHARE`]): the caller bakes whole.
pub(crate) struct LocalSky {
    cone: cubarium_voxel::edit_log::SkyCone,
    /// The boxes of [`SkyCone::of`] over the flips (`x0, x1, z0, z1, top row`), `x` unwrapped
    /// within a box: what the candidate faces are enumerated from.
    boxes: Vec<(i64, i64, i64, i64, u32)>,
    /// The flipped cells (`Config::index`, ascending) and their rows (ascending, unique).
    cells: Vec<u32>,
    rows: Vec<u32>,
    /// The flipped cells in plane order (`(z · height + y) · width + x`), ascending.
    texels: Vec<u32>,
}


/// **A local re-bake gives way to the whole bake when the flips' cone covers as many face slots
/// as the plane has cells** (a cost threshold, not a world number). Below that the local bake
/// visits fewer cells than the whole bake does, a face its rays leave untouched costs a walk of
/// its rays over the flipped rows only (well under its fan's march), and only the touched faces
/// march at all; at or above it the boxes (an overlap counted twice) cover the plane over, and
/// the touch tests are cost the whole bake does not pay. Also: more flips than an eighth of the
/// plane's cells (another terrain of the same shape, not an edit) go straight to the whole bake.
const SKY_LOCAL_SHARE: usize = 1;

impl LocalSky {
    /// The plan from terrain `old` to `new` (both [`solid_bits`] of `config`'s shape).
    pub(crate) fn plan(config: &Config, old: &[u64], new: &[u64]) -> Option<LocalSky> {
        use cubarium_voxel::edit_log::{Edit, chunk_of};
        let n = config.cells();
        if old.len() != new.len() || new.len() != n.div_ceil(64) {
            return None;
        }
        let flips: usize = old.iter().zip(new).map(|(a, b)| (a ^ b).count_ones() as usize).sum();
        if flips * 8 > n {
            return None;
        }
        let mut cells = Vec::with_capacity(flips);
        for (i, (a, b)) in old.iter().zip(new).enumerate() {
            let mut d = a ^ b;
            while d != 0 {
                cells.push((i * 64 + d.trailing_zeros() as usize) as u32);
                d &= d - 1;
            }
        }
        // Chunk order, cell order within a chunk: the order a batch's edits come in, which
        // `SkyCone::of` boxes by run.
        let mut edits: Vec<Edit> = cells
            .iter()
            .map(|&cell| Edit { cell, was: Material::Air, now: Material::Air, version: 0 })
            .collect();
        edits.sort_unstable_by_key(|e| (chunk_of(config, e.cell as usize), e.cell));
        let cone = SkyCone::of(config, &edits);
        if cone.volume() > n * SKY_LOCAL_SHARE {
            return None;
        }
        let mut boxes: Vec<(i64, i64, i64, i64, u32)> = Vec::new();
        let mut last = None;
        for e in &edits {
            let chunk = chunk_of(config, e.cell as usize);
            let (x, y, z) = config.coords(e.cell as usize);
            let (x, z) = (i64::from(x), i64::from(z));
            match boxes.last_mut() {
                Some(b) if last == Some(chunk) => *b = (b.0.min(x), b.1.max(x), b.2.min(z), b.3.max(z), b.4.max(y)),
                _ => boxes.push((x, x, z, z, y)),
            }
            last = Some(chunk);
        }
        let slab = config.width * config.depth;
        let mut rows: Vec<u32> = cells.iter().map(|&i| i / slab).collect();
        rows.dedup();
        let (w, h) = (config.width, config.height);
        let mut texels: Vec<u32> = cells
            .iter()
            .map(|&i| {
                let (x, y, z) = config.coords(i as usize);
                (z * h + y) * w + x
            })
            .collect();
        texels.sort_unstable();
        Some(LocalSky { cone, boxes, cells, rows, texels })
    }

    /// The faces the flips can reach on face row `fy` of slab `z`: marks `mask[x]` for each.
    fn reach(&self, config: &Config, fy: u32, z: u32, mask: &mut [bool]) -> bool {
        let (w, d) = (i64::from(config.width), i64::from(config.depth));
        let mut any = false;
        for b in &self.boxes {
            if fy >= b.4 {
                continue;
            }
            let r = cubarium_voxel::edit_log::sky_reach(b.4 - fy);
            // WRAP-RENDER: on a torus the cone's rows wrap round the depth (a ring's are clipped).
            let in_rows = if config.wrap().wrap_z {
                2 * r + b.3 - b.2 + 1 >= d || (i64::from(z) - (b.2 - r)).rem_euclid(d) <= b.3 - b.2 + 2 * r
            } else {
                ((b.2 - r).max(0)..=(b.3 + r).min(d - 1)).contains(&i64::from(z))
            };
            if !in_rows {
                continue;
            }
            let xs = (b.1 - b.0 + 1 + 2 * r).min(w);
            let x0 = if xs == w { 0 } else { b.0 - r };
            for x in x0..x0 + xs {
                mask[x.rem_euclid(w) as usize] = true;
            }
            any = true;
        }
        any
    }

    /// Re-bake into `out`, which holds the plane of the old terrain on entry and the plane of
    /// `material` on return: how many cells cast their fan again (`None`: cancelled, `out`
    /// partly brought over). The cells are cut into the whole bake's bands, a row with nothing
    /// to look at skipped; the plane is the same whatever the thread count.
    pub(crate) fn bake(&self, config: &Config, material: &[Material], threads: usize, out: &mut [u8], cancel: &AtomicBool) -> Option<usize> {
        let (w, h, d) = (config.width as usize, config.height as usize, config.depth as usize);
        assert_eq!(material.len(), w * h * d, "one material per voxel");
        assert_eq!(out.len(), w * h * d, "one sky byte per voxel");
        let ledger = Ledger::default();
        let view = VoxelView::of_terrain(config, material, &ledger);
        let top = top_row(config, &solid_bits(material));
        let rows_per_band = SKY_BAND_ROWS.min(h.max(1));
        let cast = std::sync::atomic::AtomicUsize::new(0);
        let band = |z: u32, y0: usize, rows: &mut [u8]| -> bool {
            let mut mask = vec![false; w];
            let mut fans = 0;
            for (r, row) in rows.chunks_mut(w).enumerate() {
                let y = (y0 + r) as u32;
                let foot = y.saturating_sub(1);
                mask.fill(false);
                let reached = self.reach(config, foot, z, &mut mask);
                // The flipped cells of this row cast whatever the cone says.
                let at = (z as usize * h + y as usize) * w;
                let lo = self.texels.partition_point(|&t| (t as usize) < at);
                let hi = self.texels.partition_point(|&t| (t as usize) < at + w);
                let flipped = &self.texels[lo..hi];
                if !reached && flipped.is_empty() {
                    continue;
                }
                for &t in flipped {
                    mask[t as usize - at] = true;
                }
                for (x, cell) in row.iter_mut().enumerate() {
                    if !mask[x] {
                        continue;
                    }
                    if cancel.load(Ordering::Relaxed) {
                        return false;
                    }
                    let xi = x as i64;
                    if view.material_at(xi, y, z).is_solid() {
                        *cell = 0;
                        continue;
                    }
                    let own = flipped.binary_search(&((at + x) as u32)).is_ok();
                    if !own && !(self.cone.contains(xi, foot, z) && view.sky_rays_touch_in(xi, foot, z, &self.cells, &self.rows, Some(&self.cone))) {
                        continue;
                    }
                    *cell = if top.is_none_or(|t| foot >= t) {
                        255
                    } else {
                        fans += 1;
                        quantise(view.sky_visibility(xi, foot, z))
                    };
                }
            }
            cast.fetch_add(fans, Ordering::Relaxed);
            true
        };
        let mut bands: Vec<(u32, usize, &mut [u8])> = Vec::new();
        for (z, slab) in out.chunks_mut(w * h).enumerate() {
            for (b, rows) in slab.chunks_mut(w * rows_per_band).enumerate() {
                bands.push((z as u32, b * rows_per_band, rows));
            }
        }
        let whole = sky_pool(threads.max(1)).install(|| bands.into_par_iter().all(|(z, y0, rows)| band(z, y0, rows)));
        whole.then(|| cast.load(Ordering::Relaxed))
    }
}

fn sky_pool(threads: usize) -> Arc<rayon::ThreadPool> {
    static POOLS: Mutex<Vec<(usize, Arc<rayon::ThreadPool>)>> = Mutex::new(Vec::new());
    let threads = threads.max(1);
    let mut pools = POOLS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, pool)) = pools.iter().find(|(n, _)| *n == threads) {
        return pool.clone();
    }
    let pool = Arc::new(rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("cubarium-sky-{i}"))
        .build().expect("the shared sky pool"));
    pools.push((threads, pool.clone()));
    pool
}

/// Rows in one band of the sky plane's work ([`sky_plane_until`]).
const SKY_BAND_ROWS: usize = 8;

/// **Previews' sky planes are baked one at a time, first asked first baked**
/// ([`SkyWorker::preview`]). Planes baked together share the cores, so all of them land
/// late together; in turn, the first card is lit in one plane's time.
static PLANE_TURNS: PlaneTurns = PlaneTurns {
    queue: Mutex::new(VecDeque::new()),
    moved: std::sync::Condvar::new(),
    next: std::sync::atomic::AtomicU64::new(0),
};

struct PlaneTurns {
    /// Tickets waiting, the one baking at the front.
    queue: Mutex<VecDeque<u64>>,
    moved: std::sync::Condvar,
    next: std::sync::atomic::AtomicU64,
}

/// A turn from [`PlaneTurns::take`]; dropping it hands the turn on.
struct PlaneTurn(u64);

impl PlaneTurns {
    /// Wait for the front of the queue; `None` once `cancel` is set (looked at every 10 ms
    /// at least: a dropped renderer joins this thread).
    fn take(&'static self, cancel: &AtomicBool) -> Option<PlaneTurn> {
        let ticket = self.next.fetch_add(1, Ordering::Relaxed);
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back(ticket);
        loop {
            if cancel.load(Ordering::Relaxed) {
                q.retain(|&t| t != ticket);
                drop(q);
                self.moved.notify_all();
                return None;
            }
            if q.front() == Some(&ticket) {
                return Some(PlaneTurn(ticket));
            }
            q = self.moved.wait_timeout(q, Duration::from_millis(10)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// Test-only: hold the previews' plane queue as a plane being baked would; every preview's
/// plane waits behind the turn until it is dropped.
#[cfg(test)]
pub(crate) fn hold_plane_turns() -> impl Sized + Send {
    PLANE_TURNS.take(&AtomicBool::new(false)).expect("a turn")
}

/// Test-only: the tests that hold or watch the process's preview queues
/// ([`PLANE_TURNS`], the still-world stagers' turns) take this first, so no two of them
/// run into each other in one test process.
#[cfg(test)]
pub(crate) fn preview_queues() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for PlaneTurn {
    fn drop(&mut self) {
        let mut q = PLANE_TURNS.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.retain(|&t| t != self.0);
        drop(q);
        PLANE_TURNS.moved.notify_all();
    }
}

/// Sky planes already computed, kept for a terrain that comes back: a candidate's thumbnail,
/// then the same candidate opened large, then the world founded on it, each open a renderer
/// of their own over the same terrain. The plane is a function of the world's shape and which
/// voxels are solid alone ([`sky_plane_until`]), so that is the key, compared exactly. The
/// newest few are kept ([`PLANE_CACHE_BYTES`]).
static PLANES: Mutex<VecDeque<KnownPlane>> = Mutex::new(VecDeque::new());
/// At most this many bytes of planes are kept (a wide world's plane is about 8 MB).
const PLANE_CACHE_BYTES: usize = 64 << 20;

struct KnownPlane {
    dims: PlaneShape,
    solid: Vec<u64>,
    plane: Arc<Vec<u8>>,
}

/// What a sky plane depends on: one bit per voxel, solid or not.
fn solid_bits(material: &[Material]) -> Vec<u64> {
    let mut bits = vec![0u64; material.len().div_ceil(64)];
    for (i, m) in material.iter().enumerate() {
        if m.is_solid() {
            bits[i / 64] |= 1 << (i % 64);
        }
    }
    bits
}

/// A world's shape as far as its sky plane goes: width, height, depth and, WRAP-RENDER,
/// whether it wraps in z (a torus's rays wrap round the depth, a ring's leave through it).
type PlaneShape = (u32, u32, u32, bool);

fn dims_of(c: &Config) -> PlaneShape {
    (c.width, c.height, c.depth, c.wrap().wrap_z)
}

/// The sky plane of a terrain computed before, if it is still kept.
fn known_plane(dims: PlaneShape, solid: &[u64]) -> Option<Arc<Vec<u8>>> {
    let mut known = PLANES.lock().unwrap_or_else(|e| e.into_inner());
    let at = known.iter().position(|k| k.dims == dims && k.solid == solid)?;
    // The newest at the back.
    let k = known.remove(at)?;
    let plane = k.plane.clone();
    known.push_back(k);
    Some(plane)
}

/// Keep a whole sky plane for its terrain, dropping the oldest past [`PLANE_CACHE_BYTES`].
fn keep_plane(dims: PlaneShape, solid: Vec<u64>, plane: Arc<Vec<u8>>) {
    let mut known = PLANES.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|k| !(k.dims == dims && k.solid == solid));
    known.push_back(KnownPlane { dims, solid, plane });
    let bytes = |k: &KnownPlane| k.plane.len() + 8 * k.solid.len();
    while known.len() > 1 && known.iter().map(bytes).sum::<usize>() > PLANE_CACHE_BYTES {
        known.pop_front();
    }
}

/// The sky plane, computed off the loop thread.
///
/// The packer submits the terrain whenever it moves and polls for the plane each pack; a
/// newer submission supersedes an older one still waiting, and a finished plane for a
/// terrain that has since moved is thrown away by its id.
///
/// Dropping the worker cancels the plane it is computing ([`sky_plane_until`]) and joins
/// its thread, so none of its threads outlives it: the Godot extension's library is
/// unloaded at exit, and a thread still running its code then faults.
pub(crate) struct SkyWorker {
    /// `None` once the worker is dropping: the thread's `recv` then fails and it ends.
    jobs: Option<Sender<(u64, Config, Vec<Material>)>>,
    done: Receiver<(u64, Vec<u8>)>,
    /// DIG-512: the terrain buffers of jobs the thread has finished with, handed back so the
    /// next submit copies into memory already mapped (a 512² world's terrain is 33.5 MB;
    /// a fresh buffer's page faults doubled the copy on the pack's thread).
    recycled: Receiver<Vec<Material>>,
    /// A plane [`SkyWorker::wait`] saw finish, kept for the next poll.
    landed: Option<(u64, Vec<u8>)>,
    /// Set on drop: the plane being computed is given up.
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// The threads its planes are baked on.
    #[cfg_attr(not(test), allow(dead_code))]
    threads: usize,
}

impl SkyWorker {
    /// A live world's worker: its plane on every core the process may use but one, which
    /// the loop keeps. It runs once at start-up and again only when the terrain is edited.
    pub(crate) fn spawn() -> SkyWorker {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .saturating_sub(1)
            .max(1);
        SkyWorker::with_threads(threads, false)
    }

    /// [`SkyWorker::spawn`] baking whole planes on `gpu` (SKY-PLANES: seconds where the CPU
    /// takes minutes at 512²), on the CPU where it cannot, in dispatches of at most `cell_steps`
    /// loop steps (`[light] sky_bake_cell_steps`).
    pub(crate) fn spawn_on(gpu: Arc<cubarium_gpu::Gpu>, cell_steps: u64) -> SkyWorker {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .saturating_sub(1)
            .max(1);
        SkyWorker::with_bake(threads, false, Some(gpu), cell_steps)
    }

    /// [`SkyWorker::preview`] baking whole planes on `gpu`, as [`SkyWorker::spawn_on`].
    pub(crate) fn preview_on(gpu: Arc<cubarium_gpu::Gpu>, cell_steps: u64) -> SkyWorker {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .saturating_sub(1)
            .max(1);
        SkyWorker::with_bake(threads, true, Some(gpu), cell_steps)
    }

    /// A still world's worker (a new-world preview): its plane waits its turn behind the
    /// other previews' ([`PLANE_TURNS`]), so one plane is baked at a time, on the cores a
    /// live world's would take: a batch of thumbnails takes no more of the machine than one
    /// plane does, and the first asked is lit first instead of all of them late together.
    #[cfg(test)]
    pub(crate) fn preview() -> SkyWorker {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .saturating_sub(1)
            .max(1);
        SkyWorker::with_threads(threads, true)
    }

    /// **RENDER-FEED: no worker** (RF-SWITCH): a hosted world whose sky the GPU world bakes
    /// resident (`world_feed::SkyResident`) reads no plane back. No thread, nothing ever lands.
    pub(crate) fn none() -> SkyWorker {
        let (_, done) = mpsc::channel();
        let (_, recycled) = mpsc::channel();
        SkyWorker {
            jobs: None,
            done,
            recycled,
            landed: None,
            cancel: Arc::new(AtomicBool::new(false)),
            thread: None,
            threads: 0,
        }
    }

    fn with_threads(threads: usize, queued: bool) -> SkyWorker {
        SkyWorker::with(threads, queued, None)
    }

    /// A worker on `threads` CPU threads; with `gpu`, its whole bakes go to the GPU first
    /// ([`gpu_plane`]), and to the CPU when that fails (then for good, if the pipeline could not
    /// be built, or once the device is lost or faulted). Local re-bakes stay on the CPU: they
    /// cost milliseconds.
    pub(crate) fn with(threads: usize, queued: bool, gpu: Option<Arc<cubarium_gpu::Gpu>>) -> SkyWorker {
        SkyWorker::with_bake(threads, queued, gpu, cubarium_gpu::wgpu_backend::sky_bake::CELL_STEPS_DEFAULT)
    }

    /// [`SkyWorker::with`], its GPU bakes in dispatches of at most `cell_steps` loop steps.
    fn with_bake(threads: usize, queued: bool, gpu: Option<Arc<cubarium_gpu::Gpu>>, cell_steps: u64) -> SkyWorker {
        let mut gpu = gpu.filter(|_| gpu_bake_allowed());
        let (jobs, inbox) = mpsc::channel::<(u64, Config, Vec<Material>)>();
        let (outbox, done) = mpsc::channel();
        let (give_back, recycled) = mpsc::channel::<Vec<Material>>();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("cubarium-sky".into())
            .spawn(move || {
                // The last plane this worker handed out and the terrain it is of: what the next
                // terrain's plane is re-baked from where only an edit stands between them
                // ([`LocalSky`]). Jobs are taken one at a time and every plane handed out is
                // whole for its own terrain, so edits that came while a plane was baking are
                // the next job's difference from it: a plane never mixes two terrains.
                let mut last: Option<(PlaneShape, Vec<u64>, Vec<u8>)> = None;
                let mut baker: Option<cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake> = None;
                while let Ok(mut job) = inbox.recv() {
                    while let Ok(newer) = inbox.try_recv() {
                        job = newer;
                    }
                    let (id, config, material) = job;
                    let started = std::time::Instant::now();
                    let (dims, solid) = (dims_of(&config), solid_bits(&material));
                    let mut how = String::from("cached");
                    let mut waited = 0.0;
                    let local = match &last {
                        Some((d, old, _)) if *d == dims && *old == solid => None,
                        Some((d, old, _)) if *d == dims => LocalSky::plan(&config, old, &solid),
                        _ => None,
                    };
                    let unchanged = last.as_ref().is_some_and(|(d, old, _)| *d == dims && *old == solid);
                    let plane = if unchanged {
                        how = "unchanged".into();
                        last.as_ref().map(|l| l.2.clone()).unwrap_or_default()
                    } else if let Some(local) = local {
                        let mut plane = last.take().map(|l| l.2).unwrap_or_default();
                        let Some(cast) = local.bake(&config, &material, threads, &mut plane, &stop) else { break };
                        how = format!("re-baked locally ({} flips, {cast} fans cast)", local.cells.len());
                        plane
                    } else {
                        let turn = if queued && known_plane(dims, &solid).is_none() {
                            let Some(turn) = PLANE_TURNS.take(&stop) else { break };
                            waited = started.elapsed().as_secs_f64() * 1e3;
                            Some(turn)
                        } else {
                            None
                        };
                        // Looked up again after a turn: another preview of the same terrain (a
                        // card, then that card opened large) may have baked it meanwhile.
                        let plane = match known_plane(dims, &solid) {
                            Some(known) => known.as_ref().clone(),
                            None => {
                                let mut plane = vec![0u8; material.len()];
                                let mut on_gpu = false;
                                if let Some(g) = &gpu
                                    && baker.is_none()
                                {
                                    match cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(g) {
                                        Ok(b) => baker = Some(b.with_cell_steps(cell_steps)),
                                        Err(e) => {
                                            eprintln!("cubarium voxel: no GPU sky bake, the sky plane bakes on the CPU: {e:#}");
                                            gpu = None;
                                        }
                                    }
                                }
                                if let (Some(g), Some(b)) = (&gpu, &baker) {
                                    match gpu_plane(g, b, &config, &solid, &mut plane, &stop) {
                                        Ok(true) => on_gpu = true,
                                        Ok(false) => break,
                                        Err(e) => {
                                            eprintln!("cubarium voxel: the GPU sky bake failed, this plane bakes on the CPU: {e:#}");
                                            // SKY-BAKE-BOUND: a device that timed out or was
                                            // lost gets no more bakes (no retries).
                                            if g.check_alive().is_err() {
                                                eprintln!("cubarium voxel: the GPU's device is lost or faulted, every sky plane from now on bakes on the CPU");
                                                gpu = None;
                                                baker = None;
                                            }
                                        }
                                    }
                                }
                                how = if on_gpu { "baked on the GPU" } else { "baked" }.into();
                                if !on_gpu && !sky_plane_until(&config, &material, threads, &mut plane, &stop) {
                                    break;
                                }
                                // Whole bakes alone are kept for a terrain that comes back (a
                                // preview's): a live world's every edit would push them out.
                                keep_plane(dims, solid.clone(), Arc::new(plane.clone()));
                                plane
                            }
                        };
                        drop(turn);
                        plane
                    };
                    super::pack_timer::render_timing(format_args!(
                        "sky plane {}x{}x{} on {threads} threads: {how}, {:.0} ms after {waited:.0} ms waiting its turn",
                        config.width, config.height, config.depth,
                        started.elapsed().as_secs_f64() * 1e3 - waited,
                    ));
                    last = Some((dims, solid, plane.clone()));
                    let _ = give_back.send(material);
                    if outbox.send((id, plane)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawning the sky plane's thread");
        SkyWorker {
            jobs: Some(jobs),
            done,
            recycled,
            landed: None,
            cancel,
            thread: Some(thread),
            threads,
        }
    }

    /// Compute the sky plane of this terrain, under `id`.
    pub(crate) fn submit(&self, id: u64, config: &Config, material: &[Material]) {
        // A worker that has gone away leaves the plane as it was; nothing else breaks.
        if let Some(jobs) = &self.jobs {
            let mut buf = Vec::new();
            while let Ok(back) = self.recycled.try_recv() {
                if back.capacity() > buf.capacity() {
                    buf = back;
                }
            }
            buf.clear();
            buf.extend_from_slice(material);
            let _ = jobs.send((id, config.clone(), buf));
        }
    }

    /// The newest plane finished since the last poll, with its id.
    pub(crate) fn poll(&mut self) -> Option<(u64, Vec<u8>)> {
        let mut newest = self.landed.take();
        while let Ok(done) = self.done.try_recv() {
            newest = Some(done);
        }
        newest
    }

    /// Wait up to `timeout` for a plane to finish, without taking it: whether one has
    /// since the last poll (the next [`SkyWorker::poll`] returns it). A still world's stager
    /// waits here instead of packing the world again and again to poll.
    pub(crate) fn wait(&mut self, timeout: Duration) -> bool {
        if self.landed.is_some() {
            return true;
        }
        match self.done.recv_timeout(timeout) {
            Ok(done) => {
                self.landed = Some(done);
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            // The thread has ended (its drop is under way): nothing will come, but a caller
            // waiting in a loop still waits its `timeout`, never spins.
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::park_timeout(timeout);
                false
            }
        }
    }
}

impl Drop for SkyWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.jobs = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A fraction in `0..=1` as a nibble.
#[inline]
fn nibble(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 15.0).round() as u8
}

/// The step each foliage layer's transmission is rounded to before the canopy uses it:
/// 1/1024, four times finer than the plane's 8-bit step, in the full pack and the
/// change-only pack alike. A layer whose stock creeps between two steps then leaves the
/// canopy as it was, so a tick whose rounded transmissions did not move recomputes no
/// column. Its visible effect is at most a one-step shift of a plane byte or a nibble at
/// the moment it would round anyway.
pub(crate) const TRANSMISSION_STEP: f64 = 1.0 / 1024.0;

/// One foliage layer's disc as [`Canopy`] keeps it: the stand's column, the disc's reach
/// and radius squared, its drawn cell, and what it lets through.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Disc {
    x: i64,
    z: i64,
    reach: i64,
    r2: f64,
    cell: i64,
    t: f32,
}

/// One foliage step over a column: the drawn cell of the layer's disc and what it lets
/// through.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Step {
    cell: u16,
    t: f32,
}

/// The canopy plane: per column, the foliage layers over it as up to [`CANOPY_STEPS`]
/// steps, highest first, each carrying the product of its own transmission and every one
/// above it.
///
/// A face of a voxel at height `y` is under a layer when the layer's disc is drawn in a
/// cell above `y`: the ground and the trunk under a crown, and never the crown's own cells
/// (the shader's `canopyAt`). A column under more than [`CANOPY_STEPS`] distinct layers
/// merges its two lowest into the lower one's cell, which keeps the product — and so the
/// ground under all of them — exact and lets only a face between those two layers see
/// through the upper one.
///
/// Built whole every tick ([`Canopy::build`]) or only where a stand's discs moved
/// ([`Canopy::update`]): a column is recomputed from every disc over it, in stand order,
/// so the two agree to the bit.
pub(crate) struct Canopy {
    width: u32,
    depth: u32,
    /// WRAP-RENDER: the world wraps in z too (a torus): a disc's rows wrap round the depth.
    wrap_z: bool,
    steps: Vec<[Step; CANOPY_STEPS + 1]>,
    count: Vec<u8>,
    /// Every stand's foliage discs, by slot, and each stand's slot by its index in
    /// `FloraView::stands`: what [`Canopy::plant_byte`] divides a stand's own shade out
    /// with. The full build's slot is the index.
    discs: Vec<Vec<Disc>>,
    slot_of: Vec<u32>,
    /// Crown cells drawn in each column, `z · width + x` ([`Canopy::count_crowns`]), and
    /// the pass nibble they share, worked out once per column that has any.
    crowns: Vec<u16>,
    pass: Vec<u8>,
    /// The change-only update's state.
    inc: CanopyInc,
}

/// What [`Canopy::update`] keeps between ticks.
#[derive(Default)]
struct CanopyInc {
    by_id: rustc_hash::FxHashMap<u64, u32>,
    seen: Vec<u64>,
    k_of: Vec<u32>,
    free: Vec<u32>,
    tick: u64,
    /// Per column, the slots whose discs reach it; per slot, the columns its discs reach.
    cover: Vec<Vec<u32>>,
    foot: Vec<Vec<u32>>,
    dirty: Vec<u32>,
    marked: Vec<bool>,
    scratch: Vec<Disc>,
    started: bool,
    /// RB-PACK: each index's slot at the last update, for a stand whose value has not moved
    /// ([`Canopy::update`]'s `same`).
    slot_at: Vec<u32>,
    /// Whether the last update wrote a byte that moved.
    wrote: bool,
    /// The stands' rebuild `same` was relative to at the last update.
    same_seq: Option<u64>,
}

impl Canopy {
    /// WRAP-RENDER: this canopy's discs wrap round the depth (a torus) or are clipped at it.
    pub(crate) fn wrapping_z(mut self, wrap_z: bool) -> Canopy {
        self.wrap_z = wrap_z;
        self
    }

    pub(crate) fn new(width: u32, depth: u32) -> Canopy {
        let n = width as usize * depth as usize;
        Canopy {
            width,
            depth,
            wrap_z: false,
            steps: vec![[Step::default(); CANOPY_STEPS + 1]; n],
            count: vec![0; n],
            discs: Vec::new(),
            slot_of: Vec::new(),
            crowns: vec![0; n],
            pass: vec![0; n],
            inc: CanopyInc::default(),
        }
    }

    /// One stand's foliage discs, each layer's transmission rounded to
    /// [`TRANSMISSION_STEP`].
    fn stand_discs(flora: FloraView<'_>, stand: &cubarium_voxel_flora::Stand, out: &mut Vec<Disc>) {
        out.clear();
        for layer in flora.layers(stand) {
            let t = (-layer.optical_depth).exp();
            let t = (t / TRANSMISSION_STEP).round() * TRANSMISSION_STEP;
            if t.is_nan() || t >= 1.0 || layer.cell <= 0 {
                continue;
            }
            let r = layer.radius_v.max(0.0);
            out.push(Disc {
                x: i64::from(stand.site.x),
                z: i64::from(stand.site.z),
                reach: r.floor() as i64,
                // Only whole squared offsets are ever compared with it, so its floor
                // reaches exactly the cells `r²` does, and moves only when they do.
                r2: (r * r).floor(),
                cell: i64::from(layer.cell.min(i64::from(u16::MAX)) as u16),
                t: t as f32,
            });
        }
    }

    /// Every column a disc reaches, with each `(dx, dz)` that lands on it, in the full
    /// build's order.
    fn each_column(width: u32, depth: u32, wrap_z: bool, disc: &Disc, mut f: impl FnMut(usize)) {
        let (w, d) = (i64::from(width), i64::from(depth));
        for dz in -disc.reach..=disc.reach {
            let mut z = disc.z + dz;
            if wrap_z {
                z = z.rem_euclid(d);
            } else if z < 0 || z >= d {
                continue;
            }
            for dx in -disc.reach..=disc.reach {
                if ((dx * dx + dz * dz) as f64) > disc.r2 {
                    continue;
                }
                let x = (disc.x + dx).rem_euclid(w);
                f((z * w + x) as usize);
            }
        }
    }

    /// How many of a disc's `(dx, dz)` land on column `col` ([`Canopy::each_column`]'s
    /// count of it): one, or more only for a disc wider than the ring. RB-PACK-2: across the
    /// `z` seam too when the world wraps in `z`, as `each_column` lands them (a disc by the
    /// seam reached columns past it in the full build and in the footprints, but its
    /// change-only recount found it 0 times there: the World 5 oracle's canopy mismatch).
    fn hits(width: u32, depth: u32, wrap_z: bool, disc: &Disc, col: usize) -> usize {
        let (w, d) = (i64::from(width), i64::from(depth));
        let (x, z) = ((col as i64) % w, (col as i64) / w);
        let count_dx = |dz: i64| {
            // The smallest dx ≥ −reach with disc.x + dx ≡ x (mod w), then every w on.
            let mut dx = -disc.reach + (x - disc.x + disc.reach).rem_euclid(w);
            let mut n = 0;
            while dx <= disc.reach {
                if ((dx * dx + dz * dz) as f64) <= disc.r2 {
                    n += 1;
                }
                dx += w;
            }
            n
        };
        if !wrap_z || d <= 0 {
            let dz = z - disc.z;
            return if dz.abs() > disc.reach { 0 } else { count_dx(dz) };
        }
        // The smallest dz ≥ −reach with disc.z + dz ≡ z (mod d), then every d on.
        let mut dz = -disc.reach + (z - disc.z + disc.reach).rem_euclid(d);
        let mut n = 0;
        while dz <= disc.reach {
            n += count_dx(dz);
            dz += d;
        }
        n
    }

    /// Rebuild from `flora`'s foliage layers and write the plane into `out`
    /// ([`cubarium_gpu::voxel::VoxelStaging::canopy`]'s layout).
    pub(crate) fn build(&mut self, flora: FloraView<'_>, out: &mut [u8]) {
        self.count.fill(0);
        self.slot_of.clear();
        self.discs.resize_with(flora.stands.len().max(self.discs.len()), Vec::new);
        let mut scratch = std::mem::take(&mut self.inc.scratch);
        for (k, stand) in flora.stands.iter().enumerate() {
            Canopy::stand_discs(flora, stand, &mut scratch);
            self.slot_of.push(k as u32);
            let (w, d, wz) = (self.width, self.depth, self.wrap_z);
            for disc in &scratch {
                let (cell, t) = (disc.cell as u16, disc.t);
                Canopy::each_column(w, d, wz, disc, |col| self.add(col, cell, t));
            }
            self.discs[k].clone_from(&scratch);
        }
        self.inc.scratch = scratch;
        self.write(out);
    }

    /// The change-only build: each stand's rounded discs against last tick's, and every
    /// column a moved disc reaches (before or after) recomputed and written into `out`.
    /// Returns those columns, `z · width + x`. The first call builds every column.
    ///
    /// RB-PACK: `same`, when given, says per index whether the stand there is the same value
    /// as at the last update (and the flora config the same): its discs, a function of the
    /// two ([`Canopy::stand_discs`]), are then the ones it has, and are not worked out again.
    /// [`Canopy::wrote`] says whether a byte of `out` moved.
    pub(crate) fn update(&mut self, flora: FloraView<'_>, out: &mut [u8], same: Option<(u64, &[bool])>) -> &[u32] {
        let n = self.count.len();
        let mut inc = std::mem::take(&mut self.inc);
        inc.dirty.clear();
        if !inc.started {
            inc = CanopyInc {
                cover: vec![Vec::new(); n],
                marked: vec![false; n],
                started: true,
                ..CanopyInc::default()
            };
            self.discs.clear();
            self.count.fill(0);
            for col in 0..n {
                inc.marked[col] = true;
                inc.dirty.push(col as u32);
            }
        }
        inc.tick += 1;
        self.slot_of.clear();
        let mut scratch = std::mem::take(&mut inc.scratch);
        let prev_at = std::mem::take(&mut inc.slot_at);
        let mut slot_at = Vec::with_capacity(flora.stands.len());
        // `same` holds against the rebuild before it: the one this canopy last saw.
        let seq = same.map(|s| s.0);
        let same = same.filter(|s| inc.same_seq.is_some_and(|q| q + 1 == s.0)).map(|s| s.1);
        inc.same_seq = seq;
        for (k, stand) in flora.stands.iter().enumerate() {
            if let Some(&slot) = prev_at.get(k).filter(|_| same.is_some_and(|s| s.get(k) == Some(&true))) {
                let si = slot as usize;
                inc.seen[si] = inc.tick;
                inc.k_of[si] = k as u32;
                self.slot_of.push(slot);
                slot_at.push(slot);
                continue;
            }
            let slot = match inc.by_id.get(&stand.id) {
                Some(&s) => s,
                None => {
                    let s = inc.free.pop().unwrap_or_else(|| {
                        self.discs.push(Vec::new());
                        inc.seen.push(0);
                        inc.k_of.push(0);
                        inc.foot.push(Vec::new());
                        (self.discs.len() - 1) as u32
                    });
                    inc.by_id.insert(stand.id, s);
                    s
                }
            };
            let si = slot as usize;
            inc.seen[si] = inc.tick;
            inc.k_of[si] = k as u32;
            self.slot_of.push(slot);
            slot_at.push(slot);
            Canopy::stand_discs(flora, stand, &mut scratch);
            if scratch != self.discs[si] {
                self.move_discs(&mut inc, slot, &scratch);
            }
        }
        inc.slot_at = slot_at;
        inc.scratch = scratch;
        let gone: Vec<(u64, u32)> = inc
            .by_id
            .iter()
            .filter(|(_, s)| inc.seen[**s as usize] != inc.tick)
            .map(|(&id, &s)| (id, s))
            .collect();
        for (id, slot) in gone {
            inc.by_id.remove(&id);
            self.move_discs(&mut inc, slot, &[]);
            inc.free.push(slot);
        }
        // Each moved column from every disc over it, in stand order.
        let mut slots: Vec<u32> = Vec::new();
        inc.wrote = false;
        for &col in &inc.dirty {
            let col = col as usize;
            inc.marked[col] = false;
            self.count[col] = 0;
            slots.clear();
            slots.extend_from_slice(&inc.cover[col]);
            slots.sort_unstable_by_key(|&s| inc.k_of[s as usize]);
            for &slot in &slots {
                for i in 0..self.discs[slot as usize].len() {
                    let disc = self.discs[slot as usize][i];
                    let (cell, t) = (disc.cell as u16, disc.t);
                    for _ in 0..Canopy::hits(self.width, self.depth, self.wrap_z, &disc, col) {
                        self.add(col, cell, t);
                    }
                }
            }
            inc.wrote |= self.write_column(col, out);
        }
        self.inc = inc;
        &self.inc.dirty
    }

    /// Whether the last [`Canopy::update`] moved a byte of its plane.
    pub(crate) fn wrote(&self) -> bool {
        self.inc.wrote
    }

    /// Give `slot` the discs `new`: its old and new columns are dirty.
    fn move_discs(&mut self, inc: &mut CanopyInc, slot: u32, new: &[Disc]) {
        let si = slot as usize;
        let old_foot = std::mem::take(&mut inc.foot[si]);
        for &col in &old_foot {
            inc.cover[col as usize].retain(|&s| s != slot);
            if !inc.marked[col as usize] {
                inc.marked[col as usize] = true;
                inc.dirty.push(col);
            }
        }
        let mut foot: Vec<u32> = Vec::new();
        for disc in new {
            Canopy::each_column(self.width, self.depth, self.wrap_z, disc, |col| foot.push(col as u32));
        }
        foot.sort_unstable();
        foot.dedup();
        for &col in &foot {
            inc.cover[col as usize].push(slot);
            if !inc.marked[col as usize] {
                inc.marked[col as usize] = true;
                inc.dirty.push(col);
            }
        }
        inc.foot[si] = foot;
        self.discs[si].clear();
        self.discs[si].extend_from_slice(new);
    }

    /// Recount the crown cells of these columns from `crowns_in` (column `(x, z)`'s crown
    /// cells) and work their pass nibbles out again: the change-only
    /// [`Canopy::count_crowns`].
    pub(crate) fn recount(&mut self, cols: impl Iterator<Item = u32>, crowns_in: impl Fn(u32, u32) -> u16) {
        let w = self.width as usize;
        for col in cols {
            let col = col as usize;
            let (x, z) = ((col % w) as u32, (col / w) as u32);
            let n = crowns_in(x, z);
            self.crowns[col] = n;
            if n > 0 {
                self.pass[col] = nibble(self.through(x, z, -1).powf(1.0 / f32::from(n)));
            }
        }
    }

    /// Count the crown cells drawn in each column, for [`Canopy::plant_byte`]'s pass
    /// chance.
    pub(crate) fn count_crowns(&mut self, crowns: impl Iterator<Item = (u32, u32)>) {
        self.crowns.fill(0);
        let w = self.width as usize;
        for (x, z) in crowns {
            let c = &mut self.crowns[z as usize * w + x as usize];
            *c = c.saturating_add(1);
        }
        for col in 0..self.crowns.len() {
            let n = self.crowns[col];
            if n == 0 {
                continue;
            }
            let (x, z) = ((col % w) as u32, (col / w) as u32);
            self.pass[col] = nibble(self.through(x, z, -1).powf(1.0 / f32::from(n)));
        }
    }

    /// What column `(x, z)`'s foliage lets through to a face of a voxel at height `y`:
    /// every layer whose disc is drawn above `y`, as the plane holds it (a `y` below 0 is
    /// the whole column).
    fn through(&self, x: u32, z: u32, y: i64) -> f32 {
        let col = z as usize * self.width as usize + x as usize;
        self.steps[col][..self.count[col] as usize]
            .iter()
            .take_while(|s| i64::from(s.cell) > y)
            .map(|s| s.t)
            .product()
    }

    /// What stand `stand`'s own layers let through to a face of a voxel at `y` in column
    /// `(x, z)`.
    fn own(&self, stand: usize, x: u32, z: u32, y: i64) -> f32 {
        let Some(discs) = self.slot_of.get(stand).and_then(|&s| self.discs.get(s as usize)) else {
            return 1.0;
        };
        // RB-PACK-3: every `(dx, dz)` [`Canopy::each_column`] lands on the column, across
        // both seams and repeated for a disc wider than the ring, as the plane counted them
        // (it once measured `dz` without the `z` wrap: a stand across the seam shaded itself).
        let col = z as usize * self.width as usize + x as usize;
        let mut t = 1.0;
        for disc in discs {
            if disc.cell > y {
                for _ in 0..Canopy::hits(self.width, self.depth, self.wrap_z, disc, col) {
                    t *= disc.t;
                }
            }
        }
        t
    }

    /// The lit tier's byte for a plant cell at `(x, y, z)` (the voxel texel's `b`, which a
    /// plant cell's air never uses): in the low nibble, the canopy over the cell's faces
    /// without its own stand's layers (`owner`), since the model never lets a stand shade
    /// itself; in the high nibble, for a crown cell, the chance a shadow ray gets through
    /// it: the column's whole transmission spread evenly over the crown cells drawn in the
    /// column, so a ray straight down through all of them keeps what the model lets
    /// through.
    pub(crate) fn plant_byte(&self, owner: Option<usize>, crown: bool, x: u32, y: u32, z: u32) -> u8 {
        let y = i64::from(y);
        let all = self.through(x, z, y);
        let canopy = match owner {
            Some(stand) => {
                let own = self.own(stand, x, z, y);
                if own > 0.0 { (all / own).min(1.0) } else { 1.0 }
            }
            None => all,
        };
        let col = z as usize * self.width as usize + x as usize;
        let pass = if crown && self.crowns[col] > 0 {
            self.pass[col]
        } else if crown {
            15
        } else {
            0
        };
        pass << 4 | nibble(canopy)
    }

    fn add(&mut self, col: usize, cell: u16, t: f32) {
        let steps = &mut self.steps[col];
        let n = self.count[col] as usize;
        if let Some(s) = steps[..n].iter_mut().find(|s| s.cell == cell) {
            s.t *= t;
            return;
        }
        // Insert keeping the cells descending.
        let at = steps[..n].iter().position(|s| s.cell < cell).unwrap_or(n);
        steps.copy_within(at..n, at + 1);
        steps[at] = Step { cell, t };
        if n + 1 > CANOPY_STEPS {
            let low = steps[CANOPY_STEPS];
            steps[CANOPY_STEPS - 1].t *= low.t;
            steps[CANOPY_STEPS - 1].cell = low.cell;
            self.count[col] = CANOPY_STEPS as u8;
        } else {
            self.count[col] = (n + 1) as u8;
        }
    }

    fn write(&self, out: &mut [u8]) {
        for col in 0..self.steps.len() {
            self.write_column(col, out);
        }
    }

    /// Write column `col` into `out`; whether a byte moved.
    fn write_column(&self, col: usize, out: &mut [u8]) -> bool {
        let w = self.width as usize;
        let per_row = CANOPY_STEPS / 2;
        let steps = &self.steps[col];
        let (x, z) = (col % w, col / w);
        let n = self.count[col] as usize;
        let mut through = 1.0f32;
        let mut moved = false;
        for (k, step) in steps[..CANOPY_STEPS].iter().enumerate() {
            let at = ((z * per_row + k / 2) * w + x) * 8 + (k % 2) * 4;
            let mut bytes = [0u8; 4];
            if k < n {
                through *= step.t;
                bytes[..2].copy_from_slice(&step.cell.to_le_bytes());
                bytes[2..].copy_from_slice(&u16::from(quantise(f64::from(through))).to_le_bytes());
            }
            if out[at..at + 4] != bytes {
                out[at..at + 4].copy_from_slice(&bytes);
                moved = true;
            }
        }
        moved
    }

    /// The transmission the shader's `canopyAt` reads for a face of a voxel at height
    /// `y` in column `(x, z)`, from a written plane.
    #[cfg(test)]
    pub(crate) fn read(plane: &[u8], width: u32, x: u32, z: u32, y: u32) -> f32 {
        let (w, per_row) = (width as usize, CANOPY_STEPS / 2);
        let mut t = 1.0;
        for k in 0..CANOPY_STEPS {
            let at = ((z as usize * per_row + k / 2) * w + x as usize) * 8 + (k % 2) * 4;
            let cell = u16::from_le_bytes([plane[at], plane[at + 1]]);
            if u32::from(cell) <= y {
                break;
            }
            t = f32::from(u16::from_le_bytes([plane[at + 2], plane[at + 3]])) / 255.0;
        }
        t
    }
}

/// The glow volume: the emitters' light on a grid of [`GLOW_CELL`]³ voxels.
///
/// Each emitting voxel adds its emissive colour times `gain` to its glow cell. From every
/// cell that has a source the light spreads cell to cell over the six faces, at most
/// `reach` steps, falling off linearly to nothing one step past `reach`, and sources add.
/// **Terrain stops it:** a cell with no air receives nothing, and a cell less than half air
/// receives but passes nothing on, so a cell behind a wall gets light only by a way round
/// it within the reach. The strip wraps in x as the world does.
///
/// A function of the terrain and of the emitter list alone: [`Glow::build`] recomputes only
/// when either moved, and bumps [`Glow::key`], the key the plane is uploaded under.
pub(crate) struct Glow {
    dims: (u32, u32, u32),
    /// WRAP-RENDER: the world wraps in z too (a torus): the light spreads round the depth.
    wrap_z: bool,
    /// Per glow cell: its voxels inside the world, and how many of them are air. Shared
    /// across a [`GlowSet`]'s grids, which all see the one terrain (R3-PACKER).
    total: Arc<Vec<u16>>,
    air: Arc<Vec<u16>>,
    /// Bumped when the terrain changes.
    terrain: u64,
    /// The terrain and sources the volume was last built from.
    built: Option<u64>,
    /// The volume as the plane holds it: RGBA8, alpha unused.
    pub(crate) bytes: Vec<u8>,
    pub(crate) key: u64,
    light: Vec<[f32; 3]>,
    sources: Vec<(u32, [f32; 3])>,
    /// The spread's scratch: the source a cell was last reached from, plus one.
    seen: Vec<u32>,
    queue: VecDeque<(u32, u8)>,
}

impl Glow {
    /// WRAP-RENDER: this grid's light spreads round the depth (a torus) or stops at it.
    pub(crate) fn wrapping_z(mut self, wrap_z: bool) -> Glow {
        self.wrap_z = wrap_z;
        self
    }

    pub(crate) fn new(width: u32, height: u32, depth: u32) -> Glow {
        let dims = (
            width.div_ceil(GLOW_CELL),
            height.div_ceil(GLOW_CELL),
            depth.div_ceil(GLOW_CELL),
        );
        let n = dims.0 as usize * dims.1 as usize * dims.2 as usize;
        Glow {
            dims,
            wrap_z: false,
            total: Arc::new(vec![0; n]),
            air: Arc::new(vec![0; n]),
            terrain: 0,
            built: None,
            bytes: vec![0; n * 4],
            key: 0,
            light: vec![[0.0; 3]; n],
            sources: Vec::new(),
            seen: vec![0; n],
            queue: VecDeque::new(),
        }
    }

    /// The glow cell of voxel `(x, y, z)`, in the plane's order.
    #[inline]
    fn cell_of(&self, x: u32, y: u32, z: u32) -> u32 {
        Glow::cell_in(self.dims, x, y, z)
    }

    #[inline]
    fn cell_in(dims: (u32, u32, u32), x: u32, y: u32, z: u32) -> u32 {
        let (cx, cy, cz) = (x / GLOW_CELL, y / GLOW_CELL, z / GLOW_CELL);
        (cz * dims.1 + cy) * dims.0 + cx
    }

    /// Give up this grid's share of the terrain counts, so the grid that keeps them can
    /// change them in place ([`GlowSet`]).
    fn drop_terrain(&mut self) {
        self.total = Arc::default();
        self.air = Arc::default();
    }

    /// Count each cell's air from `material` (the world's `(y · depth + z) · width + x`
    /// order). Called when the terrain moves.
    pub(crate) fn set_terrain(&mut self, config: &Config, material: &[Material]) {
        let (w, h, d) = (config.width, config.height, config.depth);
        let dims = self.dims;
        let total = Arc::make_mut(&mut self.total);
        let air = Arc::make_mut(&mut self.air);
        total.fill(0);
        air.fill(0);
        for y in 0..h {
            for z in 0..d {
                let row = ((y * d + z) * w) as usize;
                for x in 0..w {
                    let c = Glow::cell_in(dims, x, y, z) as usize;
                    total[c] += 1;
                    if !material[row + x as usize].is_solid() {
                        air[c] += 1;
                    }
                }
            }
        }
        self.terrain += 1;
    }

    /// DIG-PATH: the terrain moved at these voxels only, each `(x, y, z, now air)` a cell
    /// whose solidity flipped: their cells' air counts move by one each, as a whole
    /// [`Self::set_terrain`] of the new terrain would count them.
    pub(crate) fn edit_terrain(&mut self, flips: &[(u32, u32, u32, bool)]) {
        let dims = self.dims;
        let counts = Arc::make_mut(&mut self.air);
        for &(x, y, z, air) in flips {
            let c = Glow::cell_in(dims, x, y, z) as usize;
            if air {
                counts[c] += 1;
            } else {
                counts[c] -= 1;
            }
        }
        self.terrain += 1;
    }

    /// Rebuild from this frame's emitters, each a voxel and its emissive colour in linear
    /// light, if they or the terrain moved since the last build. `gain` is one emitting
    /// voxel's light at its own cell, in units of full ambient light; `reach` the steps
    /// it spreads. Returns whether the volume changed.
    pub(crate) fn build(
        &mut self,
        emitters: impl Iterator<Item = ((u32, u32, u32), [f32; 3])>,
        gain: f32,
        reach: u32,
    ) -> bool {
        self.sources.clear();
        for ((x, y, z), rgb) in emitters {
            let c = self.cell_of(x, y, z);
            self.sources.push((c, rgb.map(|k| k * gain)));
        }
        self.sources.sort_unstable_by_key(|s| s.0);
        self.sources.dedup_by(|b, a| {
            if a.0 == b.0 {
                for k in 0..3 {
                    a.1[k] += b.1[k];
                }
                true
            } else {
                false
            }
        });
        let mut h = rustc_hash::FxHasher::default();
        self.terrain.hash(&mut h);
        reach.hash(&mut h);
        gain.to_bits().hash(&mut h);
        for (c, rgb) in &self.sources {
            c.hash(&mut h);
            rgb.map(|k| (k * 4096.0) as u32).hash(&mut h);
        }
        let id = h.finish();
        if self.built == Some(id) {
            return false;
        }
        self.built = Some(id);
        self.spread(reach);
        for (px, l) in self.bytes.chunks_exact_mut(4).zip(&self.light) {
            for k in 0..3 {
                px[k] = (l[k].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            px[3] = 255;
        }
        self.key += 1;
        true
    }

    fn spread(&mut self, reach: u32) {
        self.light.fill([0.0; 3]);
        self.seen.fill(0);
        let (dw, dh, dd) = (self.dims.0 as i64, self.dims.1 as i64, self.dims.2 as i64);
        let reach = reach.min(254) as u8;
        let fall = 1.0 / (f32::from(reach) + 1.0);
        for (k, &(src, rgb)) in self.sources.iter().enumerate() {
            let mark = k as u32 + 1;
            self.queue.clear();
            self.queue.push_back((src, 0));
            self.seen[src as usize] = mark;
            while let Some((c, steps)) = self.queue.pop_front() {
                let ci = c as usize;
                let f = 1.0 - f32::from(steps) * fall;
                for (l, v) in self.light[ci].iter_mut().zip(rgb) {
                    *l += v * f;
                }
                // A cell under half air takes light but passes none on; the source's own
                // cell always does.
                if steps >= reach || (steps > 0 && u32::from(self.air[ci]) * 2 < u32::from(self.total[ci])) {
                    continue;
                }
                let (x, y, z) = (
                    i64::from(c) % dw,
                    (i64::from(c) / dw) % dh,
                    i64::from(c) / (dw * dh),
                );
                for (nx, ny, nz) in [
                    (x - 1, y, z),
                    (x + 1, y, z),
                    (x, y - 1, z),
                    (x, y + 1, z),
                    (x, y, z - 1),
                    (x, y, z + 1),
                ] {
                    let nz = if self.wrap_z { nz.rem_euclid(dd) } else { nz };
                    if !(0..dh).contains(&ny) || !(0..dd).contains(&nz) {
                        continue;
                    }
                    let n = ((nz * dh + ny) * dw + nx.rem_euclid(dw)) as usize;
                    if self.seen[n] == mark || self.air[n] == 0 {
                        continue;
                    }
                    self.seen[n] = mark;
                    self.queue.push_back((n as u32, steps + 1));
                }
            }
        }
    }

    /// The light the plane holds at glow cell `(cx, cy, cz)`.
    #[cfg(test)]
    fn at(&self, cx: u32, cy: u32, cz: u32) -> [u8; 3] {
        let i = (((cz * self.dims.1 + cy) * self.dims.0 + cx) * 4) as usize;
        [self.bytes[i], self.bytes[i + 1], self.bytes[i + 2]]
    }
}

/// The glow volume split by candle curve: one grid for the steady emitters (curve 0:
/// every non-glowcap emitter, and every glowcap with the candle off) and one for each
/// candle curve's lips at full brightness. A grid is spread again only when its own
/// emitters or the terrain change; each tick the candle's gains mix them
/// ([`GlowSet::mix`]): `steady + Σ gain_k · curve_k`, which is the one-grid build at
/// those gains up to float rounding, since the spread is linear in its sources.
pub(crate) struct GlowSet {
    /// The volume as the plane holds it: RGBA8, alpha unused.
    pub(crate) bytes: Vec<u8>,
    pub(crate) key: u64,
    /// Grid 0 steady, grid `k` candle curve `k`, each at full brightness.
    grids: Vec<Glow>,
    /// Whether each grid holds any light, and the glow cells a curve grid lights.
    live: Vec<bool>,
    support: Vec<Vec<u32>>,
    /// The cells any curve grid lights, ascending, and the gains last mixed at.
    union: Vec<u32>,
    gains: Vec<f32>,
    /// Whether the steady grid or the supports moved since the last mix.
    stale: bool,
    buckets: Vec<Vec<((u32, u32, u32), [f32; 3])>>,
    /// Scratch: the curve cells' sums.
    sum: Vec<[f32; 3]>,
    /// GLOW-EASE's emitters ([`GlowSet::mix_with`]): each source glow cell's light at unit
    /// colour (its cells and their falloff), kept until the terrain or the reach moves.
    footprints: rustc_hash::FxHashMap<u32, Vec<(u32, f32)>>,
    footprint_key: (u64, u32),
    footprint_seen: Vec<u32>,
    footprint_mark: u32,
    footprint_queue: VecDeque<(u32, u8)>,
    /// This mix's sources by glow cell, the light they add, the cells it reached (and a
    /// flag per cell), and the cells the last mix's reached.
    anim_src: Vec<(u32, [f32; 3])>,
    anim: Vec<[f32; 3]>,
    anim_in: Vec<bool>,
    anim_cells: Vec<u32>,
    anim_prev: Vec<u32>,
}

/// DIG-PATH-TESTS' hook: each glow cell's voxels and air, as the terrain last left them
/// (the patch's air-count moves are checked against a count from scratch).
#[cfg(test)]
impl Glow {
    pub(crate) fn air_counts(&self) -> (&[u16], &[u16]) {
        (&self.total, &self.air)
    }
}

#[cfg(test)]
impl GlowSet {
    pub(crate) fn grid_air_counts(&self) -> Vec<(&[u16], &[u16])> {
        self.grids.iter().map(Glow::air_counts).collect()
    }
}

impl GlowSet {
    /// WRAP-RENDER: every grid's light spreads round the depth (a torus) or stops at it.
    pub(crate) fn wrapping_z(mut self, wrap_z: bool) -> GlowSet {
        self.grids = self.grids.into_iter().map(|g| g.wrapping_z(wrap_z)).collect();
        self
    }

    pub(crate) fn new(width: u32, height: u32, depth: u32) -> GlowSet {
        let n = usize::from(crate::voxel::candle::CLASSES) + 1;
        let grids: Vec<Glow> = (0..n).map(|_| Glow::new(width, height, depth)).collect();
        let cells = grids[0].light.len();
        let mut set = GlowSet {
            bytes: vec![0; cells * 4],
            key: 0,
            grids,
            live: vec![false; n],
            support: vec![Vec::new(); n],
            union: Vec::new(),
            gains: Vec::new(),
            stale: true,
            buckets: vec![Vec::new(); n],
            sum: vec![[0.0; 3]; cells],
            footprints: Default::default(),
            footprint_key: (u64::MAX, 0),
            footprint_seen: vec![0; cells],
            footprint_mark: 0,
            footprint_queue: VecDeque::new(),
            anim_src: Vec::new(),
            anim: vec![[0.0; 3]; cells],
            anim_in: vec![false; cells],
            anim_cells: Vec::new(),
            anim_prev: Vec::new(),
        };
        set.share_terrain();
        set
    }

    /// DIG-PATH: [`Glow::edit_terrain`] on every grid; every grid spreads again at its next
    /// update, as after [`Self::set_terrain`].
    pub(crate) fn edit_terrain(&mut self, flips: &[(u32, u32, u32, bool)]) {
        for g in &mut self.grids[1..] {
            g.drop_terrain();
        }
        self.grids[0].edit_terrain(flips);
        self.share_terrain();
        self.stale = true;
    }

    /// The terrain moved: every grid spreads again at its next update.
    pub(crate) fn set_terrain(&mut self, config: &Config, material: &[Material]) {
        for g in &mut self.grids[1..] {
            g.drop_terrain();
        }
        self.grids[0].set_terrain(config, material);
        self.share_terrain();
        // An unlit grid stays unlit whatever the terrain; a lit one spreads again.
        self.stale = true;
    }

    /// Every grid reads grid 0's terrain counts (one copy, not one per grid: R3-PACKER) and
    /// its terrain number.
    fn share_terrain(&mut self) {
        let (first, rest) = self.grids.split_at_mut(1);
        for g in rest {
            g.total = Arc::clone(&first[0].total);
            g.air = Arc::clone(&first[0].air);
            g.terrain = first[0].terrain;
        }
    }

    /// This tick's emitters, each a voxel, its candle curve (0 steady) and its emissive
    /// colour at full brightness. Spreads the grids whose emitters or terrain moved and
    /// returns how many it spread.
    pub(crate) fn update(
        &mut self,
        emitters: impl Iterator<Item = ((u32, u32, u32), u8, [f32; 3])>,
        gain: f32,
        reach: u32,
    ) -> usize {
        for b in &mut self.buckets {
            b.clear();
        }
        let n = self.grids.len();
        for (v, k, rgb) in emitters {
            self.buckets[usize::from(k).min(n - 1)].push((v, rgb));
        }
        let mut spread = 0;
        for k in 0..n {
            let bucket = &self.buckets[k];
            if bucket.is_empty() && !self.live[k] {
                continue;
            }
            if !self.grids[k].build(bucket.iter().copied(), gain, reach) {
                continue;
            }
            spread += 1;
            self.live[k] = !bucket.is_empty();
            self.stale = true;
            if k > 0 {
                let support = &mut self.support[k];
                support.clear();
                support.extend(
                    self.grids[k]
                        .light
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| l.iter().any(|&x| x != 0.0))
                        .map(|(c, _)| c as u32),
                );
            }
        }
        if self.stale {
            self.union.clear();
            for s in &self.support[1..] {
                self.union.extend_from_slice(s);
            }
            self.union.sort_unstable();
            self.union.dedup();
        }
        spread
    }

    /// Mix the grids at the curves' gains (`gains[k]` for curve `k`; `gains[0]` unused)
    /// into [`GlowSet::bytes`], bumping [`GlowSet::key`] when a byte changed. Returns
    /// whether one did.
    #[cfg(test)]
    pub(crate) fn mix(&mut self, gains: &[f32]) -> bool {
        self.mix_with(gains, std::iter::empty(), 0.0, 0)
    }

    /// [`GlowSet::mix`], plus GLOW-EASE's emitters (`animated`: each a voxel and its colour
    /// this tick, in linear light, `crate::voxel::glow_ease`) added on top: each source glow
    /// cell's light is spread once at unit colour (its **footprint**, by the spread's own
    /// rule) and scaled by the sources' sum every tick, which is the one-grid build of the
    /// same emitters up to float rounding, since the spread is linear in its sources.
    pub(crate) fn mix_with(
        &mut self,
        gains: &[f32],
        animated: impl Iterator<Item = ((u32, u32, u32), [f32; 3])>,
        glow_gain: f32,
        reach: u32,
    ) -> bool {
        // The animated sources, by glow cell.
        self.anim_src.clear();
        for (v, rgb) in animated {
            let c = self.grids[0].cell_of(v.0, v.1, v.2);
            self.anim_src.push((c, rgb.map(|k| k * glow_gain)));
        }
        self.anim_src.sort_unstable_by_key(|s| s.0);
        self.anim_src.dedup_by(|b, a| {
            if a.0 == b.0 {
                for k in 0..3 {
                    a.1[k] += b.1[k];
                }
                true
            } else {
                false
            }
        });
        let fkey = (self.grids[0].terrain, reach);
        if self.footprint_key != fkey {
            self.footprints.clear();
            self.footprint_key = fkey;
        }
        self.anim_cells.clear();
        for j in 0..self.anim_src.len() {
            let (src, rgb) = self.anim_src[j];
            if rgb == [0.0; 3] {
                continue;
            }
            if !self.footprints.contains_key(&src) {
                let fp = self.footprint(src, reach);
                self.footprints.insert(src, fp);
            }
            for &(c, w) in &self.footprints[&src] {
                let cu = c as usize;
                if !self.anim_in[cu] {
                    self.anim_in[cu] = true;
                    self.anim_cells.push(c);
                }
                for k in 0..3 {
                    self.anim[cu][k] += rgb[k] * w;
                }
            }
        }
        let animating = !self.anim_cells.is_empty() || !self.anim_prev.is_empty();
        let quantise = |l: [f32; 3]| l.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let mut changed = false;
        let mut put = |bytes: &mut [u8], c: usize, rgb: [u8; 3]| {
            let px = &mut bytes[c * 4..c * 4 + 4];
            if px[..3] != rgb || px[3] != 255 {
                px[..3].copy_from_slice(&rgb);
                px[3] = 255;
                changed = true;
            }
        };
        let steady = &self.grids[0].light;
        if self.stale {
            // Every cell from the steady grid; the curves' cells below.
            for (c, l) in steady.iter().enumerate() {
                put(&mut self.bytes, c, quantise(*l));
            }
        } else if gains == self.gains.as_slice() && !animating {
            return false;
        }
        let gain = |k: usize| gains.get(k).copied().unwrap_or(1.0);
        // Sum into the curve cells' scratch, each grid over its own lit cells only, in
        // grid order (the order a cell's terms are added in does not depend on the gains).
        for &c in &self.union {
            self.sum[c as usize] = steady[c as usize];
        }
        for k in 1..self.grids.len() {
            if !self.live[k] {
                continue;
            }
            let g = gain(k);
            let light = &self.grids[k].light;
            for &c in &self.support[k] {
                let (l, v) = (&mut self.sum[c as usize], light[c as usize]);
                for i in 0..3 {
                    l[i] += v[i] * g;
                }
            }
        }
        let union = &self.union;
        let base = |c: u32, sum: &[[f32; 3]]| {
            if union.binary_search(&c).is_ok() { sum[c as usize] } else { steady[c as usize] }
        };
        for &c in union {
            if !self.anim_in[c as usize] {
                put(&mut self.bytes, c as usize, quantise(self.sum[c as usize]));
            }
        }
        // The animated emitters' cells over whatever else lights them, and the cells only
        // the last mix's reached back to that alone.
        for &c in &self.anim_cells {
            let (b, a) = (base(c, &self.sum), self.anim[c as usize]);
            put(&mut self.bytes, c as usize, quantise([b[0] + a[0], b[1] + a[1], b[2] + a[2]]));
        }
        for &c in &self.anim_prev {
            if !self.anim_in[c as usize] {
                put(&mut self.bytes, c as usize, quantise(base(c, &self.sum)));
            }
        }
        for &c in &self.anim_cells {
            self.anim[c as usize] = [0.0; 3];
            self.anim_in[c as usize] = false;
        }
        std::mem::swap(&mut self.anim_prev, &mut self.anim_cells);
        self.stale = false;
        self.gains.clear();
        self.gains.extend_from_slice(gains);
        if changed {
            self.key += 1;
        }
        changed
    }

    /// The light one source in glow cell `src` sends each cell at unit colour, by
    /// [`Glow::spread`]'s rule (the same reach, falloff and terrain stops).
    fn footprint(&mut self, src: u32, reach: u32) -> Vec<(u32, f32)> {
        let g = &self.grids[0];
        let (dw, dh, dd) = (g.dims.0 as i64, g.dims.1 as i64, g.dims.2 as i64);
        let reach = reach.min(254) as u8;
        let fall = 1.0 / (f32::from(reach) + 1.0);
        self.footprint_mark = self.footprint_mark.wrapping_add(1);
        if self.footprint_mark == 0 {
            self.footprint_seen.fill(0);
            self.footprint_mark = 1;
        }
        let mark = self.footprint_mark;
        let mut out = Vec::new();
        let queue = &mut self.footprint_queue;
        queue.clear();
        queue.push_back((src, 0));
        self.footprint_seen[src as usize] = mark;
        while let Some((c, steps)) = queue.pop_front() {
            let ci = c as usize;
            out.push((c, 1.0 - f32::from(steps) * fall));
            if steps >= reach || (steps > 0 && u32::from(g.air[ci]) * 2 < u32::from(g.total[ci])) {
                continue;
            }
            let (x, y, z) = (i64::from(c) % dw, (i64::from(c) / dw) % dh, i64::from(c) / (dw * dh));
            for (nx, ny, nz) in [
                (x - 1, y, z),
                (x + 1, y, z),
                (x, y - 1, z),
                (x, y + 1, z),
                (x, y, z - 1),
                (x, y, z + 1),
            ] {
                let nz = if g.wrap_z { nz.rem_euclid(dd) } else { nz };
                if !(0..dh).contains(&ny) || !(0..dd).contains(&nz) {
                    continue;
                }
                let n = ((nz * dh + ny) * dw + nx.rem_euclid(dw)) as usize;
                if self.footprint_seen[n] == mark || g.air[n] == 0 {
                    continue;
                }
                self.footprint_seen[n] = mark;
                queue.push_back((n as u32, steps + 1));
            }
        }
        out
    }
}

/// SKY-BAKE-TESTS: the local sky re-bake against the whole bake, and the worker around it.
#[cfg(test)]
#[path = "light_local_sky_tests.rs"]
mod local_sky_tests;

/// DIG-512-TESTS: the sky worker's reused terrain buffers.
#[cfg(test)]
#[path = "light_dig_512_tests.rs"]
mod dig_512_tests;

#[cfg(test)]
#[path = "light_sky_planes_tests.rs"]
mod sky_planes_tests;

/// SKY-PLANES-TESTS: the GPU sky bake and its fallbacks, independently.
#[cfg(test)]
#[path = "light_sky_planes_indep_tests.rs"]
mod sky_planes_indep_tests;

/// R3-PACKER-TESTS: the glow set's shared terrain counts.
#[cfg(test)]
#[path = "light_r3_tests.rs"]
mod r3_tests;

/// RF-LIFE checkpoint 3: the GPU canopy, plant bytes and glow against these.
#[cfg(test)]
#[path = "light_life_feed_tests.rs"]
mod life_feed_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel::{Command, World};
    use std::time::Instant;
    use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

    fn config() -> Config {
        Config {
            width: 24,
            height: 12,
            depth: 6,
            ..Config::default()
        }
    }

    /// An emitter lights the open glow cell beside it, and nothing behind a wall of
    /// terrain: not the wall's own cells, not the cell past it, and not by the way round
    /// the ring, which is longer than the reach.
    #[test]
    fn an_emitter_lights_its_open_neighbour_and_not_behind_terrain() {
        let c = Config {
            width: 32,
            height: 8,
            depth: 12,
            ..Config::default()
        };
        let material: Vec<Material> = (0..c.width * c.height * c.depth)
            .map(|i| {
                let x = i % c.width;
                if (12..16).contains(&x) { Material::Rock } else { Material::Air }
            })
            .collect();
        let mut glow = Glow::new(c.width, c.height, c.depth);
        glow.set_terrain(&c, &material);
        let cyan = [0.05, 0.56, 0.94];
        assert!(glow.build(std::iter::once(((6, 4, 6), cyan)), 0.5, 3));
        let lit = glow.at(2, 1, 1);
        assert!(lit[2] > 0 && lit[1] > 0, "the open neighbour is lit: {lit:?}");
        assert!(glow.at(1, 1, 1)[2] > lit[2], "and less than the source's own cell");
        for cy in 0..2 {
            for cz in 0..3 {
                assert_eq!(glow.at(3, cy, cz), [0; 3], "the wall");
                assert_eq!(glow.at(4, cy, cz), [0; 3], "behind the wall");
            }
        }
        assert!(!glow.build(std::iter::once(((6, 4, 6), cyan)), 0.5, 3), "nothing moved");
    }

    fn set(world: &mut World, x: i64, y: u32, z: u32, material: Material) {
        world.apply(Command::SetMaterial { x, y, z, material });
    }

    /// Ground at y = 0..2, a wall at the back, and a roofed passage: open cells under open
    /// sky, against a wall and under a roof.
    fn world(c: &Config) -> World {
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                set(&mut world, x, 1, z, Material::Soil);
            }
        }
        for x in 0..i64::from(c.width) {
            for y in 2..4 {
                set(&mut world, x, y, c.depth - 1, Material::Rock);
            }
        }
        for x in 10..16i64 {
            for z in 0..c.depth {
                set(&mut world, x, 5, z, Material::Rock);
            }
        }
        world
    }

    /// Every open cell holds the core's own number for the fan from its foot, quantised
    /// to a byte, so a top face reads exactly the model's sky visibility; and the answer
    /// does not depend on how many threads computed it.
    #[test]
    fn the_sky_plane_is_the_cores_sky_visibility_at_each_open_cells_foot() {
        let c = config();
        let world = world(&c);
        let view = world.view();
        let n = view.material.len();
        let (mut one, mut four) = (vec![0u8; n], vec![0u8; n]);
        sky_plane(&c, view.material, 1, &mut one);
        sky_plane(&c, view.material, 4, &mut four);
        assert!(one == four, "the plane does not depend on the thread count");
        let at = |x: u32, y: u32, z: u32| {
            one[(z as usize * c.height as usize + y as usize) * c.width as usize + x as usize]
        };
        let mut checked = 0;
        for z in 0..c.depth {
            for y in 1..c.height {
                for x in 0..c.width {
                    if view.material_at(i64::from(x), y, z).is_solid() {
                        assert_eq!(at(x, y, z), 0, "a solid is no open cell");
                        continue;
                    }
                    let want = quantise(view.sky_visibility(i64::from(x), y - 1, z));
                    assert_eq!(at(x, y, z), want, "open cell ({x}, {y}, {z})");
                    checked += 1;
                }
            }
        }
        assert!(checked > 500);
        // The three places the fixture is for.
        assert_eq!(at(2, 2, 1), 255, "open ground, far from the wall");
        assert!(at(12, 2, 2) < 128, "under the roof: {}", at(12, 2, 2));
        let wall = at(2, 2, c.depth - 2);
        assert!(
            (130..=210).contains(&wall),
            "in front of the wall about two thirds of the sky: {wall}"
        );
    }

    /// A world whose every open cell is under a roof, so each one casts its whole fan:
    /// a sky plane that takes a while.
    fn roofed(c: &Config) -> World {
        let mut world = World::empty(c.clone());
        let roof = c.height - 2;
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                if x % 7 != 0 {
                    set(&mut world, x, roof, z, Material::Rock);
                }
            }
        }
        world
    }

    /// A cancelled plane writes nothing more: with the flag already set, not one cell.
    #[test]
    fn a_cancelled_sky_plane_stops_before_its_next_cell() {
        let c = config();
        let world = world(&c);
        let view = world.view();
        let mut out = vec![7u8; view.material.len()];
        let whole = sky_plane_until(&c, view.material, 4, &mut out, &AtomicBool::new(true));
        assert!(!whole, "a cancelled plane says it is not whole");
        assert!(out.iter().all(|&b| b == 7), "no cell was computed after the cancel");
    }

    /// A small rough terrain for the local re-bake: ground of varying height (one tall spire
    /// sets the top), a roof over part of it and a cave under the roof, so every kind of open
    /// cell (open sky, under a roof, against a wall, above the top) is in it.
    fn rough(c: &Config) -> World {
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                let g = 1 + ((x * 7 + i64::from(z) * 3) % 5) as u32;
                for y in 0..g {
                    set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
                }
            }
        }
        for x in 18..30i64 {
            for z in 2..c.depth - 2 {
                set(&mut world, x, 9, z, Material::Rock);
            }
        }
        set(&mut world, 40, c.height - 6, 4, Material::Rock);
        world
    }

    /// The whole plane of `world`'s terrain.
    fn whole_plane(world: &World) -> Vec<u8> {
        let view = world.view();
        let mut out = vec![0u8; view.material.len()];
        sky_plane(view.config, view.material, 2, &mut out);
        out
    }

    /// `old`'s plane brought to `new` locally (the plan must take it).
    fn local_plane(old: &World, plane: &[u8], new: &World, threads: usize) -> Vec<u8> {
        let (a, b) = (old.view(), new.view());
        let plan = LocalSky::plan(b.config, &solid_bits(a.material), &solid_bits(b.material)).expect("a local plan");
        let mut out = plane.to_vec();
        plan.bake(b.config, b.material, threads, &mut out, &AtomicBool::new(false)).expect("not cancelled");
        out
    }

    /// Set every cell of the box (`x` wrapped) to `m`.
    fn fill(world: &mut World, x: std::ops::Range<i64>, y: std::ops::Range<u32>, z: std::ops::Range<u32>, m: Material) {
        for yy in y {
            for zz in z.clone() {
                for xx in x.clone() {
                    let w = i64::from(world.view().config.width);
                    set(world, xx.rem_euclid(w), yy, zz, m);
                }
            }
        }
    }

    /// **A local re-bake is the whole bake, byte for byte**, after each of a run of edit
    /// batches applied one after another, each re-baked from the plane before it: digs and
    /// fills at random (deterministic) places, a box across the `x` seam, a fill above the
    /// top (the top rises), the top's one cell dug away (it falls), two far-apart digs in one
    /// batch, a dig under the roof and a cell on the floor row; at one and at four threads.
    #[test]
    fn a_local_sky_re_bake_equals_the_whole_bake_after_each_edit_batch() {
        let c = Config { width: 48, height: 20, depth: 10, ..Config::default() };
        let mut world = rough(&c);
        let mut plane = whole_plane(&world);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        type Batch = Box<dyn Fn(&mut World)>;
        let mut batches: Vec<(String, Batch)> = vec![
            ("across the x seam".into(), Box::new(|w| fill(w, 46..50, 2..6, 3..6, Material::Air))),
            ("a fill across the seam".into(), Box::new(|w| fill(w, 45..49, 6..8, 1..4, Material::Rock))),
            ("a fill above the top: the top rises".into(), Box::new(|w| fill(w, 10..12, 17..19, 5..6, Material::Rock))),
            ("the top dug away: it falls".into(), Box::new(|w| fill(w, 10..12, 17..19, 5..6, Material::Air))),
            ("the spire dug away: it falls again".into(), Box::new(|w| fill(w, 40..41, 14..15, 4..5, Material::Air))),
            ("two far-apart digs".into(), Box::new(|w| {
                fill(w, 3..5, 1..5, 2..4, Material::Air);
                fill(w, 33..35, 1..5, 6..8, Material::Air);
            })),
            ("a dig under the roof".into(), Box::new(|w| fill(w, 22..25, 1..4, 4..6, Material::Air))),
            ("the roof holed".into(), Box::new(|w| fill(w, 24..26, 9..10, 3..5, Material::Air))),
            ("a floor-row cell".into(), Box::new(|w| fill(w, 7..8, 0..1, 0..1, Material::Air))),
        ];
        for k in 0..24 {
            let (x, y, z) = (next(48) as i64, 1 + next(12) as u32, next(10) as u32);
            let (sx, sy, sz) = (1 + next(4) as i64, 1 + next(4) as u32, 1 + next(3) as u32);
            let m = if next(3) == 0 { Material::Rock } else { Material::Air };
            batches.push((format!("random {k}: {m:?} at ({x}, {y}, {z}) size {sx}x{sy}x{sz}"), Box::new(move |w| {
                fill(w, x..x + sx, y..(y + sy).min(20), z..(z + sz).min(10), m)
            })));
        }
        for (k, (name, batch)) in batches.iter().enumerate() {
            let before = world.clone();
            batch(&mut world);
            let want = whole_plane(&world);
            let threads = if k % 2 == 0 { 1 } else { 4 };
            let got = local_plane(&before, &plane, &world, threads);
            let off = got.iter().zip(&want).filter(|(a, b)| a != b).count();
            assert!(off == 0, "{name}: {off} cells differ from the whole bake");
            plane = got;
        }
    }

    /// A plan's region is the edit's own neighbourhood: one cell dug on open ground re-casts
    /// a small part of the plane, and a terrain with nothing in common is left to the whole
    /// bake.
    #[test]
    fn a_local_plan_stays_near_its_edit_and_another_terrain_bakes_whole() {
        let c = Config { width: 96, height: 20, depth: 10, ..Config::default() };
        let world = rough(&c);
        let mut dug = world.clone();
        // Ground five deep at x = 62 (`rough`): its top two cells.
        set(&mut dug, 62, 4, 5, Material::Air);
        set(&mut dug, 62, 3, 5, Material::Air);
        let (a, b) = (solid_bits(world.view().material), solid_bits(dug.view().material));
        let plan = LocalSky::plan(&c, &a, &b).expect("one dig is local");
        let mut out = whole_plane(&world);
        let cast = plan.bake(&c, dug.view().material, 1, &mut out, &AtomicBool::new(false)).expect("not cancelled");
        assert!(cast > 0 && cast * 4 < c.cells(), "{cast} fans of {} cells", c.cells());
        let other: Vec<u64> = a.iter().map(|w| !w).collect();
        assert!(LocalSky::plan(&c, &a, &other).is_none(), "another terrain is baked whole");
    }

    /// **Through the worker**: a terrain, then edits submitted one after another without
    /// waiting (some land while the plane before is baking, some are taken over by a newer one
    /// queued), each plane polled is the whole bake of the terrain its id was submitted with.
    #[test]
    fn the_sky_worker_hands_out_each_edits_whole_plane_however_edits_overlap_a_bake() {
        let c = Config { width: 48, height: 20, depth: 10, ..Config::default() };
        let mut world = rough(&c);
        let mut terrains = vec![world.clone()];
        for k in 0..6i64 {
            fill(&mut world, 4 + 7 * k..6 + 7 * k, 1..5, 2..5, Material::Air);
            if k == 3 {
                fill(&mut world, 30..33, 15..17, 3..5, Material::Rock);
            }
            terrains.push(world.clone());
        }
        let mut worker = SkyWorker::with_threads(2, false);
        for (id, t) in terrains.iter().enumerate() {
            worker.submit(id as u64, &c, t.view().material);
            if id == 0 {
                // The first plane landed, so the edits after it are local.
                let deadline = Instant::now() + Duration::from_secs(60);
                while !worker.wait(Duration::from_millis(20)) {
                    assert!(Instant::now() < deadline, "the first plane never landed");
                }
                let (got, plane) = worker.poll().expect("the first plane");
                assert_eq!(got, 0);
                assert!(plane == whole_plane(t));
            }
        }
        let last = terrains.len() as u64 - 1;
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(Instant::now() < deadline, "the last plane never landed");
            worker.wait(Duration::from_millis(20));
            if let Some((id, plane)) = worker.poll() {
                let off = plane.iter().zip(&whole_plane(&terrains[id as usize])).filter(|(a, b)| a != b).count();
                assert_eq!(off, 0, "plane {id}: {off} cells differ from its terrain's whole bake");
                if id == last {
                    break;
                }
            }
        }
    }

    /// A still world's stager waits for the plane instead of packing again to poll: the
    /// wait sees it finish, and the next poll still returns it, the plane of that id.
    #[test]
    fn waiting_for_a_plane_keeps_it_for_the_next_poll() {
        let c = Config {
            width: 24,
            height: 16,
            depth: 6,
            ..Config::default()
        };
        let world = roofed(&c);
        let view = world.view();
        let mut whole = vec![0u8; view.material.len()];
        sky_plane(&c, view.material, 1, &mut whole);
        let mut worker = SkyWorker::with_threads(1, false);
        assert!(!worker.wait(Duration::from_millis(1)), "nothing submitted, nothing finishes");
        worker.submit(7, &c, view.material);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !worker.wait(Duration::from_millis(50)) {
            assert!(Instant::now() < deadline, "the plane never finished");
        }
        assert!(worker.wait(Duration::ZERO), "a plane seen is kept until it is polled");
        assert_eq!(worker.poll(), Some((7, whole)), "the poll returns the plane the wait saw");
        assert_eq!(worker.poll(), None);
        assert!(!worker.wait(Duration::from_millis(1)));
    }

    /// Dropping the worker while it computes a plane gives the plane up and joins the
    /// thread: the drop returns in a small part of the time the whole plane takes, and no
    /// thread of the worker is left holding anything of it.
    #[test]
    fn dropping_the_sky_worker_mid_plane_returns_promptly_and_ends_its_thread() {
        let c = Config {
            width: 96,
            height: 32,
            depth: 16,
            ..Config::default()
        };
        let world = roofed(&c);
        let view = world.view();
        let mut full = vec![0u8; view.material.len()];
        let at = Instant::now();
        sky_plane(&c, view.material, 1, &mut full);
        let whole = at.elapsed();

        let worker = SkyWorker::with_threads(1, false);
        // The thread holds its own clone of the cancel flag for as long as it runs.
        let thread_alive = Arc::downgrade(&worker.cancel);
        worker.submit(1, &c, view.material);
        std::thread::sleep(whole / 8);
        let at = Instant::now();
        drop(worker);
        let dropped = at.elapsed();
        assert!(
            dropped < whole / 2,
            "the drop gave the plane up ({dropped:?}, the whole plane takes {whole:?})"
        );
        assert!(thread_alive.upgrade().is_none(), "the worker's thread has ended");
    }

    /// Planes waiting in the previews' queue, the one baking included.
    fn plane_queue() -> usize {
        PLANE_TURNS.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// **Previews' sky planes bake one at a time, first asked first baked.** Three
    /// previews ask, largest terrain first, while another plane holds the queue: none
    /// lands meanwhile, and once it goes they land in the order asked. Baked together, the
    /// smallest would land first.
    #[test]
    fn preview_planes_bake_one_at_a_time_in_request_order() {
        let _queues = preview_queues();
        // Terrains no other test bakes, so none is already known.
        let shapes = [(150u32, 40u32, 20u32), (60, 20, 10), (20, 10, 5)];
        let worlds: Vec<(Config, World)> = shapes
            .iter()
            .map(|&(width, height, depth)| {
                let c = Config { width, height, depth, ..Config::default() };
                let w = roofed(&c);
                (c, w)
            })
            .collect();
        let held = hold_plane_turns();
        let before = plane_queue();
        let mut workers: Vec<SkyWorker> = Vec::new();
        for (k, (c, w)) in worlds.iter().enumerate() {
            let worker = SkyWorker::preview();
            worker.submit(1, c, w.view().material);
            // Each asks only once the one before is in the queue.
            let deadline = Instant::now() + Duration::from_secs(10);
            while plane_queue() != before + k + 1 {
                assert!(Instant::now() < deadline, "preview {k} never joined the queue ({} queued)", plane_queue());
                std::thread::sleep(Duration::from_millis(1));
            }
            workers.push(worker);
        }
        std::thread::sleep(Duration::from_millis(100));
        for (k, w) in workers.iter_mut().enumerate() {
            assert!(!w.wait(Duration::ZERO), "preview {k}'s plane landed while another held the queue");
        }
        drop(held);
        let mut landed: Vec<usize> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while landed.len() < workers.len() {
            assert!(Instant::now() < deadline, "only {landed:?} landed");
            for (k, w) in workers.iter_mut().enumerate() {
                if !landed.contains(&k) && w.wait(Duration::ZERO) {
                    landed.push(k);
                }
            }
            std::thread::yield_now();
        }
        assert_eq!(landed, vec![0, 1, 2], "planes landed out of request order");
        for ((c, w), worker) in worlds.iter().zip(workers.iter_mut()) {
            let view = w.view();
            let mut whole = vec![0u8; view.material.len()];
            sky_plane(c, view.material, 1, &mut whole);
            assert_eq!(worker.poll(), Some((1, whole)), "a queued plane is the whole plane");
        }
    }

    /// **A live world's plane is baked on every core the process may use but one**, not
    /// a capped pool: it runs only at start-up and on an edit, and the loop keeps the one.
    #[test]
    fn a_live_worlds_plane_takes_every_core_but_one() {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let worker = SkyWorker::spawn();
        assert_eq!(worker.threads, cores.saturating_sub(1).max(1), "{cores} cores");
    }

    fn flora(world: &World, stands: &[(i64, u32, Species)]) -> Flora {
        let mut flora = Flora::new(FloraConfig::default());
        for &(x, z, species) in stands {
            let wood = flora.config().species(species).wood_max;
            assert!(flora.apply(
                world,
                FloraCommand::Seed {
                    x,
                    z,
                    species,
                    wood
                }
            ));
        }
        flora
    }

    /// The ground under a crown is dimmed by exactly the layers whose discs are drawn
    /// above it, as the shade model multiplies them; the crown's own cells and anything
    /// outside its disc are not; two crowns over one column multiply.
    /// The per-curve grids mixed at a tick's gains are the one-grid build at those gains,
    /// to a byte; and a tick whose emitters and terrain did not move spreads nothing,
    /// whatever the gains do.
    #[test]
    fn the_curve_grids_mix_to_the_one_grid_build_and_spread_only_on_change() {
        let c = Config {
            width: 32,
            height: 8,
            depth: 12,
            ..Config::default()
        };
        let material: Vec<Material> = (0..c.width * c.height * c.depth)
            .map(|i| {
                let x = i % c.width;
                if (12..16).contains(&x) { Material::Rock } else { Material::Air }
            })
            .collect();
        let emitters: Vec<((u32, u32, u32), u8, [f32; 3])> = vec![
            ((6, 4, 6), 0, [0.05, 0.56, 0.94]),
            ((7, 4, 6), 3, [0.9, 0.6, 0.1]),
            ((8, 2, 5), 3, [0.9, 0.6, 0.1]),
            ((20, 1, 2), 1, [0.4, 0.9, 0.2]),
            ((21, 1, 3), 0, [0.2, 0.2, 0.7]),
            ((22, 6, 9), 16, [0.7, 0.3, 0.6]),
        ];
        let mut set = GlowSet::new(c.width, c.height, c.depth);
        set.set_terrain(&c, &material);
        let mut one = Glow::new(c.width, c.height, c.depth);
        one.set_terrain(&c, &material);
        let check = |set: &GlowSet, one: &mut Glow, gains: &[f32]| {
            let scaled = emitters
                .iter()
                .map(|&(v, k, rgb)| (v, rgb.map(|x| x * if k == 0 { 1.0 } else { gains[usize::from(k)] })));
            one.build(scaled, 0.5, 3);
            for (i, (a, b)) in set.bytes.iter().zip(&one.bytes).enumerate() {
                assert!(a.abs_diff(*b) <= 1, "byte {i}: mixed {a}, built {b}");
            }
        };
        let mut gains = vec![1.0f32; 17];
        assert_eq!(set.update(emitters.iter().copied(), 0.5, 3), 4, "steady and curves 1, 3, 16");
        set.mix(&gains);
        check(&set, &mut one, &gains);
        for (k, g) in gains.iter_mut().enumerate() {
            *g = 0.25 + 0.04 * k as f32;
        }
        assert_eq!(set.update(emitters.iter().copied(), 0.5, 3), 0, "nothing moved");
        let key = set.key;
        assert!(set.mix(&gains), "the candle moved the light");
        assert_ne!(set.key, key);
        check(&set, &mut one, &gains);
        assert!(!set.mix(&gains), "the same gains, the same bytes");
        // One curve's emitter moves: only its grid spreads.
        let mut moved = emitters.clone();
        moved[3].0 = (19, 1, 2);
        assert_eq!(set.update(moved.iter().copied(), 0.5, 3), 1);
    }

    #[test]
    fn the_canopy_plane_attenuates_straight_down_by_the_models_layers() {
        let c = Config {
            width: 32,
            height: 40,
            depth: 12,
            ..Config::default()
        };
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                set(&mut world, x, 1, z, Material::Soil);
            }
        }
        let flora = flora(
            &world,
            &[(8, 6, Species::Umbrellafrond), (9, 6, Species::Bloomcrown)],
        );
        let view = flora.view();
        let mut canopy = Canopy::new(c.width, c.depth);
        let mut plane = vec![0u8; c.width as usize * c.depth as usize * CANOPY_STEPS * 4];
        canopy.build(view, &mut plane);

        // What the shade model would multiply for a receiver on the ground at (x, z).
        let model = |x: i64, z: i64, y: u32| -> f64 {
            let mut t = 1.0;
            for s in view.stands {
                for l in view.layers(s) {
                    let (dx, dz) = (x - i64::from(s.site.x), z - i64::from(s.site.z));
                    let inside = ((dx * dx + dz * dz) as f64) <= l.radius_v * l.radius_v;
                    if inside && l.cell > i64::from(y) {
                        t *= (-l.optical_depth).exp();
                    }
                }
            }
            t
        };
        let (mut shaded, mut both) = (0, 0);
        for z in 0..c.depth {
            for x in 0..c.width {
                let want = model(i64::from(x), i64::from(z), 1);
                let got = Canopy::read(&plane, c.width, x, z, 1);
                assert!(
                    (f64::from(got) - want).abs() <= 1.0 / 255.0,
                    "ground at ({x}, {z}): the plane says {got}, the model {want}"
                );
                if want < 0.999 {
                    shaded += 1;
                }
                let stands_over = view
                    .stands
                    .iter()
                    .filter(|s| {
                        view.layers(s).any(|l| {
                            let (dx, dz) = (
                                i64::from(x) - i64::from(s.site.x),
                                i64::from(z) - i64::from(s.site.z),
                            );
                            ((dx * dx + dz * dz) as f64) <= l.radius_v * l.radius_v
                        })
                    })
                    .count();
                if stands_over == 2 {
                    both += 1;
                }
            }
        }
        assert!(shaded > 0, "the crowns shade some ground");
        assert!(both > 0, "the fixture overlaps its two crowns");
        // A crown's own cell is not under itself: at the highest disc's cell, nothing.
        let top = view
            .stands
            .iter()
            .flat_map(|s| view.layers(s).map(|l| l.cell))
            .max()
            .unwrap();
        assert_eq!(Canopy::read(&plane, c.width, 8, 6, top as u32), 1.0);
        // Far from both, open.
        assert_eq!(Canopy::read(&plane, c.width, 24, 1, 1), 1.0);
    }

    /// A stand's own cells are shaded by every other stand's layers above them and never
    /// by its own (the model never lets a stand shade itself); a mark (no stand) takes the
    /// whole column. A crown cell's pass chance spreads the column's transmission over its
    /// crown cells.
    #[test]
    fn a_plant_cell_is_not_shaded_by_its_own_stand() {
        let c = Config {
            width: 32,
            height: 40,
            depth: 12,
            ..Config::default()
        };
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                set(&mut world, x, 1, z, Material::Soil);
            }
        }
        let flora = flora(
            &world,
            &[(8, 6, Species::Umbrellafrond), (9, 6, Species::Bloomcrown)],
        );
        let view = flora.view();
        let mut canopy = Canopy::new(c.width, c.depth);
        let mut plane = vec![0u8; c.width as usize * c.depth as usize * CANOPY_STEPS * 4];
        canopy.build(view, &mut plane);
        // The model's product over the layers of every stand but `skip` above `y`.
        let model = |skip: Option<usize>, x: i64, z: i64, y: i64| -> f64 {
            let mut t = 1.0;
            for (i, s) in view.stands.iter().enumerate() {
                if Some(i) == skip {
                    continue;
                }
                for l in view.layers(s) {
                    let (dx, dz) = (x - i64::from(s.site.x), z - i64::from(s.site.z));
                    if ((dx * dx + dz * dz) as f64) <= l.radius_v * l.radius_v && l.cell > y {
                        t *= (-l.optical_depth).exp();
                    }
                }
            }
            t
        };
        let nibble = |v: f64| (v * 15.0).round() as u8;
        let (x, z, y) = (9u32, 6u32, 2u32);
        let all = model(None, 9, 6, 2);
        assert!(all < 0.9, "the fixture's column is shaded: {all}");
        for stand in 0..view.stands.len() {
            let others = model(Some(stand), 9, 6, 2);
            let byte = canopy.plant_byte(Some(stand), false, x, y, z);
            assert_eq!(byte & 15, nibble(others), "stand {stand}'s own cell");
            assert_eq!(byte >> 4, 0, "not a crown: no pass chance");
            assert!(others > all, "its own layers are divided out");
        }
        assert_eq!(canopy.plant_byte(None, false, x, y, z) & 15, nibble(all));
        // Three crown cells in the column share its transmission.
        canopy.count_crowns([(x, z), (x, z), (x, z)].into_iter());
        let ground = model(None, 9, 6, -1);
        assert_eq!(
            canopy.plant_byte(Some(0), true, x, y, z) >> 4,
            nibble(ground.powf(1.0 / 3.0))
        );
    }

    /// Five distinct layers over one column: the ground under all of them keeps the whole
    /// product, and the steps stay highest first.
    #[test]
    fn a_column_under_more_layers_than_steps_keeps_the_grounds_product() {
        let mut canopy = Canopy::new(1, 1);
        let layers = [(30u16, 0.9f32), (10, 0.8), (20, 0.7), (5, 0.6), (25, 0.5)];
        for (cell, t) in layers {
            canopy.add(0, cell, t);
        }
        let mut plane = vec![0u8; CANOPY_STEPS * 4];
        canopy.write(&mut plane);
        let all: f32 = layers.iter().map(|l| l.1).product();
        assert!((Canopy::read(&plane, 1, 0, 0, 1) - all).abs() <= 1.0 / 255.0);
        assert!((Canopy::read(&plane, 1, 0, 0, 26) - 0.9).abs() <= 1.0 / 255.0);
        assert!((Canopy::read(&plane, 1, 0, 0, 21) - 0.45).abs() <= 1.0 / 255.0);
        assert_eq!(Canopy::read(&plane, 1, 0, 0, 30), 1.0);
        let cells: Vec<u16> = (0..CANOPY_STEPS)
            .map(|k| {
                let at = (k / 2) * 8 + (k % 2) * 4;
                u16::from_le_bytes([plane[at], plane[at + 1]])
            })
            .collect();
        assert!(cells.windows(2).all(|p| p[0] > p[1]), "{cells:?}");
    }

    /// A crown above row 255 in a 320-row world lands in its own row rather than wrapping
    /// or clamping to 255, and a world within 256 rows keeps the same `(cell, transmission)`
    /// entries as the old byte plane.
    #[test]
    fn a_crown_above_row_255_in_a_tall_world_lands_in_its_own_row() {
        let c = Config {
            width: 16,
            height: 320,
            depth: 16,
            ..Config::default()
        };
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                for y in 0..=254 {
                    set(
                        &mut world,
                        x,
                        y,
                        z,
                        if y == 254 { Material::Soil } else { Material::Bedrock },
                    );
                }
            }
        }
        let flora = flora(&world, &[(8, 8, Species::Umbrellafrond)]);
        let view = flora.view();
        let high = view
            .stands
            .iter()
            .flat_map(|s| view.layers(s))
            .filter(|l| (-l.optical_depth).exp() < 1.0)
            .map(|l| l.cell)
            .max()
            .expect("the stand has a shading foliage layer");
        assert!(high > 255 && high < 320, "crown cell {high} is above row 255 in a 320-row world");

        let mut built = Canopy::new(c.width, c.depth);
        let mut plane = vec![0u8; c.width as usize * c.depth as usize * CANOPY_STEPS * 4];
        built.build(view, &mut plane);

        let mut updated = Canopy::new(c.width, c.depth);
        let mut inc_plane = vec![0u8; plane.len()];
        updated.update(view, &mut inc_plane, None);
        assert_eq!(plane, inc_plane, "update and build write the same tall-world canopy plane");

        let model_at = |y: i64| -> f64 {
            view.stands
                .iter()
                .flat_map(|s| view.layers(s))
                .filter(|l| l.cell > y)
                .map(|l| (-l.optical_depth).exp())
                .product()
        };
        let under = (high - 1) as u32;
        let want_under = model_at(i64::from(under));
        assert!(want_under < 0.99, "row {under} is under the crown");
        for y in [254u32, 255, under] {
            let want = model_at(i64::from(y));
            let got = Canopy::read(&plane, c.width, 8, 8, y);
            assert!(
                (f64::from(got) - want).abs() <= 1.0 / 255.0,
                "row {y}: plane reads {got}, model {want}"
            );
            assert_eq!(
                built.plant_byte(None, false, 8, y, 8) & 15,
                nibble(want as f32),
                "row {y}: non-owner plant byte"
            );
            assert_eq!(
                built.plant_byte(Some(0), false, 8, y, 8) & 15,
                15,
                "row {y}: own stand does not shade itself"
            );
        }
        assert_eq!(
            Canopy::read(&plane, c.width, 8, 8, high as u32),
            1.0,
            "the highest crown cell is not under itself"
        );
        // Every non-zero step cell in the column sits above row 254 (none wrapped to 0..254).
        let at_col = ((8 * (CANOPY_STEPS / 2)) * c.width as usize + 8) * 8;
        let top_cell = u16::from_le_bytes([plane[at_col], plane[at_col + 1]]);
        assert_eq!(i64::from(top_cell), high);
    }

    /// RB-PACK-2: on a torus a crown by the `z` seam shades the columns past it, and the
    /// change-only update writes the same plane as the full build (it once counted a disc
    /// across the seam 0 times when recomputing a column). A ring clips it in both.
    #[test]
    fn a_crown_by_the_z_seam_shades_past_it_in_the_update_as_in_the_build() {
        let c = Config { width: 16, height: 24, depth: 12, ..Config::default() };
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                set(&mut world, x, 1, z, Material::Soil);
            }
        }
        let flora = flora(&world, &[(8, 0, Species::Umbrellafrond), (3, 11, Species::Bloomcrown)]);
        let view = flora.view();
        let n = c.width as usize * c.depth as usize * CANOPY_STEPS * 4;
        for wrap in [true, false] {
            let mut built = Canopy::new(c.width, c.depth).wrapping_z(wrap);
            let mut plane = vec![0u8; n];
            built.build(view, &mut plane);
            let mut updated = Canopy::new(c.width, c.depth).wrapping_z(wrap);
            let mut inc_plane = vec![0u8; n];
            updated.update(view, &mut inc_plane, None);
            assert_eq!(plane, inc_plane, "wrap_z {wrap}: update and build write the same plane");
            // The fixture: the seam stand's crown reaches row z = depth - 1 only on the torus.
            let shaded = Canopy::read(&plane, c.width, 8, c.depth - 1, 2) < 1.0;
            assert_eq!(shaded, wrap, "wrap_z {wrap}: shade past the seam");
        }
    }

    /// RB-PACK-3: a stand across the `z` seam of a torus is not shaded by its own layers,
    /// as one inside is not: the same two stands placed across the seam and in the interior
    /// give the same plant bytes (each owner's and the ownerless), shifted. `Canopy::own`
    /// once measured `dz` without the wrap, so past the seam it divided out none of the
    /// stand's own layers and the stand shaded itself.
    #[test]
    fn a_stand_across_the_z_seam_gives_the_plant_bytes_of_one_inside_shifted() {
        let c = Config { width: 16, height: 24, depth: 12, ..Config::default() };
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                set(&mut world, x, 1, z, Material::Soil);
            }
        }
        let (w, h, d) = (c.width, c.height, c.depth);
        let n = w as usize * d as usize * CANOPY_STEPS * 4;
        // Every plant byte of the two stands placed at row `z0`, with their layers.
        let bytes = |z0: u32| -> (Vec<u8>, Vec<(i64, f64, f64)>, bool) {
            let flora = flora(&world, &[(8, z0, Species::Umbrellafrond), (9, z0, Species::Bloomcrown)]);
            let view = flora.view();
            let layers = view.stands.iter().flat_map(|s| view.layers(s).map(|l| (l.cell, l.radius_v, l.optical_depth))).collect();
            let mut canopy = Canopy::new(w, d).wrapping_z(true);
            let mut plane = vec![0u8; n];
            canopy.build(view, &mut plane);
            let crossed = Canopy::read(&plane, w, 8, (z0 + d - 1) % d, 2) < 1.0;
            let mut out = Vec::new();
            for owner in [Some(0), Some(1), None] {
                for y in 0..h {
                    for z in 0..d {
                        for x in 0..w {
                            out.push(canopy.plant_byte(owner, false, x, y, (z0 + z) % d));
                        }
                    }
                }
            }
            (out, layers, crossed)
        };
        let (seam, seam_layers, crossed) = bytes(0);
        let (inside, inside_layers, _) = bytes(6);
        assert_eq!(seam_layers, inside_layers, "fixture: the same stands wherever placed");
        assert!(crossed, "fixture: the seam stands' crowns reach past the seam");
        assert!(inside.iter().any(|&b| b & 15 < 15), "fixture: some plant byte is shaded");
        let per = (w * h * d) as usize;
        if let Some(i) = (0..seam.len()).find(|&i| seam[i] != inside[i]) {
            let (k, j) = (i / per, i % per);
            let (x, z, y) = (j as u32 % w, (j as u32 / w) % d, j as u32 / (w * d));
            panic!(
                "owner {:?}, ({x}, {y}, {z} from the stands' row): across the seam {}, inside {}",
                [Some(0), Some(1), None][k],
                seam[i],
                inside[i]
            );
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Canopy {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "steps"), &self.steps);
        r.vec(&child(path, "count"), &self.count);
        r.vec(&child(path, "discs"), &self.discs);
        r.vec(&child(path, "slot_of"), &self.slot_of);
        r.vec(&child(path, "crowns"), &self.crowns);
        r.vec(&child(path, "pass"), &self.pass);
        self.inc.heap_bytes(r, &child(path, "inc"));
        for v in &self.discs {
            r.vec(&child(path, "discs.items"), v);
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for CanopyInc {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "seen"), &self.seen);
        r.vec(&child(path, "k_of"), &self.k_of);
        r.vec(&child(path, "free"), &self.free);
        r.vec(&child(path, "cover"), &self.cover);
        r.vec(&child(path, "foot"), &self.foot);
        r.vec(&child(path, "dirty"), &self.dirty);
        r.vec(&child(path, "marked"), &self.marked);
        r.vec(&child(path, "scratch"), &self.scratch);
        crate::memory::map(r, &child(path, "by_id.payload_lower_bound"), &self.by_id);
        for v in &self.cover {
            r.vec(&child(path, "cover.items"), v);
        }
        for v in &self.foot {
            r.vec(&child(path, "foot.items"), v);
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Glow {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "total"), &self.total);
        r.vec(&child(path, "air"), &self.air);
        self.own_bytes(r, path);
    }
}

impl Glow {
    /// Everything but the terrain counts, which a [`GlowSet`]'s grids share.
    fn own_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "bytes"), &self.bytes);
        r.vec(&child(path, "light"), &self.light);
        r.vec(&child(path, "sources"), &self.sources);
        r.vec(&child(path, "seen"), &self.seen);
        crate::memory::deque(r, &child(path, "queue"), &self.queue);
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for GlowSet {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "bytes"), &self.bytes);
        r.vec(&child(path, "grids"), &self.grids);
        r.vec(&child(path, "live"), &self.live);
        r.vec(&child(path, "support"), &self.support);
        r.vec(&child(path, "union"), &self.union);
        r.vec(&child(path, "gains"), &self.gains);
        r.vec(&child(path, "buckets"), &self.buckets);
        r.vec(&child(path, "sum"), &self.sum);
        r.vec(&child(path, "footprint_seen"), &self.footprint_seen);
        r.vec(&child(path, "anim_src"), &self.anim_src);
        r.vec(&child(path, "anim"), &self.anim);
        r.vec(&child(path, "anim_in"), &self.anim_in);
        r.vec(&child(path, "anim_cells"), &self.anim_cells);
        r.vec(&child(path, "anim_prev"), &self.anim_prev);
        crate::memory::map(
            r,
            &child(path, "footprints.payload_lower_bound"),
            &self.footprints,
        );
        for (k, v) in self.grids.iter().enumerate() {
            if k == 0 {
                v.heap_bytes(r, &child(path, "grids.items"));
            } else {
                v.own_bytes(r, &child(path, "grids.items"));
            }
        }
        for v in &self.support {
            r.vec(&child(path, "support.items"), v);
        }
        for v in &self.buckets {
            r.vec(&child(path, "buckets.items"), v);
        }
        for v in self.footprints.values() {
            r.vec(&child(path, "footprints.values"), v);
        }
        crate::memory::deque(r, &child(path, "footprint_queue"), &self.footprint_queue);
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for SkyWorker {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.landed.heap_bytes(r, &child(path, "landed"));
    }
}
