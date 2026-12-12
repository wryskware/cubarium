//! **PLANT-SLICES, independent pass: the column index carried between slice steps.**
//!
//! A spread plant step keeps its column index from one slice's tick to the next and repairs
//! it only in the slabs of `x` that edits touched; anything that edits the stand list outside
//! a plant step (a command, a load, a whole step) must make the next slice build it whole.
//! What must hold, whatever the mechanism:
//! - the plants are those of a run with `column_index = off` (births and deaths included);
//! - at every slice step's start, the index describes the stand list: each slab `x` is the
//!   run of the list with `site.x == x`, each column `(x, z)` the stands with that site's
//!   column, ascending. Checked here by brute force over the list ([`index_matches`]), not
//!   by the crate's own fresh-build check;
//! - the slice's own stands are those whose column the slice map gives to the slice (the
//!   pass over the whole list the index replaced, written out here).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};

use crate::columns::StandColumns;
use crate::spread::{Active, SliceMap, SpreadWork, StandEdits, take_spread_work};
use crate::{ColumnIndex, Command, Flora, FloraConfig, Site, Species, Stand};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
/// A small clock: four ticks, four slices (one slice a tick), tiles two columns square.
const E: u32 = 4;
const S: u32 = 4;
const TILE: u32 = 2;
const VOXEL_M: f64 = 0.25;

// ------------------------------------------------------------------ the brute-force oracle

/// The index against the list itself: slab `x` is the indices with `site.x == x`, column
/// `(x, z)` those with `site == (x, *, z)`, ascending; every stand filed (the slabs cover the
/// list).
fn index_matches(cols: &StandColumns, stands: &[Stand], width: u32, depth: u32) -> Result<(), String> {
    let mut filed = 0;
    for x in 0..width {
        let want: Vec<usize> = (0..stands.len()).filter(|&i| stands[i].site.x == x).collect();
        let got: Vec<usize> = cols.slab(x).collect();
        if got != want {
            return Err(format!("slab {x}: the index has {got:?}, the list {want:?}"));
        }
        filed += got.len();
        for z in 0..depth {
            let want_col: Vec<usize> = want.iter().copied().filter(|&i| stands[i].site.z == z).collect();
            let got_col: Vec<usize> = cols.column(x, z).collect();
            if got_col != want_col {
                return Err(format!("column ({x}, {z}): the index has {got_col:?}, the list {want_col:?}"));
            }
        }
    }
    if filed != stands.len() {
        return Err(format!("{filed} stands filed of {}", stands.len()));
    }
    Ok(())
}

/// Slice `k`'s stands by a pass over the list: those whose column the map gives to `k`.
fn members_by_pass(stands: &[Stand], map: &SliceMap, k: u32) -> Vec<u32> {
    (0..stands.len()).filter(|&i| map.slice_of(stands[i].site.x, stands[i].site.z) == k).map(|i| i as u32).collect()
}

// ------------------------------------------------------------------------------ fixtures

/// A soil plain `width × depth`: bedrock at `y = 0`, wet soil at `y = 1..=2`, support faces
/// at `y = 2` under open sky; no rain.
fn plain(width: u32, depth: u32, topology: Topology) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: VOXEL_M, seed: 11, rain_m_per_s: 0.0, topology, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = world.config().materials.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2u32 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// Nothing reproduces and no seed dies, unless a test turns it on; spread over the small
/// clock in tiles; the column index `mode`.
fn quiet(mode: ColumnIndex) -> FloraConfig {
    let mut c = FloraConfig::default();
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    c.step_every = E;
    c.plant_slices = S;
    c.plant_slice_tile = TILE;
    c.column_index = mode;
    c.groundcover_field = false;
    c
}

/// [`quiet`] where springturf multiplies fast by runners of one column and may root through
/// velvetpad (a birth that removes a stand in the same step).
fn runners(mode: ColumnIndex) -> FloraConfig {
    let mut c = quiet(mode);
    let t = &mut c.springturf;
    t.propagule_rate = 0.05;
    t.clonal_share = 1.0;
    t.runner_reach = 1;
    t.runners_overtop = true;
    t.overtop_covers = vec![PAD];
    c
}

fn plant(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species) {
    let wood = flora.config.species(species).wood_max;
    assert!(flora.apply(world, Command::SeedOnFace { site: face(x, z), species, wood }), "{species:?} planted at ({x}, {z})");
}

