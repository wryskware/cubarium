//! Compare the bank's ordered checks with and without the speculative batch.

use cubarium_voxel::{Command as WorldCommand, DT, Material, Topology, World, fixture};

use crate::seeds::{check_phase, package_of, seed_bank};
use crate::spread::Active;
use crate::step::{Establish, FinishCount, establishes, finish_counts, with_test_pieces};
use crate::{ColumnIndex, Command, Flora, FloraConfig, Site, Species};

pub(super) const FLOWER: Species = Species::Bloomcrown;
pub(super) const FUNGUS: Species = Species::Glowcap;
pub(super) const TURF: Species = Species::Springturf;
const TREE: Species = Species::Umbrellafrond;

pub(super) fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

pub(super) fn floor(width: u32, depth: u32) -> World {
    let mut c = fixture::config(width, 12, depth, Topology::Torus);
    c.soil_hold_deg = 0.0;
    c.voxel_m = 0.125;
    c.seed = 37;
    let w = fixture::shaped(c, |_, y, _| if (1..=2).contains(&y) { Material::Soil } else { Material::Air });
    assert!(w.life_daylight() > 0.0);
    w
}

pub(super) fn knobs(w: &World) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(w.config().voxel_m);
    c.groundcover_field = false;
    c.seed_check_s = 2.0 * DT;
    c.sprout_after_arming = false;
    c.initial_mineral = 1.0;
    for species in Species::ALL {
        let sc = c.species_mut(species);
        sc.seed_max_age_s = 100.0;
        sc.seed_attrition_per_s = 0.0;
        sc.propagule_rate = 0.0;
        sc.establish_water_min = 0.0;
        sc.establish_saturated_max = 1.0;
        sc.establish_light_min = 0.0;
        sc.establish_light_margin = 0.0;
        sc.water_depth_min_m = 0.0;
        sc.drown_depth_m = 1.0;
        sc.rooting_depth = 1;
    }
    let fungus = c.species_mut(FUNGUS);
    fungus.substrate_required = true;
    fungus.rooting_radius = 1;
    fungus.substrate_reach_up_down = 0;
    fungus.establish_substrate_min = 0.125;
    c
}

pub(super) fn land(f: &mut Flora, at: Site, species: Species, packages: f64) {
    let sc = f.config.species(species);
    let organic = packages * package_of(sc);
    assert!(f.deposit_seeds(at, species, organic, sc.n_tissue * organic, sc.energy_density * organic));
}

pub(super) fn stand(f: &Flora, at: Site, species: Species) -> bool {
    f.stands.iter().any(|s| s.site == at && s.species == species)
}

pub(super) fn plant(f: &mut Flora, w: &World, at: Site, species: Species) {
    let wood = f.config.species(species).wood_max;
    assert!(f.apply(w, Command::SeedOnFace { site: at, species, wood }));
}

fn canopy_gate(c: &mut FloraConfig) {
    let sc = c.species_mut(FLOWER);
    sc.establish_light_margin = 1e-12;
    sc.wilt_water = 0.0;
    sc.full_water = 0.0;
}

fn verdict(f: &Flora, w: &World, at: Site, species: Species) -> Establish {
    establishes(&w.view(), &mut f.sky.clone(), &f.ground, &f.stands, &f.config, at, species, w.life_daylight())
}

/// The two corners of a diagonal across both seams, due on successive sub-ticks.
fn seam_pair(w: &World) -> (Site, Site) {
    let c = w.config();
    let diagonals = [
        (face(0, 0), face(c.width - 1, c.depth - 1)),
        (face(0, c.depth - 1), face(c.width - 1, 0)),
    ];
    diagonals.into_iter()
        .flat_map(|(a, b)| [(a, b), (b, a)])
        .find(|&(a, b)| check_phase(a, 2) == 1 && check_phase(b, 2) == 0)
        .expect("fixture needs different check phases across both seams")
}

/// A later, unaffected check proves reuse still works after the earlier sub-tick writes.
fn later_probe(f: &mut Flora, w: &World) -> Site {
    let x = w.config().width / 2;
    let z = w.config().depth / 2;
    let at = (0..4).flat_map(|i| (0..3).map(move |j| face(x + i, z - j)))
        .find(|&at| check_phase(at, 2) == 0)
        .expect("fixture needs a late check");
    land(f, at, FUNGUS, 1.0);
    at
}

