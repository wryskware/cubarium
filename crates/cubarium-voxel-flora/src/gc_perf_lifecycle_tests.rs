//! Independent checks of the ground-cover step across storage and clock changes.

use std::collections::BTreeMap;

use super::*;
use crate::groundcover_spread::{Ctx, Window, establish};
use crate::step::{Climate, with_test_pieces};
use crate::Ground;

fn check_members(flora: &Flora, map: &SliceMap) {
    let field = &flora.field;
    for k in 0..map.count() {
        let act = Active::slice(map.clone(), k);
        // Search the raw storage by key. In particular, neither oracle reads ByX.
        let mut cells: Vec<_> = field.cells().iter().map(|c| c.site).filter(|&s| act.has(s)).collect();
        cells.sort_unstable();
        let cells: Vec<_> = cells.iter().map(|s| {
            field.cells().iter().position(|c| c.site == *s).unwrap() as u32
        }).collect();
        assert_eq!(field.members(&act), cells, "cell slots at tick {}, slice {k}", flora.tick());

        let mut seeds: Vec<_> = field.seeds().iter().map(|d| (d.site, d.species))
            .filter(|&(s, _)| act.has(s)).collect();
        seeds.sort_unstable();
        let seeds: Vec<_> = seeds.iter().map(|key| {
            field.seeds().iter().position(|d| (d.site, d.species) == *key).unwrap() as u32
        }).collect();
        assert_eq!(field.seed_members(&act), seeds, "seed slots at tick {}, slice {k}", flora.tick());
    }
}

fn quiescent_config(slices: u32, every: u32) -> FloraConfig {
    let mut c = config(slices, every);
    c.decomposition = 0.0;
    c.wood_decomposition = 0.0;
    c.carrion_decomposition = 0.0;
    for species in [TURF, PAD] {
        let sc = c.species_mut(species);
        sc.establish_light_min = 0.0;
        sc.establish_light_margin = 0.0;
        sc.establish_water_min = 0.0;
        sc.establish_saturated_max = 1.0;
        sc.water_depth_min_m = 0.0;
    }
    c
}

fn check_plant_balance(f: &Flora) {
    let v = f.view();
    // Tissue composition and transfers in these fixtures are binary fractions.
    assert_eq!(v.organic(), v.ledger.expected_organic(), "organic at tick {}", f.tick());
    assert_eq!(v.mineral(), v.ledger.expected_mineral(), "mineral at tick {}", f.tick());
    assert_eq!(v.energy(), v.ledger.expected_energy(), "energy at tick {}", f.tick());
}

fn bank(f: &mut Flora, site: Site, species: Species, organic: f64) {
    let sc = f.config.species(species);
    let (mineral, energy) = (sc.n_tissue * organic, sc.energy_density * organic);
    crate::groundcover_spread::add_seed(&mut f.field, site, species, organic, mineral);
    f.ledger.seeded_organic_in += organic;
    f.ledger.seeded_mineral_in += mineral;
    f.ledger.seeded_energy_in += energy;
}

#[test]
fn one_slice_prunes_then_founds_and_compacts_the_seed_bank() {
    let (dug, donor, dust, sprout, landing) = (face(0, 0), face(0, 1), face(0, 2), face(1, 0), face(1, 1));
    let mut world = soil(&[donor, dust, sprout, landing]);
    let mut c = quiescent_config(3, 7);
    c.springturf.establish_light_min = 2.0; // The new turf seed stays in the bank.
    let mut f = Flora::new(c);
    plant(&mut f, &world, dug, TURF, 1.0);
    plant(&mut f, &world, donor, TURF, 1.0);
    bank(&mut f, dug, PAD, 0.5);
    bank(&mut f, dust, TURF, 0.125); // A quarter package goes straight to litter.
    bank(&mut f, sprout, PAD, 0.5); // One full package germinates and empties.
    let inactive = face(6, 4);
    bank(&mut f, inactive, PAD, 0.5);
    let map = SliceMap::new(3, 0, world.config().wrap());
    let act = Active::slice(map.clone(), map.slice_of(dug.x, dug.z));
    assert!([donor, dust, sprout, landing].into_iter().all(|s| act.has(s)));
    assert!(!act.has(inactive));
    f.field.prepare(&act);

    set_material(&mut world, dug, Material::Air);
    with_test_pieces(false, 1, || {
        groundcover::prune(&f.config, &mut f.field, &mut f.ledger, &world.view(), &act, 8);
    });
    assert_eq!(f.field.slot(donor), Some(0), "the last cell reused the dug cell's slot");
    assert_eq!(f.field.seed_slot(inactive, PAD), Some(0), "the last seed reused the dug seed's slot");
    land(&mut f, donor, &[Move::Seed(landing)]); // Appended in the same slice step.
    assert_eq!(f.field.seed_slot(landing, TURF), Some(3));

    {
        let view = world.view();
        let mut ctx = Ctx {
            config: &f.config, view: &view, stands: &f.stands, sky: &mut f.sky,
            daylight: world.life_daylight(), tick: 1, gates: Default::default(),
        };
        establish(&mut ctx, &mut f.field, &mut f.ground, &mut f.ledger,
            Window { last: 1, span: 1, period: 1 }, &act);
    }
    assert_eq!(f.field.slot(sprout), Some(1), "the sprout reused the donor's old slot");
    assert_eq!(f.field.cover_at(sprout, PAD), 1.0);
    assert!(f.field.cell_at(dug).is_none());
    assert_eq!(f.ledger.field_seed_decayed[TURF.index()], 0.125);
    assert_eq!(f.ledger.seeds_germinated[PAD.index()], 1);
    assert_eq!(f.field.seed_slot(landing, TURF), Some(1), "the appended seed moved when dust was removed");
    let mut held: Vec<_> = f.field.seeds().iter().map(|d| (d.site, d.species, d.organic)).collect();
    held.sort_by_key(|&(s, species, _)| (s, species));
    assert_eq!(held, [(landing, TURF, 0.5), (inactive, PAD, 0.5)]);
    check_members(&f, &map);
    check_plant_balance(&f);
}