/// Turf founders on a sparse lattice and velvetpad on another, so runners find both empty
/// faces and pads; `width` not a multiple of the tile (the last tile is narrower).
fn runner_plain(mode: ColumnIndex) -> (Flora, World) {
    let world = plain(23, 6, Topology::Ring);
    let mut flora = Flora::new(runners(mode));
    for x in (0..23).step_by(5) {
        for z in [0u32, 3] {
            plant(&mut flora, &world, x, z, TURF);
        }
    }
    for x in (2..23).step_by(6) {
        plant(&mut flora, &world, x, 1, PAD);
        plant(&mut flora, &world, x, 4, PAD);
    }
    (flora, world)
}

// ------------------------------------------------------------------------- the stepping

/// What a slice step's start showed.
#[derive(Default, Debug)]
struct Probe {
    /// Slice steps whose start was checked against the list (prep edited nothing).
    checked: usize,
    /// Slice steps that began from the carried index (no whole build), and that built it.
    carried: usize,
    built: usize,
}

/// One world tick, then the plant clock's tick through the planned route (begin, reads,
/// drink, finish, settle). On a slice step, when `probe` is given, the index the step began
/// from and the slice's stands are checked against the list, provided the step's prep left
/// the list as it was (the index then describes the list now). The work counts of the step's
/// start, `None` on a tick that stepped no slice.
fn tick(flora: &mut Flora, world: &mut World, probe: Option<&mut Probe>) -> Option<SpreadWork> {
    world.step();
    let before = flora.stands.to_vec();
    take_spread_work();
    let mut step = flora.begin_planned_clocked(world, 1)?;
    let work = take_spread_work();
    let sliced = flora.spread_edits.is_some();
    if let (Some(p), true) = (probe, sliced) {
        if work.column_builds == 0 {
            p.carried += 1;
        } else {
            p.built += 1;
        }
        if flora.stands.view() == before {
            let (w, d) = (world.config().width, world.config().depth);
            let cols = flora.column_scratch.as_ref().expect("an index mode keeps the step's index");
            if let Err(e) = index_matches(cols, &before, w, d) {
                panic!("tick {}: the index a slice step began from is not the list's: {e}", world.tick());
            }
            let k = crate::spread::due(world.tick(), E, S).expect("a slice step's tick is a slice's");
            let map = flora.spread_map.as_ref().expect("a slice step has its map");
            let want = members_by_pass(&before, map, k);
            assert_eq!(flora.spread_edits.as_ref().expect("sliced").mine, want, "tick {}: slice {k}'s stands", world.tick());
            p.checked += 1;
        }
    }
    flora.read_planned(&mut step, world, 1);
    flora.plan_drink(&mut step, world, 1);
    flora.finish_planned(step, world, 1);
    flora.settle_drink(world);
    Some(work)
}

/// Two layers and their worlds, one with the index and one without, stepped alike.
struct Pair {
    on: Flora,
    on_world: World,
    off: Flora,
    off_world: World,
    probe: Probe,
}

impl Pair {
    fn new(make: impl Fn(ColumnIndex) -> (Flora, World)) -> Pair {
        let (on, on_world) = make(ColumnIndex::Index);
        let (off, off_world) = make(ColumnIndex::Off);
        assert_eq!(on.stands, off.stands, "fixture: the arms start alike");
        Pair { on, on_world, off, off_world, probe: Probe::default() }
    }

    /// One tick of both; the plants must stay alike. The indexed arm's start work.
    fn tick(&mut self, what: &str) -> Option<SpreadWork> {
        let work = tick(&mut self.on, &mut self.on_world, Some(&mut self.probe));
        tick(&mut self.off, &mut self.off_world, None);
        assert_eq!(self.on.stands, self.off.stands, "{what}, tick {}: the index changed what happened", self.on_world.tick());
        work
    }

    /// Ticks until the next slice step; its start work.
    fn next_slice(&mut self, what: &str) -> SpreadWork {
        for _ in 0..E {
            if let Some(w) = self.tick(what) {
                return w;
            }
        }
        panic!("{what}: no slice step within a clock");
    }

    /// The same edit on both arms.
    fn both(&mut self, f: impl Fn(&mut Flora, &mut World)) {
        f(&mut self.on, &mut self.on_world);
        f(&mut self.off, &mut self.off_world);
    }
}

// ---------------------------------------------------------------------------------- tests

