//! **FX-FEED-TESTS: the particle presenter's contract** (render-particles §3.2 "Presenter",
//! §2.5, Astra findings 1, 2, 6, 7), written from the plan, not from the implementation's
//! output. Each test names the defect it catches.
//!
//! Fixtures use explicit knobs (`colony.puff_life_s`, `event_fade_s`, `fade_s`, `max`), never the shipped
//! defaults' numbers. Events are identified by their biter's place: biter `100 + k` stands at
//! `x = k` voxels, so an emitter's anchor names the event it came from.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, Material, World};
use cubarium_voxel_fauna::colony::{ColonyEvent, ColonyStart};
use cubarium_voxel_fauna::larva::{Cohort, Larva, LarvaHost};
use cubarium_voxel_fauna::{Animal, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

use super::*;
use cubarium_gpu::particles::Kind;
use crate::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier};

const HZ: f64 = TICK_HZ as f64;

// ------------------------------------------------------------------ fixtures

/// A 24-voxel soil plain, an empty flora layer and one introduced frondgrazer as the template
/// for biters.
struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    template: Animal,
}

fn scene() -> Scene {
    let c = WorldConfig { width: 24, height: 16, depth: 12, voxel_m: 0.125, ..WorldConfig::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        Command::IntroduceFounder { x: 8, z: 6, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }
    ));
    let template = *fauna.view().animals.last().expect("fixture: introduced");
    Scene { world, flora: Flora::new(FloraConfig::default()), fauna, template }
}

impl Scene {
    /// Biter `100 + k` standing at `x = k` voxels (sorted by id, as a view holds them).
    fn biter(&self, k: u64) -> Animal {
        let mut a = self.template;
        a.id = 100 + k;
        a.pose.x = k as f64 * self.world.view().config.voxel_m;
        a
    }
    fn biters(&self, ks: impl IntoIterator<Item = u64>) -> Vec<Animal> {
        let mut v: Vec<Animal> = ks.into_iter().map(|k| self.biter(k)).collect();
        v.sort_by_key(|a| a.id);
        v
    }
    /// One snapshot: the sim at `tick`, these animals, this event ring, this world identity.
    fn see(&self, fx: &mut Effects, tick: u64, animals: &[Animal], ring: &[ColonyEvent], world_id: u64) {
        let view = self.world.view();
        let fv = FaunaView { tick, animals, colony_events: ring, ..self.fauna.view() };
        fx.observe(&view, self.flora.view(), fv, Some(world_id));
    }
}

fn deterred(tick: u64, k: u64) -> ColonyEvent {
    ColonyEvent::Deterred { tick, colony: 1, biter: 100 + k, factor: 0.5 }
}

/// Deterred feed only, with an explicit lifetime and fade.
fn puffs(life_s: f64, fade_s: f32) -> Effects {
    Effects::new(
        ParticleConfig {
            on: true,
            puff: true,
            event_fade_s: fade_s,
            colony: colony::ColonyFx { puff_life_s: life_s as f32, ..Default::default() },
            ..ParticleConfig::default()
        },
        fade_s,
    )
}

/// `(generation, emitters)` of the frame at `now`.
fn packet(fx: &mut Effects, now: f64) -> (u64, Vec<Emitter>) {
    let f = fx.frame(now);
    let p = f.packet();
    (p.generation, p.emitters.to_vec())
}

fn anchor_x(e: &Emitter) -> i64 {
    e.anchor[0].round() as i64
}

fn assert_sorted_unique(es: &[Emitter], what: &str) {
    assert!(es.windows(2).all(|w| w[0].id < w[1].id), "{what}: ids strictly ascending: {:?}", es.iter().map(|e| e.id).collect::<Vec<_>>());
}

// ------------------------------------------------------------------ events

