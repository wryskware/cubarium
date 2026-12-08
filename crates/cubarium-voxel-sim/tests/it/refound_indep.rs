//! SAVE-REFOUND independent tests (`design/save-refound-plan-2026-12-08.md` §5, the handoff
//! `design/handoffs/save-refound-handoff-2026-12-08.md` "The design" and "Done means"), beside
//! the implementer's `refound_tests.rs`.
//!
//! What is protected, at the sim layer:
//! - a save one animal schema later (faked with `statecodec::retag(.., SCHEMA + 1)`; no schema
//!   number written by hand) loads through `saved::load_refounding` with its land as saved, its
//!   colony whole (buildings, stores and their fill, loose items, a station), its colonists on new
//!   bodies with what they carried (a load, a spear), and no colony record naming an old animal
//!   id: a beacon's hunt order, a muster and its seats, and a colonist's queued terrain op are
//!   released; every held stock keeps exactly one owner;
//! - `saved::load` refuses that save naming the animal layer; neither load writes into the save;
//! - a same-schema save is untouched by the switch (no report, the same layer, its summary
//!   never read);
//! - re-founding one save twice gives the same layer;
//! - a colony with no colonists comes back with none and no landing party;
//! - a colonist whose saved place has no face near it gets no body and its carry is set down at
//!   that place;
//! - a colony entry this build cannot read (retagged past `COLONY_SCHEMA`) is lost, and a landing
//!   party comes down only when the save had colonists;
//! - a body-founded lineage is re-founded near its saved place on a world wide enough that "near"
//!   means something, and bodies beyond `NEAR_M` are counted elsewhere;
//! - the summary reads with an arrival word it does not know (read as not arrived).
//!
//! No tuned number is pinned: founding counts, the landing party and the arrival mode are set
//! explicitly here, and nearness is checked against `NEAR_M` with a stated rounding slack.

use std::path::{Path, PathBuf};

use cubarium_voxel::statecodec::retag;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::beacons::{self, Aim, BeaconOrder, Skip, Terms};
use cubarium_voxel_colony::query::BrushKind;
use cubarium_voxel_colony::stations::Muster;
use cubarium_voxel_colony::stock::Spear;
use cubarium_voxel_colony::{BioFood, BuildingKind, Carry, ColonyState, DesignationKind, Held, Status, Stock, Target};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::ecs::IdIndex;
use cubarium_voxel_fauna::{ArrivalAge, ArrivalMode, BodySpec, Fauna, FaunaConfig, Founder, Placed, Spot};
use cubarium_voxel_flora::{Flora, Taken};
use cubarium_voxel_sim::refound::{AnimalSummary, ColonyPart, LineageLine, NEAR_M, Refounding, refound};
use cubarium_voxel_sim::{habitat, saved};

const SCHEMA: u32 = cubarium_voxel_fauna::SCHEMA;

/// Slack on `NEAR_M` for a body's pose against a saved place: the summary rounds to 0.5 m (at
/// most 0.25 m per axis, 0.43 m in all) and a body stands within its face's voxel (0.25 m here).
const SLACK_M: f64 = 0.75;

// ------------------------------------------------------------------ fixtures

/// Every lineage's founding count 0 but the frondgrazer's and the littershredder's (each its own
/// arrival group), a landing party of 3, in `mode`.
fn config(mode: ArrivalMode, browsers: usize, blind: usize) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].founding_count = 0;
    }
    for (f, n) in [(Founder::Browser, browsers), (Founder::Blind, blind)] {
        c.founders[f.index()].founding_count = n;
        c.founders[f.index()].arrival_group = 0;
    }
    c.founding.arrival.mode = mode;
    c.settlement.landing.party = 3;
    c
}

fn authored(width: u32) -> World {
    cubarium_voxel_sim::scene::authored(VoxelConfig { width, height: 24, depth: 6, ..VoxelConfig::default() })
}

fn pose(fauna: &Fauna, id: u64) -> [f64; 3] {
    let a = fauna.view().animal(id).copied().expect("a standing body");
    [a.pose.x, a.pose.y_m, a.pose.z]
}

fn bodies(fauna: &Fauna, f: Founder) -> Vec<(u64, [f64; 3])> {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| (a.id, [a.pose.x, a.pose.y_m, a.pose.z])).collect()
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The distance on `world`'s wrap (x, and z where it wraps): the world has no edge there.
fn wdist(world: &World, a: [f64; 3], b: [f64; 3]) -> f64 {
    let wm = world.config().wrap_m();
    let short = |d: f64, period: f64| if period > 0.0 { let d = d.rem_euclid(period); d.min(period - d) } else { d.abs() };
    let (dx, dz) = (short(a[0] - b[0], wm.x_m), short(a[2] - b[2], wm.z_m));
    (dx * dx + (a[1] - b[1]).powi(2) + dz * dz).sqrt()
}

