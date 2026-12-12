//! Specification-derived M2 checks against a full beacon build.
use super::*;
use cubarium_voxel::{Command as WorldCommand, Config, Material, Topology, World};
use cubarium_voxel_flora::{Command as PlantCommand, Flora, FloraConfig};

pub(crate) fn fixture(topology: Topology) -> (World, Flora) {
    let mut w = World::empty(Config {
        width: 37,
        depth: 19,
        height: 32,
        voxel_m: 0.25,
        seed: 31,
        topology,
        day: cubarium_voxel::weather::DayClock {
            start_hour: 12.0,
            ..Default::default()
        },
        ..Config::default()
    });
    for z in 0..19 {
        for x in 0..37 {
            w.apply(WorldCommand::SetMaterial {
                x,
                y: 2,
                z,
                material: Material::Soil,
            });
            w.apply(WorldCommand::AddWater {
                x,
                y: 2,
                z,
                volume_m3: 0.002,
            });
        }
    }
    let mut c = FloraConfig {
        voxel_m: 0.25,
        ..FloraConfig::default()
    };
    c.bloomcrown.nectar_per_s = 0.1;
    c.bloomcrown.nectar_cap = 0.1;
    let mut f = Flora::new(c);
    for (x, z) in [(0, 0), (19, 18)] {
        assert!(f.apply(
            &w,
            PlantCommand::Seed {
                x,
                z,
                species: Species::Bloomcrown,
                wood: f.config().bloomcrown.wood_max
            }
        ));
    }
    for _ in 0..2 {
        f.step(&mut w);
    }
    assert!(
        f.view().stands.iter().all(|s| s.nectar > 0.0),
        "fixture: flowers hold nectar"
    );
    (w, f)
}

