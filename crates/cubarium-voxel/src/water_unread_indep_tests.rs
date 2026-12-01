//! **WATER-UNREAD, the independent pass**: sleeping water that nothing wrote is not read
//! again, and the water does not notice.
//!
//! The law under test (the package brief, bit equality for CPU water): with the written
//! marks on, every tick's saved world is the forced-full-check world's
//! ([`World::force_water_written`]), byte for byte, at any thread count, whatever writes the
//! water. The oracle is the reference path itself, run beside the tracked world in lockstep
//! and compared after **every** tick (and, where a test drives the substeps, after every
//! write); the sleep decisions (`water_sleep_stats`) are compared too, since a stale
//! decision is the defect this package can introduce. Neither world's output is pinned.
//!
//! Every scenario also proves it is not vacuous: columns were asleep when the writer came,
//! and the tracked world read fewer fills than the reference (so the marks really skipped
//! something the writer then had to undo).
//!
//! Worlds: a walled lake (rock floor, a soil pan and a hole in it, a dry soil shelf) whose
//! surface stands level, so it sleeps within a few ticks under the pipes and pools.

use super::*;
use crate::{Command, Topology, WaterSleep};

const THREADS: [usize; 3] = [1, 2, 8];

fn config(width: u32, depth: u32, height: u32, topology: Topology) -> Config {
    Config {
        width,
        depth,
        height,
        topology,
        voxel_m: 1.0,
        seed: 3,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        // Drainage and the water table every tick, so their writes reach the sleepers often.
        slow_water_every: 1,
        water_backend: crate::WaterBackend::Cpu,
        water_sleep: WaterSleep { rest_substeps: 2, ..WaterSleep::default() },
        ..Config::default()
    }
}

/// The lake's columns: `x` in `1..=width - 10`, `z` in `1..=depth - 2`.
fn in_lake(c: &Config, x: u32, z: u32) -> bool {
    (1..=c.width - 10).contains(&x) && (1..=c.depth - 2).contains(&z)
}

/// The lake's surface row and the fill of its top cell.
const TOP: u32 = 4;

/// A walled lake whose every column stands at `TOP + top_fill` (`top_fill` up to 2: row
/// `TOP` full and row `TOP + 1` holding the rest):
/// - row 0 bedrock (`World::empty`); under the lake row 1 is bedrock (no infiltration, so
///   the lake can sleep whole), except the **pan**
///   (`x` 1..=4: soil rows 1..=3, pores filled, so its water is one partial cell on soil) and
///   the **hole** (`x` 8..=9: air at row 1, so the stack is a row deeper);
/// - rock walls (rows 1..=`TOP + 1`) on the lake's rim, so a surface up to `TOP + 2` stays in; the dry **shelf** (`x` from
///   `width - 8`: soil rows 1..=3) beyond the east wall.
fn basin(c: Config, top_fill: f64) -> World {
    basin_on(c, top_fill, Material::Bedrock, 0)
}

/// [`basin`] with the main lake floor (row 1) of `floor`: rock infiltrates and drains, so
/// the lake's bottom rows are written every substep.
///
/// `lift` raises everything by that many rows onto a bedrock slab, the void under it dry: a
/// tall world's lake whose stack crosses a mask word (128 rows).
fn basin_on(c: Config, top_fill: f64, floor: Material, lift: u32) -> World {
    assert!(c.width >= 20 && c.depth >= 4 && c.height > TOP + 2 + lift);
    let mut w = World::empty(c.clone());
    let set = |w: &mut World, x: u32, y: u32, z: u32, material: Material| {
        w.apply(Command::SetMaterial { x: i64::from(x), y: y + lift, z, material });
    };
    if lift > 0 {
        for z in 0..c.depth {
            for x in 0..c.width {
                set(&mut w, x, 0, z, Material::Bedrock);
            }
        }
    }
    for z in 0..c.depth {
        for x in 0..c.width {
            if in_lake(&c, x, z) {
                if x <= 4 {
                    for y in 1..TOP { set(&mut w, x, y, z, Material::Soil); }
                } else if !(8..=9).contains(&x) {
                    set(&mut w, x, 1, z, floor);
                }
            } else if x >= c.width - 8 {
                for y in 1..TOP { set(&mut w, x, y, z, Material::Soil); }
            } else {
                for y in 1..=TOP + 1 { set(&mut w, x, y, z, Material::Rock); }
            }
        }
    }
    for z in 0..c.depth {
        for x in 0..c.width {
            if !in_lake(&c, x, z) && x < c.width - 8 {
                continue;
            }
            for y in 1..TOP {
                let i = c.index(i64::from(x), y + lift, z);
                if w.material[i] == Material::Soil {
                    w.add_pore_at(i, 1.0);
                }
            }
            if !in_lake(&c, x, z) {
                continue;
            }
            // Every row below the surface `TOP + top_fill` full, the surface row partial.
            for y in 1..=TOP + 1 {
                let i = c.index(i64::from(x), y + lift, z);
                let fill = (top_fill - (f64::from(y) - f64::from(TOP))).clamp(0.0, 1.0);
                if w.material[i].is_solid() || fill == 0.0 {
                    continue;
                }
                w.apply(Command::AddWater { x: i64::from(x), y: y + lift, z, volume_m3: if y < TOP { 1.0 } else { fill } });
            }
        }
    }
    w
}

