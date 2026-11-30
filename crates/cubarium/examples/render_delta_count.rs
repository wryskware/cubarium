//! `render_delta_count` (RENDER-DELTA-COUNT): per sim tick, how much of what the picture reads
//! changes. A measurement, not a check.
//!
//! ```text
//! cargo run --release -p cubarium --example render_delta_count -- --save DIR \
//!     [--config config/desktop/terrarium.toml] [--set 'k = v']... [--dry 60] [--rain 60] \
//!     [--csv OUT.csv] [--keep-rain]
//! ```
//!
//! Loads an app save as `pack_oracle --save` does (the app's sim settings), ends its rain
//! event (unless `--keep-rain`), steps `--dry` ticks, forces a shower
//! (`force_rain(RainMode::Shower)`) and steps `--rain` more. No player edits. After every
//! tick each layer is diffed against itself one tick earlier (window 1) and ten ticks
//! earlier (window 10: sim at 10× shows ten ticks a picture).
//!
//! Layers, as the pack reads them (`SnapshotCopier::fill`, `Packer::prepare`/`fill`):
//! - Source fields, world order (`(y * depth + z) * width + x`): `material` (its byte),
//!   `free_water` (raw: any f64 bit; display: the texel's water byte, `water_byte`),
//!   `pore_water` (raw: `VoxelView::pore` bits; display: `pore_byte` on porous materials,
//!   0 elsewhere, as `texel_of`). Raw counts for window 10 are not kept (one f64 copy only):
//!   the CSV leaves them empty.
//! - The packed texels (`PackTap`, one change-only packer as the sink's; texture order):
//!   `texel` (any of the 4 bytes the GPU reads), split by byte as `texel_shape` (material,
//!   part, glyph), `texel_water`, `texel_pore`, `texel_style` (the slot byte), and by what
//!   stands there as `texel_plant` (a plant part either side) and `texel_fauna` (an animal
//!   part either side). Then `style_slots` (style table entries), and the planes `roof`
//!   (a byte a cell, texture order), `sky`, `canopy`, `glow` (the glow sources' volume),
//!   `glyphs`.
//! - Records: `stands` (flora stands, any field; no display split), `tufts` (the ground
//!   cover drawn as tufts, `voxel::tufts::Tufts`, as the snapshot draws them),
//!   `ground` (flora ground records), `vines` (the cover's face draws, by face), `burrs`,
//!   `clutches`, `animals` (raw: any field; display: the site moved, or born or gone).
//!
//! Output: CSV `tick,phase,layer,window,raw_cells,display_cells,bricks,bytes` (`bricks`:
//! 8³ bricks touched, empty for layers with no cell grid; `bytes`: a minimal change list,
//! a 4-byte index plus the display value per change, 8-byte id plus the record for
//! records) and a summary on stdout: median and p95 per layer, phase and window.

use std::collections::VecDeque;
use std::hash::Hash;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use cubarium::sink::gpu::voxel::oracle::PackTap;
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::voxel::{PART_ANIMAL_INTERIM, PART_SPROUT, PART_TRUNK, VoxelStyle};
use cubarium_voxel::Material;

const RING: usize = 10;
const WINDOWS: [usize; 2] = [1, RING];
const BRICK: usize = 8;
const CHUNK: usize = 1 << 16;

