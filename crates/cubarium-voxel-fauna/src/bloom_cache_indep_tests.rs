//! FAUNA-FLOOR, independent pass: the kept bloom list's law, attacked from the writers the
//! implementer's scenes leave out. The expectation is always a whole read of the plant layer
//! as it stands at that read ([`Blooms::bucketed`], the code the list replaced); nothing is
//! pinned. Hand-worked additions: a sip that leaves nectar changes no entry and re-reads only
//! the sipped stand; a sip that drains a flower removes exactly its one entry.
//!
//! Writers covered between two reads: spread plant steps (deaths, births, growth in a slice),
//! the app's planned plant step read in its middle (the Sim reads the flowers between
//! `begin_planned_clocked` and `finish_planned`), sips that leave or drain nectar, a browse,
//! the editor (place, move, remove, fell, excavate, a seed command), a rock roof and a dug
//! cell under a stand, a change of `plant_slices` between two slices of a spread step, a
//! plant-layer clone read with the original's cursor, a reload, and a copy of a reader that
//! goes on reading the original layer. Readers read every event, every third and every
//! eleventh (several plant steps behind) and every fortieth (past the change list's epochs).

use super::super::Blooms;
use super::{BloomCache, PATCH_OFF};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, PlantStage, Site, Species};

const W: u32 = 20;
const D: u32 = 12;
const H: u32 = 14;
const V: f64 = 0.25;
/// The top soil row.
const S: u32 = 3;

fn ground() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 23,
        topology: Topology::Torus,
        day: DayClock { start_hour: 8.5, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=S {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
            }
        }
    }
    world
}

/// Bloomcrowns quick to flower (two across the seams), springturf and a glowcap, the plant
/// clock every 4 ticks spread over `slices`.
fn plants(world: &World, slices: u32) -> Flora {
    let mut config = FloraConfig { step_every: 4, plant_slices: slices, plant_slice_tile: 3, ..FloraConfig::default() };
    config.bloomcrown.nectar_per_s = 0.04;
    config.bloomcrown.nectar_cap = 3e-4;
    let mut flora = Flora::new(config);
    let mut seed = |species: Species, x: i64, z: u32, of_max: f64| {
        let wood = flora.config().species(species).wood_max * of_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species, wood }), "fixture: {species:?} at ({x}, {z})");
    };
    for (x, z, f) in [(1, 1, 0.85), (19, 6, 0.7), (6, 11, 0.9), (10, 4, 0.6), (14, 9, 0.95), (4, 7, 0.3), (16, 1, 0.8)] {
        seed(Species::Bloomcrown, x, z, f);
    }
    for (x, z) in [(8, 2), (12, 3), (2, 10)] {
        seed(Species::Springturf, x, z, 0.5);
    }
    seed(Species::Glowcap, 12, 7, 0.6);
    flora
}

/// One reader and what its reads were.
struct Reader {
    cache: BloomCache,
    block_m: f64,
    every: u32,
    whole: u32,
    patched: u32,
    /// Patched reads whose window held a spread step's splices and listed takes both.
    mixed: u32,
}

impl Reader {
    fn new(every: u32, block_m: f64) -> Reader {
        Reader { cache: BloomCache::default(), block_m, every, whole: 0, patched: 0, mixed: 0 }
    }
}

/// The reader brought up to `flora`, checked against a whole read: the list (entries, order,
/// bits) and its blocks.
fn read(r: &mut Reader, world: &World, flora: &Flora, what: &str) {
    let view = world.view();
    let fv = flora.view();
    let window = match (&r.cache.blooms, r.cache.touch) {
        (Some(_), Some(t)) => fv.touched_since(t).map(|l| (l.splices.is_some(), !l.stands.is_empty())),
        _ => None,
    };
    let whole = Blooms::bucketed(&view, &fv, r.block_m);
    let kept = r.cache.refresh(&view, &fv, r.block_m);
    assert!(
        kept.same_as(&whole),
        "{what}: the kept list is not a whole read's ({} heads kept, {} read whole)",
        kept.0.len(),
        whole.0.len()
    );
    if r.cache.last.whole {
        r.whole += 1;
    } else {
        r.patched += 1;
        r.mixed += u32::from(window == Some((true, true)));
    }
}

