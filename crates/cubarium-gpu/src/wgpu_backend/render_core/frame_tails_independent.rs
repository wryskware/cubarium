//! FRAME-TAILS-TESTS: independent checks of a dense plant revision built in bounded steps
//! (the fork, replay steps of at most [`REPLAY_CAP`] writes, batches of at most the revision
//! budget, and a publish on a frame of its own: `plant_revision.rs`).
//!
//! The oracle is never the staged path: a twin feed given the same calls whose revision
//! budget never stages (every input taken at once), the staged front's own last frame at the
//! same clock (the front holds while no revision publishes), and bounds and records worked
//! here from the caps by name. A child of `plant_stall_tests`, so it can read how far the
//! staging revision has got; its fixtures are its own. Skips without a GPU.
#![forbid(unsafe_code)]

use super::super::revision::{Input, REPLAY_CAP};
use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn gpu() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            println!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

/// Neither x nor z a whole number of bricks.
const W: (u32, u32, u32) = (60, 24, 44);
const KEYS: KeyLayout = KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 };
/// Every `ModelKey` index a stand of species 1 can name (species, class, material, band,
/// wilt, accent, lip, cured).
const KEY_COUNT: u32 = 3 * 5 * 8 * 4 * 5 * 4 * 3 * 2;
/// The staged feed's revision budget (stands a batch): small, so a revision takes many.
const B: usize = 4;
const SLOTS: u32 = 48;
/// A settled stand no edit touches: a Put of its own record writes nothing, so it pads a
/// list to any length.
const KEEP: u32 = SLOTS - 1;
/// A slot never alive: a Remove or Leave of it writes nothing (padding).
const DEAD: u32 = 6000;
/// Sites 6 apart (no two crowns of reach 2 touch).
const XS: [u32; 10] = [3, 9, 15, 21, 27, 33, 39, 45, 51, 57];
const ZS: [u32; 6] = [3, 10, 17, 24, 31, 38];

// --- shapes and records ------------------------------------------------------------------------

fn trunk(h: i32) -> Vec<ShapeCell> {
    (0..h).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: (dy * 9000) as u16 }).collect()
}

fn crowned(h: i32, r: i32) -> Vec<ShapeCell> {
    let mut v = trunk(h);
    for dx in -r..=r {
        for dz in -r..=r {
            v.push(ShapeCell { offset: [dx, h, dz], tag: 0x10, material: 2, rank: (h * 9000) as u16 });
        }
    }
    v
}

fn push(lib: &mut ShapeLib, v: Vec<ShapeCell>) -> u32 {
    let top = v.iter().map(|c| c.offset[1]).max().unwrap_or(0);
    lib.push(&v, top, None).unwrap()
}

/// Three libraries, each grown from the one before: a stem, a bush, a tree and the empty
/// shape; then a tall tree; then a wide bush.
struct Shapes {
    libs: [ShapeLib; 3],
    stem: u32,
    bush: u32,
    tree: u32,
    empty: u32,
    tall: u32,
    wide: u32,
}

impl Shapes {
    fn new() -> Shapes {
        let mut v0 = ShapeLib::new(KEYS);
        let stem = push(&mut v0, trunk(1));
        let bush = push(&mut v0, crowned(2, 1));
        let tree = push(&mut v0, crowned(4, 1));
        let empty = push(&mut v0, Vec::new());
        let mut v1 = v0.clone();
        let tall = push(&mut v1, crowned(6, 1));
        let mut v2 = v1.clone();
        let wide = push(&mut v2, crowned(2, 2));
        Shapes { libs: [v0, v1, v2], stem, bush, tree, empty, tall, wide }
    }
}

/// A settled stand at site `(x, z)` (rooted at y 2), now and then with a canopy disc and an
/// emissive accent.
fn plant(slot: u32, serial: u64, shape: u32, (x, z): (u32, u32), disc: bool, emit: bool) -> GpuInstance {
    let look = pack_look(1, 0, false, false);
    let mut r = GpuInstance {
        slot,
        id: split_id(0x7A11_0000 + serial),
        anchor: pack_anchor(x, 2, z),
        site: x | z << 16,
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | BIT_SETTLED | 1 << SPECIES_SHIFT | pack_order(2, 0),
        look: look | look << 8,
        fill: [FULL; LAYERS],
        prev_fill: [FULL; LAYERS],
        ..GpuInstance::default()
    };
    if disc {
        r.discs[0] = pack_disc(5, 512, 2, 4);
    }
    if emit {
        r.emit = 1 << 8;
    }
    r
}

fn arriving(sh: &Shapes, mut r: GpuInstance, t0: f32) -> GpuInstance {
    r.prev_shape = sh.empty;
    r.bits &= !BIT_SETTLED;
    r.t0 = t0;
    r
}

fn leaving(mut r: GpuInstance, t0: f32) -> GpuInstance {
    r.bits = (r.bits | BIT_LEAVING) & !BIT_SETTLED;
    r.t0 = t0;
    r
}

fn mix32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

/// Every key's colour row under recolour `salt` (some rows emit).
fn rows(salt: u32) -> Vec<(u32, VoxelStyle)> {
    (0..KEY_COUNT)
        .map(|key| {
            let h = mix32(key ^ salt.wrapping_mul(0x9E37_79B9));
            let c = |s: u32| ((h >> s) & 255) as f32 / 255.0;
            let mut st = VoxelStyle::new([c(0), c(8), c(16)], [c(4), c(12), c(20)], [c(2), c(10), c(18)]);
            if h % 7 == 0 {
                st.emit = [c(1), c(9), c(17), 0.0];
            }
            (key, st)
        })
        .collect()
}

