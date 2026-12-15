//! **BEACON-PATCH: the beacons patched by change are a full build's.** On a spread plant clock
//! (the plant layer stepped in slices, the beacons indexed by cells) the cached beacons are
//! patched from the plants' change list each tick: a stand whose wood moved is read afresh
//! where it stands, a flower that refilled or a glowcap that grew caps again takes its share
//! back, and the full build is left for a change of terrain, a load or a hand-made command.
//! Whatever path answered, the list must be the one a full build gives at that tick, to the
//! bit and in order, with the same shares, and every query (the strongest flowers, a smell
//! floor, the beacons near a point) must answer as the full build's.
//!
//! A small world: a plain with a rock wall under a latticevine in flower, bloomcrowns,
//! lanternberries and glowcaps, the plant layer in seven slices on a short clock, withdrawals
//! of every kind between ticks. Through it: the plants' own growth, flowers opening, emptying
//! and refilling, the vine covering and clearing faces; a rock over a flower (part of the sky
//! memo cleared), a roof over everything (all of it), the plant layer saved and loaded (its
//! blooms unindexed until it steps), and the world cloned and carried on. No tuned number is
//! asserted: the counts asserted are of the paths the fixture must reach.

use super::*;
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};

const V: f64 = 0.25;
const W: u32 = 40;
const H: u32 = 24;
const D: u32 = 16;
const SURFACE_Y: u32 = 3;
const WALL_X: u32 = 26;

/// A small deterministic stream (test inputs, not ecology).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

/// The plain, its wall, vine and stands, on a spread clock of `step_every` ticks over seven
/// slices; grown a while so that flowers hold nectar. `(world, flora, vine faces, flowering
/// stand sites, glowcap sites)`.
fn spread_scene(seed: u64, step_every: u32) -> (World, Flora, Vec<Face>, Vec<Site>, Vec<Site>) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in SURFACE_Y + 1..=SURFACE_Y + 8 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    // Soil at field capacity: the stands grow.
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc_m3 = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc_m3 });
            }
        }
    }
    let mut fc = FloraConfig { step_every, plant_slices: 7, plant_slice_tile: 4, ..FloraConfig::default() };
    // Bloomcrowns drown in a film of water (the flood event).
    fc.species_mut(Species::Bloomcrown).drown_depth_m = 1e-4;
    // Flowers that fill and empty within the run (the stands' own clock opens and closes them).
    for sp in [Species::Bloomcrown, Species::Lanternberry] {
        fc.species_mut(sp).nectar_per_s = 1e-3;
        fc.species_mut(sp).nectar_cap = 2e-3;
    }
    let mut flora = Flora::new(fc);
    let (mut flowering, mut glowcaps) = (Vec::new(), Vec::new());
    let mut taken = std::collections::BTreeSet::new();
    for k in 0..30 {
        let (x, z) = loop {
            let x = rng.below(u64::from(WALL_X - 2)) as u32;
            let z = rng.below(u64::from(D)) as u32;
            if taken.insert((x, z)) {
                break (x, z);
            }
        };
        let species = match k % 3 {
            0 => Species::Bloomcrown,
            1 => Species::Lanternberry,
            _ => Species::Glowcap,
        };
        // Young wood: the stands grow through the run, so their heads move.
        let wood = flora.config().species(species).wood_max * (0.3 + 0.5 * rng.unit());
        let site = Site { x, y: SURFACE_Y, z };
        if species == Species::Glowcap {
            let caps = flora.config().mycelium.troop_min_kg;
            flora.seed_troop(&world, site, caps, caps).unwrap();
            glowcaps.push(site);
        } else if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }) {
            flowering.push(site);
        }
    }
    let first = Face::new(WALL_X, SURFACE_Y + 1, 0, FaceDir::NegX);
    let id = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X - 1, y: SURFACE_Y, z: 0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine founder");
    let mut faces = vec![first];
    for z in 0..D {
        for y in SURFACE_Y + 1..=SURFACE_Y + 5 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && rng.below(4) != 0 && flora.cover_face(&world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    for &f in &faces {
        if rng.below(3) == 0 {
            assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit())), "fixture: a flower on {f:?}");
        }
    }
    for _ in 0..3 * step_every {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    // Flowers open again where the growing closed them all.
    if flora.view().cover.flowers().next().is_none() {
        for &f in &faces {
            if flora.view().cover.face(f).is_some() {
                assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit())), "fixture: a flower on {f:?}");
            }
        }
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    assert!(flora.view().stands.iter().any(|s| s.nectar > 0.0), "fixture: a stand in flower");
    assert!(flora.view().cover.flowers().next().is_some(), "fixture {seed}: a vine face in flower ({} faces covered)", flora.view().cover.face_count());
    assert!(!glowcaps.is_empty(), "fixture: glowcaps");
    (world, flora, faces, flowering, glowcaps)
}

