use super::LiveGrid;
use super::patch_follow_grid_indep_tests::same_as_fresh;
use crate::senses::{self, CellOccupancy, Fine};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, Topology, World, fixture};
use cubarium_voxel_flora::{
    Command as FloraCommand, Flora, FloraConfig, GroundCover, Shown, Site, Species, SpeciesConfig,
};

const W: u32 = 16;
const D: u32 = 12;
const Y: u32 = 2;
const WIDE: Species = Species::Springturf;
const NARROW: Species = Species::Velvetpad;
const MEDIUM: Species = Species::Stonecushion;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: Y, z }
}

fn make_world(topology: Topology, seed: u64) -> (World, Flora) {
    let mut config = fixture::config(W, 9, D, topology);
    config.seed = seed;
    let v = config.voxel_m;
    let mut world = fixture::flat(config, Y - 1);
    for z in 0..D {
        for x in 0..W {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: Y, z, material: Material::Soil });
        }
    }
    let mut config = FloraConfig::for_voxel_size(v);
    config.groundcover_field = true;
    config.groundcover_founder_cover = 0.4;
    config.groundcover_drown_per_s = 1000.0;
    config.plant_slices = 1;
    config.step_every = 4;
    for (sp, radius) in [(WIDE, 2.0), (NARROW, 0.5), (MEDIUM, 1.5)] {
        let sc = config.species_mut(sp);
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
        sc.crown_height_m = [0.25 * v; 2];
        sc.crown_radius_m = [radius * v; 2];
        sc.graze_refuge = 0.25;
        sc.defence_per_bite = 0.0;
        sc.propagule_rate = 0.0;
    }
    (world, Flora::new(config))
}

fn seed(flora: &mut Flora, world: &World, site: Site, species: Species) {
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(world, FloraCommand::SeedOnFace { site, species, wood }), "seed {site:?} {species:?}");
}

fn clear(flora: &mut Flora, world: &World, site: Site) {
    assert!(flora.apply(world, FloraCommand::Clear { x: i64::from(site.x), z: site.z }), "clear {site:?}");
}

fn bite(flora: &mut Flora, site: Site, species: Species, amount: f64) {
    assert!(flora.take_field_foliage(site, species, amount, &(0..=8)).is_some(), "bite {site:?} {species:?}");
}

fn shown(flora: &Flora, site: Site) -> Shown {
    let fv = flora.view();
    GroundCover::shown_of(fv.config, fv.field.cell_at(site).expect("seeded face")).expect("one mat layer")
}

fn check_grid(what: &str, grid: &mut LiveGrid, world: &World, flora: &Flora, patch: bool) {
    let (view, fv) = (world.view(), flora.view());
    let fauna = Fauna::new(FaunaConfig::default());
    let mut fresh = LiveGrid::default();
    let patches = grid.patches;
    grid.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    fresh.refresh(&view, &fv, &fauna.view(), 1, (false, false));
    assert_eq!(grid.patches - patches, u64::from(patch), "{what}: exercised the intended grid path");
    same_as_fresh(what, grid, &fresh);
}

