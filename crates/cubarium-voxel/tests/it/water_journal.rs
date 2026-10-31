//! RB-JOURNAL: the water change journals (`cubarium_voxel::water_journal`) are exact.
//!
//! The invariant under test, brute force: after any tick or command, **every cell whose free
//! water (or pore water) changed bit for bit lies in a brick the journal answers, and so does
//! every face neighbour of it** (across the `x` seam, across the `z` seam on a torus, never
//! past a ring's `z` wall). Small random worlds — a ring and a torus, sleeping water on and
//! off, dry and raining, on the pool and on one thread — with soil runs, caves under
//! overhangs, poured water, digs (terrain edits), plant withdrawals and showers. Two readers
//! with their own keys (one after every phase, one every second tick) check that a reader's key is
//! independent of another's seals. Over-marking is printed (`--no-capture`), never pinned.

use cubarium_voxel::water_journal::{BRICK, TileChanges};
use cubarium_voxel::{Command, Config, Material, Topology, WaterLend, WaterSleep, World};

/// xorshift64*: the test's own randomness, from a fixed seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Not multiples of the brick, so partial bricks and seams are both exercised; 30 × 26 = 780
/// columns puts the water phases on the pool (512 or more) when `threads > 1`. Tall enough that
/// the cave tunnel (brick row 0), the lake (row 1) and the hills' surface (row 2) lie in
/// different bricks, so one phase's marks cannot hide another's miss.
const W: u32 = 30;
const H: u32 = 34;
const D: u32 = 26;
/// The cave tunnel: rows `3..=4` of every column with `z` in `11..=12`, along the whole `x`
/// circle (so it crosses the `x` seam), under the hills.
const TUNNEL: std::ops::RangeInclusive<u32> = 11..=12;

fn config(topology: Topology, sleep: bool, rainy: bool, seed: u64) -> Config {
    Config {
        width: W,
        height: H,
        depth: D,
        topology,
        seed,
        water_substeps: 4,
        evaporation_m_per_s: 2e-6,
        closed_water_budget: rainy,
        // A heavy shower (the event's rate) on the rainy fixture; none on the dry one.
        rain_m_per_s: if rainy { 2e-5 } else { 0.0 },
        initial_aquifer_head_m: 0.5,
        water_sleep: WaterSleep { enabled: sleep, ..WaterSleep::default() },
        ..Config::default()
    }
}

/// Bedrock at row 0; rock up to a rolling ground, soil on top; some columns have a cave (two
/// void rows under the rock), a tunnel runs round the `x` circle; a basin in one corner holds a
/// lake. The rainy world settles dry first, so its lake can sleep before the shower reaches it.
fn world(topology: Topology, sleep: bool, rainy: bool, seed: u64) -> World {
    let c = config(topology, sleep, rainy, seed);
    let mut rng = Rng(seed | 1);
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..D {
        for x in 0..W {
            let basin = x < 10 && z < 9;
            let roofed = TUNNEL.contains(&z) && x < 15;
            let ground = if basin {
                9
            } else if roofed {
                // A thin soil roof over the tunnel (rows 5..=7): its water drips in.
                7
            } else {
                17 + rng.below(4) as u32
            };
            let soil = 1 + rng.below(3) as u32;
            let cave = !basin && (TUNNEL.contains(&z) || rng.below(5) == 0);
            for y in 0..=ground {
                let m = if y == 0 {
                    Material::Bedrock
                } else if cave && (y == 3 || y == 4) {
                    Material::Air
                } else if y + soil > ground || roofed {
                    Material::Soil
                } else {
                    Material::Rock
                };
                mat[c.index(i64::from(x), y, z)] = m;
            }
        }
    }
    let mut w = World::from_terrain(c, mat).expect("a valid fixture");
    // The lake, and water at one end of the tunnel to run along it.
    for z in 0..9 {
        for x in 0..10 {
            w.apply(Command::AddWater { x, y: 10, z, volume_m3: 2.5 * w.config().voxel_volume() });
        }
    }
    for x in 0..4 {
        for z in TUNNEL {
            w.apply(Command::AddWater { x, y: 3, z, volume_m3: w.config().voxel_volume() });
        }
    }
    // Water standing on the tunnel's soil roof soaks in, drains through it and drips in.
    for x in 4..15 {
        for z in TUNNEL {
            for y in 8..11 {
                w.apply(Command::AddWater { x, y, z, volume_m3: w.config().voxel_volume() });
            }
        }
    }
    for _ in 0..60 {
        let (x, z) = (rng.below(u64::from(W)) as i64, rng.below(u64::from(D)) as u32);
        let y = (0..H).find(|&y| !w.view().material_at(x, y, z).is_solid() && w.view().material_at(x, y.saturating_sub(1), z).is_solid());
        if let Some(y) = y {
            w.apply(Command::AddWater { x, y, z, volume_m3: rng.unit() * 3.0 * w.config().voxel_volume() });
        }
    }
    if rainy {
        for _ in 0..40 {
            w.step_with(1);
        }
        w.apply(Command::AddAtmosphere { volume_m3: 50.0 });
        assert!(w.open_with_rain(), "the rainy fixture rains");
    }
    w
}

