//! **WATER-ACTIVE, the independent pass**: the CPU water's pipes and rule visiting only the
//! active column set give the plane traversal's water, bit for bit.
//!
//! The law under test (the package brief): with the active set on, every tick's saved world
//! equals the plane traversal's ([`World::force_water_plane`]), byte for byte, at any thread
//! count, whatever happens to the water. The oracle is the plane traversal itself, stepped
//! beside the active world in lockstep: after **every substep's exchange** the free water,
//! the saved face discharges and every column's sleep flag are compared bit for bit (the
//! first differing cell is named), and after every tick the saves and the sleep books.
//! Neither world's output is pinned.
//!
//! Each scenario also proves it is not vacuous: the active world visited far fewer columns
//! in its pipes and rule than the plane (so columns really were left out), the set shrank
//! and then grew again (columns left and re-entered), and the event under test really
//! happened (water reached the target that was dry and far from any water before it).
//!
//! Worlds (all hand-built, 1 m cells, bedrock row 0 from `World::empty`):
//! - the **valley** (67 or 64 columns wide, 8 deep, 6 high): a walled lake (rim rock rows
//!   1..=3 at `x` 10 and 31 and at the first and last row), its water at 2.5 m, with a roof
//!   pocket (confined water) and a rock shelf; east and west of it (and across the `x`
//!   seam) a dry bedrock plain with a soil patch and three dry two-column cups that straddle
//!   the `x` seam, the `z` seam and a 64-column boundary (a worker range and a bitmap word);
//! - the **flooded box** (40 x 13 x 8): a rock box full of water to the world's ceiling,
//!   with one roofed (confined) column and one column whose top cell is 2^-20 short of full.

use super::*;
use crate::{Command, Topology, WaterLend, WaterSleep};
use cubarium_rules::water::sleep::ColumnVisits;

const THREADS: [usize; 3] = [1, 2, 8];

fn cfg(width: u32, depth: u32, height: u32, topology: Topology, substeps: u32) -> Config {
    Config {
        width,
        depth,
        height,
        topology,
        voxel_m: 1.0,
        seed: 7,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        slow_water_every: 1,
        water_backend: crate::WaterBackend::Cpu,
        water_substeps: substeps,
        water_sleep: WaterSleep { enabled: true, rest_substeps: 2, ..WaterSleep::default() },
        pipes: crate::Pipes { enabled: true, ..Default::default() },
        ..Config::default()
    }
}

fn put(w: &mut World, x: u32, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

fn add(w: &mut World, x: u32, y: u32, z: u32, v: f64) -> f64 {
    w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: v })
}

fn remove(w: &mut World, x: u32, y: u32, z: u32, v: f64) {
    w.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: v });
}

fn cell(w: &World, x: u32, y: u32, z: u32) -> usize {
    w.config.index(i64::from(x), y, z)
}

/// The free water standing in column `(x, z)`, cells.
fn column_water(w: &World, x: u32, z: u32) -> f64 {
    (0..w.config.height).map(|y| w.free[cell(w, x, y, z)]).sum()
}

/// Whether every column within `r` steps of `(x, z)` (x wraps, z wraps on a torus) holds no
/// water and owns no moving face: nothing there could have put it in the active set.
fn dry_within(w: &World, x: u32, z: u32, r: i64) -> bool {
    let (wd, dp) = (i64::from(w.config.width), i64::from(w.config.depth));
    let torus = w.config.topology == Topology::Torus;
    for dz in -r..=r {
        for dx in -r..=r {
            if dx.abs() + dz.abs() > r {
                continue;
            }
            let zz = i64::from(z) + dz;
            let zz = if torus { zz.rem_euclid(dp) } else if (0..dp).contains(&zz) { zz } else { continue };
            let xx = (i64::from(x) + dx).rem_euclid(wd);
            if column_water(w, xx as u32, zz as u32) != 0.0 {
                return false;
            }
            let c = (zz * wd + xx) as usize;
            let q = |v: &Vec<f64>| v.get(c).is_some_and(|&q| q != 0.0);
            if q(&w.pipe_flow.x) || q(&w.pipe_flow.z) {
                return false;
            }
        }
    }
    true
}

fn asleep(w: &World) -> usize {
    (0..w.config.water_grid().plane()).filter(|&c| w.water_column_asleep(c)).count()
}

// ---------------------------------------------------------------- the valley

const RIM_W: u32 = 10;
const RIM_E: u32 = 31;
/// The far plain column the remote routes aim at.
const T: (u32, u32) = (55, 5);
/// The soil patch (seepage) and the roof drip's column.
const PATCH_X: std::ops::RangeInclusive<u32> = 44..=48;
const PATCH_Z: std::ops::RangeInclusive<u32> = 2..=5;
const DRIP: (u32, u32) = (58, 2);

