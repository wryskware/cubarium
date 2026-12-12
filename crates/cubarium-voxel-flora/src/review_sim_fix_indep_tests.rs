//! **REVIEW-SIM-FIX-TESTS (fix 1): crowns after a promotion inside a slice step**, written
//! apart from the implementer's test.
//!
//! The law (package brief): at every point inside a plant step where anything reads crowns
//! (after `prep`, while light is read, at the step's end) the crown cache and its reach index
//! equal a full rebuild ([`Flora::crowns_rebuild_diff`], the crate's oracle), whatever the step
//! did to the stand list; and so the step's results (every stand, its `light` included) are
//! what the same step gives when the crowns are rebuilt whole before its reads. The second
//! statement is the behavioural one: a stale index changes the light some receiver gets.
//!
//! Promotions are made two ways: a drowning in `prep` (the tall species drowns in 5 cm, the
//! low one and the fungus never) and a growth death (the tall species' `alive_min` raised over
//! its wood after seeding, so it starves in its growth). Each promotion site holds a tall plant
//! over a low one beneath; low receivers stand on the faces around it.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};

use crate::{Command, FaceLayer, Flora, FloraConfig, Site, Species, Stand};

const TALL: Species = Species::Bloomcrown;
const LOW: Species = Species::Springturf;
const FUNGUS: Species = Species::Glowcap;
const WIDTH: u32 = 16;
const DEPTH: u32 = 4;

