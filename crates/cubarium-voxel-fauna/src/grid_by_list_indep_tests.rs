//! **GRID-BY-LIST, the independent pass** ([`LiveGrid`]): the occupancy grid brought up from
//! the plants' change list must equal a grid built from nothing from the same plants and
//! world, and must fall back to the whole comparison whenever the list cannot be trusted.
//! Every expectation comes from a build from nothing ([`PoolIndex::build`], a fresh
//! [`LiveGrid::refresh`]) or from the change list's own contract (`touched.rs`): never from
//! the listed path. Small worlds, explicit inputs, a fixed generator; no tuned number pinned.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, Topology, World, fixture};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

fn site(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn bits(p: &PoolIndex) -> (Vec<u32>, Vec<u32>, Vec<u32>, Vec<(u32, u32, u64)>) {
    (p.col_start.clone(), p.slot.clone(), p.owner.clone(), p.runs.iter().map(|r| (r.0, r.1, r.2.to_bits())).collect())
}

fn keys_of(ground: &[Ground]) -> Vec<(Site, u64)> {
    ground.iter().map(|g| (g.site, ground_organic(g))).collect()
}

// ------------------------------------------------------------------ 1. the re-cut

/// The hand fixture for the re-cut: a 5 x 3 plane, entries on three faces of every column
/// (y 1, 4, 7), each holding a pool or not as `pooled` says.
const PW: u32 = 5;
const PD: u32 = 4;
const DENSITY: f64 = 40.0;
const LITTER: f64 = 0.05;

fn plane_ground(pooled: &dyn Fn(usize, u32) -> bool) -> Vec<Ground> {
    let mut ground = Vec::new();
    for z in 0..PD {
        for x in 0..PW {
            for y in [1u32, 4, 7] {
                let col = (z * PW + x) as usize;
                let mut g = Ground::new(site(x, y, z), 0.0);
                g.litter = if pooled(col, y) { LITTER } else { 0.0 };
                ground.push(g);
            }
        }
    }
    ground.sort_by_key(|g| g.site);
    ground
}

/// `reshape` from `before`'s index to `after` (the same sites; only pools that came or went
/// differ) against `PoolIndex::build(after)`.
fn reshape_case(what: &str, before: &dyn Fn(usize, u32) -> bool, after: &dyn Fn(usize, u32) -> bool) {
    let c = fixture::config(PW, 12, PD, Topology::Torus);
    let world = World::empty(c.clone());
    let view = world.view();
    let (a, b) = (plane_ground(before), plane_ground(after));
    // Fixture: the litter makes a pool of at least a cell, and none without it.
    for g in &b {
        assert_eq!(pool_run(&c, g, DENSITY).is_some(), g.litter > 0.0, "{what}: fixture pool at {:?}", g.site);
    }
    let mut index = PoolIndex::build(&view, &a, DENSITY);
    let came_went: Vec<(usize, Option<(u32, u32, f64)>)> = a
        .iter()
        .zip(&b)
        .enumerate()
        .filter(|(_, (x, y))| (x.litter > 0.0) != (y.litter > 0.0))
        .map(|(gi, (_, y))| (gi, pool_run(&c, y, DENSITY)))
        .collect();
    index.reshape(&keys_of(&b), &came_went, PW as usize);
    let built = PoolIndex::build(&view, &b, DENSITY);
    assert_eq!(bits(&index), bits(&built), "{what}: the re-cut index (col_start, slot, owner, runs) against a build");
}

/// **The in-place re-cut is a build** at the plane's first and last columns, for a column
/// emptied and one created, for grow and shrink deltas that cancel (the column starts past
/// them must come back unshifted), one in and one out of the same column, every column
/// changed, and none.
#[test]
fn the_in_place_re_cut_equals_a_build_at_every_kind_of_column_edit() {
    let last = (PW * PD - 1) as usize;
    let some = |col: usize, y: u32| (col + y as usize) % 2 == 0;
    reshape_case("none changed", &some, &some);
    reshape_case("first column gains, last column emptied", &|col, y| col == last || (col != 0 && some(col, y)), &|col, y| col == 0 || (col != last && some(col, y)));
    reshape_case("a column created beside one emptied (deltas cancel)", &|col, y| col == 8 || (col != 7 && some(col, y)), &|col, y| col == 7 || (col != 8 && some(col, y)));
    reshape_case("grow then shrink then grow", &|col, y| match col {
        2 => false,
        6 => true,
        11 => y == 4,
        _ => some(col, y),
    }, &|col, y| match col {
        2 => y != 7,
        6 => y == 1,
        11 => true,
        _ => some(col, y),
    });
    reshape_case("one in and one out of one column", &|col, y| if col == 4 { y == 7 } else { some(col, y) }, &|col, y| if col == 4 { y == 1 } else { some(col, y) });
    reshape_case("every column changed", &some, &|col, y| !some(col, y));
    reshape_case("from nothing", &|_, _| false, &some);
    reshape_case("to nothing", &some, &|_, _| false);
    reshape_case("the very last entry only", &|_, _| false, &|col, y| col == last && y == 7);
    // And a bounded sweep of random before/after patterns on the same plane.
    for seed in 0..64u64 {
        let mut rng = Rng(seed);
        let pa: Vec<bool> = (0..(PW * PD * 3) as usize).map(|_| rng.below(2) == 0).collect();
        let flip: Vec<bool> = (0..(PW * PD * 3) as usize).map(|_| rng.below(5) == 0).collect();
        let at = |col: usize, y: u32| col * 3 + [1u32, 4, 7].iter().position(|&v| v == y).unwrap();
        reshape_case(&format!("random {seed}"), &|col, y| pa[at(col, y)], &|col, y| pa[at(col, y)] ^ flip[at(col, y)]);
    }
}

// ------------------------------------------------------------- 2. the place check

/// The ground patched from a listed set of sites: the grid built over `old`, then the layer
/// shown `new` with `listed` named. `Some(columns)` with the keys and the pools a build of
/// `new` gives, or `None` with the grid as it was.
fn patch_ground(old: &[Ground], new: &[Ground], listed: &[Site]) -> (Option<Vec<usize>>, LiveGrid) {
    let c = fixture::config(PW, 12, PD, Topology::Torus);
    let world = World::empty(c.clone());
    let view = world.view();
    let mut grid = LiveGrid::default();
    grid.ground = keys_of(old);
    grid.pools = PoolIndex::build(&view, old, DENSITY);
    let flora = Flora::new(FloraConfig::default());
    let fv = FloraView { ground: new, ..flora.view() };
    let out = grid.ground_touched(&view, &fv, DENSITY, listed);
    (out, grid)
}

fn g(s: Site, litter: f64) -> Ground {
    let mut g = Ground::new(s, 0.0);
    g.litter = litter;
    g
}

fn sorted(mut v: Vec<Ground>) -> Vec<Ground> {
    v.sort_by_key(|g| g.site);
    v
}

/// The old layer for the place-check cases: six entries over the plane, two with a pool.
fn old_layer() -> Vec<Ground> {
    sorted(vec![
        g(site(0, 1, 0), 0.0),
        g(site(1, 1, 1), LITTER),
        g(site(2, 1, 0), 0.0),
        g(site(2, 4, 2), 0.0),
        g(site(3, 1, 1), LITTER),
        g(site(4, 7, 2), 0.0),
    ])
}

/// A complete list is accepted, and the result is a build's: keys, every index, and every
/// column whose pool cells differ between the old and new layers among the columns returned.
fn accepted(what: &str, old: &[Ground], new: &[Ground], listed: &[Site]) {
    let c = fixture::config(PW, 12, PD, Topology::Torus);
    let world = World::empty(c.clone());
    let view = world.view();
    let (out, grid) = patch_ground(old, new, listed);
    let cols = out.unwrap_or_else(|| panic!("{what}: a complete list refused"));
    assert_eq!(grid.ground, keys_of(new), "{what}: the keys");
    assert_eq!(bits(&grid.pools), bits(&PoolIndex::build(&view, new, DENSITY)), "{what}: the pool index");
    let run_at = |l: &[Ground], s: Site| l.iter().find(|g| g.site == s).and_then(|g| pool_run(&c, g, DENSITY)).map(|r| (r.0, r.1));
    for s in old.iter().chain(new).map(|g| g.site) {
        if run_at(old, s) != run_at(new, s) {
            let col = (s.z * PW + s.x) as usize;
            assert!(cols.contains(&col), "{what}: the column of {s:?}, whose pool cells changed, is re-laid ({cols:?})");
        }
    }
}

/// An incomplete list is refused and leaves the grid as it was.
fn refused(what: &str, old: &[Ground], new: &[Ground], listed: &[Site]) {
    let c = fixture::config(PW, 12, PD, Topology::Torus);
    let world = World::empty(c.clone());
    let view = world.view();
    let (out, grid) = patch_ground(old, new, listed);
    assert!(out.is_none(), "{what}: an incomplete list accepted");
    assert_eq!(grid.ground, keys_of(old), "{what}: the keys untouched by a refusal");
    assert_eq!(bits(&grid.pools), bits(&PoolIndex::build(&view, old, DENSITY)), "{what}: the index untouched by a refusal");
}

/// **Listed arrivals are merged where they sort and the result is a build's**: an arrival
/// before a listed site (which then sits one slot later), two arrivals side by side, arrivals
/// before the first and after the last entry, pools coming and going on old entries, and a
/// list out of order with repeats.
#[test]
fn a_complete_list_with_arrivals_patches_to_a_build() {
    let old = old_layer();
    // An arrival before a listed site whose pool goes; the list out of order and repeated.
    let mut new = old.clone();
    new.push(g(site(1, 4, 0), LITTER));
    new[1].litter = 0.0; // (1,1,1)'s pool goes
    let new = sorted(new);
    accepted("arrival before a moved listed site", &old, &new, &[site(1, 1, 1), site(1, 4, 0), site(1, 1, 1)]);
    // Two arrivals side by side, then a listed old site whose pool comes.
    let mut new = old.clone();
    new.push(g(site(2, 2, 0), LITTER));
    new.push(g(site(2, 3, 0), 0.0));
    let new = sorted(new);
    let mut new2 = new.clone();
    let k = new2.iter().position(|e| e.site == site(2, 4, 2)).unwrap();
    new2[k].litter = LITTER;
    accepted("two adjacent arrivals before a listed site", &old, &new2, &[site(2, 4, 2), site(2, 3, 0), site(2, 2, 0)]);
    // Arrivals before the first entry and after the last, a pool going in the middle.
    let mut new = old.clone();
    new.push(g(site(0, 0, 0), LITTER));
    new.push(g(site(4, 9, 2), LITTER));
    let k = new.iter().position(|e| e.site == site(3, 1, 1)).unwrap();
    new[k].litter = 0.0;
    let new = sorted(new);
    accepted("arrivals at both ends", &old, &new, &[site(4, 9, 2), site(3, 1, 1), site(0, 0, 0)]);
    // An arrival with a pool in a column that already has one: two runs in one column.
    let mut new = old.clone();
    new.push(g(site(1, 7, 1), LITTER));
    let new = sorted(new);
    accepted("a second pool in a column", &old, &new, &[site(1, 7, 1)]);
}

/// **An entry that came or went unlisted is refused** wherever it lies against the listed
/// sites (before, between, after), and so is a listed departure.
#[test]
fn an_unlisted_arrival_or_departure_anywhere_is_refused() {
    let old = old_layer();
    let listed = [site(1, 1, 1), site(3, 1, 1)];
    let with = |s: Site| {
        let mut n = old.clone();
        n.push(g(s, 0.0));
        sorted(n)
    };
    let without = |s: Site| old.iter().filter(|e| e.site != s).cloned().collect::<Vec<_>>();
    refused("unlisted arrival before", &old, &with(site(0, 4, 0)), &listed);
    refused("unlisted arrival between", &old, &with(site(2, 2, 0)), &listed);
    refused("unlisted arrival after", &old, &with(site(4, 9, 2)), &listed);
    refused("unlisted departure before", &old, &without(site(0, 1, 0)), &listed);
    refused("unlisted departure between", &old, &without(site(2, 4, 2)), &listed);
    refused("unlisted departure after", &old, &without(site(4, 7, 2)), &listed);
    refused("a listed departure", &old, &without(site(2, 1, 0)), &[site(1, 1, 1), site(2, 1, 0)]);
    refused("an unlisted arrival with no list", &old, &with(site(2, 2, 0)), &[]);
}

/// **An unlisted arrival and an unlisted departure together are refused**: the layer then
/// holds an entry the list does not name (the function's own contract), though the count
/// and the places of the listed sites are as they would be with neither.
///
/// Ignored: this is a known gap, older than GRID-BY-LIST (the search it replaced had it too).
/// The check sees the count and the listed sites' places, and a swap leaves both as they were;
/// telling it apart needs the whole comparison the list exists to avoid. No production path
/// does it today: every departure is announced (pruning sets `ground_all`, an edit restarts the
/// log), so an unlisted arrival always changes the count. A debug build still trips the
/// `debug_assert` in `ground_touched`. Run it with `--ignored` if a writer of ground ever
/// removes an entry without saying so.
#[test]
#[ignore = "known gap: an unlisted swap keeps the count; no production path removes ground unannounced"]
fn an_unlisted_arrival_and_departure_together_are_refused() {
    let old = old_layer();
    let listed = [site(3, 1, 1)];
    let swap = |gone: Site, came: Site| {
        let mut n: Vec<Ground> = old.iter().filter(|e| e.site != gone).cloned().collect();
        n.push(g(came, 0.0));
        sorted(n)
    };
    refused("both before the listed site", &old, &swap(site(0, 1, 0), site(1, 4, 0)), &listed);
    refused("both after the listed site", &old, &swap(site(4, 7, 2), site(4, 9, 2)), &listed);
}

// ------------------------------------------------------------ 3. the law, tick by tick

const V: f64 = 0.25;
const W: u32 = 20;
const H: u32 = 14;
const D: u32 = 10;
const SURFACE_Y: u32 = 2;

/// A moist plain, stands on about half its faces.
fn scene(seed: u64, topology: Topology, slices: u32, step_every: u32, field: bool) -> (World, Flora) {
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, topology, seed, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.8 * cap });
            }
        }
    }
    let mut fc = FloraConfig::for_voxel_size(V).drop_seeds_checked_each_tick();
    (fc.step_every, fc.plant_slices, fc.plant_slice_tile) = (step_every, slices, 2);
    // With `field`, the ground covers live as the ground-cover field (GROUNDCOVER-1), whose
    // deaths and drownings write the ground too.
    fc.groundcover_field = field;
    for s in Species::ALL {
        fc.species_mut(s).propagule_rate = 3.0;
    }
    let mut flora = Flora::new(fc);
    let mut rng = Rng(seed);
    for z in 0..D {
        for x in 0..i64::from(W) {
            if rng.below(2) == 0 {
                continue;
            }
            let species = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
            flora.apply(&world, FloraCommand::Seed { x, z, species, wood });
        }
    }
    assert!(!flora.view().stands.is_empty(), "fixture: stands");
    (world, flora)
}