fn colonist_ids(fauna: &Fauna) -> Vec<u64> {
    cubarium_voxel_colony::colonists(fauna).into_iter().map(|(id, _)| id).collect()
}

fn meat(organic: f64) -> Stock {
    Stock::bio(BioFood::Meat, Taken { organic, mineral: 0.01 * organic, energy: 4.0 * organic })
}

/// Every held stock id of the colony: the state's (loose, stores, building cells, ops, workshop
/// inputs) and each colonist's carry. One owner each is the colony's own rule, so a list, not a
/// set: a stock held twice shows as a repeat.
fn held_ids(fauna: &Fauna) -> Vec<u64> {
    let s = cubarium_voxel_colony::state(fauna);
    let mut ids: Vec<u64> = s.stocks().map(|(_, h)| h.id).collect();
    for id in colonist_ids(fauna) {
        let (_, _, carry, _) = cubarium_voxel_colony::colonist(fauna, id).expect("a colonist");
        ids.extend([carry.load, carry.spear].into_iter().flatten().map(|h| h.id));
    }
    ids.sort_unstable();
    ids
}

/// A scratch directory of this test's own under the target's tmp dir (on disk, not RAM),
/// removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("refound-indep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let mut partial = self.0.as_os_str().to_owned();
        partial.push(".partial");
        let _ = std::fs::remove_dir_all(PathBuf::from(partial));
    }
}

/// Every file in `dir` by name with its bytes.
fn listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .expect("the save dir")
        .map(|e| {
            let e = e.unwrap();
            (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())
        })
        .collect();
    out.sort();
    out
}

/// The fauna file of `dir` rewritten as a later build would have written it: schema one higher.
fn fake_later_fauna(dir: &Path) {
    let file = std::fs::read(dir.join("fauna.bin")).unwrap();
    let raw = cubarium_voxel::savefile::decompress(&file).unwrap().into_owned();
    let later = retag(&raw, SCHEMA + 1).expect("a named envelope");
    std::fs::write(dir.join("fauna.bin"), cubarium_voxel::savefile::compress(&later)).unwrap();
}

/// What the rich old colony was built with.
struct Old {
    world: World,
    flora: Flora,
    fauna: Fauna,
    /// The landed colonists: `a` carries meat, `b` a spear, `c` owns a queued terrain op.
    a: u64,
    b: u64,
    c: u64,
    a_load: u64,
    b_spear: Held,
    beacon: u64,
    hunt: u64,
    dig_op: cubarium_voxel_colony::OpId,
    station: u64,
}