fn main() -> Result<()> {
    let mut config = PathBuf::from("config/desktop/terrarium.toml");
    let mut set: Vec<String> = Vec::new();
    let mut save: Option<PathBuf> = None;
    let (mut dry, mut rain) = (60usize, 60usize);
    let mut csv_path = PathBuf::from("render_delta_count.csv");
    let mut keep_rain = false;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().context("missing value");
        match k.as_str() {
            "--config" => config = v()?.into(),
            "--set" => set.push(v()?),
            "--save" => save = Some(v()?.into()),
            "--dry" => dry = v()?.parse()?,
            "--rain" => rain = v()?.parse()?,
            "--csv" => csv_path = v()?.into(),
            "--keep-rain" => keep_rain = true,
            _ => bail!("unknown argument {k}"),
        }
    }
    let save = save.context("--save DIR is required")?;
    let mut table: toml::Table = std::fs::read_to_string(&config)?.parse()?;
    for line in &set {
        let s: toml::Table = line.parse()?;
        for (k, v) in s {
            match (table.get_mut(&k), v) {
                (Some(toml::Value::Table(t)), toml::Value::Table(s)) => t.extend(s),
                (_, v) => {
                    table.insert(k, v);
                }
            }
        }
    }
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    // As pack_oracle --save: the app's load and sim settings.
    let p = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    let mut sim = cubarium_session::create::ready_sim(p.world, p.flora, p.fauna, cfg.sim.sim_config());
    cubarium_session::create::set_water_every(&mut sim, cfg.sim.water_every);
    cubarium_session::create::open_closed_outlet(&mut sim);
    if !keep_rain {
        let ended = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Clear);
        eprintln!("render_delta_count: rain event ended: {ended}");
    }
    cfg.sim.world = sim.world().view().config.clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut tap = PackTap::for_config(&cfg, proj, cubarium::voxel::load_models(&cfg), None);
    let candle = |tick: u64| tick as f64 / f64::from(cubarium_voxel::TICK_HZ);

    let c = cfg.sim.world.clone();
    let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
    let n = w * h * d;
    let (bw, bh, bd) = (w.div_ceil(BRICK), h.div_ceil(BRICK), d.div_ceil(BRICK));
    let nb = bw * bh * bd;
    // World order: (y * d + z) * w + x. Texture order: (z * h + y) * w + x.
    let brick_world = move |i: usize| {
        let (x, z, y) = (i % w, (i / w) % d, i / (w * d));
        (((z / BRICK) * bh + y / BRICK) * bw + x / BRICK) as u32
    };
    let brick_tex = move |i: usize| {
        let (x, y, z) = (i % w, (i / w) % h, i / (w * h));
        (((z / BRICK) * bh + y / BRICK) * bw + x / BRICK) as u32
    };
    eprintln!("render_delta_count: {w} x {h} x {d} = {n} cells, {nb} bricks; tick {}", sim.world().tick());

    // Pack until the sky plane is in, so the baseline is whole. World 5's CPU sky bake takes
    // minutes on every core: poll with a pack every 10 s, not every 5 ms, or the packs starve it
    // (P-32, pack_oracle's same wait).
    let started = Instant::now();
    loop {
        let wv = sim.world();
        tap.pack(&wv.view(), sim.flora().view(), sim.fauna().view(), candle(wv.tick()));
        if !tap.light_pending() {
            eprintln!("render_delta_count: sky plane in {:.0} s", started.elapsed().as_secs_f64());
            break;
        }
        if started.elapsed().as_secs() > 1800 {
            bail!("the sky plane never arrived in {:.0} s", started.elapsed().as_secs_f64());
        }
        std::thread::sleep(std::time::Duration::from_secs(10));
    }
    assert_eq!(tap.texels().len(), n, "the texel image is not the world's size");

    let mut csv = std::io::BufWriter::new(std::fs::File::create(&csv_path)?);
    writeln!(csv, "tick,phase,layer,window,raw_cells,display_cells,bricks,bytes")?;
    let mut rows: Vec<Row> = Vec::new();
    let bricks = Bricks::new(nb);
    let tex_bricks: Vec<Bricks> = (0..TEX_LAYERS.len()).map(|_| Bricks::new(nb)).collect();

    // Rings of display values (slot t % 10 holds tick t) and the last tick's raw values.
    let mut material = Ring::<u8>::new();
    let mut water = Ring::<u8>::new();
    let mut pore = Ring::<u8>::new();
    let mut texel = Ring::<u32>::new();
    let mut planes: Vec<Ring<u8>> = (0..5).map(|_| Ring::new()).collect();
    let mut styles: Ring<(VoxelStyle, u8)> = Ring::new();
    let (mut free_prev, mut pore_prev): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    let (mut free_now, mut pore_now): (Vec<f64>, Vec<f64>) = (vec![0.0; n], vec![0.0; n]);
    let mut scratch8: Vec<u8> = vec![0; n];
    let mut scratch32: Vec<u32> = vec![0; n];
    let mut tufts = cubarium::voxel::tufts::Tufts::default();
    let mut records: VecDeque<Records> = VecDeque::with_capacity(RING + 1);

    let total = dry + rain;
    for t in 0..=total {
        let phase = if t <= dry { "dry" } else { "rain" };
        let (mut sim_ms, mut pack_ms) = (0.0, 0.0);
        if t > 0 {
            if t == dry + 1 {
                let ok = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Shower);
                eprintln!("render_delta_count: a shower forced before tick {t}: {ok}");
            }
            let at = Instant::now();
            sim.step();
            sim_ms = at.elapsed().as_secs_f64() * 1e3;
            let wv = sim.world();
            pack_ms = tap.pack(&wv.view(), sim.flora().view(), sim.fauna().view(), candle(wv.tick()));
        }
        let at = Instant::now();
        let wv = sim.world();
        let view = wv.view();
        let flora = sim.flora().view();
        let fauna = sim.fauna().view();
        let mut emit = |layer: &str, window: usize, raw: Option<u64>, display: Option<u64>, bricks: Option<u64>, bytes: u64| -> Result<()> {
            let opt = |v: Option<u64>| v.map(|v| v.to_string()).unwrap_or_default();
            writeln!(csv, "{t},{phase},{layer},{window},{},{},{},{bytes}", opt(raw), opt(display), opt(bricks))?;
            rows.push(Row { phase, layer: layer.to_string(), window, display: display.or(raw).unwrap_or(0), bricks, bytes });
            Ok(())
        };

        // Material: raw is display.
        let mat: &[u8] = bytemuck::cast_slice::<Material, u8>(view.material);
        scratch8.copy_from_slice(mat);
        for win in WINDOWS {
            if let Some(old) = material.old(t, win) {
                let k = count(n, |i| scratch8[i] != old[i], &brick_world, &bricks);
                emit("material", win, Some(k), Some(k), Some(bricks.take()), k * 5)?;
            }
        }
        material.put(t, &mut scratch8);

        // Free water.
        free_now.copy_from_slice(view.free);
        scratch8.par_iter_mut().zip(free_now.par_iter()).for_each(|(b, &f)| *b = PackTap::water_byte(f));
        let raw1 = (t > 0).then(|| {
            let k = count(n, |i| free_now[i].to_bits() != free_prev[i].to_bits(), &brick_world, &bricks);
            bricks.take();
            k
        });
        for win in WINDOWS {
            if let Some(old) = water.old(t, win) {
                let k = count(n, |i| scratch8[i] != old[i], &brick_world, &bricks);
                emit("free_water", win, if win == 1 { raw1 } else { None }, Some(k), Some(bricks.take()), k * 5)?;
            }
        }
        water.put(t, &mut scratch8);
        std::mem::swap(&mut free_prev, &mut free_now);
        if free_now.len() != n {
            free_now = vec![0.0; n];
        }

        // Pore water.
        let mats = &view.config.materials;
        let matv = view.material;
        pore_now.par_chunks_mut(CHUNK).enumerate().for_each(|(ci, out)| {
            for (j, o) in out.iter_mut().enumerate() {
                *o = view.pore(ci * CHUNK + j);
            }
        });
        scratch8.par_iter_mut().enumerate().for_each(|(i, b)| {
            *b = if mats.pore_capacity(matv[i]) > 0.0 { PackTap::pore_byte(pore_now[i]) } else { 0 };
        });
        let raw1 = (t > 0).then(|| {
            let k = count(n, |i| pore_now[i].to_bits() != pore_prev[i].to_bits(), &brick_world, &bricks);
            bricks.take();
            k
        });
        for win in WINDOWS {
            if let Some(old) = pore.old(t, win) {
                let k = count(n, |i| scratch8[i] != old[i], &brick_world, &bricks);
                emit("pore_water", win, if win == 1 { raw1 } else { None }, Some(k), Some(bricks.take()), k * 5)?;
            }
        }
        pore.put(t, &mut scratch8);
        std::mem::swap(&mut pore_prev, &mut pore_now);
        if pore_now.len() != n {
            pore_now = vec![0.0; n];
        }

        // The packed texels.
        let tex = tap.texels();
        scratch32.par_iter_mut().zip(tex.par_iter()).for_each(|(o, x)| *o = u32::from_le_bytes(x.0));
        for win in WINDOWS {
            if let Some(old) = texel.old(t, win) {
                let ks = texel_diff(&scratch32, old, &brick_tex, &tex_bricks);
                for (q, name) in TEX_LAYERS.iter().enumerate() {
                    let size = if q == 0 { 4 } else { 1 };
                    emit(name, win, Some(ks[q]), Some(ks[q]), Some(tex_bricks[q].take()), ks[q] * (4 + size))?;
                }
            }
        }
        texel.put(t, &mut scratch32);

        // The style table.
        let (st, curves) = tap.styles();
        let mut cur: Vec<(VoxelStyle, u8)> = st.into_iter().zip(curves).collect();
        for win in WINDOWS {
            if let Some(old) = styles.old(t, win) {
                let k = cur.iter().zip(old).filter(|(a, b)| a != b).count() as u64;
                emit("style_slots", win, Some(k), Some(k), None, k * (1 + std::mem::size_of::<VoxelStyle>() as u64 + 1))?;
            }
        }
        styles.put(t, &mut cur);

        // The planes.
        for (q, (name, bytes)) in tap.planes().into_iter().enumerate() {
            let mut cur = bytes.to_vec();
            for win in WINDOWS {
                if let Some(old) = planes[q].old(t, win) {
                    let (k, b) = if cur.len() != old.len() {
                        (cur.len().max(old.len()) as u64, None)
                    } else if cur.len() == n {
                        let k = count(n, |i| cur[i] != old[i], &brick_tex, &bricks);
                        (k, Some(bricks.take()))
                    } else {
                        (cur.iter().zip(old).filter(|(a, b)| a != b).count() as u64, None)
                    };
                    emit(name, win, Some(k), Some(k), b, k * 5)?;
                }
            }
            planes[q].put(t, &mut cur);
        }

        // Records.
        tufts.update(flora, c.width, c.depth);
        let rec = Records {
            stands: flora.stands.iter().map(|s| (s.id, *s)).collect(),
            tufts: tufts.drawn().iter().map(|s| (s.id, *s)).collect(),
            ground: flora.ground.iter().cloned().enumerate().collect(),
            vines: flora.cover.draw().into_iter().map(|f| (f.face, f)).collect(),
            burrs: flora.burrs.iter().copied().enumerate().collect(),
            clutches: fauna.clutches.iter().copied().enumerate().collect(),
            animals: fauna.animals.iter().map(|a| (a.id, *a)).collect(),
            animal_sites: fauna.animals.iter().map(|a| (a.id, a.site)).collect(),
        };
        for win in WINDOWS {
            if t >= win
                && let Some(old) = records.get(records.len() - win)
            {
                let sz = |b: usize| 8 + b as u64;
                let k = keyed(&rec.stands, &old.stands);
                emit("stands", win, Some(k), None, None, k * sz(std::mem::size_of::<cubarium_voxel_flora::Stand>()))?;
                let k = keyed(&rec.tufts, &old.tufts);
                emit("tufts", win, Some(k), Some(k), None, k * sz(std::mem::size_of::<cubarium_voxel_flora::Stand>()))?;
                let k = keyed(&rec.ground, &old.ground);
                emit("ground", win, Some(k), None, None, k * sz(std::mem::size_of::<cubarium_voxel_flora::Ground>()))?;
                let k = keyed(&rec.vines, &old.vines);
                emit("vines", win, Some(k), Some(k), None, k * sz(std::mem::size_of::<cubarium_voxel_flora::FaceDraw>()))?;
                let k = keyed(&rec.burrs, &old.burrs);
                emit("burrs", win, Some(k), None, None, k * sz(std::mem::size_of::<cubarium_voxel_flora::Burr>()))?;
                let k = keyed(&rec.clutches, &old.clutches);
                emit("clutches", win, Some(k), None, None, k * sz(std::mem::size_of::<cubarium_voxel_fauna::Clutch>()))?;
                let raw = keyed(&rec.animals, &old.animals);
                let moved = keyed(&rec.animal_sites, &old.animal_sites);
                emit("animals", win, Some(raw), Some(moved), None, moved * sz(16))?;
            }
        }
        records.push_back(rec);
        if records.len() > RING {
            records.pop_front();
        }
        eprintln!(
            "render_delta_count: tick {t} ({phase}, world {}, raining {}): sim {sim_ms:.0} ms, pack {pack_ms:.0} ms, \
             diff {:.0} ms; {} stands, {} tufts, {} animals",
            view.tick,
            view.is_raining(),
            at.elapsed().as_secs_f64() * 1e3,
            flora.stands.len(),
            tufts.drawn().len(),
            fauna.animals.len()
        );
    }
    csv.flush()?;
    summary(&rows, n);
    eprintln!("render_delta_count: wrote {}", csv_path.display());
    Ok(())
}