fn lake() -> World {
    basin(config(32, 16, 8, Topology::Ring), 0.5)
}

/// Where a driven tick lets a script write.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    /// Before substep `s`'s infiltration.
    Substep(usize),
    /// After substep `s`'s fall, before its exchange.
    AfterFall(usize),
}

/// [`step`] and the tick counter, with a hook between the phases: the same phase calls in
/// the same order (checked against [`World::step_with`] by
/// `the_driven_tick_is_the_real_tick`).
fn step_hooked(w: &mut World, threads: usize, hook: &mut dyn FnMut(At, &mut World)) {
    let due = w.water_due();
    begin(w);
    rain_with(w, threads);
    evaporate_with(w, threads);
    let substeps = w.config.water_substeps.max(1) as usize;
    let sub_dt = DT / substeps as f64;
    for s in 0..substeps {
        hook(At::Substep(s), w);
        infiltrate(w, sub_dt, threads);
        fall(w, threads);
        hook(At::AfterFall(s), w);
        if due {
            exchange(w, threads);
        }
    }
    if due {
        slow_phases(w, threads);
    }
    w.advance_tick();
}

/// A tracked world and its forced-full-check twin, stepped in lockstep.
struct Twin {
    fast: World,
    full: World,
    threads: usize,
    name: String,
    ticks: u32,
    /// Ticks that began with at least one column asleep in the tracked world.
    sleepy_ticks: u32,
    /// Fill reads summed over every tick's four substeps, tracked and reference.
    fast_reads: u64,
    full_reads: u64,
}

impl Twin {
    fn new(base: &World, threads: usize, name: &str) -> Twin {
        let fast = base.clone();
        let mut full = base.clone();
        full.force_water_written(true);
        Twin { fast, full, threads, name: name.to_string(), ticks: 0, sleepy_ticks: 0, fast_reads: 0, full_reads: 0 }
    }

    /// The same write on both worlds.
    fn both(&mut self, f: impl Fn(&mut World)) {
        f(&mut self.fast);
        f(&mut self.full);
    }

    fn asleep(&self) -> usize {
        (0..self.fast.config.water_grid().plane()).filter(|&c| self.fast.water_column_asleep(c)).count()
    }

    fn tick(&mut self) {
        self.tick_with(&mut |_, _| {});
    }

    /// One driven tick on both worlds, `hook` writing into each at the same points.
    fn tick_with(&mut self, hook: &mut dyn FnMut(At, &mut World)) {
        if self.asleep() > 0 {
            self.sleepy_ticks += 1;
        }
        step_hooked(&mut self.fast, self.threads, hook);
        step_hooked(&mut self.full, self.threads, hook);
        self.ticks += 1;
        if self.fast.config.water_substeps == 4 {
            self.fast_reads += self.fast.water_sleep_work().fill_reads.iter().sum::<u64>();
            self.full_reads += self.full.water_sleep_work().fill_reads.iter().sum::<u64>();
        }
        self.check("after the tick");
    }

    fn ticks(&mut self, n: u32) {
        for _ in 0..n {
            self.tick();
        }
    }