/// The flowering bloomcrowns: (site, place, id, nectar), stand order.
fn flowering(flora: &Flora) -> Vec<(Site, cubarium_voxel_flora::FaceLayer, u64, f64)> {
    flora
        .view()
        .stands
        .iter()
        .filter(|s| s.species == Species::Bloomcrown && s.nectar > 0.0)
        .map(|s| (s.site, s.place, s.id, s.nectar))
        .collect()
}

/// A free support face for a plant (no stand on it), searched from `(x, z)`.
fn free_site(world: &World, flora: &Flora, x: u32, z: u32) -> Site {
    for k in 0..W * D {
        let (x, z) = ((x + k) % W, (z + k / W) % D);
        let site = Site { x, y: S, z };
        if flora.view().stands.iter().all(|s| (s.site.x, s.site.z) != (x, z))
            && flora.check_plant_site(world, Species::Bloomcrown, site, PlantStage::Mature).is_ok()
        {
            return site;
        }
    }
    panic!("fixture: no free plant site");
}

#[derive(Clone, Copy, Debug)]
enum Event {
    /// The water and one tick of the plant clock (a slice of a spread step).
    Tick,
    /// The app's order: the plant step begun, every reader reads, then the step's reads,
    /// drink and finish, and the drink settled.
    PlannedTick,
    /// Half the nectar of the first flowering bloomcrown.
    SipSome,
    /// All the nectar of the last flowering bloomcrown.
    SipAll,
    Browse,
    Place,
    Move,
    Remove,
    Fell,
    Excavate,
    Seed,
    /// `plant_slices` replaced by this.
    Slices(u32),
    /// The readers read a clone of the layer, then the original again.
    Clone,
    Reload,
    /// Rock over the first flowering bloomcrown (a roof two cells above its face).
    Roof,
    /// The soil cell under the last flowering bloomcrown dug out.
    Dig,
}

fn script() -> Vec<Event> {
    use Event::*;
    let mut s = Vec::new();
    let ticks = |s: &mut Vec<Event>, n: usize, planned: bool| s.extend(std::iter::repeat_n(if planned { PlannedTick } else { Tick }, n));
    ticks(&mut s, 6, false);
    s.extend([SipSome, SipAll, Tick, SipSome, Tick, Tick, Browse, SipAll, Tick]);
    ticks(&mut s, 5, true);
    s.extend([SipSome, PlannedTick, SipAll, PlannedTick, Place, Tick, SipSome, Move, Tick, Remove, Tick, Tick]);
    s.extend([Slices(1), Tick, SipSome, Tick, Slices(2), Tick, SipAll, Tick, Tick, Slices(4), Tick, Tick]);
    s.extend([Clone, SipSome, Tick, Fell, Tick, Excavate, Tick, Seed, Tick, Roof, Tick, Tick, Dig, Tick, Tick]);
    s.extend([Reload, Tick, SipSome, Tick, SipAll, PlannedTick, PlannedTick, Tick]);
    ticks(&mut s, 30, false);
    s.extend([SipSome, SipAll]);
    s
}

