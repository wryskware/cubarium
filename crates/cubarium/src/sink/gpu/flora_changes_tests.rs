//! STEP3-FLORA mechanism checks. Each compares what the description says against what a reader
//! holding the earlier snapshot would need: the next snapshot's flora (stand list, ground and
//! covered faces) recovered from the earlier one and the description alone must be the next
//! snapshot's flora, and the identities it names removed and inserted must be the two lists'
//! set differences. The mark checks compare the encoder's change-only marks with a fresh
//! encoder's. Hand-built plots; every rate a fixture leans on is set here.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::Arc;

use super::super::{PackSnapshot, SnapshotCopier};
use super::*;
use crate::sink::gpu::voxel::encode::{Encoder, FeedImage, mark_a};
use crate::sink::gpu::voxel::feed::{FieldDelta, FieldFeed};
use crate::voxel::model::ModelLibrary;
use crate::voxel::{Lighting, VoxelConfig};
use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, Material, Materials, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{
    Command, CoveredFace, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Ground, Species, Stand, VineSeed,
};

const E: u32 = 40;

fn producer() -> FieldFeed {
    FieldFeed::new(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap()))
}

/// A soil strip `width × depth`, two voxels deep, row `z` wetted to `pore(z)` of its capacity.
fn plot_with(width: u32, depth: u32, pore: impl Fn(u32) -> f64) -> World {
    plot_at(width, depth, 1.0, pore)
}

/// [`plot_with`] at `voxel_m` metres a voxel.
fn plot_at(width: u32, depth: u32, voxel_m: f64, pore: impl Fn(u32) -> f64) -> World {
    let config = WorldConfig { width, height: 8, depth, voxel_m, seed: 11, rain_m_per_s: 0.0, soil_hold_deg: 0.0, ..WorldConfig::default() };
    let mut world = World::empty(config);
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                if pore(z) > 0.0 {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore(z) * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A wet strip of springturf donors that drop packages beside them (births on every slice's
/// tick), bloomcrowns among them, a dry band whose umbrellafronds starve (deaths), and two
/// latticevines on a rock wall (their faces in the change list); a spread plant step of
/// `slices` slices.
fn busy(slices: u32) -> (World, Flora) {
    busy_at(slices, 1.0)
}

/// [`busy`] at `voxel_m` metres a voxel (the model library is baked at 0.125 and 0.25).
fn busy_at(slices: u32, voxel_m: f64) -> (World, Flora) {
    let (w, d) = (40u32, 12u32);
    let mut world = plot_at(w, d, voxel_m, |z| if z >= 10 { 0.0 } else { 0.6 });
    for x in 14..=22 {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 6, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { step_every: E, plant_slices: slices, voxel_m, ..FloraConfig::default() }.drop_seeds_checked_each_tick();
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    c.species_mut(Species::Umbrellafrond).maintenance *= 1e4;
    let mut flora = Flora::new(c);
    let turf_wood = flora.config().species(Species::Springturf).wood_max;
    for x in (1..i64::from(w)).step_by(4) {
        for z in [1u32, 4, 8] {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood: turf_wood }));
        }
    }
    for x in (3..i64::from(w)).step_by(8) {
        assert!(flora.apply(&world, Command::Seed { x, z: 2, species: Species::Bloomcrown, wood: 0.4 }));
    }
    let alive = flora.config().species(Species::Umbrellafrond).alive_min;
    for x in (0..i64::from(w)).step_by(2) {
        for z in 10..d {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood: alive * 1.0001 }));
        }
    }
    for (root_x, faces) in [(16u32, [16u32, 17]), (20, [20, 19])] {
        let first = Face::new(root_x, 3, 6, FaceDir::PosZ);
        let seed = VineSeed { root: Site { x: root_x, y: 2, z: 7 }, first, reserve: 0.5, lineage: None };
        let id = flora.seed_vine(&world, seed).expect("a founder vine roots at the wall's foot");
        assert!(flora.cover_face(&world, id, Face::new(faces[1], 3, 6, FaceDir::PosZ), 1.0));
        assert!(flora.cover_face(&world, id, Face::new(faces[0], 4, 6, FaceDir::PosZ), 1.0));
    }
    (world, flora)
}

fn tick(flora: &mut Flora, world: &mut World) {
    world.step();
    flora.step_clocked(world, 1);
}