/// Withdrawals of every kind a consumer makes: sips (some to empty) at stands and vine
/// faces, caps grazed (some bare), mycelium taken.
fn withdraw(rng: &mut Rng, flora: &mut Flora, faces: &[Face], flowering: &[Site], glowcaps: &[Site]) {
    for _ in 0..3 {
        let s = flowering[rng.below(flowering.len() as u64) as usize];
        let want = if rng.below(3) == 0 { 1e9 } else { 2e-4 * rng.unit() };
        let _ = flora.take_stand_nectar(s, want);
    }
    for _ in 0..3 {
        let f = faces[rng.below(faces.len() as u64) as usize];
        let want = if rng.below(2) == 0 { 1e9 } else { 3e-5 * rng.unit() };
        let _ = flora.take_nectar(f, want);
    }
    for _ in 0..2 {
        let g = glowcaps[rng.below(glowcaps.len() as u64) as usize];
        let want = if rng.below(3) == 0 { 1e9 } else { 1e-3 * rng.unit() };
        if rng.below(2) == 0 {
            if let Some(net) = flora.view().troop_at(g) { let _ = flora.take_caps(net, want); }
        } else {
            let _ = flora.take_ground_mycelium(g, 1e-3 * rng.unit());
        }
    }
}

/// A beacon with its floats as bits: equality is bit for bit.
fn bits(b: &Beacon) -> (BeaconKind, [u64; 5], bool, u64) {
    (b.kind, [b.x, b.y_m, b.z, b.sky, b.power].map(f64::to_bits), b.moving, b.body)
}

/// `cached` is, entry for entry and query for query, the full build `fresh`.
fn assert_full_build(cached: &Beacons, fresh: &Beacons, world: &World, rng: &mut Rng, what: &str) {
    let list = |b: &Beacons| b.list.iter().map(bits).collect::<Vec<_>>();
    let shares = |b: &Beacons| b.scent.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(list(cached), list(fresh), "{what}: the list");
    assert_eq!(shares(cached), shares(fresh), "{what}: the shares");
    let (g, (w, d, v)) = (cached.grid.as_ref().expect("a spread clock's cells"), cached.grid_dims.expect("dims"));
    assert!(g.same_as_live(&cached.built, &cached.built_scent, Some(&cached.live), w, d, v), "{what}: the cells are their build's");
    let ring = world.view().config.wrap_m();
    let top = f64::from(SURFACE_Y + 10) * V;
    for _ in 0..12 {
        let p = (rng.unit() * f64::from(W) * V, f64::from(SURFACE_Y) * V + rng.unit() * (top - f64::from(SURFACE_Y) * V), rng.unit() * f64::from(D) * V);
        for (spread, limit) in [(0.3, 1), (0.8, 6), (2.0, 40)] {
            let threshold = 1e-4 * rng.unit();
            let strongest = |b: &Beacons| -> Vec<_> { b.strongest_flowers(p, ring, V, 1.0, spread, 1.0, threshold, limit).into_iter().map(|i| bits(&b.list[i])).collect() };
            assert_eq!(strongest(cached), strongest(fresh), "{what}: the strongest flowers at {p:?}");
            for floor in [1e-3, 0.05, 0.5, 2.0] {
                assert_eq!(
                    cached.flowers_reach_floor(p, ring, V, 1.0, spread, 1.0, threshold, floor),
                    fresh.flowers_reach_floor(p, ring, V, 1.0, spread, 1.0, threshold, floor),
                    "{what}: the floor {floor} at {p:?}"
                );
            }
        }
        let r = 0.5 + 3.0 * rng.unit();
        let near = |b: &Beacons| -> Vec<_> {
            b.nearby(p, ring, r)
                .into_iter()
                .map(|i| b.list[i])
                .filter(|x| {
                    let (dx, dz) = ring.delta((p.0, p.2), (x.x, x.z));
                    let dy = x.y_m - p.1;
                    (dx * dx + dy * dy + dz * dz).sqrt() <= r
                })
                .map(|x| bits(&x))
                .collect()
        };
        assert_eq!(near(cached), near(fresh), "{what}: the beacons within {r} of {p:?}");
    }
}

