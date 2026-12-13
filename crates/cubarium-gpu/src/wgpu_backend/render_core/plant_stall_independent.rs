//! APP-STALL-TESTS-2: independent checks of the plant state APP-STALL-2 keeps as stands
//! change instead of rebuilding each frame: the emitter table's lists, the fading shade's
//! columns (and those a staged revision owes at its publish), the shared copy-on-write tables
//! a staging back copy writes, the plant-byte page gather, and the freeing of a replaced front.
//!
//! The oracle is never the kept path: a fresh feed installed from the same final records (the
//! whole rebuild), a twin that never took the edit, a twin that took it at once, or columns
//! and counts worked out here. A child of `plant_stall_tests` (so it reaches the feed's kept
//! lists); its fixtures are its own. Skips without a GPU.
#![forbid(unsafe_code)]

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

/// Neither x nor z a whole number of bricks: the last brick on each is partial.
const W: (u32, u32, u32) = (60, 24, 44);
const COLS: u32 = W.0 * W.2;
const SOLID: [u32; 8] = [1 << 1, 0, 0, 0, 0, 0, 0, 0];
const KEYS: KeyLayout = KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 };

// --- shapes --------------------------------------------------------------------------------

fn trunk(h: i32) -> Vec<ShapeCell> {
    (0..h).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: (dy * 9000) as u16 }).collect()
}

fn crown(v: &mut Vec<ShapeCell>, r: i32, dy: i32) {
    for dx in -r..=r {
        for dz in -r..=r {
            v.push(ShapeCell { offset: [dx, dy, dz], tag: 0x10, material: 2, rank: (dy * 9000) as u16 });
        }
    }
}

fn push(lib: &mut ShapeLib, v: Vec<ShapeCell>) -> u32 {
    let top = v.iter().map(|c| c.offset[1]).max().unwrap_or(0);
    lib.push(&v, top, None).unwrap()
}

/// Three libraries, each grown from the one before (as the host's encoder sends them): the
/// first with a stem, a bush, a tree and the empty shape; the second adds a tall tree; the
/// third a wide bush.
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
        let bush = push(&mut v0, {
            let mut v = trunk(2);
            crown(&mut v, 1, 2);
            v
        });
        let tree = push(&mut v0, {
            let mut v = trunk(4);
            crown(&mut v, 1, 4);
            crown(&mut v, 1, 5);
            v
        });
        let empty = push(&mut v0, Vec::new());
        let mut v1 = v0.clone();
        let tall = push(&mut v1, {
            let mut v = trunk(5);
            crown(&mut v, 1, 5);
            v
        });
        let mut v2 = v1.clone();
        let wide = push(&mut v2, {
            let mut v = trunk(2);
            crown(&mut v, 2, 2);
            v
        });
        Shapes { libs: [v0, v1, v2], stem, bush, tree, empty, tall, wide }
    }

    /// The crown's height above the anchor (for a disc at the crown).
    fn top(&self, shape: u32) -> u32 {
        if shape == self.stem { 0 } else if shape == self.bush || shape == self.wide { 2 } else if shape == self.tree { 5 } else { 5 }
    }
}

// --- records -------------------------------------------------------------------------------

/// A settled stand anchored at `(x, y, z)`, its site the anchor's column; with `disc`, one
/// canopy disc at its crown shading the columns within 2 of the site (13 columns).
fn plant(sh: &Shapes, slot: u32, shape: u32, (x, y, z): (u32, u32, u32), disc: bool) -> GpuInstance {
    let look = pack_look(1, 0, false, false);
    let mut r = GpuInstance {
        slot,
        id: split_id(0x7A00_0000 + u64::from(slot)),
        anchor: pack_anchor(x, y, z),
        site: x | z << 16,
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | BIT_SETTLED | 1 << SPECIES_SHIFT | pack_order(y, 0),
        look: look | look << 8,
        fill: [FULL; LAYERS],
        prev_fill: [FULL; LAYERS],
        ..GpuInstance::default()
    };
    if disc {
        r.discs[0] = pack_disc((y + sh.top(shape)) as u16, 512, 2, 4);
    }
    r
}

/// `r` arriving from nothing at `t0`.
fn arriving(sh: &Shapes, mut r: GpuInstance, t0: f32) -> GpuInstance {
    r.prev_shape = sh.empty;
    r.bits &= !BIT_SETTLED;
    r.t0 = t0;
    r
}

/// The columns a disc of reach 2 and squared radius 4 at site `(x, z)` shades, worked here
/// (no seam: every site used with it is at least 2 from an edge).
fn disc_cols(x: u32, z: u32) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for dz in -2i32..=2 {
        for dx in -2i32..=2 {
            if dx * dx + dz * dz <= 4 {
                out.insert((x as i32 + dx) as u32 + W.0 * (z as i32 + dz) as u32);
            }
        }
    }
    out
}

fn feed(gpu: &Gpu, lib: &ShapeLib, timing: LifeTiming, budget: usize) -> LifeFeed {
    let mut f = LifeFeed::new(gpu, W, true, lib).unwrap();
    f.set_timing(timing);
    f.set_revision_budget(budget);
    f
}

/// What one frame left that these tests compare.
struct Seen {
    rebuilt: bool,
    canopy: wgpu::Buffer,
    emit_cap: u32,
}

/// One frame of the plant work as `FeedWorld::frame` orders it (`expire`: the host's expiry
/// first; a fresh feed installed from final records skips it).
fn frame_at(gpu: &Gpu, f: &mut LifeFeed, clock: f32, expire: bool, lane: Option<&wgpu::Buffer>) -> Seen {
    let mut e = gpu.encoder("independent stall frame");
    if expire {
        f.expire(clock);
    }
    f.record_expand(gpu, &mut e, None).unwrap();
    if let Some(lane) = lane {
        f.record_glow_terrain(gpu, &mut e, lane, SOLID).unwrap();
    }
    let canopy = f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    let emit = f.record_emit_table(gpu, &mut e, clock).unwrap();
    gpu.queue.submit([e.finish()]);
    let errors = gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    Seen { rebuilt: canopy.rebuilt, canopy: canopy.buffer, emit_cap: emit.cap }
}

fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32) -> Seen {
    frame_at(gpu, f, clock, true, None)
}

/// The whole canopy plane: shade (four words a column), then the crown counts (row 8).
fn plane(gpu: &Gpu, seen: &Seen) -> Vec<u32> {
    read_words(gpu, &seen.canopy, u64::from(9 * COLS) * 4).unwrap()
}

/// Each brick's claimants with their plant bytes, as a set (their order in a bin is storage).
fn bins(gpu: &Gpu, f: &LifeFeed) -> Vec<Vec<[u32; 4]>> {
    let r = f.read(gpu).unwrap();
    r.bin_offsets
        .windows(2)
        .map(|w| {
            let mut v = r.bin_cells[w[0] as usize..w[1] as usize].to_vec();
            v.sort_unstable();
            v
        })
        .collect()
}

/// Each slot's drawn cell count (slots with none left out).
fn slot_cells(gpu: &Gpu, f: &LifeFeed) -> BTreeMap<u32, u32> {
    let r = f.read(gpu).unwrap();
    r.offsets
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[1] > w[0])
        .map(|(s, w)| (s as u32, w[1] - w[0]))
        .collect()
}

fn first_diff<T: PartialEq + std::fmt::Debug>(a: &[T], b: &[T]) -> Option<String> {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => Some(format!("first difference at {i} of {}/{}: {:?} vs {:?}", a.len(), b.len(), a[i], b[i])),
        None if a.len() != b.len() => Some(format!("{} vs {} entries", a.len(), b.len())),
        None => None,
    }
}

fn assert_plane(a: &[u32], b: &[u32], what: &str) {
    if let Some(d) = first_diff(a, b) {
        let i = d.split_whitespace().nth(3).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        panic!("{what}: canopy planes differ (word {i}: row {}, column {}): {d}", i / COLS, i % COLS);
    }
}

/// A feed installed from `records` alone (alive ones), on `lib` with `timing`, drawn at
/// `clock` with `lane`: the whole rebuild.
fn fresh(gpu: &Gpu, lib: &ShapeLib, timing: LifeTiming, records: &[GpuInstance], clock: f32, lane: Option<&wgpu::Buffer>) -> (LifeFeed, Seen) {
    let mut f = feed(gpu, lib, timing, 1 << 20);
    let live: Vec<GpuInstance> = records.iter().copied().filter(|r| r.alive()).collect();
    f.upsert(&live);
    let seen = frame_at(gpu, &mut f, clock, false, lane);
    (f, seen)
}

/// Each slot's record, a dead one as empty (a freed slot may keep its number).
fn records(f: &LifeFeed, slots: u32) -> Vec<GpuInstance> {
    (0..slots).map(|s| f.record(s)).map(|r| if r.alive() { r } else { GpuInstance::default() }).collect()
}

// --- 1: the kept emitter lists against a whole rebuild, through a random edit script --------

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

const SLOTS: u32 = 16;

/// The emitter lists of `f` as the next table reads them: job slots, edge page bricks, cells.
fn lists(f: &LifeFeed) -> (Vec<u32>, Vec<[u32; 2]>, u64) {
    let (jobs, edges, cells, _) = f.emit_index_lists();
    (jobs, edges, cells)
}

/// The edge list's bricks, each listed once with every 64-claimant chunk of its page in `f`
/// (the chunks are `f`'s storage: a page's capacity follows its history).
fn edge_bricks(f: &LifeFeed, edges: &[[u32; 2]], ctx: &str) -> Vec<u32> {
    let mut bricks: Vec<u32> = edges.iter().map(|e| e[0]).collect();
    bricks.dedup();
    let mut want = Vec::new();
    for &b in &bricks {
        let cap = f.ranges.pages.get(&b).map_or(0, |p| p.range.capacity);
        want.extend((0..cap).step_by(64).map(|k| [b, k]));
    }
    assert!(edges == want.as_slice(), "{ctx}: the edge list is not each brick once with its page's chunks: {edges:?}");
    bricks
}