    /// Byte-equal saves and the same sleep decisions; on a failure, the first cell apart.
    fn check(&self, when: &str) {
        let (a, b) = (&self.fast, &self.full);
        let what = format!("{} ({} threads, tick {}, {when})", self.name, self.threads, self.ticks);
        let plane = a.config.water_grid().plane();
        if let Some(i) = (0..a.free.len()).find(|&i| a.free[i].to_bits() != b.free[i].to_bits()) {
            panic!(
                "{what}: free water first differs at cell {i} (column {}, row {}): tracked {:e}, full check {:e}",
                i % plane,
                i / plane,
                a.free[i],
                b.free[i]
            );
        }
        assert!(a.save() == b.save(), "{what}: the saves differ though the free water agrees");
        assert_eq!(a.water_sleep_stats(), b.water_sleep_stats(), "{what}: the sleep decisions differ");
    }

    /// The scenario reached sleepers and the marks skipped reads there.
    fn assert_exercised(&self, min_sleepy_ticks: u32) {
        let s = self.fast.water_sleep_stats();
        eprintln!(
            "evidence: {} ({} threads): {}/{} ticks began with sleepers; asleep column-substeps {} of {} wet, sleeps {}, wakes {}, pooled {}; fill reads tracked {} vs full {}",
            self.name, self.threads, self.sleepy_ticks, self.ticks, s.asleep, s.wet, s.sleeps, s.wakes, s.pooled,
            self.fast_reads, self.full_reads
        );
        assert!(
            self.sleepy_ticks >= min_sleepy_ticks && s.sleeps > 0 && s.wakes + s.pooled > 0,
            "{} ({} threads): not exercised: {} ticks of {} began with sleepers, stats {s:?}",
            self.name,
            self.threads,
            self.sleepy_ticks,
            self.ticks
        );
        if self.fast_reads + self.full_reads > 0 {
            assert!(
                self.fast_reads < self.full_reads,
                "{} ({} threads): the marks skipped nothing ({} tracked fill reads, {} full)",
                self.name,
                self.threads,
                self.fast_reads,
                self.full_reads
            );
        }
    }
}

fn add(w: &mut World, x: u32, y: u32, z: u32, v: f64) {
    w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: v });
}

fn remove(w: &mut World, x: u32, y: u32, z: u32, v: f64) {
    w.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: v });
}

fn put(w: &mut World, x: u32, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

// ---------------------------------------------------------------- the driver

#[test]
fn the_driven_tick_is_the_real_tick() {
    // The hooked driver must be the pipeline World::step_with runs, or nothing below means
    // anything: the same world through both, with rain and evaporation moving water.
    let mut a = lake();
    a.config.rain_m_per_s = 0.002;
    a.config.evaporation_m_per_s = 0.001;
    let mut b = a.clone();
    for _ in 0..6 {
        a.step_with(2);
        step_hooked(&mut b, 2, &mut |_, _| {});
        assert!(a.save() == b.save());
    }
}

// ---------------------------------------------------------------- writers, whole ticks

#[test]
fn a_sleeping_pool_resumes_its_next_tick() {
    let mut cfg = config(2, 1, 3, Topology::Ring);
    cfg.water_sleep.rest_substeps = 1;
    cfg.water_substeps = 1;
    let tilt = cfg.water_sleep.still_head_cells * 0.125;
    let mut live = World::empty(cfg);
    // The two open columns have a small head difference. The pipes move
    // water while awake, but their still faces allow both columns to sleep.
    add(&mut live, 0, 1, 0, 0.5);
    add(&mut live, 1, 1, 0, 0.5 + tilt);
    live.step_with(1);
    assert!(live.water_column_asleep(0) && live.water_column_asleep(1));
    let mut resumed = World::load(&live.save()).unwrap();
    assert!(live.save() == resumed.save(), "the checkpoint itself must round-trip");
    live.step_with(1);
    resumed.step_with(1);
    for (i, (&expected, &actual)) in live.view().free.iter().zip(resumed.view().free).enumerate() {
        assert_eq!(expected.to_bits(), actual.to_bits(), "free water at cell {i}");
    }
    assert_eq!(live.pipe_flow.x, resumed.pipe_flow.x, "x discharge");
    assert_eq!(live.pipe_flow.z, resumed.pipe_flow.z, "z discharge");
    assert_eq!(live.pipe_flow.speed, resumed.pipe_flow.speed, "pipe speed");
    assert!(live.save() == resumed.save(), "the next world tick must round-trip");
}

#[test]
fn rain_and_evaporation_cycles_match_a_full_read() {
    // Rain on, off, on at another rate, then evaporation hard enough to dry the pan's one
    // partial cell and the shelf: each phase starts from a sleeping lake.
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "sky cycle");
        t.ticks(6);
        assert!(t.asleep() > 0, "the lake must sleep before the rain");
        t.both(|w| w.config.rain_m_per_s = 0.0004);
        t.ticks(5);
        t.both(|w| w.config.rain_m_per_s = 0.0);
        t.ticks(8);
        t.both(|w| w.config.rain_m_per_s = 0.05);
        t.ticks(2);
        t.both(|w| { w.config.rain_m_per_s = 0.0; w.config.evaporation_m_per_s = 0.002; });
        t.ticks(8);
        t.both(|w| w.config.evaporation_m_per_s = 1.0);
        t.ticks(12);
        // The pan's single partial cell is gone: evaporation took a column to empty.
        let pan = t.fast.config.index(2, TOP, 5);
        assert_eq!(t.fast.free[pan], 0.0, "the hard draw must dry the pan");
        t.both(|w| w.config.evaporation_m_per_s = 0.0);
        t.ticks(6);
        t.assert_exercised(25);
    }
}