/// The texel layers one texel compare counts, in order.
const TEX_LAYERS: [&str; 7] =
    ["texel", "texel_shape", "texel_water", "texel_pore", "texel_style", "texel_plant", "texel_fauna"];

/// Which of [`TEX_LAYERS`] a texel moving from `old` to `cur` counts in.
fn texel_flags(cur: u32, old: u32) -> [bool; 7] {
    let (a, b) = (cur.to_le_bytes(), old.to_le_bytes());
    let part = |x: [u8; 4]| (x[0] >> 2) & 0x07;
    let plant = |p: u8| (PART_TRUNK..=PART_SPROUT).contains(&p);
    let fauna = |p: u8| p == PART_ANIMAL_INTERIM;
    let any = cur != old;
    [
        any,
        a[0] != b[0],
        a[1] != b[1],
        a[2] != b[2],
        a[3] != b[3],
        any && (plant(part(a)) || plant(part(b))),
        any && (fauna(part(a)) || fauna(part(b))),
    ]
}

fn texel_diff(cur: &[u32], old: &[u32], brick: &(dyn Fn(usize) -> u32 + Sync), bricks: &[Bricks]) -> [u64; 7] {
    cur.par_chunks(CHUNK)
        .zip(old.par_chunks(CHUNK))
        .enumerate()
        .map(|(ci, (a, b))| {
            let mut k = [0u64; 7];
            let mut last = [u32::MAX; 7];
            for j in 0..a.len() {
                if a[j] == b[j] {
                    continue;
                }
                let br = brick(ci * CHUNK + j);
                for (q, on) in texel_flags(a[j], b[j]).into_iter().enumerate() {
                    if on {
                        k[q] += 1;
                        if last[q] != br {
                            bricks[q].mark(br);
                            last[q] = br;
                        }
                    }
                }
            }
            k
        })
        .reduce(|| [0; 7], |mut x, y| {
            for q in 0..7 {
                x[q] += y[q];
            }
            x
        })
}