#[derive(Default)]
struct Reached(BTreeMap<&'static str, usize>);

impl Reached {
    fn hit(&mut self, what: &'static str) {
        *self.0.entry(what).or_default() += 1;
    }
}

/// A site no other live stand of `f` (and none of `taken`) holds, or `None`.
fn site(rng: &mut Rng, f: &LifeFeed, taken: &BTreeSet<u32>) -> Option<(u32, u32, u32)> {
    for _ in 0..8 {
        let at = (rng.pick(&[3, 10, 17, 24, 31, 38, 45, 52, 57]), rng.pick(&[2, 2, 10]), rng.pick(&[3, 9, 16, 23, 30, 37, 41]));
        let s = at.0 | at.2 << 16;
        if !taken.contains(&s) && (0..SLOTS).all(|k| !f.record(k).alive() || f.record(k).site != s) {
            return Some(at);
        }
    }
    None
}

/// A new stand for `slot`: a known shape or one still to arrive, now and then a disc and an
/// emissive accent; arriving from nothing half the time.
fn newcomer(rng: &mut Rng, sh: &Shapes, f: &LifeFeed, slot: u32, clock: f32, taken: &BTreeSet<u32>, serial: u64) -> Option<GpuInstance> {
    let shape = rng.pick(&[sh.stem, sh.bush, sh.tree, sh.bush, sh.tall, sh.wide]);
    let at = site(rng, f, taken)?;
    let mut r = plant(sh, slot, shape, at, rng.below(3) == 0);
    r.id = split_id(0x5EED_0000 + serial);
    if rng.below(4) == 0 {
        r.emit = 1 << 8;
    }
    if rng.below(2) == 0 {
        r = arriving(sh, r, clock);
    }
    Some(r)
}

/// **The kept emitter lists equal a whole rebuild after every frame of a random edit script.**
/// Births, slot reuse, removals, moves, colour fades, emission changes, thinning, reshapes,
/// leaves and returns (a fade starting and ending), stands on shapes still to arrive and two
/// libraries arriving (a stand can wait through the first for the second; an arrival shares
/// its frame with other edits and, for more waiting stands than a batch, stages; while it
/// stages the front is not compared, and as it publishes its drawn cells are), stale marks (bend
/// away and back), fade length changes, and dense edits that stage as revisions (budget 3),
/// some sent while one stages (back-to-back revisions). After each frame the lists the table
/// read (jobs, their cells, the edge pages) equal those of a fresh feed installed from the
/// front's records on the front's library, whenever no fade start was captured (a captured
/// start is history the records do not carry). The script fails its fixture if any of those
/// cases never happens. Guards a slot's part not taken out or not counted again.
#[test]
fn the_kept_emitter_lists_equal_a_whole_rebuild_through_a_random_edit_script() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let mut timing = LifeTiming { fade_s: 0.3, grow_s: 0.2, jitter: 0.0, colour_fade_s: 0.6 };
    let mut f = feed(&gpu, &sh.libs[0], timing, 3);
    // FRAME-TAILS: seed 0xA5_7A13 (0xA5_7A11 before): with a publish on a frame of its own the
    // old seed's script no longer brings a library for more waiting stands than a batch.
    let mut rng = Rng(0xA5_7A13);
    let mut reached = Reached::default();
    let mut level = 0usize;
    let mut serial = 0u64;
    let mut clock = 0.0f32;
    let (mut compared, mut frames) = (0usize, 0usize);
    // Slots a dense edit sent while a revision stages has written (and their sites).
    let mut queued_slots = BTreeSet::new();
    let mut queued_sites = BTreeSet::new();
    let mut published_last = false;
    // A revision carrying a library arrival stages: until it publishes, the front draws the
    // published geometry but already holds the new library (`set_shapes` runs before the
    // freeze), so a fresh feed on the front's library is no reference for it.
    let mut arrival_staging = false;
    for slot in 0..10 {
        serial += 1;
        if let Some(r) = newcomer(&mut rng, &sh, &f, slot, clock, &BTreeSet::new(), serial) {
            f.upsert(&[r]);
        }
    }
    for step in 0..72 {
        clock += 0.15;
        let staging = f.staging_revision();
        let mut removed_now = BTreeSet::new();
        let mut arrived = false;
        if staging {
            // A dense edit while one stages: it queues, and stages as the next revision.
            if rng.below(2) == 0 {
                let free: Vec<u32> = (0..SLOTS).filter(|&s| !f.record(s).alive() && !queued_slots.contains(&s)).collect();
                for &slot in free.iter().take(4) {
                    serial += 1;
                    if let Some(r) = newcomer(&mut rng, &sh, &f, slot, clock, &queued_sites, serial) {
                        queued_sites.insert(r.site);
                        queued_slots.insert(slot);
                        f.upsert(&[r]);
                    }
                }
            }
        } else {
            queued_slots.clear();
            queued_sites.clear();
            let users = |id: u32| (0..SLOTS).map(|s| f.record(s)).filter(|r| r.alive() && (r.shape == id || r.prev_shape == id)).count();
            let next = [sh.tall, sh.wide].get(level).copied();
            // A library arrives for any number of waiting stands, with other edits in its
            // frame: one for more waiting stands than a batch holds (3) stages.
            let arrival = next.filter(|&id| step > 20 && step % 6 == 0 && users(id) > 0);
            if let Some(id) = arrival {
                arrived = true;
                reached.hit("a waiting stand's shape arrives");
                let (mut waiting, wide_waits) = (users(id), users(sh.wide) > 0);
                // FRAME-TAILS-TESTS: until an arrival has found more waiting stands than a
                // batch, stands on the arriving shape join it (the first free slots, the first
                // free sites, no draw on the script's numbers): the case no longer rests on the
                // seed.
                if waiting <= 3 && !reached.0.contains_key("an arrival for more waiting stands than a batch") {
                    for slot in 0..SLOTS {
                        if waiting > 3 {
                            break;
                        }
                        if f.record(slot).alive() {
                            continue;
                        }
                        let open = [3, 10, 17, 24, 31, 38, 45, 52, 57]
                            .into_iter()
                            .flat_map(|x| [3, 9, 16, 23, 30, 37, 41].into_iter().map(move |z| (x, 2, z)))
                            .find(|&(x, _, z)| (0..SLOTS).all(|k| !f.record(k).alive() || f.record(k).site != (x | z << 16)));
                        let Some(at) = open else { break };
                        serial += 1;
                        f.upsert(&[GpuInstance { id: split_id(0x5EED_0000 + serial), ..plant(&sh, slot, id, at, false) }]);
                        waiting += 1;
                    }
                }
                if waiting > 3 {
                    reached.hit("an arrival for more waiting stands than a batch");
                }
                if id == sh.tall && wide_waits {
                    reached.hit("a stand waits through an arrival");
                }
                level += 1;
                f.set_shapes(&gpu, &sh.libs[level]).unwrap();
            }
            let ops = if step % 9 == 4 { 6 } else { 1 + rng.below(2) };
            if arrival.is_some() {
                reached.hit("an arrival shares its frame with other edits");
            }
            for _ in 0..ops {
                let roll = rng.below(100);
                let leaving = |r: &GpuInstance| r.alive() && r.bits & BIT_LEAVING != 0;
                let eligible: Vec<u32> = (0..SLOTS)
                    .filter(|&s| {
                        let r = f.record(s);
                        match roll {
                            0..=21 => !leaving(&r),
                            30..=39 => r.alive() && settled(&r),
                            76..=83 => leaving(&r),
                            84..=99 => true,
                            _ => r.alive() && !leaving(&r),
                        }
                    })
                    .collect();
                if eligible.is_empty() {
                    continue;
                }
                let slot = rng.pick(&eligible);
                let r = f.record(slot);
                match roll {
                    0..=21 => {
                        serial += 1;
                        let Some(new) = newcomer(&mut rng, &sh, &f, slot, clock, &BTreeSet::new(), serial) else { continue };
                        if r.alive() {
                            f.remove(&[slot]);
                            reached.hit("slot reuse");
                        } else {
                            reached.hit("birth");
                        }
                        f.upsert(&[new]);
                    }
                    22..=29 => {
                        f.remove(&[slot]);
                        removed_now.insert(slot);
                        reached.hit("removal");
                    }
                    30..=39 => {
                        let Some(at) = site(&mut rng, &f, &BTreeSet::new()) else { continue };
                        let mut m = r;
                        m.anchor = pack_anchor(at.0, at.1, at.2);
                        m.site = at.0 | at.2 << 16;
                        m.bits = (m.bits & !(0xFFFF << ORDER_SHIFT)) | pack_order(at.1, 0);
                        f.upsert(&[m]);
                        reached.hit("move");
                    }
                    40..=49 => {
                        let w = ((r.look & 15) + 1) % 3;
                        let look = pack_look(w as u8, 0, false, false);
                        f.upsert(&[GpuInstance { look: look | (r.look & 0xFF) << 8, t0: clock, bits: r.bits & !BIT_SETTLED, ..r }]);
                        reached.hit("colour");
                    }
                    50..=57 => {
                        f.upsert(&[GpuInstance { emit: r.emit ^ 1 << 8, ..r }]);
                        reached.hit("emission");
                    }
                    58..=65 => {
                        let mut t = GpuInstance { prev_fill: r.fill, prev_shape: r.shape, t0: clock, bits: r.bits & !(BIT_SETTLED | BIT_RETURN), ..r };
                        t.fill[0] = if r.fill[0] == FULL { fill_q24(0.3) } else { FULL };
                        f.upsert(&[t]);
                        reached.hit("thinning");
                    }
                    66..=75 => {
                        f.leave(&[slot], clock);
                        reached.hit("fade start");
                    }
                    76..=83 => {
                        f.upsert(&[GpuInstance { bits: r.bits & !(BIT_LEAVING | BIT_SETTLED), t0: clock, ..r }]);
                        reached.hit("return");
                    }
                    84..=89 if r.alive() && !leaving(&r) => {
                        let shape = rng.pick(&[sh.stem, sh.bush, sh.tree, sh.tall, sh.wide]);
                        f.upsert(&[GpuInstance { shape, prev_shape: r.shape, prev_fill: r.fill, t0: clock, bits: r.bits & !(BIT_SETTLED | BIT_RETURN), ..r }]);
                        reached.hit("reshape");
                    }
                    94..=97 => {
                        f.set_bend_exponent(1.5);
                        f.set_bend_exponent(1.0);
                        reached.hit("stale mark");
                    }
                    98..=99 => {
                        timing.fade_s = if timing.fade_s == 0.3 { 0.45 } else { 0.3 };
                        f.set_timing(timing);
                        reached.hit("fade length");
                    }
                    _ => {}
                }
            }
        }
        let before = records(&f, SLOTS);
        let revision = f.out().revision;
        frame(&gpu, &mut f, clock);
        frames += 1;
        let after = records(&f, SLOTS);
        for s in 0..SLOTS as usize {
            if before[s].alive() && before[s].bits & BIT_LEAVING != 0 && !after[s].alive() && !removed_now.contains(&(s as u32)) {
                reached.hit("fade end (expiry)");
            }
        }
        if !staging && f.staging_revision() {
            reached.hit("freeze");
            if published_last {
                reached.hit("back-to-back revision");
            }
        }
        published_last = staging && !f.staging_revision();
        if arrived && f.staging_revision() {
            arrival_staging = true;
            reached.hit("an arrival stages");
        }
        let arrival_published = arrival_staging && !f.staging_revision();
        if !f.staging_revision() {
            arrival_staging = false;
        }
        if published_last {
            assert_eq!(f.out().revision, revision + 1, "step {step}: one revision per published edit");
            reached.hit("publish");
        }

        if f.captured() == 0 && f.moving_captures.is_empty() && !arrival_staging {
            let ctx = format!("step {step} (clock {clock:.2}, {})", if f.staging_revision() { "staging" } else { "published" });
            let (whole, _) = fresh(&gpu, &f.models, f.timing(), &records(&f, SLOTS), clock, None);
            let (jobs, edges, cells) = lists(&f);
            let (want_jobs, want_edges, want_cells) = lists(&whole);
            assert_eq!(jobs, want_jobs, "{ctx}: the emitter jobs differ from a whole rebuild");
            assert_eq!(cells, want_cells, "{ctx}: the emitter cells differ from a whole rebuild");
            let bricks = edge_bricks(&f, &edges, &ctx);
            let mut want_bricks: Vec<u32> = want_edges.iter().map(|e| e[0]).collect();
            want_bricks.dedup();
            assert_eq!(bricks, want_bricks, "{ctx}: the emitter edge pages differ from a whole rebuild");
            compared += 1;
            if arrival_published {
                assert_eq!(slot_cells(&gpu, &f), slot_cells(&gpu, &whole), "{ctx}: drawn cells per stand as a staged arrival publishes");
                reached.hit("compared as a staged arrival publishes");
            }
            if !jobs.is_empty() {
                reached.hit("compared with jobs listed");
            }
        }
    }
    println!("{frames} frames, {compared} compared with a whole rebuild; reached {:?}", reached.0);
    for case in [
        "birth", "slot reuse", "removal", "move", "colour", "emission", "thinning", "reshape", "fade start", "return",
        "fade end (expiry)", "a waiting stand's shape arrives", "an arrival for more waiting stands than a batch",
        "an arrival shares its frame with other edits", "an arrival stages", "compared as a staged arrival publishes",
        "a stand waits through an arrival", "stale mark",
        "fade length", "freeze", "publish", "back-to-back revision", "compared with jobs listed",
    ] {
        assert!(reached.0.get(case).copied().unwrap_or(0) > 0, "fixture: the script never reached {case:?}: {:?}", reached.0);
    }
    assert!(compared * 2 >= frames, "fixture: too few frames compared ({compared} of {frames})");
}