/// What happens to the world between two ticks of the run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    /// A rock over a flowering stand: part of the sky memo cleared.
    Rock,
    /// A roof over every column: the whole sky memo cleared.
    Roof,
    /// The plant layer saved and loaded (its blooms unindexed until it steps).
    Load,
    /// The world, the plants and the beacons cloned, the run carried on in the clone.
    Clone,
    /// Water poured over the bloomcrowns (which drown in a film of it): stands die in the
    /// plants' own steps, beacons among them.
    Flood,
}

/// The run: `ticks` ticks of withdrawals and plant steps, `events` at their ticks; after each
/// tick the patched beacons against a fresh full build. Returns the patched beacons and the
/// stand count at the start and the end.
fn run(seed: u64, step_every: u32, ticks: u32, events: &[(u32, Event)]) -> (Beacons, (usize, usize)) {
    let (mut world, mut flora, faces, flowering, glowcaps) = spread_scene(seed, step_every);
    let nf = crate::FaunaConfig::default().scent.nectar_full;
    let mut rng = Rng(seed ^ 0x5eed);
    let mut cached = Beacons::default();
    cached.refresh_clocked(&world.view(), &flora.view(), nf, true);
    let start = flora.view().stands.len();
    for tick in 0..ticks {
        for &(_, e) in events.iter().filter(|(t, _)| *t == tick) {
            match e {
                Event::Rock => {
                    let st = *flora.view().stands.iter().find(|s| s.nectar > 0.0).expect("fixture: a stand in flower");
                    world.apply(WorldCommand::SetMaterial { x: i64::from(st.site.x), y: (st.site.y + 7).min(H - 2), z: st.site.z, material: Material::Rock });
                }
                Event::Roof => {
                    for z in 0..D {
                        for x in 0..i64::from(W) {
                            world.apply(WorldCommand::SetMaterial { x, y: H - 3, z, material: Material::Rock });
                        }
                    }
                }
                Event::Load => {
                    let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
                    flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).expect("the plants load");
                    // The session sets the loaded layer's config (the crowns read afresh: a
                    // generation of their own), before any plant step indexes the cover.
                    let config = flora.config().clone();
                    flora.replace_config(config).expect("the same config");
                    // As after a real load: the beacons are not saved, and the first read is
                    // of the layer not yet indexed (every flower face its own bloom); the
                    // plants' next step indexes it, and the blooms must be cut again.
                    cached = Beacons::default();
                    let (view, fv) = (world.view(), flora.view());
                    cached.refresh_clocked(&view, &fv, nf, true);
                    let mut fresh = Beacons::default();
                    fresh.refresh_clocked(&view, &fv, nf, true);
                    assert_full_build(&cached, &fresh, &world, &mut rng, &format!("seed {seed} tick {tick}: just loaded"));
                }
                Event::Flood => {
                    let sites: Vec<Site> = flora.view().stands.iter().filter(|s| s.species == Species::Bloomcrown).map(|s| s.site).collect();
                    for s in sites {
                        world.apply(WorldCommand::AddWater { x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: 0.5 * V * V * V });
                    }
                }
                Event::Clone => {
                    let (w, f, b) = (world.clone(), flora.clone(), cached.clone());
                    (world, flora, cached) = (w, f, b);
                }
            }
        }
        withdraw(&mut rng, &mut flora, &faces, &flowering, &glowcaps);
        world.step();
        flora.step_clocked(&mut world, 1);
        let (view, fv) = (world.view(), flora.view());
        cached.refresh_clocked(&view, &fv, nf, true);
        // A second read in the same tick is a no-op.
        cached.refresh_clocked(&view, &fv, nf, true);
        let mut fresh = Beacons::default();
        fresh.refresh_clocked(&view, &fv, nf, true);
        assert_eq!(fresh.full, 1, "the fresh read is a full build");
        assert_full_build(&cached, &fresh, &world, &mut rng, &format!("seed {seed} tick {tick}"));
    }
    eprintln!(
        "seed {seed}: {} listed, {} whole, {} full, {} stands afresh, {} blooms afresh; stands {}, faces {}",
        cached.listed, cached.whole, cached.full, cached.afresh, cached.blooms, flora.view().stands.len(), flora.view().cover.face_count()
    );
    (cached, (start, flora.view().stands.len()))
}

