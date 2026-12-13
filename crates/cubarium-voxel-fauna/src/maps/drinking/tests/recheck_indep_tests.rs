//! Independent tests of DRINK-RECHECK: the recheck of faces near changed water lists the
//! faces a pass has not seen, reads their sources (on the compute pool when enough are listed)
//! and applies them in list order. The field it leaves must not depend on the thread count.
//!
//! The world is a 66 x 63 strip (63 x 66 = 4,158 faces, not a multiple of 64): low ground on
//! the west, a plateau one voxel higher from x = 37 east to the seam, and a shallow sheet of
//! water over everything but three dry columns. The sheet's water sits at the top of the
//! first brick band on the low ground and at the bottom of the second on the plateau, and a
//! face's bricks span both bands, so faces are listed under two changed bricks (the test
//! checks that some are). The rise lists all 4,158 faces in one call, enough for the pool at
//! two threads and more. Expected sources come from the
//! sheet as this file wrote it (which columns hold how much water, and the mouth's reach of
//! one voxel up or down into a neighbour column); expected distances from a fresh
//! breadth-first search. Nothing here asks the production reader or builder for an answer,
//! except where a fresh build is the thing being compared against.

use std::collections::VecDeque;

use cubarium_voxel::{Config, Material, Topology, World};
use cubarium_voxel_flora::Site;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::maps::drinking::{DrinkWork, Entry, Pending, READS_PER_JOB, WaterCell};
use crate::{Command, Fauna, FaunaConfig, StartingStores};

use super::{GRAZER, V, material, water};

const W: u32 = 66;
const D: u32 = 63;
/// Nine brick bands, so two whole bands of changed bricks (2/9) stay under the journal's
/// dense share (a quarter), past which a change rebuilds the field instead of rechecking it.
const H: u32 = 72;
/// The top of the low ground; the plateau's is one higher.
const LOW: u32 = 6;
/// The plateau's first column.
const STEP_X: u32 = 37;
/// The sheet's first column: columns 0..=2 stay dry.
const WET_X: u32 = 3;
const MIN: f64 = 0.03125;
/// A sheet a quarter-voxel deep: drinkable (over MIN) and wadeable (under half a voxel).
const SHEET: f64 = 0.0625;
/// Taken from a drained cell: it stays wet (a sixteenth of a voxel) but is shallower than MIN.
const DRAIN: f64 = 0.046875;
const UNSLICED: usize = 1 << 22;
const MAX_TICKS: usize = 2000;
const THREADS: [usize; 3] = [1, 2, 8];

fn ground(x: u32) -> u32 {
    if x >= STEP_X { LOW + 1 } else { LOW }
}

fn world() -> World {
    let mut w = World::empty(Config { width: W, depth: D, height: H, voxel_m: V, topology: Topology::Ring, ..Config::default() });
    for x in 0..W {
        for z in 0..D {
            for y in 1..=ground(x) {
                material(&mut w, [x, y, z], Material::Rock);
            }
        }
    }
    w
}

fn config(budget: usize) -> FaunaConfig {
    let mut c = super::config();
    c.maps.min_drink_depth_m = MIN;
    c.maps.drink_work_per_tick = budget;
    c.teachers.route_water_every_s = 0.0;
    c
}

/// The water this file put in the world: metres of free water standing on each column.
#[derive(Default)]
struct Sheet(FxHashMap<(u32, u32), f64>);

impl Sheet {
    fn pour(&mut self, w: &mut World, xs: std::ops::Range<u32>, zs: std::ops::Range<u32>, depth: f64) {
        for x in xs {
            for z in zs.clone() {
                water(w, [x, ground(x) + 1, z], depth);
                *self.0.entry((x, z)).or_default() += depth;
            }
        }
    }

    fn drinkable(&self, x: u32, z: u32) -> bool {
        self.0.get(&(x, z)).is_some_and(|&d| d >= MIN)
    }

    /// Every cell an adult can drink from standing on column `(x, z)`: its own column's water,
    /// or a 4-neighbour's (x wraps on the ring, z does not) whose ground is within one voxel,
    /// since the mouth reaches one voxel below the standing cell and one above it. The sheet
    /// is one cell deep on solid ground with open air above, so "drinkable" is its depth.
    fn donors(&self, x: u32, z: u32) -> Vec<WaterCell> {
        let mut out = Vec::new();
        if self.drinkable(x, z) {
            out.push([x, ground(x) + 1, z]);
        }
        let mut next = vec![((x + 1) % W, z), ((x + W - 1) % W, z)];
        if z + 1 < D {
            next.push((x, z + 1));
        }
        if z > 0 {
            next.push((x, z - 1));
        }
        for (nx, nz) in next {
            if self.drinkable(nx, nz) && ground(nx).abs_diff(ground(x)) <= 1 {
                out.push([nx, ground(nx) + 1, nz]);
            }
        }
        out
    }
}