/// **A colony mid-work on a seeded authored world.** Four frondgrazers and two littershredders
/// founded; three colonist-lineage bodies that are not colonists (so the colonists' ids are not
/// the ones a re-founded layer gives its colonists); a landing party of three with its store
/// and provisions; a hunters' rack (a station) whose post `a` holds, mustering a party for prey
/// `p` with seats held by `a` and `c`; a hunt beacon whose order is the hunt on `p` (claimed by
/// `b`, with a claim on `p`) and which skips a second frondgrazer; a loose item; `a` carries
/// meat, `b` a spear; `c` owns a queued dig of a surface cell. The fixture checks that this is a
/// valid save of today's build before anything is faked.
fn old_colony() -> Old {
    let mut world = authored(96);
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(config(ArrivalMode::AtFounding, 4, 2));
    habitat::seed(&mut world, &mut flora, &mut fauna);
    fauna.ecs_mut().insert_resource(cubarium_voxel_colony::Geometry::new(world.config()));
    cubarium_voxel_colony::install(&mut fauna).unwrap();
    let prey = bodies(&fauna, Founder::Browser);
    assert!(prey.len() >= 2, "two frondgrazers to hunt and skip: {prey:?}");
    let (p, other) = (prey[0].0, prey[1].0);
    let v = world.config().voxel_m;

    // Three colonist-lineage bodies that are not colonists, on faces near the first prey.
    let sites = habitat::support_sites(&world);
    let near_p: Vec<_> = sites.iter().filter(|s| dist([(f64::from(s.x) + 0.5) * v, f64::from(s.y + 1) * v, (f64::from(s.z) + 0.5) * v], prey[0].1) < 6.0).copied().collect();
    let mut dummies = 0;
    for s in &near_p {
        if dummies == 3 {
            break;
        }
        if let Ok(Placed::Body { .. }) = fauna.place_body(&world, &flora, Founder::Colonist, Spot::Face(*s), BodySpec::default()) {
            dummies += 1;
        }
    }
    assert_eq!(dummies, 3, "three non-colonist bodies placed");

    let (_, landed) = cubarium_voxel_sim::land_layers(&world, &mut flora, &mut fauna, prey[0].1, None, ArrivalAge::Young).expect("a landing");
    assert_eq!(landed, 3, "the party of three landed");
    let [a, b, c]: [u64; 3] = colonist_ids(&fauna).try_into().expect("three colonists");

    let a_load = cubarium_voxel_colony::give_carry(&mut fauna, a, meat(0.1)).unwrap();
    let pc = pose(&fauna, c);
    cubarium_voxel_colony::place_item(&mut fauna, meat(0.2), pc).unwrap();
    let pa = pose(&fauna, a);
    let rack_cell = [(pa[0] / v) as u32, (pa[1] / v) as u32, (pa[2] / v) as u32];
    let rack = cubarium_voxel_colony::place_building(&mut fauna, BuildingKind::HuntersRack, rack_cell, Vec::new(), 0.0).unwrap();
    let beacon = beacons::place(&mut fauna, Terms { kind: BrushKind::Hunt, at: rack_cell, radius: 8.0, crew: None, until: None, dots: None }, true).unwrap();
    let hunt = cubarium_voxel_colony::offer(&mut fauna, DesignationKind::Hunt { animal: p }, None, true).unwrap();

    // `c`'s queued terrain op: a dig of the surface cell under it.
    let dig_site = sites.iter().copied().min_by(|s, t| {
        let at = |s: &cubarium_voxel_sim::Site| [(f64::from(s.x) + 0.5) * v, f64::from(s.y + 1) * v, (f64::from(s.z) + 0.5) * v];
        dist(at(s), pose(&fauna, c)).total_cmp(&dist(at(t), pose(&fauna, c))).then(s.cmp(t))
    });
    let dig_site = dig_site.expect("a face");
    let cell = [dig_site.x, dig_site.y, dig_site.z];
    let expect = world.view().material_at(i64::from(dig_site.x), dig_site.y, dig_site.z);
    let dig_op = cubarium_voxel_colony::request_cell(&mut fauna, cell, expect, Material::Air, None).unwrap();

    let tick = fauna.tick();
    let b_spear;
    let station;
    {
        let ecs = fauna.ecs_mut();
        let mut s = ecs.resource_mut::<ColonyState>();
        let spear_id = s.ids.take();
        let party = s.ids.take();
        b_spear = Held { id: spear_id, stock: Stock::Spears(vec![Spear { wood: Taken { organic: 0.1, mineral: 0.0, energy: 0.4 }, stone: 1, parcels: Vec::new() }]) };
        // The hunt is the beacon's order, claimed by `b`.
        let d = s.designations.get_mut(hunt).unwrap();
        d.status = Status::Claimed(b);
        d.beacon = Some(beacon);
        s.claims.0.insert(Target::Designation(hunt), b);
        s.claims.0.insert(Target::Animal(p), b);
        let bc = s.beacons.get_mut(beacon).unwrap();
        bc.orders.push(BeaconOrder { id: hunt, aims: vec![Aim::Animal(p)], idle: 0, worked: true });
        bc.skip.push(Skip { aim: Aim::Animal(other), until: tick + 1000, stale: false });
        // The rack's post: `a` holds it and musters a party of two for `p`; `c` holds seat 1.
        let st = s.stations.0.iter_mut().find(|st| st.building == rack).expect("the rack's station");
        station = st.id;
        assert!(!st.posts.is_empty(), "the rack has a post");
        st.posts[0].holder = Some(a);
        st.posts[0].muster = Some(Muster { id: party, quarry: p, seats: 2, leader: a, since: tick });
        s.claims.0.insert(Target::Seat { party, seat: 0 }, a);
        s.claims.0.insert(Target::Seat { party, seat: 1 }, c);
        // The dig is `c`'s.
        s.ops.0.get_mut(&dig_op).expect("the dig op is pending").colonist = Some(c);
        assert!(s.pending.queue.contains(&dig_op), "the dig is queued");
        drop(s);
        let e = ecs.resource::<IdIndex>().get(b).unwrap();
        ecs.entity_mut(e).get_mut::<Carry>().unwrap().spear = Some(b_spear.clone());
    }
    fauna.body_mut(b).founder_state.spear_equipped = true;

    // A valid save of today's build: it reads back with its colony.
    saved::decode_fauna(&fauna.save()).expect("the fixture's colony validates");
    Old { world, flora, fauna, a, b, c, a_load, b_spear, beacon, hunt, dig_op, station }
}