#[test]
fn returning_from_an_unlogged_stand_list_requires_a_whole_read() {
    let (mut world, mut flora) = busy(20);
    tick(&mut flora, &mut world);
    let live = flora.view();
    assert!(live.touched_since(live.touch_cursor()).is_some());
    let mut rows = live.stands.to_vec();
    rows[0].foliage += 1.0;
    let foreign = FloraView { stands: rows.as_slice().into(), ..live };

    let mut track = FloraTrack::default();
    let held = track.fill(foreign, Some(42), None, false);
    let next = track.fill(live, Some(42), Some(&held), false);
    assert_eq!(next.what.err(), Some(Whole::Journal));
    assert!(track.fill(live, Some(42), None, false).what.is_ok());
}

/// What a reader holds of a snapshot's flora.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    stands: Vec<Stand>,
    ground: Vec<Ground>,
    faces: Vec<Option<CoveredFace>>,
}

fn held(snap: &PackSnapshot) -> Held {
    let (_, v, _) = snap.scene_views();
    Held {
        stands: v.stands.to_vec(),
        ground: v.ground.to_vec(),
        faces: (0..v.cover.face_count()).map(|i| v.cover.in_slot(i).copied()).collect(),
    }
}

/// The fields the change list says it does not list (`touched.rs`'s module note), and which no
/// drawing reads.
fn unlisted(mut h: Held) -> Held {
    for s in &mut h.stands {
        s.water_m3 = 0.0;
    }
    for g in &mut h.ground {
        g.fragmented_s = 0.0;
    }
    h
}

/// The reader's step: `was` brought forward by `c`, re-reading only what `c` names from `now`.
fn follow(was: &Held, now: &Held, c: &StandChanges, label: &str) -> Held {
    assert_eq!(c.old_len as usize, was.stands.len(), "{label}: the changes start from the reader's list");
    assert_eq!(c.new_len as usize, now.stands.len(), "{label}: the changes end at the snapshot's list");
    let mut stands: Vec<Option<Stand>> = vec![None; now.stands.len()];
    for (i, s) in was.stands.iter().enumerate() {
        if let Some(j) = c.map(i as u32) {
            assert!(stands[j as usize].is_none(), "{label}: two kept stands map to {j}");
            stands[j as usize] = Some(*s);
        }
    }
    for (j, s) in stands.iter_mut().enumerate() {
        if c.stands.binary_search(&(j as u32)).is_ok() {
            *s = Some(now.stands[j]);
        }
    }
    let stands = stands.into_iter().enumerate().map(|(j, s)| s.unwrap_or_else(|| panic!("{label}: position {j} neither kept nor listed"))).collect();
    let ground = if c.ground_all {
        now.ground.clone()
    } else {
        let mut g = was.ground.clone();
        for &site in &c.ground {
            let at = g.binary_search_by_key(&site, |e| e.site);
            match (now.ground.iter().find(|e| e.site == site), at) {
                (Some(e), Ok(i)) => g[i] = e.clone(),
                (Some(e), Err(i)) => g.insert(i, e.clone()),
                (None, Ok(i)) => {
                    g.remove(i);
                }
                (None, Err(_)) => {}
            }
        }
        g
    };
    let mut faces = was.faces.clone();
    faces.resize(now.faces.len(), None);
    for &s in &c.faces {
        if let Some(f) = faces.get_mut(s as usize) {
            *f = now.faces[s as usize];
        }
    }
    Held { stands, ground, faces }
}

/// The description checked against the two snapshots: followed, the earlier one is the later
/// one; the identities named removed and inserted are the lists' differences.
fn check(was: &Held, now: &Held, c: &StandChanges, label: &str) {
    let got = unlisted(follow(was, now, c, label));
    let want = unlisted(now.clone());
    if got != want {
        let first = got.stands.iter().zip(&want.stands).position(|(a, b)| a != b);
        panic!(
            "{label}: followed flora differs: stands first at {first:?}; ground equal {}; faces equal {}",
            got.ground == want.ground,
            got.faces == want.faces
        );
    }
    let ids = |h: &Held| h.stands.iter().map(|s| s.id).collect::<BTreeSet<u64>>();
    let (a, b) = (ids(was), ids(now));
    assert_eq!(c.removed, a.difference(&b).copied().collect::<Vec<_>>(), "{label}: removed identities");
    assert_eq!(c.inserted, b.difference(&a).copied().collect::<Vec<_>>(), "{label}: inserted identities");
}

