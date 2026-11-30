//! STEP3-GPU-TESTS: independent checks of the local GPU plant updates (STEP3 package D).
//!
//! The law: after any sequence of plant upserts, removals, leaves, expiries, recolours and
//! terrain changes, the incrementally updated feed holds the same drawable state as a full
//! rebuild (cells, keys, claim bins and their winners, plant bytes and crown edges, resolved
//! colours, canopy and crown counts, glow, the emitter table, the draw's slot planes and its
//! cell count), and the work it reports is bounded by what changed.
//!
//! Two oracles. A **cold** feed installed from the final records (no history), used whenever
//! no fade start was captured: a retarget's captured start is history the records do not
//! carry. A **full-replay twin** fed the same calls that rebuilds every stand and page each
//! frame (the feed's own full path, forced by setting the bend exponent away and back, which
//! leaves the exponent and so the picture unchanged). The work bounds come from geometry
//! worked here: the slots whose records changed, and the bricks within one cell of any cell
//! those slots' records (in any quarter turn) can hold. Skips without a GPU.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use crate::plants::{cell_scale, unpack_cell};
use crate::voxel::{VoxelStyle, brick_of};
use crate::wgpu_backend::Gpu;
use crate::wgpu_backend::life_feed::{
    BIT_ALIVE, BIT_LEAVING, BIT_RETURN, BIT_SETTLED, FULL, GpuInstance, KeyLayout, LAYERS, LifeFeed, LifeRead,
    LifeTiming, LifeWind, ORDER_SHIFT, SPECIES_SHIFT, ShapeCell, ShapeLib, fill_q24, pack_anchor, pack_disc,
    pack_look, pack_order, read_words, split_id,
};

/// Neither axis a whole number of bricks: the last brick on x and on z is partial, and the
/// ring's x seam and the torus z seam both fall inside it.
const DIMS: (u32, u32, u32) = (60, 24, 44);
const KEYS: KeyLayout = KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 };
/// Every `ModelKey` index a stand of species 1 or 2 can name: a mixed-radix code of species
/// (3), class (5), material, band, wilt level, accent state (4), lip (3) and cured (2).
const KEY_COUNT: u32 = 3 * 5 * 8 * 4 * 5 * 4 * 3 * 2;
const TIMING: LifeTiming = LifeTiming { fade_s: 2.0, grow_s: 0.5, jitter: 0.0, colour_fade_s: 2.0 };
const SOLID: [u32; 8] = [1 << 1, 0, 0, 0, 0, 0, 0, 0];

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

// --- shapes ---------------------------------------------------------------------------------

struct Lib {
    lib: ShapeLib,
    /// Each shape's cells, as pushed (the tests' own copy, for footprints).
    cells: Vec<Vec<ShapeCell>>,
    stem: u32,
    sprout: u32,
    bush: u32,
    bush_plus: u32,
    bush5: u32,
    tree: u32,
    wide: u32,
    empty: u32,
}

impl Lib {
    fn drawn(&self) -> [u32; 6] {
        [self.stem, self.sprout, self.bush, self.bush5, self.tree, self.wide]
    }
}

fn trunk(h: i32) -> Vec<ShapeCell> {
    (0..h).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: (dy * 9000) as u16 }).collect()
}

fn crown(v: &mut Vec<ShapeCell>, r: i32, dy: i32, tag: u8, material: u8) {
    for dx in -r..=r {
        for dz in -r..=r {
            v.push(ShapeCell { offset: [dx, dy, dz], tag, material, rank: (dy * 9000) as u16 });
        }
    }
}

fn library() -> Lib {
    let mut lib = ShapeLib::new(KEYS);
    let mut cells = Vec::new();
    let mut push = |v: Vec<ShapeCell>| {
        let top = v.iter().map(|c| c.offset[1]).max().unwrap_or(0);
        let id = lib.push(&v, top, None).unwrap();
        assert_eq!(id as usize, cells.len());
        cells.push(v);
        id
    };
    let stem = push(trunk(1));
    let sprout = push(trunk(2));
    let bush = push({
        let mut v = trunk(2);
        crown(&mut v, 1, 2, 0x10, 2);
        v
    });
    let bush_plus = push({
        let mut v = trunk(2);
        crown(&mut v, 1, 2, 0x10, 2);
        v.push(ShapeCell { offset: [2, 2, 0], tag: 0x10, material: 2, rank: 18000 });
        v
    });
    let bush5 = push({
        let mut v = trunk(2);
        crown(&mut v, 2, 2, 0x10, 2);
        v
    });
    let tree = push({
        let mut v = trunk(4);
        crown(&mut v, 2, 4, 0x10, 2);
        crown(&mut v, 1, 5, 0x11, 3);
        v
    });
    let wide = push({
        let mut v = trunk(1);
        for dx in -3..=3 {
            v.push(ShapeCell { offset: [dx, 1, 0], tag: 0x10, material: 2, rank: 9000 });
        }
        v
    });
    let empty = push(Vec::new());
    Lib { lib, cells, stem, sprout, bush, bush_plus, bush5, tree, wide, empty }
}

// --- records --------------------------------------------------------------------------------

/// A settled stand: its site the anchor's column, its stamp order the anchor's `y` and `layer`.
fn stand(slot: u32, id: u64, shape: u32, at: (u32, u32, u32), layer: u32, wilt: u8) -> GpuInstance {
    let look = pack_look(wilt, 0, false, false);
    GpuInstance {
        slot,
        id: split_id(id),
        anchor: pack_anchor(at.0, at.1, at.2),
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | 1 << SPECIES_SHIFT | pack_order(at.1, layer),
        look: look | look << 8,
        fill: [FULL; LAYERS],
        prev_fill: [FULL; LAYERS],
        site: at.0 | at.2 << 16,
        ..GpuInstance::default()
    }
}

fn anchor_of(r: &GpuInstance) -> (u32, u32, u32) {
    (r.anchor & 4095, (r.anchor >> 12) & 1023, r.anchor >> 22)
}

/// The stamp order a record claims with: its site and its order bits.
fn order_of(r: &GpuInstance) -> (u32, u32) {
    (r.site, r.bits >> ORDER_SHIFT)
}

/// Draws its geometry as it stands (a colour fade aside): nothing arriving, leaving,
/// returning or thinning.
fn still(r: &GpuInstance) -> bool {
    r.alive() && r.bits & (BIT_LEAVING | BIT_RETURN) == 0 && r.shape == r.prev_shape && r.fill == r.prev_fill
}