/// **A knob changed while the world runs: the held beacons are a fresh build's under the new
/// config.** The animals' `scent.nectar_full` halved between two ticks, then the plants'
/// config replaced with another bloom size (`latticevine.faces_per_bloom`); after each tick,
/// and right after each change before any step, the held beacons equal a fresh build from the
/// new numbers. Non-vacuous for the nectar knob: right after it, the new numbers build another
/// list. (The bloom knob reaches the beacons only once the plants' step re-cuts the blooms, so
/// for it the test is the equality at every tick after.)
#[test]
fn the_held_beacons_follow_a_live_config_change() {
    let (mut world, mut flora, faces, flowering, glowcaps) = spread_scene(3, 14);
    // An explicit "full" far above any flower's stock, so no flower in the scene is saturated
    // and halving it must move every flower's power. The shipped default is a tuned number: on
    // a world whose flowers hold more than it, halving it changes nothing and the non-vacuity
    // check below would fail for a reason that has nothing to do with the beacons.
    let mut nf = 1.0;
    let mut rng = Rng(3 ^ 0x5eed);
    let mut cached = Beacons::default();
    cached.refresh_clocked(&world.view(), &flora.view(), nf, true);
    let mut nectar_moved = false;
    for tick in 0..120u32 {
        if tick == 40 || tick == 80 {
            let before = {
                let mut b = Beacons::default();
                b.refresh_clocked(&world.view(), &flora.view(), nf, true);
                b.list.iter().map(bits).collect::<Vec<_>>()
            };
            if tick == 40 {
                nf *= 0.5;
            } else {
                let mut config = flora.config().clone();
                config.latticevine.faces_per_bloom = 4.0;
                flora.replace_config(config).expect("the config validates");
            }
            let (view, fv) = (world.view(), flora.view());
            cached.refresh_clocked(&view, &fv, nf, true);
            let mut fresh = Beacons::default();
            fresh.refresh_clocked(&view, &fv, nf, true);
            assert_full_build(&cached, &fresh, &world, &mut rng, &format!("tick {tick}: right after the change"));
            let after = fresh.list.iter().map(bits).collect::<Vec<_>>();
            if tick == 40 {
                nectar_moved = before != after;
            }
        }
        withdraw(&mut rng, &mut flora, &faces, &flowering, &glowcaps);
        world.step();
        flora.step_clocked(&mut world, 1);
        let (view, fv) = (world.view(), flora.view());
        cached.refresh_clocked(&view, &fv, nf, true);
        let mut fresh = Beacons::default();
        fresh.refresh_clocked(&view, &fv, nf, true);
        assert_full_build(&cached, &fresh, &world, &mut rng, &format!("tick {tick}"));
    }
    assert!(nectar_moved, "non-vacuous: the nectar knob moves the beacons' power");
}

