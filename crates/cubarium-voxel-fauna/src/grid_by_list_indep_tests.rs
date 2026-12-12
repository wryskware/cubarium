//! **GRID-BY-LIST, the independent pass** ([`LiveGrid`]): the occupancy grid brought up from
//! the plants' change list must equal a grid built from nothing from the same plants and
//! world, and must fall back to the whole comparison whenever the list cannot be trusted.
//! Every expectation comes from a build from nothing ([`PoolIndex::build`], a fresh
//! [`LiveGrid::refresh`]) or from the change list's own contract (`touched.rs`): never from
//! the listed path. Small worlds, explicit inputs, a fixed generator; no tuned number pinned.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, Topology, World};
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
                let kind = [DepositKind::Litter, DepositKind::Carrion, DepositKind::DeadWood][rng.below(3) as usize];
                // SIGHT-PUSH: a third of them a pile of 0.5 to 2.5 voxels, which crosses whole
                // voxels as it is eaten and decays.
                let organic = if rng.below(3) == 0 { (0.5 + 2.0 * rng.unit()) * voxel_of(flora.config(), kind) } else { 1e-3 * rng.unit() };
                assert!(flora.deposit(s, Deposit { kind, organic, mineral: 0.01 * organic, energy: 2.0 * organic }));
            }
        }
    }
    if let Some(&s) = sites.get(rng.below(sites.len() as u64) as usize) {
        let _ = flora.take_litter(s, 1e9 * rng.unit());
    }
    // SIGHT-PUSH: a bite off a pile, a part of a voxel's worth, so piles cross voxels down.
    let piles: Vec<Site> = flora.view().ground.iter().filter(|g| g.litter + g.carrion + g.dead_wood > 0.0).map(|g| g.site).collect();
    if let Some(&s) = piles.get(rng.below(piles.len() as u64) as usize) {
        let fc = flora.config().clone();
        let _ = flora.take_litter(s, 0.6 * rng.unit() * voxel_of(&fc, DepositKind::Litter));
        let _ = flora.take_carrion(s, 0.6 * rng.unit() * voxel_of(&fc, DepositKind::Carrion));
        let _ = flora.take_dead_wood(s, 0.6 * rng.unit() * voxel_of(&fc, DepositKind::DeadWood));
    }
}

/// SIGHT-PUSH: the stock of one kind that stands one voxel tall on one face.
fn voxel_of(fc: &FloraConfig, kind: DepositKind) -> f64 {
    let (kg, rho) = match kind {
        DepositKind::Litter => (fc.litter_kg_per_unit, fc.litter_bulk_density_kg_m3),
        DepositKind::Carrion => (fc.carrion_kg_per_unit, fc.carrion_bulk_density_kg_m3),
        DepositKind::DeadWood => (fc.dead_wood_kg_per_unit, fc.dead_wood_bulk_density_kg_m3),
    };
    V * V * V * rho / kg
}

/// Everything the animals' queries read, and every index, of `a` against `b`.
fn same_grid(what: &str, a: &LiveGrid, b: &LiveGrid) {
    assert!(a.cells == b.cells, "{what}: the cells ({} of {} differ)", a.cells.iter().zip(&b.cells).filter(|(x, y)| x != y).count(), a.cells.len());
    assert!(super::same_pools(a, b), "{what}: the pool runs");
    // Not `d.stand`: a patched record keeps the index its stand had when it was read (it lags
    // a splice), and the live grid never reads it. Nor its stocks (SIGHT-PUSH): what it lays.
    let (sa, sb) = (super::sight_records(a), super::sight_records(b));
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
    /// SIGHT-PUSH: refreshes whose sight list named a ground face (a pile crossing a voxel)
    /// and that read the ground from it, and those whose sight list named a stand.
    piles_pushed: u32,
    stands_pushed: u32,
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
            // SIGHT-PUSH: a flood over a strip of faces (stands drown, their remains fall).
            39 => {
                let cap = world.config().voxel_volume();
                for x in 0..i64::from(W) {
                    for z in 0..3 {
                        world.apply(WorldCommand::AddWater { x, y: SURFACE_Y + 1, z, volume_m3: 2.0 * cap });
                    }
                }
            }
            _ => {}
        }
        world.step();
        flora.step_clocked(&mut world, r.threads);
        if tick % r.every != r.every - 1 {
            continue;
        }
        let (view, fv) = (world.view(), flora.view());
        // What the change list itself says since the grid's last read (its contract). A list
        // at a new address with no spread step since is still read from the log when it is
        // the address the log recorded after its last listed ground write (SIGHT-PUSH: a
        // first deposit on a new face moves the list and is read from its push).
        let since = held.and_then(|(c, _)| fv.touched_since(c));
        // Re-lay the same ground during a logged spread step even if the
        // allocator grew the list in place. The changed address is an input
        // to this check, independent of which other tests share the process.
        let relocated;
        let fv = if seen.moved_by_list == 0
            && held.is_some_and(|(_, at)| at == fv.ground.as_ptr() as usize)
            && since.as_ref().is_some_and(|t| t.splices.is_some() && !t.ground_all)
        {
            relocated = fv.ground.to_vec();
            FloraView { ground: &relocated, ..fv }
        } else {
            fv
        };
        let moved = held.is_some_and(|(_, at)| at != fv.ground.as_ptr() as usize);
        let must_compare_whole = match &since {
            None => true,
            Some(t) => t.ground_all || (moved && t.splices.is_none() && !fv.ground_logged()),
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
            if let Some(t) = &since {
                seen.piles_pushed += u32::from(!t.sight_ground.is_empty() && grid.ground_by_list);
                seen.stands_pushed += u32::from(!t.sight_stands.is_empty());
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
    assert!(seen.piles_pushed > 0, "fixture: a pile crossing a voxel pushed and read from the push");
    assert!(seen.stands_pushed > 0, "fixture: a stand's footprint pushed");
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
    let k = other.iter().position(|g| pool_top_m(g, V, flora.view().config).is_none()).expect("fixture: a dry entry");
    other[k].litter = 3.0 * voxel_of(flora.config(), DepositKind::Litter);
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

#[path = "sight_push_law_indep_tests.rs"]
mod sight_push_law_indep;
