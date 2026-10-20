//! Focused regressions for the colony review fixes.
use super::*;
use crate::colony::{self, ColonyStart};
use crate::edit::Spot;
use crate::larva::LarvaHost;
use crate::{FaunaConfig, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
use cubarium_voxel_flora::{Command as FloraCommand, FaceLayer, FloraConfig, Species as Plant};

fn fixture() -> (World, Flora, Fauna, u64) {
    let mut world = World::empty(VoxelConfig {
        width: 40,
        height: 64,
        depth: 16,
        voxel_m: 0.25,
        ..VoxelConfig::default()
    });
    for z in 0..16 {
        for x in 0..40 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    let mut fc = FloraConfig::default();
    fc.vaulttree.fruit_per_s = 0.0;
    fc.vaulttree.fruit_cap = 0.0;
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(
        &world,
        FloraCommand::Seed {
            x: 20,
            z: 8,
            species: Plant::Vaulttree,
            wood
        }
    ));
    let host = LarvaHost::Stand(flora.view().stands[0].id);
    let mut config = FaunaConfig::default();
    config.colony.attack_m2_per_h = 0.0;
    config.colony.worker_death_per_s = 0.0;
    config.colony.sap_workers_per_m2 = 0.0;
    config.colony.swarm_per_h = 0.0;
    let scale = crate::COMMON_MASS_SCALE / config.founder(Founder::Loftstrider).mass_scale;
    config.founders[Founder::Loftstrider.index()].scale_mass(scale);
    let start = ColonyStart {
        workers: config.colony.world_found_workers,
        pool_workers: 0.0,
    };
    let mut fauna = Fauna::new(config);
    let id = fauna
        .introduce_colony(&world, &flora, host, start)
        .expect("colony on crowned tree");
    (world, flora, fauna, id)
}

#[test]
fn colony_config_refuses_host_slot_mismatch() {
    let mut config = FaunaConfig::default();
    let slots = Founder::Colony
        .manifest()
        .modules
        .iter()
        .filter(|m| m.name.starts_with("Host("))
        .count();
    config.founders[Founder::Colony.index()].intent.place_slots = slots as u32;
    assert!(config.validate().is_ok());
    for wrong in [0, slots as u32 + 1] {
        config.founders[Founder::Colony.index()].intent.place_slots = wrong;
        let why = config
            .validate()
            .expect_err("colony Host rows have a fixed observation layout");
        assert!(why.contains("place_slots"), "{why}");
    }
}

#[test]
fn colony_editor_refuses_move_and_lift_without_changing_anchor() {
    let (world, _flora, mut fauna, id) = fixture();
    let before = fauna.animals()[0];
    let spot = Spot::Face(Site {
        x: 10,
        ..before.site
    });
    assert!(fauna.move_body(&world, id, spot).is_err());
    assert!(fauna.lift_body(id).is_err());
    assert_eq!(fauna.animals()[0], before);
}

#[test]
fn colony_save_refuses_unfinished_tick_and_round_trips_finished_tick() {
    let (world, mut flora, mut fauna, id) = fixture();
    let anchor = fauna.animals()[0].anchor;
    let tick = fauna.begin_tick(&world, &mut flora);
    assert!(!fauna.anchored_aside.is_empty());
    let refusal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fauna.save()));
    assert!(
        refusal.is_err(),
        "saving must refuse colonies parked outside the serialized bodies"
    );
    let why = refusal.unwrap_err();
    let message = why
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| why.downcast_ref::<&str>().copied())
        .unwrap_or("");
    assert!(message.contains("unfinished tick"), "{message}");
    fauna.read_tick(&tick, &world, &flora, None, 1);
    fauna.finish_tick(tick, &world, &mut flora);
    let loaded = Fauna::load(&fauna.save()).expect("save between ticks");
    assert_eq!(
        loaded.animals().iter().find(|a| a.id == id).unwrap().anchor,
        anchor
    );
}

