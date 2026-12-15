//! FELLABLE-FLAG: public session regression tests for the HUD owner's interim role call.
use std::time::Duration;

use colony::query::{ColonyReply, EditReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::{
    colony,
    params::{Layers, Params},
};
use serde_json::{Value, json};

const MIXED: [(Species, u32); 5] = [
    (Species::Glowcap, 4),
    (Species::Siphonreed, 8),
    (Species::Springturf, 12),
    (Species::Vaulttree, 16),
    (Species::Lanternberry, 20),
];

fn session(mut cfg: FloraConfig, stands: &[(Species, u32)], wood: bool) -> Session {
    let mut config = Config {
        width: 32,
        height: 16,
        depth: 12,
        voxel_m: 0.25,
        ..Default::default()
    };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..12 {
        for x in 0..32 {
            world.apply(cubarium_voxel::Command::SetMaterial {
                x,
                y: 1,
                z,
                material: Material::Soil,
            });
        }
    }
    // Isolate the role check from the reed's standing-water habitat gate.
    cfg.siphonreed.water_depth_min_m = 0.0;
    let mut flora = Flora::new(cfg);
    for &(species, x) in stands {
        let site = Site { x, y: 1, z: 4 };
        if species == Species::Glowcap {
            assert!(flora.deposit_recycled(
                site,
                Deposit {
                    kind: DepositKind::Litter,
                    organic: 10.0,
                    mineral: 0.1,
                    energy: 10.0,
                }
            ));
        }
        if species == Species::Glowcap {
            // MYC-CLEAN-2: the player's planting refuses a glowcap (it grows as a mycelium
            // network); the fixture seeds the fungus-layer stand at a mature founder's wood.
            let c = flora.config();
            let wood = c.founder_wood_fractions.iter().copied().fold(0.0, f64::max) * c.species(species).wood_max;
            assert!(flora.apply(&world, cubarium_voxel_flora::Command::SeedOnFace { site, species, wood }));
        } else {
            flora
                .place_plant(&mut world, species, site, PlantStage::Mature)
                .unwrap();
        }
        assert_eq!(
            flora
                .view()
                .stands_on(site)
                .iter()
                .find(|s| s.species == species)
                .unwrap()
                .species,
            species
        );
        if wood {
            assert!(flora.deposit_recycled(
                site,
                Deposit {
                    kind: DepositKind::DeadWood,
                    organic: 1.0,
                    mineral: 0.01,
                    energy: 1.0
                }
            ));
        }
    }
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna
        .ecs_mut()
        .insert_resource(colony::Geometry::new(world.config()));
    let exec = SimParams {
        threads: 1,
        ..Default::default()
    };
    let s = Session::new(SessionOptions {
        feed: false,
        exec: exec.clone(),
        ..Default::default()
    });
    s.install(Prepared {
        world,
        flora,
        fauna,
        label: "fellable".into(),
        exec,
    });
    s.command(Command::Pause);
    s.query("colony", &Value::Null).unwrap();
    s
}

fn edit(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(
        s.edit(&json!({"colony":op}), Duration::from_secs(5))
            .unwrap(),
    )
    .unwrap()
}

fn jobs(s: &Session, x: u32) -> Value {
    s.query("jobs_at", &json!({"cell":[x,1,4],"animal":-1}))
        .unwrap()["jobs"]
        .clone()
}

fn fell_columns(s: &Session) -> Vec<u32> {
    let c: ColonyReply = serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap();
    let mut columns: Vec<_> = c
        .designations
        .iter()
        .map(|d| {
            assert_eq!(d.kind, "fell");
            (d.at.unwrap()[0] / 0.25).floor() as u32
        })
        .collect();
    columns.sort_unstable();
    columns
}

#[test]
fn mixed_stroke_orders_only_fellable_trees() {
    let s = session(FloraConfig::default(), &MIXED, false);
    let at: Vec<_> = MIXED.iter().map(|&(_, x)| [x, 1, 4]).collect();
    let reply = edit(
        &s,
        json!({"op":"paint","kind":"fell","at":at,"radius":0.0,"animals":[],"instant":true}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 2);
    assert_eq!(fell_columns(&s), [16, 20]);
    s.close();
}

#[test]
fn mixed_box_orders_only_fellable_trees() {
    let s = session(FloraConfig::default(), &MIXED, false);
    let reply = edit(
        &s,
        json!({"op":"designate","kind":"fell","box":{"x":[4,20],"y":[1,1],"z":[4,1]},"layer":"top","face":[0,1,0],"instant":true}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 2);
    assert_eq!(fell_columns(&s), [16, 20]);
    s.close();
}

#[test]
fn fell_follows_flag_over_species_name() {
    let mut cfg = FloraConfig::default();
    // MYC-CLEAN-2: the reed stands in for the glowcap stand (gone with the stand code) as the
    // species that is not a tree by name.
    cfg.siphonreed.fellable = true;
    cfg.vaulttree.fellable = false;
    let s = session(
        cfg,
        &[(Species::Siphonreed, 4), (Species::Vaulttree, 16)],
        false,
    );
    assert_eq!(jobs(&s, 4), json!(["fell"]));
    assert_eq!(jobs(&s, 16), json!([]));
    let reply = edit(
        &s,
        json!({"op":"paint","kind":"fell","at":[[4,1,4],[16,1,4]],"radius":0.0,"animals":[],"instant":true}),
    );
    assert!(reply.ok && reply.count == 1, "{reply:?}");
    assert_eq!(fell_columns(&s), [4]);
    s.close();
}

#[test]
fn config_omission_preserves_species_constructor_roles() {
    // Exercise the config-file overlay, including existing species tables lacking the new key.
    let file = Species::ALL
        .iter()
        .map(|s| format!("[flora.{}]\nwood_rate = 0.0\n", s.name()))
        .collect::<String>();
    let p = Params::resolve(&Layers {
        file: Some(toml::from_str(&file).unwrap()),
        ..Default::default()
    })
    .unwrap();
    let defaults = FloraConfig::default();
    for species in Species::ALL {
        assert_eq!(
            p.flora.species(species).fellable,
            defaults.species(species).fellable,
            "{species:?}"
        );
    }
    let file =
        toml::from_str("[flora.glowcap]\nfellable = true\n[flora.vaulttree]\nfellable = false\n")
            .unwrap();
    let p = Params::resolve(&Layers {
        file: Some(file),
        ..Default::default()
    })
    .unwrap();
    assert!(p.flora.glowcap.fellable);
    assert!(!p.flora.vaulttree.fellable);
}
