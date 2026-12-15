//! Independent M1 cases. Distances and ties come from explicit geometry, not index output.
use super::*;
use crate::{Command, Fauna, Founder, StartingStores};
use crate::maps::forage::{ForageIndex, Kind, Oracle};
use cubarium_voxel::{Config, Command as Edit, Material, Topology, World};
use cubarium_voxel_flora::{Command as Plant, Face, FaceDir, Flora, FloraConfig, Species, SpurPhase, VineSeed};

const V: f64 = 0.5;
const W: u32 = 11;
const D: u32 = 9;
const SP: Founder = Founder::Seedporter;

fn scene(topology: Topology) -> (World, Flora, Fauna) {
    configured_scene(topology, |_| {})
}

fn configured_scene(topology: Topology, configure: impl FnOnce(&mut FloraConfig)) -> (World, Flora, Fauna) {
    let mut world = World::empty(Config {
        width: W, depth: D, height: 12, voxel_m: V, seed: 174,
        topology, rain_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { start_hour: 12.0, ..Default::default() },
        soil_hold_deg: 0.0,
        ..Config::default()
    });
    for x in 0..W {
        for z in 0..D {
            world.apply(Edit::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    // A wall whose front is one column west of its indexed column.
    for z in 0..D {
        for y in 2..=4 {
            world.apply(Edit::SetMaterial { x: 7, y, z, material: Material::Rock });
        }
    }
    let mut fc = FloraConfig::default();
    fc.step_every = 4;
    fc.lanternberry.fruit_per_s = 0.01;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    fc.lanternberry.fruit_dry_water = 0.0;
    fc.lanternberry.fruit_wet_water = 0.0;
    fc.lanternberry.fruit_cap = 0.1;
    fc.lanternberry.flower_s = 0.0;
    fc.lanternberry.fruit_rest_s = 0.0;
    fc.lanternberry.fruit_drop_s = 1e9;
    fc.lanternberry.propagule_rate = 0.0;
    fc.latticevine.transpiration_m3_per_s = 0.0;
    fc.latticevine.spread_cost = 1e12;
    fc.latticevine.sister_cost = 1e12;
    configure(&mut fc);
    let wood = fc.lanternberry.wood_max;
    let mut flora = Flora::new(fc);
    for (x, z) in [(0, 0), (1, 0), (10, 0), (0, 8), (3, 3), (5, 5)] {
        assert!(flora.apply(&world, Plant::Seed { x, z, species: Species::Lanternberry, wood }));
    }
    let first = Face::new(7, 2, 0, FaceDir::NegX);
    let id = flora.seed_vine(&world, VineSeed {
        root: Site { x: 6, y: 1, z: 0 }, first, reserve: 10.0, lineage: None,
    }).expect("vine fixture");
    for z in 0..D {
        let f = Face::new(7, 2, z, FaceDir::NegX);
        if z > 0 { assert!(flora.cover_face(&world, id, f, 1.0)); }
        assert!(flora.set_spur(f, SpurPhase::Fruit, 0.001));
    }
    // Step once at its explicit cadence to give the real crown cache a generation.
    for _ in 0..4 { world.step(); flora.step_clocked(&mut world, 1); }
    assert_ne!(flora.view().crowns.generation(), 0);
    let mut c = crate::larva::insect_config();
    c.maps.forage_block_m = 1.5; // three columns leave a partial block at width 11.
    c.maps.forage_safety_refresh_s = 0.35;
    c.founders[SP.index()].glider.as_mut().unwrap().climb_min_stand_m = 0.0;
    c.founders[SP.index()].senses.sight_half_angle_deg = 180.0;
    let mut fauna = Fauna::new(c);
    assert!(fauna.apply(&world, Command::IntroduceFounder {
        x: 2, z: 2, founder: SP, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    fauna.set_births_enabled(false);
    (world, flora, fauna)
}

fn warm(fauna: &mut Fauna, world: &World, flora: &Flora) {
    crate::maps::warm(fauna.core_mut(), &world.view(), &flora.view(), &[true; Founder::COUNT]);
    assert!(fauna.see().core().maps.forage.plants(&world.view(), &flora.view(), 0.0));
}

// Independent shortest distances: x always wraps, z only wraps on a torus.
fn distance(at: (f64, f64), site: Site, torus: bool) -> f64 {
    let dx = (at.0 - (site.x as f64 + 0.5) * V).abs();
    let dz = (at.1 - (site.z as f64 + 0.5) * V).abs();
    dx.min(W as f64 * V - dx).hypot(if torus { dz.min(D as f64 * V - dz) } else { dz })
}

#[test]
fn maps_edges_match_brute_force_and_preserve_distance_id_order() {
    for topology in [Topology::Ring, Topology::Torus] {
        let torus = topology == Topology::Torus;
        let (world, flora, mut fauna) = scene(topology);
        let fv = flora.view();
        // Dense, explicitly placed stands, including stacked stands with distinct IDs.
        let template = fv.stands[0].clone();
        let mut stands = Vec::new();
        for x in 0..W { for z in 0..D {
            let mut s = template.clone();
            s.site = Site { x, y: 1, z };
            s.id = 1000 - (x * D + z) as u64;
            s.fruit = 0.01;
            stands.push(s);
        }}
        let mut stacked = stands[0].clone();
        stacked.site.y = 3;
        stacked.id = 1;
        stands.push(stacked);
        stands.sort_by_key(|s| s.site);
        let fv = FloraView { stands: (&stands).into(), ..fv };
        let glider = fauna.config.founder(SP).glider.unwrap();
        for block in [V, 1.5, 2.0] {
            fauna.config_mut().maps.forage_block_m = block;
            let cfg = fauna.config.maps;
            fauna.core_mut().maps.forage.refresh(&world.view(), &fv, &cfg, 0.0, 0, None);
            for at in [(0.25, 0.25), (5.25, 4.25), (1.5, 2.0)] {
                let mut a = fauna.animals()[0];
                a.pose.x = at.0;
                a.pose.z = at.1;
                // Zero, exactly one column, exact diagonal, and > half of both axes.
                for reach in [0.0, V, V.hypot(V), 3.0, 8.0] {
                    let mut want: Vec<_> = stands.iter().filter_map(|s| {
                        let d = distance(at, s.site, torus);
                        (d <= reach).then_some((d, s.id, s.site))
                    }).collect();
                    want.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    let got = stands_within(fauna.see().core(), &world.view(), &fv, &a, &glider, reach, Oracle::Check, |_| true);
                    assert_eq!(got, want, "{topology:?}, block {block}, at {at:?}, reach {reach}");
                    // Exactly tied distances must choose by ID, including the stacked site.
                    if at == (0.25, 0.25) && reach == 0.0 { assert_eq!(got[0].1, 1); }
                }
            }
        }
    }
}

#[test]
fn maps_all_kinds_cover_seams_partial_blocks_and_front_overlap_once() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (world, flora, mut fauna) = scene(topology);
        let fv = flora.view();
        let ledges: Vec<_> = [(10, 8), (0, 0), (3, 3), (6, 0)].into_iter().map(|(x, z)| crate::Ledge {
            foot: Site { x, y: 1, z }, top: Site { x: (x + 1) % W, y: 4, z },
            face: Face::new(x, 2, z, FaceDir::PosX), low: 2, high: 4, gap: 0,
        }).collect();
        for block in [V, 1.5, 2.0] {
            let cfg = crate::maps::MapsConfig { forage_block_m: block, ..Default::default() };
            let mut ix = ForageIndex::default();
            ix.refresh(&world.view(), &fv, &cfg, 0.0, 0, Some((0, &ledges)));
            fauna.core_mut().ledges = (Some(0), ledges.clone());
            fauna.core_mut().maps.forage = ix.clone();
            for kind in [Kind::LedgeFoot, Kind::LedgeTop] {
                let got = ledges_pick(fauna.see().core(), &world.view(), (0.25, 0.25), 8.0, kind).expect("warm ledge reader");
                assert_eq!(got, ledges, "first-best ledge searches must keep list order");
            }
            for kind in [Kind::Climb, Kind::Fruit, Kind::FruitFace, Kind::LeafyFace, Kind::LedgeFoot, Kind::LedgeTop] {
                let records: Vec<(u32, Site)> = match kind {
                    Kind::Climb | Kind::Fruit => fv.stands.iter().enumerate().filter(|(_, s)| kind == Kind::Climb || s.fruit > 0.0).map(|(i, s)| (i as u32, s.site)).collect(),
                    Kind::FruitFace | Kind::LeafyFace => (0..fv.cover.face_count()).filter_map(|i| {
                        let cf = fv.cover.in_slot(i)?;
                        (!cf.face.dir.is_underside() && if kind == Kind::FruitFace { cf.fruit > 0.0 } else { cf.leafiness > 0.0 })
                            .then_some((i as u32, Site { x: cf.face.x, y: cf.face.y, z: cf.face.z }))
                    }).collect(),
                    _ => ledges.iter().enumerate().map(|(i, l)| (i as u32, if kind == Kind::LedgeFoot { l.foot } else { l.top })).collect(),
                };
                for at in [(0.25, 0.25), (5.25, 4.25), (3.25, 0.25)] {
                    for reach in [0.0, V, 3.0, 8.0] {
                        let got = ix.near(at, reach, kind);
                        let unique: std::collections::BTreeSet<_> = got.iter().copied().collect();
                        assert_eq!(got.len(), unique.len(), "no duplicates: {kind:?}");
                        assert!(got.iter().all(|i| records.iter().any(|r| r.0 == *i)), "no foreign kind");
                        for (i, site) in &records {
                            if distance(at, *site, topology == Topology::Torus) <= reach {
                                assert!(unique.contains(i), "missing {kind:?} {site:?} at {at:?}, reach {reach}, block {block}");
                            }
                        }
                    }
                }
            }
            // Face (7,2,0) fronts column 6: a zero-range front query still needs column 7.
            let slot = (0..fv.cover.face_count()).find(|&i| fv.cover.in_slot(i).unwrap().face == Face::new(7, 2, 0, FaceDir::NegX)).unwrap() as u32;
            assert!(ix.near((3.25, 0.25), 0.0, Kind::FruitFace).contains(&slot));
        }
    }
}

fn readers_equal(world: &World, flora: &Flora, fauna: &mut Fauna) -> Vec<u64> {
    let (view, fv) = (world.view(), flora.view());
    fauna.config_mut().maps.forage = true;
    let new = fruit_candidates(fauna, 0, &view, &fv, 10.0).unwrap();
    let roost_new = fauna.lane(|cx| roost_target(cx, 0, &view, &fv, 10.0, false, |_| true));
    fauna.config_mut().maps.forage = false;
    let old = fruit_candidates(fauna, 0, &view, &fv, 10.0).unwrap();
    let roost_old = fauna.lane(|cx| roost_target(cx, 0, &view, &fv, 10.0, false, |_| true));
    assert_eq!(new, old, "same fruit candidates in the same order");
    assert_eq!(format!("{roost_new:?}"), format!("{roost_old:?}"), "same chosen roost");
    fauna.config_mut().maps.forage = true;
    new.into_iter().map(|o| o.1).collect()
}

#[test]
fn maps_live_edits_eating_death_additions_and_terrain_use_current_records() {
    let (mut world, mut flora, mut fauna) = scene(Topology::Torus);
    warm(&mut fauna, &world, &flora);
    assert!(!readers_equal(&world, &flora, &mut fauna).is_empty(), "nonempty offers");
    let generation = flora.view().crowns.generation();
    let builds = fauna.see().core().maps.forage.plant_builds;
    let sites: Vec<_> = flora.view().stands.iter().map(|s| s.site).collect();
    for site in sites { flora.take_stand_fruit(site, 1e6); }
    let faces: Vec<_> = flora.view().cover.iter().map(|f| f.face).collect();
    for face in faces { flora.take_fruit(face, 1e6); }
    assert_eq!(flora.view().crowns.generation(), generation, "bites stay between generations");
    warm(&mut fauna, &world, &flora);
    assert_eq!(fauna.see().core().maps.forage.plant_builds, builds, "no rebuild hides live-check defects");
    assert!(readers_equal(&world, &flora, &mut fauna).is_empty(), "empty food is invisible");
    let removed = flora.view().stands[0].site;
    flora.remove_stands(&[(removed, cubarium_voxel_flora::FaceLayer::Plant)]);
    assert!(flora.apply(&world, Plant::Seed { x: 4, z: 4, species: Species::Lanternberry, wood: flora.config().lanternberry.wood_max }));
    let owner = flora.view().cover.iter().next().unwrap().owner;
    assert!(flora.cover_face(&world, owner, Face::new(7, 3, 0, FaceDir::NegX), 1.0));
    assert!(flora.set_spur(Face::new(7, 3, 0, FaceDir::NegX), SpurPhase::Fruit, 0.001));
    warm(&mut fauna, &world, &flora);
    readers_equal(&world, &flora, &mut fauna);
    // The live foot is terrain dependent, even though the indexed face is not.
    let before = fauna.see().core().maps.forage.plant_builds;
    let offers_before_edit = fruit_candidates(&fauna, 0, &world.view(), &flora.view(), 10.0);
    world.apply(Edit::SetMaterial { x: 6, y: 2, z: 0, material: Material::Rock });
    warm(&mut fauna, &world, &flora);
    assert_eq!(fauna.see().core().maps.forage.plant_builds, before);
    assert_ne!(fruit_candidates(&fauna, 0, &world.view(), &flora.view(), 10.0), offers_before_edit, "fixture: the terrain edit changes the live accessible offers");
    readers_equal(&world, &flora, &mut fauna);
    assert_eq!(flora.clear_vines_at(Site { x: 6, y: 1, z: 0 }), 1);
    warm(&mut fauna, &world, &flora);
    readers_equal(&world, &flora, &mut fauna);
}

#[test]
fn maps_safety_refresh_occurs_at_the_configured_tick_without_a_key_change() {
    let (world, flora, mut fauna) = scene(Topology::Ring);
    warm(&mut fauna, &world, &flora);
    let cfg = fauna.config.maps;
    let every = cubarium_voxel::ticks_at_least_one(cfg.forage_safety_refresh_s);
    let built = fauna.see().core().maps.forage.plant_builds;
    let cfg = fauna.config.maps;
    // Same generation/count, a previously bare stand gains fruit: safety is the backstop.
    let mut stands = flora.view().stands.to_vec();
    stands[0].fruit = 0.0;
    let mut ix = ForageIndex::default();
    ix.refresh(&world.view(), &FloraView { stands: (&stands).into(), ..flora.view() }, &cfg, 0.0, 0, None);
    stands[0].fruit = 0.01;
    let fv = FloraView { stands: (&stands).into(), ..flora.view() };
    ix.refresh(&world.view(), &fv, &cfg, 0.0, every - 1, None);
    assert_eq!(ix.plant_builds, built);
    assert!(!ix.near((0.25, 0.25), 8.0, Kind::Fruit).contains(&0));
    ix.refresh(&world.view(), &fv, &cfg, 0.0, every, None);
    assert_eq!(ix.plant_builds, built + 1);
    assert!(ix.near((0.25, 0.25), 8.0, Kind::Fruit).contains(&0));
}

#[test]
fn maps_real_ticks_remain_exact_while_food_regrows_seeds_land_and_support_dies() {
    let (mut world, mut flora, mut fauna) = configured_scene(Topology::Torus, |c| {
        c.seed_check_s = cubarium_voxel::DT;
        let sc = &mut c.lanternberry;
        sc.propagule_rate = 0.05;
        sc.seed_mass = 1;
        sc.donor_reserve_floor = 0.0;
        sc.donor_min = 0.0;
        sc.fruit_per_s = 0.05;
        // FRUIT-RAIN off: this fixture's root water is not its question.
        sc.fruit_dry_water = 0.0;
        sc.fruit_wet_water = 0.0;
        sc.fruit_cap = 0.001;
    });
    let victim = flora.view().stands[0].site;
    let generation = flora.view().crowns.generation();
    let epoch = flora.view().crowns.spread_epoch();
    let mut ate = false;
    let mut regrew = false;
    for tick in 1..=40 {
        world.step();
        flora.step_clocked(&mut world, 1);
        fauna.core_mut().tick = tick;
        warm(&mut fauna, &world, &flora);
        readers_equal(&world, &flora, &mut fauna);
        let crops: Vec<_> = flora.view().stands.iter().filter(|s| s.fruit > 0.0).map(|s| s.site).collect();
        if tick == 1 {
            assert!(!crops.is_empty(), "fixture must have a crop to eat");
            for site in crops { assert!(flora.take_stand_fruit(site, 1.0).is_some()); }
            ate = true;
            readers_equal(&world, &flora, &mut fauna);
        } else if tick < 24 && !crops.is_empty() { regrew = true; }
        if tick == 24 {
            world.apply(Edit::SetMaterial { x: victim.x.into(), y: victim.y, z: victim.z, material: Material::Air });
        }
    }
    assert!(ate && regrew, "fixture must exercise eating and subsequent growth");
    assert!(flora.view().ledger.propagule_landed[Species::Lanternberry.index()] > 0.0, "fixture must actually propagate");
    // The layer moved under the readers: a whole step refreshes the crowns (a new generation),
    // a spread one closes epochs (PLANT-SPREAD F: no slice refreshes them whole).
    assert!(flora.view().crowns.generation() > generation || flora.view().crowns.spread_epoch() > epoch);
    assert!(flora.view().stand_at(victim).is_none(), "support edit must remove the plant");
}

/// LOAD-MAPS-TESTS (independent pass) brought this to the new law. It required that warming
/// the maps leave the save bytes unchanged, which held while every map was derived, unsaved
/// state. LOAD-MAPS saves the water map's held facts and read clocks (a load must step as the
/// unbroken layer, and a re-read can see water the held map has not), so a warm now changes the
/// save. What must still hold: a warm changes nothing in the layer but the water map's own
/// saved fields (the forage index stays a derived cache, not restored); a save, a load and a
/// save are byte-equal; and the loaded layer's readers give the same answers.
#[test]
fn maps_a_warm_saves_only_the_water_map_and_load_rebuilds_the_same_answers() {
    let (world, flora, mut fauna) = scene(Topology::Torus);
    let doc = |f: &Fauna| serde_json::to_value(f).expect("the layer's document");
    let mut cold = doc(&fauna);
    assert!(cold.get("maps").is_none(), "an unwarmed layer saves no map");
    warm(&mut fauna, &world, &flora);
    let mut warmed = doc(&fauna);
    let maps = warmed.as_object_mut().unwrap().remove("maps").expect("a warmed layer saves its water map");
    let keys: Vec<&String> = maps.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["water"], "only the water map is saved");
    cold.as_object_mut().unwrap().remove("maps");
    assert!(warmed == cold, "a warm changes nothing in the layer but the water map's own fields");
    let expected = readers_equal(&world, &flora, &mut fauna);
    let bytes = fauna.save();
    let mut loaded = Fauna::load_in_world(&bytes, &world).unwrap();
    assert!(loaded.save() == bytes, "a save, a load, a save: byte-equal");
    let loaded_flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world).unwrap();
    assert_eq!(loaded.see().core().maps.forage.plant_builds, 0, "cache not restored");
    assert!(!loaded.see().core().maps.forage.plants(&world.view(), &loaded_flora.view(), 0.0));
    warm(&mut loaded, &world, &loaded_flora);
    assert_eq!(readers_equal(&world, &loaded_flora, &mut loaded), expected);
}

#[test]
fn maps_larvae_added_and_eaten_between_rebuilds_use_the_nearest_live_vine_face() {
    let (world, mut flora, mut fauna) = scene(Topology::Torus);
    let id = fauna.animals()[0].id;
    {
        let mut a = fauna.body_mut(id);
        a.pose.x = 2.75;
        a.pose.z = 0.25;
        a.pose.y_m = 1.0;
    }
    let sites: Vec<_> = flora.view().stands.iter().map(|s| s.site).collect();
    for s in sites { flora.take_stand_fruit(s, 1e6); }
    let faces: Vec<_> = flora.view().cover.iter().map(|f| f.face).collect();
    for f in faces { flora.take_fruit(f, 1e6); }
    let first = Face::new(7, 2, 0, FaceDir::NegX);
    let owner = flora.view().cover.face(first).unwrap().owner;
    let host = crate::larva::LarvaHost::Vine(owner);
    let bw = Founder::Bellwing;
    fauna.config_mut().founders[bw.index()].core.reproduction.incubation_s = 0.0;
    fauna.config_mut().founders[bw.index()].larva.as_mut().unwrap().visible_count = 0.1;
    warm(&mut fauna, &world, &flora);
    let built = fauna.see().core().maps.forage.plant_builds;
    fauna.lane(|cx| crate::larva::introduce(&mut cx.apply(), bw, host, Site { x: 6, y: 1, z: 0 }, Some(first), crate::larva::Cohort {
        count: 2.0, organic: 0.01, mineral: 0.001, energy: 0.02,
        age_s: 1.0, unfed_s: 0.0, mother: None,
        dose: 0.0,
    }, Some(&flora)));
    warm(&mut fauna, &world, &flora);
    assert_eq!(fauna.see().core().maps.forage.plant_builds, built);
    let a = fauna.animals()[0];
    let phys = *fauna.config.founder(SP);
    let seen = fauna.see();
    let fv = flora.view();
    let origin = (a.pose.x, 1.25, a.pose.z);
    let faces = larva_vine_faces(&seen, &world.view(), &fv, &a, &phys, origin, 2.0, (1.0, 0.0), -1.0, Some(&seen.core().maps.forage));
    assert_eq!(faces.get(&owner).map(|f| f.1), Some(first), "the hand-nearest reachable face");
    let old = larva_vine_faces(&seen, &world.view(), &fv, &a, &phys, origin, 2.0, (1.0, 0.0), -1.0, None);
    assert_eq!(faces, old);
    assert!(!readers_equal(&world, &flora, &mut fauna).is_empty());
    assert!(fauna.lane(|cx| crate::larva::take_larvae(cx, host, 1e6)).is_some());
    assert!(readers_equal(&world, &flora, &mut fauna).is_empty(), "emptied larvae vanish without a plant rebuild");
}

#[test]
fn maps_switch_off_uses_the_old_scan_even_with_a_valid_cache() {
    let (world, flora, mut fauna) = scene(Topology::Ring);
    fauna.config_mut().maps.forage = false;
    crate::maps::warm(fauna.core_mut(), &world.view(), &flora.view(), &[true; Founder::COUNT]);
    assert_eq!(fauna.see().core().maps.forage.plant_builds, 0);
    let scan = fruit_candidates(&fauna, 0, &world.view(), &flora.view(), 10.0);
    assert!(!scan.as_ref().unwrap().is_empty());
    fauna.config_mut().maps.forage = true;
    warm(&mut fauna, &world, &flora);
    assert_eq!(fruit_candidates(&fauna, 0, &world.view(), &flora.view(), 10.0), scan);
    // Poison only derived state, keeping every validity key equal. The off switch
    // must read the real plants rather than the otherwise-valid empty food index.
    let mut emptied = flora.clone();
    let sites: Vec<_> = emptied.view().stands.iter().map(|s| s.site).collect();
    for site in sites { emptied.take_stand_fruit(site, 1e6); }
    let faces: Vec<_> = emptied.view().cover.iter().map(|f| f.face).collect();
    for face in faces { emptied.take_fruit(face, 1e6); }
    let cfg = fauna.config.maps;
    fauna.core_mut().maps.forage = ForageIndex::default();
    fauna.core_mut().maps.forage.refresh(&world.view(), &emptied.view(), &cfg, 0.0, 0, None);
    assert!(fauna.see().core().maps.forage.plants(&world.view(), &flora.view(), 0.0));
    fauna.config_mut().maps.forage = false;
    assert_eq!(fruit_candidates(&fauna, 0, &world.view(), &flora.view(), 10.0), scan, "off must execute the scan even with a valid index");
}

#[test]
fn maps_new_numbers_have_registry_rows() {
    let reg = crate::registry::registry();
    for (name, unit) in [("forage_block_m", "m"), ("forage_safety_refresh_s", "s")] {
        let path = format!("fauna.maps.{name}");
        let row = reg.row_for(&path).expect("each numeric maps field needs a registry row");
        assert_eq!(row.path, path);
        assert_eq!(row.unit, unit);
        assert!(!row.what.is_empty());
    }
}