fn new_feed(gpu: &Gpu, sh: &Shapes, timing: LifeTiming, budget: usize) -> LifeFeed {
    let mut f = LifeFeed::new(gpu, W, true, &sh.libs[0]).unwrap();
    f.set_timing(timing);
    f.colour_rows(&rows(0));
    f.set_revision_budget(budget);
    f
}

// --- what a frame draws ------------------------------------------------------------------------

/// Everything a frame leaves for the presenter: records, picks, cells and keys, claim bins
/// (plant bytes), the cell bound, resolved colours, canopy plane, glow, emitter table, the
/// draw's slot planes and its cell count.
struct Snap {
    records: Vec<GpuInstance>,
    picks: Vec<Option<u64>>,
    cells: Vec<[u32; 4]>,
    keys: Vec<u32>,
    prev_keys: Vec<u32>,
    counts: BTreeMap<u32, u32>,
    bins: Vec<Vec<[u32; 4]>>,
    bound: u64,
    colours: Vec<[f32; 16]>,
    canopy: Vec<u32>,
    glow: Vec<u8>,
    emit: Vec<[u32; 4]>,
    planes: BTreeMap<u32, [u32; 4]>,
    drawn: u32,
}

fn first_diff<T: PartialEq + std::fmt::Debug>(what: &str, a: &[T], b: &[T], out: &mut Vec<String>) {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => out.push(format!("{what}: first difference at {i} of {}/{}: {:?} vs {:?}", a.len(), b.len(), a[i], b[i])),
        None if a.len() != b.len() => out.push(format!("{what}: {} vs {} entries", a.len(), b.len())),
        None => {}
    }
}

fn differences(a: &Snap, b: &Snap) -> Vec<String> {
    let mut out = Vec::new();
    first_diff("records", &a.records, &b.records, &mut out);
    first_diff("picks", &a.picks, &b.picks, &mut out);
    first_diff("cells", &a.cells, &b.cells, &mut out);
    first_diff("keys", &a.keys, &b.keys, &mut out);
    first_diff("previous keys", &a.prev_keys, &b.prev_keys, &mut out);
    if a.counts != b.counts {
        out.push(format!("per-slot cell counts: {:?} vs {:?}", a.counts, b.counts));
    }
    first_diff("claim bins (plant bytes)", &a.bins, &b.bins, &mut out);
    if a.bound != b.bound {
        out.push(format!("cell bound {} vs {}", a.bound, b.bound));
    }
    // The same rows and keys through the same shader: equal but for float noise.
    let close = a.colours.len() == b.colours.len()
        && a.colours.iter().zip(&b.colours).all(|(x, y)| x.iter().zip(y).all(|(p, q)| (p - q).abs() <= 1e-5));
    if !close {
        out.push(format!("resolved colours ({} vs {} cells)", a.colours.len(), b.colours.len()));
    }
    first_diff("canopy and crown counts", &a.canopy, &b.canopy, &mut out);
    first_diff("glow", &a.glow, &b.glow, &mut out);
    first_diff("emitter table", &a.emit, &b.emit, &mut out);
    if a.planes != b.planes {
        let s = a.planes.iter().find(|(s, p)| b.planes.get(s) != Some(p));
        out.push(format!("draw slot planes: {s:?} vs {:?}", s.and_then(|(s, _)| b.planes.get(s))));
    }
    if a.drawn != b.drawn {
        out.push(format!("draw count {} vs {}", a.drawn, b.drawn));
    }
    out
}

fn wind(clock: f32) -> LifeWind {
    LifeWind { breeze: crate::plants::Breeze::default(), seconds: f64::from(clock), rain: [0.0; 3] }
}

/// One frame of the plant work as `FeedWorld::frame` orders it (`expire`: the host's expiry
/// first), and, with `read`, everything it left. Also the inputs queued when the expansion
/// began.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32, expire: bool, read: bool) -> (usize, Option<Snap>) {
    let mut e = gpu.encoder("frame tails frame");
    if expire {
        f.expire(clock);
    }
    let queued = f.queued.len();
    f.record_expand(gpu, &mut e, None).unwrap();
    let canopy = f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_glow(gpu, &mut e, clock, &[1.0; 20]).unwrap();
    let emit = f.record_emit_table(gpu, &mut e, clock).unwrap();
    let draw = f.record_draw(gpu, &mut e, clock, &wind(clock), &[1.0; 20]).unwrap();
    gpu.queue.submit([e.finish()]);
    let errors = gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    if !read {
        return (queued, None);
    }
    let r = f.read(gpu).unwrap();
    let counts = r.offsets.windows(2).enumerate().filter(|(_, w)| w[1] > w[0]).map(|(s, w)| (s as u32, w[1] - w[0])).collect();
    let bins = r
        .bin_offsets
        .windows(2)
        .map(|w| {
            let mut v = r.bin_cells[w[0] as usize..w[1] as usize].to_vec();
            v.sort_unstable();
            v
        })
        .collect();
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
    let mut emit_entries = if emit.cap == 0 { Vec::new() } else { f.read_emit_table(gpu, emit.cap).unwrap() };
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
    let picks = f.out().picks;
    let snap = Snap {
        records: (0..SLOTS).map(|s| f.record(s)).map(|r| if r.alive() { r } else { GpuInstance::default() }).collect(),
        picks: (0..SLOTS).map(|s| picks.stand(s)).collect(),
        cells: r.cells.clone(),
        keys: r.keys.clone(),
        prev_keys: r.prev_keys.clone(),
        counts,
        bins,
        bound: f.cell_bound(),
        colours,
        canopy: read_words(gpu, &canopy.buffer, u64::from(9 * W.0 * W.2) * 4).unwrap(),
        glow: f.read_glow(gpu).unwrap(),
        emit: emit_entries,
        planes,
        drawn: read_words(gpu, &draw.args, 16).unwrap()[1],
    };
    (queued, Some(snap))
}