// ------------------------------------------------------------------ the whole load

/// **Done means: a save loaded by a build whose animal schema is one higher comes back with its
/// buildings, stores, colonists by name and carries**, through the tools' switch
/// (`saved::load_refounding`). And nothing in the colony names an old animal id afterwards.
#[test]
fn a_later_schema_save_keeps_its_colony_and_releases_every_old_animal_id() {
    let old = old_colony();
    let scratch = Scratch::new("whole");
    let dir = &scratch.0;
    saved::save(dir, &old.world, &old.flora, &old.fauna, 5).unwrap();
    fake_later_fauna(dir);
    let before_files = listing(dir);

    // The plain load refuses it, naming the animal layer.
    let err = saved::load(dir, &[]).err().expect("the plain load refuses a later animal schema");
    let said = err.trim_start_matches(&dir.display().to_string());
    assert!(said.contains("fauna"), "the refusal names the animal layer: {err}");

    let cfg = config(ArrivalMode::ByCapacity, 4, 2);
    let (loaded, report) = saved::load_refounding(dir, &[], &cfg).expect("the switch loads it");
    let report = report.expect("a re-founding report");
    assert_eq!(listing(dir), before_files, "loading wrote nothing into the save");

    assert_eq!(report.found_schema, Some(SCHEMA + 1));
    assert!(report.colony_lost.is_none() && report.landed == 0, "the colony was kept: {report:?}");
    assert_eq!(loaded.world.save(), old.world.save(), "the land and water as saved");
    assert_eq!(loaded.minute, 5);
    saved::driven(&loaded.fauna).expect("every re-founded animal is driven");
    let fauna = &loaded.fauna;

    // Colonists by their old ids, each on a new body.
    let olds = [old.a, old.b, old.c];
    assert_eq!(report.colonists.iter().map(|c| c.0).collect::<Vec<_>>(), olds.to_vec());
    let news: Vec<u64> = report.colonists.iter().map(|c| c.1.expect("a body for each colonist")).collect();
    let mut standing = colonist_ids(fauna);
    standing.sort_unstable();
    let mut want = news.clone();
    want.sort_unstable();
    assert_eq!(standing, want, "the colony's colonists are exactly the new bodies");
    assert!(olds.iter().all(|o| !news.contains(o)), "precondition: new ids differ from old ones ({olds:?} vs {news:?})");
    let new_of = |o: u64| report.colonists.iter().find(|c| c.0 == o).unwrap().1.unwrap();

    // What they carried.
    let (_, job_a, carry_a, _) = cubarium_voxel_colony::colonist(fauna, new_of(old.a)).unwrap();
    assert_eq!(carry_a.load.as_ref().map(|h| h.id), Some(old.a_load), "a's meat in a's new hands");
    assert_eq!(job_a.kind, cubarium_voxel_colony::JobKind::Idle, "jobs in flight dropped");
    let (_, _, carry_b, _) = cubarium_voxel_colony::colonist(fauna, new_of(old.b)).unwrap();
    assert_eq!(carry_b.spear.as_ref(), Some(&old.b_spear), "b's spear in b's new hands");
    assert!(fauna.view().animal(new_of(old.b)).unwrap().founder_state.spear_equipped, "the spear's carrier is armed");
    assert!(!fauna.view().animal(new_of(old.a)).unwrap().founder_state.spear_equipped);

    // Every held stock keeps exactly one owner: none lost, none doubled.
    assert_eq!(held_ids(fauna), held_ids(&old.fauna), "the colony's held stocks, each once");

    // Buildings, stores and their fill, the station, the beacon.
    let was = cubarium_voxel_colony::state(&old.fauna);
    let now = cubarium_voxel_colony::state(fauna);
    assert_eq!(now.buildings, was.buildings, "buildings as saved");
    assert_eq!(now.stores, was.stores, "stores and their fill as saved");
    assert!(now.stations.get(old.station).is_some(), "the rack's station kept");
    let beacon = now.beacons.get(old.beacon).expect("the beacon kept");

    // No colony record names an old animal id.
    let live = |id: u64| news.contains(&id);
    for (t, by) in &now.claims.0 {
        assert!(live(*by), "claim {t:?} held by {by}, not a colonist now");
        assert!(!matches!(t, Target::Animal(_)), "a claim on an old animal: {t:?}");
    }
    assert!(now.reservations.0.keys().all(|by| live(*by)) && now.shunned.keys().all(|(by, _)| live(*by)));
    for d in &now.designations.list {
        assert!(!matches!(d.kind, DesignationKind::Hunt { .. } | DesignationKind::Butcher { .. }), "a hunt or butcher order kept: {d:?}");
        if let Status::Claimed(by) = d.status {
            assert!(live(by), "designation {} claimed by {by}", d.id);
        }
    }
    assert!(now.designations.list.iter().all(|d| d.id != old.hunt));
    assert!(beacon.orders.iter().all(|o| o.id != old.hunt), "the beacon's hunt order dropped: {beacon:?}");
    assert!(beacon.orders.iter().flat_map(|o| &o.aims).chain(beacon.skip.iter().map(|s| &s.aim)).all(|a| !matches!(a, Aim::Animal(_))), "the beacon names no old animal: {beacon:?}");
    for st in &now.stations.0 {
        for post in &st.posts {
            assert!(post.holder.is_none_or(live), "post holder {:?}", post.holder);
            assert!(post.muster.is_none(), "the muster for an old quarry is gone: {post:?}");
            assert!(post.party.as_ref().is_none_or(|p| p.members.iter().all(|m| live(*m))));
        }
    }
    assert!(!now.claims.0.keys().any(|t| matches!(t, Target::Seat { .. })), "no seat of a gone muster");
    for o in now.ops.0.values() {
        assert!(o.colonist.is_none_or(live), "op {} is {:?}'s", o.id, o.colonist);
    }
    assert!(!now.pending.queue.contains(&old.dig_op), "c's queued dig released");
    assert!(now.receipts.0.values().all(|r| r.colonist.is_none_or(live)));

    // The re-founded colony is a valid save: it reads back.
    saved::decode_fauna(&fauna.save()).expect("the re-founded colony validates on reload");
}