/// **Plain growth and withdrawals: the patched list is the full build's at every tick, and a
/// full build is not needed after the first.** Stands grow (their wood moves, their heads may
/// rise), flowers fill, empty and refill, glowcaps are grazed bare and grow caps again, the
/// vine covers and clears faces; nothing changes the terrain or loads.
#[test]
fn the_patched_beacons_are_a_full_build_through_plant_growth_and_withdrawals() {
    for (seed, step_every) in [(3u64, 14u32), (41, 7)] {
        let ticks = 260;
        let (b, _) = run(seed, step_every, ticks, &[]);
        assert!(b.listed > u64::from(ticks) / 2, "seed {seed}: the change list answered ({} listed, {} whole, {} full)", b.listed, b.whole, b.full);
        assert!(b.afresh > 0, "fixture {seed}: a stand's wood moved under a live entry");
        assert_eq!(b.full, 1, "seed {seed}: only the first read builds whole ({} listed, {} whole, {} afresh)", b.listed, b.whole, b.afresh);
    }
}

/// **Deaths, terrain edits, a load and a clone: still the full build's at every tick.** A
/// flood that drowns bloomcrowns (stands removed by the plants' own steps: the stand list
/// spliced), a rock over a flower (part of the sky memo), the plant layer saved and loaded
/// (the blooms cut anew at its first step), the world cloned and carried on, a roof over
/// everything (the whole memo). Each of these may build whole at most once.
#[test]
fn the_patched_beacons_are_a_full_build_through_terrain_edits_a_load_and_a_clone() {
    let events = [(30, Event::Flood), (31, Event::Flood), (32, Event::Flood), (60, Event::Rock), (90, Event::Load), (120, Event::Clone), (170, Event::Roof)];
    for (seed, step_every) in [(5u64, 14u32), (77, 9)] {
        let (b, stands) = run(seed, step_every, 220, &events);
        assert!(stands.1 < stands.0, "fixture {seed}: stands died in the flood ({stands:?})");
        assert!(b.full <= 1 + events.len() as u64, "seed {seed}: {} full builds for {} events", b.full, events.len());
        assert!(b.full >= 2, "seed {seed}: the terrain edits build whole ({} full)", b.full);
    }
}

#[test]
fn a_held_cover_follows_the_live_journal_only_on_the_live_view() {
    let (world, mut flora, _, _, _) = spread_scene(3, 14);
    let full = crate::FaunaConfig::default().scent.nectar_full;
    let mut cached = Beacons::default();
    cached.refresh_clocked(&world.view(), &flora.view(), full, true);
    let old = flora.shared_cover();
    let face = *old.flowers().next().unwrap();
    assert!(flora.take_nectar(face.face, face.nectar).is_some());
    let live = FloraView { tick: flora.tick() + 1, ..flora.view() };
    assert_eq!(old.face(face.face), Some(&face));
    assert_eq!(live.cover.face(face.face).unwrap().nectar, 0.0);
    cached.refresh_clocked(&world.view(), &live, full, true);
    assert_eq!(cached.listed, 1, "the COW detach kept the journal");
    let mut fresh = Beacons::default();
    fresh.refresh_clocked(&world.view(), &live, full, true);
    assert_full_build(&cached, &fresh, &world, &mut Rng(17), "after draining the flower");
    let retired = FloraView { cover: &old, tick: live.tick + 1, ..live };
    assert!(retired.cover_cursor().is_none());
    cached.refresh_clocked(&world.view(), &retired, full, true);
    assert_eq!(cached.listed, 1);
    let mut fresh = Beacons::default();
    fresh.refresh_clocked(&world.view(), &retired, full, true);
    assert_full_build(&cached, &fresh, &world, &mut Rng(18), "held flower with the live crowns");
}