#[test]
fn colony_complete_deterrence_counts_and_costs_only_viable_bites() {
    let (world, mut flora, mut fauna, id) = fixture();
    fauna.config_mut().colony.deter = 1.0;
    fauna.config_mut().colony.defend_cost = 1.0;
    let mut a = fauna.body_mut(id);
    a.intent.held = crate::intent::menu_of(Founder::Colony)
        .index("defend")
        .unwrap() as _;
    a.colony.defend = 1.0;
    drop(a);
    assert!(fauna.apply(
        &world,
        crate::Command::IntroduceFounder {
            x: 16,
            z: 8,
            founder: Founder::Loftstrider,
            stores: StartingStores {
                body: 1.0,
                reserve: 0.0
            },
            heading_rad: std::f64::consts::FRAC_PI_2,
        }
    ));
    let manifest = fauna.config.manifest(Founder::Loftstrider);
    let phys = *fauna.config.founder(Founder::Loftstrider);
    // ECS-S8b: the colony stays aside from set to restore within one lane, as in a tick — an
    // edit ends at a sync point, where a body still set aside would lose its entity.
    let before = fauna.lane(|cx| {
        set_anchored_aside(cx);
        let i = 0;
        cx.animals[i].eating = true;
        let geometry = phys.body_at(cx.animals[i].body);
        let stock = flora.view().edible_foliage(&flora.view().stands[0]);
        // The same mouth actually eats without defence, proving the bite is viable.
        cx.anchored_aside[0].colony.defend = 0.0;
        assert!(founder_feed(
            cx,
            i,
            &world.view(),
            &mut flora,
            &manifest,
            &geometry,
            &phys,
            1.0
        ));
        assert!(flora.view().edible_foliage(&flora.view().stands[0]) < stock);
        cx.anchored_aside[0].colony.defend = 1.0;
        let before = cx.anchored_aside[0].body;
        let count = cx.ledger.colony.bites_deterred;
        let leaf = flora.view().edible_foliage(&flora.view().stands[0]);
        assert!(!founder_feed(
            cx,
            i,
            &world.view(),
            &mut flora,
            &manifest,
            &geometry,
            &phys,
            1.0
        ));
        assert_eq!(flora.view().edible_foliage(&flora.view().stands[0]), leaf);
        assert!(cx.ledger.colony.bites_deterred > count);
        cx.animals[i].eating = false;
        let count = cx.ledger.colony.bites_deterred;
        assert!(!founder_feed(
            cx,
            i,
            &world.view(),
            &mut flora,
            &manifest,
            &geometry,
            &phys,
            1.0
        ));
        assert_eq!(cx.ledger.colony.bites_deterred, count);
        restore_anchored(cx);
        before
    });
    fauna.tick = colony::stride_ticks(&fauna.config);
    fauna.lane(|cx| colony::step(cx, &world.view(), &mut flora, &mut Vec::new()));
    assert!(fauna.animals().iter().find(|a| a.id == id).unwrap().body < before);
    assert!(fauna.ledger.colony.defend_out.organic > 0.0);
}

#[test]
fn colony_census_keeps_stripped_unguarded_crowns_in_guarded_share() {
    let (world, mut flora, fauna, _id) = fixture();
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(
        &world,
        FloraCommand::Seed {
            x: 30,
            z: 8,
            species: Plant::Vaulttree,
            wood
        }
    ));
    let before = colony::census(&fauna, &flora.view());
    let stand = *flora.view().stands.iter().find(|s| s.site.x == 30).unwrap();
    let layers: Vec<i64> = flora
        .view()
        .layers(&stand)
        .filter(|l| l.foliage_index.is_some())
        .map(|l| l.cell)
        .collect();
    for cell in layers {
        flora.take_foliage_of(stand.site, FaceLayer::Plant, f64::MAX, &(cell..=cell));
    }
    let fv = flora.view();
    let stripped = fv.stands.iter().find(|s| s.id == stand.id).unwrap();
    assert!(stripped.profile_stage >= 1);
    assert_eq!(fv.edible_foliage(stripped), 0.0);
    let after = colony::census(&fauna, &fv);
    assert_eq!(after.crowned, before.crowned);
    assert_eq!(after.crowned_guarded, before.crowned_guarded);
    assert!(after.crowned_guarded < after.crowned);
}
