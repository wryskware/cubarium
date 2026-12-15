//! Small fixtures that expose order-dependent writes during the plant finish.

use std::collections::BTreeSet;

use cubarium_voxel::{Command as WorldCommand, DT, Material, World};

use crate::par_finish_bank_indep_tests::{FLOWER, FUNGUS, TURF, face, floor, knobs, land, plant};
use crate::spread::{Active, SliceMap};
use crate::step::{Climate, FinishCount, finish_counts, provisioned_slot, with_test_pieces};
use crate::{Command, Dispersal, Face, FaceDir, Flora, Site, Species, VineSeed};

const TREE: Species = Species::Umbrellafrond;

fn set(w: &mut World, at: Site, material: Material) {
    w.apply(WorldCommand::SetMaterial { x: i64::from(at.x), y: at.y, z: at.z, material });
}

fn water(w: &mut World, at: Site) {
    let volume_m3 = w.config().voxel_volume();
    w.apply(WorldCommand::AddWater { x: i64::from(at.x), y: at.y + 1, z: at.z, volume_m3 });
}

fn ground(f: &mut Flora, at: Site) -> &mut crate::Ground {
    let k = provisioned_slot(&f.config, &mut f.ground, at, &mut f.ledger);
    &mut f.ground[k]
}

fn same_saved(a: &Flora, b: &Flora, label: impl std::fmt::Display) {
    assert!(crate::snapshot::encode(a) == crate::snapshot::encode(b), "{label}: different saved flora");
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn dark_spore_donors_keep_their_draw_order_through_losses_and_shared_landings() {
    let mut w = floor(12, 8);
    for x in 6..12 {
        for z in 0..8 {
            set(&mut w, Site { x, y: 5, z }, Material::Rock);
        }
    }
    let mut c = knobs(&w);
    let sc = c.species_mut(FUNGUS);
    sc.dispersal = Dispersal::Spores;
    sc.clonal_share = 0.0;
    sc.hop = 2;
    sc.spore_tries = 9;
    sc.dark_sky_max = 0.95;
    sc.dark_sky_full = 0.1;
    sc.dark_spore_bias = 4.0;
    sc.rooting_radius = 0;
    let package = crate::seeds::package_of(sc);
    sc.establish_substrate_min = 4.0 * package;
    let mut initial = Flora::new(c);
    let target = face(8, 3);
    for (x, z) in [(1, 1), (1, 5), (3, 3), (6, 1), (6, 4), (7, 2), (7, 4), (8, 2), (8, 4), (9, 2), (9, 4), (10, 5)] {
        plant(&mut initial, &w, face(x, z), FUNGUS);
    }
    ground(&mut initial, target).litter = 8.0 * package;
    for donor in &mut initial.stands {
        donor.parcel = package;
    }
    let mut lost = false;
    let mut shared = false;
    for tick in [2, 11, 23] {
        let go = |threads, serial| {
            let mut f = initial.clone();
            f.tick = tick;
            with_test_pieces(serial, 1, || crate::seeds::propagate(&mut f, &w, 1.0, threads, &Active::all()));
            f
        };
        let plain = go(1, true);
        lost |= plain.ledger.seeds_lost[FUNGUS.index()] > 0;
        shared |= plain.deliveries.iter().filter(|d| d.recipient == target).count() >= 2;
        for threads in [1, 2, 8] {
            let before = finish_counts()[FinishCount::SporeFaces as usize];
            let got = go(threads, false);
            assert!(finish_counts()[FinishCount::SporeFaces as usize] > before);
            same_saved(&plain, &got, format_args!("spores, tick {tick}, {threads} workers"));
            assert_eq!(format!("{:?}", plain.deliveries), format!("{:?}", got.deliveries));
        }
    }
    assert!(lost && shared, "fixture needs both lost spores and multiple deliveries to one roofed floor");
}

#[test]
fn film_insertions_keep_original_move_order_and_merge_shared_targets() {
    let mut w = floor(7, 5);
    for x in 0..7 {
        for z in 0..5 {
            water(&mut w, face(x, z));
        }
    }
    let mut c = knobs(&w);
    c.film_wet_min_depth_m = 0.01;
    c.film_max_depth_m = 1.0;
    c.film_growth_per_s = 0.0;
    c.film_land_growth_per_s = 0.0;
    c.film_maintenance_per_s = 0.0;
    c.film_spread_per_s = 0.125;
    let mut initial = Flora::new(c);
    let sources = [(face(0, 1), 1.0), (face(2, 1), 0.5), (face(4, 3), 0.25)];
    for (site, film) in sources {
        let g = ground(&mut initial, site);
        g.film = film;
        g.film_mineral = film * 0.25;
        g.film_energy = film * 2.0;
    }
    ground(&mut initial, face(3, 3));
    // Every target starts empty and submerged. Replay the plain apply with fresh searches
    // after each insertion, including both donors' moves into (1, 2, 1).
    let mut plain = initial.clone();
    let wrap = w.config().wrap();
    let mut inserted = BTreeSet::new();
    let dt = crate::film::FILM_EVERY as f64 * DT;
    for (from, stock) in sources {
        let col = (from.z * wrap.width + from.x) as usize;
        for col in wrap.neighbours4(col) {
            let to = face((col % wrap.width as usize) as u32, (col / wrap.width as usize) as u32);
            if initial.view().ground_at(to).is_none() {
                inserted.insert(to);
            }
            let amount = plain.config.film_spread_per_s * dt * stock;
            let t = provisioned_slot(&plain.config, &mut plain.ground, to, &mut plain.ledger);
            let s = plain.ground.binary_search_by_key(&from, |g| g.site).unwrap();
            let src = &mut plain.ground[s];
            let moved = crate::take_pool(&mut src.film, &mut src.film_mineral, &mut src.film_energy, amount).unwrap();
            let dst = &mut plain.ground[t];
            dst.film += moved.organic;
            dst.film_mineral += moved.mineral;
            dst.film_energy += moved.energy;
        }
    }
    assert!(inserted.iter().any(|&at| at < sources[0].0));
    assert!(inserted.iter().any(|&at| sources[0].0 < at && at < sources[1].0));
    assert!(inserted.iter().any(|&at| at > sources[2].0));
    assert!(plain.view().ground_at(face(1, 1)).unwrap().film > sources[0].1 * 0.125 * dt);
    for threads in [1, 2, 8] {
        let mut got = initial.clone();
        with_test_pieces(false, 1, || crate::film::step(&mut got, &w, &[], None, w.life_daylight(), 1, &Active::all(), threads));
        same_saved(&plain, &got, format_args!("film, {threads} workers"));
    }
}

#[test]
fn an_off_slice_vine_waits_for_its_own_slice_after_support_loss() {
    let w = floor(8, 4);
    let (root, other) = (face(1, 1), face(5, 1));
    let first = Face::new(1, 3, 0, FaceDir::PosZ);
    let second = Face::new(5, 3, 0, FaceDir::PosZ);
    let mut w = w;
    for x in [1, 5] {
        set(&mut w, Site { x, y: 3, z: 0 }, Material::Rock);
    }
    let c = knobs(&w);
    let mut initial = Flora::new(c);
    let id = initial.seed_vine(&w, VineSeed { root, first, reserve: 1.0, lineage: None }).unwrap();
    let other_id = initial.seed_vine(&w, VineSeed { root: other, first: second, reserve: 1.0, lineage: None }).unwrap();
    let map = SliceMap::new(2, 0, w.config().wrap());
    let (mine, theirs) = (map.slice_of(root.x, root.z), map.slice_of(other.x, other.z));
    assert_ne!(mine, theirs);
    for mode in [0, 1, 2] {
        let mut edited = w.clone();
        match mode {
            0 => set(&mut edited, root, Material::Air),
            1 => set(&mut edited, Site { x: first.x, y: first.y, z: first.z }, Material::Air),
            _ => water(&mut edited, root),
        }
        let go = |threads, serial| {
            let mut f = initial.clone();
            let climate = Climate::of(&edited, f.config.upkeep_q10);
            with_test_pieces(serial, 1, || {
                crate::cover::prep_slice(&mut f, &edited, &map, theirs, 1);
                crate::cover::grow(&mut f, &edited, climate, 1, 1, threads);
                assert!(f.cover.vine(id).is_some());
                let between = crate::snapshot::encode(&f);
                crate::cover::prep_slice(&mut f, &edited, &map, mine, 1);
                crate::cover::grow(&mut f, &edited, climate, 1, 1, threads);
                assert!(f.cover.vine(id).is_none(), "mode {mode}, loss must be handled on its slice");
                assert!(f.cover.vine(other_id).is_some());
                assert_eq!(f.ledger.vine_deaths, 1);
                (between, crate::snapshot::encode(&f))
            })
        };
        let plain = go(1, true);
        for threads in [1, 2, 8] {
            assert!(go(threads, false) == plain, "vine loss {mode}, {threads} workers");
        }
    }
}

#[test]
fn a_sliced_world_saves_identically_through_germination_death_and_log_fall() {
    let mut w = floor(12, 8);
    let wall = Site { x: 6, y: 3, z: 3 };
    set(&mut w, wall, Material::Rock);
    let mut c = knobs(&w);
    c.step_every = 20;
    c.plant_slices = 4;
    c.plant_slice_tile = 2;
    c.seed_check_s = DT;
    c.film_land_moisture_min = 0.0;
    c.film_land_capacity_per_m2 = 1.0;
    c.film_spread_per_s = 0.5;
    let tree = c.species_mut(TREE);
    tree.maintenance = 0.0;
    tree.drown_depth_m = 0.01;
    tree.crown_radius_m = [0.5; 2];
    tree.falls = true;
    let mut initial = Flora::new(c);
    let trees = [(0, 0), (4, 1), (9, 7)];
    for (x, z) in trees {
        plant(&mut initial, &w, face(x, z), TREE);
    }
    for (x, z) in [(0, 1), (1, 3), (2, 1), (3, 0), (5, 1), (6, 2), (8, 3), (9, 3), (11, 1)] {
        let at = face(x, z);
        plant(&mut initial, &w, at, TURF);
        plant(&mut initial, &w, at, FUNGUS);
        ground(&mut initial, at).litter = 1.0;
        land(&mut initial, face(x, z + 1), FLOWER, 1.0);
    }
    for x in (1..12).step_by(2) {
        for z in [0, 2, 4, 6] {
            if (x, z) != (3, 0) {
                let at = face(x, z);
                plant(&mut initial, &w, at, TURF);
                plant(&mut initial, &w, at, FUNGUS);
                ground(&mut initial, at).litter = 1.0;
            }
        }
    }
    ground(&mut initial, face(3, 4)).film = 0.002;
    ground(&mut initial, face(5, 5)).film = 0.003;
    let first = Face::new(wall.x, wall.y, wall.z, FaceDir::PosZ);
    assert!(initial.seed_vine(&w, VineSeed { root: face(6, 4), first, reserve: 0.2, lineage: None }).is_some());
    // Include older saves that have a shared stand site without a ground record.
    let missing = face(2, 1);
    initial.ground.retain(|g| g.site != missing);
    let map = SliceMap::new(4, 2, w.config().wrap());
    let run = |threads, serial| {
        let (mut w, mut f) = (w.clone(), initial.clone());
        let mut saved = Vec::new();
        let mut fallen_away = false;
        with_test_pieces(serial, 1, || {
            for tick in 1..=60 {
                if tick == 23 {
                    assert!(f.apply(&w, Command::Clear { x: 8, z: 3 }));
                    set(&mut w, Site { x: 5, y: 4, z: 2 }, Material::Rock);
                    water(&mut w, face(11, 7));
                }
                w.step();
                if tick <= 20 {
                    for (x, z) in trees {
                        if crate::spread::due(tick, 20, 4) == Some(map.slice_of(x, z)) {
                            water(&mut w, face(x, z));
                        }
                    }
                }
                f.step_clocked(&mut w, threads);
                fallen_away |= f.ground.iter().any(|g| g.dead_wood > 0.0 && !trees.contains(&(g.site.x, g.site.z)));
                assert_eq!(f.crowns_rebuild_diff(&w), None, "crown publication at tick {tick}");
                saved.push((crate::snapshot::encode(&f), cubarium_voxel::snapshot::encode(&w)));
            }
        });
        (f, saved, fallen_away)
    };
    let (plain, want, fallen) = run(1, true);
    assert!(plain.ledger.seeds_germinated[FLOWER.index()] > 0);
    assert!(plain.ledger.deaths > 0 && fallen, "fixture needs a tree to die and fall beyond its root");
    assert!(plain.view().ground_at(missing).is_some());
    for threads in [1, 2, 8] {
        let before = finish_counts();
        let (_, got, _) = run(threads, false);
        for (tick, (plain, threaded)) in want.iter().zip(&got).enumerate() {
            assert!(plain.0 == threaded.0 && plain.1 == threaded.1, "{threads} workers, tick {}", tick + 1);
        }
        if threads > 1 {
            let after = finish_counts();
            for path in [FinishCount::GrowChunksOverGaps, FinishCount::SortedInPieces, FinishCount::FilmMoves] {
                assert!(after[path as usize] > before[path as usize], "fixture did not reach {path:?} on {threads} workers");
            }
        }
    }
}