/// Bricks within one cell of any cell `r`'s current or previous shape can hold, in any
/// quarter turn, ignoring thinning: a superset of every claim page a change of `r` may need.
fn halo_bricks(lib: &Lib, r: &GpuInstance, out: &mut BTreeSet<u32>) {
    if !r.alive() {
        return;
    }
    let (w, h, d) = (DIMS.0 as i32, DIMS.1 as i32, DIMS.2 as i32);
    let (ax, ay, az) = anchor_of(r);
    for id in [r.shape, r.prev_shape] {
        for c in lib.cells.get(id as usize).into_iter().flatten() {
            let [dx, dy, dz] = c.offset;
            for (rx, rz) in [(dx, dz), (dz, -dx), (-dx, -dz), (-dz, dx)] {
                for ex in -1..=1 {
                    for ey in -1..=1 {
                        for ez in -1..=1 {
                            let y = ay as i32 + dy + ey;
                            if !(0..h).contains(&y) {
                                continue;
                            }
                            let x = (ax as i32 + rx + ex).rem_euclid(w);
                            let z = (az as i32 + rz + ez).rem_euclid(d);
                            out.insert(brick_of(DIMS.0, DIMS.1, x as u32, y as u32, z as u32));
                        }
                    }
                }
            }
        }
    }
}

/// Bricks holding the cells of an unturned, unthinned, settled record (no halo).
fn footprint_bricks(lib: &Lib, r: &GpuInstance) -> BTreeSet<u32> {
    let (ax, ay, az) = anchor_of(r);
    let mut out = BTreeSet::new();
    for c in &lib.cells[r.shape as usize] {
        let [dx, dy, dz] = c.offset;
        let y = ay as i32 + dy;
        if !(0..DIMS.1 as i32).contains(&y) {
            continue;
        }
        let x = (ax as i32 + dx).rem_euclid(DIMS.0 as i32) as u32;
        let z = (az as i32 + dz).rem_euclid(DIMS.2 as i32) as u32;
        out.insert(brick_of(DIMS.0, DIMS.1, x, y as u32, z));
    }
    out
}

// --- colour rows and terrain ----------------------------------------------------------------

fn mix32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

/// Key `key`'s row under recolour `salt`: some rows emit, so the emissive bits and the glow
/// follow recolours.
fn row(key: u32, salt: u32) -> VoxelStyle {
    let h = mix32(key ^ salt.wrapping_mul(0x9E37_79B9));
    let c = |s: u32| ((h >> s) & 255) as f32 / 255.0;
    let mut st = VoxelStyle::new([c(0), c(8), c(16)], [c(4), c(12), c(20)], [c(2), c(10), c(18)]);
    if h % 7 == 0 {
        st.emit = [c(1), c(9), c(17), 0.0];
    }
    st
}

fn all_rows(salts: &[u32]) -> Vec<(u32, VoxelStyle)> {
    salts.iter().enumerate().map(|(k, &s)| (k as u32, row(k as u32, s))).collect()
}

/// Two terrain lanes (code per voxel): all air, and a solid slab at y 4 over x 5..=9 and
/// x 56..=59 (the partial brick at the seam), every z: where bushes rooted at y 2 hold crowns.
struct Lanes {
    air: wgpu::Buffer,
    slab: wgpu::Buffer,
}

impl Lanes {
    fn new(gpu: &Gpu) -> Lanes {
        let (w, h, d) = DIMS;
        let make = |label, solid: bool| {
            let mut words = vec![0u32; (w * h * d) as usize];
            if solid {
                for z in 0..d {
                    for x in (5..=9).chain(56..=59) {
                        words[((z * h + 4) * w + x) as usize] = 1;
                    }
                }
            }
            let b = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (words.len() * 4) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&b, 0, bytemuck::cast_slice(&words));
            b
        };
        Lanes { air: make("air lane", false), slab: make("slab lane", true) }
    }
    fn pick(&self, slab: bool) -> &wgpu::Buffer {
        if slab { &self.slab } else { &self.air }
    }
}

fn dirty_buffer(gpu: &Gpu) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("independent dirty bricks"),
        size: 64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

// --- what a frame leaves --------------------------------------------------------------------

/// [`LifeRead`] without what only its storage layout decides: per slot its cell count (an
/// incremental directory keeps empty trailing slots), and each brick's claimants as a set.
#[derive(Clone, Debug, PartialEq)]
struct Norm {
    cells: Vec<[u32; 4]>,
    keys: Vec<u32>,
    prev_keys: Vec<u32>,
    counts: BTreeMap<u32, u32>,
    bins: Vec<Vec<[u32; 4]>>,
}

fn norm(r: &LifeRead) -> Norm {
    let mut counts = BTreeMap::new();
    for (s, w) in r.offsets.windows(2).enumerate() {
        if w[1] > w[0] {
            counts.insert(s as u32, w[1] - w[0]);
        }
    }
    let bins = r
        .bin_offsets
        .windows(2)
        .map(|w| {
            let mut v = r.bin_cells[w[0] as usize..w[1] as usize].to_vec();
            v.sort_unstable();
            v
        })
        .collect();
    Norm { cells: r.cells.clone(), keys: r.keys.clone(), prev_keys: r.prev_keys.clone(), counts, bins }
}

struct Snap {
    norm: Norm,
    colours: Vec<[f32; 16]>,
    canopy: Vec<u32>,
    glow: Vec<u8>,
    emit: Vec<[u32; 4]>,
    /// Live slots' draw planes: tip, `t0`, gain and captured region (raw bits).
    planes: BTreeMap<u32, [u32; 4]>,
    drawn: u32,
}

fn wind(clock: f32) -> LifeWind {
    LifeWind { breeze: crate::plants::Breeze::default(), seconds: f64::from(clock), rain: [0.0; 3] }
}

/// One host frame: expansion, the terrain lane when it changed, canopy, plant bytes, glow,
/// emitter table and draw, then everything they left read back.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32, dirty: Option<&wgpu::Buffer>, lane: Option<&wgpu::Buffer>) -> Snap {
    let mut e = gpu.encoder("independent local frame");
    f.record_expand(gpu, &mut e, dirty).unwrap();
    if let Some(lane) = lane {
        f.record_glow_terrain(gpu, &mut e, lane, SOLID).unwrap();
    }
    let canopy = f.record_canopy(gpu, &mut e, clock, dirty).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_glow(gpu, &mut e, clock, &[1.0; 20]).unwrap();
    let emit = f.record_emit_table(gpu, &mut e, clock).unwrap();
    let draw = f.record_draw(gpu, &mut e, clock, &wind(clock), &[1.0; 20]).unwrap();
    gpu.queue.submit([e.finish()]);
    let errors = gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    let read = f.read(gpu).unwrap();
    let cols = u64::from(DIMS.0 * DIMS.2);
    let colours = f
        .resolve_colours(gpu, clock)
        .unwrap()
        .iter()
        .map(|s| {
            let mut v = [0.0; 16];
            for (i, part) in [s.wood, s.crown, s.heart, s.emit].iter().enumerate() {
                v[4 * i..4 * i + 4].copy_from_slice(part);
            }
            v
        })
        .collect();
    let mut emit_entries: Vec<[u32; 4]> =
        if emit.cap == 0 { Vec::new() } else { f.read_emit_table(gpu, emit.cap).unwrap() };
    emit_entries.retain(|e| e[0] != 0);
    emit_entries.sort_unstable();
    let cap = draw.out.slot_cap as usize;
    let words = read_words(gpu, &draw.slots, (6 * cap * 4) as u64).unwrap();
    let mut planes = BTreeMap::new();
    for s in 0..draw.out.slots as usize {
        if f.record(s as u32).alive() {
            planes.insert(s as u32, [words[s], words[cap + s], words[2 * cap + s], words[3 * cap + s]]);
        }
    }
    let drawn = read_words(gpu, &draw.args, 16).unwrap()[1];
    Snap {
        norm: norm(&read),
        colours,
        canopy: read_words(gpu, &canopy.buffer, 9 * cols * 4).unwrap(),
        glow: f.read_glow(gpu).unwrap(),
        emit: emit_entries,
        planes,
        drawn,
    }
}