// --- how far a staging revision has got ----------------------------------------------------------

/// List entries an input holds (each one stand write).
fn list_len(op: &Input) -> usize {
    match op {
        Input::Put(v) => v.len(),
        Input::Remove(v) | Input::Leave(v, _) => v.len(),
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Progress {
    /// Every input written into the back (the batches' slots known).
    written: bool,
    at: usize,
    queue: usize,
    /// List entries still to write.
    lists: usize,
    next: usize,
    planned: bool,
}

fn progress(f: &LifeFeed) -> Option<Progress> {
    let s = f.stage.as_ref()?;
    let lists = s.queue.iter().map(list_len).sum::<usize>() - s.at;
    Some(Progress { written: s.olds.is_some(), at: s.at, queue: s.queue.len(), lists, next: s.next, planned: s.planned() })
}

/// The phase a staging revision is in: forked (nothing of its queue written: `fork_queue`
/// inputs, the first not begun), replaying, planning (batches), planned (the next frame
/// publishes).
fn phase(p: &Progress, fork_queue: usize) -> &'static str {
    if p.planned {
        "planned"
    } else if p.written {
        "planning"
    } else if p.at == 0 && p.queue == fork_queue {
        "forked"
    } else {
        "replaying"
    }
}

/// Where a replay step stopped, when it stopped inside an input: the list or expiry it split.
fn split(f: &LifeFeed) -> Option<&'static str> {
    let s = f.stage.as_ref()?;
    if s.olds.is_some() {
        return None;
    }
    // Every input popped but the slots not yet known: an expiry's due slots part written.
    if s.queue.is_empty() {
        return Some("a replay split in an expiry");
    }
    if s.at == 0 {
        return None;
    }
    Some(match s.queue.front() {
        Some(Input::Put(_)) => "a replay split in a Put list",
        Some(Input::Remove(_)) => "a replay split in a Remove list",
        Some(Input::Leave(..)) => "a replay split in a Leave list",
        _ => "a replay split in another input",
    })
}

// --- 1: staged revisions against the edit taken at once, through a random script -----------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn take<T>(&mut self, v: &mut Vec<T>) -> Option<T> {
        if v.is_empty() { None } else { Some(v.swap_remove(self.below(v.len()))) }
    }
}

/// `real` at spread positions of a list `len` long padded with `pad`: the first and last
/// entries, either side of where a replay step's cap falls from the list's start, and random
/// places, each real entry once.
fn padded<T: Copy>(rng: &mut Rng, real: &[T], pad: T, len: usize) -> Vec<T> {
    let mut spots: Vec<usize> = [0, REPLAY_CAP - 1, REPLAY_CAP, len - 1].into_iter().filter(|&i| i < len).collect();
    spots.dedup();
    while spots.len() < real.len() {
        let i = rng.below(len);
        if !spots.contains(&i) {
            spots.push(i);
        }
    }
    spots.truncate(real.len());
    spots.sort_unstable();
    let mut v = vec![pad; len];
    for (&i, r) in spots.iter().zip(real) {
        v[i] = *r;
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A small write that lands in the front, then a Put list longer than a replay step.
    PutSplit,
    /// A Remove list longer than a replay step, then births.
    RemoveSplit,
    /// A Leave list longer than a replay step, then births.
    LeaveSplit,
    /// A Put list ending just short of a replay step, then the frame's expiry: the step's
    /// cap falls among the expiry's due slots.
    ExpirySplit,
    /// The next shape library, for more waiting stands than a batch, then births.
    Shapes,
    /// A Put list of two replay steps and more, every frame with a budget of nothing.
    Zero,
    /// The host's whole resync: every live slot removed, the colour rows, every record again.
    Install,
}

const PLAN: [Kind; 14] = [
    Kind::PutSplit,
    Kind::RemoveSplit,
    Kind::LeaveSplit,
    Kind::ExpirySplit,
    Kind::Shapes,
    Kind::Zero,
    Kind::Install,
    Kind::PutSplit,
    Kind::ExpirySplit,
    Kind::Shapes,
    Kind::LeaveSplit,
    Kind::RemoveSplit,
    Kind::Zero,
    Kind::PutSplit,
];

const PHASES: [&str; 4] = ["forked", "replaying", "planning", "planned"];

struct Run<'a> {
    gpu: &'a Gpu,
    sh: &'a Shapes,
    staged: LifeFeed,
    twin: LifeFeed,
    rng: Rng,
    clock: f32,
    serial: u64,
    salt: u32,
    timing: LifeTiming,
    level: usize,
    /// Slots written this round: never written again in it (a second write to a stand the
    /// twin already drew changing would capture a fade start, history the staged feed need
    /// not share), only removed.
    touched: BTreeSet<u32>,
    reached: BTreeMap<String, usize>,
}

