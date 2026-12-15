//! Independent host-share checks: endpoint refusal, retained brood, recovery and draw priority.
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config, DT, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed};

use crate::larva::LarvaHost;
use crate::step::{LarvaGoal, larva_goal};
use crate::{Actions, Command, Fauna, Founder, Pose, Reproduction, Scripted, StartingStores};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
const TREE: Site = Site { x: 2, y: 2, z: 4 };

fn world() -> World {
    let mut world = World::empty(Config {
        width: 16,
        height: 64,
        depth: 8,
        voxel_m: V,
        seed: 7,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        soil_hold_deg: 0.0,
        ..Config::default()
    });
    for z in 0..8 {
        for x in 0..16 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial {
                x: 6,
                y,
                z,
                material: Material::Rock,
            });
        }
    }
    world
}

fn tree(flora: &mut Flora, world: &World) -> LarvaHost {
    let wood = flora.config().species(Species::Vaulttree).wood_max;
    assert!(flora.apply(
        world,
        FloraCommand::Seed {
            x: TREE.x.into(),
            z: TREE.z,
            species: Species::Vaulttree,
            wood
        }
    ));
    let fv = flora.view();
    let stand = fv.stand_at(TREE).expect("fixture: tree");
    assert!(crate::larva::stand_hosts(&fv, stand), "fixture: leafy crown");
    LarvaHost::Stand(stand.id)
}

fn vine(flora: &mut Flora, world: &World) -> LarvaHost {
    let first = Face::new(6, 3, 2, FaceDir::NegX);
    let id = flora
        .seed_vine(
            world,
            VineSeed {
                root: Site { x: 5, y: 2, z: 2 },
                first,
                reserve: 100.0,
                lineage: None,
            },
        )
        .expect("fixture: vine");
    for y in 4..=10 {
        assert!(flora.cover_face(world, id, Face::new(6, y, 2, FaceDir::NegX), 1.0));
    }
    LarvaHost::Vine(id)
}

fn fixture(share: f64) -> (World, Flora, Fauna, u64) {
    let world = world();
    let mut fc = FloraConfig::default();
    fc.vaulttree.fruit_per_s = 0.0;
    fc.vaulttree.fruit_cap = 0.0;
    let flora = Flora::new(fc);
    let mut cfg = crate::larva::insect_config();
    let phys = &mut cfg.founders[BW.index()];
    let t = phys.larva.as_mut().expect("fixture: larva layer");
    t.vaulttree_share = share;
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    phys.active = crate::Activity::Always;
    let flight = phys.flight.as_mut().expect("fixture: flyer");
    flight.nest_search_m = 2.0;
    flight.band_max_m = 12.0;
    let core = &mut phys.core;
    core.maintenance_per_s = 0.0;
    core.growth_max_per_s = 0.0;
    core.reproduction = Reproduction {
        surplus_hold_s: DT,
        surplus_share: 1.0,
        surplus_floor: 0.0,
        birth_interval_s: 1000.0 * DT,
        incubation_s: 1000.0 * DT,
        clutch_size: 2,
        clutch_max: 0,
        egg_organic: core.reserve_of(core.body_max) / 8.0,
        clutch_hold_max_s: 0.0,
        nest_radius_m: 0.0,
        litters_per_year: 0,
        ..core.reproduction
    };
    let mut fauna = Fauna::new(cfg);
    assert!(fauna.apply(
        &world,
        Command::IntroduceAloft {
            pose: Pose {
                x: 6.0 * V - 0.6,
                z: 2.5 * V,
                y_m: 1.25,
                heading_rad: std::f64::consts::FRAC_PI_2
            },
            founder: BW,
            stores: StartingStores::FULL,
        }
    ));
    let id = fauna.animals()[0].id;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 0.0,
            turn: 0.0,
            feed: 0.0
        }]))
    ));
    let cost = fauna.config().founder(BW).core.reproduction.egg_organic * 2.0;
    fauna.body_mut(id).reproduction.brood = cost;
    (world, flora, fauna, id)
}

fn at_crown(fauna: &mut Fauna, flora: &Flora, id: u64) {
    let fv = flora.view();
    let low = crate::larva::crown_band(&fv, fv.stand_at(TREE).expect("tree")).expect("crown").0;
    fauna.body_mut(id).pose = Pose {
        x: (f64::from(TREE.x) + 0.5) * V,
        z: (f64::from(TREE.z) + 0.5) * V,
        y_m: low + 0.05,
        heading_rad: 0.0,
    };
}

fn targets(goal: LarvaGoal, host: LarvaHost) {
    match goal {
        LarvaGoal::Here(at) => assert_eq!(at.key, host, "wrong laying host"),
        LarvaGoal::Fly(p) => match host {
            LarvaHost::Field { .. } => unreachable!("no field hosts here"),
            LarvaHost::Stand(_) => {
                assert_eq!(p.x, (f64::from(TREE.x) + 0.5) * V, "flight must target crown x");
                assert_eq!(p.z, (f64::from(TREE.z) + 0.5) * V, "flight must target crown z");
            }
            LarvaHost::Vine(_) => {
                // The only vine is on x=6's west face, in the z=2 column.
                assert!(p.x > 4.0 * V && p.x < 6.0 * V, "flight must target vine: {p:?}");
                assert_eq!(p.z, 2.5 * V, "flight must target vine column");
            }
        },
    }
}