fn first_diff<T: PartialEq + std::fmt::Debug>(what: &str, a: &[T], b: &[T]) -> Option<String> {
    let i = a.iter().zip(b).position(|(x, y)| x != y);
    match i {
        Some(i) => Some(format!("{what}: first difference at {i} of {}/{}: {:?} vs {:?}", a.len(), b.len(), a[i], b[i])),
        None if a.len() != b.len() => Some(format!("{what}: {} vs {} entries", a.len(), b.len())),
        None => None,
    }
}

fn brick_xyz(b: u32) -> (u32, u32, u32) {
    let (bw, bh, _) = crate::voxel::brick_dims(DIMS.0, DIMS.1, DIMS.2);
    (b % bw, (b / bw) % bh, b / (bw * bh))
}

/// Every difference between two frames' state, empty when they draw the same.
fn differences(a: &Snap, b: &Snap) -> Vec<String> {
    let mut out = Vec::new();
    let (n, m) = (&a.norm, &b.norm);
    out.extend(first_diff("cells", &n.cells, &m.cells));
    out.extend(first_diff("keys", &n.keys, &m.keys));
    out.extend(first_diff("previous keys", &n.prev_keys, &m.prev_keys));
    if n.counts != m.counts {
        out.push(format!("per-slot cell counts: {:?} vs {:?}", n.counts, m.counts));
    }
    for (i, (x, y)) in n.bins.iter().zip(&m.bins).enumerate() {
        if x != y {
            out.push(format!("claim bins of brick {i} {:?}: {x:?} vs {y:?}", brick_xyz(i as u32)));
            break;
        }
    }
    if n.bins.len() != m.bins.len() {
        out.push(format!("{} vs {} bricks", n.bins.len(), m.bins.len()));
    }
    let close = a.colours.len() == b.colours.len()
        && a.colours.iter().zip(&b.colours).all(|(x, y)| x.iter().zip(y).all(|(p, q)| (p - q).abs() <= 1e-5));
    if !close {
        let i = a.colours.iter().zip(&b.colours).position(|(x, y)| x != y);
        out.push(format!("resolved colours ({} vs {}) differ first at {i:?}", a.colours.len(), b.colours.len()));
    }
    out.extend(first_diff("canopy and crown counts", &a.canopy, &b.canopy));
    out.extend(first_diff("glow", &a.glow, &b.glow));
    out.extend(first_diff("emitter table entries", &a.emit, &b.emit));
    if a.planes != b.planes {
        let s = a.planes.iter().find(|(s, p)| b.planes.get(s) != Some(p));
        out.push(format!("slot planes differ: {s:?} vs {:?}", s.and_then(|(s, _)| b.planes.get(s))));
    }
    if a.drawn != b.drawn {
        out.push(format!("draw count {} vs {}", a.drawn, b.drawn));
    }
    out
}

fn assert_same(a: &Snap, b: &Snap, what: &str) {
    let d = differences(a, b);
    assert!(d.is_empty(), "{what}:\n  {}", d.join("\n  "));
}

fn new_feed(gpu: &Gpu, lib: &Lib, salts: &[u32]) -> LifeFeed {
    let mut f = LifeFeed::new(gpu, DIMS, true, &lib.lib).unwrap();
    f.set_timing(TIMING);
    f.colour_rows(&all_rows(salts));
    f
}

/// A feed installed from `records` alone, its rows and lane as given, drawn at `clock`.
fn cold(gpu: &Gpu, lib: &Lib, salts: &[u32], records: &[GpuInstance], clock: f32, lane: Option<&wgpu::Buffer>) -> Snap {
    let mut f = new_feed(gpu, lib, salts);
    let live: Vec<GpuInstance> = records.iter().copied().filter(|r| r.alive()).collect();
    f.upsert(&live);
    frame(gpu, &mut f, clock, None, lane)
}

// --- the property: random edit sequences ----------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as u64) as usize]
    }
}

const SLOTS: u32 = 20;

/// An anchor near a seam, a brick border, the world's top (where a tree is clipped) or
/// anywhere.
fn random_anchor(rng: &mut Rng) -> (u32, u32, u32) {
    let x = if rng.below(4) == 0 { rng.below(u64::from(DIMS.0)) as u32 } else { rng.pick(&[0, 1, 2, 57, 58, 59, 5, 6, 7, 8, 9, 10, 30]) };
    let z = if rng.below(3) == 0 { rng.below(u64::from(DIMS.2)) as u32 } else { rng.pick(&[0, 1, 42, 43, 7, 8, 20]) };
    (x, rng.pick(&[2, 2, 3, 19]), z)
}

/// `r` placed at a random anchor whose stamp order no other live stand holds (one stand a site
/// and face layer, as the stamp has it), or `None`.
fn place(rng: &mut Rng, f: &LifeFeed, mut r: GpuInstance) -> Option<GpuInstance> {
    for _ in 0..8 {
        let at = random_anchor(rng);
        let layer = rng.below(4) as u32;
        r.anchor = pack_anchor(at.0, at.1, at.2);
        r.site = at.0 | at.2 << 16;
        r.bits = (r.bits & !(0xFFFF << ORDER_SHIFT)) | pack_order(at.1, layer);
        let taken = (0..SLOTS).any(|s| s != r.slot && f.record(s).alive() && order_of(&f.record(s)) == order_of(&r));
        if !taken {
            return Some(r);
        }
    }
    None
}

fn random_fill(rng: &mut Rng) -> u32 {
    rng.pick(&[FULL, FULL, fill_q24(0.6), fill_q24(0.3)])
}

fn fresh(rng: &mut Rng, lib: &Lib, f: &LifeFeed, slot: u32, id: u64, clock: f32) -> Option<GpuInstance> {
    let shape = rng.pick(&lib.drawn());
    // Mostly one species and wilt, so neighbouring crowns often share a style and their
    // outlines join across brick borders and seams.
    let mut r = stand(slot, id, shape, (0, 0, 0), 0, rng.pick(&[1, 1, 1, 2, 0]));
    r.bits = BIT_ALIVE | rng.below(4) as u32 | rng.pick(&[1, 1, 1, 2]) << SPECIES_SHIFT;
    if rng.below(3) == 0 {
        r.bits |= BIT_SETTLED;
    }
    r.fill[0] = random_fill(rng);
    r.fill[1] = random_fill(rng);
    r.prev_fill = r.fill;
    r.wind = [rng.below(60) as f32, rng.pick(&[0.0, 0.6, 1.5]), 0.3];
    if rng.below(4) == 0 {
        r.emit = 1 << 8;
    }
    let mut r = place(rng, f, r)?;
    if (shape == lib.bush || shape == lib.tree) && rng.below(3) == 0 {
        let top = lib.cells[shape as usize].iter().map(|c| c.offset[1]).max().unwrap() as u32;
        r.discs[0] = pack_disc((anchor_of(&r).1 + top) as u16, 400, 2, 4);
    }
    if rng.below(2) == 0 {
        // Arriving from nothing.
        r.prev_shape = lib.empty;
        r.bits &= !BIT_SETTLED;
        r.t0 = clock;
    }
    Some(r)
}