fn in_pocket(x: u32, z: u32) -> bool {
    (15..=16).contains(&x) && (3..=4).contains(&z)
}

fn in_shelf(x: u32) -> bool {
    (26..=30).contains(&x)
}

/// The two-column cups on the plain: across the `x` seam, across the `z` seam (two edge
/// cups on a ring), and across a 64-column boundary (cols 63 | 64 on the 67-wide world; on
/// the 64-wide world every `z` face crosses a word, so the cup runs along `z`).
fn cups(width: u32, depth: u32) -> [[(u32, u32); 2]; 3] {
    let word = if width == 64 { [(52, 2), (52, 3)] } else { [(63, 0), (64, 0)] };
    [[(width - 1, 4), (0, 4)], [(40, depth - 1), (40, 0)], word]
}

/// The valley, its lake filled and the plain dry.
fn valley(width: u32, topology: Topology, substeps: u32) -> World {
    let depth = 8;
    let c = cfg(width, depth, 6, topology, substeps);
    let mut w = World::empty(c);
    for z in 0..depth {
        for x in RIM_W..=RIM_E {
            if x == RIM_W || x == RIM_E || z == 0 || z == depth - 1 {
                for y in 1..=3 {
                    put(&mut w, x, y, z, Material::Rock);
                }
            } else if in_pocket(x, z) {
                put(&mut w, x, 2, z, Material::Rock);
            } else if in_shelf(x) {
                put(&mut w, x, 1, z, Material::Rock);
            }
        }
    }
    for z in PATCH_Z {
        for x in PATCH_X {
            for y in 1..=2 {
                put(&mut w, x, y, z, Material::Soil);
            }
        }
    }
    let torus = topology == Topology::Torus;
    for cup in cups(width, depth) {
        for &(x, z) in &cup {
            for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let zz = i64::from(z) + dz;
                let zz = if torus { zz.rem_euclid(i64::from(depth)) } else if (0..i64::from(depth)).contains(&zz) { zz } else { continue };
                let xx = (i64::from(x) + dx).rem_euclid(i64::from(width)) as u32;
                if cup.contains(&(xx, zz as u32)) {
                    continue;
                }
                for y in 1..=2 {
                    put(&mut w, xx, y, zz as u32, Material::Rock);
                }
            }
        }
    }
    for z in 1..depth - 1 {
        for x in RIM_W + 1..RIM_E {
            if in_pocket(x, z) {
                add(&mut w, x, 1, z, 1.0);
            } else if in_shelf(x) {
                add(&mut w, x, 2, z, 0.5);
            } else {
                add(&mut w, x, 1, z, 1.0);
                add(&mut w, x, 2, z, 0.5);
            }
        }
    }
    w
}

/// The valley stepped until its lake sleeps.
fn settled(width: u32, topology: Topology, substeps: u32) -> World {
    let mut w = valley(width, topology, substeps);
    for _ in 0..8 {
        w.step_with(1);
    }
    assert!(asleep(&w) > 60, "fixture: the lake must sleep ({} columns asleep)", asleep(&w));
    assert!(dry_within(&w, T.0, T.1, 4), "fixture: the plain target must be dry");
    w
}

// ---------------------------------------------------------------- the lockstep twin

/// Where a driven tick lets a script act on both worlds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    /// Before substep `s`'s infiltration and fall.
    Before(usize),
    /// After substep `s`'s fall (and its discovery walk), before its exchange.
    AfterFall(usize),
    /// After substep `s`'s exchange.
    AfterExchange(usize),
}

/// An active world and its plane-forced twin, stepped phase by phase in lockstep.
struct Twin {
    a: World,
    p: World,
    threads: usize,
    name: String,
    ticks: u32,
    /// The active world's column visits in each substep's exchange: pipes, rule, update.
    trace: Vec<(u64, u64, u64)>,
    /// Pipes + rule visits summed, active and plane.
    active_work: u64,
    plane_work: u64,
}

fn visits(w: &World) -> ColumnVisits {
    w.water_sleep_work().visits
}

impl Twin {
    fn new(base: &World, threads: usize, name: &str) -> Twin {
        Twin::pair(base.clone(), base.clone(), threads, name)
    }

    fn pair(a: World, mut p: World, threads: usize, name: &str) -> Twin {
        p.force_water_plane(true);
        Twin { a, p, threads, name: name.to_string(), ticks: 0, trace: Vec::new(), active_work: 0, plane_work: 0 }
    }

    fn both(&mut self, f: impl Fn(&mut World)) {
        f(&mut self.a);
        f(&mut self.p);
    }

    fn tick(&mut self) {
        self.tick_with(&mut |_, _| {});
    }