#[test]
fn groundwater_springs_drain_and_outlet_match_a_full_read() {
    // The aquifer under the lake: seepage up into the pan's soil and void, the lake drain
    // pulling down and then (head above the surface) pushing up, the spring, the outlet, and
    // a root draw making room for infiltration.
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "groundwater");
        t.ticks(6);
        assert!(t.asleep() > 0);
        t.both(|w| {
            w.config.lake_drain_m2_per_s = 0.001;
            w.lake_drain = vec![(12, 2, 7)];
        });
        let before = t.fast.aquifer_m3;
        t.ticks(6);
        assert!(t.fast.aquifer_m3 > before, "the drain must pull the lake down into the aquifer");
        // A head of about 5 m: above the lake's 4.5, so the drain pushes up and the table
        // seeps into the pan's void.
        t.both(|w| { w.apply(Command::ChargeAquifer { volume_m3: 900.0 }); });
        let (before, lake) = (t.fast.aquifer_m3, t.fast.config.index(12, TOP, 7));
        let surface = t.fast.free[lake];
        t.ticks(6);
        assert!(t.fast.aquifer_m3 < before && t.fast.free[lake] > surface, "the drain must push up");
        t.both(|w| {
            w.lake_drain.clear();
            w.set_spring_cell(Some((15, 2, 4)));
            w.config.reentry_m3_per_s = 0.01;
        });
        t.ticks(6);
        t.both(|w| {
            w.set_spring_cell(None);
            w.config.reentry_m3_per_s = 0.0;
            w.outlet_cell = Some((20, TOP, 8));
            w.outlet_open = true;
        });
        t.ticks(5);
        assert!(t.fast.ledger.outlet_out > 0.0, "the outlet must take water");
        t.both(|w| { w.apply(Command::SetOutlet { open: false }); });
        t.ticks(6);
        t.both(|w| {
            for z in 2..6 {
                w.apply(Command::WithdrawPore { x: 2, y: 3, z, volume_m3: 0.05 });
            }
        });
        t.ticks(6);
        // The plant layer's batched drink (`Flora::withdraw` calls this): roots under the pan.
        t.both(|w| {
            let cells: Vec<(usize, f64)> = (6..10).map(|z| (w.config.index(3, 3, z), 0.05)).collect();
            let mut gave = Vec::new();
            w.withdraw_pores(&cells, &mut gave);
            assert!(gave.iter().sum::<f64>() > 0.0);
        });
        t.ticks(6);
        t.assert_exercised(25);
    }
}