/// APP-SHARES-TESTS (independent pass): the listed read while a reader holds the cover.
#[path = "cover_cursor_indep_tests.rs"]
mod cover_cursor_indep;

#[test]
fn a_splice_keeps_the_glowcap_when_its_faces_flower_drains() {
    use cubarium_voxel_flora::{CrownCache, Splices};
    let (world, flora, _, _, _) = spread_scene(41, 14);
    let fv = flora.view();
    let mut listed = fv.touched_since(fv.touch_cursor()).unwrap();
    let mut flower = *fv.stands.iter().find(|s| s.nectar > 0.0).unwrap();
    flower.site = fv.troops().find(|(_, tr)| tr.caps.organic > 0.0).unwrap().1.site;
    let mut other = flower;
    other.site.x = W - 1;
    let before = [flower, other];
    let mut plants = FloraView { stands: (&before).into(), crowns: CrownCache::none(), ..fv };
    let full = crate::FaunaConfig::default().scent.nectar_full;
    let mut cached = Beacons::default();
    cached.refresh(&world.view(), &plants, full);

    // An old key before the retained cap dries out, the one after it vanishes,
    // and a new flower opens. The journal also lists the new flower twice.
    flower.nectar = 0.0;
    other.site.x = flower.site.x + 1;
    let after = [flower, other];
    plants.stands = (&after).into();
    listed.splices = Some(std::borrow::Cow::Owned(Splices::rereading(2, std::iter::once(0..2))));
    listed.stands = vec![1, 1].into();
    assert!(cached.patch_listed(&world.view(), &plants, full, &listed));
    let mut fresh = Beacons::default();
    fresh.refresh(&world.view(), &plants, full);
    assert_full_build(&cached, &fresh, &world, &mut Rng(3), "shared face");
}

#[test]
fn colony_batches_match_every_beacon_and_sky_sample() {
    let (mut world, mut flora, _, _, _) = spread_scene(41, 14);
    let mut rng = Rng(3);
    let mut cached = Beacons::default();
    let full = crate::FaunaConfig::default().scent.nectar_full;
    cached.refresh(&world.view(), &flora.view(), full);
    for round in 0..16 {
        let previous = cached.full;
        match round {
            0 => {
                // Fell at the exact tick of the preceding read.
                let id = flora.view().stands.iter().find(|s| s.nectar > 0.0).unwrap().id;
                flora.fell_stand(id).unwrap();
            }
            1 => {
                // Remove a whole flowering vine and its swap-removed slots.
                let root = flora.view().cover.vines()[0].root;
                flora.excavate(root);
            }
            _ => {
                let count = if round == 15 { 100 } else { 1 + rng.below(7) };
                let mut edits = Vec::new();
                for _ in 0..count {
                    let x = rng.below(W.into()) as i64;
                    let y = SURFACE_Y + 1 + rng.below((H - SURFACE_Y - 1).into()) as u32;
                    let z = rng.below(D.into()) as u32;
                    let material = if world.view().is_solid(x, y, z) { Material::Air } else { Material::Rock };
                    edits.push(cubarium_voxel::CellEdit { x, y, z, material });
                }
                world.apply_batch(&edits);
            }
        }
        cached.refresh(&world.view(), &flora.view(), full);
        let mut fresh = Beacons::default();
        fresh.refresh(&world.view(), &flora.view(), full);
        assert_full_build(&cached, &fresh, &world, &mut rng, &format!("colony batch {round}"));
        if round == 15 {
            assert_eq!(cached.full, previous + 1, "bulk terrain fallback");
        } else {
            assert_eq!(cached.full, previous, "small edits patch");
        }
    }
    assert!(cached.sky_reads > 0, "a retained beacon's fan crossed an edit");
}

/// SIM3X-EDITS (independent pass): colony edits on a torus, on both plant clocks.
#[path = "colony_edit_beacon_indep_tests.rs"]
mod colony_edit_indep;

/// SMALLS live config (independent pass): the held beacons under a running fauna step.
#[path = "beacon_live_config_indep_tests.rs"]
mod live_config_indep;
