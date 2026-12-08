use super::*;
use cubarium_gpu::particles::{Class, Kind};
use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
use cubarium_voxel_fauna::{
    Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores,
    colony::{self, ColonyEvent, ColonyStart},
    larva::{Cohort, Larva, LarvaHost},
};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

pub(super) fn fixture() -> (World, Flora, Fauna, u64) {
    let mut world = World::empty(Config {
        width: 8,
        height: 8,
        depth: 8,
        ..Config::default()
    });
    world.apply(WorldCommand::SetMaterial {
        x: 2,
        y: 1,
        z: 2,
        material: Material::Soil,
    });
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Browser,
            stores: StartingStores::FULL,
            heading_rad: 0.0,
        }
    ));
    let id = fauna.view().animals[0].id;
    (world, flora, fauna, id)
}
pub(super) fn enabled() -> Effects {
    Effects::new(
        ParticleConfig {
            on: true,
            puff: true,
            colony: super::colony::ColonyFx { puff_life_s: 10.0, ..Default::default() },
            event_fade_s: 2.0,
            ..ParticleConfig::default()
        },
        2.0,
    )
}
pub(super) fn event(tick: u64, biter: u64) -> ColonyEvent {
    ColonyEvent::Deterred {
        tick,
        colony: 100,
        biter,
        factor: 0.5,
    }
}
pub(super) fn observe(fx: &mut Effects, w: &World, f: &Flora, a: &Fauna, tick: u64, events: &[ColonyEvent]) {
    let mut fauna = a.view();
    fauna.tick = tick;
    fauna.colony_events = events;
    fx.observe(&w.view(), f.view(), fauna, Some(1));
}
pub(super) fn emitters(fx: &mut Effects, now: f64) -> Vec<Emitter> {
    fx.frame(now).packet().emitters.to_vec()
}

#[test]
fn fx_feed_one_per_event_same_tick_group_and_no_reemission() {
    let (w, f, a, id) = fixture();
    // Identical seeds still name separate events: a seed is never an emitter id.
    let events = [event(2, id), event(3, id), event(3, id)];
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 3, &events);
    let first = emitters(&mut fx, 0.5);
    assert_eq!(first.len(), events.len());
    assert!(
        first
            .iter()
            .all(|e| e.kind == Kind::Puff && e.class == Class::Event)
    );
    assert!(first.windows(2).all(|p| p[0].id < p[1].id));
    observe(&mut fx, &w, &f, &a, 3, &events);
    observe(&mut fx, &w, &f, &a, 4, &events);
    assert_eq!(emitters(&mut fx, 0.5), first);
    assert!(
        emitters(&mut fx, 20.0).is_empty(),
        "expired emitters retire by omission"
    );
    observe(&mut fx, &w, &f, &a, 5, &events);
    assert!(emitters(&mut fx, 20.0).is_empty());
}

#[test]
fn fx_feed_ids_and_first_observation_positions_stay_fixed() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 1, &[event(1, id)]);
    let first = emitters(&mut fx, 0.5)[0].clone();
    let mut animals = a.view().animals.to_vec();
    animals[0].pose.x += w.config().voxel_m;
    let mut fv = a.view();
    fv.animals = &animals;
    fv.tick = 2;
    let events = [event(1, id), event(2, id)];
    fv.colony_events = &events;
    fx.observe(&w.view(), f.view(), fv, Some(1));
    let next = emitters(&mut fx, 0.5);
    assert_eq!(next[0], first);
    assert_ne!(next[0].id, next[1].id);
    assert_ne!(next[0].anchor, next[1].anchor);
}

#[test]
fn fx_feed_bounded_memory_under_a_truncated_event_stream() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    fx.config.max = 3;
    fx.config.colony.puff_life_s = 1.0;
    let mut ring = std::collections::VecDeque::new();
    for tick in 0..768 {
        ring.push_back(event(tick, id));
        if ring.len() > 256 {
            ring.pop_front();
        }
        observe(&mut fx, &w, &f, &a, tick, ring.make_contiguous());
        let max = fx.config.max;
        let frame = fx.frame(tick as f64 / f64::from(TICK_HZ));
        let packet = frame.packet();
        assert!(packet.emitters.len() <= max);
        assert!(packet.paths.is_empty());
        assert!(fx.held.len() <= fx.config.max);
    }
    assert!(
        fx.next_emitter > fx.config.max as u64,
        "expired slots can admit later events"
    );
}

#[test]
fn fx_feed_grounds_only_once_per_tick_when_trails_on() {
    let (w, f, a, _) = fixture();
    let mut fx = enabled();
    fx.config.trail = false;
    observe(&mut fx, &w, &f, &a, 0, &[]);
    observe(&mut fx, &w, &f, &a, 1, &[]);
    assert_eq!(fx.grounds_calls, 0);
    fx.config.trail = true;
    observe(&mut fx, &w, &f, &a, 2, &[]);
    observe(&mut fx, &w, &f, &a, 2, &[]);
    assert_eq!(fx.grounds_calls, 1);
    fx.config.on = false;
    observe(&mut fx, &w, &f, &a, 3, &[]);
    assert_eq!(fx.grounds_calls, 1);
}