#[test]
fn terrain_edits_at_a_sleeping_pool_match_a_full_read() {
    // A dig under a sleeping pool (its floor opens), a dig beside it (its wall opens), a
    // fill placed in it (displacement), a roof over it, and a solid-to-solid swap under the
    // pan (rock for saturated soil: no flip in the solidity record).
    let edits: [(&str, fn(&mut World)); 5] = [
        ("dig under", |w| put(w, 14, 1, 6, Material::Air)),
        ("dig beside", |w| put(w, 22 + 1, TOP, 9, Material::Air)),
        ("fill placed in", |w| put(w, 17, 3, 11, Material::Rock)),
        ("roof over", |w| put(w, 6, TOP + 2, 3, Material::Rock)),
        ("soil to rock under the pan", |w| put(w, 3, 3, 12, Material::Rock)),
    ];
    // Each edit on its own sleeping lake: a wave from one edit can keep the whole lake
    // awake longer than a test should run.
    for (name, edit) in edits {
        for threads in THREADS {
            let mut t = Twin::new(&lake(), threads, &format!("terrain: {name}"));
            t.ticks(6);
            let asleep = t.asleep();
            assert!(asleep > 0, "{name}: the lake must be asleep");
            t.both(edit);
            t.check("after the edit");
            t.ticks(10);
            eprintln!("evidence: terrain {name} ({threads} threads): {asleep} columns asleep at the edit");
            t.assert_exercised(6);
        }
    }
}

// ---------------------------------------------------------------- the surface row

/// Sleeping columns written across their surface row and back, each case on its own
/// sleeping lake, each write by `AddWater`/`RemoveWater` with exact binary fractions, on a
/// stack over the floor, a stack a row deeper (the hole) and one over soil (the pan): a
/// cached top row and the sum below it may be kept only for a write to that row alone.
#[test]
fn surface_row_crossings_match_a_full_read() {
    let hair = 2f64.powi(-20);
    type Write = Box<dyn Fn(&mut World, u32, u32)>;
    let cases: Vec<(&str, f64, Write)> = vec![
        ("partial top to exactly the row boundary", 1.0 - hair, Box::new(move |w, x, z| add(w, x, TOP, z, hair))),
        ("partial top past the boundary", 1.0 - hair,
            Box::new(move |w, x, z| { add(w, x, TOP, z, hair); add(w, x, TOP + 1, z, hair); })),
        ("full top, the row above from empty", 1.0, Box::new(move |w, x, z| add(w, x, TOP + 1, z, hair))),
        ("full top, down across the boundary", 1.0, Box::new(move |w, x, z| remove(w, x, TOP, z, hair))),
        ("just above, the row above to empty", 1.0 + hair, Box::new(move |w, x, z| remove(w, x, TOP + 1, z, 1.0))),
        ("just above, down past the boundary", 1.0 + hair,
            Box::new(move |w, x, z| { remove(w, x, TOP + 1, z, 1.0); remove(w, x, TOP, z, hair); })),
        ("full by is_full but not 1.0, topped up", 1.0 - 2f64.powi(-42), Box::new(move |w, x, z| add(w, x, TOP, z, 2f64.powi(-43)))),
        ("full by is_full but not 1.0, drawn", 1.0 - 2f64.powi(-42), Box::new(move |w, x, z| remove(w, x, TOP, z, 2f64.powi(-30)))),
        ("a write and its exact reversal", 0.5,
            Box::new(move |w, x, z| { add(w, x, TOP, z, 2f64.powi(-24)); remove(w, x, TOP, z, 2f64.powi(-24)); })),
        ("a lower row only", 0.5, Box::new(move |w, x, z| remove(w, x, TOP - 1, z, 2f64.powi(-30)))),
        // Two rows in one window: the last write is to the cached surface row, but the sum
        // below it moved too. The first keeps the lower row full by `is_full` (the column
        // stays packed and asleep, so the pool's cached stack is what decides); the others
        // loosen it (the fall wakes it).
        ("a full lower row nudged, then the surface row", 0.5,
            Box::new(move |w, x, z| { remove(w, x, TOP - 1, z, 2f64.powi(-42)); add(w, x, TOP, z, 2f64.powi(-24)); })),
        ("a lower row, then the surface row", 0.5,
            Box::new(move |w, x, z| { remove(w, x, TOP - 1, z, 2f64.powi(-30)); add(w, x, TOP, z, 2f64.powi(-24)); })),
        ("the surface row, then a lower row", 0.5,
            Box::new(move |w, x, z| { add(w, x, TOP, z, 2f64.powi(-24)); remove(w, x, TOP - 1, z, 2f64.powi(-30)); })),
        ("a sub-eps write", 0.5, Box::new(move |w, x, z| add(w, x, TOP, z, 2f64.powi(-24)))),
        ("the column to empty", 0.5, Box::new(move |w, x, z| { for y in 1..=TOP + 1 { remove(w, x, y, z, 1.0); } })),
    ];
    for (name, top, write) in &cases {
        for threads in THREADS {
            let base = basin(config(32, 16, 8, Topology::Ring), *top);
            let mut t = Twin::new(&base, threads, &format!("surface row: {name}"));
            t.ticks(6);
            // A stack over the floor, the hole's deeper one, the pan's over soil.
            let targets = [(12, 7), (8, 4), (2, 10)];
            for (x, z) in targets {
                assert!(t.fast.water_column_asleep((z * 32 + x) as usize), "{name}: ({x}, {z}) must be asleep");
            }
            t.both(|w| { for (x, z) in targets { write(w, x, z); } });
            t.check("after the write");
            t.ticks(8);
            t.assert_exercised(6);
        }
    }
}