/// **One emitter per Deterred, under one id, at its first-seen place** (§3.2; Astra 7). The
/// event stays in the ring for 40 more snapshots while its biter walks off. Catches an event
/// re-emitted on a later tick, an id that changes across ticks, and an anchor that follows
/// the biter's current pose instead of the place it was first observed at.
#[test]
fn a_deterred_gives_one_emitter_kept_under_one_id_at_its_first_seen_place() {
    let s = scene();
    let mut fx = puffs(100.0, 0.5);
    let ring = [deterred(20, 3)];
    s.see(&mut fx, 20, &s.biters([3]), &ring, 1);
    let (g0, first) = packet(&mut fx, 20.5 / HZ);
    assert_eq!(first.len(), 1, "one emitter for one Deterred: {first:?}");
    assert_eq!(first[0].kind, Kind::Puff, "a Deterred feeds a puff (P3)");
    assert_eq!(anchor_x(&first[0]), 3, "anchored where the biter was seen");
    assert!((first[0].start_s - 20.0 / HZ).abs() < 1e-9, "start_s is the event's sim time");

    let mut walked = s.biter(3);
    for tick in 21..=60 {
        walked.pose.x = (3.0 + (tick - 20) as f64 * 0.1) * s.world.view().config.voxel_m;
        s.see(&mut fx, tick, &[walked], &ring, 1);
        let (g, es) = packet(&mut fx, (tick as f64 + 0.5) / HZ);
        assert_eq!(g, g0, "tick {tick}: same world, same generation");
        assert_eq!(es.len(), 1, "tick {tick}: never re-emitted: {es:?}");
        assert_eq!(es[0].id, first[0].id, "tick {tick}: the id is stable for the emitter's life");
        assert_eq!(es[0].anchor, first[0].anchor, "tick {tick}: the anchor is the first observation's");
        assert_eq!(es[0].start_s, first[0].start_s, "tick {tick}: start_s never moves");
    }
}

/// **A snapshot skip takes every newer ring event exactly once, same-tick groups whole**
/// (§3.2; Astra 7). Seen at tick 10, then not again until tick 30, whose ring holds the old
/// event, a pair at tick 25 and a pair at tick 30 (the snapshot's own tick); then tick 31
/// adds one more. Catches one event per tick (a partial group), a cursor at the newest
/// event tick that drops the rest of its group, the old event re-emitted after the skip, and
/// existing ids renumbered when new ones arrive.
#[test]
fn a_snapshot_skip_takes_every_newer_event_once_with_whole_same_tick_groups() {
    let s = scene();
    let mut fx = puffs(100.0, 0.5);
    let animals = s.biters(0..6);
    s.see(&mut fx, 10, &animals, &[deterred(10, 0)], 1);
    let (_, before) = packet(&mut fx, 10.5 / HZ);
    assert_eq!(before.len(), 1);

    let mut ring = vec![deterred(10, 0), deterred(25, 1), deterred(25, 2), deterred(30, 3), deterred(30, 4)];
    s.see(&mut fx, 30, &animals, &ring, 1);
    let (_, after) = packet(&mut fx, 30.5 / HZ);
    assert_sorted_unique(&after, "after the skip");
    let xs: Vec<i64> = after.iter().map(anchor_x).collect();
    assert_eq!(xs.iter().copied().collect::<BTreeSet<_>>(), (0..5).collect(), "each ring event once: {xs:?}");
    assert_eq!(after.len(), 5, "no duplicates: {xs:?}");
    assert_eq!(after.iter().find(|e| anchor_x(e) == 0).map(|e| e.id), Some(before[0].id), "the old event keeps its id");

    ring.push(deterred(31, 5));
    s.see(&mut fx, 31, &animals, &ring, 1);
    let (_, next) = packet(&mut fx, 31.5 / HZ);
    assert_eq!(next.len(), 6, "only the new event joins: {next:?}");
    for e in &after {
        let same = next.iter().find(|n| anchor_x(n) == anchor_x(e)).expect("still there");
        assert_eq!(same.id, e.id, "ids survive a later tick");
    }
}