/// One fill of `snap` from the live layer through the hosted post's path.
fn post(copier: &mut SnapshotCopier, feed: &mut FieldFeed, world: &World, flora: &Flora, fauna: &Fauna, snap: &mut PackSnapshot) {
    copier.fill_live_scene(&world.view(), flora, fauna, feed, snap);
}

/// **A reader following every fill, and one following every fifth, recover each snapshot's
/// flora from the one before and the description alone, through spread steps with births,
/// deaths and vine faces.** Every fifth fill spans at least two of the plant step's epochs (a
/// slice steps every other tick at 20 slices of 40 ticks); some such window holds both a birth
/// and a death. The tick-by-tick reader must follow (not read whole) on nearly every fill, or
/// the description carries nothing.
#[test]
fn readers_every_fill_and_every_fifth_recover_each_snapshot_through_spread_steps() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut feed = producer();
    // Two posts, each with its own copier and snapshot and a reader taking every snapshot.
    let mut lanes: Vec<(u64, SnapshotCopier, PackSnapshot, FloraReader, Option<Held>, [u32; 3])> =
        [1u64, 5].iter().map(|&every| (every, SnapshotCopier::new(0), PackSnapshot::default(), FloraReader::default(), None, [0u32; 3])).collect();
    let mut both_in_a_window = false;
    for k in 1..=u64::from(3 * E) {
        tick(&mut flora, &mut world);
        for (every, copier, snap, reader, was, counts) in &mut lanes {
            if k % *every != 0 {
                continue;
            }
            post(copier, &mut feed, &world, &flora, &fauna, snap);
            let label = format!("every {every}, tick {k}");
            let d = snap.flora_changes().expect("filled");
            let now = held(snap);
            match (reader.read(&d), was.as_ref()) {
                (FloraSince::Changes(c), Some(w)) => {
                    check(w, &now, c, &label);
                    counts[0] += 1;
                    both_in_a_window |= *every == 5 && !c.removed.is_empty() && !c.inserted.is_empty();
                }
                (FloraSince::Same, _) => panic!("{label}: a new fill is never the same flora"),
                _ => counts[1 + usize::from(was.is_some())] += 1,
            }
            snap.take_feed();
            *was = Some(now);
        }
    }
    let r1 = lanes[0].5;
    assert_eq!(r1[1], 1, "the first fill alone reads whole as the first: {r1:?}");
    assert!(r1[0] * 10 >= (r1[0] + r1[2]) * 9, "the tick-by-tick reader followed on {} fills and read whole on {}", r1[0], r1[2]);
    assert!(lanes[1].5[0] > 0, "the every-fifth reader followed: {:?}", lanes[1].5);
    assert!(both_in_a_window, "fixture: a five-tick window with a birth and a death");
}

/// **A snapshot refilled before any reader took it composes, exactly**: when fills 1 and 2 go
/// into one waiting snapshot, the description of fill 2 runs from fill 0 (the base its reader
/// read), and that reader recovers fill 2's flora from fill 0's and the description alone. A
/// reader that looked at fill 1 without taking the snapshot is told to read whole; looking
/// twice at one fill is told nothing moved.
#[test]
fn a_waiting_snapshot_refilled_composes_from_the_base_its_reader_read() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut feed, mut copier, mut snap) = (producer(), SnapshotCopier::new(0), PackSnapshot::default());
    let mut reader = FloraReader::default();
    post(&mut copier, &mut feed, &world, &flora, &fauna, &mut snap);
    assert_eq!(reader.read(&snap.flora_changes().unwrap()), FloraSince::Whole, "the first fill");
    assert_eq!(reader.peek(&snap.flora_changes().unwrap()), FloraSince::Same, "the same fill again");
    let mut was = held(&snap);
    snap.take_feed();
    let mut followed = 0;
    for round in 0..20 {
        let label = format!("round {round}");
        let base = snap.flora_changes().unwrap().end;
        let mut peeker = reader;
        for fill in 1..=2 {
            for _ in 0..3 {
                tick(&mut flora, &mut world);
            }
            post(&mut copier, &mut feed, &world, &flora, &fauna, &mut snap);
            if fill == 1 {
                // Looks without taking: the snapshot still waits.
                peeker.read(&snap.flora_changes().unwrap());
            }
        }
        let d = snap.flora_changes().unwrap();
        assert_eq!(peeker.peek(&d), FloraSince::Whole, "{label}: the reader of fill 1 reads whole");
        let now = held(&snap);
        match reader.read(&d) {
            FloraSince::Changes(c) => {
                assert_eq!(d.base, Some(base), "{label}: composed from fill 0");
                check(&was, &now, c, &label);
                followed += 1;
            }
            FloraSince::Whole => {}
            FloraSince::Same => panic!("{label}: two fills are never the same flora"),
        }
        was = now;
        snap.take_feed();
    }
    assert!(followed >= 18, "the reader followed {followed} of 20 composed descriptions");
}