/// Each growing crown has one settled neighbour on its left. Only two entries per
/// pair belong in the GPU table, even after the lists grow, freeze and shrink.
#[test]
fn crown_sizes_and_edges_survive_a_pause_and_a_shorter_emitter_list() {
    use crate::voxel::{EmitCell, emit_word};
    let Some(gpu) = gpu() else { return };
    let mut sh = Shapes::new();
    let cap = push(&mut sh.libs[0], vec![ShapeCell { offset: [0; 3], tag: 0x10, material: 2, rank: 0 }]);
    let timing = LifeTiming { fade_s: 2.0, grow_s: 1.0, jitter: 0.0, colour_fade_s: 2.0 };
    let mut f = feed(&gpu, &sh.libs[0], timing, 32);
    let pair = |slot, x: u32| [
        plant(&sh, slot, cap, (x - 1, 2, 4), false),
        arriving(&sh, plant(&sh, slot + 1, cap, (x, 2, 4), false), 1.0),
    ];
    let check = |f: &mut LifeFeed, clock, growing: &[u32], size: f32, stage| {
        let seen = frame(&gpu, f, clock);
        assert_ne!(seen.emit_cap, 0, "{stage}: missing emitter table");
        let mut got = f.read_emit_table(&gpu, seen.emit_cap).unwrap();
        got.retain(|e| e[0] != 0);
        got.sort_unstable();
        let mut want = Vec::new();
        for &x in growing {
            let cell = (4 * W.1 + 2) * W.0 + x;
            let mut neighbour = EmitCell::none(cell - 1);
            neighbour.edge[1] = Some(1.0 - size);
            let mut opening = EmitCell::none(cell);
            opening.plant = Some(size);
            for e in [neighbour, opening] {
                want.push([e.cell + 1, 0, 0, emit_word(&e)]);
            }
        }
        assert_eq!(got, want, "{stage}");
    };

    // Rank zero starts at 1 s. Halfway through the second the crown is half-grown.
    f.upsert(&pair(0, 5));
    check(&mut f, 1.5, &[5], 0.5, "first pair");
    check(&mut f, 1.5, &[5], 0.5, "short idle");
    f.upsert(&pair(2, 27));
    f.upsert(&pair(4, 49));
    check(&mut f, 1.5, &[5, 27, 49], 0.5, "three separate bricks");
    for _ in 0..3 {
        frame(&gpu, &mut f, 1.5);
    }
    check(&mut f, 1.5, &[5, 27, 49], 0.5, "paused");
    // The last job must move to the front. At 3/4 of a second the eased size is 27/32.
    f.remove(&[1, 3]);
    check(&mut f, 1.75, &[49], 27.0 / 32.0, "resumed with only the last pair growing");
}