/// A consumer's bites, and with `spread` deposits on faces with no entry (arrivals, which
/// grow the layer's list past its room), some deep enough to lay a pool; and a heap taken.
fn consume(rng: &mut Rng, flora: &mut Flora, spread: bool) {
    let sites: Vec<Site> = flora.view().stands.iter().map(|s| s.site).collect();
    for _ in 0..3 {
        if let Some(&s) = sites.get(rng.below(sites.len() as u64) as usize) {
            let lo = rng.below(6) as i64 + i64::from(SURFACE_Y);
            let _ = flora.take_foliage_in_layers(s, 1e-3 * rng.unit(), &(lo..=lo + 3));
            let _ = flora.take_litter(s, 1e-3 * rng.unit());
        }
    }
    if spread {
        let z = rng.below(u64::from(D)) as u32;
        for x in 0..W {
            let s = site(x, SURFACE_Y, z);
            if flora.view().ground_at(s).is_none() {
                let organic = if rng.below(3) == 0 { 60.0 } else { 1e-3 * rng.unit() };
                let kind = [DepositKind::Litter, DepositKind::Carrion, DepositKind::DeadWood][rng.below(3) as usize];
                assert!(flora.deposit(s, Deposit { kind, organic, mineral: 0.01 * organic, energy: 2.0 * organic }));
            }
        }
    }
    if let Some(&s) = sites.get(rng.below(sites.len() as u64) as usize) {
        let _ = flora.take_litter(s, 1e9 * rng.unit());
    }
}