    fn ticks(&mut self, n: u32) {
        for _ in 0..n {
            self.tick();
        }
    }

    /// One tick, the phases of `water::step` in its order, on both worlds.
    fn tick_with(&mut self, script: &mut dyn FnMut(At, &mut Twin)) {
        let threads = self.threads;
        let due = self.a.water_due();
        assert_eq!(due, self.p.water_due());
        self.both(|w| {
            begin(w);
            rain_with(w, threads);
            evaporate_with(w, threads);
        });
        let n = self.a.config.water_substeps.max(1) as usize;
        let sub_dt = DT / n as f64;
        for s in 0..n {
            script(At::Before(s), self);
            self.both(|w| {
                infiltrate(w, sub_dt, threads);
                fall(w, threads);
            });
            script(At::AfterFall(s), self);
            let (a0, p0) = (visits(&self.a), visits(&self.p));
            if due {
                self.both(|w| exchange(w, threads));
            }
            let (a1, p1) = (visits(&self.a), visits(&self.p));
            let work = |v1: ColumnVisits, v0: ColumnVisits| (v1.pipes + v1.rule) - (v0.pipes + v0.rule);
            self.active_work += work(a1, a0);
            self.plane_work += work(p1, p0);
            self.trace.push((a1.pipes - a0.pipes, a1.rule - a0.rule, a1.update - a0.update));
            self.check(&format!("substep {s}'s exchange"), false);
            script(At::AfterExchange(s), self);
        }
        if due {
            self.both(|w| slow_phases(w, threads));
        }
        self.both(|w| w.advance_tick());
        self.ticks += 1;
        self.check("the end of the tick", true);
    }

    /// Bit-equal free water and face discharges and the same sleeping columns; at a tick's
    /// end, equal saves and sleep books too. On a failure, the first difference by place.
    fn check(&self, when: &str, full: bool) {
        check_pair(&self.a, &self.p, &format!("{} ({} threads, tick {}, {when})", self.name, self.threads, self.ticks), full);
    }

    /// Not vacuous: the active pipes and rule visited under half the plane's columns.
    fn assert_fewer(&self) {
        assert!(
            self.active_work * 2 < self.plane_work,
            "{} ({} threads): not vacuous: active visits {} vs plane {}",
            self.name,
            self.threads,
            self.active_work,
            self.plane_work
        );
    }

    /// Not vacuous: [`Twin::assert_fewer`], and the set fell below a quarter of the plane
    /// and later grew again by at least `grow` columns (columns left and re-entered).
    fn assert_exercised(&self, grow: u64) {
        self.assert_fewer();
        let plane = self.a.config.water_grid().plane() as u64;
        let what = format!("{} ({} threads)", self.name, self.threads);
        let ups: Vec<u64> = self.trace.iter().map(|t| t.2).collect();
        let regrew = (0..ups.len()).any(|i| ups[i] * 4 < plane && ups[i + 1..].iter().any(|&u| u >= ups[i] + grow));
        assert!(regrew, "{what}: the set never shrank and regrew: update visits per substep {ups:?}");
        eprintln!(
            "evidence: {what}: pipes+rule visits {} active vs {} plane; update visits min {} max {} of {plane}",
            self.active_work,
            self.plane_work,
            ups.iter().min().unwrap(),
            ups.iter().max().unwrap()
        );
    }
}

fn check_pair(a: &World, p: &World, what: &str, full: bool) {
    let plane = a.config.water_grid().plane();
    let width = a.config.width as usize;
    if let Some(i) = (0..a.free.len()).find(|&i| a.free[i].to_bits() != p.free[i].to_bits()) {
        let c = i % plane;
        panic!(
            "{what}: free water first differs at cell {i} (x {}, y {}, z {}): active {:e}, plane {:e}",
            c % width,
            i / plane,
            c / width,
            a.free[i],
            p.free[i]
        );
    }
    for (axis, qa, qp) in [("x", &a.pipe_flow.x, &p.pipe_flow.x), ("z", &a.pipe_flow.z, &p.pipe_flow.z)] {
        let n = qa.len().max(qp.len());
        if let Some(c) = (0..n).find(|&c| qa.get(c).map(|v| v.to_bits()) != qp.get(c).map(|v| v.to_bits())) {
            panic!("{what}: the {axis} discharge first differs at column (x {}, z {}): active {:?}, plane {:?}", c % width, c / width, qa.get(c), qp.get(c));
        }
    }
    if let Some(c) = (0..plane).find(|&c| a.water_column_asleep(c) != p.water_column_asleep(c)) {
        panic!("{what}: column (x {}, z {}) asleep: active {}, plane {}", c % width, c / width, a.water_column_asleep(c), p.water_column_asleep(c));
    }
    if full {
        assert!(a.save() == p.save(), "{what}: the saves differ though water, discharge and sleep agree");
        assert_eq!(a.water_sleep_stats(), p.water_sleep_stats(), "{what}: the sleep books differ though the water agrees");
    }
}