/// Both channels, bit for bit.
fn read(w: &World) -> (Vec<u64>, Vec<u64>) {
    let v = w.view();
    let free = v.free.iter().map(|f| f.to_bits()).collect();
    let pore = (0..v.free.len()).map(|i| v.pore(i).to_bits()).collect();
    (free, pore)
}

/// Every changed cell and its face neighbours lie in a marked brick; returns how many bricks
/// hold a changed cell.
fn check(c: &Config, before: &[u64], after: &[u64], ch: &TileChanges, what: &str) -> usize {
    let wrap = c.wrap();
    let mut own = std::collections::HashSet::new();
    for i in 0..before.len() {
        if before[i] == after[i] {
            continue;
        }
        let (x, y, z) = c.coords(i);
        own.insert((x / BRICK, y / BRICK, z / BRICK));
        assert!(ch.contains_cell(x, y, z), "{what}: cell ({x}, {y}, {z}) changed in an unmarked brick");
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            if let Some((nx, nz)) = wrap.step(x, z, dx, dz) {
                assert!(ch.contains_cell(nx, y, nz), "{what}: neighbour ({nx}, {y}, {nz}) of changed ({x}, {y}, {z}) unmarked");
            }
        }
        for ny in [y.wrapping_sub(1), y + 1] {
            if ny < c.height {
                assert!(ch.contains_cell(x, ny, z), "{what}: neighbour ({x}, {ny}, {z}) of changed ({x}, {y}, {z}) unmarked");
            }
        }
    }
    own.len()
}

/// One reader: its key and the values it last read in full.
struct Reader {
    free: ((u64, u64), Vec<u64>),
    pore: ((u64, u64), Vec<u64>),
}

impl Reader {
    fn new(w: &World) -> Reader {
        let (f, p) = read(w);
        Reader { free: (w.free_water_key(), f), pore: (w.soil_water_key(), p) }
    }

    /// Ask both journals, check, and move on; `(marked, truly changed)` bricks per channel.
    fn catch_up(&mut self, w: &World, what: &str) -> [(usize, usize); 2] {
        let c = w.config().clone();
        let (f, p) = read(w);
        let cf = w.free_water_changes_since(self.free.0).unwrap_or_else(|| panic!("{what}: free journal lost the reader's key"));
        let cp = w.soil_water_changes_since(self.pore.0).unwrap_or_else(|| panic!("{what}: soil journal lost the reader's key"));
        let tf = check(&c, &self.free.1, &f, &cf, &format!("{what} free"));
        let tp = check(&c, &self.pore.1, &p, &cp, &format!("{what} pore"));
        let out = [(cf.len(), tf), (cp.len(), tp)];
        self.free = (cf.key(), f);
        self.pore = (cp.key(), p);
        out
    }
}

#[derive(Default)]
struct Tally {
    marked: [usize; 2],
    changed: [usize; 2],
}

