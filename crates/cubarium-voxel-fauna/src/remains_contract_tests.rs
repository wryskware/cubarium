//! Remains contracts with short intervals and exact dyadic stocks where possible.

use super::act::{founder_feed, kill_into};
use super::deaths::depart;
use super::predation_fixture::{SURFACE_Y, VOXEL_M, animal, clock_off, introduce};
use crate::remains::{decay, end_spent};
use crate::{Departure, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::{Command, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const CENTRE: Site = Site {
    x: 8,
    y: SURFACE_Y,
    z: 6,
};
const ADULT: StartingStores = StartingStores {
    body: 1.0,
    reserve: 0.5,
};

fn plain(rate: f64, interval: f64) -> (World, Flora, Fauna) {
    let mut config = FaunaConfig::default();
    config.remains.decay_every_s = interval;
    config.remains.spent_fraction = 0.25;
    config.hunt.meal_first = true;
    config.hunt.carcass_scan_m = 10.0;
    config.founders[Founder::Browser.index()].core.n_tissue = 0.25;
    config.founders[Founder::Browser.index()]
        .core
        .energy_density = 8.0;
    let mut fauna = Fauna::new(config);
    fauna.set_births_enabled(false);
    let flora = Flora::new(FloraConfig {
        initial_mineral: 0.0,
        carrion_decomposition: rate,
        ..FloraConfig::default()
    });
    (clock_off(7), flora, fauna)
}

fn index(fauna: &Fauna, id: u64) -> usize {
    fauna
        .animals()
        .iter()
        .position(|a| a.id == id)
        .expect("live")
}

fn kill(fauna: &mut Fauna, flora: &mut Flora, world: &World, id: u64, cause: Departure) {
    let i = index(fauna, id);
    fauna.lane(|cx| depart(cx, &world.view(), flora, vec![(i, cause)]));
}

fn rot(fauna: &mut Fauna, flora: &mut Flora, dt: f64) {
    let spent = fauna.config.remains.spent_fraction;
    fauna.lane(|cx| {
        decay(cx, flora, dt);
        end_spent(cx, flora, spent);
    });
}

fn books(fauna: &Fauna, flora: &Flora) {
    let a = fauna.view();
    let p = flora.view();
    for (held, expected) in [
        (a.organic(), a.ledger.expected_organic()),
        (a.mineral(), a.ledger.expected_mineral()),
        (a.energy(), a.ledger.expected_energy()),
        (p.organic(), p.ledger.expected_organic()),
        (p.mineral(), p.ledger.expected_mineral()),
        (p.energy(), p.ledger.expected_energy()),
    ] {
        assert!(
            (held - expected).abs() <= 1e-12 * held.abs().max(expected.abs()).max(1.0),
            "held {held}, expected {expected}"
        );
    }
    assert_eq!(
        a.ledger.deposited_organic_out,
        p.ledger.deposited_organic_in
    );
    assert_eq!(
        a.ledger.deposited_mineral_out,
        p.ledger.deposited_mineral_in
    );
    assert_eq!(a.ledger.deposited_energy_out, p.ledger.deposited_energy_in);
}

#[test]
fn stepped_rot_lands_at_the_inclusive_spent_threshold() {
    // Each dt retains q = 1 - rate * dt of each stock. Here q = 1/2, so the
    // second step's 1/4 exactly equals the spent fraction. This site is alone:
    // scale Browser body_max so the dyadic 8.0-unit test carcass fits on CENTRE.
    let (world, mut flora, mut fauna) = plain(0.5, 1.0);
    std::sync::Arc::make_mut(&mut fauna.config).founders[Founder::Browser.index()].core.body_max = 512.0;
    let id = fauna
        .lay_remains(CENTRE, Founder::Browser, 8.0, 0.25, VOXEL_M)
        .unwrap();
    let ground = |flora: &Flora| {
        let g = flora.view();
        let g = g.ground_at(CENTRE).expect("mineral shed");
        (g.carrion, g.mineral, g.carrion_mineral, g.carrion_energy)
    };
    for _ in 0..cubarium_voxel::ticks_at_least_one(1.0) {
        fauna.step(&world, &mut flora);
    }
    let view = fauna.view();
    let body = &view.remains[0];
    assert_eq!(body.id, id);
    assert_eq!(
        body.held,
        Taken {
            organic: 4.0,
            mineral: 1.0,
            energy: 32.0
        }
    );
    assert_eq!(ground(&flora), (0.0, 1.0, 0.0, 0.0));
    books(&fauna, &flora);

    let mut restored = Fauna::load_in_world(&fauna.save(), &world).unwrap();
    let mut restored_flora =
        cubarium_voxel_flora::snapshot::decode(&cubarium_voxel_flora::snapshot::encode(&flora))
            .unwrap();
    for _ in 0..cubarium_voxel::ticks_at_least_one(1.0) {
        fauna.step(&world, &mut flora);
        restored.step(&world, &mut restored_flora);
    }
    assert!(fauna.view().remains.is_empty());
    assert_eq!(ground(&flora), (2.0, 1.5, 0.5, 16.0));
    assert_eq!(fauna.view().ledger.decomposed_organic_out, 6.0);
    assert_eq!(fauna.view().ledger.decomposed_energy_out, 48.0);
    assert_eq!(fauna.view().organic(), 0.0);
    assert_eq!(flora.view().mineral(), 2.0);
    books(&fauna, &flora);
    assert!(
        fauna.save() == restored.save(),
        "fauna differs after a decay checkpoint"
    );
    assert!(
        cubarium_voxel_flora::snapshot::encode(&flora)
            == cubarium_voxel_flora::snapshot::encode(&restored_flora),
        "flora differs after a decay checkpoint"
    );
}

#[test]
fn a_natural_death_on_a_decay_tick_has_no_prior_time_to_rot() {
    let (world, mut flora, mut fauna) = plain(0.5 / DT, DT);
    let id = introduce(&mut fauna, &world, Founder::Blind, ADULT);
    fauna.body_mut(id).lifespan_ticks = 1;
    fauna.step(&world, &mut flora);
    let view = fauna.view();
    assert!(
        view.animal(id).is_none(),
        "the littershredder died in the ordinary step"
    );
    let body = &view.remains[0];
    assert_eq!((body.id, body.cause), (id, Departure::Aged));
    let actual = (body.held, body.rot, flora.view().mineral());
    assert_eq!(
        actual,
        (body.at_death, 0.0, 0.0),
        "no decay or ground transfer on the death tick"
    );
}

#[test]
fn causes_share_a_record_and_the_killers_stomach_gains_only_the_first_bite() {
    let run = |cause| {
        let (world, mut flora, mut fauna) = plain(0.0, 1.0);
        let prey = introduce(&mut fauna, &world, Founder::Browser, ADULT);
        let eater = introduce(&mut fauna, &world, Founder::Lanternjaw, ADULT);
        let a = animal(&fauna, prey);
        let totals = |fauna: &Fauna| {
            let v = fauna.view();
            [v.organic(), v.mineral(), v.energy()]
        };
        let before = totals(&fauna);
        let starting_food = animal(&fauna, eater).stomach.total();
        if matches!(cause, Departure::Killed { .. }) {
            let i = index(&fauna, prey);
            fauna.lane(|cx| kill_into(cx, &mut flora, i, cause, Some(&world.view()), Some(eater)));
        } else {
            kill(&mut fauna, &mut flora, &world, prey, cause);
        }
        let view = fauna.view();
        assert_eq!(view.remains.len(), 1);
        assert!(
            flora.view().ground.is_empty(),
            "{cause:?} reached the ground at death"
        );
        let mut body = view.remains[0].clone();
        assert_eq!(
            (body.id, body.site, body.lineage, body.cause),
            (prey, a.site, a.founder, cause)
        );
        let after = view.animal(eater).unwrap().stomach.total();
        let bite = Taken {
            organic: after.organic - starting_food.organic,
            mineral: after.mineral - starting_food.mineral,
            energy: after.energy - starting_food.energy,
        };
        for (initial, held, eaten) in [
            (body.at_death.organic, body.held.organic, bite.organic),
            (body.at_death.mineral, body.held.mineral, bite.mineral),
            (body.at_death.energy, body.held.energy, bite.energy),
        ] {
            assert!(initial > 0.0);
            assert!((initial - (held + eaten)).abs() <= 1e-14 * initial);
        }
        for (before, after) in before.into_iter().zip(totals(&fauna)) {
            assert!((before - after).abs() <= 1e-14 * before);
        }
        assert_eq!(
            bite.organic > 0.0,
            matches!(cause, Departure::Killed { .. })
        );
        books(&fauna, &flora);
        body.held = body.at_death;
        body.cause = Departure::Aged;
        body
    };
    let aged = run(Departure::Aged);
    for cause in [
        Departure::Starved,
        Departure::Drowned,
        Departure::Fell,
        Departure::Killed {
            by: Founder::Lanternjaw,
        },
    ] {
        assert_eq!(run(cause), aged, "{cause:?}");
    }
}

#[test]
fn small_bodies_end_by_eating_or_rot_with_the_same_matter_accounted_for() {
    for founder in [Founder::Blind, Founder::Bellwing] {
        for eaten in [false, true] {
            let (world, mut flora, mut fauna) = plain(0.5, 1.0);
            let id = introduce(&mut fauna, &world, founder, ADULT);
            kill(&mut fauna, &mut flora, &world, id, Departure::Aged);
            let original = fauna.view().remains[0].at_death;
            assert!(original.organic > 0.0 && original.mineral > 0.0 && original.energy > 0.0);
            if eaten {
                let cut = crate::ecs::colony_lane(fauna.ecs_mut(), |lane| {
                    lane.take_remains(id, original.organic)
                });
                assert_eq!(cut, original);
                rot(&mut fauna, &mut flora, 0.0);
                assert!(flora.view().ground.is_empty());
                assert_eq!(fauna.view().ledger.butchered_out, original);
            } else {
                rot(&mut fauna, &mut flora, 1.0);
                assert_eq!(fauna.view().remains[0].held.organic, original.organic * 0.5);
                rot(&mut fauna, &mut flora, 1.0);
                assert_eq!(flora.view().organic(), original.organic * 0.25);
                assert!(
                    (flora.view().mineral() - original.mineral).abs() <= 1e-14 * original.mineral
                );
            }
            assert!(
                fauna.view().remains.is_empty(),
                "{founder:?}, taken={eaten}"
            );
            books(&fauna, &flora);
        }
    }
}

#[test]
fn rot_sheds_only_to_faces_that_still_support_the_footprint() {
    let (mut world, mut flora, mut fauna) = plain(0.5 / DT, DT);
    let id = introduce(&mut fauna, &world, Founder::Browser, ADULT);
    kill(&mut fauna, &mut flora, &world, id, Departure::Aged);
    let faces = fauna.view().remains[0].faces.clone();
    assert!(faces.len() > 1);
    let missing = faces[1];
    world.apply(Command::SetMaterial {
        x: i64::from(missing.x),
        y: missing.y,
        z: missing.z,
        material: Material::Air,
    });
    assert!(
        !world
            .view()
            .is_support(i64::from(missing.x), missing.y, missing.z)
    );
    fauna.step(&world, &mut flora);
    books(&fauna, &flora);
    for g in flora.view().ground {
        assert!(
            world
                .view()
                .is_support(i64::from(g.site.x), g.site.y, g.site.z),
            "shed mineral onto an absent face {:?}",
            g.site
        );
    }
}

#[test]
fn a_footprint_bite_requires_the_mouths_standing_row() {
    for (raised, expected_bite) in [(false, true), (true, false)] {
        let (mut world, mut flora, mut fauna) = plain(0.0, 1.0);
        let id = introduce(&mut fauna, &world, Founder::Browser, ADULT);
        kill(&mut fauna, &mut flora, &world, id, Departure::Aged);
        let edge = Site { x: 9, ..CENTRE };
        assert!(fauna.view().remains[0].faces.contains(&edge));
        let standing = if raised {
            let y = edge.y + 1;
            world.apply(Command::SetMaterial {
                x: i64::from(edge.x),
                y,
                z: edge.z,
                material: Material::Rock,
            });
            Site { y, ..edge }
        } else {
            edge
        };
        let eater = introduce(&mut fauna, &world, Founder::Blind, ADULT);
        {
            let mut a = fauna.body_mut(eater);
            a.site = standing;
            a.pose = Pose::at_site(standing, VOXEL_M);
            a.eating = true;
        }
        let i = index(&fauna, eater);
        let before = fauna.view().remains[0].held;
        let phys = *fauna.config.founder(Founder::Blind);
        let manifest = fauna.config.manifest(Founder::Blind);
        let geometry = phys.body_at(animal(&fauna, eater).body);
        let bit = fauna.lane(|cx| {
            founder_feed(
                cx,
                i,
                &world.view(),
                &mut flora,
                &manifest,
                &geometry,
                &phys,
                1.0,
            )
        });
        assert_eq!(bit, expected_bite);
        assert_eq!(
            fauna.view().remains[0].held.organic < before.organic,
            expected_bite
        );
        books(&fauna, &flora);
    }
}

#[test]
fn a_body_dead_on_either_torus_seam_wraps_its_faces_and_a_checkpoint_keeps_them() {
    use cubarium_voxel::{Config, Topology};
    use cubarium_voxel_flora::snapshot;

    let (width, depth) = (20, 14);
    let mut world = World::empty(Config {
        width,
        depth,
        height: 8,
        voxel_m: VOXEL_M,
        topology: Topology::Torus,
        seed: 7,
        ..Config::default()
    });
    for x in 0..width {
        for z in 0..depth {
            for y in 1..=SURFACE_Y {
                world.apply(Command::SetMaterial {
                    x: i64::from(x),
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    // BONDS-EAT: no rule moves a dead body any more, so the body dies on the seam.
    for to in [Site { x: 0, ..CENTRE }, Site { x: 0, z: 0, ..CENTRE }] {
        let (_, mut flora, mut fauna) = plain(0.5, 1.0);
        let id = introduce(&mut fauna, &world, Founder::Browser, ADULT);
        {
            let mut a = fauna.body_mut(id);
            a.site = to;
            a.pose = Pose::at_site(to, VOXEL_M);
        }
        kill(&mut fauna, &mut flora, &world, id, Departure::Aged);
        let mut want = Vec::new();
        for dx in [-1, 0, 1] {
            for dz in [-1, 0, 1] {
                want.push(Site {
                    x: (to.x as i32 + dx).rem_euclid(width as i32) as u32,
                    z: (to.z as i32 + dz).rem_euclid(depth as i32) as u32,
                    y: to.y,
                });
            }
        }
        want.sort();
        let mut got = fauna.view().remains[0].faces.clone();
        got.sort();
        assert_eq!(got, want, "{to:?}");
        let mut arm = Fauna::load_in_world(&fauna.save(), &world).unwrap();
        let mut restored_flora = snapshot::decode(&snapshot::encode(&flora)).unwrap();
        rot(&mut fauna, &mut flora, 1.0);
        rot(&mut arm, &mut restored_flora, 1.0);
        assert!(fauna.save() == arm.save(), "fauna after a load on the seam {to:?}");
        assert!(snapshot::encode(&flora) == snapshot::encode(&restored_flora), "flora after a load on the seam {to:?}");
        books(&fauna, &flora);
    }
}

#[test]
fn perception_counts_bodies_once_and_replaces_a_stale_id_after_load() {
    use crate::perception::{Want, refresh};

    let (world, mut flora, mut fauna) = plain(0.0, 1.0);
    let old = introduce(&mut fauna, &world, Founder::Browser, ADULT);
    kill(&mut fauna, &mut flora, &world, old, Departure::Aged);
    let other = fauna
        .lay_remains(
            Site { x: 10, ..CENTRE },
            Founder::Browser,
            1.0,
            0.0,
            VOXEL_M,
        )
        .unwrap();
    let see = introduce(&mut fauna, &world, Founder::Lanternjaw, ADULT);
    let refresh_ids = |fauna: &mut Fauna| {
        let i = index(fauna, see);
        fauna.lane(|cx| {
            refresh(
                cx,
                i,
                &world.view(),
                None,
                Want {
                    carcasses: true,
                    ..Want::default()
                },
            )
        });
        fauna
            .percept(see)
            .unwrap()
            .carcass_ids()
            .collect::<Vec<_>>()
    };
    assert!(fauna.view().remains[0].faces.len() > 1);
    assert_eq!(refresh_ids(&mut fauna), [old, other]);
    let cut = crate::ecs::colony_lane(fauna.ecs_mut(), |lane| lane.take_remains(old, f64::MAX));
    assert!(cut.organic > 0.0);
    rot(&mut fauna, &mut flora, 0.0);
    let mut loaded = Fauna::load_in_world(&fauna.save(), &world).unwrap();
    let stale: Vec<_> = loaded.percept(see).unwrap().carcass_ids().collect();
    assert_eq!(
        stale,
        [old, other],
        "the checkpoint contains the old observation"
    );
    let replacement = loaded
        .lay_remains(CENTRE, Founder::Browser, 1.0, 0.0, VOXEL_M)
        .unwrap();
    assert!(replacement > see.max(other));
    assert_eq!(
        crate::ecs::colony_lane(loaded.ecs_mut(), |lane| lane.take_remains(old, 1.0)),
        Taken::default()
    );
    assert_eq!(refresh_ids(&mut loaded), [other, replacement]);
    books(&loaded, &flora);
}

#[test]
fn a_stale_targeted_meal_cannot_bite_a_replacement_at_the_same_place() {
    let (world, mut flora, mut fauna) = plain(0.0, 1.0);
    let hunter = introduce(&mut fauna, &world, Founder::Chorister, ADULT);
    fauna.body_mut(hunter).eating = true;
    let a = animal(&fauna, hunter);
    let geometry = fauna.config.founder(Founder::Chorister).body_at(a.body);
    let (x, z) = crate::body::mouth_columns(&world.view(), &a.pose, &geometry)[0];
    let site = Site {
        x: x.rem_euclid(i64::from(world.config().width)) as u32,
        y: a.site.y,
        z,
    };
    let old = fauna
        .lay_remains(site, Founder::Browser, 1.0, 0.0, VOXEL_M)
        .unwrap();
    crate::ecs::colony_lane(fauna.ecs_mut(), |lane| lane.take_remains(old, f64::MAX));
    rot(&mut fauna, &mut flora, 0.0);
    let new = fauna
        .lay_remains(site, Founder::Browser, 1.0, 0.0, VOXEL_M)
        .unwrap();
    assert_ne!(new, old);
    let i = index(&fauna, hunter);
    let action = fauna.lane(|cx| crate::hunt::meal_step_to(cx, i, &world.view(), old));
    assert!(
        action.is_none(),
        "the stale meal requested an action at its replacement: {action:?}"
    );
}

fn scent_scene() -> (World, Flora, Fauna, u64) {
    let (world, mut flora, mut fauna) = plain(0.0, 1.0);
    let config = std::sync::Arc::make_mut(&mut fauna.config);
    config.scent.carrion_per_s = 2.0;
    config.scent.diffuse_fraction = 0.0;
    config.scent.cell_m = VOXEL_M;
    config.scent.half_life_s = crate::senses::UPDATE_S;
    config.scent.threshold = 0.0;
    let id = introduce(&mut fauna, &world, Founder::Browser, ADULT);
    kill(&mut fauna, &mut flora, &world, id, Departure::Aged);
    (world, flora, fauna, id)
}

#[test]
fn a_large_body_emits_once_and_leaves_no_source_when_emptied() {
    let (world, mut flora, mut fauna, id) = scent_scene();
    let r = &fauna.view().remains[0];
    assert!(r.faces.len() > 1);
    let want = r.held.organic * (2.0 * crate::senses::UPDATE_S * 0.5);
    let faces = r.faces.clone();
    let mut scent = crate::scent::ScentField::default();
    let level = |s: &crate::scent::ScentField, site: Site| {
        s.level(
            &world.view(),
            crate::ScentChannel::Carrion,
            i64::from(site.x),
            site.y,
            site.z,
        )
    };
    scent.update_with(
        &world.view(),
        &flora.view(),
        &[],
        fauna.view().remains,
        &fauna.config,
    );
    assert_eq!(level(&scent, CENTRE), want);
    crate::ecs::colony_lane(fauna.ecs_mut(), |lane| lane.take_remains(id, f64::MAX));
    rot(&mut fauna, &mut flora, 0.0);
    scent.update_with(
        &world.view(),
        &flora.view(),
        &[],
        fauna.view().remains,
        &fauna.config,
    );
    assert_eq!(level(&scent, CENTRE), want * 0.5, "only trail persistence");
    for site in faces.into_iter().filter(|&s| s != CENTRE) {
        assert_eq!(level(&scent, site), 0.0, "no source on footprint edges");
    }
}

fn pack_member(fauna: &mut Fauna, world: &World) -> (u64, u64) {
    let den = Site { x: 3, ..CENTRE };
    let pack = fauna
        .found_group(world, den, Founder::Chorister, ADULT, 0.0, 1).first().copied()
        .unwrap();
    let hound = fauna
        .animals()
        .iter()
        .find(|a| crate::test_social::hound(a))
        .unwrap()
        .id;
    (pack, hound)
}

#[test]
fn a_veilhound_recognizes_its_prey_by_id_when_two_bodies_overlap() {
    use crate::pack::tactics::tactic;
    use crate::{Actions, Hound, Percept, Track};

    let (world, mut flora, mut fauna) = plain(0.0, 1.0);
    let (_pack, hound) = pack_member(&mut fauna, &world);
    let bystander = fauna
        .lay_remains(CENTRE, Founder::Browser, 1.0, 0.25, VOXEL_M)
        .unwrap();
    let victim = introduce(&mut fauna, &world, Founder::Browser, ADULT);
    let i = index(&fauna, victim);
    let seen = animal(&fauna, victim);
    fauna.lane(|cx| {
        kill_into(
            cx,
            &mut flora,
            i,
            Departure::Killed {
                by: Founder::Chorister,
            },
            Some(&world.view()),
            None,
        )
    });
    let tick = fauna.tick();
    {
        let mut a = fauna.body_mut(hound);
        a.site = CENTRE;
        a.pose = Pose::at_site(CENTRE, VOXEL_M);
        a.eating = true;
    }
    fauna.side_mut(|s| {
        s.percepts.insert(
            hound,
            Percept {
                tick,
                focus: Track {
                    known: true,
                    id: victim,
                    lineage: Founder::Browser.index() as u8,
                    x: seen.pose.x,
                    z: seen.pose.z,
                    tick,
                    ..Track::default()
                },
                ..Percept::default()
            },
        );
        s.hounds.insert(
            hound,
            Hound {
                target: Some(victim),
                committed: true,
                until_tick: tick + 20,
                ..Hound::default()
            },
        );
    });
    let i = index(&fauna, hound);
    fauna.lane(|cx| {
        tactic(
            cx,
            i,
            &world.view(),
            &flora.view(),
            false,
            1.0,
            Actions::REST,
            None,
        )
    });
    assert_ne!(bystander, victim);
    assert_eq!(
        fauna.side().hounds.get(&hound).and_then(|h| h.feast),
        Some(victim),
        "the bystander cannot count as the chased prey"
    );
    books(&fauna, &flora);
}

#[test]
fn saved_carcass_memories_do_not_retarget_a_new_body_at_the_same_site() {
    use crate::pack::tactics::tactic;
    use crate::{Actions, Hound};

    let (world, mut flora, mut fauna) = plain(0.0, 1.0);
    let (_pack, hound) = pack_member(&mut fauna, &world);
    let old = fauna
        .lay_remains(CENTRE, Founder::Browser, 1.0, 0.25, VOXEL_M)
        .unwrap();
    let now = fauna.tick();
    // The high bit distinguishes a remains shun from a shun of the animal while alive.
    let carcass_tag = 1_u64 << 63;
    let old_shun = (old | carcass_tag, now + 16);
    fauna.side_mut(|s| {
        s.hounds.insert(
            hound,
            Hound {
                feast: Some(old),
                carcass: Some(old),
                shunned: [old_shun, (0, 0), (0, 0), (0, 0)],
                ..Hound::default()
            },
        );
    });
    crate::ecs::colony_lane(fauna.ecs_mut(), |lane| lane.take_remains(old, f64::MAX));
    rot(&mut fauna, &mut flora, 0.0);
    let mut loaded = Fauna::load_in_world(&fauna.save(), &world).unwrap();
    let memo = loaded.hound(hound).unwrap();
    assert_eq!(
        (memo.carcass, memo.shunned[0]),
        (Some(old), old_shun)
    );
    assert_eq!(loaded.side().hounds.get(&hound).and_then(|h| h.feast), Some(old));
    let replacement = loaded
        .lay_remains(CENTRE, Founder::Browser, 1.0, 0.75, VOXEL_M)
        .unwrap();
    assert!(replacement > old);
    let before = loaded.view().remains[0].clone();
    let i = index(&loaded, hound);
    loaded.lane(|cx| {
        tactic(
            cx,
            i,
            &world.view(),
            &flora.view(),
            false,
            1.0,
            Actions::REST,
            None,
        );
    });
    assert_ne!(loaded.side().hounds.get(&hound).and_then(|h| h.feast), Some(replacement));
    assert_ne!(
        loaded.hound(hound).unwrap().shunned[0].0,
        replacement | carcass_tag
    );
    assert_eq!(loaded.view().remains, [before]);
    books(&loaded, &flora);
}

#[test]
fn a_face_flooded_after_death_receives_mineral_but_no_body_height() {
    let (mut world, mut flora, mut fauna) = plain(0.5, 1.0);
    let id = introduce(&mut fauna, &world, Founder::Browser, ADULT);
    kill(&mut fauna, &mut flora, &world, id, Departure::Aged);
    let body = &fauna.view().remains[0];
    let n = body.faces.len();
    assert!(n > 1);
    let face = body.site;
    let share = body.held.mineral * 0.5 / n as f64;
    world.apply(Command::AddWater {
        x: i64::from(face.x),
        y: face.y + 1,
        z: face.z,
        volume_m3: VOXEL_M.powi(3) / 2.0,
    });
    assert!(
        world
            .view()
            .water_depth_m(i64::from(face.x), face.y, face.z)
            > 0.0
    );
    assert!(world.view().is_support(i64::from(face.x), face.y, face.z));
    assert!(
        flora.view().ground.is_empty(),
        "fresh remains cannot add pile height"
    );
    rot(&mut fauna, &mut flora, 1.0);
    let plants = flora.view();
    let flooded = plants.ground_at(face).unwrap();
    assert!((flooded.mineral - share).abs() < 1e-14 * share);
    for g in plants.ground {
        assert_eq!(
            plants.config.pile_height_m(g, VOXEL_M),
            0.0,
            "a live decay record has no ground pile"
        );
    }
    books(&fauna, &flora);
}

#[test]
fn scheduled_scent_does_not_reemit_an_emptied_body_between_ground_scans() {
    let (world, mut flora, mut fauna, id) = scent_scene();
    let mut scent = crate::scent::ScentField::default();
    let level = |s: &crate::scent::ScentField| {
        s.level(
            &world.view(),
            crate::ScentChannel::Carrion,
            i64::from(CENTRE.x),
            CENTRE.y,
            CENTRE.z,
        )
    };
    scent.update_in(
        &world.view(),
        &flora.view(),
        &[],
        fauna.view().remains,
        &fauna.config,
        Some(1),
    );
    let start = level(&scent);
    assert!(start > 0.0);
    crate::ecs::colony_lane(fauna.ecs_mut(), |lane| lane.take_remains(id, f64::MAX));
    rot(&mut fauna, &mut flora, 0.0);
    assert!(fauna.view().remains.is_empty() && flora.view().ground.is_empty());
    scent.update_in(
        &world.view(),
        &flora.view(),
        &[],
        fauna.view().remains,
        &fauna.config,
        Some(1),
    );
    assert_eq!(
        level(&scent),
        start * 0.5,
        "residue can persist without a fresh emission"
    );
}