// ---------------------------------------------------------------- entry from outside the set

/// A settled valley on a ring and a torus at every thread count: two quiet ticks (the set
/// shrinks to the lake's edges and the cups' nothing), the event, then `after` ticks.
/// `target` must be dry and far from water before the event and `happened` true after.
fn remote_route(
    name: &str,
    target: (u32, u32),
    event: &dyn Fn(&mut World),
    after: u32,
    happened: &dyn Fn(&World) -> bool,
) {
    for topology in [Topology::Ring, Topology::Torus] {
        let base = settled(67, topology, 4);
        for threads in THREADS {
            let mut t = Twin::new(&base, threads, &format!("{name} ({topology:?})"));
            t.ticks(2);
            assert!(dry_within(&t.a, target.0, target.1, 3), "{name}: the target must be far from water at the event");
            t.both(event);
            t.check("after the event", true);
            t.ticks(after);
            assert!(happened(&t.a), "{name} ({topology:?}, {threads} threads): the event did not happen");
            t.assert_exercised(3);
        }
    }
}

#[test]
fn a_water_edit_on_the_far_plain_matches_the_plane() {
    remote_route("water edit", T, &|w| { add(w, T.0, 1, T.1, 0.75); }, 5, &|w| {
        // It spread: a neighbour of the target got water.
        column_water(w, T.0 + 1, T.1) > 0.0
    });
}

#[test]
fn rain_starting_on_a_dry_sleeping_plane_matches_the_plane() {
    for topology in [Topology::Ring, Topology::Torus] {
        let base = settled(67, topology, 4);
        for threads in THREADS {
            let mut t = Twin::new(&base, threads, &format!("rain ({topology:?})"));
            t.ticks(2);
            assert!(dry_within(&t.a, T.0, T.1, 3));
            t.both(|w| w.config.rain_m_per_s = 0.004);
            t.ticks(2);
            t.both(|w| w.config.rain_m_per_s = 0.0);
            assert!(column_water(&t.a, T.0, T.1) > 0.0, "the rain must wet the far plain");
            t.ticks(6);
            t.assert_exercised(3);
        }
    }
}

#[test]
fn a_spring_on_the_far_plain_matches_the_plane() {
    remote_route(
        "spring",
        T,
        &|w| {
            // The head-driven spring: an aquifer table over the spring cell drives it.
            let want = w.config.aquifer_volume_for_head(2.5) - w.aquifer_m3;
            w.apply(Command::ChargeAquifer { volume_m3: want });
            w.set_spring_cell(Some((T.0, 1, T.1)));
        },
        4,
        &|w| column_water(w, T.0, T.1) > 0.0,
    );
}

#[test]
fn seepage_out_of_soil_matches_the_plane() {
    let at = (*PATCH_X.start() + 2, *PATCH_Z.start() + 1);
    remote_route(
        "seepage",
        at,
        &|w| {
            let want = w.config.aquifer_volume_for_head(3.8) - w.aquifer_m3;
            w.apply(Command::ChargeAquifer { volume_m3: want });
        },
        4,
        &|w| column_water(w, at.0, at.1) > 0.0,
    );
}

#[test]
fn the_lake_drain_pushing_up_matches_the_plane() {
    remote_route(
        "lake drain",
        T,
        &|w| {
            let want = w.config.aquifer_volume_for_head(4.5) - w.aquifer_m3;
            w.apply(Command::ChargeAquifer { volume_m3: want });
            w.config.lake_drain_m2_per_s = 0.001;
            w.lake_drain = vec![(20, 1, 3)];
        },
        4,
        &|w| w.free[cell(w, 20, 3, 3)] > 0.0 || w.free[cell(w, 20, 2, 3)] > 0.5,
    );
}

/// An exit route: the weir draws off a sleeping lake cell. Its trickle is booked by the
/// sleeping pool without waking it (in both traversals), so here the set need not regrow:
/// the evidence is the draw itself and the visits saved.
#[test]
fn the_outlet_matches_the_plane() {
    for topology in [Topology::Ring, Topology::Torus] {
        let base = settled(67, topology, 4);
        for threads in THREADS {
            let mut t = Twin::new(&base, threads, &format!("outlet ({topology:?})"));
            t.ticks(2);
            t.both(|w| {
                w.outlet_cell = Some((25, 2, 3));
                w.outlet_open = true;
            });
            let before = t.a.free[cell(&t.a, 25, 2, 3)];
            t.ticks(30);
            assert!(t.a.ledger.outlet_out > 0.0 && t.a.free[cell(&t.a, 25, 2, 3)] < before, "the weir must draw");
            t.assert_fewer();
        }
    }
}