#[test]
fn a_pool_losing_and_gaining_one_member_matches_a_full_read() {
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "pool membership");
        t.ticks(6);
        // The corner member emptied (its column leaves the pool), then filled back to level.
        t.both(|w| { for y in 2..=TOP { remove(w, 22, y, 14, 1.0); } });
        t.ticks(8);
        t.both(|w| { for y in 2..=TOP { add(w, 22, y, 14, if y == TOP { 0.5 } else { 1.0 }); } });
        t.ticks(8);
        // A shelf column wetted beside the wall (a new, separate sleeper), then a wall cell
        // between it and the lake removed so the two join.
        t.both(|w| add(w, 24, TOP, 9, 0.25));
        t.ticks(8);
        t.both(|w| put(w, 23, TOP, 9, Material::Air));
        t.ticks(8);
        t.assert_exercised(25);
    }
}

// ---------------------------------------------------------------- writes inside the tick

/// A write at one point of one substep only, for every point of every substep, at 1, 2 and
/// 4 substeps a tick: a sleeper written in substep 2, 3 or 4 must wake (or share) in that
/// substep exactly as the full check would have it.
#[test]
fn a_writer_in_one_substep_only_matches_a_full_read() {
    for substeps in [1u32, 2, 4] {
        let mut base = lake();
        base.config.water_substeps = substeps;
        for threads in [1, 8] {
            let mut t = Twin::new(&base, threads, &format!("one substep of {substeps}"));
            t.ticks(6);
            let points: Vec<At> =
                (0..substeps as usize).flat_map(|s| [At::Substep(s), At::AfterFall(s)]).collect();
            for (k, &point) in points.iter().enumerate() {
                t.name = format!("one substep of {substeps}: {point:?}");
                let x = 5 + (k as u32 % 15);
                t.tick_with(&mut |at, w| {
                    if at == point {
                        // Under eps, between eps and the pool's wake, and a GPU receipt
                        // scattered on the CPU, on three sleeping columns.
                        add(w, x, TOP, 3, 2f64.powi(-24));
                        remove(w, x, TOP, 7, 2f64.powi(-12));
                        // Past the pool's wake: this member must wake in this substep.
                        remove(w, x, TOP, 13, 0.25);
                        let i = w.config.index(i64::from(x), TOP, 11);
                        gpu::Fills::Cells(vec![[i as u32, gpu::ONE / 2 + 4096]]).scatter(w, threads);
                    }
                });
                t.ticks(3);
            }
            t.assert_exercised(10);
        }
    }
}

#[test]
fn gpu_receipts_and_upload_snaps_match_a_full_read() {
    // Both receipt shapes: the cell list and the whole field (banded on the pool when it is
    // large enough), and the upload's quantisation of every fill.
    for threads in THREADS {
        let base = basin(config(32, 16, 8, Topology::Ring), 1.0 / 3.0);
        let mut t = Twin::new(&base, threads, "gpu receipts");
        t.ticks(6);
        t.both(|w| {
            let mut all: Vec<u32> = w.free.iter().map(|&f| gpu::units(f)).collect();
            let i = w.config.index(10, TOP, 10);
            all[i] += 1024;
            // A second member moved past the pool's wake.
            all[w.config.index(15, TOP, 4)] -= gpu::ONE / 4;
            gpu::Fills::All(all).scatter(w, threads);
        });
        t.check("after the receipt");
        t.ticks(6);
        t.both(|w| { gpu::fills(w); });
        t.check("after the snap");
        t.ticks(6);
        t.assert_exercised(10);
    }
}