/// A soil plain: bedrock at `y = 0`, soil at field capacity at `y = 1..=2`, faces at `y = 2`.
fn plain() -> World {
    let config = VoxelConfig { width: WIDTH, height: 10, depth: DEPTH, voxel_m: 0.25, seed: 5, rain_m_per_s: 0.0, topology: Topology::Ring, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = world.config().materials.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..DEPTH {
        for x in 0..i64::from(WIDTH) {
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Death {
    /// The tall plant drowns in the step's prep.
    Drown,
    /// The tall plant starves in the step's growth.
    Growth,
}

/// A case: how the tall plants die, which columns hold a promotion site (on row `z = 1`),
/// whether a fungus shares each promotion site, and the slices.
#[derive(Clone, Copy, Debug)]
struct Case {
    death: Death,
    sites: &'static [u32],
    fungus: bool,
    slices: u32,
    /// The plant beneath, promoted when the tall one dies.
    under: Species,
}

fn config(slices: u32) -> FloraConfig {
    let mut c = FloraConfig::default();
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    c.species_mut(TALL).drown_depth_m = 0.05;
    c.species_mut(LOW).drown_depth_m = 100.0;
    c.species_mut(FUNGUS).drown_depth_m = 100.0;
    c.species_mut(Species::Lanternberry).drown_depth_m = 100.0;
    c.step_every = slices.max(4);
    c.plant_slices = slices;
    c.plant_slice_tile = 2;
    c.groundcover_field = false;
    c
}

/// The scene of `case`: tall over low on each promotion site (and a fungus there when asked),
/// low receivers on every other face of rows 0..=2; crowns fresh.
fn scene(case: Case) -> (World, Flora) {
    let mut world = plain();
    let mut flora = Flora::new(config(case.slices));
    let tall_wood = flora.config.species(TALL).wood_max;
    let low_wood = flora.config.species(LOW).wood_max;
    for &x in case.sites {
        let s = face(x, 1);
        assert!(flora.apply(&world, Command::SeedOnFace { site: s, species: TALL, wood: tall_wood }), "fixture: tall at {s:?}");
        // The low plant at its full wood; a shrub at a quarter of it, so it stays under the tall crown.
        let under_wood = flora.config.species(case.under).wood_max * if case.under == LOW { 1.0 } else { 0.25 };
        assert!(flora.apply(&world, Command::SeedBeneath { site: s, species: case.under, wood: under_wood }), "fixture: {:?} beneath at {s:?}", case.under);
        if case.fungus {
            let w = flora.config.species(FUNGUS).wood_max;
            assert!(flora.apply(&world, Command::SeedOnFace { site: s, species: FUNGUS, wood: w }), "fixture: fungus at {s:?}");
        }
    }
    for z in 0..3u32 {
        for x in 0..WIDTH {
            if !(z == 1 && case.sites.contains(&x)) {
                assert!(flora.apply(&world, Command::SeedOnFace { site: face(x, z), species: LOW, wood: low_wood }));
            }
        }
    }
    for &x in case.sites {
        let on: Vec<(Species, FaceLayer)> = flora.stands.iter().filter(|st| st.site == face(x, 1)).map(|st| (st.species, st.place)).collect();
        let mut want = vec![(TALL, FaceLayer::Plant), (case.under, FaceLayer::Under)];
        if case.fungus {
            want.insert(1, (FUNGUS, FaceLayer::Fungus));
        }
        assert_eq!(on, want, "fixture: the site's stands in list order");
    }
    flora.refresh_crowns(Some(&world));
    assert_eq!(flora.crowns_rebuild_diff(&world), None, "fixture: fresh crowns");
    match case.death {
        Death::Drown => {
            let area = world.config().voxel_m * world.config().voxel_m;
            for z in 0..DEPTH {
                for x in 0..i64::from(WIDTH) {
                    world.apply(WorldCommand::AddWater { x, y: 3, z, volume_m3: area });
                }
            }
        }
        Death::Growth => {
            // Every tall plant's wood is now under its species' floor: it starves in growth.
            flora.config.species_mut(TALL).alive_min = tall_wood * 4.0;
        }
    }
    (world, flora)
}

fn talls(flora: &Flora) -> usize {
    flora.stands.iter().filter(|st| st.species == TALL).count()
}

/// One plant step, if this tick has one: `oracle` rebuilds the crowns whole after prep (the
/// reads then see a full rebuild by construction). `check` is called after prep, after the
/// reads and at the end with the stage's name.
fn step(world: &mut World, flora: &mut Flora, threads: usize, oracle: bool, check: &mut dyn FnMut(&str, &Flora, &World)) -> bool {
    let Some(mut s) = flora.begin_planned_clocked(world, threads) else { return false };
    if oracle {
        flora.refresh_crowns(Some(world));
    }
    check("after prep", flora, world);
    flora.read_planned(&mut s, world, threads);
    check("after the reads", flora, world);
    flora.plan_drink(&mut s, world, threads);
    flora.finish_planned(s, world, threads);
    flora.settle_drink(world);
    check("at the step's end", flora, world);
    true
}

/// The animals' read (`FloraView::stands_near`): for every column, the stands whose crowns
/// may reach it, against what the same read gives off crowns rebuilt whole. An index that
/// declares itself stale (`None`) is no answer the reader uses, so it is not compared.
fn near_difference(f: &Flora, w: &World) -> Option<String> {
    let mut fresh = f.clone();
    fresh.refresh_crowns(Some(w));
    let (v, r) = (f.view(), fresh.view());
    for z in 0..DEPTH {
        for x in 0..i64::from(WIDTH) {
            let Some(got) = v.stands_near(x, z, WIDTH, DEPTH).map(|i| i.collect::<Vec<u32>>()) else { continue };
            let want: Vec<u32> = r.stands_near(x, z, WIDTH, DEPTH).expect("a rebuilt index is current").collect();
            if got != want {
                return Some(format!("column ({x}, {z}): {got:?} against {want:?}"));
            }
        }
    }
    None
}

fn first_difference(a: &[Stand], b: &[Stand]) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{} stands against {}", a.len(), b.len()));
    }
    a.iter().zip(b).find(|(x, y)| x != y).map(|(x, y)| {
        format!(
            "stand {} ({:?} at {:?} {:?}): light {} against {}, wood {} against {}",
            x.id, x.species, x.site, x.place, x.light, y.light, x.wood, y.wood
        )
    })
}

/// Run `case` for three full step cycles after the first death, at `threads`: at every stage
/// of every step the crowns equal a full rebuild, and every step's stands equal those of the
/// same step with the crowns rebuilt whole before its reads (a twin cloned before the step).
/// Returns the stands at the end, and the ticks at which tall plants died.
fn run(case: Case, threads: usize) -> (Vec<Stand>, Vec<u64>) {
    let (mut world, mut flora) = scene(case);
    let before = talls(&flora);
    let mut deaths = Vec::new();
    let horizon = 4 * flora.config.step_every as usize + 8;
    let mut after_last = None;
    for tick in 0..horizon {
        world.step();
        let (mut w_twin, mut f_twin) = (world.clone(), flora.clone());
        let n = talls(&flora);
        let stepped = step(&mut world, &mut flora, threads, false, &mut |stage, f, w| {
            let diff = f.crowns_rebuild_diff(w);
            // A whole step (one slice) does not track its prep's edits: its index then
            // describes another stand count, which every reader checks (`near_column` answers
            // `None` and the reader scans). Stale but declared so is never read; the twin below
            // checks the results. A spread step's index must be current and right.
            let declared_stale = case.slices == 1 && stage != "at the step's end" && diff.as_deref() == Some("reach index dimensions or stand count differ");
            assert!(diff.is_none() || declared_stale, "{case:?}, {threads} thread(s), tick {tick}: the crowns {stage}: {diff:?}");
            if let Some(col) = near_difference(f, w) {
                panic!("{case:?}, {threads} thread(s), tick {tick}: the animals' stands_near {stage}: {col}");
            }
        });
        if !stepped {
            continue;
        }
        assert!(step(&mut w_twin, &mut f_twin, threads, true, &mut |_, _, _| {}), "the twin steps on the same tick");
        if let Some(d) = first_difference(&flora.stands.to_vec(), &f_twin.stands.to_vec()) {
            panic!("{case:?}, {threads} thread(s), tick {tick}: the step's results differ from a full rebuild before its reads: {d}");
        }
        if talls(&flora) < n {
            deaths.push(tick as u64);
            if talls(&flora) == 0 {
                after_last.get_or_insert(tick + 3 * flora.config.step_every as usize);
            }
        }
        if after_last.is_some_and(|t| tick >= t) {
            break;
        }
    }
    assert!(before > 0 && talls(&flora) == 0, "{case:?}: every tall plant died ({} of {before} left)", talls(&flora));
    for &x in case.sites {
        let on: Vec<(Species, FaceLayer)> = flora.stands.iter().filter(|st| st.site == face(x, 1)).map(|st| (st.species, st.place)).collect();
        assert_eq!(on.first(), Some(&(case.under, FaceLayer::Plant)), "{case:?}: the plant beneath rose to the face at x {x}: {on:?}");
        assert!(!on.iter().any(|p| p.1 == FaceLayer::Under), "{case:?}: nothing is left beneath at x {x}");
    }
    (flora.stands.to_vec(), deaths)
}

/// **Drowning in prep, at 1, 2 and 20 slices**: one promotion site mid-row, one at the
/// world's x seam (x 0, its crown reaching x 15), and two in one tile (x 6 and 7: two
/// promotions in one slice run in one step), with and without a fungus sharing each site
/// (its place sorts between the plant and the one beneath, so the promotion re-sorts the
/// site's stands).
#[test]
fn a_promotion_in_prep_leaves_the_crowns_a_full_rebuild_and_the_light_unchanged() {
    for slices in [1, 2, 20] {
        for fungus in [false, true] {
            for sites in [&[5u32][..], &[0], &[6, 7]] {
                run(Case { death: Death::Drown, sites, fungus, slices, under: LOW }, 1);
            }
            // A shrub beneath (a crown that reaches the receivers around it once it holds the face).
            run(Case { death: Death::Drown, sites: &[5], fungus, slices, under: Species::Lanternberry }, 1);
        }
    }
}

/// **A growth death to a promotion**, the same sites and slices: the crowns at the step's end
/// and in the next step's prep are a full rebuild's.
#[test]
fn a_promotion_after_a_growth_death_leaves_the_crowns_a_full_rebuild() {
    for slices in [1, 2, 20] {
        for fungus in [false, true] {
            for sites in [&[5u32][..], &[0], &[6, 7]] {
                run(Case { death: Death::Growth, sites, fungus, slices, under: LOW }, 1);
            }
        }
    }
}

/// **A promotion at a slice's edge**: with tiles of two columns and two slices, x 3 and x 4
/// lie in neighbouring tiles of different slices, so one slice's promotion lies beside the
/// other's stands; and the step at 8 threads gives exactly the stands it gives at 1.
#[test]
fn a_promotion_at_a_slice_edge_and_at_eight_threads_gives_the_one_thread_result() {
    for death in [Death::Drown, Death::Growth] {
        let case = Case { death, sites: &[3, 4], fungus: true, slices: 2, under: LOW };
        let (one, d1) = run(case, 1);
        let (eight, d8) = run(case, 8);
        assert_eq!(d1, d8, "{death:?}: the deaths fall on the same ticks");
        assert_eq!(first_difference(&one, &eight), None, "{death:?}: 8 threads against 1");
    }
}