/// **After every writer of a stand, the kept list is a whole read's** (module note), with the
/// plants stepped at `threads`.
fn kept_list_follows_every_writer(threads: usize) {
    let mut world = ground();
    let mut flora = plants(&world, 4);
    for _ in 0..16 {
        world.step();
        flora.step_clocked(&mut world, threads);
    }
    assert!(flowering(&flora).len() >= 3, "fixture: bloomcrowns in flower ({})", flowering(&flora).len());
    let mut readers = [Reader::new(1, 1.0), Reader::new(3, 2.0), Reader::new(11, 0.5), Reader::new(40, 1.0)];
    // A copy of the first reader taken mid-run, reading on beside it.
    let mut copy: Option<Reader> = None;
    let (mut sip_some, mut sip_all) = (0, 0);
    for (n, event) in script().into_iter().enumerate() {
        let n = n as u32 + 1;
        let what = format!("{threads} threads, event {n} ({event:?})");
        let before = Blooms::bucketed(&world.view(), &flora.view(), 1.0).0.len();
        // Whether the first reader's window holds only this event (it read after the last one).
        let mut only_this = true;
        match event {
            Event::Tick => {
                world.step();
                flora.step_clocked(&mut world, threads);
            }
            Event::PlannedTick => {
                world.step();
                let step = flora.begin_planned_clocked(&world, threads);
                for r in readers.iter_mut() {
                    read(r, &world, &flora, &format!("{what}, read inside the plant step"));
                }
                if let Some(mut step) = step {
                    flora.read_planned(&mut step, &world, threads);
                    flora.plan_drink(&mut step, &world, threads);
                    flora.finish_planned(step, &world, threads);
                }
                flora.settle_drink(&mut world);
                only_this = false;
            }
            Event::SipSome => {
                let (site, place, _, nectar) = flowering(&flora)[0];
                assert!(flora.take_stand_nectar_in(site, place, 0.5 * nectar).is_some(), "fixture: a sip");
                assert!(flora.view().stand_in(site, place).is_some_and(|s| s.nectar > 0.0), "fixture: nectar left");
            }
            Event::SipAll => {
                let (site, place, _, nectar) = *flowering(&flora).last().expect("fixture: a flower");
                assert!(flora.take_stand_nectar_in(site, place, 2.0 * nectar + 1.0).is_some(), "fixture: a sip");
                assert!(flora.view().stand_in(site, place).is_some_and(|s| s.nectar == 0.0), "fixture: drained");
            }
            Event::Browse => {
                let (site, ..) = flowering(&flora)[0];
                let _ = flora.take_foliage(site, 1e-3);
            }
            Event::Place => {
                let site = free_site(&world, &flora, 3, 3);
                flora.place_plant(&world, Species::Bloomcrown, site, PlantStage::Mature).expect("fixture: placed");
            }
            Event::Move => {
                let (_, _, id, _) = flowering(&flora)[0];
                let to = free_site(&world, &flora, 15, 5);
                let _ = flora.move_stand(&world, id, to);
            }
            Event::Remove => {
                let (_, _, id, _) = *flowering(&flora).last().expect("fixture: a flower");
                flora.remove_stand(&world, id).expect("fixture: removed");
            }
            Event::Fell => {
                let (_, _, id, _) = flowering(&flora)[0];
                let _ = flora.fell_stand(id);
            }
            Event::Excavate => {
                let (site, ..) = *flowering(&flora).last().expect("fixture: a flower");
                flora.excavate(site);
            }
            Event::Seed => {
                let site = free_site(&world, &flora, 9, 8);
                let wood = flora.config().species(Species::Bloomcrown).wood_max * 0.9;
                let (x, z) = (i64::from(site.x), site.z);
                assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood }), "fixture: seeded");
            }
            Event::Slices(k) => {
                let config = FloraConfig { plant_slices: k, ..flora.config().clone() };
                flora.replace_config(config).expect("fixture: the slices change");
            }
            Event::Clone => {
                // A copy of the first reader, holding the original layer's cursor.
                copy = Some(Reader { cache: readers[0].cache.clone(), ..Reader::new(2, 1.0) });
                let mut twin = flora.clone();
                // A sip on the twin moves nothing of the original.
                if let Some(&(site, place, _, nectar)) = flowering(&twin).first() {
                    assert!(twin.take_stand_nectar_in(site, place, nectar).is_some());
                }
                for r in readers.iter_mut() {
                    read(r, &world, &twin, &format!("{what}, the twin"));
                }
                only_this = false;
            }
            Event::Reload => {
                world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("world reloads");
                flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world)
                    .expect("plants reload");
            }
            Event::Roof => {
                let (site, ..) = flowering(&flora)[0];
                for dx in -1..=1i64 {
                    let x = (i64::from(site.x) + dx).rem_euclid(i64::from(W));
                    world.apply(WorldCommand::SetMaterial { x, y: site.y + 2, z: site.z, material: Material::Rock });
                }
            }
            Event::Dig => {
                let (site, ..) = *flowering(&flora).last().expect("fixture: a flower");
                world.apply(WorldCommand::SetMaterial { x: i64::from(site.x), y: site.y - 1, z: site.z, material: Material::Air });
            }
        }
        for (k, r) in readers.iter_mut().enumerate() {
            if n % r.every == 0 {
                read(r, &world, &flora, &format!("{what}, reader {k}"));
            }
        }
        if let Some(c) = copy.as_mut()
            && n % c.every == 0
        {
            read(c, &world, &flora, &format!("{what}, the copied reader"));
        }
        // Hand-worked: a sip that leaves nectar changes no entry and moves one stand; one
        // that drains a flower takes exactly its entry away.
        let first = &readers[0];
        if only_this && matches!(event, Event::SipSome) {
            assert!(!first.cache.last.whole, "{what}: a sip is read from the change list");
            assert_eq!(first.cache.last.stands, 1, "{what}: only the sipped stand is read again");
            assert!(!first.cache.last.blocks, "{what}: no entry changed, the blocks are kept");
            assert_eq!(first.cache.blooms.as_ref().expect("held").0.len(), before, "{what}: every head kept");
            sip_some += 1;
        }
        if only_this && matches!(event, Event::SipAll) {
            assert!(!first.cache.last.whole, "{what}: a sip is read from the change list");
            assert_eq!(first.cache.blooms.as_ref().expect("held").0.len(), before - 1, "{what}: the drained head is gone");
            sip_all += 1;
        }
    }
    let [fast, mid, slow, late] = &readers;
    eprintln!(
        "{threads} threads: whole/patched/mixed: every {}/{}/{}, third {}/{}/{}, eleventh {}/{}/{}, fortieth {}/{}/{}",
        fast.whole, fast.patched, fast.mixed, mid.whole, mid.patched, mid.mixed, slow.whole, slow.patched, slow.mixed, late.whole,
        late.patched, late.mixed
    );
    assert!(sip_some >= 5 && sip_all >= 5, "fixture: the sips were each read alone ({sip_some}, {sip_all})");
    assert!(fast.patched > 20 && mid.patched > 5 && slow.patched > 0, "the readers brought their lists up from the change list");
    assert!(mid.mixed > 0 || slow.mixed > 0, "no read brought a list up through a spread step's splices and listed takes together");
    assert!(copy.is_some_and(|c| c.patched > 0), "the copied reader read the original layer from the change list");
}