/// **A cold start shows only ring events still within their lifetime, and invents none**
/// (§2.5 "a snap invents no history"; Astra 7). A first observation at tick 100 of a ring
/// holding an event 4.5 s old and two younger than the 0.5 s lifetime; then a load whose
/// ring is empty. Catches events older than their lifetime replayed, ages restarted at the
/// observation (start_s must stay the event's tick), and history kept or synthesised across
/// a load.
#[test]
fn a_cold_start_shows_only_events_still_alive_and_a_load_shows_none() {
    let s = scene();
    let mut fx = puffs(0.5, 0.1);
    let animals = s.biters(0..3);
    s.see(&mut fx, 100, &animals, &[deterred(10, 0), deterred(95, 1), deterred(99, 2)], 1);
    let (_, es) = packet(&mut fx, 100.0 / HZ);
    let mut got: Vec<(i64, f64)> = es.iter().map(|e| (anchor_x(e), e.start_s * HZ)).collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got.len(), 2, "the 4.5 s old event is dropped: {got:?}");
    assert_eq!(got[0].0, 1);
    assert_eq!(got[1].0, 2);
    assert!((got[0].1 - 95.0).abs() < 1e-6 && (got[1].1 - 99.0).abs() < 1e-6, "ages are the events' own: {got:?}");

    // A load: another world identity, an empty ring (events are never saved).
    s.see(&mut fx, 101, &animals, &[], 2);
    let (_, loaded) = packet(&mut fx, 101.0 / HZ);
    assert!(loaded.is_empty(), "nothing survives or is invented after a load: {loaded:?}");
}

/// **A world change or a rewind is a new generation with none of the old emitters**
/// (§3.1 `generation`; §3.2; Astra 1). Catches a reset keyed on tick alone (a switch to a
/// world at a later tick), a generation left unchanged, and stale emitters carried over.
#[test]
fn a_world_switch_or_rewind_is_a_new_generation_without_old_emitters() {
    let s = scene();
    let mut fx = puffs(100.0, 0.5);
    let animals = s.biters(0..3);
    s.see(&mut fx, 20, &animals, &[deterred(20, 0)], 1);
    let (g1, es) = packet(&mut fx, 20.5 / HZ);
    assert_eq!(es.len(), 1);

    // Switch to world 2 at a LATER tick: the old emitter would still be alive by time alone.
    s.see(&mut fx, 40, &animals, &[], 2);
    let (g2, es) = packet(&mut fx, 40.5 / HZ);
    assert_ne!(g2, g1, "a world switch changes the generation");
    assert!(es.is_empty(), "no stale emitter from world 1: {es:?}");

    s.see(&mut fx, 41, &animals, &[deterred(41, 1)], 2);
    let (g, es) = packet(&mut fx, 41.5 / HZ);
    assert_eq!(g, g2, "the next tick of the same world keeps the generation");
    assert_eq!(es.iter().map(anchor_x).collect::<Vec<_>>(), vec![1]);

    // Rewind (a seek back) in the same world.
    s.see(&mut fx, 30, &animals, &[], 2);
    let (g3, es) = packet(&mut fx, 30.5 / HZ);
    assert_ne!(g3, g2, "a rewind changes the generation");
    assert!(es.is_empty(), "a rewind keeps no emitter from the later timeline: {es:?}");
}