/// **A same-schema save is untouched by the switch**: no report, the same animal layer as the
/// plain load, with a colony aboard; its summary is not read (garbage there changes nothing).
#[test]
fn a_same_schema_save_loads_as_before_and_never_reads_its_summary() {
    let old = old_colony();
    let scratch = Scratch::new("same");
    let dir = &scratch.0;
    saved::save(dir, &old.world, &old.flora, &old.fauna, 2).unwrap();
    std::fs::write(dir.join(saved::SUMMARY_FILE), b"\xff not a summary").unwrap();
    let before = listing(dir);
    let plain = saved::load(dir, &[]).expect("today's save loads");
    let (same, report) = saved::load_refounding(dir, &[], &config(ArrivalMode::ByCapacity, 4, 2)).expect("and through the switch");
    assert!(report.is_none(), "no re-founding of a readable save");
    assert_eq!(same.fauna.save(), plain.fauna.save(), "the same animal layer");
    assert_eq!(same.fauna.save(), old.fauna.save(), "as saved");
    assert_eq!(colonist_ids(&same.fauna), colonist_ids(&old.fauna), "colonists keep their ids");
    assert_eq!(listing(dir), before, "loading wrote nothing");
}

/// **Re-founding one save twice gives the same layer** (no hidden clock, address or hash order).
#[test]
fn refounding_one_save_twice_gives_the_same_layers() {
    let old = old_colony();
    let scratch = Scratch::new("twice");
    let dir = &scratch.0;
    saved::save(dir, &old.world, &old.flora, &old.fauna, 1).unwrap();
    fake_later_fauna(dir);
    let cfg = config(ArrivalMode::ByCapacity, 4, 2);
    let (one, r1) = saved::load_refounding(dir, &[], &cfg).unwrap();
    let (two, r2) = saved::load_refounding(dir, &[], &cfg).unwrap();
    assert_eq!(r1, r2);
    assert_eq!(one.fauna.save(), two.fauna.save(), "the animal layer");
    assert_eq!(cubarium_voxel_flora::snapshot::encode(&one.flora), cubarium_voxel_flora::snapshot::encode(&two.flora), "the plant layer");
}

// ------------------------------------------------------------------ the colony's edges