/// **Births (and the displacements and deaths beside them) through real slice steps end with
/// exactly the stands of a run without the index**, every slice step after the first begins
/// from the carried index (no whole build), and every checked start finds its slice's stands
/// and an index that is the list's. Fixture: springturf runners of one column at
/// `propagule_rate = 0.05`, `clonal_share = 1`, through velvetpad; everything else quiet.
#[test]
fn births_through_slice_steps_end_as_without_the_index() {
    let mut pair = Pair::new(runner_plain);
    let founders = pair.on.stands.len();
    let mut ever_gone = 0usize;
    for _ in 0..40 * E {
        let before: Vec<u64> = pair.on.stands.iter().map(|s| s.id).collect();
        pair.tick("runners");
        ever_gone += before.iter().filter(|id| !pair.on.stands.iter().any(|s| s.id == **id)).count();
    }
    let l = pair.on.view().ledger.clone();
    eprintln!(
        "births fixture: {founders} founders -> {} stands, {} runner births, {} pads overtopped, {ever_gone} removed, probe {:?}",
        pair.on.stands.len(),
        l.clonal_births[TURF.index()],
        l.overtopped[PAD.index()],
        pair.probe
    );
    assert!(l.clonal_births[TURF.index()] >= 5, "fixture: runners were born in slice steps ({})", l.clonal_births[TURF.index()]);
    assert!(ever_gone >= 1, "fixture: some stand was removed in a slice step");
    assert_eq!(pair.probe.built, 1, "only the first slice step builds the index whole");
    assert!(pair.probe.carried >= 30 * S as usize, "the index was carried: {:?}", pair.probe);
    assert!(pair.probe.checked >= 30 * S as usize, "starts checked: {:?}", pair.probe);
}

/// **The carry is refused when the list was edited outside the plant step**: after a command
/// that adds a stand, one that clears one, a save and load, and a whole (unclocked) step, the
/// next slice step builds its index whole; and after each (and after a clone, stepped on its
/// own and edited on its own) the next slice's start finds its own stands and an index that
/// is the list's, and the plants stay those of a run without the index.
#[test]
fn the_carry_is_refused_after_outside_edits_loads_and_whole_steps() {
    let mut pair = Pair::new(runner_plain);
    for _ in 0..3 * E {
        pair.tick("warm-up");
    }
    // A command that adds a stand between ticks, on a face no runner has reached.
    pair.both(|f, w| {
        let x = (0..23).find(|&x| f.stands_at(face(x, 5)).is_empty()).expect("a free face in row 5");
        plant(f, w, x, 5, PAD);
    });
    assert!(pair.next_slice("after a seed command").column_builds == 1, "a command: the next slice builds its index whole");
    for _ in 0..E {
        pair.tick("after a seed command");
    }
    // A command that clears a stand.
    pair.both(|f, w| {
        let s = f.stands[f.stands.len() / 2].site;
        assert!(f.apply(w, Command::Clear { x: i64::from(s.x), z: s.z }), "cleared ({}, {})", s.x, s.z);
    });
    assert!(pair.next_slice("after a clear command").column_builds == 1, "a clear: the next slice builds its index whole");
    for _ in 0..E {
        pair.tick("after a clear command");
    }
    // A save and a load.
    pair.both(|f, w| {
        *f = crate::snapshot::decode_in_world(&crate::snapshot::encode(f), w).expect("the save loads");
    });
    assert!(pair.next_slice("after a load").column_builds == 1, "a load: the next slice builds its index whole");
    for _ in 0..E {
        pair.tick("after a load");
    }
    // A whole step between slice steps.
    pair.both(|f, w| f.step(w));
    assert!(pair.next_slice("after a whole step").column_builds == 1, "a whole step: the next slice builds its index whole");
    for _ in 0..2 * E {
        pair.tick("after a whole step");
    }
    // A clone, stepped and edited on its own; the original goes on unedited.
    let mut twin = Pair {
        on: pair.on.clone(),
        on_world: pair.on_world.clone(),
        off: pair.off.clone(),
        off_world: pair.off_world.clone(),
        probe: Probe::default(),
    };
    twin.both(|f, w| {
        let s = f.stands[0].site;
        assert!(f.apply(w, Command::Clear { x: i64::from(s.x), z: s.z }));
    });
    for _ in 0..2 * E {
        twin.tick("the clone, edited");
        pair.tick("the original beside its clone");
    }
    assert!(twin.probe.checked >= 1 && pair.probe.checked >= 1, "starts checked after the clone");
    assert_ne!(twin.on.stands, pair.on.stands, "fixture: the clone's edit made it differ");
}