/// One tick, phase by phase in `water::step`'s order, reader A checking after every phase: a
/// phase that changed water without marking it is caught even when a later phase of the same
/// tick happens to mark the same brick.
fn phased_tick(w: &mut World, threads: usize, a: &mut Reader, what: &str, tally: &mut Tally) {
    use cubarium_voxel::water;
    let mut look = |w: &World, phase: &str, tally: &mut Tally| {
        let r = a.catch_up(w, &format!("{what} {phase}"));
        for k in 0..2 {
            tally.marked[k] += r[k].0;
            tally.changed[k] += r[k].1;
        }
    };
    let due = w.water_due();
    water::begin(w);
    water::rain(w);
    look(w, "rain", tally);
    water::evaporate(w);
    look(w, "evaporate", tally);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / f64::from(substeps);
    for s in 0..substeps {
        water::infiltrate(w, sub_dt, threads);
        look(w, &format!("infiltrate {s}"), tally);
        water::fall(w, threads);
        look(w, &format!("fall {s}"), tally);
        if due {
            water::exchange(w, threads);
            look(w, &format!("exchange {s}"), tally);
        }
    }
    if due {
        water::drain(w, threads);
        look(w, "drain", tally);
        water::water_table(w, threads);
        look(w, "water table", tally);
        water::spring(w);
        look(w, "spring", tally);
        water::outlet(w);
        look(w, "outlet", tally);
    }
    w.advance_tick();
}

/// `ticks` ticks of `w` with commands between them; reader A after every phase and command,
/// reader B (whole ticks) every second tick: some 30 of A's seals behind, inside the ring.
fn run(mut w: World, ticks: u32, threads: usize, seed: u64, what: &str, tally: &mut Tally) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9) | 1);
    // The first step fits the journals (a built world starts recording at its first phase).
    w.step_with(threads);
    let mut a = Reader::new(&w);
    let mut b = Reader::new(&w);
    for t in 0..ticks {
        phased_tick(&mut w, threads, &mut a, &format!("{what} tick {t}"), tally);
        if t % 2 == 1 {
            b.catch_up(&w, &format!("{what} reader B tick {t}"));
        }
        let (x, z) = (rng.below(u64::from(W)) as i64, rng.below(u64::from(D)) as u32);
        let top = (0..H).rev().find(|&y| w.view().material_at(x, y, z).is_solid()).unwrap_or(0);
        // The aquifer charged and drawn: the water table's saturated rows rise and fall.
        if t == 6 {
            w.apply(Command::ChargeAquifer { volume_m3: 2_000.0 * w.config().voxel_volume() });
        } else if t == 20 {
            w.apply(Command::ChargeAquifer { volume_m3: -1_500.0 * w.config().voxel_volume() });
        }
        match t % 4 {
            0 if top > 1 => {
                // A dig: a terrain edit, which re-lays the column's soil runs.
                w.apply(Command::SetMaterial { x, y: top, z, material: Material::Air });
            }
            1 => {
                w.apply(Command::WithdrawPore { x, y: top, z, volume_m3: 1e-4 });
            }
            2 if top + 1 < H => {
                w.apply(Command::AddWater { x, y: top + 1, z, volume_m3: 0.5 * w.config().voxel_volume() });
            }
            _ => {}
        }
        a.catch_up(&w, &format!("{what} command {t}"));
    }
}

fn ratio(t: &Tally, k: usize) -> f64 {
    t.marked[k] as f64 / t.changed[k].max(1) as f64
}

#[test]
fn every_changed_cell_and_its_neighbours_are_journalled() {
    let mut dry = Tally::default();
    let mut rainy = Tally::default();
    for (n, (topology, sleep, threads)) in [
        (Topology::Ring, true, 4),
        (Topology::Torus, true, 4),
        (Topology::Torus, false, 4),
        (Topology::Ring, false, 1),
    ]
    .into_iter()
    .enumerate()
    {
        for wet in [false, true] {
            let seed = 11 + n as u64;
            let what = format!("{topology:?} sleep={sleep} threads={threads} rain={wet}");
            let w = world(topology, sleep, wet, seed);
            run(w, 36, threads, seed, &what, if wet { &mut rainy } else { &mut dry });
        }
    }
    assert!(dry.changed[0] > 0 && rainy.changed[0] > 0, "the fixtures move free water");
    assert!(rainy.changed[1] > 0, "the rain wets the soil");
    eprintln!(
        "over-marking, marked ÷ truly changed bricks per reading: dry free {:.2} ({} / {}), dry pore {:.2} ({} / {}); \
         rainy free {:.2} ({} / {}), rainy pore {:.2} ({} / {})",
        ratio(&dry, 0), dry.marked[0], dry.changed[0], ratio(&dry, 1), dry.marked[1], dry.changed[1],
        ratio(&rainy, 0), rainy.marked[0], rainy.changed[0], ratio(&rainy, 1), rainy.marked[1], rainy.changed[1],
    );
}