/// **The change list's cap, a reader far behind, a command, another layer, another world, a
/// config change and the ground-cover field never read as unchanged**: each makes the next
/// description whole, with its reason; the fill after a whole one follows again.
#[test]
fn overflow_far_behind_commands_other_layers_worlds_configs_and_the_field_read_whole() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut feed, mut copier, mut snap) = (producer(), SnapshotCopier::new(0), PackSnapshot::default());
    let mut next = |copier: &mut SnapshotCopier, world: &World, flora: &Flora, snap: &mut PackSnapshot| -> Result<StandChanges, Whole> {
        post(copier, &mut feed, world, flora, &fauna, snap);
        let d = snap.flora_changes().unwrap();
        let r = d.what.map(|c| c.clone());
        snap.take_feed();
        r
    };
    assert_eq!(next(&mut copier, &world, &flora, &mut snap), Err(Whole::First));
    tick(&mut flora, &mut world);
    assert!(next(&mut copier, &world, &flora, &mut snap).is_ok(), "a spread tick follows");

    // The list's cap: more ground entries than it keeps, between two fills.
    let site = flora.view().ground[0].site;
    let litter = Deposit { kind: DepositKind::Litter, organic: 1e-9, mineral: 0.0, energy: 1e-9 };
    for _ in 0..70_000 {
        assert!(flora.deposit(site, litter));
    }
    assert_eq!(next(&mut copier, &world, &flora, &mut snap), Err(Whole::Journal), "past the list's cap");
    flora.deposit(site, litter);
    let c = next(&mut copier, &world, &flora, &mut snap).expect("one deposit after a whole fill follows");
    assert_eq!(c.ground, vec![site], "the deposit's site, and nothing else");
    assert!(c.stands.is_empty() && c.splices.is_none(), "a ground-only change names no stand");

    // Far behind: more of the spread step's epochs than the list keeps.
    for _ in 0..60 {
        tick(&mut flora, &mut world);
    }
    assert_eq!(next(&mut copier, &world, &flora, &mut snap), Err(Whole::Journal), "more epochs behind than kept");

    // A command begins the list afresh.
    assert!(flora.apply(&world, Command::Seed { x: 0, z: 0, species: Species::Bloomcrown, wood: 0.4 }));
    assert_eq!(next(&mut copier, &world, &flora, &mut snap), Err(Whole::Journal), "after a command");

    // Another layer over the same world: another list.
    let (_, other) = busy(20);
    assert_eq!(next(&mut copier, &world, &other, &mut snap), Err(Whole::Journal), "another layer");
    assert!(next(&mut copier, &world, &flora, &mut snap).is_err(), "and back");

    // A config change.
    let mut c = flora.config().clone();
    c.species_mut(Species::Bloomcrown).maintenance *= 1.5;
    flora.set_config_rebinned(c);
    assert_eq!(next(&mut copier, &world, &flora, &mut snap), Err(Whole::Config), "a config change");
    // The layer may begin its list afresh on the first step after a config change; a later
    // spread tick follows.
    let mut after: Vec<Option<Whole>> = Vec::new();
    for _ in 0..4 {
        tick(&mut flora, &mut world);
        after.push(next(&mut copier, &world, &flora, &mut snap).err());
    }
    assert!(after.iter().all(|w| w.is_none_or(|w| w == Whole::Journal)) && after.contains(&None), "the ticks after: {after:?}");

    // Another world (another runtime identity) at a later tick, the same layer.
    let (mut world2, _) = busy(20);
    while world2.tick() <= world.tick() {
        world2.step();
    }
    assert_eq!(next(&mut copier, &world2, &flora, &mut snap), Err(Whole::World), "another world");
}