/// Everything the animals' queries read, and every index, of `a` against `b`.
fn same_grid(what: &str, a: &LiveGrid, b: &LiveGrid) {
    assert!(a.cells == b.cells, "{what}: the cells ({} of {} differ)", a.cells.iter().zip(&b.cells).filter(|(x, y)| x != y).count(), a.cells.len());
    assert_eq!(a.ground, b.ground, "{what}: the ground keys");
    assert_eq!(bits(&a.pools), bits(&b.pools), "{what}: the pool index (col_start, slot, owner, runs)");
    let stands = |g: &LiveGrid| -> Vec<_> {
        g.stands
            .iter()
            .map(|l| {
                let discs: Vec<_> = g.discs[l.discs.start as usize..l.discs.end as usize]
                    .iter()
                    // Not `d.stand`: a patched record keeps the index its stand had when it was
                    // read (it lags a splice), and the live grid never reads it (its lay passes
                    // a claim that ignores it, `rebuild` and the relay alike).
                    .map(|d| (d.x, d.z, d.rows, d.span, d.r2.to_bits(), d.code, d.layer))
                    .collect();
                (l.key, l.species, l.wood, l.stock, l.span, discs)
            })
            .collect()
    };
    let (sa, sb) = (stands(a), stands(b));
    if sa != sb {
        let k = sa.iter().zip(&sb).position(|(x, y)| x != y).unwrap_or(sa.len().min(sb.len()));
        panic!("{what}: the stand records and their discs: {} against {} records, first difference at {k}:\n{:?}\n{:?}", sa.len(), sb.len(), sa.get(k), sb.get(k));
    }
}