/// The old layer's colony bytes, its animal schema faked one higher, with the colony entry
/// replaced by `colony(bytes)`.
fn later_with_colony(fauna: &Fauna, colony: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let raw = fauna.save();
    let exts = cubarium_voxel_fauna::exts_apart(&raw).unwrap();
    let tail = cubarium_voxel_fauna::trailer(&exts);
    let envelope = &raw[..raw.len() - tail.len()];
    assert_eq!([envelope, &tail[..]].concat(), raw, "the layer is its envelope then its trailer");
    let exts: Vec<(String, Vec<u8>)> =
        exts.into_iter().map(|(n, b)| if n == cubarium_voxel_colony::SAVE_NAME { let b = colony(&b); (n, b) } else { (n, b) }).collect();
    let mut out = retag(envelope, SCHEMA + 1).unwrap();
    out.extend(cubarium_voxel_fauna::trailer(&exts));
    out
}

/// A colony this build cannot read (its entry retagged past `COLONY_SCHEMA`) is lost; the save
/// had colonists, so a landing party comes down with its store, and none of the old buildings
/// (the rack) is there.
#[test]
fn an_unreadable_colony_is_lost_and_a_save_with_colonists_gets_a_landing_party() {
    let old = old_colony();
    let bytes = later_with_colony(&old.fauna, |b| retag(b, cubarium_voxel_colony::COLONY_SCHEMA + 1).unwrap());
    let plan = Refounding::read(&bytes, Some(AnimalSummary::of(&old.fauna)), None, old.world.tick());
    assert!(matches!(plan.colony, ColonyPart::Lost(_)), "the colony does not read");
    let mut flora = old.flora.clone();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity, 4, 2));
    let report = refound(&old.world, &mut flora, &mut fresh, plan);
    assert!(report.colony_lost.is_some(), "the report says the colony was lost: {report:?}");
    assert!(report.colonists.is_empty());
    assert!(report.landed >= 1 && report.landed <= 3, "the party knob's colonists, where there is room: {report:?}");
    assert_eq!(colonist_ids(&fresh).len(), report.landed as usize);
    let s = cubarium_voxel_colony::state(&fresh);
    assert!(!s.stores.0.is_empty(), "the party's store");
    assert!(s.buildings.0.iter().all(|b| b.kind != BuildingKind::HuntersRack), "the lost colony's rack is not there");
    assert_eq!(bodies(&fresh, Founder::Browser).len(), bodies(&old.fauna, Founder::Browser).len(), "the animals re-founded all the same");
}

/// A colony with buildings and a store but no colonists: readable, it comes back without
/// colonists and without a landing party; unreadable, it is lost and still no party comes.
#[test]
fn a_colony_without_colonists_gets_no_landing_party_either_way() {
    let mut world = authored(64);
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(config(ArrivalMode::AtFounding, 2, 0));
    habitat::seed(&mut world, &mut flora, &mut fauna);
    fauna.ecs_mut().insert_resource(cubarium_voxel_colony::Geometry::new(world.config()));
    cubarium_voxel_colony::install(&mut fauna).unwrap();
    let at = bodies(&fauna, Founder::Browser)[0].1;
    let v = world.config().voxel_m;
    let store = cubarium_voxel_colony::place_store(&mut fauna, at, v, 100.0).unwrap();
    cubarium_voxel_colony::provision(&mut fauna, store, 2, 600.0).unwrap();
    cubarium_voxel_colony::place_building(&mut fauna, BuildingKind::HuntersRack, [(at[0] / v) as u32 + 4, (at[1] / v) as u32, (at[2] / v) as u32], Vec::new(), 0.0).unwrap();
    let was = cubarium_voxel_colony::state(&fauna);
    assert!(colonist_ids(&fauna).is_empty());

    let readable = cubarium_voxel::statecodec::retag(&fauna.save(), SCHEMA + 1).unwrap();
    let plan = Refounding::read(&readable, Some(AnimalSummary::of(&fauna)), None, world.tick());
    assert_eq!(plan.saved_colonists, 0);
    let mut fl = flora.clone();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity, 2, 0));
    let report = refound(&world, &mut fl, &mut fresh, plan);
    assert!(report.colony_lost.is_none() && report.landed == 0 && report.colonists.is_empty(), "{report:?}");
    assert!(colonist_ids(&fresh).is_empty(), "no colonists made up");
    let now = cubarium_voxel_colony::state(&fresh);
    assert_eq!((now.buildings, now.stores), (was.buildings.clone(), was.stores.clone()), "its buildings and stores kept");

    let unreadable = later_with_colony(&fauna, |b| retag(b, cubarium_voxel_colony::COLONY_SCHEMA + 1).unwrap());
    let plan = Refounding::read(&unreadable, Some(AnimalSummary::of(&fauna)), None, world.tick());
    let mut fl = flora.clone();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity, 2, 0));
    let report = refound(&world, &mut fl, &mut fresh, plan);
    assert!(report.colony_lost.is_some(), "the colony was lost: {report:?}");
    assert_eq!(report.landed, 0, "no colonists saved, no landing party");
    assert!(colonist_ids(&fresh).is_empty());
}