#[derive(Default)]
struct Tally {
    steps: usize,
    cold: usize,
    captured: usize,
    geometry: u64,
    appearance: u64,
    claim_pages: u64,
    dirty_checked: usize,
    ops: BTreeMap<&'static str, usize>,
}

struct World {
    salts: Vec<u32>,
    slab: bool,
    next_id: u64,
}

/// One random edit on `inc`'s current records, applied to both feeds; its name, and whether
/// it changed the terrain lane.
fn random_op(rng: &mut Rng, lib: &Lib, inc: &mut LifeFeed, rep: &mut LifeFeed, world: &mut World, clock: f32, seen_keys: &[u32]) -> (&'static str, bool) {
    let both = |inc: &mut LifeFeed, rep: &mut LifeFeed, f: &dyn Fn(&mut LifeFeed)| {
        f(inc);
        f(rep);
    };
    let roll = rng.below(100);
    // A slot this kind of edit applies to (the host never reuses a slot still leaving).
    let leaving_of = |r: &GpuInstance| r.alive() && r.bits & BIT_LEAVING != 0;
    let fits = |r: &GpuInstance| match roll {
        0..=21 => !leaving_of(r),
        22..=49 | 68..=79 => r.alive() && !leaving_of(r),
        50..=67 => still(r),
        80..=85 => r.alive(),
        86..=91 => leaving_of(r),
        _ => true,
    };
    let eligible: Vec<u32> = (0..SLOTS).filter(|&s| fits(&inc.record(s))).collect();
    if eligible.is_empty() {
        return ("skip", false);
    }
    let slot = rng.pick(&eligible);
    let r = inc.record(slot);
    let leaving = leaving_of(&r);
    match roll {
        0..=21 if !leaving => {
            world.next_id += 1;
            let Some(new) = fresh(rng, lib, inc, slot, 0x5EED_0000_0000 + world.next_id, clock) else { return ("skip", false) };
            if r.alive() {
                // The host frees a slot before giving it to another stand.
                both(inc, rep, &|f| f.remove(&[slot]));
            }
            both(inc, rep, &|f| f.upsert(&[new]));
            (if r.alive() { "reuse" } else { "birth" }, false)
        }
        22..=39 if r.alive() && !leaving => {
            let shapes: Vec<u32> = lib.drawn().into_iter().filter(|&s| s != r.shape).collect();
            let new = GpuInstance {
                shape: rng.pick(&shapes),
                prev_shape: r.shape,
                prev_fill: r.fill,
                look: (r.look & 0xFF) | (r.look & 0xFF) << 8,
                t0: clock,
                bits: r.bits & !(BIT_SETTLED | BIT_RETURN),
                ..r
            };
            both(inc, rep, &|f| f.upsert(&[new]));
            ("reshape", false)
        }
        40..=49 if r.alive() && !leaving => {
            let mut new = GpuInstance { prev_shape: r.shape, prev_fill: r.fill, t0: clock, bits: r.bits & !(BIT_SETTLED | BIT_RETURN), ..r };
            new.fill[0] = if r.fill[0] == FULL { rng.pick(&[fill_q24(0.6), fill_q24(0.3)]) } else { FULL };
            both(inc, rep, &|f| f.upsert(&[new]));
            ("thin", false)
        }
        50..=59 if still(&r) => {
            let w = ((r.look & 15) + 1 + rng.below(2) as u32) % 3;
            let look = pack_look(w as u8, 0, false, false);
            let new = if rng.below(2) == 0 {
                GpuInstance { look: look | look << 8, ..r }
            } else {
                GpuInstance { look: look | (r.look & 0xFF) << 8, t0: clock, bits: r.bits & !BIT_SETTLED, ..r }
            };
            both(inc, rep, &|f| f.upsert(&[new]));
            ("look", false)
        }
        60..=67 if still(&r) => {
            let Some(new) = place(rng, inc, r) else { return ("skip", false) };
            both(inc, rep, &|f| f.upsert(&[new]));
            ("move", false)
        }
        68..=71 if r.alive() && !leaving => {
            let new = GpuInstance { wind: [r.wind[0], rng.pick(&[0.0, 0.4, 2.0]), r.wind[2]], ..r };
            both(inc, rep, &|f| f.upsert(&[new]));
            ("wind", false)
        }
        72..=79 if r.alive() && !leaving => {
            both(inc, rep, &|f| f.leave(&[slot], clock));
            ("leave", false)
        }
        80..=85 if r.alive() => {
            both(inc, rep, &|f| f.remove(&[slot]));
            ("remove", false)
        }
        86..=91 if leaving => {
            let new = GpuInstance { bits: r.bits & !(BIT_LEAVING | BIT_SETTLED), t0: clock, ..r };
            both(inc, rep, &|f| f.upsert(&[new]));
            ("return", false)
        }
        92..=95 if !seen_keys.is_empty() => {
            let mut rows = Vec::new();
            for _ in 0..8 {
                let k = rng.pick(seen_keys);
                world.salts[k as usize] += 1;
                rows.push((k, row(k, world.salts[k as usize])));
            }
            both(inc, rep, &|f| f.colour_rows(&rows));
            ("rows", false)
        }
        96..=99 => {
            world.slab = !world.slab;
            ("lane", true)
        }
        _ => ("skip", false),
    }
}