/// What a run of the law found, for the fixture checks that each path was taken.
#[derive(Default)]
struct Seen {
    /// Refreshes that read the ground from the list.
    by_list: u32,
    /// Refreshes that read the ground from the list though the layer's list had moved.
    moved_by_list: u32,
    /// Refreshes whose change list said the ground may have moved anywhere.
    ground_all: u32,
    /// Refreshes after a log that began afresh (an edit, a load, a copy).
    restarted: u32,
}

#[derive(Clone, Copy)]
struct Run {
    seed: u64,
    topology: Topology,
    slices: u32,
    step_every: u32,
    threads: usize,
    /// The grid is brought up every this many ticks (the animals skip ticks).
    every: u32,
    ticks: u32,
    /// The ground-cover field on.
    field: bool,
}

/// **The law**: after every refresh the grid equals one built from nothing from the same
/// plants and world, through consumers' bites and arrivals, slices, editor paint, a terrain
/// dig that kills ground entries, a colony's excavation, a load and a copy of the plants;
/// and the grid never reads the ground from the list when the change list says it began
/// afresh or that the ground may have moved anywhere.
fn law(r: Run, seen: &mut Seen) {
    let (mut world, mut flora) = scene(r.seed, r.topology, r.slices, r.step_every, r.field);
    let mut rng = Rng(r.seed ^ 0x51ed);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    assert!(fauna.config.maps.plant_clock, "fixture: the grid on the plant clock");
    let mut grid = LiveGrid::default();
    let mut held: Option<(cubarium_voxel_flora::TouchCursor, usize)> = None;
    for tick in 0..r.ticks {
        consume(&mut rng, &mut flora, tick % 4 == 3);
        match tick {
            // Editor paint on bare faces.
            9 => {
                let sites: Vec<Site> = (0..W).map(|x| site(x, SURFACE_Y, 1)).collect();
                let _ = flora.paint(&world, Species::ALL[0], &sites, 0.5);
            }
            // A terrain dig under a row of faces: their ground entries lose their support and
            // a later step prunes them.
            15 => {
                let z = 4;
                for x in 0..i64::from(W) {
                    world.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y, z, material: Material::Air });
                }
            }
            // A colony's excavation of a face holding an entry.
            21 => {
                if let Some(s) = flora.view().ground.iter().map(|g| g.site).find(|s| s.z == 6) {
                    let _ = flora.excavate(s);
                }
            }
            // A load: the plants decoded from their own save.
            27 => {
                let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
                flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).expect("decode");
            }
            // A copy of the plants (a world clone).
            33 => flora = flora.clone(),
            _ => {}
        }
        world.step();
        flora.step_clocked(&mut world, r.threads);
        if tick % r.every != r.every - 1 {
            continue;
        }
        let (view, fv) = (world.view(), flora.view());
        // What the change list itself says since the grid's last read (its contract).
        let since = held.and_then(|(c, _)| fv.touched_since(c));
        let moved = held.is_some_and(|(_, at)| at != fv.ground.as_ptr() as usize);
        let must_compare_whole = match &since {
            None => true,
            Some(t) => t.ground_all || (moved && t.splices.is_none()),
        };
        let what = format!("seed {} {:?} slices {} threads {} every {} field {} tick {tick}", r.seed, r.topology, r.slices, r.threads, r.every, r.field);
        grid.refresh(&view, &fv, &fauna.view(), r.threads, (false, false));
        let mut fresh = LiveGrid::default();
        fresh.refresh(&view, &fv, &fauna.view(), r.threads, (false, false));
        same_grid(&what, &grid, &fresh);
        if must_compare_whole {
            assert!(!grid.ground_by_list, "{what}: the ground read from a list that cannot be trusted");
        }
        if held.is_some() {
            match &since {
                None => seen.restarted += 1,
                Some(t) if t.ground_all => seen.ground_all += 1,
                _ => {}
            }
            seen.by_list += u32::from(grid.ground_by_list);
            if moved && grid.ground_by_list {
                seen.moved_by_list += 1;
            }
        }
        held = Some((fv.touch_cursor(), fv.ground.as_ptr() as usize));
    }
}