fn compare(f: &Flora, w: &World, act: &Active, stale: bool, reuse: bool) -> Flora {
    let go = |threads, serial| {
        let mut f = f.clone();
        let c = w.config();
        let mut cols = crate::columns::StandColumns::for_step_reusing(f.config.column_index, &f.stands, c.width, c.depth, None);
        let before = finish_counts();
        with_test_pieces(serial, 1, || seed_bank(&mut f, w, 2, act, cols.as_mut(), threads));
        let after = finish_counts();
        (f, after[FinishCount::AheadStale as usize] - before[FinishCount::AheadStale as usize],
            after[FinishCount::AheadUsed as usize] - before[FinishCount::AheadUsed as usize])
    };
    let (plain, _, _) = go(1, true);
    let saved = crate::snapshot::encode(&plain);
    for threads in [1, 2, 8] {
        let (got, reread, used) = go(threads, false);
        assert!(crate::snapshot::encode(&got) == saved, "{threads} workers changed the bank's saved bytes");
        assert_eq!(got.sky, plain.sky, "{threads} workers changed the sky memo");
        if threads > 1 {
            assert_eq!(reread != 0, stale, "{threads} workers, stale verdicts");
            assert_eq!(used != 0, reuse, "{threads} workers, reused verdicts");
        }
    }
    plain
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn later_fungus_reads_expired_and_attrited_seed_litter_across_both_seams() {
    let w = floor(12, 8);
    let (source, receiver) = seam_pair(&w);
    for expires in [true, false] {
        let mut c = knobs(&w);
        let sc = c.species_mut(FLOWER);
        sc.establish_light_min = 2.0;
        if expires {
            sc.seed_max_age_s = 0.0;
        } else {
            sc.seed_attrition_per_s = 1e9;
        }
        let lost = package_of(sc);
        c.species_mut(FUNGUS).establish_substrate_min = lost / 2.0;
        let mut f = Flora::new(c);
        land(&mut f, source, FLOWER, 1.0);
        land(&mut f, receiver, FUNGUS, 1.0);
        let probe = later_probe(&mut f, &w);
        f.tick = 4;
        assert_eq!(verdict(&f, &w, receiver, FUNGUS), Establish::Gates);
        assert!(f.sky.is_empty());
        let plain = compare(&f, &w, &Active::all(), true, true);
        assert!(stand(&plain, receiver, FUNGUS));
        assert!(!stand(&plain, probe, FUNGUS));
        assert!(plain.sky.iter().any(|&(site, _)| site == probe));
        assert_eq!(plain.ledger.seeds_died[FLOWER.index()], 1);
    }
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn shower_draw_on_one_slice_sees_litter_from_the_first_tick_of_its_window() {
    let w = floor(12, 8);
    let act = Active::slice(crate::spread::SliceMap::new(2, 0, w.config().wrap()), 0);
    let mut c = knobs(&w);
    c.seed_check_s = 4.0 * DT;
    let period = crate::seeds::check_period(&c);
    let flower = c.species_mut(FLOWER);
    flower.establish_light_min = 2.0;
    flower.seed_max_age_s = 0.0;
    let package = package_of(flower);
    c.species_mut(FUNGUS).establish_substrate_min = package / 2.0;

    // Ticks 3 and 4 visit phases 3 and 0. Only the extra draw can reach
    // the fungus, and it needs the flower that expires after tick 3's draw.
    let (source, receiver) = (0..4).flat_map(|x| (0..7).map(move |z| (face(x, z), face(x, z + 1))))
        .find(|&(a, b)| check_phase(a, period) == 3 && matches!(check_phase(b, period), 1 | 2))
        .expect("neighbour whose regular draw falls outside the window");
    let mut base = Flora::new(c);
    land(&mut base, source, FLOWER, 1.0);
    land(&mut base, receiver, FUNGUS, 1.0);
    land(&mut base, receiver, FLOWER, 1.0); // A rain-only draw must not age this seed.
    let strip = || (4..8).flat_map(|x| (0..8).map(move |z| face(x, z)));
    for site in strip() {
        land(&mut base, site, TURF, 1.0);
    }
    base.tick = 4;
    assert_eq!(verdict(&base, &w, receiver, FUNGUS), Establish::Gates);
    for (end, flush) in [(2, false), (3, true), (4, true)] {
        let run = |threads, serial| {
            let mut f = base.clone();
            f.shower_end = Some(end);
            with_test_pieces(serial, 1, || seed_bank(&mut f, &w, 2, &act, None, threads));
            f
        };
        let plain = run(1, true);
        assert_eq!(stand(&plain, receiver, FUNGUS), flush);
        assert_eq!(plain.ledger.seeds_died[FLOWER.index()], 1);
        assert_eq!(plain.view().ground_at(receiver).unwrap().seed_organic(FLOWER), package);
        for site in strip() {
            let due = matches!(check_phase(site, period), 3 | 0);
            assert_eq!(stand(&plain, site, TURF), site.x < 6 && (flush || due), "{site:?}, end {end}");
        }
        let saved = crate::snapshot::encode(&plain);
        for threads in [1, 2, 8] {
            let got = run(threads, false);
            assert!(crate::snapshot::encode(&got) == saved, "{threads} workers, end {end}");
            assert_eq!(got.sky, plain.sky, "{threads} workers, end {end}");
        }
    }
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn expired_vine_lot_feeds_a_later_fungus() {
    let w = floor(12, 8);
    let (source, receiver) = seam_pair(&w);
    let mut c = knobs(&w);
    c.latticevine.seed_max_age_s = 0.0;
    let organic = crate::cover::vine_seed_package(&c.latticevine);
    c.species_mut(FUNGUS).establish_substrate_min = organic / 2.0;
    let mut f = Flora::new(c);
    assert!(f.deposit_vine_seeds(source, organic, 0.0, 0.0));
    land(&mut f, receiver, FUNGUS, 1.0);
    later_probe(&mut f, &w);
    f.tick = 4;
    // The first sub-tick has no stand verdict. All hits and invalidations occur after it.
    let plain = compare(&f, &w, &Active::all(), true, true);
    assert!(stand(&plain, receiver, FUNGUS));
    assert_eq!(plain.view().ground_at(source).unwrap().litter, organic);
}

#[test]
fn vine_germination_reopens_the_same_sites_mineral_gate() {
    let mut w = floor(12, 8);
    let at = face(2, 2);
    w.apply(WorldCommand::SetMaterial { x: 3, y: 3, z: 2, material: Material::Rock });
    let mut c = knobs(&w);
    c.seed_check_s = DT;
    c.initial_mineral = 0.0;
    canopy_gate(&mut c);
    let mut f = Flora::new(c);
    let organic = crate::cover::vine_seed_package(&f.config.latticevine);
    assert!(f.deposit_vine_seeds(at, organic, 10.0, 0.0));
    land(&mut f, at, FLOWER, 1.0);
    later_probe(&mut f, &w);
    f.tick = 4;
    assert_eq!(verdict(&f, &w, at, FLOWER), Establish::Canopy);
    let plain = compare(&f, &w, &Active::all(), true, true);
    assert!(stand(&plain, at, FLOWER));
    assert_eq!(plain.ledger.vine_births, 1);
}

#[test]
fn newborn_shade_reaches_the_later_check_across_the_torus_corner() {
    let w = floor(12, 8);
    let (source, receiver) = seam_pair(&w);
    for field in [false, true] {
        let mut c = knobs(&w);
        c.column_index = if field { ColumnIndex::Settle } else { ColumnIndex::Off };
        c.groundcover_field = field;
        c.groundcover_founder_cover = 1.0;
        c.light_extinction_k = 1e6;
        c.species_mut(TURF).crown_radius_m = [0.0; 2];
        canopy_gate(&mut c);
        let tree = c.species_mut(TREE);
        tree.overtop_per_check = 1.0;
        tree.overtop_covers.clear();
        tree.crown_radius_m = [1.0; 2];
        tree.crown_height_m = [1.0; 2];
        for stage in &mut tree.profile {
            stage.height_m_max = None;
        }
        let mut f = Flora::new(c);
        plant(&mut f, &w, source, TURF);
        land(&mut f, source, TREE, 1.0);
        land(&mut f, receiver, FLOWER, 1.0);
        later_probe(&mut f, &w);
        f.tick = 4;
        assert_eq!(verdict(&f, &w, receiver, FLOWER), Establish::Yes);
        let plain = compare(&f, &w, &Active::all(), true, true);
        assert!(stand(&plain, source, TREE));
        assert!(!stand(&plain, receiver, FLOWER), "fixture must receive the newborn's shade");
        assert!(plain.ledger.recruits[TREE.index()] > 0);
    }
}

#[test]
fn a_later_whole_seed_sees_shade_on_just_its_lower_tier_across_both_seams() {
    let w = floor(12, 8);
    let (source, receiver) = seam_pair(&w);
    let tier = |band, share| crate::Layer {
        kind: crate::LayerKind::Foliage, band, radius: 1.0, share, porosity: 0.0,
    };
    for (height, shaded) in [(0.49, false), (0.5, true)] {
        let mut c = knobs(&w);
        c.column_index = ColumnIndex::Settle;
        c.light_extinction_k = 1e6;
        c.productivity_scale = 1.0;
        let tree = c.species_mut(TREE);
        tree.crown_radius_m = [2.0 * w.config().voxel_m; 2];
        tree.crown_height_m = [height; 2];
        for stage in &mut tree.profile {
            stage.height_m_max = None;
            stage.layers = vec![tier([0.0, 1.0], 1.0)];
        }
        canopy_gate(&mut c);
        let flower = c.species_mut(FLOWER);
        flower.seed_max_age_s = 8.0 * DT;
        flower.seed_cohorts_max = 8;
        flower.crown_height_m = [1.0; 2];
        for stage in &mut flower.profile {
            stage.height_m_max = None;
            stage.layers = vec![tier([0.0, 0.5], 0.5), tier([0.5, 1.0], 0.5)];
        }
        // Equal foliage in each tier. At equal lower tops only the upper half
        // gets light, so the cover ratio drops from 1 to 2/3.
        flower.propagule_split = [0.5, 0.5, 0.0];
        flower.alpha = 1.0;
        flower.maintenance = 1.0;
        flower.assimilation = 1.0;
        flower.senescence = 0.0;
        flower.nutrient_half = 0.0;
        flower.light_half = 1.0;
        flower.establish_light_margin = 0.8;
        let package = package_of(flower);
        let mut f = Flora::new(c);
        land(&mut f, receiver, FLOWER, 0.25);
        f.tick = 1;
        land(&mut f, receiver, FLOWER, 1.0);
        land(&mut f, source, TREE, 1.0);
        f.tick = 4;
        assert_eq!(f.view().ground_at(receiver).unwrap().seeds.len(), 2);
        assert_eq!(verdict(&f, &w, receiver, FLOWER), Establish::Yes);
        let plain = compare(&f, &w, &Active::all(), true, true);
        assert!(stand(&plain, source, TREE));
        assert_eq!(stand(&plain, receiver, FLOWER), !shaded);
        assert_eq!(plain.ledger.canopy_refused[FLOWER.index()], u64::from(shaded));
        let v = plain.view();
        let g = v.ground_at(receiver).unwrap();
        assert_eq!(g.litter, 0.25 * package);
        assert_eq!(g.seed_organic(FLOWER), if shaded { package } else { 0.0 });
        assert!((v.organic() - v.ledger.expected_organic()).abs() < 1e-9);
        assert!((v.mineral() - v.ledger.expected_mineral()).abs() < 1e-9);
        assert!((v.energy() - v.ledger.expected_energy()).abs() < 1e-9);
    }
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn replacing_a_cover_reopens_the_shade_gate_and_feeds_a_fungus() {
    let w = floor(12, 8);
    let (source, receiver) = seam_pair(&w);
    let mut c = knobs(&w);
    c.light_extinction_k = 1e6;
    canopy_gate(&mut c);
    let tree = c.species_mut(TREE);
    tree.ground_cover = true;
    tree.falls = false;
    tree.crown_radius_m = [1.0; 2];
    tree.crown_height_m = [1.0; 2];
    let turf = c.species_mut(TURF);
    turf.crown_radius_m = [0.0; 2];
    turf.overtop_per_check = 1.0;
    turf.overtop_covers.clear();
    let mut f = Flora::new(c);
    plant(&mut f, &w, source, TREE);
    land(&mut f, source, TURF, 1.0);
    land(&mut f, receiver, FLOWER, 1.0);
    land(&mut f, receiver, FUNGUS, 1.0);
    later_probe(&mut f, &w);
    f.tick = 4;
    assert_eq!(verdict(&f, &w, receiver, FLOWER), Establish::Canopy);
    assert_eq!(verdict(&f, &w, receiver, FUNGUS), Establish::Gates);
    let plain = compare(&f, &w, &Active::all(), true, true);
    assert!(stand(&plain, receiver, FLOWER));
    assert!(stand(&plain, receiver, FUNGUS));
    assert_eq!(plain.ledger.overtopped[TREE.index()], 1);
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn a_cover_tree_fall_discards_verdicts_beyond_the_root_column() {
    let w = floor(12, 8);
    let (source, _) = seam_pair(&w);
    let mut c = knobs(&w);
    let tree = c.species_mut(TREE);
    tree.ground_cover = true;
    tree.falls = true;
    tree.crown_radius_m = [0.625; 2];
    let turf = c.species_mut(TURF);
    turf.crown_radius_m = [0.0; 2];
    turf.overtop_per_check = 1.0;
    turf.overtop_covers.clear();
    c.species_mut(FUNGUS).rooting_radius = 0;
    let mut f = Flora::in_world(&w, c);
    plant(&mut f, &w, source, TREE);
    let line = crate::step::fall_line(&f.config, &w.view(), &f.stands[0]);
    let shares = line.iter().map(|&(_, shares)| shares).sum::<usize>();
    f.config.species_mut(FUNGUS).establish_substrate_min = f.stands[0].wood / (2 * shares) as f64;
    let target = line.iter().map(|&(at, _)| at)
        .find(|&at| check_phase(at, 2) == 0
            && (w.config().wrap().dx(i64::from(at.x), i64::from(source.x)).abs() > 1
                || w.config().wrap().dz(i64::from(at.z), i64::from(source.z)).abs() > 1))
        .expect("fixture: a log share must land on a later check");
    // Provision the line so no insertion reorders the pre-existing due indices.
    for &(at, _) in &line {
        crate::step::provisioned_slot(&f.config, &mut f.ground, at, &mut f.ledger);
    }
    land(&mut f, source, TURF, 1.0);
    land(&mut f, target, FUNGUS, 1.0);
    f.tick = 4;
    assert_eq!(verdict(&f, &w, target, FUNGUS), Establish::Gates);
    let plain = compare(&f, &w, &Active::all(), false, true);
    assert_eq!(plain.ledger.overtopped[TREE.index()], 1);
    assert!(plain.view().ground_at(target).unwrap().dead_wood > 0.0);
    assert!(stand(&plain, target, FUNGUS), "fixture: {:?}", verdict(&plain, &w, target, FUNGUS));
}

fn bank_after_cover_fall(max_age_s: f64) -> (World, Flora, Site) {
    let w = floor(12, 8);
    let source = face(w.config().width - 1, w.config().depth - 1);
    let mut c = knobs(&w);
    let tree = c.species_mut(TREE);
    tree.ground_cover = true;
    tree.falls = true;
    tree.crown_radius_m = [0.625; 2];
    let turf = c.species_mut(TURF);
    turf.ground_cover = true;
    turf.overtop_per_check = 1.0;
    turf.overtop_covers = vec![TREE]; // The second seed cannot replace the first.
    turf.seed_max_age_s = max_age_s;
    let mut f = Flora::new(c);
    plant(&mut f, &w, source, TREE);
    land(&mut f, source, TURF, 2.0);
    assert_eq!(f.ground.len(), 1);
    f.tick = 2;
    seed_bank(&mut f, &w, 2, &Active::all(), None, 1);
    assert_eq!(f.ledger.overtopped[TREE.index()], 1);
    assert!(stand(&f, source, TURF));
    assert!(f.ground.iter().any(|g| g.site < source && g.dead_wood > 0.0));
    (w, f, source)
}

#[test]
fn cover_fall_ages_the_unspent_seed_at_the_original_site() {
    let (_, f, source) = bank_after_cover_fall(0.0);
    assert_eq!(f.ledger.seeds_died[TURF.index()], 1);
    assert!(f.view().ground_at(source).unwrap().seeds.is_empty());
}

#[test]
fn cover_fall_keeps_the_unspent_seed_due_next_period() {
    let (w, mut f, source) = bank_after_cover_fall(2.0 * DT);
    assert_eq!(f.view().ground_at(source).unwrap().seed_organic(TURF), package_of(f.config.species(TURF)));
    f.tick = 4;
    seed_bank(&mut f, &w, 2, &Active::all(), None, 1);
    assert_eq!(f.ledger.seeds_died[TURF.index()], 1);
    assert!(f.view().ground_at(source).unwrap().seeds.is_empty());
}