impl Run<'_> {
    fn both(&mut self, f: impl Fn(&mut LifeFeed)) {
        f(&mut self.staged);
        f(&mut self.twin);
    }

    fn hit(&mut self, what: impl Into<String>) {
        *self.reached.entry(what.into()).or_default() += 1;
    }

    fn known(&self, r: &GpuInstance) -> bool {
        r.shape < self.twin.shapes && r.prev_shape < self.twin.shapes
    }

    /// Live stands on known shapes, not changing, not yet written this round (the twin holds
    /// every input so far).
    fn editable(&self) -> Vec<u32> {
        (0..KEEP)
            .filter(|s| !self.touched.contains(s) && !self.twin.changing.contains_key(s))
            .filter(|&s| {
                let r = self.twin.record(s);
                r.alive() && self.known(&r)
            })
            .collect()
    }

    fn free(&self) -> Vec<u32> {
        (0..KEEP).filter(|&s| !self.touched.contains(&s) && !self.twin.record(s).alive()).collect()
    }

    fn site(&mut self, taken: &mut BTreeSet<u32>) -> Option<(u32, u32)> {
        let used: BTreeSet<u32> = (0..SLOTS).map(|s| self.twin.record(s)).filter(|r| r.alive()).map(|r| r.site).collect();
        let mut open: Vec<(u32, u32)> = XS
            .iter()
            .flat_map(|&x| ZS.iter().map(move |&z| (x, z)))
            .filter(|&(x, z)| !used.contains(&(x | z << 16)) && !taken.contains(&(x | z << 16)))
            .collect();
        let at = self.rng.take(&mut open)?;
        taken.insert(at.0 | at.1 << 16);
        Some(at)
    }

    fn known_shapes(&self) -> Vec<u32> {
        let sh = self.sh;
        [sh.stem, sh.bush, sh.tree, sh.tall, sh.wide].into_iter().filter(|&s| s < self.twin.shapes).collect()
    }

    fn newcomer(&mut self, slot: u32, taken: &mut BTreeSet<u32>) -> Option<GpuInstance> {
        let at = self.site(taken)?;
        let shapes = self.known_shapes();
        let shape = shapes[self.rng.below(shapes.len())];
        self.serial += 1;
        let r = plant(slot, self.serial, shape, at, self.rng.below(3) == 0, self.rng.below(4) == 0);
        Some(arriving(self.sh, r, self.clock))
    }

    fn births(&mut self, n: usize) -> Vec<GpuInstance> {
        let mut free = self.free();
        let mut taken = BTreeSet::new();
        let mut out = Vec::new();
        while out.len() < n {
            let Some(slot) = self.rng.take(&mut free) else { break };
            let Some(r) = self.newcomer(slot, &mut taken) else { break };
            out.push(r);
        }
        self.touched.extend(out.iter().map(|r| r.slot));
        out
    }

    /// `n` real changes of slots not written this round, each slot once: births, moves,
    /// colour fades and reshapes in turn.
    fn changes(&mut self, n: usize) -> Vec<GpuInstance> {
        let mut edit = self.editable();
        let mut free = self.free();
        let mut taken = BTreeSet::new();
        let mut out = Vec::new();
        for i in 0..n {
            let clock = self.clock;
            let r = match i % 4 {
                0 => self.rng.take(&mut free).and_then(|slot| self.newcomer(slot, &mut taken)),
                1 => self.rng.take(&mut edit).and_then(|slot| {
                    let at = self.site(&mut taken)?;
                    let mut m = self.twin.record(slot);
                    m.anchor = pack_anchor(at.0, 2, at.1);
                    m.site = at.0 | at.1 << 16;
                    Some(m)
                }),
                2 => self.rng.take(&mut edit).map(|slot| {
                    let r = self.twin.record(slot);
                    let look = pack_look(((r.look & 15) + 1) as u8 % 3, 0, false, false);
                    GpuInstance { look: look | (r.look & 0xFF) << 8, t0: clock, bits: r.bits & !BIT_SETTLED, ..r }
                }),
                _ => self.rng.take(&mut edit).map(|slot| {
                    let r = self.twin.record(slot);
                    let shapes: Vec<u32> = self.known_shapes().into_iter().filter(|&s| s != r.shape).collect();
                    let shape = shapes[self.rng.below(shapes.len())];
                    GpuInstance { shape, prev_shape: r.shape, prev_fill: r.fill, t0: clock, bits: r.bits & !(BIT_SETTLED | BIT_RETURN), ..r }
                }),
            };
            out.extend(r);
        }
        self.touched.extend(out.iter().map(|r| r.slot));
        out
    }

    /// Up to `n` live, unwritten stands taken for a removal or a leave.
    fn victims(&mut self, n: usize) -> Vec<u32> {
        let mut edit = self.editable();
        let out: Vec<u32> = (0..n).filter_map(|_| self.rng.take(&mut edit)).collect();
        self.touched.extend(&out);
        out
    }

    /// The host's resync: every live slot removed, the colour rows sent, every record again
    /// (and two births).
    fn install(&mut self) {
        let live: Vec<GpuInstance> = (0..SLOTS).map(|s| self.twin.record(s)).filter(|r| r.alive()).collect();
        let slots: Vec<u32> = live.iter().map(|r| r.slot).collect();
        let births = self.births(2);
        self.salt += 1;
        let rows = rows(self.salt);
        self.both(|f| {
            f.remove(&slots);
            f.colour_rows(&rows);
            f.upsert(&live);
            f.upsert(&births);
        });
        self.touched.extend(slots);
    }

    /// An input made between frames (the `k`th of the script).
    fn inject(&mut self, k: usize) -> &'static str {
        match k % 7 {
            0 => {
                let edit = self.changes(B + 2);
                self.both(|f| f.upsert(&edit));
                "a dense edit"
            }
            1 => {
                self.salt += 1;
                let rows = rows(self.salt);
                self.both(|f| f.colour_rows(&rows));
                "a colour change"
            }
            2 => {
                let mut written: Vec<u32> = self
                    .touched
                    .iter()
                    .copied()
                    .filter(|&s| s != KEEP && self.twin.record(s).alive() && self.known(&self.twin.record(s)))
                    .collect();
                let slots: Vec<u32> = (0..2).filter_map(|_| self.rng.take(&mut written)).collect();
                if slots.is_empty() {
                    let slots = self.victims(2);
                    self.both(|f| f.remove(&slots));
                    return "a removal";
                }
                self.both(|f| f.remove(&slots));
                "a removal of a slot written earlier in the round"
            }
            3 => {
                self.both(|f| {
                    f.set_bend_exponent(1.5);
                    f.set_bend_exponent(1.0);
                });
                "a stale mark"
            }
            4 => {
                let b = self.births(1);
                self.both(|f| f.upsert(&b));
                "a small edit"
            }
            5 => {
                self.install();
                "an install"
            }
            _ => {
                self.timing.fade_s = if self.timing.fade_s == 0.3 { 0.45 } else { 0.3 };
                let t = self.timing;
                self.both(|f| f.set_timing(t));
                "a timing change"
            }
        }
    }

    fn budget(&mut self) -> Option<f64> {
        let (b, name) = match self.rng.below(6) {
            0 => (None, "budget none"),
            1 => (Some(0.0), "budget zero"),
            2 => (Some(0.02), "budget tiny"),
            3 => (Some(1e6), "budget huge"),
            _ => (Some(0.2 + self.rng.below(30) as f64 * 0.1), "budget some"),
        };
        self.hit(name);
        b
    }

    /// One round at a new clock: a settled frame, the round's inputs, then frames (inputs
    /// made between them) until nothing is owed; then the staged feed against the twin.
    fn round(&mut self, n: usize, kind: Kind, injections: &mut usize) {
        let gpu = self.gpu;
        let sh = self.sh;
        self.clock += 1.0;
        let c = self.clock;
        self.touched.clear();
        // The front at this clock before any input (no expiry yet: the last round's changes
        // stay due).
        let mut prev = frame(gpu, &mut self.staged, c, false, true).1.unwrap();
        frame(gpu, &mut self.twin, c, false, false);
        assert!(!self.staged.revisions_owed(), "round {n}: fixture: nothing owed at the round's start");
        let due = self.twin.expire_due(c).len();
        let mut bound = None;
        match kind {
            Kind::PutSplit => {
                let first = self.births(1);
                self.both(|f| f.upsert(&first));
                let real = self.changes(8);
                let len = REPLAY_CAP + 200 + self.rng.below(300);
                let list = padded(&mut self.rng, &real, self.twin.record(KEEP), len);
                self.both(|f| f.upsert(&list));
            }
            Kind::RemoveSplit | Kind::LeaveSplit => {
                let real = self.victims(5);
                let len = REPLAY_CAP + 100 + self.rng.below(300);
                let list = padded(&mut self.rng, &real, DEAD, len);
                if kind == Kind::RemoveSplit {
                    self.both(|f| f.remove(&list));
                } else {
                    self.both(|f| f.leave(&list, c));
                }
                let births = self.births(3);
                self.both(|f| f.upsert(&births));
            }
            Kind::ExpirySplit => {
                assert!(due >= 4, "round {n}: fixture: only {due} changes due for the expiry to split");
                let real = self.changes(5);
                let list = padded(&mut self.rng, &real, self.twin.record(KEEP), REPLAY_CAP - 1 - due / 2);
                self.both(|f| f.upsert(&list));
            }
            Kind::Shapes => {
                self.level += 1;
                let lib = &sh.libs[self.level];
                let waiting = self.staged.arriving(lib);
                assert!(waiting > B, "round {n}: fixture: {waiting} stands wait for library {}", self.level);
                let before = self.staged.shapes;
                self.both(|f| f.set_shapes(gpu, lib).unwrap());
                assert_eq!(self.staged.shapes, before, "round {n}: a library for {waiting} waiting stands (more than a batch) landed in the front at once");
                assert!(matches!(self.staged.queued.last(), Some(Input::Shapes(_))), "round {n}: the library did not queue");
                assert_eq!(self.twin.shapes as usize, lib.len(), "fixture: the twin takes the library at once");
                self.hit("a library for more waiting stands than a batch queued");
                let births = self.births(2);
                self.both(|f| f.upsert(&births));
            }
            Kind::Zero => {
                let real = self.changes(9);
                let len = 2 * REPLAY_CAP + 50;
                let list = padded(&mut self.rng, &real, self.twin.record(KEEP), len);
                self.both(|f| f.upsert(&list));
                // Stand writes: one a list entry, and for the frame's expiry one for the
                // input, one for its scan (fewer than 256 stands change) and one a due slot.
                // Slots planned: the changed records and the due ones.
                let writes = len + 2 + due;
                let slots = real.len() + due;
                bound = Some(1 + writes.div_ceil(REPLAY_CAP) + slots.div_ceil(B) + 1);
            }
            Kind::Install => self.install(),
        }

        let target = PHASES[n % PHASES.len()];
        let (mut targeted, mut made) = (false, 0);
        let mut fork_queue = 0;
        let mut forked_at = None;
        let mut frame_no = 0usize;
        loop {
            frame_no += 1;
            assert!(frame_no <= 80, "round {n} ({kind:?}): still owed after 80 frames");
            let budget = match (kind, frame_no) {
                (Kind::Zero, _) => {
                    self.hit("budget zero");
                    Some(0.0)
                }
                (_, 1) => Some(0.0),
                (_, 2) => None,
                _ => self.budget(),
            };
            self.staged.set_revision_frame_budget(budget);
            let before = progress(&self.staged);
            let name = before.map_or("no revision staging", |p| phase(&p, fork_queue));
            // An input between frames, in the round's target phase at least once.
            // (None before the round's first frame: a revision's inputs are the round's own.)
            let owed = self.staged.revisions_owed() && frame_no > 1;
            if owed && made < 3 && ((name == target && !targeted) || self.rng.below(4) == 0) {
                targeted |= name == target;
                let what = self.inject(*injections);
                *injections += 1;
                made += 1;
                self.hit(format!("input while {name}"));
                if before.is_some() {
                    self.hit(format!("{what} queued behind a revision"));
                }
            }
            if before.is_none() && !self.staged.before.is_empty() && !self.staged.queued.is_empty() {
                self.hit("a front write reverted at the fork");
            }
            let lists = before.map_or_else(|| self.staged.queued.iter().map(list_len).sum::<usize>(), |p| p.lists);
            let rev0 = self.staged.out().revision;
            let (queued, s) = frame(gpu, &mut self.staged, c, true, true);
            frame(gpu, &mut self.twin, c, true, false);
            let s = s.unwrap();
            let after = progress(&self.staged);
            let rev = self.staged.out().revision;
            let ctx = format!("round {n} ({kind:?}), frame {frame_no} ({name}, budget {budget:?})");
            if let Some(what) = split(&self.staged) {
                self.hit(what);
            }

            // What one frame does.
            let (planned, wrote) = match (before, after) {
                (Some(b), None) => {
                    assert!(b.planned, "{ctx}: published before its last batch was planned");
                    assert_eq!(rev, rev0 + 1, "{ctx}: a publish moves the front one revision");
                    assert_eq!(self.staged.queued.len(), queued, "{ctx}: the publish frame took inputs from the queue (a publish is its frame's only step)");
                    self.hit("publish");
                    if queued > 0 {
                        self.hit("a publish with inputs waiting");
                    }
                    if let (Some(at), Some(bound)) = (forked_at.take(), bound.take()) {
                        let frames = frame_no - at + 1;
                        assert!(frames <= bound, "{ctx}: a budget of nothing took {frames} frames, more than the caps allow ({bound})");
                        self.hit("a zero-budget revision within its bound");
                    }
                    (0, 0)
                }
                (Some(b), Some(a)) => {
                    assert!(!b.planned, "{ctx}: a planned revision did not publish alone on the next frame");
                    assert_ne!(a, b, "{ctx}: a frame with a revision staging made no step");
                    assert_eq!(rev, rev0, "{ctx}: the front moved while a revision staged");
                    (a.next - if b.written { b.next } else { 0 }, b.lists - if a.written { 0 } else { a.lists })
                }
                (None, Some(a)) => {
                    assert_eq!(rev, rev0, "{ctx}: the fork frame moved the front");
                    fork_queue = queued;
                    forked_at = Some(frame_no);
                    self.hit("fork");
                    if budget == Some(0.0) {
                        assert!(!a.written && a.at == 0 && a.queue == queued, "{ctx}: with a budget of nothing the fork is its frame's only step: {a:?}");
                    }
                    (a.next, lists - if a.written { 0 } else { a.lists })
                }
                (None, None) => {
                    assert!(self.staged.queued.is_empty() || queued == 0, "{ctx}: an owed input waited on a frame with no revision staging");
                    (0, 0)
                }
            };
            if budget.is_none() {
                assert!(planned <= B, "{ctx}: {planned} stands planned in a frame with no frame budget, more than a batch ({B})");
                assert!(wrote <= REPLAY_CAP, "{ctx}: {wrote} list entries written in a frame with no frame budget, more than a replay step");
            }
            if budget == Some(0.0) {
                if before.is_some_and(|b| !b.written) {
                    let a = after.expect("a replay step does not publish");
                    assert_eq!(a.next, 0, "{ctx}: with a budget of nothing a replay step and a batch ran in one frame");
                    assert!(wrote <= REPLAY_CAP, "{ctx}: one replay step wrote {wrote} list entries");
                }
                if before.is_some_and(|b| b.written) && after.is_some() {
                    assert!(planned <= B, "{ctx}: one batch planned {planned} stands");
                }
            }

            // The front holds: no new revision, the same clock, the same frame drawn.
            if rev == rev0 {
                let d = differences(&prev, &s);
                assert!(d.is_empty(), "{ctx}: the front changed with no revision published:\n  {}", d.join("\n  "));
                self.hit(format!("front held while {name}"));
                if let Some(a) = after {
                    self.hit(format!("front held into {}", phase(&a, fork_queue)));
                }
            }
            prev = s;
            if after.is_none() && !self.staged.revisions_owed() {
                break;
            }
        }
        assert!(bound.is_none(), "round {n}: fixture: the zero-budget revision never staged");

        // Everything published: the staged feed draws what the twin draws.
        let (_, s) = frame(gpu, &mut self.staged, c, true, true);
        let (_, t) = frame(gpu, &mut self.twin, c, true, true);
        assert!(self.twin.captured() == 0 && self.twin.moving_captures.is_empty(), "round {n}: fixture: the twin captured a fade start");
        let d = differences(&s.unwrap(), &t.unwrap());
        assert!(d.is_empty(), "round {n} ({kind:?}): the published revisions differ from the inputs taken at once:\n  {}", d.join("\n  "));
        self.hit("compared with the twin");
    }
}