// ---------------------------------------------------------------- invalidation

#[test]
fn save_and_load_mid_tick_match_a_full_read() {
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "load");
        t.both(|w| w.config.rain_m_per_s = 0.0002);
        t.ticks(6);
        for point in [At::Substep(0), At::AfterFall(1), At::Substep(3)] {
            t.name = format!("load at {point:?}");
            t.tick_with(&mut |at, w| {
                if at == point {
                    let force = w.water_sleep.force_written;
                    *w = World::load(&w.save()).unwrap();
                    w.force_water_written(force);
                }
            });
            t.ticks(5);
        }
        // A load restarts statistics while retaining sleepers. Make a new
        // sleep transition in the final statistics window as well.
        t.both(|w| w.set_water_sleep(w.config.water_sleep));
        t.ticks(5);
        t.assert_exercised(10);
    }
}

#[test]
fn a_clone_stepped_beside_its_original_matches_a_full_read() {
    // A clone taken mid-tick (after a fall, before its exchange) and between ticks, each
    // then stepped beside its original: the clone, the original and the full check agree.
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "clone");
        t.both(|w| w.config.rain_m_per_s = 0.0002);
        t.ticks(6);
        let mut clones: Vec<World> = Vec::new();
        t.tick_with(&mut |at, w| {
            if at == At::AfterFall(2) && !w.water_sleep.force_written {
                *w = w.clone();
            }
        });
        clones.push(t.fast.clone());
        for _ in 0..6 {
            t.tick();
            for c in &mut clones {
                c.step_with(threads);
                assert!(c.save() == t.full.save(), "clone, {threads} threads, tick {}", t.ticks);
            }
        }
        t.assert_exercised(6);
    }
}

#[test]
fn sleep_resets_and_renderer_seals_match_a_full_read() {
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "reset and seals");
        t.both(|w| w.config.rain_m_per_s = 0.0002);
        t.ticks(6);
        // The renderer seals its journal at any point of the tick, on the tracked world only.
        for _ in 0..6 {
            let mut seal = |_: At, w: &mut World| {
                if !w.water_sleep.force_written {
                    let k = gpu::key(w);
                    let _ = w.free.journal().changes_since(k);
                }
            };
            t.tick_with(&mut seal);
        }
        // A reset with a pending sub-eps write.
        t.both(|w| {
            add(w, 12, TOP, 6, 2f64.powi(-24));
            w.set_water_sleep(w.config.water_sleep);
        });
        t.ticks(6);
        t.assert_exercised(10);
    }
}

#[test]
fn the_overlapped_ticks_lend_and_restore_match_a_full_read() {
    // WATER-COPY's lend into a read copy and the restore at the water leg's start, on the
    // tracked world only, with a dig between ticks so the restore carries an edited cell.
    for threads in THREADS {
        let mut t = Twin::new(&lake(), threads, "lend");
        t.both(|w| w.config.rain_m_per_s = 0.0002);
        t.ticks(6);
        let mut copy = t.fast.clone();
        let mut lend = crate::WaterLend::default();
        for k in 0..10 {
            if k == 4 {
                t.both(|w| put(w, 13, 1, 9, Material::Air));
            }
            copy.take_readable_from(&mut t.fast, &mut lend);
            t.fast.restore_water_from(&copy, &mut lend, threads);
            t.tick();
        }
        t.assert_exercised(8);
    }
}

// ---------------------------------------------------------------- shapes