/// **Packets are complete, sorted, and never reuse an id** (§3.1 "the COMPLETE set, sorted
/// by id"; §3.2 omission retires). Twenty events, one every 3 ticks, 0.5 s life, a frame
/// at every half tick. Each event is in every packet from its tick for at least half its
/// life, is gone once its life and fade are over, never comes back after leaving, and keeps
/// one id; no id ever names two events. Catches an unsorted or partial packet, an emitter
/// that flickers out and back, a retired id handed to a newer event, and expired emitters
/// kept forever.
#[test]
fn packets_are_complete_sorted_and_never_reuse_an_id() {
    let (life, fade) = (0.5, 0.1_f32);
    let s = scene();
    let mut fx = puffs(life, fade);
    let animals = s.biters(0..20);
    let events: Vec<(u64, u64)> = (0..20).map(|k| (10 + 3 * k, k)).collect();
    let mut id_of: BTreeMap<u64, EmitterId> = BTreeMap::new();
    let mut retired: BTreeSet<u64> = BTreeSet::new();
    for tick in 10..=120 {
        let ring: Vec<ColonyEvent> = events.iter().filter(|e| e.0 <= tick).map(|&(t, k)| deterred(t, k)).collect();
        s.see(&mut fx, tick, &animals, &ring, 1);
        for half in [0.0, 0.5] {
            let now = (tick as f64 + half) / HZ;
            let (_, es) = packet(&mut fx, now);
            assert_sorted_unique(&es, &format!("t={now}"));
            let present: BTreeSet<u64> = es.iter().map(|e| anchor_x(e) as u64).collect();
            for &(t, k) in &events {
                let start = t as f64 / HZ;
                if t <= tick && now <= start + life * 0.5 {
                    assert!(present.contains(&k), "t={now}: event {k} (tick {t}) still young but missing");
                }
                if now >= start + life + f64::from(fade) {
                    assert!(!present.contains(&k), "t={now}: event {k} (tick {t}) long over but still sent");
                }
            }
            for e in &es {
                let k = anchor_x(e) as u64;
                assert!(!retired.contains(&k), "t={now}: event {k} came back after leaving the packet");
                let id = *id_of.entry(k).or_insert(e.id);
                assert_eq!(id, e.id, "t={now}: event {k} changed id");
            }
            for k in id_of.keys() {
                if !present.contains(k) {
                    retired.insert(*k);
                }
            }
        }
    }
    assert_eq!(id_of.len(), events.len(), "every event got an emitter");
    let ids: BTreeSet<EmitterId> = id_of.values().copied().collect();
    assert_eq!(ids.len(), events.len(), "no id names two events: {id_of:?}");
}

/// **A long event stream stays bounded and keeps admitting new events** (§2.5 P2 check
/// "bounded memory"; the ring keeps 256). 3,000 ticks with one Deterred each, the ring
/// clipped to its newest 256, a 5-tick life and an explicit `max` of 32 records. Every
/// packet holds no more than the events inside one life plus fade; the newest event is in
/// the last packet. Catches expired records never dropped (the bound fills and new events
/// are refused) and a packet that grows with the stream.
#[test]
fn a_long_event_stream_stays_bounded_and_keeps_admitting_new_events() {
    let (life, fade) = (5.0 / HZ, 0.1_f32);
    let s = scene();
    let mut fx = Effects::new(
        ParticleConfig {
            on: true,
            puff: true,
            event_fade_s: fade,
            colony: colony::ColonyFx { puff_life_s: life as f32, ..Default::default() },
            max: 32,
            ..ParticleConfig::default()
        },
        fade,
    );
    let animals = s.biters([0]);
    let mut ring: std::collections::VecDeque<ColonyEvent> = Default::default();
    let window = ((life + f64::from(fade)) * HZ).ceil() as usize + 1;
    let mut last = Vec::new();
    for tick in 1..=3000u64 {
        ring.push_back(deterred(tick, 0));
        if ring.len() > 256 {
            ring.pop_front();
        }
        let r: Vec<ColonyEvent> = ring.iter().copied().collect();
        s.see(&mut fx, tick, &animals, &r, 1);
        let (_, es) = packet(&mut fx, (tick as f64 + 0.5) / HZ);
        assert!(es.len() <= window, "tick {tick}: {} emitters for a {window}-event window", es.len());
        last = es;
    }
    assert!(
        last.iter().any(|e| (e.start_s * HZ - 3000.0).abs() < 1e-6),
        "the newest event is still admitted after 3,000: {:?}",
        last.iter().map(|e| e.start_s * HZ).collect::<Vec<_>>()
    );
}

// ------------------------------------------------------------------ weight