/// Cells `0..n` where `changed`, counted in parallel, their bricks marked.
fn count(n: usize, changed: impl Fn(usize) -> bool + Sync, brick: &(dyn Fn(usize) -> u32 + Sync), bricks: &Bricks) -> u64 {
    (0..n.div_ceil(CHUNK))
        .into_par_iter()
        .map(|ci| {
            let mut k = 0;
            let mut last = u32::MAX;
            for i in ci * CHUNK..((ci + 1) * CHUNK).min(n) {
                if changed(i) {
                    k += 1;
                    let br = brick(i);
                    if br != last {
                        bricks.mark(br);
                        last = br;
                    }
                }
            }
            k
        })
        .sum()
}

/// Records whose value differs between `cur` and `old` by key, those born and those gone.
fn keyed<K: Hash + Eq + Copy, V: PartialEq>(cur: &[(K, V)], old: &[(K, V)]) -> u64 {
    let was: FxHashMap<K, &V> = old.iter().map(|(k, v)| (*k, v)).collect();
    let mut k = 0;
    let mut seen = 0;
    for (key, v) in cur {
        match was.get(key) {
            Some(o) => {
                seen += 1;
                if *o != v {
                    k += 1;
                }
            }
            None => k += 1,
        }
    }
    k + (was.len() - seen) as u64
}