fn run_sequence(gpu: &Gpu, lib: &Lib, lanes: &Lanes, seed: u64, steps: usize) -> Tally {
    let mut rng = Rng(seed);
    let mut tally = Tally::default();
    let mut world = World { salts: vec![0; KEY_COUNT as usize], slab: false, next_id: 0 };
    let mut inc = new_feed(gpu, lib, &world.salts);
    let mut rep = new_feed(gpu, lib, &world.salts);
    let dirty = dirty_buffer(gpu);
    let mut clock = 0.0f32;
    for slot in 0..12 {
        world.next_id += 1;
        if let Some(r) = fresh(&mut rng, lib, &inc, slot, 0x5EED_0000_0000 + world.next_id, clock) {
            inc.upsert(&[r]);
            rep.upsert(&[r]);
        }
    }
    let mut prev = frame(gpu, &mut inc, clock, Some(&dirty), Some(&lanes.air));
    frame(gpu, &mut rep, clock, None, Some(&lanes.air));
    let mut history: Vec<Vec<GpuInstance>> = (0..SLOTS).map(|s| vec![inc.record(s)]).collect();
    for step in 0..steps {
        clock += 0.4;
        let ctx = format!("seed {seed:#x} step {step}");
        let before: Vec<GpuInstance> = (0..SLOTS).map(|s| inc.record(s)).collect();
        let seen: Vec<u32> = prev.norm.keys.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
        let mut lane_changed = false;
        let mut names = Vec::new();
        // Every fifth step is idle: no edit at all (expiry still runs).
        let n_ops = if step % 5 == 4 { 0 } else { 1 + rng.below(3) };
        for _ in 0..n_ops {
            let (name, lane) = random_op(&mut rng, lib, &mut inc, &mut rep, &mut world, clock, &seen);
            *tally.ops.entry(name).or_default() += 1;
            names.push(name);
            lane_changed |= lane;
        }
        inc.expire(clock);
        rep.expire(clock);
        let after: Vec<GpuInstance> = (0..SLOTS).map(|s| inc.record(s)).collect();
        for s in 0..SLOTS {
            assert_eq!(rep.record(s), after[s as usize], "{ctx}: the twins hold the same records");
        }
        let changed: Vec<u32> = (0..SLOTS).filter(|&s| before[s as usize] != after[s as usize]).collect();
        for &s in &changed {
            history[s as usize].push(after[s as usize]);
        }
        gpu.queue.write_buffer(&dirty, 0, &[0u8; 64]);
        let lane = lane_changed.then(|| lanes.pick(world.slab));
        let snap = frame(gpu, &mut inc, clock, Some(&dirty), lane);
        let update = inc.last_plant_update().clone();
        rep.set_bend_exponent(1.5);
        rep.set_bend_exponent(1.0);
        let full = frame(gpu, &mut rep, clock, None, lane);
        assert_same(&snap, &full, &format!("{ctx} ({names:?}): local update vs full rebuild of the same history"));
        tally.geometry += u64::from(update.geometry_slots);
        tally.appearance += u64::from(update.appearance_slots);
        tally.claim_pages += update.claim_pages.len() as u64;

        // Work bounded by what changed.
        assert!(
            update.geometry_slots as usize <= changed.len(),
            "{ctx} ({names:?}): {} stands expanded, {} records changed ({changed:?})",
            update.geometry_slots,
            changed.len()
        );
        let mut allowed = BTreeSet::new();
        for &s in &changed {
            for r in &history[s as usize] {
                halo_bricks(lib, r, &mut allowed);
            }
            halo_bricks(lib, &before[s as usize], &mut allowed);
        }
        let outside: Vec<u32> = update.claim_pages.iter().copied().filter(|p| !allowed.contains(p)).collect();
        assert!(
            outside.is_empty(),
            "{ctx} ({names:?}): claim pages {outside:?} lie beyond one cell of every changed stand ({changed:?})"
        );

        // Changed claimants or plant bytes in a brick mark it for the compose (terrain edits
        // mark their own bricks, so a lane change is left out).
        if !lane_changed {
            tally.dirty_checked += 1;
            let words = read_words(gpu, &dirty, 64).unwrap();
            let masked = |v: &Vec<[u32; 4]>| v.iter().map(|e| [e[0], e[1], e[3]]).collect::<BTreeSet<_>>();
            for (b, (x, y)) in prev.norm.bins.iter().zip(&snap.norm.bins).enumerate() {
                if masked(x) != masked(y) {
                    assert!(
                        words[b / 32] >> (b % 32) & 1 != 0,
                        "{ctx} ({names:?}): brick {b} {:?} changed its claimants or bytes but is not marked dirty",
                        brick_xyz(b as u32)
                    );
                }
            }
        }

        // A history-free install of the same records draws the same, when no start was captured.
        if inc.captured() == 0 {
            tally.cold += 1;
            let c = cold(gpu, lib, &world.salts, &after, clock, Some(lanes.pick(world.slab)));
            assert_same(&snap, &c, &format!("{ctx} ({names:?}): local update vs a cold install of the final records"));
        } else {
            tally.captured += 1;
        }

        // An idle version: no expansion, no new revision.
        let revision = inc.out().revision;
        let mut e = gpu.encoder("idle");
        inc.record_expand(gpu, &mut e, None).unwrap();
        gpu.queue.submit([e.finish()]);
        let idle = inc.last_plant_update();
        assert_eq!(inc.out().revision, revision, "{ctx}: an idle version publishes no revision");
        assert_eq!((idle.geometry_slots, idle.appearance_slots), (0, 0), "{ctx}: an idle version expands nothing");
        assert!(idle.claim_pages.is_empty(), "{ctx}: an idle version resolves no claims");

        for s in 0..SLOTS as usize {
            if !after[s].alive() || still(&after[s]) {
                history[s] = vec![after[s]];
            }
        }
        prev = snap;
        tally.steps += 1;
    }
    tally
}

/// **Random edit sequences draw as a full rebuild and cost what changed.** Six fixed seeds,
/// 40 frames each, 1 to 3 edits a frame (births, slot reuse, reshapes, thinning, recolours,
/// moves, wind, leaves, removals, returns mid-leave, row recolours, terrain lane changes, and
/// the expiry every frame runs), on a crowded 60 × 24 × 44 torus with partial seam bricks.
/// Each frame: the local update equals the full-replay twin; when nothing was captured it
/// equals a cold install of the final records; it expands at most the changed stands and
/// resolves no page beyond one cell of their footprints; every brick whose claimants or bytes
/// changed is marked dirty; and an idle version publishes nothing.
#[test]
fn random_edit_sequences_draw_as_a_full_rebuild_and_cost_what_changed() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let lanes = Lanes::new(&gpu);
    let (mut cold, mut captured, mut frames) = (0, 0, 0);
    for seed in [0x5EED_0001u64, 0x5EED_0002, 0x5EED_0003, 0x5EED_0004, 0x5EED_0005, 0x5EED_0006] {
        let t = run_sequence(&gpu, &lib, &lanes, seed, 40);
        eprintln!(
            "seed {seed:#x}: {} frames, {} cold comparisons, {} with captured starts, {} stands expanded, {} recoloured, {} claim pages, {} dirty checks, ops {:?}",
            t.steps, t.cold, t.captured, t.geometry, t.appearance, t.claim_pages, t.dirty_checked, t.ops
        );
        cold += t.cold;
        captured += t.captured;
        frames += t.steps;
    }
    assert!(cold >= frames / 4, "fixture: enough frames compare with a cold install ({cold} of {frames})");
    assert!(captured >= frames / 10, "fixture: enough frames carry a captured start ({captured} of {frames})");
}

// --- hand-worked claims ---------------------------------------------------------------------

/// Each voxel's shown cells (slot, size) once every change has landed.
fn shown(read: &LifeRead) -> BTreeMap<[u32; 3], Vec<u32>> {
    let mut at: BTreeMap<[u32; 3], Vec<u32>> = BTreeMap::new();
    let n = *read.offsets.last().unwrap() as usize;
    for c in &read.cells[..n] {
        let (xyz, slot, _, leaving, time) = unpack_cell(*c);
        if cell_scale(1.0e6, time, leaving, TIMING.grow_s) > 0.0 {
            at.entry(xyz).or_default().push(slot);
        }
    }
    at
}