/// **Staged revisions draw what the same inputs taken at once draw, the front holds on every
/// frame of every phase, and each frame does what its budget allows.** A staged feed (a batch
/// of [`B`] stands) and a twin that takes every input at once get the same calls through 14
/// rounds, each at a new clock: Put, Remove and Leave lists longer than a replay step (a step's
/// cap falls inside each), a Put just short of a step before the frame's expiry (the cap falls
/// among its due slots), two shape libraries for more waiting stands than a batch (they
/// queue), revisions with a budget of nothing every frame, and the host's whole resync. Between
/// frames come more inputs, in each phase of a revision (forked, replaying, planning, planned):
/// dense edits, colour changes, stale marks, installs, timing changes, small edits and
/// removals of slots an earlier input of the round wrote. The frame budget changes every frame
/// (none, nothing, tiny, huge, a few ms).
///
/// Each frame: a frame that publishes was planned, moves the front one revision and does
/// nothing else (the queue untouched, no fork); a frame with a revision staging makes a step;
/// with no frame budget a frame plans at most a batch and writes at most a replay step; with a
/// budget of nothing a frame does one step; a budget of nothing publishes a revision within
/// `2 + ceil(writes / REPLAY_CAP) + ceil(slots / B)` frames; and while no revision publishes,
/// the frame drawn (records, picks, cells, plant bytes, colours, canopy, glow, emitter table,
/// draw planes) is the one before. Once nothing is owed, the staged feed draws what the twin
/// draws. The script fails its fixture if any case never happens.
#[test]
fn staged_revisions_equal_the_inputs_taken_at_once_through_every_phase_and_budget() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 0.3, grow_s: 0.2, jitter: 0.0, colour_fade_s: 0.6 };
    let mut run = Run {
        gpu: &gpu,
        sh: &sh,
        staged: new_feed(&gpu, &sh, timing, B),
        twin: new_feed(&gpu, &sh, timing, 1 << 20),
        rng: Rng(0xF7A3_5EED),
        clock: 0.0,
        serial: 0,
        salt: 0,
        timing,
        level: 0,
        touched: BTreeSet::new(),
        reached: BTreeMap::new(),
    };
    // The install: 22 stands on known shapes, five waiting on each of the libraries to come,
    // and the padding stand.
    let mut taken = BTreeSet::new();
    let mut all = Vec::new();
    for slot in 0..32u32 {
        let shape = match slot {
            0..22 => [sh.stem, sh.bush, sh.tree][slot as usize % 3],
            22..27 => sh.tall,
            _ => sh.wide,
        };
        let at = run.site(&mut taken).unwrap();
        all.push(plant(slot, u64::from(slot), shape, at, slot % 3 == 0, slot % 5 == 0));
    }
    all.push(plant(KEEP, u64::from(KEEP), sh.stem, run.site(&mut taken).unwrap(), false, false));
    run.both(|f| f.upsert(&all));
    frame(&gpu, &mut run.staged, 0.0, true, false);
    frame(&gpu, &mut run.twin, 0.0, true, false);
    assert!(!run.staged.revisions_owed(), "fixture: the install publishes whole");

    let mut injections = 0;
    for (n, &kind) in PLAN.iter().enumerate() {
        run.round(n, kind, &mut injections);
    }
    println!("{injections} inputs between frames; reached {:?}", run.reached);
    let mut want: Vec<String> = [
        "a replay split in a Put list",
        "a replay split in a Remove list",
        "a replay split in a Leave list",
        "a replay split in an expiry",
        "a library for more waiting stands than a batch queued",
        "a front write reverted at the fork",
        "a colour change queued behind a revision",
        "a stale mark queued behind a revision",
        "an install queued behind a revision",
        "a timing change queued behind a revision",
        "a removal of a slot written earlier in the round queued behind a revision",
        "a publish with inputs waiting",
        "a zero-budget revision within its bound",
        "budget none",
        "budget zero",
        "budget tiny",
        "budget huge",
        "budget some",
    ]
    .map(String::from)
    .to_vec();
    for p in PHASES {
        want.push(format!("input while {p}"));
        want.push(format!("front held into {p}"));
    }
    // A planned revision's next frame publishes, so the front is checked across a frame from
    // each of the other phases (and into the planned one).
    for p in &PHASES[..3] {
        want.push(format!("front held while {p}"));
    }
    for case in &want {
        assert!(run.reached.get(case).copied().unwrap_or(0) > 0, "fixture: the script never reached {case:?}: {:?}", run.reached);
    }
    assert_eq!(run.reached.get("compared with the twin").copied(), Some(PLAN.len()));
}