#[test]
fn a_dig_that_opens_the_lake_onto_the_plain_matches_the_plane() {
    remote_route(
        "dig",
        (RIM_E + 4, 3),
        &|w| {
            for y in 1..=3 {
                put(w, RIM_E, y, 3, Material::Air);
            }
        },
        60,
        &|w| column_water(w, RIM_E + 4, 3) > 0.0,
    );
}

#[test]
fn a_fill_that_displaces_lake_water_matches_the_plane() {
    remote_route(
        "fill",
        T,
        &|w| {
            put(w, 20, 1, 4, Material::Rock);
            put(w, 21, 2, 4, Material::Rock);
        },
        4,
        &|w| w.material[cell(w, 20, 1, 4)] == Material::Rock,
    );
}

#[test]
fn a_roof_drip_onto_the_far_plain_matches_the_plane() {
    remote_route(
        "roof drip",
        DRIP,
        &|w| {
            put(w, DRIP.0, 3, DRIP.1, Material::Soil);
            let i = cell(w, DRIP.0, 3, DRIP.1);
            assert!(w.add_pore_at(i, 1.0) > 0.0);
        },
        4,
        &|w| column_water(w, DRIP.0, DRIP.1) > 0.0,
    );
}

/// Put the same drop into the far plain by each free-water marking path.
#[derive(Clone, Copy, Debug)]
enum DropWriter { Command, RowMark, SkyBand }

impl DropWriter {
    fn write(self, w: &mut World, threads: usize) {
        let i = cell(w, T.0, 1, T.1);
        let col = i % w.config.water_grid().plane();
        match self {
            Self::Command => { assert_eq!(add(w, T.0, 1, T.1, 0.75), 0.75); }
            Self::RowMark => {
                let (cells, marks) = w.free.split_mut();
                cells[i] = 0.75;
                marks.put(col, marks.rows(1));
                w.wet.set(i, true);
            }
            Self::SkyBand => {
                let mut bands = vec![Vec::new(); w.config.water_grid().plane().div_ceil(SKY_BAND)];
                bands[col / SKY_BAND].push(i);
                assert_eq!(credit_sky(w, &bands, 0.75, threads), 0.75);
            }
        }
    }
}

/// The plane moves a late drop in the very first exchange that can see it.
#[test]
fn a_water_edit_between_fall_and_exchange_matches_the_plane() {
    for topology in [Topology::Ring, Topology::Torus] {
        let base = settled(67, topology, 4);
        for threads in THREADS {
            for writer in [DropWriter::Command, DropWriter::RowMark, DropWriter::SkyBand] {
                for when in [At::Before(1), At::AfterFall(1), At::AfterExchange(1)] {
                    let mut t = Twin::new(&base, threads, &format!("{writer:?} at {when:?} ({topology:?})"));
                    t.ticks(2);
                    assert!(dry_within(&t.a, T.0, T.1, 3));
                    t.tick_with(&mut |at, t| {
                        if at == when { t.both(|w| writer.write(w, threads)); }
                    });
                    t.ticks(3);
                    assert!(column_water(&t.a, T.0 + 1, T.1) > 0.0);
                    t.assert_fewer();
                }
            }
        }
    }
}

/// A full pipe scan leaves a supported stack in every column's scratch. Start sleeping
/// after draining all but one column. A dry neighbour of that column owns a face whose
/// other end just departed: its old surface would supply water across that face.
#[test]
fn a_departed_pipe_surface_cannot_supply_a_dry_face() {
    let mut base = World::empty(cfg(9, 1, 4, Topology::Ring, 1));
    base.config.water_sleep.enabled = false;
    for x in 0..9 { add(&mut base, x, 1, 0, 0.75); }
    let mut t = Twin::new(&base, 1, "pipe scratch after a full scan");
    t.tick();
    t.both(|w| {
        for x in 1..9 { remove(w, x, 1, 0, 1.0); }
        w.set_water_sleep(WaterSleep { enabled: true, ..w.config.water_sleep });
    });
    t.tick();
}

/// A save carries the faces' discharge (it is state) but not the sleep: a loaded world's
/// first walk must still find a moving face whose columns are both dry and far from any
/// water, so the pipes retire it as the plane traversal does.
#[test]
fn a_saved_discharge_on_a_dry_face_far_from_water_is_retired_as_the_plane_does() {
    for topology in [Topology::Ring, Topology::Torus] {
        let mut w = settled(67, topology, 4);
        let c = (T.1 * 67 + T.0) as usize;
        w.pipe_flow.x[c] = 0.5;
        w.pipe_flow.z[c] = -0.25;
        let loaded = World::load(&w.save()).unwrap();
        assert_eq!(loaded.pipe_flow.x[c], 0.5, "fixture: the save carries the discharge");
        for threads in THREADS {
            let mut t = Twin::new(&loaded, threads, &format!("saved dry discharge ({topology:?})"));
            t.ticks(3);
            assert_eq!(t.p.pipe_flow.x[c], 0.0, "the plane retires the dry face");
            t.assert_fewer();
        }
    }
}