fn grid_through_field_edits(topology: Topology) {
    let (mut world, mut flora) = make_world(topology, 23);
    let mut grid = LiveGrid::default();
    let seam = site(0, 0);
    let crop = [site(4, 2), site(6, 4), site(8, 6), site(10, 8)];
    seed(&mut flora, &world, seam, WIDE);
    for s in crop {
        seed(&mut flora, &world, s, NARROW);
    }
    let wide = shown(&flora, seam);
    assert!(wide.reach2 >= 4 && wide.foliage);
    check_grid("initial field", &mut grid, &world, &flora, false);

    // Both stocks occupy the same support. The smaller disc changes neither the rows
    // nor the class, so the listed face must not re-lay any column.
    world.step();
    seed(&mut flora, &world, seam, NARROW);
    assert_eq!(flora.view().field.cell_at(seam).unwrap().stocks.len(), 2);
    assert_eq!(shown(&flora, seam), wide);
    let relaid = grid.relaid;
    check_grid("second stock", &mut grid, &world, &flora, true);
    assert_eq!(grid.relaid, relaid);

    world.step();
    clear(&mut flora, &world, seam);
    seed(&mut flora, &world, seam, NARROW);
    let small = shown(&flora, seam);
    assert_eq!((small.rows, small.foliage), (wide.rows, wide.foliage));
    assert_eq!(small.reach2, 0);
    check_grid("same-site replacement shrinks the disc", &mut grid, &world, &flora, true);

    world.step();
    for s in &crop[..2] {
        clear(&mut flora, &world, *s);
    }
    for s in &crop[2..] {
        bite(&mut flora, *s, NARROW, f64::MAX);
        assert!(!shown(&flora, *s).foliage);
    }
    for s in [site(W - 1, 0), site(0, D - 1), site(12, 6)] {
        seed(&mut flora, &world, s, MEDIUM);
    }
    check_grid("one tick of removals, bites and foundings", &mut grid, &world, &flora, true);

    // Lose one plant to the dug face and two to standing water during the same plant step.
    world.step();
    world.apply(WorldCommand::SetMaterial {
        x: i64::from(seam.x), y: seam.y, z: seam.z, material: Material::Air,
    });
    let drowning = [crop[2], crop[3]];
    for s in drowning {
        world.apply(WorldCommand::AddWater {
            x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: world.config().voxel_volume(),
        });
    }
    flora.step(&mut world);
    for s in [seam, drowning[0], drowning[1]] {
        assert!(flora.view().field.cell_at(s).is_none(), "fixture: the face {s:?} lost its stock");
    }
    check_grid("dig and drown", &mut grid, &world, &flora, true);

    world = cubarium_voxel::snapshot::decode(&world.save()).expect("world reloads");
    flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world)
        .expect("flora reloads");
    check_grid("reload", &mut grid, &world, &flora, false);
    let across = site(W - 1, 0);
    bite(&mut flora, across, MEDIUM, f64::MAX);
    check_grid("first bite after reload", &mut grid, &world, &flora, true);

    flora = flora.clone();
    check_grid("clone", &mut grid, &world, &flora, false);
    clear(&mut flora, &world, across);
    check_grid("first death after clone", &mut grid, &world, &flora, true);
}

#[test]
fn ring_field_patch_matches_fresh_through_batched_edits() {
    grid_through_field_edits(Topology::Ring);
}

#[test]
fn torus_field_patch_matches_fresh_through_batched_edits() {
    grid_through_field_edits(Topology::Torus);
}

#[test]
fn unchanged_torus_crown_reclaims_a_cleared_seam_column() {
    let (world, mut flora) = make_world(Topology::Torus, 31);
    let (near, across) = (site(0, 2), site(0, D - 1));
    seed(&mut flora, &world, near, WIDE);
    seed(&mut flora, &world, across, WIDE);
    bite(&mut flora, near, WIDE, f64::MAX);
    let mut grid = LiveGrid::default();
    check_grid("stripped field disc claims row zero first", &mut grid, &world, &flora, false);
    let hit = world.config().index(0, Y + 1, 0);
    assert_eq!(grid.cells[hit] & senses::ENV_MASK, senses::ENV_STRIPPED);

    // The dirty disc touches row zero but never wraps. The unchanged disc wraps
    // from the last row and is now the only claimant on row zero.
    clear(&mut flora, &world, near);
    check_grid("live crown from last row must reclaim row zero", &mut grid, &world, &flora, true);
    assert_eq!(grid.cells[hit] & senses::ENV_MASK, senses::ENV_FOLIAGE);
}

#[test]
fn replacement_bitten_back_to_previous_class_matches_fresh() {
    let (mut world, mut flora) = make_world(Topology::Ring, 37);
    let s = site(0, 3);
    seed(&mut flora, &world, s, WIDE);
    flora.step(&mut world);
    bite(&mut flora, s, WIDE, f64::MAX);
    let stripped = shown(&flora, s);
    assert!(!stripped.foliage);
    let mut grid = LiveGrid::default();
    check_grid("old stripped field disc", &mut grid, &world, &flora, false);

    clear(&mut flora, &world, s);
    seed(&mut flora, &world, s, WIDE);
    assert_eq!(shown(&flora, s), Shown { foliage: true, ..stripped });
    check_grid("replacement is seen before it is bitten", &mut grid, &world, &flora, true);
    bite(&mut flora, s, WIDE, f64::MAX);
    assert_eq!(shown(&flora, s), stripped);
    check_grid("replacement has been bitten to its floors", &mut grid, &world, &flora, true);
}