#[test]
fn a_key_the_journal_cannot_vouch_for_answers_none() {
    let mut w = world(Topology::Torus, true, false, 5);
    w.step_with(1);
    let key = w.free_water_key();
    let soil = w.soil_water_key();
    assert!(w.free_water_changes_since(key).is_some_and(|c| c.is_empty()), "nothing since now");
    assert!(w.free_water_changes_since((key.0 ^ 1, key.1)).is_none(), "another identity");
    assert!(w.free_water_changes_since((key.0, key.1 + 1)).is_none(), "a version ahead");
    // A decoded world is another journal.
    let loaded = World::load(&w.save()).expect("round trip");
    assert!(loaded.free_water_changes_since(key).is_none());
    assert!(loaded.soil_water_changes_since(soil).is_none());
    // A clone too.
    let clone = w.clone();
    assert!(clone.free_water_changes_since(key).is_none());
    // A reader further behind than the ring holds.
    let old = w.free_water_key();
    let mut sealed = 0;
    for _ in 0..200 {
        w.apply(Command::AddWater { x: 20, y: H - 1, z: 20, volume_m3: 1e-6 });
        w.step_with(1);
        let k = w.free_water_key();
        sealed += 1;
        if k.1 > old.1 + cubarium_voxel::water_journal::JOURNAL_VERSIONS as u64 {
            break;
        }
    }
    assert!(sealed < 200, "the water keeps changing");
    assert!(w.free_water_changes_since(old).is_none(), "the ring dropped the reader's versions");
}

#[test]
fn a_shower_on_a_flat_world_is_dense() {
    // Rain on every column touches every surface brick column: with few bricks per column
    // the answer says dense, and a reader sends the whole field.
    let c = Config { height: 9, ..config(Topology::Torus, false, true, 3) };
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
        }
    }
    let mut w = World::from_terrain(c, mat).expect("flat");
    w.apply(Command::AddAtmosphere { volume_m3: 50.0 });
    assert!(w.open_with_rain());
    w.step_with(1);
    let key = w.free_water_key();
    w.step_with(1);
    let ch = w.free_water_changes_since(key).expect("one tick behind");
    assert!(ch.is_dense(), "{} of {:?} bricks", ch.len(), ch.bricks);
}

#[test]
fn a_read_copy_lent_other_water_forgets_its_keys_and_the_live_world_keeps_its_own() {
    // The receiver has its own history: stepped, fitted, keyed by a reader.
    let mut copy = world(Topology::Torus, true, true, 7);
    copy.step_with(1);
    let (free, soil) = (copy.free_water_key(), copy.soil_water_key());
    assert!(copy.free_water_changes_since(free).is_some(), "the receiver's key answers before the lend");
    // Another world's water is lent into it.
    let mut live = world(Topology::Torus, true, false, 5);
    live.step_with(1);
    let live_key = live.free_water_key();
    let mut lend = WaterLend::default();
    copy.take_readable_from(&mut live, &mut lend);
    assert!(copy.free_water_changes_since(free).is_none(), "the copy's free water was replaced unmarked");
    assert!(copy.soil_water_changes_since(soil).is_none(), "the copy's pore water was replaced unmarked");
    live.restore_water_from(&copy, &mut lend, 1);
    // The live world's own history survives the lend and restore: its water came back unchanged.
    let back = live.free_water_changes_since(live_key).expect("the live key still answers");
    assert!(back.is_empty(), "lending and restoring changed none of the live world's water");
}