/// **A colonist record with no face near its saved place** (the tower it stood on is gone in
/// the loaded world) gets no body, and what it carried is set down loose at that place; the
/// others get bodies near theirs.
#[test]
fn a_colonist_whose_place_is_gone_has_its_carry_set_down_there() {
    let (w, h, d) = (32u32, 64u32, 8u32);
    let ground = |world: &mut World| {
        for z in 0..d {
            for x in 0..w {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 1, z, material: Material::Soil });
            }
        }
    };
    let config = VoxelConfig { width: w, height: h, depth: d, voxel_m: 0.25, ..VoxelConfig::default() };
    let mut with_tower = World::empty(config.clone());
    ground(&mut with_tower);
    for y in 2..=48 {
        with_tower.apply(WorldCommand::SetMaterial { x: 16, y, z: 4, material: Material::Rock });
    }
    let mut without = World::empty(config);
    ground(&mut without);
    let flora = Flora::new(Default::default());

    let mut fauna = Fauna::new(config_no_lineages());
    fauna.ecs_mut().insert_resource(cubarium_voxel_colony::Geometry::new(with_tower.config()));
    cubarium_voxel_colony::install(&mut fauna).unwrap();
    let place = |fauna: &mut Fauna, x: u32, y: u32, z: u32| -> u64 {
        let id = match fauna.place_body(&with_tower, &flora, Founder::Colonist, Spot::Face(cubarium_voxel_sim::Site { x, y, z }), BodySpec::default()).unwrap() {
            Placed::Body { id, .. } => id,
            other => panic!("not a body: {other:?}"),
        };
        cubarium_voxel_colony::make_colonist(fauna, id).unwrap();
        id
    };
    let up = place(&mut fauna, 16, 48, 4);
    let left = place(&mut fauna, 4, 1, 4);
    let right = place(&mut fauna, 26, 1, 4);
    let load = cubarium_voxel_colony::give_carry(&mut fauna, up, meat(0.1)).unwrap();
    let saved_at = pose(&fauna, up);
    assert!(saved_at[1] > 1.0 + NEAR_M + SLACK_M, "precondition: the tower top is far above the ground: {saved_at:?}");

    let bytes = retag(&fauna.save(), SCHEMA + 1).unwrap();
    let plan = Refounding::read(&bytes, Some(AnimalSummary::of(&fauna)), None, 0);
    assert!(matches!(plan.colony, ColonyPart::Kept(_)));
    let mut fl = flora.clone();
    let mut fresh = Fauna::new(config_no_lineages());
    let report = refound(&without, &mut fl, &mut fresh, plan);
    assert!(report.colony_lost.is_none(), "{report:?}");
    let got = |o: u64| report.colonists.iter().find(|c| c.0 == o).map(|c| c.1);
    assert_eq!(got(up), Some(None), "no face near the tower's top: no body: {report:?}");
    for (o, was) in [(left, pose(&fauna, left)), (right, pose(&fauna, right))] {
        let n = got(o).flatten().expect("a body near its place");
        assert!(wdist(&without, pose(&fresh, n), was) <= NEAR_M + SLACK_M, "colonist {o} near its saved place");
    }
    assert_eq!(colonist_ids(&fresh).len(), 2);
    let items = cubarium_voxel_colony::items(&fresh);
    let item = items.iter().find(|i| i.stock.id == load).expect("the carried meat lies loose");
    assert!(dist(item.at, saved_at) < 1e-6, "set down at the saved place {saved_at:?}, not {:?}", item.at);
}

fn config_no_lineages() -> FaunaConfig {
    config(ArrivalMode::ByCapacity, 0, 0)
}

// ------------------------------------------------------------------ the animals