/// **A library that brings the shapes of more waiting stands than a batch holds draws every
/// one of them.** Seven settled stands wait on the tall tree (not in the feed's library), two
/// stand on known shapes; the revision budget is 2, so the library's arrival is a dense
/// edit. Once it has published, each stand draws the cells a fresh feed installed with the
/// new library draws, and the emitter lists equal that feed's.
#[test]
fn a_library_arriving_for_more_waiting_stands_than_a_batch_draws_every_one() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 0.3, grow_s: 0.2, jitter: 0.0, colour_fade_s: 0.6 };
    let mut f = feed(&gpu, &sh.libs[0], timing, 2);
    let mut all = vec![plant(&sh, 0, sh.bush, (3, 2, 3), false), plant(&sh, 1, sh.tree, (31, 2, 30), false)];
    for i in 0..7u32 {
        all.push(plant(&sh, 2 + i, sh.tall, (10 + 7 * i, 2, 16), false));
    }
    f.upsert(&all);
    frame(&gpu, &mut f, 0.0);
    let waiting = slot_cells(&gpu, &f);
    assert_eq!(waiting.keys().copied().collect::<Vec<_>>(), [0, 1], "fixture: the waiting stands draw nothing yet");

    f.set_shapes(&gpu, &sh.libs[1]).unwrap();
    let mut clock = 0.0;
    let mut staged = 0;
    for _ in 0..20 {
        clock += 0.1;
        frame(&gpu, &mut f, clock);
        if !f.staging_revision() {
            break;
        }
        staged += 1;
    }
    assert!(!f.staging_revision(), "the library's revision never published");
    clock += 0.1;
    frame(&gpu, &mut f, clock);
    println!("staged over {staged} frames");
    let (whole, _) = fresh(&gpu, &sh.libs[1], timing, &records(&f, 9), clock, None);
    assert_eq!(slot_cells(&gpu, &f), slot_cells(&gpu, &whole), "drawn cells per stand after the library arrived (staged over {staged} frames)");
    assert_eq!(lists(&f).0, lists(&whole).0, "emitter jobs after the library arrived");
}