// --- 2: queued expiries --------------------------------------------------------------------------

/// **Queued expiries draw what the same expiries taken one by one draw: one right after
/// another at a later clock merges, one at an earlier clock does not, and none merges across
/// a Put.** Window 0.5 s. A leaves from 8.9 (gone at 9.4), B leaves from 9.3 (gone at 9.8), C
/// arrives from 9.4 (landed at 9.9). While a dense edit stages, both feeds take expire(9.5),
/// expire(9.8), expire(9.6), a Put (B back as a new stand from 9.6, D arriving from 9.35), and
/// expire(9.9); their frames expire nothing of their own. Worked here: A and B are cleared
/// before the Put, so B's new record is a birth, not a return; C and D land at 9.9 (after the
/// Put). Guards a merge that keeps the earlier clock, a merge backwards, and an expiry moved
/// across the Put. The staged feed then draws what the twin draws.
#[test]
fn queued_expiries_equal_separate_ones_when_merged_backwards_or_around_a_put() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 0.5, grow_s: 0.2, jitter: 0.0, colour_fade_s: 0.5 };
    let (mut staged, mut twin) = (new_feed(&gpu, &sh, timing, 2), new_feed(&gpu, &sh, timing, 1 << 20));
    let at = |i: usize| (XS[i % 10], ZS[i / 10]);
    let mut all: Vec<GpuInstance> = (0..12).map(|i| plant(i as u32, i as u64, sh.bush, at(i), i % 3 == 0, i % 4 == 0)).collect();
    let a = leaving(plant(20, 20, sh.bush, at(20), true, false), 8.9);
    let b = leaving(plant(21, 21, sh.tree, at(21), true, true), 9.3);
    let c = arriving(&sh, plant(22, 22, sh.stem, at(22), false, false), 9.4);
    all.extend([a, b, c]);
    let back = GpuInstance { t0: 9.6, bits: b.bits & !(BIT_LEAVING | BIT_SETTLED), shape: sh.bush, prev_shape: sh.empty, ..b };
    let d = arriving(&sh, plant(23, 23, sh.bush, at(23), true, false), 9.35);
    let moved: Vec<GpuInstance> = (0..6).map(|i| GpuInstance { anchor: pack_anchor(at(40 + i).0, 2, at(40 + i).1), site: at(40 + i).0 | at(40 + i).1 << 16, ..all[i] }).collect();
    for f in [&mut staged, &mut twin] {
        f.upsert(&all);
        frame(&gpu, f, 9.0, false, false);
        f.upsert(&moved);
    }
    frame(&gpu, &mut twin, 10.0, false, false);
    staged.set_revision_frame_budget(Some(0.0));
    frame(&gpu, &mut staged, 10.0, false, false);
    assert!(staged.staging_revision(), "fixture: the dense edit stages");
    for f in [&mut staged, &mut twin] {
        f.expire(9.5);
        f.expire(9.8);
        f.expire(9.6);
        f.upsert(&[back, d]);
        f.expire(9.9);
    }
    assert!(staged.queued.iter().any(|op| matches!(op, Input::Expire(_))), "fixture: the expiries queued behind the revision");
    staged.set_revision_frame_budget(None);
    for _ in 0..40 {
        if !staged.revisions_owed() {
            break;
        }
        frame(&gpu, &mut staged, 10.0, false, false);
        frame(&gpu, &mut twin, 10.0, false, false);
    }
    assert!(!staged.revisions_owed(), "the queued expiries never published");
    let (_, s) = frame(&gpu, &mut staged, 10.0, false, true);
    let (_, t) = frame(&gpu, &mut twin, 10.0, false, true);
    let (s, t) = (s.unwrap(), t.unwrap());
    assert!(!staged.record(20).alive(), "A's leave ended at 9.4: expire(9.5) clears it");
    let r = staged.record(21);
    assert!(r.alive() && r.bits & BIT_RETURN == 0 && r.prev_shape == sh.empty, "B was cleared at 9.8, before the Put: its new record is a birth, not a return: {r:?}");
    for (slot, what) in [(22, "C"), (23, "D")] {
        let r = staged.record(slot);
        assert!(r.prev_shape == r.shape && r.prev_fill == r.fill && staged.changing.get(&slot).is_none(), "{what} landed by 9.9 and expire(9.9) after the Put settles it: {r:?}");
    }
    let diff = differences(&s, &t);
    assert!(diff.is_empty(), "the queued expiries against the twin that took them one by one:\n  {}", diff.join("\n  "));
}

#[path = "presenter_cpu_independent.rs"]
mod presenter_cpu;