#[test]
fn growing_reverse_filed_cells_matches_full_ground_searches() {
    let world = soil(&[]);
    let mut initial = Flora::new(quiescent_config(3, 7));
    let sites = [face(0, 0), face(1, 4), face(3, 2), face(6, 4)];
    // Dense insertion order is reversed. Two stocks also need the same ground entry.
    for &site in sites.iter().rev() {
        plant(&mut initial, &world, site, TURF, 0.5);
        plant(&mut initial, &world, site, PAD, 0.5);
    }
    let climate = Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 0, dt: DT };
    for existing in [&[][..], &[sites[0], face(4, 3), sites[3]][..]] {
        let mut ground: Vec<_> = existing.iter().map(|&s| Ground::new(s, 0.25)).collect();
        let mut plain = ground.clone();
        let mut field = initial.field.clone();
        let mut ledger = initial.ledger.clone();

        // The plain rule first provisions missing keys by a whole-list search.
        for &site in &sites {
            if let Err(i) = plain.binary_search_by_key(&site, |g| g.site) {
                plain.insert(i, Ground::new(site, 0.0));
            }
        }
        // Give each face two distinct light reads so pulling the wrong stock also shows.
        let light: Vec<_> = (1..=2 * sites.len()).map(|i| i as f64 / 16.0).collect();
        groundcover::grow(&initial.config, &mut field, &mut ground, &mut ledger,
            &light, &[], climate, &Active::all());
        for (i, &site) in sites.iter().enumerate() {
            // A one-face step starts its search from zero, independent of previous faces.
            let mut single = GroundCover::default();
            single.cells.push(initial.field.cell_at(site).unwrap().clone());
            single.reindex();
            let mut ignored = initial.ledger.clone();
            groundcover::grow(&initial.config, &mut single, &mut plain, &mut ignored,
                &light[2 * i..2 * i + 2], &[], climate, &Active::all());
            assert_eq!(field.cell_at(site).unwrap().stocks, single.cells()[0].stocks, "{site:?}");
        }
        assert_eq!(cubarium_voxel::statecodec::encode(&ground), cubarium_voxel::statecodec::encode(&plain));
    }
}

#[test]
fn gallop_matches_full_search_when_ground_keys_repeat() {
    let site = face(2, 0);
    let mut ground = vec![
        Ground::new(face(0, 0), 0.0),
        Ground::new(site, 0.125),
        Ground::new(site, 0.25),
        Ground::new(face(6, 4), 0.0),
    ];
    // The previous site was the first entry. Even with a valid forward hint, choosing
    // a different matching slot would grow against a different mineral pool.
    let expected = ground.binary_search_by_key(&site, |g| g.site).unwrap();
    let found = groundcover::ground_slot_from(&mut ground, site, 1);
    assert_eq!(found, expected);
}

fn showing(f: &Flora) -> BTreeMap<Site, groundcover::Shown> {
    f.field.cells().iter().filter_map(|c| {
        GroundCover::shown_of(&f.config, c).map(|shown| (c.site, shown))
    }).collect()
}