fn sparse_field(topology: Topology) -> (World, Flora) {
    let (mut world, mut flora) = make_world(topology, 41);
    for (x, z) in [(0, 0), (0, 1), (0, 2), (0, D - 1), (W - 1, 0), (W - 1, D - 1), (W - 2, 1), (4, 5)] {
        seed(&mut flora, &world, site(x, z), WIDE);
    }
    // The overhang makes column-z order differ from site order within a window.
    for (x, z) in [(0, 0), (W - 1, D - 1)] {
        let upper = Site { y: Y + 2, ..site(x, z) };
        world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: upper.y, z, material: Material::Soil });
        seed(&mut flora, &world, upper, MEDIUM);
    }
    (world, flora)
}

fn separation(a: u32, b: u32, period: u32, wraps: bool) -> u32 {
    let d = a.abs_diff(b);
    if wraps { d.min(period - d) } else { d }
}

#[test]
fn seam_neighbourhoods_preserve_the_whole_column_visit_order() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (world, flora) = sparse_field(topology);
        let fv = flora.view();
        let wrap = world.config().wrap();
        let reach = cubarium_voxel_flora::field_reach_span(fv.config) as u32;
        for mouths in [&[(0i64, 0u32)][..], &[(i64::from(W - 1), D - 1), (0, 0)][..]] {
            let mut want = Vec::new();
            for x in 0..W {
                let in_window = |z| mouths.iter().any(|&(cx, cz)| {
                    separation(x, cx as u32, W, true) <= reach && separation(z, cz, D, wrap.wrap_z) <= reach
                });
                // The old walk filters a whole site-ordered column once for each run of rows.
                let mut column: Vec<_> = fv.field.cells().iter().filter(|c| c.site.x == x && in_window(c.site.z)).collect();
                column.sort_unstable_by_key(|c| {
                    let first = (0..c.site.z).rev().find(|&z| !in_window(z)).map_or(0, |z| z + 1);
                    (first, c.site)
                });
                want.extend(column.into_iter().map(|c| c.site));
            }
            assert!(want.len() > 3);
            let mut got = Vec::new();
            crate::body::each_field_cell_near_in(&fv, wrap, mouths, |c, _| {
                got.push(c.site);
                true
            });
            assert_eq!(got, want, "{topology:?}, mouths {mouths:?}");
        }
    }
}

#[test]
fn patrol_reach_matches_site_order_at_exact_centres_and_seams() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (world, flora) = sparse_field(topology);
        let view = world.view();
        let fv = flora.view();
        let v = view.config.voxel_m;
        let centre = |i: u32| (f64::from(i) + 0.5) * v;
        let delta = |a: f64, b: f64, period: u32, wraps: bool| {
            let d = (a - b).abs();
            if wraps { d.min(f64::from(period) * v - d) } else { d }
        };
        let mut all: Vec<_> = fv.field.cells().iter().map(|c| c.site).collect();
        all.sort_unstable();
        for (pose, scan) in [
            ((centre(0), centre(0)), 0.0),
            ((0.0, 0.0), 0.0),
            ((centre(0), centre(0)), v),
            ((0.0, 0.0), v),
            ((centre(W - 1), centre(D - 1)), v),
            ((0.0, 0.0), f64::from(W) * v),
        ] {
            let reached = |s: &Site| {
                let dx = delta(pose.0, centre(s.x), W, true);
                let dz = delta(pose.1, centre(s.z), D, topology == Topology::Torus);
                dx * dx + dz * dz <= scan * scan
            };
            let candidates: Vec<_> = crate::hunt::field_in_reach(&fv, &view, pose, scan).iter().map(|c| c.site).collect();
            assert!(candidates.windows(2).all(|s| s[0] < s[1]));
            if scan == f64::from(W) * v {
                assert_eq!(candidates, all, "{topology:?}: all sites once for a whole-world reach");
            }
            let got: Vec<_> = candidates.into_iter().filter(reached).collect();
            let want: Vec<_> = all.iter().copied().filter(reached).collect();
            assert_eq!(got, want, "{topology:?}, pose {pose:?}, reach {scan}");
        }
    }
}

fn introduce(fauna: &mut Fauna, world: &World, at: Site) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounderOnFace {
        site: at, founder: Founder::Browser, stores: StartingStores::HUNGRY, heading_rad: 0.0,
    }));
    fauna.animals().last().expect("browser introduced").id
}