#[test]
fn tori_and_band_boundaries_match_a_full_read() {
    // A torus; a ring exactly one sky band wide (2048 columns); one of 2560 columns, which
    // is not a multiple of the band. Writes at the columns either side of the boundary.
    // And a tall world whose lake surface sits at row 127, the last of the first mask word.
    let shapes = [
        ("torus", config(32, 16, 8, Topology::Torus), 0),
        ("one band", config(64, 32, 7, Topology::Ring), 0),
        ("a band and a part", config(80, 32, 7, Topology::Ring), 0),
        ("tall, two mask words", config(32, 16, 132, Topology::Ring), 123),
    ];
    for (shape, c, lift) in shapes {
        let top = TOP + lift;
        for threads in THREADS {
            let mut t = Twin::new(&basin_on(c.clone(), 0.5, Material::Bedrock, lift), threads, shape);
            t.ticks(5);
            // Column 2047 is (63, 31) at width 64 or (47, 25) at width 80; 2048 is the next.
            let edge = |w: &World, col: usize| ((col % w.config.width as usize) as u32, (col / w.config.width as usize) as u32);
            t.both(|w| {
                w.config.rain_m_per_s = 0.0004;
                for c in [2047usize, 2048] {
                    if c < w.config.water_grid().plane() {
                        let (x, z) = edge(w, c);
                        add(w, x, top, z, 2f64.powi(-16));
                    }
                }
                add(w, 12, top, 1, 2f64.powi(-16));
                // Across the mask word: the surface row filled and the row above wetted.
                add(w, 13, top, 5, 0.5);
                add(w, 13, top + 1, 5, 2f64.powi(-20));
            });
            t.ticks(4);
            t.both(|w| { w.config.rain_m_per_s = 0.0; w.config.evaporation_m_per_s = 0.0005; });
            t.ticks(5);
            t.assert_exercised(6);
        }
    }
}

// ---------------------------------------------------------------- mixed writers

/// SplitMix64: the schedule's only randomness, seeded per case.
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
}

/// Every writer mixed at random between ticks and inside them, each schedule replayable
/// from its seed (printed in the failure). Bounded: six seeds of 36 ticks.
#[test]
fn random_writer_schedules_match_a_full_read() {
    for seed in 0..6u64 {
        let threads = THREADS[seed as usize % 3];
        let floor = if seed % 2 == 0 { Material::Bedrock } else { Material::Rock };
        let base = basin_on(config(32, 16, 8, Topology::Ring), 0.5, floor, 0);
        let mut t = Twin::new(&base, threads, &format!("seed {seed}"));
        t.ticks(5);
        let mut rng = Rng(seed);
        for tick in 0..36 {
            let kind = rng.below(12);
            let (x, z) = (1 + rng.below(30) as u32, 1 + rng.below(14) as u32);
            let y = 1 + rng.below(6) as u32;
            let v = [2f64.powi(-24), 2f64.powi(-12), 0.25, 1.0][rng.below(4) as usize];
            let at = At::Substep(rng.below(4) as usize);
            t.name = format!("seed {seed}, scheduled tick {tick}, writer {kind} at ({x}, {y}, {z}) of {v}");
            match kind {
                0 => t.both(|w| add(w, x, y, z, v)),
                1 => t.both(|w| remove(w, x, y, z, v)),
                2 => t.both(|w| w.config.rain_m_per_s = if w.config.rain_m_per_s > 0.0 { 0.0 } else { v * 1e-3 }),
                3 => t.both(|w| w.config.evaporation_m_per_s = if w.config.evaporation_m_per_s > 0.0 { 0.0 } else { v * 1e-2 }),
                4 => t.both(|w| put(w, x, y, z, Material::Air)),
                5 => t.both(|w| put(w, x, y, z, Material::Rock)),
                6 => t.both(|w| { w.apply(Command::RainPulse { volume_m3: v }); }),
                7 => t.both(|w| { w.apply(Command::ChargeAquifer { volume_m3: 500.0 * v }); }),
                8 => t.both(|w| {
                    w.outlet_cell = Some((x, y, z));
                    w.outlet_open = !w.outlet_open;
                }),
                9 => t.both(|w| { w.apply(Command::WithdrawPore { x: i64::from(x), y, z, volume_m3: v * 0.1 }); }),
                10 => t.both(|w| {
                    w.config.lake_drain_m2_per_s = 0.001;
                    w.lake_drain = vec![(x, y, z)];
                }),
                _ => {}
            }
            t.check("after the scheduled write");
            if kind == 11 {
                t.tick_with(&mut |now, w| {
                    if now == at {
                        add(w, x, y, z, v);
                    }
                });
            } else {
                t.tick();
            }
        }
        t.assert_exercised(5);
    }
}