fn slot_voxels(read: &LifeRead, slot: u32) -> BTreeSet<[u32; 3]> {
    let n = *read.offsets.last().unwrap() as usize;
    read.cells[..n].iter().map(|c| unpack_cell(*c)).filter(|c| c.1 == slot).map(|c| c.0).collect()
}

/// **A dead winner exposes the loser; a move, a growth past the range, a shrink and one cell
/// in a crowded brick each change only their own stand.** Three bushes overlap at the corner
/// of the torus where the x and z seams meet (the partial last bricks). The stamp's order
/// decides a shared voxel: the later site by x wins. Removing the winner shows the next one
/// there at full size; its claim pages are exactly its footprint's bricks (here the halo adds
/// none). Each edit matches a cold install; a recolour and an idle version expand nothing.
#[test]
fn a_dead_winner_exposes_the_loser_and_each_edit_changes_only_its_own_stand() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let mut f = new_feed(&gpu, &lib, &salts);
    let mut a = stand(2, 0xA, lib.bush, (58, 2, 43), 0, 1);
    let b = stand(5, 0xB, lib.bush, (59, 2, 0), 0, 1);
    let mut c = stand(9, 0xC, lib.bush, (57, 2, 42), 0, 1);
    f.upsert(&[a, b, c]);
    let mut clock = 0.0;
    let s = frame(&gpu, &mut f, clock, None, None);
    let read = f.read(&gpu).unwrap();
    let at = shown(&read);
    for (xyz, v) in &at {
        assert_eq!(v.len(), 1, "one cell shows at {xyz:?}: {v:?}");
    }
    assert_eq!(at[&[58, 4, 43]], vec![5], "three crowns meet at (58, 4, 43): the latest site by x (59) wins");
    assert_eq!(at[&[57, 4, 42]], vec![2], "a and c meet at (57, 4, 42): site x 58 beats 57");
    assert_same(&s, &cold(&gpu, &lib, &salts, &[a, b, c], clock, None), "install");

    // The winner dies.
    clock += 1.0;
    f.remove(&[5]);
    let s = frame(&gpu, &mut f, clock, None, None);
    let u = f.last_plant_update().clone();
    let read = f.read(&gpu).unwrap();
    let at = shown(&read);
    assert_eq!(at[&[58, 4, 43]], vec![2], "with b gone, a shows at (58, 4, 43)");
    assert_eq!(at[&[59, 4, 0]], vec![2], "and at (59, 4, 0), across both seams");
    assert!(slot_voxels(&read, 5).is_empty(), "b leaves no cell");
    assert!(u.geometry_slots <= 1, "only b's range changes: {u:?}");
    let pages: BTreeSet<u32> = u.claim_pages.iter().copied().collect();
    let foot = footprint_bricks(&lib, &b);
    assert_eq!(foot, BTreeSet::from([0, 7, 120, 127]), "fixture: b's cells fill the four seam-corner bricks");
    assert_eq!(pages, foot, "b's death resolves exactly the bricks it stood in");
    assert_same(&s, &cold(&gpu, &lib, &salts, &[a, c], clock, None), "the winner died");

    // c moves away: nothing of it stays behind.
    clock += 1.0;
    let old_c = c;
    c = stand(9, 0xC, lib.bush, (30, 2, 20), 0, 1);
    f.upsert(&[c]);
    let s = frame(&gpu, &mut f, clock, None, None);
    let u = f.last_plant_update().clone();
    let read = f.read(&gpu).unwrap();
    assert!(slot_voxels(&read, 9).iter().all(|v| (29..=31).contains(&v[0]) && (19..=21).contains(&v[2])), "c stands only at its new anchor");
    let pages: BTreeSet<u32> = u.claim_pages.iter().copied().collect();
    let mut halo = BTreeSet::new();
    halo_bricks(&lib, &old_c, &mut halo);
    halo_bricks(&lib, &c, &mut halo);
    let both: BTreeSet<u32> = footprint_bricks(&lib, &old_c).union(&footprint_bricks(&lib, &c)).copied().collect();
    assert!(both.is_subset(&pages) && pages.is_subset(&halo), "a move resolves its old and new bricks, within the halo: {pages:?}");
    assert!(u.geometry_slots <= 1, "a move expands one stand: {u:?}");
    assert_same(&s, &cold(&gpu, &lib, &salts, &[a, c], clock, None), "c moved");

    // A recolour expands nothing and resolves no claim; an idle version does nothing.
    clock += 1.0;
    let look = pack_look(3, 0, false, false);
    a.look = look | look << 8;
    f.upsert(&[a]);
    let s = frame(&gpu, &mut f, clock, None, None);
    let u = f.last_plant_update().clone();
    assert_eq!(u.geometry_slots, 0, "a recolour rewrites no geometry: {u:?}");
    assert!(u.claim_pages.is_empty(), "a recolour moves no claim: {u:?}");
    assert_same(&s, &cold(&gpu, &lib, &salts, &[a, c], clock, None), "a recoloured");
    let revision = f.out().revision;
    let mut e = gpu.encoder("idle");
    f.record_expand(&gpu, &mut e, None).unwrap();
    gpu.queue.submit([e.finish()]);
    assert_eq!(f.out().revision, revision, "idle: no new revision");
    assert_eq!(f.last_plant_update().geometry_slots + f.last_plant_update().appearance_slots, 0, "idle: nothing expanded");

    // One cell more in the crowded corner brick, then growth past a's range, then a shrink.
    for (shape, what) in [(lib.bush_plus, "one more cell"), (lib.tree, "growth past the range"), (lib.stem, "a shrink")] {
        clock += 1.0;
        a.shape = shape;
        a.prev_shape = shape;
        f.upsert(&[a]);
        let s = frame(&gpu, &mut f, clock, None, None);
        let u = f.last_plant_update().clone();
        assert!(u.geometry_slots <= 1, "{what}: one stand expanded: {u:?}");
        let read = f.read(&gpu).unwrap();
        let want: BTreeSet<[u32; 3]> = lib.cells[shape as usize]
            .iter()
            .filter(|cell| cell.offset[1] + 2 < DIMS.1 as i32)
            .map(|cell| {
                let x = (58 + cell.offset[0]).rem_euclid(DIMS.0 as i32) as u32;
                let z = (43 + cell.offset[2]).rem_euclid(DIMS.2 as i32) as u32;
                [x, (2 + cell.offset[1]) as u32, z]
            })
            .collect();
        assert_eq!(slot_voxels(&read, 2), want, "{what}: a holds exactly its new shape's cells");
        assert_same(&s, &cold(&gpu, &lib, &salts, &[a, c], clock, None), what);
    }
    gpu.take_errors();
}

// --- crown edges across a brick border ------------------------------------------------------