#[test]
fn the_second_observer_reads_a_shrunk_showing_in_the_same_tick() {
    let (world, mut flora) = make_world(Topology::Torus, 43);
    let (first, behind) = (site(0, 0), site(1, 0));
    seed(&mut flora, &world, first, WIDE);
    seed(&mut flora, &world, behind, WIDE);
    let edible = |flora: &Flora, at, sp| {
        let fv = flora.view();
        let cell = fv.field.cell_at(at).unwrap();
        let stock = cell.stock(sp).unwrap();
        (stock.foliage - fv.config.species(sp).graze_refuge * fv.config.species(sp).alpha * stock.wood).max(0.0)
    };
    let threshold = 0.5 * edible(&flora, behind, WIDE);
    let lower = |flora: &mut Flora, sp| {
        let amount = edible(flora, first, sp);
        let leave = (threshold * 0.25).min(amount * 0.5);
        bite(flora, first, sp, amount - leave);
        let left = edible(flora, first, sp);
        assert!(left > 0.0 && left < threshold);
    };
    lower(&mut flora, WIDE);

    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let ids = [introduce(&mut fauna, &world, site(4, 3)), introduce(&mut fauna, &world, site(5, 3))];
    let read = |flora: &Flora, id, want| {
        let fv = flora.view();
        let av = fauna.view();
        let observer = av.animals.iter().find(|a| a.id == id).unwrap();
        let phys = av.config.founder(observer.founder.unwrap());
        let emit = av.config.cue.emit_reference;
        let reference = phys.taste_reference_on(emit, view.config.voxel_m, fv.config);
        let gate = threshold / (threshold + reference);
        let occ = senses::build_occupancy(&view, &fv, &av, true, None);
        let cone = senses::FeedingCone::new(&view, &fv, &occ, phys, gate, emit);
        for z in [0, 1, 0] {
            let hit = view.config.index(1, Y + 1, z);
            assert_eq!(occ.environment(hit), Some(Fine::FoliageCrown));
            assert_eq!(cone.environment(hit), Some(want), "observer {id}, hit row {z}");
        }
    };

    // The earlier site's wide disc claims both hits, but its edible stock is below
    // the threshold. After replacement only the untouched, full crown reaches them.
    let tick = flora.tick();
    read(&flora, ids[0], Fine::StrippedCrown);
    clear(&mut flora, &world, first);
    seed(&mut flora, &world, first, NARROW);
    lower(&mut flora, NARROW);
    assert_eq!(flora.tick(), tick);
    read(&flora, ids[1], Fine::FoliageCrown);
}

#[cfg(feature = "parallel")]
#[test]
fn field_world_saves_match_each_tick_at_one_two_and_eight_workers() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    assert!(crate::par::pool_threads() >= 8);
    let workers = [1, 2, 8];
    let mut arms = workers.map(|_| {
        let (world, mut flora) = make_world(Topology::Torus, 47);
        let mut config = FaunaConfig::default();
        config.founders[Founder::Browser.index()].active = crate::Activity::Always;
        let mut fauna = Fauna::new(config);
        let teachers = fauna.config().teachers;
        for z in [0, 4, 8] {
            for x in (0..W).step_by(2) {
                let s = site(x, z);
                seed(&mut flora, &world, s, if x % 4 == 0 { WIDE } else { NARROW });
                let id = introduce(&mut fauna, &world, s);
                assert!(fauna.set_controller(id, crate::heuristic(Founder::Browser, teachers)));
            }
        }
        fauna.start_tap();
        (world, flora, fauna)
    });
    for tick in 0..=8 {
        let bytes = arms.each_ref().map(|(world, flora, fauna)| {
            [world.save(), cubarium_voxel_flora::snapshot::encode(flora), fauna.save()]
        });
        for (k, &n) in workers.iter().enumerate().skip(1) {
            for (layer, (one, other)) in ["world", "flora", "fauna"].into_iter().zip(bytes[0].iter().zip(&bytes[k])) {
                assert!(one == other, "tick {tick}: {layer} saves differ at 1 and {n} workers");
            }
        }
        if tick < 8 {
            for ((world, flora, fauna), n) in arms.iter_mut().zip(workers) {
                world.step();
                flora.step_clocked(world, n);
                fauna.step_with(world, flora, n);
            }
        }
    }
    for (_, flora, mut fauna) in arms {
        let tap = fauna.take_tap().expect("tap ran");
        assert!(fauna.animals().iter().filter(|a| tap.stream(a.id).is_some_and(|s| !s.is_empty())).count() >= 8);
        assert!(!flora.view().field.is_empty());
    }
}