fn assert_whole(b: &Beacons, w: &World, fv: &FloraView<'_>, full: f64) {
    let (list, scent) = Beacons::build(&w.view(), fv, full);
    let bits = |list: &[Beacon]| {
        list.iter()
            .map(|b| {
                (
                    b.kind.index(),
                    b.x.to_bits(),
                    b.z.to_bits(),
                    b.y_m.to_bits(),
                    b.sky.to_bits(),
                    b.power.to_bits(),
                    b.moving,
                    b.body,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(b.list()), bits(&list));
    assert_eq!(
        b.flowers_by_scent()
            .map(|(_, q)| q.to_bits())
            .collect::<Vec<_>>(),
        scent.iter().map(|q| q.to_bits()).collect::<Vec<_>>()
    );
}

#[test]
fn fm2_beacons_sips_and_emptying_match_full_build_on_both_clocks() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (mut w, mut f) = fixture(topology);
        let generation = f.view().crowns.generation();
        let full = f.view().stands[0].nectar * 4.0;
        let site = f.view().stands[0].site;
        let mut clocks = [Beacons::default(), Beacons::default()];
        for (b, enabled) in clocks.iter_mut().zip([true, false]) {
            b.refresh_clocked(&w.view(), &f.view(), full, enabled);
            assert_whole(b, &w, &f.view(), full);
        }
        // Flora's tick advances every world tick, while the crown generation stays
        // fixed. Explicit view ticks avoid stepping or growing the fixture.
        for (tick, want) in [(100, full / 16.0), (101, full / 16.0), (102, f64::MAX)] {
            assert!(f.take_stand_nectar(site, want).is_some());
            assert_eq!(f.view().crowns.generation(), generation);
            let fv = FloraView { tick, ..f.view() };
            for (b, enabled) in clocks.iter_mut().zip([true, false]) {
                b.refresh_clocked(&w.view(), &fv, full, enabled);
                assert_whole(b, &w, &fv, full);
            }
            assert_eq!(clocks[0].list(), clocks[1].list());
        }
        assert!(clocks[0].listed > 0, "fixture exercises listed updates");
        assert!(clocks[1].whole > 0, "off takes the full live-read path");
        // A terrain version moves without a plant step or a changed flora tick.
        w.apply(WorldCommand::SetMaterial {
            x: 19,
            y: 24,
            z: 18,
            material: Material::Rock,
        });
        for (b, enabled) in clocks.iter_mut().zip([true, false]) {
            b.refresh_clocked(&w.view(), &f.view(), full, enabled);
            assert_whole(b, &w, &f.view(), full);
        }
    }
}

#[test]
fn fm2_hand_built_stands_cannot_borrow_another_views_feed() {
    let (w, f) = fixture(Topology::Torus);
    let full = 1.0;
    let mut b = Beacons::default();
    b.refresh_clocked(&w.view(), &f.view(), full, true);
    let cursor = f.view().touch_cursor();
    let mut other_stands = f.view().stands.to_vec();
    other_stands[0].nectar *= 0.25;
    let fv = FloraView {
        tick: f.tick() + 1,
        stands: (&other_stands).into(),
        ..f.view()
    };
    assert!(
        fv.touched_since(cursor).is_none(),
        "equal length and generation do not prove identity"
    );
    b.refresh_clocked(&w.view(), &fv, full, true);
    assert_whole(&b, &w, &fv, full);
}

#[test]
fn fm2_body_light_lures_give_the_full_roster_nectar_plume() {
    use crate::{Command, Fauna, Founder, StartingStores, State};
    for topology in [Topology::Ring, Topology::Torus] {
        let (w, f) = fixture(topology);
        let mut config = FaunaConfig::default();
        config.scent.nectar_per_s = 1.0;
        config.scent.threshold = 0.0;
        config.light.lure_scent = 1.0;
        let mut fauna = Fauna::new(config);
        for (x, power, asleep) in [
            (1, 0.3, false),
            (5, 1.0, false),
            (9, 0.0, false),
            (12, 1.0, true),
        ] {
            assert!(fauna.apply(
                &w,
                Command::IntroduceFounder {
                    x,
                    z: 4,
                    founder: Founder::Lanternjaw,
                    stores: StartingStores::FULL,
                    heading_rad: 0.0
                }
            ));
            let id = fauna.view().ledger.births - 1;
            let mut a = fauna.body_mut(id);
            a.state = if asleep {
                State::Asleep
            } else {
                State::Resting
            };
            a.attached = None;
            a.founder_state.lure = power;
        }
        // Built under the layer's own nectar_full, as the warm check reads it.
        let full = fauna.config.scent.nectar_full;
        fauna
            .beacons
            .refresh_clocked(&w.view(), &f.view(), full, true);
        for pass in 0..2 {
            let lights = BodyLights::new(&fauna.config, fauna.animals(), &w.view(), pass);
            assert_eq!(lights.lures, lures(&fauna, &w.view()));
            assert_eq!(
                lights.lures.len(),
                2,
                "only awake lit lures enter the snapshot"
            );
            for observer in [u64::MAX, 0, 1] {
                let p = (0.4, 1.2, 1.1);
                let whole = crate::scent::nectar_plume_indexed(&fauna, &w.view(), p, observer, 0.0);
                let stage = crate::scent::nectar_plume_lured(
                    &fauna,
                    &w.view(),
                    p,
                    observer,
                    0.0,
                    Some(&lights.lures),
                );
                assert_eq!(stage, whole);
                assert!(whole.level > 0.0, "fixture: a nonempty plume");
                let no_lures = crate::scent::nectar_plume_lured(
                    &fauna,
                    &w.view(),
                    p,
                    observer,
                    0.0,
                    Some(&[]),
                );
                assert_ne!(stage, no_lures, "fixture: lures affect the answer");
            }
            fauna.core_mut().light_bodies =
                BodyLights::new(&fauna.config, fauna.animals(), &w.view(), fauna.tick());
            let a = fauna.animals()[0];
            let eye = eye_of(&fauna.config, &a, w.config().voxel_m).unwrap();
            let expected = crate::scent::nectar_plume_indexed(&fauna, &w.view(), eye, a.id, 0.0);
            for enabled in [true, false] {
                fauna.config_mut().maps.plant_clock = enabled;
                let mut own = Own::frozen(fauna.see(), 0);
                assert_eq!(
                    smell_nectar_own(&mut own, &a, &w.view(), &f.view(), 0.0),
                    Some(expected)
                );
                assert!(!own.bailed());
            }
            fauna.config_mut().maps.plant_clock = true;
            // A later stage must see both motion and changed lure power.
            let mut a = fauna.body_mut(0);
            a.pose.x += 0.5;
            a.founder_state.lure = 0.7;
        }
    }
}