/// The crown edges of the live cell at `xyz`, from its cell word; its bin entry says the same.
fn glyph(read: &LifeRead, xyz: [u32; 3]) -> u32 {
    let n = *read.offsets.last().unwrap() as usize;
    let mut found = None;
    for (i, c) in read.cells[..n].iter().enumerate() {
        let (at, _, _, leaving, _) = unpack_cell(*c);
        if at == xyz && !leaving {
            assert!(found.is_none(), "one live cell at {xyz:?}");
            found = Some(i);
        }
    }
    let i = found.unwrap_or_else(|| panic!("a live cell at {xyz:?}"));
    let g = (read.cells[i][3] >> 27) & 3;
    let e = read.bin_cells.iter().find(|e| e[2] as usize == i).expect("the cell is binned");
    assert_eq!((e[1] >> 3) & 3, g, "the bin entry carries the cell's edges at {xyz:?}");
    g
}

/// **An edit on one side of a brick border fixes the crown edge on the other.** Two pairs of
/// bushes of one style whose 5 × 5 crowns touch: across the brick border x 15 | 16 (crowns
/// 11..=15 and 16..=20) and across the ring's seam inside the partial last brick (55..=59 and
/// 0..=4). The right bush of each pair reaches the left one's brick only through its one-cell
/// halo. No edge between a pair; recolouring the right bush (another key: another style)
/// opens the edge on both sides of the border, recolouring it back closes it, removing it
/// opens it, and re-adding it closes it. Each state matches a cold install.
#[test]
fn an_edit_beside_a_brick_border_fixes_the_crown_edge_across_it() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let mut f = new_feed(&gpu, &lib, &salts);
    let z = 20;
    let left = stand(1, 0x11, lib.bush5, (13, 2, z), 0, 1);
    let right = stand(2, 0x12, lib.bush5, (18, 2, z), 0, 1);
    let seam_left = stand(3, 0x13, lib.bush5, (57, 2, z), 0, 1);
    let seam_right = stand(4, 0x14, lib.bush5, (2, 2, z), 0, 1);
    assert!(!footprint_bricks(&lib, &right).contains(&brick_of(DIMS.0, DIMS.1, 15, 4, z)), "fixture: the right crown's own cells stay out of x 15's brick");
    assert!(!footprint_bricks(&lib, &seam_right).contains(&brick_of(DIMS.0, DIMS.1, 59, 4, z)), "fixture: and the seam's right crown out of x 59's");
    let wilted = |r: GpuInstance, w: u8| {
        let look = pack_look(w, 0, false, false);
        GpuInstance { look: look | look << 8, ..r }
    };
    let y = 4;
    let check = |f: &mut LifeFeed, clock: f32, open: bool, records: &[GpuInstance], what: &str| {
        let s = frame(&gpu, f, clock, None, None);
        let read = f.read(&gpu).unwrap();
        let edge = |g: u32, bit: u32| g & bit != 0;
        assert_eq!(edge(glyph(&read, [15, y, z]), 2), open, "{what}: the +x edge of x 15 (brick 1)");
        assert_eq!(edge(glyph(&read, [59, y, z]), 2), open, "{what}: the +x edge of x 59 (the seam)");
        if records.iter().any(|r| r.slot == 2) {
            assert_eq!(edge(glyph(&read, [16, y, z]), 1), open, "{what}: the -x edge of x 16 (brick 2)");
            assert_eq!(edge(glyph(&read, [0, y, z]), 1), open, "{what}: the -x edge of x 0 (the seam)");
        }
        assert_same(&s, &cold(&gpu, &lib, &salts, records, clock, None), what);
        f.last_plant_update().clone()
    };
    f.upsert(&[left, right, seam_left, seam_right]);
    check(&mut f, 0.0, false, &[left, right, seam_left, seam_right], "one style");
    let (r3, s3) = (wilted(right, 3), wilted(seam_right, 3));
    f.upsert(&[r3, s3]);
    let u = check(&mut f, 1.0, true, &[left, r3, seam_left, s3], "the right bushes recoloured");
    assert_eq!(u.geometry_slots, 0, "a recolour rewrites no geometry: {u:?}");
    f.upsert(&[right, seam_right]);
    check(&mut f, 2.0, false, &[left, right, seam_left, seam_right], "recoloured back");
    f.remove(&[2, 4]);
    check(&mut f, 3.0, true, &[left, seam_left], "the right bushes removed");
    f.upsert(&[right, seam_right]);
    check(&mut f, 4.0, false, &[left, right, seam_left, seam_right], "the right bushes back");
}

// --- a dense revision -----------------------------------------------------------------------