/// **The token cannot be fooled by an outside edit that keeps the list's length**: a stand
/// cleared in one column and one seeded in another between two slice steps, and a stand moved
/// to another column ([`Flora::move_stand`]). The next slice builds its index whole, and its
/// start finds its own stands and an index that is the list's (if the carry were taken, the
/// slab the new stand landed in would be missing it).
#[test]
fn an_outside_edit_that_keeps_the_length_is_not_carried() {
    let mut pair = Pair::new(runner_plain);
    for _ in 0..2 * E {
        pair.tick("warm-up");
    }
    // One out, one in, in columns far apart.
    pair.both(|f, w| {
        let n = f.stands.len();
        let gone = f.stands[0].site;
        assert!(f.apply(w, Command::Clear { x: i64::from(gone.x), z: gone.z }));
        let x = (12..23).rev().find(|&x| f.stands_at(face(x, 5)).is_empty()).expect("a free face");
        plant(f, w, x, 5, PAD);
        assert_eq!(f.stands.len(), n, "fixture: the list's length is unchanged");
    });
    assert_eq!(pair.next_slice("after one out, one in").column_builds, 1, "the next slice builds its index whole");
    for _ in 0..E {
        pair.tick("after one out, one in");
    }
    // A stand moved to another column.
    pair.both(|f, w| {
        let n = f.stands.len();
        let s = f.stands[f.stands.len() - 1];
        let to = (0..12).find(|&x| f.stands_at(face(x, 2)).is_empty() && x != s.site.x).map(|x| face(x, 2)).expect("a free face");
        f.move_stand(w, s.id, to).expect("the move is allowed");
        assert_eq!(f.stands.len(), n, "fixture: a move keeps the length");
    });
    assert_eq!(pair.next_slice("after a move").column_builds, 1, "the next slice builds its index whole");
    for _ in 0..E {
        pair.tick("after a move");
    }
    assert!(pair.probe.checked >= 2 * S as usize, "starts checked: {:?}", pair.probe);
}

/// **Removals at the edges through real slice steps, on a torus**: the list's first stand
/// (`x = 0, z = 0`), its last (`x = W - 1, z = D - 1`), and the only stand of slab 11, whose
/// neighbours in the list sit in slabs 4 and 18, lose their support face (the soil under them
/// dug out) and are pruned on their slices' steps. The plants stay those of a run without the
/// index, and the later slice steps' starts find the list's index.
#[test]
fn removals_at_the_edges_through_slice_steps_keep_the_index_the_lists() {
    let (w, d) = (24u32, 4u32);
    let make = |mode| {
        let world = plain(w, d, Topology::Torus);
        let mut flora = Flora::new(quiet(mode));
        for &(x, z) in &[(0, 0), (0, 2), (4, 1), (4, 3), (11, 2), (18, 0), (18, 3), (23, 1), (23, 3)] {
            plant(&mut flora, &world, x, z, TURF);
        }
        (flora, world)
    };
    let mut pair = Pair::new(make);
    for _ in 0..2 * E {
        pair.tick("warm-up");
    }
    let targets = [face(0, 0), face(11, 2), face(w - 1, d - 1)];
    pair.both(|f, w| {
        assert_eq!(f.stands[0].site, face(0, 0), "fixture: the first stand");
        assert_eq!(f.stands[f.stands.len() - 1].site, face(23, 3), "fixture: the last stand");
        for s in targets {
            w.apply(WorldCommand::SetMaterial { x: i64::from(s.x), y: s.y, z: s.z, material: Material::Air });
        }
    });
    let checked = pair.probe.checked;
    for _ in 0..3 * E {
        pair.tick("edge removals");
    }
    for s in targets {
        assert!(pair.on.stands_at(s).is_empty(), "fixture: the stand at {s:?} was pruned");
    }
    assert_eq!(pair.on.stands.len(), 6, "fixture: the other six stand");
    assert!(pair.probe.checked >= checked + 2 * S as usize, "starts checked after the removals: {:?}", pair.probe);
    assert_eq!(pair.probe.built, 1, "the removals were carried, not rebuilt");
}

// --------------------------------------------------------------- the repair, edge by edge

/// A springturf stand on each site, the list sorted as the layer keeps it.
fn list_of(config: &FloraConfig, sites: &[(u32, u32)]) -> Vec<Stand> {
    let mut list: Vec<Stand> = sites.iter().map(|&(x, z)| crate::seeds::newborn_stand(config, face(x, z), TURF)).collect();
    list.sort_by_key(|s| config.stand_key(s));
    list
}