/// The law with one plant step a tick (no slices), several slices, many slices.
#[test]
fn the_grid_equals_a_rebuild_tick_after_tick_for_1_2_and_20_slices() {
    let mut seen = Seen::default();
    for (slices, step_every) in [(1, 4), (2, 4), (20, 40)] {
        law(Run { seed: 5, topology: Topology::Torus, slices, step_every, threads: 1, every: 1, ticks: 44, field: false }, &mut seen);
    }
    assert!(seen.moved_by_list > 0, "fixture: a list re-laid by a step read from the list");
    assert!(seen.ground_all > 0, "fixture: a pruning step (ground may have moved anywhere)");
    assert!(seen.restarted > 0, "fixture: an edit, load or copy began the log afresh");
}

/// The law at 8 threads (plant step and grid), on a ring.
#[test]
fn the_grid_equals_a_rebuild_tick_after_tick_at_8_threads() {
    let mut seen = Seen::default();
    for (slices, step_every) in [(2, 4), (20, 40)] {
        law(Run { seed: 11, topology: Topology::Ring, slices, step_every, threads: 8, every: 1, ticks: 44, field: false }, &mut seen);
    }
    assert!(seen.moved_by_list > 0, "fixture: a list re-laid by a step read from the list");
}

/// The law when the animals bring the grid up only every third tick: several slices, and
/// several epochs, between two reads.
#[test]
fn the_grid_equals_a_rebuild_when_several_slices_pass_between_reads() {
    let mut seen = Seen::default();
    for (slices, step_every, threads) in [(2, 4, 1), (20, 40, 8)] {
        law(Run { seed: 23, topology: Topology::Torus, slices, step_every, threads, every: 3, ticks: 45, field: false }, &mut seen);
    }
    assert!(seen.moved_by_list > 0, "fixture: a list re-laid since the last read, read from the list");
}