/// **The ground-cover field's tufts are merged into the snapshot's stand list** (a second index
/// space): with the field on, every description is whole, so no live index is ever applied to
/// the merged list, while a tuft toggles between two real stands.
#[test]
fn a_tuft_between_two_real_stands_makes_every_description_whole() {
    let mut world = plot_with(12, 4, |_| 0.6);
    let mut flora = Flora::new(FloraConfig { groundcover_field: true, ..FloraConfig::default() });
    for x in [2i64, 6] {
        assert!(flora.apply(&world, Command::Seed { x, z: 1, species: Species::Bloomcrown, wood: 0.4 }));
    }
    let turf = flora.config().species(Species::Springturf).wood_max;
    assert!(flora.apply(&world, Command::Seed { x: 4, z: 1, species: Species::Springturf, wood: turf }));
    assert!(!flora.view().field.is_empty(), "fixture: the turf lives in the field");
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut feed, mut copier, mut snap) = (producer(), SnapshotCopier::new(0), PackSnapshot::default());
    let tuft_site = Site { x: 4, y: 2, z: 1 };
    let mut merged = 0;
    for k in 0..6 {
        if k == 3 {
            // The tuft goes: its cover bitten to nothing.
            flora.take_field_foliage(tuft_site, Species::Springturf, f64::MAX, &(i64::MIN..=i64::MAX));
        }
        tick(&mut flora, &mut world);
        post(&mut copier, &mut feed, &world, &flora, &fauna, &mut snap);
        let d = snap.flora_changes().unwrap();
        if k > 0 && !flora.view().field.is_empty() {
            assert_eq!(d.what.err(), Some(Whole::Field), "fill {k}: the field's view reads whole");
        }
        let (_, v, _) = snap.scene_views();
        merged += usize::from(v.stands.len() > flora.view().stands.len());
        snap.take_feed();
    }
    assert!(merged > 0, "fixture: the snapshot's list held a tuft between the stands");
}

// ---------------------------------------------------------------- the marks-only fast path

fn models(w: &World) -> Arc<ModelLibrary> {
    Arc::new(ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), w.config().voxel_m).unwrap())
}

fn encoder_config(w: &World) -> VoxelConfig {
    VoxelConfig {
        sim: cubarium_session::SimParams { world: w.config().clone(), ..Default::default() },
        lighting: Lighting::Lit,
        ..Default::default()
    }
}

fn marks(image: &FeedImage) -> std::collections::BTreeMap<u32, (u32, Option<crate::sink::gpu::palette::StyleKey>)> {
    image
        .marks
        .iter()
        .map(|(&cell, &word)| (cell, (word & !(255 << 16), image.styles.get(mark_a(word) as usize).copied().flatten())))
        .collect()
}

/// The marks a fresh encoder makes of `snap`'s scene.
fn fresh_marks(cfg: &VoxelConfig, lib: &Arc<ModelLibrary>, snap: &PackSnapshot, now: f64) -> std::collections::BTreeMap<u32, (u32, Option<crate::sink::gpu::palette::StyleKey>)> {
    let (v, f, a) = snap.scene_views();
    let mut fresh = Encoder::new(cfg, lib.clone()).unwrap();
    let mut image = FeedImage::default();
    image.apply(&fresh.encode(&v, f, a, FieldDelta::default(), now));
    marks(&image)
}