/// **A dense edit publishes one complete revision and keeps drawing the last one meanwhile.**
/// 3,000 stands on a 128 × 16 × 128 torus, then one edit of 4,151 stands (2,600 reshaped,
/// 1,500 born, 50 removed, one slot given to a new stand) with a revision budget of 2,048
/// stands a batch: three batches at least. Until it publishes, every frame's expansion, draw
/// count and picks are the previous revision's, exactly; an edit made while it builds lands
/// in the revision after. The published revision equals a cold install of the edited records
/// (without the late edit), the next one a cold install with it. A pick map taken before still
/// names the slot's first stand after the slot is reused.
#[test]
fn a_dense_edit_publishes_one_complete_revision_and_draws_the_last_one_meanwhile() {
    let Some(gpu) = open() else { return };
    let lib = library();
    const BIG: (u32, u32, u32) = (128, 16, 128);
    let salts = vec![0u32; KEY_COUNT as usize];
    let make = || {
        let mut f = LifeFeed::new(&gpu, BIG, true, &lib.lib).unwrap();
        f.set_timing(TIMING);
        f.colour_rows(&all_rows(&salts));
        f
    };
    let shapes = [lib.stem, lib.sprout, lib.bush];
    let mut model: BTreeMap<u32, GpuInstance> = BTreeMap::new();
    for i in 0..3000u32 {
        model.insert(i, stand(i, 0x1_0000 + u64::from(i), shapes[i as usize % 3], (i % 128, 2, (i / 128) * 5), 0, 1));
    }
    let wind0 = wind(0.0);
    let expand_draw = |f: &mut LifeFeed| {
        let mut e = gpu.encoder("dense frame");
        f.record_expand(&gpu, &mut e, None).unwrap();
        f.record_plant_bytes(&gpu, &mut e).unwrap();
        let draw = f.record_draw(&gpu, &mut e, 0.0, &wind0, &[1.0; 20]).unwrap();
        gpu.queue.submit([e.finish()]);
        let errors = gpu.take_errors();
        assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
        read_words(&gpu, &draw.args, 16).unwrap()[1]
    };
    let cold_of = |model: &BTreeMap<u32, GpuInstance>| {
        let mut f = make();
        f.upsert(&model.values().copied().collect::<Vec<_>>());
        expand_draw(&mut f);
        norm(&f.read(&gpu).unwrap())
    };
    let mut f = make();
    f.set_revision_budget(2048);
    f.upsert(&model.values().copied().collect::<Vec<_>>());
    expand_draw(&mut f);
    let r0 = f.out().revision;
    let before = f.read(&gpu).unwrap();
    let drawn0 = *before.offsets.last().unwrap();
    assert_eq!(norm(&before), cold_of(&model), "the install");
    let picks0 = f.out().picks;
    assert_eq!(picks0.stand(2700), Some(0x1_0000 + 2700), "fixture: slot 2700's first stand");

    let mut edit = Vec::new();
    for i in 0..2600u32 {
        let r = model[&i];
        let new = GpuInstance { shape: shapes[(i as usize + 1) % 3], prev_shape: shapes[(i as usize + 1) % 3], ..r };
        model.insert(i, new);
        edit.push(new);
    }
    for i in 3000..4500u32 {
        let k = i - 3000;
        let new = stand(i, 0x1_0000 + u64::from(i), shapes[i as usize % 3], (k % 128, 2, 116 + k / 128), 0, 2);
        model.insert(i, new);
        edit.push(new);
    }
    let removed: Vec<u32> = (2600..2650).collect();
    for s in &removed {
        model.remove(s);
    }
    f.upsert(&edit);
    f.remove(&removed);
    f.remove(&[2700]);
    let reused = stand(2700, 0xBEEF, lib.bush, (2700 % 128, 2, (2700 / 128) * 5), 1, 3);
    f.upsert(&[reused]);
    model.insert(2700, reused);
    let changed = 2600 + 1500 + 50 + 1;
    let batches = (changed as usize).div_ceil(2048);

    let mut late = model[&10];
    late.anchor = pack_anchor(64, 2, 64);
    late.site = 64 | 64 << 16;
    let mut published_at = None;
    for frame_no in 1..=batches + 1 {
        let drawn = expand_draw(&mut f);
        if frame_no == 1 {
            f.upsert(&[late]);
        }
        if f.out().revision == r0 {
            let now = f.read(&gpu).unwrap();
            assert!(now == before, "frame {frame_no}: still the previous revision, whole: {:?}", first_diff("cells", &now.cells, &before.cells)
                .or_else(|| first_diff("claimants", &now.bin_cells, &before.bin_cells)).or_else(|| first_diff("directory", &now.offsets, &before.offsets)));
            assert_eq!(drawn, drawn0, "frame {frame_no}: the draw names the previous revision's cells");
            assert_eq!(f.out().picks.stand(2700), Some(0x1_0000 + 2700), "frame {frame_no}: picks are the previous revision's");
        } else {
            assert_eq!(f.out().revision, r0 + 1, "one revision for the whole edit");
            published_at = Some(frame_no);
            break;
        }
    }
    let published_at = published_at.expect("the dense edit publishes");
    eprintln!("dense edit of {changed} stands published at frame {published_at} (batches of 2048)");
    assert!(published_at >= batches, "no batch holds more than the budget: published at frame {published_at} of {batches}");
    assert_eq!(norm(&f.read(&gpu).unwrap()), cold_of(&model), "the published revision is the edit, whole, without the late edit");
    assert_eq!(f.out().picks.stand(2700), Some(0xBEEF), "the new revision's picks name the new stand");
    assert_eq!(picks0.stand(2700), Some(0x1_0000 + 2700), "a pick map taken before still names the first stand");
    expand_draw(&mut f);
    model.insert(10, late);
    assert_eq!(norm(&f.read(&gpu).unwrap()), cold_of(&model), "the late edit lands in the next revision");
}

// --- churn ----------------------------------------------------------------------------------

/// **Pages and ranges are reclaimed under churn.** Twenty stands turn over for 120 rounds:
/// random edits (fades interrupted along the way), then every standing stand leaves and every
/// dead one is born again elsewhere, so far more cells are placed over the run (thousands)
/// than ever stand at once (the feed's live cell bound, hundreds). The resident cell and
/// claimant storage never exceeds four times the most the live stands needed (floored at the
/// buffers' first 4,096 entries; the growth step is 1.25 and first-fit placement fragments),
/// the row storage after the last round is at most twice that after the fifth, and once
/// every stand is gone no cell or claimant is left; one stand placed after that matches a
/// cold install.
#[test]
fn churn_reclaims_pages_and_ranges() {
    let Some(gpu) = open() else { return };
    let lib = library();
    let salts = vec![0u32; KEY_COUNT as usize];
    let lanes = Lanes::new(&gpu);
    let mut world = World { salts: salts.clone(), slab: false, next_id: 0 };
    let mut inc = new_feed(&gpu, &lib, &salts);
    let mut twin = new_feed(&gpu, &lib, &salts);
    let mut rng = Rng(0xC4_0C4);
    let mut clock = 0.0f32;
    let mut rows = Vec::new();
    let (mut peak, mut placed) = (0u64, 0u64);
    frame(&gpu, &mut inc, clock, None, Some(&lanes.air));
    for round in 0..120 {
        clock += if round % 3 == 2 { 2.5 } else { 0.6 };
        let mut lane_changed = false;
        for _ in 0..6 {
            lane_changed |= random_op(&mut rng, &lib, &mut inc, &mut twin, &mut world, clock, &[]).1;
        }
        // Every stand turns over: a standing one leaves (its fade runs on), a dead one is
        // born again elsewhere.
        for slot in 0..SLOTS {
            let r = inc.record(slot);
            if r.alive() && r.bits & BIT_LEAVING == 0 {
                inc.leave(&[slot], clock);
            } else if !r.alive() {
                world.next_id += 1;
                if let Some(r) = fresh(&mut rng, &lib, &inc, slot, 0xC0_0000 + world.next_id, clock) {
                    placed += u64::from(lib.lib.cell_count(r.shape));
                    inc.upsert(&[r]);
                }
            }
        }
        inc.expire(clock);
        peak = peak.max(inc.cell_bound());
        let lane = lane_changed.then(|| lanes.pick(world.slab));
        frame(&gpu, &mut inc, clock, None, lane);
        let out = inc.out();
        let room = 4 * peak.max(1024);
        assert!(out.cells.size() / 16 <= room, "round {round}: {} cell slots resident, {peak} the most ever live", out.cells.size() / 16);
        assert!(out.bins.cells.size() / 16 <= room, "round {round}: {} claimant slots resident, {peak} the most ever live", out.bins.cells.size() / 16);
        rows.push(out.rows.size());
    }
    eprintln!("churn: {placed} cells placed, at most {peak} live; rows bytes at rounds 5 and 120: {} {}", rows[4], rows[119]);
    assert!(placed > 2 * 4 * peak.max(1024), "fixture: the run places more than twice the storage bound ({placed} cells)");
    assert!(rows[119] <= 2 * rows[4], "row storage grew from {} to {} bytes", rows[4], rows[119]);

    let all: Vec<u32> = (0..SLOTS).collect();
    inc.remove(&all);
    clock += 10.0;
    frame(&gpu, &mut inc, clock, None, None);
    let read = inc.read(&gpu).unwrap();
    assert_eq!(*read.offsets.last().unwrap(), 0, "no cell is left");
    assert!(read.bin_cells.is_empty(), "no claimant is left: {} remain", read.bin_cells.len());
    let one = stand(7, 0x77, lib.tree, (58, 2, 43), 0, 2);
    inc.upsert(&[one]);
    let s = frame(&gpu, &mut inc, clock, None, None);
    assert_same(&s, &cold(&gpu, &lib, &world.salts, &[one], clock, Some(lanes.pick(world.slab))), "one stand after the churn");
}

#[path = "app_stall_independent.rs"]
mod app_stall_independent;