// ---------------------------------------------------------------- departure and return

/// The three cups (the `x` seam, the `z` seam, a 64-column boundary) wetted, dried and
/// wetted again at chosen substeps: each goes dry and is re-wetted `gap` substeps later. The
/// water put in the first column of a cup crosses to the second (a column that only
/// receives), across the seam or boundary. Substeps per tick 1, 2 and 4; ring and torus.
#[test]
fn cups_dried_and_rewetted_after_one_two_or_many_substeps_match_the_plane() {
    for (substeps, topology, gap) in [(4, Topology::Torus, 1usize), (4, Topology::Ring, 2), (2, Topology::Torus, 9), (1, Topology::Ring, 3)] {
        let base = settled(67, topology, substeps);
        for threads in THREADS {
            let mut t = Twin::new(&base, threads, &format!("cups ({topology:?}, {substeps} substeps, gap {gap})"));
            t.ticks(2);
            let cups = cups(67, 8);
            for cup in &cups {
                assert!(column_water(&t.a, cup[0].0, cup[0].1) == 0.0);
            }
            // Substep counter across ticks: wet at 0, dry at 3, wet again at 3 + gap.
            let mut k = 0usize;
            let (wet_at, dry_at) = (0usize, 3usize);
            let mut script = |at: At, t: &mut Twin| {
                if let At::AfterExchange(_) = at {
                    if k == wet_at || k == dry_at + gap {
                        t.both(|w| {
                            for cup in &cups {
                                add(w, cup[0].0, 1, cup[0].1, 0.75);
                            }
                        });
                    } else if k == dry_at {
                        t.both(|w| {
                            for cup in &cups {
                                for &(x, z) in cup {
                                    remove(w, x, 1, z, 1.0);
                                    remove(w, x, 2, z, 1.0);
                                }
                            }
                        });
                    }
                    k += 1;
                }
            };
            let ticks = (dry_at + gap + 12).div_ceil(substeps as usize) as u32;
            for _ in 0..ticks {
                t.tick_with(&mut script);
            }
            for (k, cup) in cups.iter().enumerate() {
                // On a ring the `z` seam is two walls: that cup's halves are apart.
                if k != 1 || topology == Topology::Torus {
                    assert!(column_water(&t.a, cup[1].0, cup[1].1) > 0.0, "the water must cross into {:?}", cup[1]);
                }
            }
            t.assert_exercised(2);
        }
    }
}

/// The 64-wide world (one bitmap word per row: every `z` face crosses a word and a worker
/// range) with the lake opened onto the plain, beside the 67-wide one.
#[test]
fn a_world_one_band_wide_matches_the_plane() {
    for topology in [Topology::Ring, Topology::Torus] {
        let base = settled(64, topology, 4);
        for threads in THREADS {
            let mut t = Twin::new(&base, threads, &format!("64 wide ({topology:?})"));
            t.ticks(2);
            t.both(|w| {
                for y in 1..=3 {
                    put(w, RIM_E, y, 3, Material::Air);
                }
                let [a, _] = cups(64, 8)[2];
                add(w, a.0, 1, a.1, 0.75);
            });
            t.ticks(8);
            assert!(column_water(&t.a, 52, 3) > 0.0);
            t.assert_exercised(3);
        }
    }
}

/// An empty set (a bone-dry world for ticks), then one drop far out; then a full set
/// (a downpour over everything) and back to a quiet one.
#[test]
fn bone_dry_then_one_drop_then_a_downpour_match_the_plane() {
    let mut dry = valley(67, Topology::Torus, 4);
    for z in 0..8 {
        for x in 0..67 {
            for y in 1..6 {
                remove(&mut dry, x, y, z, 1.0);
            }
        }
    }
    assert_eq!(dry.wet.len(), 0, "fixture: bone dry");
    for threads in THREADS {
        let mut t = Twin::new(&dry, threads, "dry, drop, downpour");
        t.ticks(3);
        t.both(|w| { add(w, T.0, 1, T.1, 0.25); });
        t.ticks(4);
        assert!(column_water(&t.a, T.0, T.1) > 0.0 || column_water(&t.a, T.0 + 1, T.1) > 0.0);
        t.both(|w| w.config.rain_m_per_s = 0.05);
        t.ticks(2);
        let wet_columns = (0..67 * 8).filter(|&c| column_water(&t.a, c as u32 % 67, c as u32 / 67) > 0.0).count();
        assert!(wet_columns > 400, "the downpour must wet nearly every column ({wet_columns})");
        t.both(|w| w.config.rain_m_per_s = 0.0);
        t.ticks(10);
        t.assert_exercised(3);
    }
}