// --- 2: the fading index ---------------------------------------------------------------------

/// **The fading index holds exactly what the whole gather takes, and the canopy equals a whole
/// rebuild's, through returns, removals and fade length changes mid-fade.** Four stands with
/// discs leave at 1.0 (fade 0.4), two of them overlapping (A and B share columns); B returns
/// mid-fade (A still holds the shared columns), C is removed mid-fade, A and D's fades end;
/// then the fade grows to 1.0 mid-way, so A and D shade again, part way out. After each frame
/// the held columns are those of every leaving stand with discs whose fade had not ended by
/// the frame's previous build, worked here; the canopy plane (shade and crown counts) equals
/// a fresh feed's from the same records, timing and clock; and a frame with nothing fading
/// builds no canopy.
#[test]
fn the_fading_index_equals_the_whole_gather_through_returns_removals_and_a_new_fade_length() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let mut timing = LifeTiming { fade_s: 0.4, grow_s: 0.05, jitter: 0.0, colour_fade_s: 30.0 };
    let mut f = feed(&gpu, &sh.libs[0], timing, 1 << 20);
    let at = [(10, 10), (12, 10), (30, 30), (45, 20), (25, 4)];
    let stands: Vec<GpuInstance> = at.iter().enumerate().map(|(i, &(x, z))| plant(&sh, 1 + i as u32, sh.bush, (x, 2, z), true)).collect();
    let cols = |slots: &[u32]| -> Vec<u32> {
        let mut out = BTreeSet::new();
        for &s in slots {
            let (x, z) = at[s as usize - 1];
            out.extend(disc_cols(x, z));
        }
        out.into_iter().collect()
    };
    f.upsert(&stands);
    let check = |f: &mut LifeFeed, clock: f32, timing: LifeTiming, held: &[u32], what: &str| -> bool {
        let seen = frame(&gpu, f, clock);
        assert_eq!(f.fade_held_columns(), cols(held), "{what} (clock {clock}): the held fading columns, stands {held:?}");
        let (_, whole) = fresh(&gpu, &sh.libs[0], timing, &records(f, 8), clock, None);
        assert_plane(&plane(&gpu, &seen), &plane(&gpu, &whole), &format!("{what} (clock {clock})"));
        seen.rebuilt
    };
    check(&mut f, 0.0, timing, &[], "installed");
    check(&mut f, 0.1, timing, &[], "settled");
    f.leave(&[1, 2, 3, 4], 1.0);
    check(&mut f, 1.0, timing, &[1, 2, 3, 4], "four leave");
    check(&mut f, 1.1, timing, &[1, 2, 3, 4], "fading");
    let b = f.record(2);
    f.upsert(&[GpuInstance { bits: b.bits & !(BIT_LEAVING | BIT_SETTLED), t0: 1.2, ..b }]);
    assert!(f.record(2).bits & BIT_RETURN != 0, "fixture: B's record is a return");
    check(&mut f, 1.2, timing, &[1, 3, 4], "B returns mid-fade (A holds the shared columns)");
    f.remove(&[3]);
    check(&mut f, 1.3, timing, &[1, 4], "C removed mid-fade");
    // A and D's fades end at 1.4: the build after one at or past it lets them go.
    check(&mut f, 1.45, timing, &[1, 4], "the last build of A and D's fade");
    check(&mut f, 1.5, timing, &[], "A and D's fades over");
    assert!(!check(&mut f, 1.55, timing, &[], "nothing fades"), "a frame with nothing fading or changed built the canopy");
    timing.fade_s = 1.0;
    f.set_timing(timing);
    check(&mut f, 1.6, timing, &[1, 4], "the fade grows to 1.0 mid-way: A and D shade again");
    check(&mut f, 1.8, timing, &[1, 4], "the longer fade");
    // Their fade now ends at 2.0: held at the build after 1.8, let go at the one after that.
    check(&mut f, 2.05, timing, &[1, 4], "the last build of the longer fade");
    check(&mut f, 2.1, timing, &[], "the longer fade over");
    assert!(!check(&mut f, 2.15, timing, &[], "nothing fades again"), "a frame with nothing fading built the canopy");
}

