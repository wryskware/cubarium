//! The re-founding of a save whose animals this build cannot read ([`crate::refound`]), on a
//! small authored world. The higher schema is faked with `statecodec::retag` (today's number
//! plus one); no tuned number is pinned.

use cubarium_voxel::World;
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::Flora;

use crate::refound::{AnimalSummary, ColonistLine, ColonyPart, LineageLine, NEAR_M, Refounding, Source, refound};

/// Every lineage's founding count 0 but the frondgrazer's 3 and the littershredder's 2 (their
/// group the count), in `mode`.
fn config(mode: ArrivalMode) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].founding_count = 0;
    }
    for (f, n) in [(Founder::Browser, 3), (Founder::Blind, 2)] {
        c.founders[f.index()].founding_count = n;
        c.founders[f.index()].arrival_group = 0;
    }
    c.founding.arrival.mode = mode;
    c
}

/// A seeded 64 x 24 x 6 authored world, its animals placed at founding.
fn seeded() -> (World, Flora, Fauna) {
    let mut world = crate::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(config(ArrivalMode::AtFounding));
    crate::habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna)
}

/// The layer's bytes as if a later build had written them: its schema one higher.
fn from_a_later_build(fauna: &Fauna) -> Vec<u8> {
    cubarium_voxel::statecodec::retag(&fauna.save(), cubarium_voxel_fauna::SCHEMA + 1).expect("a named envelope")
}

fn bodies(fauna: &Fauna, f: Founder) -> Vec<[f64; 3]> {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| [a.pose.x, a.pose.y_m, a.pose.z]).collect()
}

fn line(name: &str, arrival: &str, bodies: u32) -> LineageLine {
    LineageLine { name: name.into(), arrival: arrival.into(), bodies, ..LineageLine::default() }
}

/// The summary is plain JSON that reads back equal, reads with fields missing, ignores fields
/// it does not know, and counts what the layer holds: three frondgrazers and two
/// littershredders, each at a place, no colonist.
#[test]
fn the_summary_reads_back_and_tolerates_missing_and_unknown_fields() {
    let (_, _, fauna) = seeded();
    let s = AnimalSummary::of(&fauna);
    assert_eq!(AnimalSummary::from_json(&s.to_json()).unwrap(), s);
    assert_eq!(s.fauna_schema, cubarium_voxel_fauna::SCHEMA);
    let browser = s.lineages.iter().find(|l| l.name == "frondgrazer").expect("frondgrazers listed");
    assert_eq!(browser.bodies as usize, bodies(&fauna, Founder::Browser).len());
    assert_eq!(browser.at.len(), browser.bodies as usize);
    assert!(s.lineages.iter().all(|l| l.name != "colonist"));
    let odd = br#"{"lineages":[{"name":"frondgrazer","bodies":3,"wings":2}],"weather":"fine"}"#;
    let read = AnimalSummary::from_json(odd).unwrap();
    assert_eq!(read.lineages, vec![line("frondgrazer", "", 3)]);
    assert_eq!(read.format, 0);
    assert!(AnimalSummary::from_json(b"not json").is_err());
}

/// A layer written one schema later is re-founded from its summary on a fresh layer: each
/// body-founded lineage gets its saved count, most of them within `NEAR_M` of a saved place,
/// and each opens arrived. The report names the found schema; the save had no colony.
#[test]
fn a_later_schema_is_refounded_in_its_saved_numbers_near_its_saved_places() {
    let (world, mut flora, old) = seeded();
    let mut summary = AnimalSummary::of(&old);
    summary.tick = 1234;
    let plan = Refounding::read(&from_a_later_build(&old), Some(summary.clone()), None, 99);
    assert_eq!(plan.tick, 1234, "the saved animal clock, not the world's");
    assert_eq!(plan.found_schema, Some(cubarium_voxel_fauna::SCHEMA + 1));
    assert_eq!(plan.source, Source::Summary);
    assert!(matches!(plan.colony, ColonyPart::None));
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    let report = refound(&world, &mut flora, &mut fresh, plan);
    assert!(report.skipped.is_empty() && report.colony_lost.is_none() && report.landed == 0);
    assert_eq!(fresh.tick(), 1234, "the fresh layer stands at the saved clock");
    for f in [Founder::Browser, Founder::Blind] {
        let saved = bodies(&old, f);
        let now = bodies(&fresh, f);
        assert!(!saved.is_empty());
        assert_eq!(now.len(), saved.len(), "{f:?}: the saved count: {report:?}");
        let row = report.lineages.iter().find(|r| r.0 == f).copied().expect("reported");
        assert_eq!((row.1, row.2), (saved.len(), now.len()), "{f:?}: {row:?}");
        let near = now
            .iter()
            .filter(|p| saved.iter().any(|q| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt() <= NEAR_M + 0.5))
            .count();
        assert!(2 * near > now.len(), "{f:?}: most near a saved place ({near} of {})", now.len());
        assert_eq!(near + row.3 >= now.len(), true, "{f:?}: the far ones are counted elsewhere: {row:?}");
        assert_eq!(fresh.arrivals().of(f).state, ArrivalState::Arrived, "{f:?}");
        assert_eq!(fresh.arrivals().of(f).arrived_bodies, now.len());
    }
}

