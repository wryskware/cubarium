use super::*;
use cubarium_gpu::particles::Kind;
use cubarium_voxel::{Command as WorldCommand, Config, Material, TICK_HZ, World};
use cubarium_voxel_fauna::{
    Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores, colony::ColonyEvent,
};
use cubarium_voxel_flora::{Flora, FloraConfig};

fn fixture() -> (World, Flora, Fauna, u64) {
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
            heading_rad: 0.0
        }
    ));
    let id = fauna.view().animals[0].id;
    (world, flora, fauna, id)
}
fn enabled() -> Effects {
    Effects::new(
        ParticleConfig {
            on: true,
            puff: true,
            probe_lifetime_s: 10.0,
            ..ParticleConfig::default()
        },
        2.0,
    )
}
fn event(tick: u64, biter: u64) -> ColonyEvent {
    ColonyEvent::Deterred {
        tick,
        colony: 100,
        biter,
        factor: 0.5,
    }
}
fn observe(fx: &mut Effects, w: &World, f: &Flora, a: &Fauna, tick: u64, events: &[ColonyEvent]) {
    let mut fauna = a.view();
    fauna.tick = tick;
    fauna.colony_events = events;
    fx.observe(&w.view(), f.view(), fauna, Some(1));
}

#[test]
fn fx_feed_one_emitter_per_deterred_and_no_reemission() {
    let (w, f, a, id) = fixture();
    let events = [event(2, id), event(3, id)];
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 3, &events);
    assert_eq!(fx.held.len(), events.len());
    assert!(
        fx.held
            .iter()
            .all(|h| h.emitter.kind == Kind::Probe && h.emitter.weight == 0.0)
    );
    let seeds: Vec<_> = fx.held.iter().map(|h| h.emitter.seed).collect();
    assert_ne!(seeds[0], seeds[1]);
    observe(&mut fx, &w, &f, &a, 3, &events);
    observe(&mut fx, &w, &f, &a, 4, &events);
    assert_eq!(fx.held.len(), events.len());
    fx.frame(20.0);
    assert!(fx.held.is_empty());
    observe(&mut fx, &w, &f, &a, 5, &events);
    assert!(fx.held.is_empty());
}

#[test]
fn fx_feed_bounded_memory_under_event_stream() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    fx.config.max = 3;
    for tick in 0..256 {
        observe(&mut fx, &w, &f, &a, tick, &[event(tick, id)]);
        fx.frame(tick as f64 / f64::from(TICK_HZ));
        assert!(fx.held.len() <= fx.config.max);
        assert!(fx.emitters.len() <= fx.config.max);
        assert!(fx.path.len() <= 2 * fx.config.max);
    }
}

#[test]
fn fx_feed_grounds_only_once_per_tick_when_trails_on() {
    let (w, f, a, _) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 0, &[]);
    observe(&mut fx, &w, &f, &a, 1, &[]);
    assert_eq!(fx.grounds_calls, 0);
    fx.config.trail = true;
    observe(&mut fx, &w, &f, &a, 2, &[]);
    observe(&mut fx, &w, &f, &a, 2, &[]);
    assert_eq!(fx.grounds_calls, 1);
}

#[test]
fn fx_feed_snap_and_load_invent_no_history() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 1000, &[event(0, id)]);
    assert!(
        fx.held.is_empty(),
        "an expired moment at first observation is dropped"
    );
    let loaded = Fauna::load(&a.save()).unwrap();
    fx.observe(&w.view(), f.view(), loaded.view(), Some(2));
    assert!(fx.held.is_empty());
    observe(&mut fx, &w, &f, &a, 1, &[event(1, id)]);
    fx.frame(1.0 / f64::from(TICK_HZ));
    fx.frame(0.5);
    let weight = fx.held[0].emitter.weight;
    let mut view = a.view();
    view.tick = 0;
    fx.observe(&w.view(), f.view(), view, Some(3));
    fx.frame(0.0);
    assert_eq!(fx.held[0].emitter.weight, weight, "rewinding must not pop");
    fx.frame(0.1);
    assert!(fx.held[0].emitter.weight < weight);
}

#[test]
fn fx_feed_weights_ease_on_frame_clock_and_retire_at_zero() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    observe(&mut fx, &w, &f, &a, 0, &[event(0, id)]);
    assert_eq!(fx.frame(0.0).0[0].weight, 0.0);
    let before = fx.frame(0.2).0[0].weight;
    assert!(before > 0.0 && before < 1.0);
    assert_eq!(fx.frame(0.2).0[0].weight, before, "pause holds the picture");
    fx.config.on = false;
    let after = fx.frame(0.3).0[0].weight;
    assert!(after > 0.0 && after < before);
    assert!((before - after) <= 0.1 / fx.fade_s + f32::EPSILON);
    assert!(fx.frame(1.0).0.is_empty());
}

#[test]
fn fx_feed_default_is_empty_and_snapshot_preserves_events() {
    use crate::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier};
    let (w, f, a, id) = fixture();
    let events = [event(0, id)];
    let mut fauna = a.view();
    fauna.colony_events = &events;
    let mut snapshot = PackSnapshot::default();
    SnapshotCopier::new(1).fill(&w.view(), f.view(), fauna, &mut snapshot);
    let mut mirror = Mirror::default();
    mirror.apply(&mut snapshot);
    let (world, flora, fauna) = mirror.views(&snapshot);
    assert_eq!(fauna.colony_events, events);
    assert_eq!(fauna.larvae, a.view().larvae);
    let mut off = Effects::default();
    off.observe(&world, flora, fauna, Some(1));
    assert!(off.frame(0.1).0.is_empty());
    assert_eq!(off.grounds_calls, 0);
}