/// **Near means near on a wide world.** On a 40 m strip (x wraps), three frondgrazers saved at one place
/// away from where an ordinary arrival puts them: all three come back, most within `NEAR_M` of
/// it (where most of the ordinary arrival's would not be), and every one beyond it is counted
/// elsewhere.
#[test]
fn bodies_come_back_near_their_saved_place_not_where_an_ordinary_arrival_puts_them() {
    let mut world = authored(160);
    let mut flora = Flora::new(Default::default());
    let mut old = Fauna::new(config(ArrivalMode::AtFounding, 8, 0));
    habitat::seed(&mut world, &mut flora, &mut old);
    let saved = bodies(&old, Founder::Browser);

    // Where an ordinary arrival (no saved places) puts three.
    let mut control = Fauna::new(config(ArrivalMode::ByCapacity, 8, 0));
    habitat::install_heuristics(&mut control);
    let mut fl = flora.clone();
    habitat::arrive_near(&world, &mut fl, &mut control, Founder::Browser, 3, &[]);
    let ordinary: Vec<[f64; 3]> = bodies(&control, Founder::Browser).into_iter().map(|b| b.1).collect();
    assert_eq!(ordinary.len(), 3);
    // If the saved place were ignored the bodies would stand where the ordinary arrival puts
    // them; the place is chosen so that most of those are beyond `NEAR_M` of it.
    let far = |p: [f64; 3]| ordinary.iter().filter(|q| wdist(&world, p, **q) > NEAR_M + SLACK_M).count();
    let place = saved.iter().map(|b| b.1).max_by_key(|p| far(*p)).unwrap();
    assert!(2 * far(place) > ordinary.len(), "precondition: most ordinary places are far from the saved one: {place:?} vs {ordinary:?}");

    let summary = AnimalSummary {
        lineages: vec![LineageLine { name: Founder::Browser.name().into(), arrival: "arrived".into(), bodies: 3, at: vec![place.map(|v| v as f32); 3], ..LineageLine::default() }],
        ..AnimalSummary::default()
    };
    let bytes = retag(&old.save(), SCHEMA + 1).unwrap();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity, 8, 0));
    let mut fl = flora.clone();
    let report = refound(&world, &mut fl, &mut fresh, Refounding::read(&bytes, Some(summary), None, 0));
    let now: Vec<[f64; 3]> = bodies(&fresh, Founder::Browser).into_iter().map(|b| b.1).collect();
    assert_eq!(now.len(), 3, "the saved count: {report:?}");
    let row = report.lineages.iter().find(|r| r.0 == Founder::Browser).copied().expect("reported");
    assert_eq!((row.1, row.2), (3, 3), "asked and placed: {row:?}");
    let near = now.iter().filter(|p| wdist(&world, **p, place) <= NEAR_M + SLACK_M).count();
    assert!(2 * near > now.len(), "most near the saved place ({near} of 3): {now:?} vs {place:?}");
    assert!(now.len() - near <= row.3, "every body beyond NEAR_M is counted elsewhere: {row:?}");
    assert_eq!(fresh.arrivals().of(Founder::Browser).state, ArrivalState::Arrived);
}

/// **The summary's arrival word reads with a fallback**: an arrival word this build does not
/// know, on a lineage with nothing left, does not open it arrived (it opens as a new world opens
/// it), and an unknown lineage name with bodies is skipped and named while the rest re-found.
#[test]
fn an_unknown_arrival_word_reads_as_not_arrived() {
    let mut world = authored(64);
    let mut flora = Flora::new(Default::default());
    let mut old = Fauna::new(config(ArrivalMode::AtFounding, 2, 0));
    habitat::seed(&mut world, &mut flora, &mut old);
    let json = br#"{"format": 9, "lineages": [
        {"name": "frondgrazer", "arrival": "arrived", "bodies": 2, "colour": "green"},
        {"name": "littershredder", "arrival": "migrating", "bodies": 0},
        {"name": "glasswing-moth", "arrival": "arrived", "bodies": 5}
    ], "colonists": [], "weather": {"rain": true}}"#;
    let summary = AnimalSummary::from_json(json).expect("unknown fields and words read");
    let bytes = retag(&old.save(), SCHEMA + 1).unwrap();
    let mut fresh = Fauna::new(config(ArrivalMode::ByCapacity, 2, 2));
    let report = refound(&world, &mut flora, &mut fresh, Refounding::read(&bytes, Some(summary), None, 0));
    assert_eq!(report.skipped, vec!["glasswing-moth".to_string()]);
    assert_eq!(bodies(&fresh, Founder::Browser).len(), 2);
    assert_eq!(fresh.arrivals().of(Founder::Browser).state, ArrivalState::Arrived);
    assert!(bodies(&fresh, Founder::Blind).is_empty());
    assert_eq!(fresh.arrivals().of(Founder::Blind).state, ArrivalState::Pending, "an unknown word is not arrived: a new world's roster");
}