/// A lineage name this build does not have is skipped and named; the rest are re-founded. An
/// arrived lineage with no bodies left opens arrived and empty (an extinct Veilhound stays
/// extinct); a lineage absent from the summary opens as a new world opens it.
#[test]
fn an_unknown_lineage_is_skipped_and_an_extinct_one_stays_empty() {
    let (world, mut flora, old) = seeded();
    let mut summary = AnimalSummary::of(&old);
    summary.lineages.push(line("glimmerfox", "arrived", 4));
    summary.lineages.push(line("chorister", "arrived", 0));
    let mut cfg = config(ArrivalMode::ByCapacity);
    cfg.founders[Founder::Chorister.index()].founding_count = 1;
    cfg.founders[Founder::Loftstrider.index()].founding_count = 2;
    let mut fresh = Fauna::new(cfg);
    let report = refound(&world, &mut flora, &mut fresh, Refounding::read(&from_a_later_build(&old), Some(summary), None, 0));
    assert_eq!(report.skipped, vec!["glimmerfox".to_string()]);
    assert_eq!(bodies(&fresh, Founder::Browser).len(), bodies(&old, Founder::Browser).len());
    assert!(bodies(&fresh, Founder::Chorister).is_empty());
    assert_eq!(fresh.arrivals().of(Founder::Chorister).state, ArrivalState::Arrived);
    assert_eq!(fresh.arrivals().of(Founder::Loftstrider).state, ArrivalState::Pending, "a new world's roster");
    assert!(bodies(&fresh, Founder::Loftstrider).is_empty());
}

/// Before the summary: `meta.json`'s counts re-found with ordinary placement, above zero
/// arrived. With nothing at all, nothing is placed and the roster is a new world's.
#[test]
fn counts_alone_refound_and_nothing_opens_a_new_worlds_roster() {
    let (world, flora, old) = seeded();
    let counts = vec![("frondgrazer".to_string(), 2), ("littershredder".to_string(), 0), ("colonist".to_string(), 0)];
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    let mut fl = flora.clone();
    let report = refound(&world, &mut fl, &mut fresh, Refounding::read(&from_a_later_build(&old), None, Some(&counts), 77));
    assert_eq!(report.source, Source::MetaCounts);
    assert_eq!(fresh.tick(), 77, "no summary: the world's tick");
    assert_eq!(bodies(&fresh, Founder::Browser).len(), 2);
    assert_eq!(fresh.arrivals().of(Founder::Browser).state, ArrivalState::Arrived);
    assert_eq!(fresh.arrivals().of(Founder::Blind).state, ArrivalState::Pending);

    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    let mut fl = flora.clone();
    let report = refound(&world, &mut fl, &mut fresh, Refounding::read(&from_a_later_build(&old), None, None, 0));
    assert_eq!(report.source, Source::Nothing);
    assert!(fresh.view().animals.is_empty());
    for f in [Founder::Browser, Founder::Blind] {
        assert_eq!(fresh.arrivals().of(f).state, ArrivalState::Pending, "{f:?}");
    }
}

/// A save that had colonists and whose colony cannot be read loads with a landing party (the
/// party knob's colonists, a store) near the first saved colonist, and the report says the
/// colony was lost. A save with no colonists gets none.
#[test]
fn a_lost_colony_with_colonists_gets_a_landing_party() {
    let (world, mut flora, old) = seeded();
    let mut summary = AnimalSummary::of(&old);
    let at = bodies(&old, Founder::Browser)[0].map(|v| v as f32);
    summary.colonists.push(ColonistLine { id: 419, at, age_ticks: 0 });
    let plan = Refounding::read(&from_a_later_build(&old), Some(summary), None, 0);
    assert_eq!(plan.saved_colonists, 1);
    assert!(matches!(plan.colony, ColonyPart::Lost(_)));
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    let report = refound(&world, &mut flora, &mut fresh, plan);
    assert!(report.colony_lost.is_some());
    let party = fresh.config().settlement.landing.party;
    assert!(report.landed > 0 && report.landed <= party, "{report:?}");
    assert_eq!(cubarium_voxel_colony::colonists(&fresh).len(), report.landed as usize);
    assert!(!cubarium_voxel_colony::state(&fresh).stores.0.is_empty(), "the party's store");

    let (world, mut flora, old) = seeded();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    let report = refound(&world, &mut flora, &mut fresh, Refounding::read(&from_a_later_build(&old), Some(AnimalSummary::of(&old)), None, 0));
    assert_eq!(report.landed, 0);
    assert!(cubarium_voxel_colony::colonists(&fresh).is_empty());
}