// ---------------------------------------------------------------- invalidation

/// The lake opened onto the plain (so water keeps arriving at columns that were outside the
/// set) through clones, saves and loads, sleep resets, lends, a terrain edit under the
/// sleeping shelf, at tick boundaries and between a fall and its exchange.
#[test]
fn clones_loads_resets_lends_and_edits_mid_run_match_the_plane() {
    let base = settled(67, Topology::Torus, 4);
    for threads in THREADS {
        let mut t = Twin::new(&base, threads, "invalidation");
        t.ticks(2);
        t.both(|w| {
            for y in 1..=3 {
                put(w, RIM_E, y, 3, Material::Air);
            }
        });
        t.ticks(30);
        // A clone of each between a fall and its exchange, stepped on in place of its original.
        t.tick_with(&mut |at, t| {
            if at == At::AfterFall(2) {
                let (a, p) = (t.a.clone(), t.p.clone());
                t.a = a;
                t.p = p;
            }
        });
        // A save and load at a tick boundary, then between a fall and its exchange.
        let (a, p) = (World::load(&t.a.save()).unwrap(), World::load(&t.p.save()).unwrap());
        t.a = a;
        t.p = p;
        t.p.force_water_plane(true);
        t.ticks(3);
        t.tick_with(&mut |at, t| {
            if at == At::AfterFall(1) {
                let (a, p) = (World::load(&t.a.save()).unwrap(), World::load(&t.p.save()).unwrap());
                t.a = a;
                t.p = p;
                t.p.force_water_plane(true);
            }
        });
        t.ticks(3);
        // A sleep reset at a tick boundary and between a fall and its exchange.
        let sleep = t.a.config.water_sleep.clone();
        t.both(|w| w.set_water_sleep(sleep.clone()));
        t.ticks(3);
        t.tick_with(&mut |at, t| {
            if at == At::AfterFall(3) {
                t.both(|w| w.set_water_sleep(sleep.clone()));
            }
        });
        t.ticks(3);
        assert!(asleep(&t.a) > 0, "the shelf must sleep again before the edit under it");
        // A terrain edit under the sleeping shelf: a solid-to-solid swap and a dig.
        t.both(|w| {
            put(w, 28, 1, 5, Material::Soil);
            put(w, 27, 1, 2, Material::Air);
        });
        t.ticks(3);
        // The renderer's lend and restore before each of three ticks.
        let (mut ca, mut cp) = (t.a.clone(), t.p.clone());
        let (mut la, mut lp) = (WaterLend::default(), WaterLend::default());
        for _ in 0..3 {
            begin(&mut t.a);
            begin(&mut t.p);
            ca.take_readable_from(&mut t.a, &mut la);
            cp.take_readable_from(&mut t.p, &mut lp);
            t.a.restore_water_from(&ca, &mut la, threads);
            t.p.restore_water_from(&cp, &mut lp, threads);
            t.tick();
        }
        assert!(column_water(&t.a, RIM_E + 3, 3) > 0.0, "the opened lake must reach the plain");
        t.assert_exercised(3);
    }
}

// ---------------------------------------------------------------- the ceiling spill

const BOX_W: u32 = 40;
const BOX_D: u32 = 13;
/// The chain whose faces carry the loaded discharge: `x` 10..=18 on row `z` 6; its east
/// end `E` is full to the ceiling, so what the faces push into it cannot be placed.
const CHAIN: std::ops::RangeInclusive<u32> = 10..=18;
const CHAIN_Z: u32 = 6;
/// The column whose top cell is 2^-20 short of full: five cells from `E` along the full top
/// row, nearer than the chain's emptied start (eight), and three or more columns from any
/// column the wake reaches.
const SHORT: (u32, u32) = (18, 11);
/// The roofed column: rows 1..=4 under its roof are confined.
const ROOFED: (u32, u32) = (24, 3);

fn flooded_box(topology: Topology) -> World {
    let c = cfg(BOX_W, BOX_D, 8, topology, 4);
    let mut w = World::empty(c);
    for z in 0..BOX_D {
        for x in 2..=30 {
            if x == 2 || x == 30 || z == 0 || z == BOX_D - 1 {
                for y in 1..=7 {
                    put(&mut w, x, y, z, Material::Rock);
                }
            }
        }
    }
    put(&mut w, ROOFED.0, 5, ROOFED.1, Material::Rock);
    for z in 1..BOX_D - 1 {
        for x in 3..30 {
            for y in 1..=7 {
                if (x, y, z) != (ROOFED.0, 5, ROOFED.1) {
                    add(&mut w, x, y, z, 1.0);
                }
            }
        }
    }
    remove(&mut w, SHORT.0, 7, SHORT.1, 2f64.powi(-20));
    w
}