fn entry(f: &Fauna) -> &Entry {
    f.maps.drinking.fields[GRAZER.index()].as_ref().expect("the grazer has a drinking entry")
}

fn warm(f: &mut Fauna, w: &World) -> DrinkWork {
    f.warm_drinking_fields(&w.view(), &[GRAZER], &FxHashSet::default())
}

/// A grazer on the dry west columns with its first field complete, at one thread.
fn settled(w: &World, budget: usize) -> Fauna {
    let mut f = Fauna::new(config(budget));
    assert!(f.apply(w, Command::IntroduceFounder {
        x: 1, z: 5, founder: GRAZER, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    assert_eq!(f.animals()[0].site, Site { x: 1, y: LOW, z: 5 }, "fixture spawn");
    for _ in 0..MAX_TICKS {
        warm(&mut f, w);
        if f.drinking_field(GRAZER).is_some() && !f.drinking_field_updating(GRAZER) {
            return f;
        }
    }
    panic!("the first field never finished");
}

fn copies(base: &Fauna) -> Vec<Fauna> {
    THREADS.map(|threads| {
        let mut f = base.clone();
        f.set_pool_threads(threads);
        f
    }).into()
}

/// Everything a pass leaves: the field, the pass still pending and how far it has got, and
/// what readers are shown.
#[derive(Debug, PartialEq)]
struct Snap {
    sources: Vec<(usize, WaterCell)>,
    distances: Vec<u32>,
    pending: Option<(&'static str, usize, usize, bool)>,
    catching_up: bool,
    water: Option<(u64, u64)>,
    shown: Option<(Vec<(usize, WaterCell)>, Vec<u32>)>,
}

fn sorted(sources: &FxHashMap<usize, WaterCell>) -> Vec<(usize, WaterCell)> {
    let mut v: Vec<_> = sources.iter().map(|(&i, &c)| (i, c)).collect();
    v.sort_unstable();
    v
}

fn snap(f: &Fauna) -> Snap {
    let e = entry(f);
    Snap {
        sources: sorted(&e.field.sources),
        distances: e.field.distances.clone(),
        pending: e.pending.as_ref().map(|p| match p {
            Pending::Build(q) => ("build", q.len(), 0, false),
            Pending::Dirty(d) => ("dirty", d.tile, d.face, d.flipped),
            Pending::Repair(_) => ("repair", 0, 0, false),
        }),
        catching_up: e.catching_up,
        water: e.field.water,
        shown: e.shown.as_ref().map(|s| (sorted(&s.sources), s.distances.clone())),
    }
}

/// Fail with the first difference between two snapshots, not a dump of both.
fn assert_same(got: &Snap, want: &Snap, label: &str) {
    if got == want {
        return;
    }
    fn first<T: PartialEq + std::fmt::Debug>(a: &[T], b: &[T]) -> String {
        match a.iter().zip(b).position(|(x, y)| x != y) {
            Some(k) => format!("at entry {k}: {:?} vs {:?}", a[k], b[k]),
            None => format!("lengths {} vs {}", a.len(), b.len()),
        }
    }
    let what = if got.sources != want.sources {
        format!("sources {}", first(&got.sources, &want.sources))
    } else if got.distances != want.distances {
        format!("distances {}", first(&got.distances, &want.distances))
    } else if got.shown != want.shown {
        "shown field".to_string()
    } else {
        format!("pass state {:?} vs {:?}", (got.pending, got.catching_up, got.water), (want.pending, want.catching_up, want.water))
    };
    panic!("{label}: {what}");
}

/// The faces listed under the bricks whose water changed since the field's key: how many
/// distinct faces, and how many listings (a face under two changed bricks counts twice).
fn listed(f: &Fauna, w: &World) -> (usize, usize) {
    let e = entry(f);
    let changes = w.free_water_changes_since(e.field.water.expect("keyed field")).expect("journal history");
    assert!(!changes.is_dense(), "fixture: the change must be a recheck, not a rebuild");
    let (mut faces, mut listings) = (FxHashSet::default(), 0);
    for brick in changes.iter() {
        if let Some(list) = e.field.bricks.get(&brick) {
            listings += list.len();
            faces.extend(list.iter().copied());
        }
    }
    (faces.len(), listings)
}

/// The field's sources against the sheet, its distances against a fresh search, and what
/// readers see against the field.
fn check_against_sheet(f: &Fauna, sheet: &Sheet, label: &str) {
    let e = entry(f);
    assert!(e.pending.is_none(), "{label}: pass still pending");
    let graph = &e.field.graph;
    let mut goals = Vec::new();
    for (i, face) in graph.faces.iter().enumerate() {
        assert_eq!(face.y, ground(face.x), "{label}: fixture has one face per column, at the ground");
        let donors = sheet.donors(face.x, face.z);
        match e.field.sources.get(&i) {
            Some(cell) => assert!(donors.contains(cell), "{label}: face {i} {face:?} drinks {cell:?}, donors {donors:?}"),
            None => assert!(donors.is_empty(), "{label}: face {i} {face:?} lost its donors {donors:?}"),
        }
        if !donors.is_empty() {
            goals.push(i);
        }
    }
    let mut expected = vec![None; graph.faces.len()];
    let mut queue = VecDeque::new();
    for &i in &goals {
        expected[i] = Some(0u32);
        queue.push_back(i);
    }
    while let Some(i) = queue.pop_front() {
        for j in graph.row(i) {
            if expected[j].is_none() {
                expected[j] = Some(expected[i].unwrap() + 1);
                queue.push_back(j);
            }
        }
    }
    for (i, &face) in graph.faces.iter().enumerate() {
        assert_eq!(e.field.distance(face), expected[i], "{label}: distance at {face:?}");
    }
    let shown = f.drinking_field(GRAZER).expect("a complete field is shown");
    assert!(shown.sources == e.field.sources && shown.distances == e.field.distances, "{label}: shown field differs from the field");
}

/// The repaired field equals a field built from scratch on the same world, at this thread count.
fn check_against_fresh(f: &Fauna, w: &World, threads: usize, label: &str) {
    let mut fresh = Fauna::new(config(UNSLICED));
    fresh.set_pool_threads(threads);
    assert!(fresh.apply(w, Command::IntroduceFounder {
        x: 1, z: 5, founder: GRAZER, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    for _ in 0..MAX_TICKS {
        warm(&mut fresh, w);
        if !fresh.drinking_field_updating(GRAZER) {
            break;
        }
    }
    let (e, built) = (entry(f), entry(&fresh));
    assert!(built.pending.is_none(), "{label}: fresh build did not finish");
    assert_eq!(e.field.graph.differs_from(&built.field.graph), None, "{label}: graphs");
    assert!(e.field.sources == built.field.sources, "{label}: sources differ from a fresh build at {threads} threads");
    assert!(e.field.distances == built.field.distances, "{label}: distances differ from a fresh build at {threads} threads");
}

/// Whether a recheck call that listed `listed` faces at `threads` has its reads split into
/// jobs for the pool. Needs the `parallel` feature (on by default); without it nothing pools.
fn pooled(listed: usize, threads: usize) -> bool {
    cfg!(feature = "parallel") && threads > 1 && listed >= 2 * READS_PER_JOB
        && crate::par::ranges(listed, threads, READS_PER_JOB).len() > 1
}

#[test]
fn a_wide_sheet_rising_then_draining_leaves_one_field_at_any_thread_count() {
    let mut w = world();
    let base = settled(&w, UNSLICED);
    let faces = entry(&base).field.graph.faces.len();
    assert_eq!(faces, (W * D) as usize, "fixture: one face per column");
    assert_ne!(faces % 64, 0, "fixture: the face count ends mid-word");
    let last = faces - 1;
    let last_site = entry(&base).field.graph.faces[last];
    assert_eq!((last_site.x, last_site.z), (W - 1, D - 1), "fixture: the last face is the far corner");
    let mut runs = copies(&base);
    let mut sheet = Sheet::default();

    // The sheet appears over every column but three: every face's bricks change.
    sheet.pour(&mut w, WET_X..W, 0..D, SHEET);
    let (distinct, listings) = listed(&runs[0], &w);
    assert_eq!(distinct, faces, "fixture: every face lies under a changed brick");
    assert!(listings > distinct, "fixture: some faces lie under two changed bricks");
    let mut works = Vec::new();
    for (f, threads) in runs.iter_mut().zip(THREADS) {
        let work = warm(f, &w);
        assert_eq!((work.builds, work.repairs, work.rechecked), (0, 1, distinct), "rise at {threads} threads: {work:?}");
        assert!(!f.drinking_field_updating(GRAZER), "rise finishes on its tick at {threads} threads");
        if threads > 1 {
            // One call listed at least two jobs' worth of faces, so at threads > 1 its reads
            // were split into jobs and run on the pool. (The pool itself is already up before
            // this call in a test process, so its existence shows nothing.)
            assert!(pooled(work.rechecked, threads), "{} faces listed at {threads} threads: too few for the pool", work.rechecked);
        }
        works.push(work);
    }
    assert!(works.iter().all(|w| *w == works[0]), "rise work differs by threads: {works:?}");
    let rose = snap(&runs[0]);
    for (f, threads) in runs.iter().zip(THREADS) {
        assert_same(&snap(f), &rose, &format!("rise at {threads} threads vs one"));
        check_against_fresh(f, &w, threads, "rise");
    }
    check_against_sheet(&runs[0], &sheet, "rise");
    assert!(entry(&runs[0]).field.sources.contains_key(&last), "the last face drinks once the sheet rises");

    // Two patches drain below drinking depth: one on the low ground, one on the plateau
    // reaching the far corner (the graph's last face), so interior faces must walk.
    let (lo_x, lo_z) = (10..30, 8..50);
    let (hi_x, hi_z) = (45..W, 30..D);
    sheet.pour(&mut w, lo_x, lo_z, -DRAIN);
    sheet.pour(&mut w, hi_x, hi_z, -DRAIN);
    let (distinct, _) = listed(&runs[0], &w);
    assert!(distinct < faces, "fixture: the drain rechecks only part of the field");
    let mut works = Vec::new();
    for (f, threads) in runs.iter_mut().zip(THREADS) {
        let work = warm(f, &w);
        assert_eq!((work.builds, work.repairs, work.rechecked), (0, 1, distinct), "drain at {threads} threads: {work:?}");
        assert!(!f.drinking_field_updating(GRAZER), "drain finishes on its tick at {threads} threads");
        works.push(work);
    }
    assert!(works.iter().all(|w| *w == works[0]), "drain work differs by threads: {works:?}");
    let drained = snap(&runs[0]);
    for (f, threads) in runs.iter().zip(THREADS) {
        assert_same(&snap(f), &drained, &format!("drain at {threads} threads vs one"));
        check_against_fresh(f, &w, threads, "drain");
    }
    check_against_sheet(&runs[0], &sheet, "drain");
    let e = entry(&runs[0]);
    assert!(!e.field.sources.contains_key(&last), "the last face stops drinking once its patch drains");
    assert!(e.field.distance(last_site).is_some_and(|d| d > 0), "the last face walks to water");
}

#[test]
fn a_budget_sliced_recheck_matches_tick_by_tick_and_finishes_together() {
    // 97 slices the pass into many short calls; 2,600 lets one call list most of the low
    // sheet's band (over 2,048 faces), so a slice's reads still go on the pool.
    for (budget, pools) in [(97, false), (2600, true)] {
        let mut w = world();
        let base = settled(&w, budget);
        let mut runs = copies(&base);
        let mut sheet = Sheet::default();
        let mut most = 0;
        for stage in ["rise", "drain"] {
            if stage == "rise" {
                sheet.pour(&mut w, WET_X..W, 0..D, SHEET);
            } else {
                sheet.pour(&mut w, 10..30, 8..50, -DRAIN);
                sheet.pour(&mut w, 45..W, 30..D, -DRAIN);
            }
            let label = format!("{stage} at budget {budget}");
            let (distinct, listings) = listed(&runs[0], &w);
            let mut rechecked = 0;
            let mut ticks = 0;
            loop {
                ticks += 1;
                assert!(ticks <= MAX_TICKS, "{label}: pass never finished");
                let works: Vec<_> = runs.iter_mut().map(|f| warm(f, &w)).collect();
                assert!(works.iter().all(|w| *w == works[0]), "{label}, tick {ticks}: work differs by threads: {works:?}");
                assert!(works[0].work_items <= budget, "{label}: over budget {works:?}");
                assert_eq!(works[0].builds, 0, "{label}: rebuilt instead of rechecking");
                let first = snap(&runs[0]);
                for (f, threads) in runs.iter().zip(THREADS).skip(1) {
                    assert_same(&snap(f), &first, &format!("{label}, tick {ticks}: {threads} threads vs one"));
                }
                rechecked += works[0].rechecked;
                most = most.max(works[0].rechecked);
                if !runs[0].drinking_field_updating(GRAZER) {
                    break;
                }
            }
            assert!(ticks > 1, "{label}: fixture must slice the pass");
            assert_eq!(rechecked, distinct, "{label}: each face rechecked once ({listings} listings)");
            for (f, threads) in runs.iter().zip(THREADS) {
                check_against_fresh(f, &w, threads, &label);
            }
            check_against_sheet(&runs[0], &sheet, &label);
        }
        if pools {
            assert!(pooled(most, 2), "budget {budget}: no slice listed enough faces for the pool ({most})");
        }
    }
}