#[test]
fn fx_feed_generation_and_rewind_clear_cursors_and_history() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 10, &[event(10, id)]);
    let generation = fx.frame(0.5).packet().generation;
    let mut fv = a.view();
    fv.tick = 10; // same tick in a different world still resets
    fx.observe(&w.view(), f.view(), fv, Some(2));
    let frame = fx.frame(0.5);
    let packet = frame.packet();
    assert_ne!(packet.generation, generation);
    assert!(packet.emitters.is_empty());
    let generation = packet.generation;
    fv.tick = 1;
    let events = [event(1, id)];
    fv.colony_events = &events;
    fx.observe(&w.view(), f.view(), fv, Some(2));
    assert_eq!(
        fx.held.len(),
        1,
        "the old cursor cannot suppress the new world's events"
    );
    fv.tick = 0;
    fv.colony_events = &[];
    fx.observe(&w.view(), f.view(), fv, Some(2));
    assert!(fx.frame(0.0).packet().emitters.is_empty());
    assert_ne!(fx.generation, generation);
}

#[test]
fn fx_feed_snap_load_and_ring_gap_invent_no_history() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 1000, &[event(0, id)]);
    assert!(
        fx.held.is_empty(),
        "expired moments at first observation are dropped"
    );
    let loaded = Fauna::load(&a.save()).unwrap();
    fx.observe(&w.view(), f.view(), loaded.view(), Some(2));
    assert!(fx.held.is_empty());
    // Only the retained ring is known after a skipped interval.
    observe(&mut fx, &w, &f, &a, 2000, &[event(2000, id)]);
    assert_eq!(fx.held.len(), 1);
}

#[test]
fn fx_feed_weights_are_analytic_and_pause_holds_in_both_directions() {
    let (w, f, a, id) = fixture();
    let mut sparse = enabled();
    let mut dense = enabled();
    for fx in [&mut sparse, &mut dense] {
        observe(fx, &w, &f, &a, 0, &[event(0, id)]);
    }
    let _ = dense.frame(0.1);
    let _ = dense.frame(0.3);
    let before = emitters(&mut sparse, 0.5);
    assert!(before[0].weight > 0.0 && before[0].weight < 1.0);
    assert_eq!(emitters(&mut dense, 0.5), before);
    assert_eq!(emitters(&mut dense, 0.5), before, "pause holds");
    for fx in [&mut sparse, &mut dense] {
        fx.config.on = false;
        observe(fx, &w, &f, &a, TICK_HZ as u64, &[]);
    }
    let _ = dense.frame(1.1);
    let _ = dense.frame(1.2);
    let after = emitters(&mut sparse, 1.5);
    assert_eq!(emitters(&mut dense, 1.5), after);
    assert_eq!(emitters(&mut dense, 1.5), after);
    assert!(after[0].weight < emitters(&mut sparse, 1.0)[0].weight);
}

/// A real crowned host with larvae and an anchored colony, without advancing the sim.
pub(super) fn ground_fixture() -> (World, Flora, Fauna) {
    let mut w = World::empty(Config {
        width: 16,
        height: 48,
        depth: 8,
        voxel_m: 0.125,
        ..Config::default()
    });
    for x in 0..16 {
        for z in 0..8 {
            w.apply(WorldCommand::SetMaterial {
                x,
                y: 1,
                z,
                material: Material::Soil,
            });
        }
    }
    let mut f = Flora::new(FloraConfig::default());
    let wood = f.config().species(Plant::Vaulttree).wood_max;
    assert!(f.apply(
        &w,
        FloraCommand::Seed {
            x: 4,
            z: 4,
            species: Plant::Vaulttree,
            wood
        }
    ));
    let stand = f.view().stands[0].clone();
    let host = LarvaHost::Stand(stand.id);
    // The fixture gives the bellwing its larvae itself: no lineage lays them by default.
    let mut config = FaunaConfig::default();
    config.founders[Founder::Bellwing.index()].larva = Some(Larva::BELLWING);
    let mut a = Fauna::new(config);
    a.introduce_colony(
        &w,
        &f,
        host,
        ColonyStart {
            workers: 30.0,
            pool_workers: 0.0,
        },
    )
    .expect("a live colony host");
    a.introduce_larvae(
        Founder::Bellwing,
        host,
        stand.site,
        None,
        Cohort {
            count: 20.0,
            organic: 1.0,
            mineral: 0.01,
            energy: 1.0,
            age_s: 1.0,
            unfed_s: 0.0,
            mother: None,
            dose: 0.0,
        },
    );
    (w, f, a)
}