/// A bitset of bricks, marked from many threads.
struct Bricks(Vec<AtomicU64>);

impl Bricks {
    fn new(n: usize) -> Bricks {
        Bricks((0..n.div_ceil(64)).map(|_| AtomicU64::new(0)).collect())
    }
    fn mark(&self, b: u32) {
        let (w, bit) = (b as usize / 64, 1u64 << (b % 64));
        if self.0[w].load(Ordering::Relaxed) & bit == 0 {
            self.0[w].fetch_or(bit, Ordering::Relaxed);
        }
    }
    /// The bricks marked, and clear.
    fn take(&self) -> u64 {
        self.0.iter().map(|x| u64::from(x.swap(0, Ordering::Relaxed).count_ones())).sum()
    }
}

/// The display values of the last ten ticks: slot `t % 10` holds tick `t`.
struct Ring<T> {
    slots: Vec<Vec<T>>,
}

impl<T: Clone + Default> Ring<T> {
    fn new() -> Ring<T> {
        Ring { slots: (0..RING).map(|_| Vec::new()).collect() }
    }
    /// Tick `t - win`'s values, if held.
    fn old(&self, t: usize, win: usize) -> Option<&[T]> {
        if t < win || win > RING {
            return None;
        }
        let s = &self.slots[(t - win) % RING];
        (!s.is_empty()).then_some(s.as_slice())
    }
    /// Hold `v` as tick `t`'s; `v` gets the slot's old buffer back to reuse.
    fn put(&mut self, t: usize, v: &mut Vec<T>) {
        std::mem::swap(&mut self.slots[t % RING], v);
        // The ring's first laps hand back an empty slot: a scratch the held one's size.
        v.resize(self.slots[t % RING].len(), T::default());
    }
}

