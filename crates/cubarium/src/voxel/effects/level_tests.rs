//! FX-SETTING: the Settings tab's particle level maps to the feed's knobs, and a change while
//! it runs never pops (kinds turned off fade by their normal fade, kinds turned on ease in,
//! a smaller budget only denies new admissions).
use super::tests::{emitters, enabled, event, fixture, ground_fixture, observe};
use super::*;

/// A config with every knob away from its default, so carried knobs are visible.
fn base() -> ParticleConfig {
    ParticleConfig {
        on: false,
        max: 10,
        soft_vox: 0.25,
        max_px: 12.0,
        puff: false,
        swarm: true,
        trail: false,
        mist: true,
        mote: false,
        event_fade_s: 0.75,
        colony: ColonyFx { swarm_count: 7, ..ColonyFx::default() },
        rimling: RimlingDots { dots_max: 5, ..RimlingDots::default() },
    }
}

#[test]
fn each_level_maps_as_listed_and_keeps_the_configs_other_knobs() {
    let b = base();
    // (level, on, max, puff, trail, swarm, mist, mote)
    let want = [
        (ParticleLevel::Off, false, None, false, false, false, false, false),
        (ParticleLevel::Low, true, Some(5), true, true, false, false, false),
        (ParticleLevel::Medium, true, Some(10), true, true, true, false, false),
        (ParticleLevel::High, true, Some(10), true, true, true, true, true),
    ];
    for (level, on, max, puff, trail, swarm, mist, mote) in want {
        let c = level.config(&b);
        assert_eq!(c.on, on, "{level:?} on");
        if let Some(max) = max {
            assert_eq!(c.max, max, "{level:?} budget");
        }
        assert_eq!((c.puff, c.trail, c.swarm, c.mist, c.mote), (puff, trail, swarm, mist, mote), "{level:?} kinds");
        assert_eq!((c.soft_vox, c.max_px, c.event_fade_s), (b.soft_vox, b.max_px, b.event_fade_s), "{level:?} keeps the drawing knobs");
        assert_eq!(c.colony, b.colony, "{level:?} keeps the colony looks");
        assert_eq!(ParticleLevel::parse(level.name()), Some(level));
        assert_eq!(ParticleLevel::of(&c), level, "{level:?} reads back as itself");
    }
    assert_eq!(ParticleLevel::parse("med"), None);
}

/// A trail stream held under Medium, observed at ticks 1..=`last`.
fn streaming(last: u64) -> (Effects, (cubarium_voxel::World, cubarium_voxel_flora::Flora, cubarium_voxel_fauna::Fauna)) {
    let fixture = ground_fixture();
    let mut fx = Effects::new(ParticleLevel::Medium.config(&ParticleConfig::default()), 2.0);
    for t in 1..=last {
        observe(&mut fx, &fixture.0, &fixture.1, &fixture.2, t, &[]);
    }
    assert_eq!(fx.held.len(), 1, "one trail stream");
    (fx, fixture)
}

#[test]
fn turning_particles_off_mid_run_fades_the_held_stream_from_the_frame_clock() {
    let tick_s = 1.0 / f64::from(TICK_HZ);
    let (mut fx, (w, f, a)) = streaming(2);
    // The frame clock runs ahead of the last packed tick (2 ticks = 0.1 s).
    let at = 1.0;
    let before = emitters(&mut fx, at)[0].weight;
    assert!(before > 0.0);
    fx.set_config(ParticleLevel::Off.config(&ParticleConfig::default()), at);
    assert_eq!(emitters(&mut fx, at)[0].weight, before, "no step at the change");
    let mid = emitters(&mut fx, at + 0.5)[0].weight;
    assert!(mid > 0.0 && mid < before, "fading: {before} -> {mid}");
    // A tick packed now (behind the frame clock) never shortens that fade.
    observe(&mut fx, &w, &f, &a, 3, &[]);
    assert!(3.0 * tick_s < at);
    assert_eq!(emitters(&mut fx, at + 0.5)[0].weight, mid, "a later tick keeps the fade");
    let fade_s = f64::from(fx.fade_s);
    assert!(emitters(&mut fx, at + fade_s).is_empty(), "gone once faded");
}

#[test]
fn turning_a_kind_on_mid_run_eases_it_in() {
    let (w, f, a) = ground_fixture();
    let mut fx = Effects::new(ParticleLevel::Off.config(&ParticleConfig::default()), 2.0);
    observe(&mut fx, &w, &f, &a, 1, &[]);
    assert!(emitters(&mut fx, 0.05).is_empty());
    fx.set_config(ParticleLevel::Low.config(&ParticleConfig::default()), 0.06);
    observe(&mut fx, &w, &f, &a, 2, &[]);
    let now = 2.0 / f64::from(TICK_HZ);
    let first = emitters(&mut fx, now);
    assert_eq!(first.len(), 1, "the trail is admitted from the next tick");
    assert_eq!(first[0].weight, 0.0, "and starts cold");
    let later = emitters(&mut fx, now + 0.5)[0].weight;
    assert!(later > 0.0 && later < 1.0, "easing in: {later}");
}

#[test]
fn a_smaller_budget_keeps_what_is_held_and_only_denies_new_records() {
    let (w, f, a, id) = fixture();
    let mut fx = enabled();
    let medium = ParticleLevel::Medium.config(&ParticleConfig { max: 4, ..fx.config().clone() });
    fx.set_config(medium.clone(), 0.0);
    let events: Vec<_> = (1..=4).map(|t| event(t, id)).collect();
    observe(&mut fx, &w, &f, &a, 4, &events);
    let held = emitters(&mut fx, 0.5);
    assert_eq!(held.len(), 4);
    let low = ParticleLevel::Low.config(&ParticleConfig { max: 4, ..medium });
    assert_eq!(low.max, 2);
    fx.set_config(low, 0.5);
    assert_eq!(emitters(&mut fx, 0.5), held, "puffs stay on at Low: nothing retired");
    observe(&mut fx, &w, &f, &a, 6, &[event(5, id), event(6, id)]);
    assert_eq!(fx.held.len(), 4, "no new record over the smaller budget");
}