#[test]
fn fx_feed_snapshot_grounds_equal_live_grounds_and_master_off_is_empty() {
    use crate::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier};
    let (w, f, a) = ground_fixture();
    let live = colony::grounds(&a.view(), &f.view(), &w.view());
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].hosts.len(), 1);
    assert!(
        live[0].hosts[0].kills_per_h > 0.0,
        "a populated hunting ground"
    );
    let events = [event(0, a.view().animals[0].id)];
    let mut av = a.view();
    av.colony_events = &events;
    let mut snapshot = PackSnapshot::default();
    SnapshotCopier::new(1).fill(&w.view(), f.view(), av, &mut snapshot);
    let mut mirror = Mirror::default();
    mirror.apply(&mut snapshot);
    let (world, flora, fauna) = mirror.views(&snapshot);
    assert_eq!(fauna.colony_events, events);
    assert_eq!(colony::grounds(&fauna, &flora, &world), live);
    let mut off = Effects::new(ParticleConfig {
        on: false, puff: true, swarm: true, trail: true, mist: true, mote: true,
        ..ParticleConfig::default()
    }, 0.5);
    off.observe(&world, flora, fauna, snapshot.world_id());
    assert!(off.frame(0.1).packet().emitters.is_empty());
    assert_eq!(off.grounds_calls, 0);
}

#[test]
fn fx_feed_trail_ids_paths_relative_bounds_and_cold_start() {
    let (w, f, a) = ground_fixture();
    let mut fx = Effects::new(
        ParticleConfig {
            on: true,
            trail: true,
            ..ParticleConfig::default()
        },
        2.0,
    );
    observe(&mut fx, &w, &f, &a, 1, &[]);
    let now = 1.0 / f64::from(TICK_HZ);
    let initial = emitters(&mut fx, now);
    assert_eq!(initial.len(), 1);
    assert_eq!(
        initial[0].weight, 0.0,
        "a first-observed stream starts cold"
    );
    let path_id = initial[0].path.expect("a named path");
    let points = fx.held[0].points.clone();
    assert_eq!(points[0], [0.0; 3]);
    assert!(
        points
            .iter()
            .all(|p| p.iter().map(|v| v * v).sum::<f32>().sqrt() <= initial[0].bound_vox)
    );
    observe(&mut fx, &w, &f, &a, 2, &[]);
    let next = emitters(&mut fx, 0.5);
    assert_eq!(initial[0].id, next[0].id);
    assert_eq!(next[0].path, Some(path_id));
    assert_eq!(fx.held[0].points, points);
    let mut presenter = fx.presenter_copy();
    assert!(Arc::ptr_eq(&fx.held, &presenter.held));
    assert!(Arc::ptr_eq(&fx.held[0].points, &points));
    let frame = presenter.frame(0.5);
    let packet = frame.packet();
    assert_eq!(packet.paths, &[(path_id, points.as_ref())]);
    // Omit a vanished territory only after the timestamped ecological fade.
    observe(&mut fx, &w, &f, &Fauna::new(FaunaConfig::default()), 3, &[]);
    let stop = fx.held[0].emitter.stop_s.unwrap();
    assert!(!emitters(&mut fx, stop).is_empty());
    let end = stop + f64::from(fx.fade_s);
    assert!(emitters(&mut fx, end).is_empty());
}

#[test]
fn fx_feed_bud_target_uses_relative_short_lap_and_is_a_swarm() {
    let (w, f, a) = ground_fixture();
    let home = a.view().animals[0].anchor.unwrap().host;
    let events = [ColonyEvent::Bud {
        tick: 0,
        mother: 1,
        daughter: 2,
        from: home,
        to: home,
    }];
    let mut fx = Effects::new(
        ParticleConfig {
            on: true,
            swarm: true,
            ..ParticleConfig::default()
        },
        2.0,
    );
    observe(&mut fx, &w, &f, &a, 0, &events);
    let e = emitters(&mut fx, 0.1)[0].clone();
    assert_eq!(e.kind, Kind::Swarm);
    assert_eq!(e.tone, fx.config.colony.swarm_tone);
    assert!(e.to.iter().all(|d| d.abs() < 1e-3), "mother and daughter nest on one host: {:?}", e.to);
    assert_eq!(
        super::colony::relative([7.5, 1.0, 2.0], [0.5, 3.0, 2.0], 8.0),
        [1.0, 2.0, 0.0]
    );
}

#[test]
fn frame_world_reads_the_world_clock_ahead_of_the_fauna_clock() {
    // The fixture's world stays at tick 0 while the fauna layer is at tick 40: the world's
    // clock is 40 ticks behind here (a founding's settling puts it ahead in a real run).
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 40, &[event(40, id)]);
    let hz = f64::from(TICK_HZ);
    let fauna_s = 40.0 / hz + 0.5;
    let by_fauna = emitters(&mut fx, fauna_s);
    assert_eq!(by_fauna.len(), 1, "the puff lives on the fauna clock");
    let by_world = fx.frame_world(fauna_s - 40.0 / hz).packet().emitters.to_vec();
    assert_eq!(by_world, by_fauna, "the same instant read on the world's clock");
    assert!(fx.frame_world(fauna_s).packet().emitters.iter().all(|e| e.weight >= by_fauna[0].weight));
}