#[test]
fn kept_list_follows_every_writer_one_thread() {
    kept_list_follows_every_writer(1);
}

#[test]
fn kept_list_follows_every_writer_eight_threads() {
    kept_list_follows_every_writer(8);
}

/// Bellwings among the flowers, every founder active.
fn flyers(world: &World) -> Fauna {
    let mut fc = FaunaConfig::default();
    for f in Founder::ALL {
        fc.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(fc);
    for (k, (x, z)) in [(2i64, 1u32), (18, 6), (6, 10), (11, 4), (13, 9), (5, 7), (16, 2), (9, 11)].into_iter().enumerate() {
        let stores = StartingStores { body: 1.0, reserve: 0.3 };
        assert!(
            fauna.apply(world, Command::IntroduceFounder { x, z, founder: Founder::Bellwing, stores, heading_rad: 0.7 * k as f64 }),
            "fixture: a bellwing"
        );
    }
    let teachers = fauna.config.teachers;
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    for id in ids {
        assert!(fauna.set_controller(id, crate::heuristic(Founder::Bellwing, teachers)));
    }
    fauna
}

/// A run in the app's order (the Sim's bio leg): the water, the plant step begun, the
/// animals' begin, the plants' reads and the animals' reads (where the flowers are read),
/// the drink planned, the plant step finished, the animals' act, the drink settled. Every
/// tick: the three layers' saves, and (kept list on) the held list checked against a whole
/// read of the layer the animals read.
fn app_run(slices: u32, threads: usize, kept: bool) -> (Vec<[Vec<u8>; 3]>, u32) {
    let mut world = ground();
    let mut flora = plants(&world, slices);
    let mut fauna = flyers(&world);
    PATCH_OFF.with(|c| c.set(!kept));
    let mut out = Vec::new();
    let mut patched = 0;
    for tick in 0..48 {
        world.step();
        let step = flora.begin_planned_clocked(&world, threads);
        let t = fauna.begin_tick(&world, &mut flora);
        if let Some(mut step) = step {
            flora.read_planned(&mut step, &world, threads);
            fauna.read_tick(&t, &world, &flora, None, threads);
            if kept {
                patched += held_is_whole(&fauna, &world, &flora, &format!("{slices} slices, {threads} threads, tick {tick}"));
            }
            flora.plan_drink(&mut step, &world, threads);
            flora.finish_planned(step, &world, threads);
        } else {
            fauna.read_tick(&t, &world, &flora, None, threads);
            if kept {
                patched += held_is_whole(&fauna, &world, &flora, &format!("{slices} slices, {threads} threads, tick {tick}"));
            }
        }
        fauna.finish_tick(t, &world, &mut flora);
        flora.settle_drink(&mut world);
        out.push([fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)]);
    }
    PATCH_OFF.with(|c| c.set(false));
    (out, patched)
}