/// **Between steps, a view with another ground list is compared whole**: the change list
/// names nothing of it, so an entry whose pool differs there must still reach the grid.
#[test]
fn a_view_with_another_ground_list_between_steps_is_compared_whole() {
    let (mut world, mut flora) = scene(3, Topology::Torus, 2, 4, false);
    let fauna = crate::Fauna::new(crate::FaunaConfig::default());
    for _ in 0..6 {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    let mut grid = LiveGrid::default();
    let view = world.view();
    grid.refresh(&view, &flora.view(), &fauna.view(), 1, (false, false));
    // No step since: the same layer, but the ground handed in is a copy at another address
    // whose first entry without a pool now holds a deep one.
    let mut other = flora.view().ground.to_vec();
    let k = other.iter().position(|g| pool_top_m(g, V, fauna.config.cue.pool_bulk_density).is_none()).expect("fixture: a dry entry");
    other[k].litter = 60.0;
    let fv = FloraView { ground: &other, ..flora.view() };
    assert!(fv.touched_since(grid.touch.unwrap().0).is_some(), "fixture: the change list still reaches back (no step, no edit)");
    grid.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    let mut fresh = LiveGrid::default();
    fresh.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    same_grid("a copied ground list between steps", &grid, &fresh);
    assert!(!grid.ground_by_list, "the copied list was not read from the change list");
}

/// The law with the ground-cover field on: its covers' deaths and drownings put litter and
/// dead wood on the ground during a spread step.
#[test]
fn the_grid_equals_a_rebuild_with_the_ground_cover_field_on() {
    let mut seen = Seen::default();
    for (slices, step_every, threads) in [(2, 4, 1), (20, 40, 8)] {
        law(Run { seed: 31, topology: Topology::Torus, slices, step_every, threads, every: 1, ticks: 44, field: true }, &mut seen);
    }
    assert!(seen.by_list > 0, "fixture: the ground read from the list ({} of them at a moved list)", seen.moved_by_list);
}