/// **Weight is a function of sim time alone** (§3.2; Astra 2). Two presenters see the same
/// snapshots; one is framed 100 times across the fade and then held paused at `t` for 50
/// frames, the other framed once at `t`. Their packets at `t` are identical, and the first
/// gives the same packet every paused frame. The weight at `t` is strictly inside its fade
/// (a constant weight would pass equality trivially), starts at 0 at `start_s`, never
/// falls during the fade-in and stays in `[0, 1]`. Catches per-frame easing state, weight by
/// frame count, and an unanimated weight.
#[test]
fn weight_depends_only_on_sim_time_and_holds_on_pause() {
    let s = scene();
    let animals = s.biters([0]);
    let ring = [deterred(20, 0)];
    let (mut a, mut b) = (puffs(10.0, 1.0), puffs(10.0, 1.0));
    for fx in [&mut a, &mut b] {
        s.see(fx, 20, &animals, &ring, 1);
        s.see(fx, 21, &animals, &ring, 1);
    }
    let start = 20.0 / HZ;
    let t = start + 0.6;
    let mut prev = 0.0_f32;
    for i in 0..=100 {
        let now = start + 0.006 * f64::from(i);
        let (_, es) = packet(&mut a, now);
        let w = es[0].weight;
        assert!(w.is_finite() && (0.0..=1.0).contains(&w), "weight {w} at {now}");
        if i == 0 {
            assert!(w <= 1e-6, "weight is 0 at start_s, got {w}");
        }
        assert!(w + 1e-6 >= prev, "weight fell during fade-in: {prev} -> {w} at {now}");
        prev = w;
    }
    let held = packet(&mut a, t);
    for _ in 0..50 {
        assert_eq!(packet(&mut a, t), held, "a paused frame repeats the packet");
    }
    assert_eq!(packet(&mut b, t), held, "the same sim_s gives the same packet whatever came before");
    let w = held.1[0].weight;
    assert!(w > 0.05 && w < 0.95, "0.6 s into a 1 s fade-in the weight is mid-fade, got {w}");
    let later = packet(&mut a, start + 2.0).1[0].weight;
    assert!(later > w, "the fade-in completes: {w} then {later}");
}

// ------------------------------------------------------------------ switches

/// Explicitly disabled kinds, and the master switch with every kind enabled, both
/// suppress packets and ground gathering for a ring full of events.
#[test]
fn disabled_kinds_and_master_switch_gate_emitters() {
    let kinds_off = ParticleConfig {
        on: true, puff: false, swarm: false, trail: false, mist: false, mote: false,
        ..ParticleConfig::default()
    };
    let s = scene();
    let animals = s.biters(0..3);
    let ring = [deterred(20, 0), deterred(20, 1), deterred(21, 2)];
    let all_but_on = ParticleConfig { on: false, puff: true, swarm: true, trail: true, mist: true, mote: true, ..kinds_off.clone() };
    for (name, mut fx) in [("kinds off", Effects::new(kinds_off, 0.5)), ("on = false", Effects::new(all_but_on, 0.5))] {
        s.see(&mut fx, 20, &animals, &ring, 1);
        s.see(&mut fx, 21, &animals, &ring, 1);
        assert!(packet(&mut fx, 21.0 / HZ).1.is_empty(), "{name}: no emitter");
        assert_eq!(fx.grounds_calls, 0, "{name}: no grounds");
    }
}

// ------------------------------------------------------------------ grounds through the snapshot