/// The animals' held list, brought up to the layer they just read (nothing moved since their
/// read, so a copy of it brought up adds nothing): a whole read's. 1 when that was a patch.
fn held_is_whole(fauna: &Fauna, world: &World, flora: &Flora, what: &str) -> u32 {
    let mut c = fauna.core().blooms.clone();
    if c.blooms.is_none() {
        return 0;
    }
    let block_m = fauna.config.maps.bloom_block_m;
    let whole = Blooms::bucketed(&world.view(), &flora.view(), block_m);
    let kept = c.refresh(&world.view(), &flora.view(), block_m);
    assert!(kept.same_as(&whole), "{what}: the animals' held list is not a whole read's");
    u32::from(!c.last.whole)
}

/// **In the app's order, the tick with the kept list steps to the world a whole read gives**,
/// tick by tick, all three layers, plants whole and spread, at 1 and 8 threads.
#[test]
fn in_the_apps_order_the_kept_list_steps_to_the_whole_reads_world() {
    for threads in [8usize, 1] {
        for slices in [4u32, 1] {
            let (whole, _) = app_run(slices, threads, false);
            let (kept, patched) = app_run(slices, threads, true);
            for (t, (a, b)) in whole.iter().zip(&kept).enumerate() {
                for (k, layer) in ["animals", "plants", "world"].iter().enumerate() {
                    assert!(a[k] == b[k], "{slices} slices, {threads} threads, tick {t}: the {layer} differ with the kept list");
                }
            }
            eprintln!("{slices} slices, {threads} threads: {patched} held lists checked from the change list");
            assert!(patched > 0, "{slices} slices, {threads} threads: the animals never kept their list across a tick");
        }
    }
}

/// **A flower that dies in a spread plant step leaves the list**: one bloomcrown to each band
/// of `x` (`plant_slice_tile = 0`, four slices), the first in flower buried under rock, then the
/// plant clock run until its band steps. Its band holds no other stand, so the step's edit is
/// a run removed and nothing read again: the list read across it must drop that head (a whole
/// read has one head fewer, worked by hand), as a list read in a later tick does.
#[test]
fn a_flower_buried_in_a_spread_step_leaves_the_list() {
    let mut world = ground();
    let mut config = FloraConfig { step_every: 4, plant_slices: 4, plant_slice_tile: 0, ..FloraConfig::default() };
    config.bloomcrown.nectar_per_s = 0.04;
    config.bloomcrown.nectar_cap = 3e-4;
    let mut flora = Flora::new(config);
    for (x, z) in [(2i64, 3u32), (7, 8), (12, 4), (17, 9)] {
        let wood = flora.config().species(Species::Bloomcrown).wood_max * 0.85;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood }), "fixture: a bloomcrown at ({x}, {z})");
    }
    for _ in 0..16 {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    let lone = |flora: &Flora, x: u32| flora.view().stands.iter().filter(|s| s.site.x / 5 == x / 5).count() == 1;
    let (site, ..) = *flowering(&flora).iter().find(|f| lone(&flora, f.0.x)).expect("fixture: a lone bloomcrown in flower");
    let mut reader = Reader::new(1, 1.0);
    read(&mut reader, &world, &flora, "before the burial");
    let heads = reader.cache.blooms.as_ref().expect("held").0.len();
    world.apply(WorldCommand::SetMaterial { x: i64::from(site.x), y: site.y + 1, z: site.z, material: Material::Rock });
    let mut removed_run = false;
    for tick in 0..4 {
        let cursor = reader.cache.touch.expect("a cursor");
        world.step();
        flora.step_clocked(&mut world, 1);
        let gone = flora.view().stands.iter().all(|s| s.site != site);
        if let Some(sp) = flora.view().touched_since(cursor).and_then(|l| l.splices.map(|s| s.into_owned())) {
            removed_run |= gone && sp.list().iter().any(|s| s.new_len == 0 && s.old_len > 0);
        }
        read(&mut reader, &world, &flora, &format!("tick {tick} after the burial"));
        if gone {
            assert!(!reader.cache.last.whole, "tick {tick}: the list was brought up from the change list");
            assert_eq!(reader.cache.blooms.as_ref().expect("held").0.len(), heads - 1, "tick {tick}: the buried head is gone");
            break;
        }
    }
    assert!(removed_run, "fixture: the buried stand left in a spread step's removed run");
}