struct Records {
    stands: Vec<(u64, cubarium_voxel_flora::Stand)>,
    tufts: Vec<(u64, cubarium_voxel_flora::Stand)>,
    ground: Vec<(usize, cubarium_voxel_flora::Ground)>,
    vines: Vec<(cubarium_voxel_flora::Face, cubarium_voxel_flora::FaceDraw)>,
    burrs: Vec<(usize, cubarium_voxel_flora::Burr)>,
    clutches: Vec<(usize, cubarium_voxel_fauna::Clutch)>,
    animals: Vec<(u64, cubarium_voxel_fauna::Animal)>,
    animal_sites: Vec<(u64, cubarium_voxel_flora::Site)>,
}

struct Row {
    phase: &'static str,
    layer: String,
    window: usize,
    display: u64,
    bricks: Option<u64>,
    bytes: u64,
}

fn summary(rows: &[Row], n: usize) {
    let mut keys: Vec<(String, &str, usize)> = Vec::new();
    for r in rows {
        let k = (r.layer.clone(), r.phase, r.window);
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    println!("render_delta_count: {n} cells. median / p95 per tick (display changes; raw where no display split)");
    println!("{:<14} {:<5} {:>3}  {:>21}  {:>17}  {:>15}  {:>21}", "layer", "phase", "win", "changed", "share %", "bricks", "bytes");
    for (layer, phase, win) in keys {
        let sel: Vec<&Row> = rows.iter().filter(|r| r.layer == layer && r.phase == phase && r.window == win).collect();
        let q = |mut v: Vec<f64>| -> (f64, f64) {
            v.sort_by(|a, b| a.total_cmp(b));
            let at = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
            (at(0.5), at(0.95))
        };
        let (c50, c95) = q(sel.iter().map(|r| r.display as f64).collect());
        let cell_layer = sel.iter().all(|r| r.bricks.is_some());
        let share = if cell_layer { format!("{:.4} / {:.4}", 100.0 * c50 / n as f64, 100.0 * c95 / n as f64) } else { "-".into() };
        let br = if sel.iter().all(|r| r.bricks.is_some()) {
            let (a, b) = q(sel.iter().map(|r| r.bricks.unwrap_or(0) as f64).collect());
            format!("{a:.0} / {b:.0}")
        } else {
            "-".into()
        };
        let (b50, b95) = q(sel.iter().map(|r| r.bytes as f64).collect());
        println!("{layer:<14} {phase:<5} {win:>3}  {:>21}  {share:>17}  {br:>15}  {:>21}", format!("{c50:.0} / {c95:.0}"), format!("{b50:.0} / {b95:.0}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texel_counts_in_the_byte_it_moved_and_the_part_it_held() {
        // byte 0: material 1, part 1 (trunk); byte 1 water 10.
        let old = u32::from_le_bytes([1 | (PART_TRUNK << 2), 10, 0, 0]);
        let cur = u32::from_le_bytes([1, 10, 0, 0]);
        assert_eq!(texel_flags(cur, old), [true, true, false, false, false, true, false]);
        assert_eq!(texel_flags(old, old), [false; 7]);
        let wet = u32::from_le_bytes([1, 11, 0, 0]);
        assert_eq!(texel_flags(wet, cur), [true, false, true, false, false, false, false]);
    }

    #[test]
    fn keyed_counts_changes_births_and_deaths() {
        let old = [(1u64, 1.0), (2, 2.0), (3, 3.0)];
        let cur = [(1u64, 1.0), (2, 2.5), (4, 4.0)];
        assert_eq!(keyed(&cur, &old), 3);
    }

    #[test]
    fn the_ring_holds_ten_ticks_back() {
        let mut r = Ring::<u8>::new();
        for t in 0..12 {
            let mut v = vec![t as u8];
            if t >= 10 {
                assert_eq!(r.old(t, 10), Some(&[(t - 10) as u8][..]));
            }
            if t >= 1 {
                assert_eq!(r.old(t, 1), Some(&[(t - 1) as u8][..]));
            }
            r.put(t, &mut v);
        }
    }
}