/// The studies' layout: `saved::save` writes the summary; a save of this schema loads through
/// `load_refounding` exactly as `load` does, with no report; the same save one schema later is
/// refused by `load` and re-founded by `load_refounding`, its world as saved. Loading writes
/// nothing into the save.
#[test]
fn the_refounding_load_switch_reads_a_later_save_and_leaves_todays_alone() {
    let (world, flora, fauna) = seeded();
    let dir = std::env::temp_dir().join(format!("cubarium-refound-{}", std::process::id()));
    crate::saved::save(&dir, &world, &flora, &fauna, 3).unwrap();
    assert!(dir.join(crate::saved::SUMMARY_FILE).is_file());
    let cfg = config(ArrivalMode::ByCapacity);
    let (same, report) = crate::saved::load_refounding(&dir, &[], &cfg).unwrap();
    assert!(report.is_none());
    assert_eq!(same.fauna.save(), crate::saved::load(&dir, &[]).unwrap().fauna.save());

    let later = cubarium_voxel::savefile::compress(&from_a_later_build(&fauna));
    std::fs::write(dir.join("fauna.bin"), later).unwrap();
    let before: Vec<(String, Vec<u8>)> = ["world.bin", "flora.bin", "fauna.bin", "minute", crate::saved::SUMMARY_FILE]
        .iter()
        .map(|n| (n.to_string(), std::fs::read(dir.join(n)).unwrap()))
        .collect();
    assert!(crate::saved::load(&dir, &[]).is_err(), "the plain load refuses it");
    let (loaded, report) = crate::saved::load_refounding(&dir, &[], &cfg).unwrap();
    let report = report.expect("re-founded");
    assert_eq!(report.found_schema, Some(cubarium_voxel_fauna::SCHEMA + 1));
    assert_eq!(loaded.world.save(), world.save());
    // The plants are the saved ones; the re-founded littershredders lay their starter litter
    // as a founding's do, so the plant layer's bytes are not compared.
    assert_eq!(loaded.flora.view().stands.len(), flora.view().stands.len());
    assert_eq!(loaded.minute, 3);
    assert_eq!(bodies(&loaded.fauna, Founder::Browser).len(), bodies(&fauna, Founder::Browser).len());
    crate::saved::driven(&loaded.fauna).unwrap();
    for (n, bytes) in &before {
        assert_eq!(&std::fs::read(dir.join(n)).unwrap(), bytes, "{n} unchanged by the load");
    }
    let _ = std::fs::remove_dir_all(&dir);
}


/// A saved place with no support face within `NEAR_M` (here 1 km over the world) narrows the
/// pool to nothing: every body is placed by the ordinary whole-world rule and counted
/// elsewhere. With no places at all it is `arrive`, nothing elsewhere.
#[test]
fn bodies_the_near_pool_cannot_take_are_placed_elsewhere_and_counted() {
    let (world, flora, _) = seeded();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    crate::habitat::install_heuristics(&mut fresh);
    let mut fl = flora.clone();
    let (placed, elsewhere) = crate::habitat::arrive_near(&world, &mut fl, &mut fresh, Founder::Browser, 2, &[[4.0, 1000.0, 1.0]]);
    assert_eq!((placed, elsewhere), (2, 2));
    let mut other = Fauna::new(config(ArrivalMode::ByCapacity));
    crate::habitat::install_heuristics(&mut other);
    let mut fl = flora.clone();
    assert_eq!(crate::habitat::arrive_near(&world, &mut fl, &mut other, Founder::Browser, 2, &[]), (2, 0));
}

/// A colony that reads apart comes back: its stores kept, each colonist on a new body near its
/// saved place (new ids, old → new reported), every one bound; no landing party.
#[test]
fn a_readable_colony_comes_back_on_new_bodies() {
    let (world, mut flora, mut old) = seeded();
    crate::saved::install_layers(&mut old).unwrap();
    old.ecs_mut().insert_resource(cubarium_voxel_colony::Geometry::new(world.config()));
    let at = bodies(&old, Founder::Browser)[0];
    let (_, landed) = crate::land_layers(&world, &mut flora, &mut old, at, None, cubarium_voxel_fauna::ArrivalAge::Young).unwrap();
    assert!(landed > 0);
    let before = cubarium_voxel_colony::state(&old);
    let olds: Vec<u64> = cubarium_voxel_colony::colonists(&old).iter().map(|c| c.0).collect();
    let plan = Refounding::read(&from_a_later_build(&old), Some(AnimalSummary::of(&old)), None, 0);
    assert!(matches!(plan.colony, ColonyPart::Kept(_)));
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity));
    let report = refound(&world, &mut flora, &mut fresh, plan);
    assert!(report.colony_lost.is_none() && report.landed == 0, "{report:?}");
    assert_eq!(report.colonists.iter().map(|c| c.0).collect::<Vec<_>>(), olds);
    let news: Vec<u64> = report.colonists.iter().map(|c| c.1.expect("a body for each")).collect();
    assert_eq!(cubarium_voxel_colony::colonists(&fresh).iter().map(|c| c.0).collect::<Vec<_>>(), news);
    assert_eq!(cubarium_voxel_colony::state(&fresh).stores, before.stores, "the stores and their fill");
}