/// **The marks-only pass compares no stand and still follows every clock**: through spread
/// steps, a ground-only tick (a seed deposit and nothing else, which draws no mark) and a terrain
/// edit under a covered vine face (the plant step after it drops the face and the vine's marks
/// move), the change-only encoder's marks equal a fresh encoder's after every post.
#[test]
fn marks_only_passes_match_a_fresh_encoding_through_ground_only_ticks_and_vine_edits() {
    let (mut world, mut flora) = busy_at(20, 0.25);
    world.set_wall_clock(Some(123456.0));
    let fauna = Fauna::new(FaunaConfig::default());
    let (cfg, lib) = (encoder_config(&world), models(&world));
    let mut enc = Encoder::new(&cfg, lib.clone()).unwrap();
    let (mut feed, mut copier, mut snap, mut image) = (producer(), SnapshotCopier::new(0), PackSnapshot::default(), FeedImage::default());
    let seed_site = Site { x: 30, y: 2, z: 5 };
    let dug = Face::new(17, 3, 6, FaceDir::PosZ);
    let mut vine_moved = false;
    let (w, h) = (world.config().width, world.config().height);
    let on_wall = |t: u32| (6..=7).contains(&(t / (w * h))) && (15..=18).contains(&(t % w));
    // Past the first plant step after the edit (one every `E` ticks), which drops the dug face.
    for k in 0..E + 8 {
        let mut ground_only = false;
        match k {
            5 => {
                // A ground-only tick: a seed landing, no stand touched, no plant step owed.
                let e = flora.config().species(Species::Bloomcrown).energy_density;
                assert!(flora.deposit_seeds(seed_site, Species::Bloomcrown, 0.02, 0.003, e * 0.02));
                ground_only = true;
            }
            12 => {
                // An edit under a covered vine face: the wall cell it climbs is dug.
                assert!(flora.view().cover.face(dug).is_some(), "fixture: the vine covers the face before the edit");
                world.apply(WorldCommand::SetMaterial { x: 17, y: 3, z: 6, material: Material::Air });
            }
            _ => {}
        }
        if !ground_only {
            tick(&mut flora, &mut world);
        }
        post(&mut copier, &mut feed, &world, &flora, &fauna, &mut snap);
        let d = snap.flora_changes().unwrap();
        if let (true, Some(c)) = (ground_only, d.changes()) {
            assert!(c.ground.contains(&seed_site) && c.stands.is_empty() && c.splices.is_none(), "the ground-only post names its site and no stand: {c:?}");
        }
        let now = f64::from(k) * 0.05;
        let packet = enc.encode_snapshot(&mut snap, now);
        if k >= 12 {
            vine_moved |= packet.marks.cells.iter().any(|&t| on_wall(t));
        }
        if k == 11 {
            assert!(image.marks.keys().any(|&t| on_wall(t)), "fixture: the vine marks its wall before the edit");
        }
        image.apply(&packet);
        assert_eq!(marks(&image), fresh_marks(&cfg, &lib, &snap, now), "marks after post {k}");
    }
    assert!(flora.view().cover.face(dug).is_none(), "fixture: a plant step after the edit dropped the dug face");
    assert!(vine_moved, "fixture: the edit moved marks on the vine's wall");
}

#[test]
fn scene_stands_keep_shifted_runs_and_follow_composed_edits() {
    use super::super::copy_stands;
    use cubarium_voxel_flora::TouchedSince;
    use std::borrow::Cow;

    let (_, flora) = busy(20);
    let plant = |id| Stand { id, ..flora.view().stands[0] };
    let mut live: Vec<_> = (0..1024).map(plant).collect();
    let mut snap = PackSnapshot::default();
    let patch = |snap: &mut PackSnapshot, live: &[Stand], edits: Splices, hits: &[u32]| {
        let t = TouchedSince {
            stands: Cow::Borrowed(hits), ground: &[], faces: &[], splices: Some(Cow::Owned(edits)),
            ground_all: false, sight_stands: Cow::Borrowed(&[]), sight_ground: &[], sight_splices: None,
        };
        let f = &mut snap.flora;
        let count = copy_stands(&mut f.stands, &mut f.stand_head, live, Some(&t));
        assert_eq!(snap.scene_views().1.stands, live);
        count
    };
    let f = &mut snap.flora;
    let initial = copy_stands(&mut f.stands, &mut f.stand_head, &live, None);
    assert_eq!(initial.copied, f.stands.len(), "include prefix initialization");
    let old = f.stands.as_ptr();
    live.insert(3, plant(1024));
    let insert = patch(&mut snap, &live, Splices::inserting(live.len(), &[3]), &[]);
    assert_eq!((insert.copied, insert.avoided), (4, 1018));
    assert_eq!(snap.flora.stands.as_ptr(), old, "no reallocation");
    live.remove(3);
    let remove = patch(&mut snap, &live, Splices::removing(1025, &[3]), &[]);
    assert_eq!((remove.copied, remove.avoided), (3, 1018));

    // A reused packet missed a death, growth, two births and a repeated bite.
    live.remove(10);
    live[20].wood += 1.0;
    live.insert(800, plant(1025));
    live.insert(801, plant(1026));
    live[300].foliage += 1.0;
    let edits = Splices::removing(1024, &[10])
        .then(&Splices::rereading(1023, [20..21]))
        .then(&Splices::inserting(1025, &[800, 801]));
    let count = patch(&mut snap, &live, edits, &[300, 300]);
    assert_eq!(count.copied, 10 + 1 + 225 + 2);
    live[0].wood += 1.0;
    let mismatch = patch(&mut snap, &live, Splices::identity(1), &[]);
    assert_eq!(mismatch.copied, snap.flora.stands.len(), "broken chain copies whole");
    let gone: Vec<_> = (0..live.len()).collect();
    patch(&mut snap, &[], Splices::removing(live.len(), &gone), &[]);
    patch(&mut snap, &live, Splices::inserting(live.len(), &gone), &[]);
}