/// **A staged revision's owed shade is resolved on the frame it publishes, and only then.**
/// Two feeds take the same calls: `staged` stages a dense edit one stand a frame, `direct`
/// takes it at once. Stand 2 leaves before the edit (its shade fading as the revision freezes
/// and gone while it stages); the edit has stand 1 leave from before the freeze (a fade that
/// begins and ends inside the staged records) and three stands arrive with discs. On the
/// publishing frame the canopy plane equals `direct`'s at the same clock; on the next frame
/// neither builds a canopy (nothing fades or moves), and the planes still agree. Guards the
/// owed columns dropped, resolved a frame late, or resolved again.
#[test]
fn a_staged_revision_resolves_its_owed_shade_on_its_publish_frame_and_never_again() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 30.0 };
    let (mut staged, mut direct) = (feed(&gpu, &sh.libs[0], timing, 1), feed(&gpu, &sh.libs[0], timing, 64));
    let first: Vec<GpuInstance> = (0..4).map(|i| plant(&sh, 1 + i, sh.bush, (8 + 12 * i, 2, 20), true)).collect();
    let arrivals: Vec<GpuInstance> = (0..3).map(|i| arriving(&sh, plant(&sh, 10 + i, sh.bush, (10 + 14 * i, 2, 36), true), 1.0)).collect();
    for f in [&mut staged, &mut direct] {
        f.upsert(&first);
        frame(&gpu, f, 0.0);
        frame(&gpu, f, 0.05);
        f.leave(&[2], 0.95);
        frame(&gpu, f, 0.95);
        f.leave(&[1], 0.95);
        f.upsert(&arrivals);
    }
    let mut clock = 1.0;
    let mut staging_frames = 0;
    loop {
        let s = frame(&gpu, &mut staged, clock);
        let d = frame(&gpu, &mut direct, clock);
        if !staged.staging_revision() {
            assert!(staging_frames >= 3 && clock > 1.2, "fixture: the revision staged past both fades ({staging_frames} frames, to {clock})");
            assert_plane(&plane(&gpu, &s), &plane(&gpu, &d), "the publishing frame against the edit taken at once");
            break;
        }
        assert!(direct.records.iter().any(|r| r.slot == 10 && r.alive()), "fixture: the direct feed took the edit");
        staging_frames += 1;
        assert!(staging_frames < 40, "the dense revision never published");
        clock += 0.1;
    }
    clock += 0.05;
    let s = frame(&gpu, &mut staged, clock);
    let d = frame(&gpu, &mut direct, clock);
    assert!(!d.rebuilt, "fixture: nothing for the canopy to build after the publish");
    assert!(!s.rebuilt, "the frame after the publish built the canopy again (owed columns resolved twice)");
    assert_plane(&plane(&gpu, &s), &plane(&gpu, &d), "the frame after the publish");
    assert_eq!(staged.records.iter().filter(|r| r.alive()).count(), 7, "fixture: the leaving stands are still drawn");
}

// --- 3: the front holds while the back writes the same chunks ---------------------------------

/// **While a dense revision stages, the front draws what a feed that never took the edit
/// draws, though the back writes records, stand ranges and disc lists in the chunks the front
/// reads.** Settled stands with discs; stand 3 leaves before the edit (fade 2 s), so the front
/// resolves its shade (from its disc lists) and those columns' plant bytes (from its pages)
/// every staging frame. The edit (one stand a batch) puts two arriving stands' discs into
/// stand 3's columns, removes stand 2 (whose disc overlaps them), takes stand 1's disc away
/// and moves stand 5: every slot and column in the first chunk of each table. Each staging
/// frame the front's records, canopy plane and claim bins equal `plain`'s (no edit) at the
/// same clock; once published they equal `direct`'s (the edit at once).
#[test]
fn the_front_holds_while_the_back_writes_records_ranges_and_disc_lists_in_shared_chunks() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 2.0, grow_s: 0.05, jitter: 0.0, colour_fade_s: 30.0 };
    let mut staged = feed(&gpu, &sh.libs[0], timing, 1);
    let mut plain = feed(&gpu, &sh.libs[0], timing, 1 << 20);
    let mut direct = feed(&gpu, &sh.libs[0], timing, 1 << 20);
    let at = [(16, 12), (23, 12), (20, 12), (31, 30), (45, 20), (8, 33)];
    let stands: Vec<GpuInstance> = at.iter().enumerate().map(|(i, &xz)| plant(&sh, 1 + i as u32, sh.bush, (xz.0, 2, xz.1), true)).collect();
    let feeds = [&mut staged, &mut plain, &mut direct];
    for f in feeds {
        f.upsert(&stands);
        frame(&gpu, f, 0.0);
        frame(&gpu, f, 0.1);
        f.leave(&[3], 1.0);
        frame(&gpu, f, 1.0);
    }
    let mut edit = vec![
        arriving(&sh, plant(&sh, 7, sh.bush, (20, 2, 14), true), 1.1),
        arriving(&sh, plant(&sh, 8, sh.tree, (21, 2, 10), true), 1.1),
    ];
    edit.push(GpuInstance { discs: [[0, 0]; LAYERS], ..stands[0] });
    let mut moved = stands[4];
    moved.anchor = pack_anchor(50, 2, 25);
    moved.site = 50 | 25 << 16;
    edit.push(moved);
    for f in [&mut staged, &mut direct] {
        f.upsert(&edit);
        f.remove(&[2]);
    }
    let mut clock = 1.1;
    let mut staging_frames = 0;
    loop {
        let s = frame(&gpu, &mut staged, clock);
        let p = frame(&gpu, &mut plain, clock);
        let d = frame(&gpu, &mut direct, clock);
        if !staged.staging_revision() {
            assert_eq!(records(&staged, 12), records(&direct, 12), "published: the records");
            assert_plane(&plane(&gpu, &s), &plane(&gpu, &d), "published, against the edit taken at once");
            assert!(bins(&gpu, &staged) == bins(&gpu, &direct), "published: the claim bins differ from the edit taken at once");
            break;
        }
        let ctx = format!("staging frame {} (clock {clock:.1})", staging_frames + 1);
        assert_eq!(records(&staged, 12), records(&plain, 12), "{ctx}: the front's records");
        assert_plane(&plane(&gpu, &s), &plane(&gpu, &p), &format!("{ctx}: the front against a feed without the edit"));
        let (sb, pb) = (bins(&gpu, &staged), bins(&gpu, &plain));
        if let Some(d) = first_diff(&sb, &pb) {
            panic!("{ctx}: the front's claim bins differ from a feed without the edit: {d}");
        }
        assert!(s.rebuilt, "fixture: the front resolves the fading shade on {ctx}");
        staging_frames += 1;
        assert!(staging_frames < 40, "the dense revision never published");
        clock += 0.1;
    }
    assert!(staging_frames >= 3, "fixture: the revision staged over several frames ({staging_frames})");
}

// --- 4: plant bytes on a whole and a partial pass ---------------------------------------------