/// A 16 m ring of soil at field capacity with two crowned vaulttrees 1 m apart, a colony on
/// the first, and hatched larvae on both. Returns `(world, flora, fauna)`.
fn ground_world() -> (World, Flora, Fauna) {
    let v = 0.25;
    let mut world = World::empty(WorldConfig {
        width: 64,
        height: 64,
        depth: 16,
        voxel_m: v,
        seed: 7,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..WorldConfig::default()
    });
    let c = world.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let (cap, fc) = (m.pore_capacity(Material::Soil) * c.voxel_volume(), m.field_capacity(Material::Soil));
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Species::Vaulttree).wood_max;
    let mut trees = Vec::new();
    for x in [16_i64, 20] {
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: 8, species: Species::Vaulttree, wood }), "fixture: vaulttree");
        let fv = flora.view();
        let st = fv.stands.iter().find(|st| i64::from(st.site.x) == x && st.site.z == 8).expect("fixture: stand");
        trees.push((st.site, LarvaHost::Stand(st.id)));
    }
    let mut cfg = FaunaConfig::default();
    cfg.colony.forage_m = 4.0;
    // The trail test needs a colony hunting two trees; the colony keeps to its own tree by
    // default since the rimling (RS-RIMLING `hunt_home_only`).
    cfg.colony.hunt_home_only = false;
    // The fixture gives the bellwing its larvae itself: no lineage lays them by default.
    cfg.founders[Founder::Bellwing.index()].larva = Some(Larva::BELLWING);
    let mut fauna = Fauna::new(cfg);
    fauna
        .introduce_colony(&world, &flora, trees[0].1, ColonyStart { workers: 100.0, pool_workers: 0.0 })
        .expect("fixture: a colony on a crowned vaulttree");
    let sc = fauna.config().founder(Founder::Bellwing).core;
    for &(site, host) in &trees {
        let count = 50.0;
        let organic = count * sc.reproduction.egg_organic * 4.0;
        let cohort = Cohort {
            count,
            organic,
            mineral: sc.n_tissue * organic,
            energy: sc.energy_density * organic,
            age_s: sc.reproduction.incubation_s + 100.0,
            unfed_s: 0.0,
            mother: None,
            dose: 0.0,
        };
        fauna.introduce_larvae(Founder::Bellwing, host, site, None, cohort);
    }
    (world, flora, fauna)
}

/// **Snapshot-derived trails equal live-view trails, larval hosts included** (§3.3 call on
/// Astra 6). The live grounds list larval hosts (fixture check); the snapshot's views give
/// the same grounds; a trail presenter fed the snapshot sends the same packet as one fed the
/// live views, with one Trail-tone stream per hunted host. Catches a snapshot that drops the
/// larva field (`NO_LARVAE`: grounds with no hosts) and a trail feed that reads anything the
/// snapshot does not copy.
#[test]
fn snapshot_trails_equal_live_trails_with_larval_hosts() {
    let (world, flora, fauna) = ground_world();
    let live = cubarium_voxel_fauna::colony::grounds(&fauna.view(), &flora.view(), &world.view());
    let hosts: usize = live.iter().map(|g| g.hosts.len()).sum();
    assert!(hosts >= 2, "fixture: the colony hunts both larval hosts: {live:?}");

    let mut snap = PackSnapshot::default();
    SnapshotCopier::new(1).fill(&world.view(), flora.view(), fauna.view(), &mut snap);
    let mut mirror = Mirror::default();
    mirror.apply(&mut snap);
    let (sv, sf, sa) = mirror.views(&snap);
    assert_eq!(cubarium_voxel_fauna::colony::grounds(&sa, &sf, &sv), live, "snapshot grounds equal live grounds");

    let cfg = ParticleConfig { on: true, trail: true, ..ParticleConfig::default() };
    let (mut from_live, mut from_snap) = (Effects::new(cfg.clone(), 0.5), Effects::new(cfg, 0.5));
    from_live.observe(&world.view(), flora.view(), fauna.view(), Some(1));
    from_snap.observe(&sv, sf, sa, Some(1));
    let now = sa.tick as f64 / HZ + 0.1;
    let (want, got) = (packet(&mut from_live, now), packet(&mut from_snap, now));
    assert_eq!(got, want, "the snapshot feeds the same trails as the live view");
    assert_eq!(got.1.len(), hosts, "one stream per hunted host: {:?}", got.1);
    assert!(got.1.iter().all(|e| e.path.is_some()), "trail streams carry a path");
    let fl = from_snap.frame(now);
    let p = fl.packet();
    let ids: BTreeSet<_> = p.paths.iter().map(|(id, _)| *id).collect();
    assert!(p.emitters.iter().all(|e| ids.contains(&e.path.expect("path"))), "every referenced path is sent");
}