#[test]
fn live_scene_shares_quiet_glow_and_copies_only_touched_records() {
    let (world, mut flora) = busy_at(20, 0.25);
    use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(&world, AnimalCommand::IntroduceFounder {
        x: 3, z: 1, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    let mut snap = PackSnapshot::default();
    let mut copier = SnapshotCopier::new(0);
    let mut feed = producer();
    let mut enc = Encoder::new(&encoder_config(&world), models(&world)).unwrap();
    let site = flora.view().stands[0].site;
    let litter = Deposit { kind: DepositKind::Litter, organic: 0.25, mineral: 0.0, energy: 0.25 };
    assert!(flora.deposit(site, litter));
    let mut last_glow = None;
    for k in 0..3 {
        if k == 2 {
            let stand = *flora.view().stand_at(site).unwrap();
            assert!(flora.take_foliage(site, stand.foliage * 0.4).is_some());
            assert!(flora.deposit(site, litter));
        }
        copier.fill_live_scene(&world.view(), &flora, &fauna, &mut feed, &mut snap);
        let (_, f, a) = snap.scene_views();
        let live = flora.view();
        assert_eq!(f.stands, live.stands);
        assert_eq!(f.ground, live.ground);
        assert!(!std::ptr::eq(f.cover, live.cover), "a packet leaves the step its working cover");
        assert!(f.cover.iter().eq(live.cover.iter()));
        assert_eq!(f.cover.vines(), live.cover.vines());
        assert!(std::ptr::eq(a.larvae, fauna.view().larvae));
        assert!(std::ptr::eq(a.animals, fauna.view().animals));
        assert!(std::ptr::eq(a.config, fauna.view().config));
        assert!(std::ptr::eq(a.clutches, fauna.view().clutches));
        assert!(std::ptr::eq(a.colony_events, fauna.view().colony_events));
        assert!(std::ptr::eq(f.burrs, live.burrs));
        let packet = enc.encode_snapshot(&mut snap, f64::from(k) * 0.05);
        if k > 0 {
            assert!(Arc::ptr_eq(last_glow.as_ref().unwrap(), packet.glow.as_ref().unwrap()));
        }
        if k > 0 && crate::sink::gpu::pack_timer::enabled() {
            let count = |name| snap.copy_parts().iter().find(|p| p.0 == name).unwrap().1 as usize;
            let want = usize::from(k == 2);
            assert_eq!(count("#copied stand records"), want);
            assert_eq!(count("#copied ground records"), want);
            let phases = crate::sink::gpu::pack_timer::phases();
            let sites = phases.iter().rfind(|p| p.0 == "#mark sites").unwrap().1 as usize;
            assert_eq!(sites, want);
            eprintln!("animal bytes before {} after 0; mark sites before {} after {sites}",
                std::mem::size_of_val(fauna.view().animals), live.ground.len());
            eprintln!("scene records before {}/{} after {}/{}; stand bytes {}/{}",
                live.stands.len(), live.ground.len(), want, want,
                std::mem::size_of::<Stand>() * live.stands.len(), want * std::mem::size_of::<Stand>());
        }
        last_glow = packet.glow;
    }
    let held_count = snap.scene_views().2.animals.len();
    assert!(fauna.apply(&world, AnimalCommand::IntroduceFounder {
        x: 4, z: 1, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    assert_eq!(fauna.view().animals.len(), held_count + 1);
    assert_eq!(snap.scene_views().2.animals.len(), held_count);
}

/// STEP3-FLORA-TESTS: the independent pass's tests, on these fixtures.
#[path = "flora_changes_independent_tests.rs"]
mod independent;

/// SIM2RENDER-TESTS: the independent pass's checks of packing by change, on these fixtures.
#[path = "sim2render_independent_tests.rs"]
mod sim2render;

/// APP-POST: the post's cuts against what they replaced, on these fixtures.
#[path = "app_post_tests.rs"]
mod app_post;

/// APP-POST-TESTS: the independent pass on the lane's stale buffers and the listed ground copy.
#[path = "app_post_independent_tests.rs"]
mod app_post_independent;