/// A terrain lane (a code a voxel) with a solid slab at y 12 over x 8..=15, every z: inside
/// the crowns of the stands rooted at y 10 there.
fn slab(gpu: &Gpu) -> wgpu::Buffer {
    let (w, h, d) = W;
    let mut codes = vec![0u8; (w * h * d).next_multiple_of(4) as usize];
    for z in 0..d {
        for x in 8..=15 {
            codes[((z * h + 12) * w + x) as usize] = 1;
        }
    }
    let b = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("independent slab lane"),
        size: codes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&b, 0, &codes);
    b
}

/// **The plant bytes after a whole pass and after a partial one equal a fresh feed's.** One
/// brick column holds crowns at three brick heights (stands rooted at y 2, 10 and 17), with
/// more stands in the partial last bricks at the x and z seams. A terrain lane arrives (a
/// whole pass over every resident page: the slab takes the middle crowns out of the crown
/// counts); then the low stand of the column grows into a tree (a partial pass, whose crown
/// counts move the bytes of every height in its column). After each, the canopy plane (crown
/// counts included) and every brick's claimants with their bytes equal a fresh feed's from the
/// same records and lane.
#[test]
fn plant_bytes_after_a_whole_and_a_partial_pass_equal_a_fresh_feeds() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 0.3, grow_s: 0.05, jitter: 0.0, colour_fade_s: 0.3 };
    let lane = slab(&gpu);
    let mut f = feed(&gpu, &sh.libs[0], timing, 1 << 20);
    let mut stands = vec![
        plant(&sh, 0, sh.bush, (10, 2, 10), true),
        plant(&sh, 1, sh.bush, (12, 10, 12), false),
        plant(&sh, 2, sh.tree, (11, 17, 9), true),
        plant(&sh, 3, sh.bush, (13, 10, 9), false),
        plant(&sh, 4, sh.bush, (58, 2, 42), true),
        plant(&sh, 5, sh.tree, (57, 10, 41), false),
        plant(&sh, 6, sh.bush, (30, 2, 30), false),
    ];
    f.upsert(&stands);
    frame(&gpu, &mut f, 0.0);
    let whole_pass = frame_at(&gpu, &mut f, 0.1, true, Some(&lane));
    let (cold, c) = fresh(&gpu, &sh.libs[0], timing, &stands, 0.1, Some(&lane));
    assert_plane(&plane(&gpu, &whole_pass), &plane(&gpu, &c), "after the lane's whole pass");
    if let Some(d) = first_diff(&bins(&gpu, &f), &bins(&gpu, &cold)) {
        panic!("after the lane's whole pass, the claim bins differ from a fresh feed: {d}");
    }
    let rows = plane(&gpu, &whole_pass);
    assert!(rows[(8 * COLS) as usize..].iter().any(|&n| n != 0), "fixture: crown counts are counted");

    stands[0] = plant(&sh, 0, sh.tree, (10, 2, 10), true);
    f.upsert(&[stands[0]]);
    let partial = frame(&gpu, &mut f, 0.2);
    let update = f.last_plant_update().clone();
    assert!(update.dirty_columns.len() < (8 * 6) as usize, "fixture: a partial pass ({} columns)", update.dirty_columns.len());
    let (cold, c) = fresh(&gpu, &sh.libs[0], timing, &stands, 0.2, Some(&lane));
    assert_plane(&plane(&gpu, &partial), &plane(&gpu, &c), "after the partial pass");
    if let Some(d) = first_diff(&bins(&gpu, &f), &bins(&gpu, &cold)) {
        panic!("after the partial pass, the claim bins differ from a fresh feed: {d}");
    }
}

// --- 5: the replaced front is freed -------------------------------------------------------------

/// Whether every holder of `weak` lets go within `limit` (a bounded wait on the freeing
/// thread: it gives no signal, so the count is read until the deadline).
fn released_within(weak: &std::sync::Weak<ShapeLib>, limit: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    while weak.strong_count() > 0 {
        if std::time::Instant::now() > deadline {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

/// **Every front a published revision replaces is freed, and none outlives its feed.** Four
/// dense revisions publish back to back (each front handed to the freeing thread, or freed in
/// place when its queue is full); the feed is dropped straight after the last publish, while
/// that front may still be queued. Every copy of the feed's shape library (each front and the
/// feed hold one) is let go within 10 s. Guards a front kept by the queue or never dropped.
#[test]
fn every_replaced_front_is_freed_even_when_the_feed_is_dropped_first() {
    let Some(gpu) = gpu() else { return };
    let sh = Shapes::new();
    let timing = LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 0.2 };
    let mut f = feed(&gpu, &sh.libs[0], timing, 2);
    f.upsert(&[plant(&sh, 0, sh.bush, (3, 2, 3), false)]);
    frame(&gpu, &mut f, 0.0);
    let weak = std::sync::Arc::downgrade(&f.models);
    let mut clock = 0.0;
    let mut published = 0;
    for round in 0..4u32 {
        let edit: Vec<GpuInstance> = (0..5).map(|i| plant(&sh, 1 + i, if round % 2 == 0 { sh.tree } else { sh.bush }, (10 + 8 * i, 2, 10 + 6 * round), false)).collect();
        f.upsert(&edit);
        let r0 = f.out().revision;
        for _ in 0..10 {
            clock += 0.1;
            frame(&gpu, &mut f, clock);
            if f.out().revision > r0 && !f.staging_revision() {
                break;
            }
        }
        assert!(f.out().revision > r0, "fixture: round {round}'s revision published");
        published += 1;
    }
    assert!(published == 4 && weak.strong_count() >= 1);
    drop(f);
    assert!(
        released_within(&weak, std::time::Duration::from_secs(10)),
        "{} copies of the feed's state were never freed after {published} publishes and the feed's drop",
        weak.strong_count()
    );
}