#[test]
fn sliced_torus_saves_match_each_tick_through_edits_and_clock_changes() {
    const THREADS: [usize; 3] = [1, 2, 8];
    let (donor, dug, cleared, dry) = (face(0, 0), face(6, 0), face(1, 0), face(3, 2));
    let (runner, sprout) = (face(6, 4), face(0, 4));
    let sites: Vec<_> = (0..WIDTH).flat_map(|x| (0..DEPTH).map(move |z| face(x, z))).collect();
    let wet: Vec<_> = sites.iter().copied()
        .filter(|s| s.x.abs_diff(dry.x) > 1 || s.z.abs_diff(dry.z) > 1)
        .collect();
    let world = soil(&wet);
    let mut c = quiescent_config(3, 7);
    c.springturf.rooting_radius = 1;
    c.springturf.transpiration_m_per_s = 0.01;
    c.springturf.wilt_water = 0.0;
    c.springturf.full_water = 0.25;
    c.velvetpad.cure_after_s = DT;
    c.velvetpad.cure_water = 0.125;
    c.velvetpad.cure_resume_water = 0.25;
    c.velvetpad.cure_shed = 0.5;
    let mut flora = Flora::new(c);
    for &s in sites.iter().rev().filter(|&&s| s != runner && s != sprout) {
        plant(&mut flora, &world, s, if s == dry { PAD } else { TURF }, 1.0);
    }
    #[cfg(feature = "parallel")]
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    let mut arms = THREADS.map(|_| (flora.clone(), world.clone()));

    with_test_pieces(false, 1, || {
        for tick in 1..=22 {
            let mut dirty: Option<Vec<Site>> = None;
            for (arm, ((f, w), threads)) in arms.iter_mut().zip(THREADS).enumerate() {
                let cursor = f.field.cursor();
                let mut shown = showing(f);
                match tick {
                    9 => {
                        let bite = f.take_field_foliage(donor, TURF, 0.125, &(3..=3)).expect("fixture: graze");
                        assert_eq!((bite.organic, bite.mineral, bite.energy), (0.125, 0.015625, 0.25));
                        set_material(w, dug, Material::Air);
                        assert!(f.apply(w, Command::Clear { x: i64::from(cleared.x), z: cleared.z }));
                        // Across the corner of both seams and across z alone, between steps.
                        land(f, donor, &[Move::Runner(runner), Move::Seed(sprout)]);
                    }
                    10 => {
                        let next = FloraConfig { plant_slices: 4, step_every: 9, ..f.config.clone() };
                        f.replace_config(next).expect("fixture: live clocks are valid");
                    }
                    11 if arm == 1 => {
                        *w = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(w)).unwrap();
                        *f = crate::snapshot::decode_in_world(&crate::snapshot::encode(f), w).unwrap();
                    }
                    12 if arm == 2 => f.field.reindex(),
                    13 => plant(f, w, cleared, TURF, 1.0),
                    _ => {}
                }
                if let Some(map) = &f.spread_map {
                    check_members(f, map);
                }
                w.step_with(1);
                f.step_clocked(w, threads);
                check_members(f, f.spread_map.as_ref().expect("sliced clock"));
                check_plant_balance(f);
                let v = w.view();
                assert_eq!(f.ledger.transpired_m3.to_bits(), v.ledger.transpiration_out.to_bits(), "tick {tick}");
                // Soil buckets and the ledger sum in different orders, over 175 voxels.
                let expected = v.ledger.expected_total();
                near(v.total_water_m3(), expected, 4096.0 * f64::EPSILON * expected.abs(), "water");
                if let Some(changes) = f.field.changes_since(cursor) {
                    for &site in changes {
                        if let Some(now) = f.field.cell_at(site).and_then(|c| GroundCover::shown_of(&f.config, c)) {
                            shown.insert(site, now);
                        } else {
                            shown.remove(&site);
                        }
                    }
                    assert_eq!(shown, showing(f), "replaying showing changes at tick {tick}");
                    // Loading discards the derived showing cache. Its first visit to a
                    // slice may list unchanged faces again.
                    if arm != 1 || tick < 11 {
                        if let Some(expected) = &dirty {
                            assert_eq!(changes, expected.as_slice(), "showing order at tick {tick}");
                        } else {
                            dirty = Some(changes.to_vec());
                        }
                    }
                    if tick == 9 {
                        assert!(changes.contains(&runner), "the seam runner shows on its birth tick");
                    }
                } else {
                    assert_eq!((tick, arm), (11, 1), "only the loaded arm gets a new log");
                }
            }
            let [(reference, terrain), rest @ ..] = &arms;
            let plant_save = crate::snapshot::encode(reference);
            let world_save = cubarium_voxel::snapshot::encode(terrain);
            for ((f, w), threads) in rest.iter().zip([2, 8]) {
                assert!(crate::snapshot::encode(f) == plant_save, "flora save at tick {tick}, {threads} workers");
                assert!(cubarium_voxel::snapshot::encode(w) == world_save, "world save at tick {tick}, {threads} workers");
            }
        }
    });
    let (f, _) = &arms[0];
    assert!(f.field.cell_at(dug).is_none());
    assert!(f.field.cell_at(runner).is_some() && f.field.cell_at(sprout).is_some());
    assert_eq!(f.ledger.cures[PAD.index()], 1);
    assert!(f.ledger.transpired_m3 > 0.0, "the wet field drank");
}