fn site_gate(fauna: &Fauna) -> u64 {
    let gate = crate::LAY_GATES.iter().position(|g| *g == "site").expect("site gate");
    fauna.lay_refusals_by_founder()[BW.index()][gate]
}

fn refuses_without_losing_brood(world: &World, flora: &mut Flora, fauna: &mut Fauna, id: u64, forbidden: LarvaHost) {
    assert_eq!(larva_goal(fauna, 0, &world.view(), flora), None, "exclusive share must refuse the other host");
    let before = *fauna.view().animal(id).expect("mother");
    let clutches = fauna.view().ledger.clutches_by_founder;
    let gate = site_gate(fauna);
    // One tick meets the explicitly one-tick surplus hold; a second checks persistence.
    for _ in 0..2 {
        fauna.step(world, flora);
        let a = *fauna.view().animal(id).expect("refused mother stays alive");
        assert_eq!(fauna.view().ledger.clutches_by_founder, clutches, "refusal lays no clutch");
        assert_eq!(
            fauna.view().larvae.host(forbidden).map_or(0.0, |h| h.count()),
            0.0,
            "no larvae on forbidden host"
        );
        assert_eq!(a.reproduction.given, before.reproduction.given, "refusal must not spend the clutch");
        assert!(a.reproduction.brood >= before.reproduction.brood, "refusal must retain earmarked brood");
        assert_eq!(a.reproduction.refractory_ticks, 0, "refusal must not start the birth interval");
        assert!(
            fauna.config().founder(BW).core.reproduction.hold_met(&a.reproduction),
            "refused mother remains ready"
        );
    }
    assert!(site_gate(fauna) >= gate + 2, "each ready refusal records LAY_SITE");
}

#[test]
fn crowns_only_holds_then_lays_the_same_brood_when_a_crown_arrives() {
    let (world, mut flora, mut fauna, id) = fixture(1.0);
    let vine = vine(&mut flora, &world);
    refuses_without_losing_brood(&world, &mut flora, &mut fauna, id, vine);
    let crown = tree(&mut flora, &world);
    targets(larva_goal(&mut fauna, 0, &world.view(), &flora).expect("new crown is a goal"), crown);
    // Move only the pose to the accepted host, preserving all post-refusal reproduction state.
    at_crown(&mut fauna, &flora, id);
    let before = fauna.view().animal(id).expect("same mother").reproduction.given;
    fauna.step(&world, &mut flora);
    assert_eq!(
        fauna.view().ledger.clutches_by_founder[BW.index()],
        1,
        "held clutch must lay when crown is reached"
    );
    assert_eq!(fauna.view().larvae.host(crown).expect("crown larvae").count(), 2.0);
    assert_eq!(fauna.view().larvae.host(vine).map_or(0.0, |h| h.count()), 0.0);
    let a = fauna.view().animal(id).expect("same mother survives laying");
    assert!(a.reproduction.given > before, "the retained clutch was paid");
}

#[test]
fn vines_only_refuses_a_crown_and_preserves_the_ready_clutch() {
    let (world, mut flora, mut fauna, id) = fixture(0.0);
    let crown = tree(&mut flora, &world);
    at_crown(&mut fauna, &flora, id);
    refuses_without_losing_brood(&world, &mut flora, &mut fauna, id, crown);
}

fn select_draw(fauna: &mut Fauna, world: &World, share: f64, stand: bool) {
    let id = fauna.animals()[0].id;
    // Probe keyed clutch identities, not simulation ticks. Even near either endpoint both
    // draw outcomes must actually be exercised, rather than relying on a lucky first draw.
    for n in 0..100_000 {
        fauna.body_mut(id).reproduction.given = f64::from(n) * 0.001;
        if crate::larva::draws_vaulttree(fauna, 0, world.config().seed, share) == stand {
            return;
        }
    }
    panic!("fixture: could not exercise share {share}, stand draw {stand}");
}

#[test]
fn interior_shares_fall_back_to_the_only_host_for_either_draw() {
    for share in [0.001, 0.5, 0.999] {
        for stand in [false, true] {
            for draw in [false, true] {
                let (world, mut flora, mut fauna, _) = fixture(share);
                let host = if stand { tree(&mut flora, &world) } else { vine(&mut flora, &world) };
                select_draw(&mut fauna, &world, share, draw);
                let goal = larva_goal(&mut fauna, 0, &world.view(), &flora)
                    .unwrap_or_else(|| panic!("share {share}, only stand {stand}, draw {draw}: fallback must find host"));
                targets(goal, host);
            }
        }
    }
}

#[test]
fn both_hosts_preserve_draw_priority_at_endpoints_and_interior_shares() {
    for share in [0.0, 0.001, 0.5, 0.999, 1.0] {
        for draw in [false, true] {
            if (share == 0.0 && draw) || (share == 1.0 && !draw) {
                continue;
            }
            let (world, mut flora, mut fauna, _) = fixture(share);
            let crown = tree(&mut flora, &world);
            let vine = vine(&mut flora, &world);
            select_draw(&mut fauna, &world, share, draw);
            targets(
                larva_goal(&mut fauna, 0, &world.view(), &flora).expect("both hosts available"),
                if draw { crown } else { vine },
            );
        }
    }
}