/// Load the chain's discharge and wake the chain and the roofed (confined) sleeper.
fn push_the_chain(w: &mut World) {
    let width = w.config.width;
    for x in CHAIN {
        if x < *CHAIN.end() {
            w.pipe_flow.x[(CHAIN_Z * width + x) as usize] = 2.0;
        }
        let i = cell(w, x, 1, CHAIN_Z);
        wake_column(w, i);
    }
    let i = cell(w, ROOFED.0, 1, ROOFED.1);
    wake_column(w, i);
}

/// Run the rest of a tick from just after substep `s`'s fall: its exchange, the remaining
/// substeps, the slow phases and the clock.
fn finish_tick_after_fall(w: &mut World, threads: usize, s: usize) {
    let n = w.config.water_substeps.max(1) as usize;
    let sub_dt = DT / n as f64;
    exchange(w, threads);
    for _ in s + 1..n {
        infiltrate(w, sub_dt, threads);
        fall(w, threads);
        exchange(w, threads);
    }
    slow_phases(w, threads);
    w.advance_tick();
}

/// The implementer's named weakest case, built exactly: a ceiling spill whose nearest room
/// is in a dormant column outside the set, with a returning confined sleeper, and a clone
/// taken between that substep's fall and its exchange. The clones of both worlds step on
/// beside each other (the law), and the active clone beside its original (the cache
/// contract: a clone taken anywhere steps exactly as its original would).
#[test]
fn a_ceiling_spill_outside_the_set_with_a_returning_confined_sleeper_and_a_clone_matches_the_plane() {
    let short = 2f64.powi(-20);
    for topology in [Topology::Ring, Topology::Torus] {
        let mut base = flooded_box(topology);
        for _ in 0..6 {
            base.step_with(1);
        }
        assert!(asleep(&base) > 200, "fixture: the box must sleep ({})", asleep(&base));
        let top = cell(&base, SHORT.0, 7, SHORT.1);
        assert_eq!(base.free[top], 1.0 - short, "fixture: the short top cell stands");
        for threads in THREADS {
            let mut t = Twin::new(&base, threads, &format!("ceiling spill ({topology:?})"));
            t.ticks(2);
            let head_before = visits(&t.a).head;
            let mut clones = None;
            let mut spilled_in_substep_1 = false;
            t.tick_with(&mut |at, t| match at {
                At::Before(1) => t.both(push_the_chain),
                At::AfterFall(1) => {
                    assert_eq!(t.a.free[top], 1.0 - short, "the short cell is untouched before the spill");
                    clones = Some((t.a.clone(), t.p.clone()));
                }
                At::AfterExchange(1) => spilled_in_substep_1 = t.a.free[top] > 1.0 - short,
                _ => {}
            });
            assert!(spilled_in_substep_1, "{topology:?} {threads}: the spill must reach the short cell in the push's substep");
            assert!(visits(&t.a).head > head_before, "the confined column's head passes must run");
            let (mut ca, mut cp) = clones.unwrap();
            finish_tick_after_fall(&mut ca, threads, 1);
            finish_tick_after_fall(&mut cp, threads, 1);
            check_pair(&ca, &cp, &format!("{} ({threads} threads): the clones", t.name), true);
            // The cache contract, checked on the plane pair too so a failure says whose.
            let plane_clone_ok = cp.save() == t.p.save();
            if ca.save() != t.a.save() {
                panic!(
                    "{} ({threads} threads): the active clone taken between fall and exchange stepped apart from its original (the plane clone {})",
                    t.name,
                    if plane_clone_ok { "did not" } else { "did too" }
                );
            }
            let mut c = Twin::pair(ca, cp, threads, &format!("{} clones", t.name));
            t.ticks(4);
            c.ticks(4);
            check_pair(&c.a, &t.a, &format!("{} ({threads} threads): clone and original after 4 ticks", t.name), true);
            // Not vacuous: in the push's substep the pipes walked well under the plane (the
            // short column, five from the chain and three from anything the wake reached,
            // was not among them), though the spill then reached it. Every box column is
            // confined (full to the world top), so the rule's set covers the box throughout.
            let plane = BOX_W as u64 * BOX_D as u64;
            let push = 2 * 4 + 1;
            assert!(t.trace[push].0 < plane, "the pipes walked {} in the push's substep", t.trace[push].0);
            t.assert_fewer();
        }
    }
}