/// Remove the stands on `gone` (and insert newborns on `born`) as a spread step records it,
/// repair the index from the recorded slabs, and check it and every slice's stands against
/// the list.
fn edit_and_check(case: &str, width: u32, depth: u32, wrap_z: bool, sites: &[(u32, u32)], gone: &[(u32, u32)], born: &[(u32, u32)]) {
    let config = FloraConfig::default();
    let mut list = list_of(&config, sites);
    let mut store = crate::StandStore::from(list.clone());
    let mut cols = StandColumns::build(&store, width, depth).expect("in the world");
    index_matches(&cols, &list, width, depth).unwrap_or_else(|e| panic!("{case}: a fresh build is the list's: {e}"));
    let wrap = cubarium_voxel::Wrap { width, depth, wrap_z };
    let map = SliceMap::new(S, TILE, wrap);
    let act = Active::slice(map.clone(), 0);
    let mut edits = StandEdits::with_mine(&act, &store, members_by_pass(&list, &map, 0));
    let mut at: Vec<usize> = gone.iter().map(|&(x, z)| list.iter().position(|s| s.site == face(x, z)).expect("a listed stand")).collect();
    at.sort_unstable();
    store.remove_at(&at);
    edits.removed(&store, &at);
    for &i in at.iter().rev() {
        list.remove(i);
    }
    if !born.is_empty() {
        let newborn: Vec<Stand> = born.iter().map(|&(x, z)| crate::seeds::newborn_stand(&config, face(x, z), TURF)).collect();
        list.extend_from_slice(&newborn);
        list.sort_by_key(|s| config.stand_key(s));
        let at = crate::step::insert_sorted_at(&config, &mut store, newborn);
        edits.inserted(&store, &at);
    }
    assert_eq!(list.len(), sites.len() - gone.len() + born.len(), "{case}: fixture");
    assert_eq!(store.view(), list, "{case}: edited stands in rank order");
    cols.repair_ranges(&store, &mut edits.dirty);
    index_matches(&cols, &list, width, depth).unwrap_or_else(|e| panic!("{case}: the repaired index: {e}"));
    for k in 0..S {
        assert_eq!(cols.members(&map, k), members_by_pass(&list, &map, k), "{case}: slice {k}'s stands");
    }
}

/// **The repair from the recorded slabs at the edges of the list and the world**, each case
/// worked by hand and checked by brute force: the first stand, the last, both at once (the
/// ring's seam: `x = 0` and `x = W - 1` are neighbours on the ring but the list's two ends),
/// the only stand in a slab, a lone stand whose neighbours in the list sit in far-apart slabs,
/// every stand, a world one slab wide, a removal beside a birth into a slab that was empty,
/// and a torus whose tiles straddle the `z` seam.
#[test]
fn the_repair_at_the_edges_is_the_lists_index() {
    let (w, d) = (12u32, 4u32);
    let many = [(0, 0), (0, 3), (1, 1), (5, 2), (10, 0), (10, 3), (11, 0), (11, 3)];
    edit_and_check("the first stand", w, d, false, &many, &[(0, 0)], &[]);
    edit_and_check("the last stand", w, d, false, &many, &[(11, 3)], &[]);
    edit_and_check("the first and the last at once", w, d, false, &many, &[(0, 0), (11, 3)], &[]);
    edit_and_check("a slab's whole first and last slabs", w, d, false, &many, &[(0, 0), (0, 3), (11, 0), (11, 3)], &[]);
    edit_and_check("the only stand in its slab, neighbours in slabs 1 and 10", w, d, false, &many, &[(5, 2)], &[]);
    edit_and_check("every stand", w, d, false, &many, &many, &[]);
    edit_and_check("a removal beside a birth into an empty slab", w, d, false, &many, &[(5, 2)], &[(7, 1), (11, 2)]);
    edit_and_check("the only stand of the world", w, d, false, &[(6, 1)], &[(6, 1)], &[]);
    let slab = [(0, 0), (0, 2), (0, 3), (0, 5), (0, 7)];
    edit_and_check("one slab wide: the middle", 1, 8, false, &slab, &[(0, 3)], &[]);
    edit_and_check("one slab wide: the ends", 1, 8, false, &slab, &[(0, 0), (0, 7)], &[(0, 4)]);
    edit_and_check("one slab wide: all", 1, 8, true, &slab, &slab, &[]);
    edit_and_check("a torus, the z seam", w, 5, true, &[(3, 0), (3, 4), (4, 4), (9, 0)], &[(3, 4), (9, 0)], &[(4, 0)]);
}

#[test]
fn a_batch_of_births_preserves_every_stand_and_reports_its_final_slots() {
    let config = FloraConfig::default();
    let mut expected = list_of(&config, &[(2, 0), (5, 0), (9, 0)]);
    let mut births = list_of(&config, &[(1, 0), (3, 0), (4, 0), (10, 0)]);
    births.reverse();
    let mut stands = crate::StandStore::from(expected.clone());
    expected.extend_from_slice(&births);
    expected.sort_by_key(|s| config.stand_key(s));
    assert_eq!(crate::step::insert_sorted_at(&config, &mut stands, births), [0, 2, 3, 6]);
    assert_eq!(stands.view(), expected);
}
