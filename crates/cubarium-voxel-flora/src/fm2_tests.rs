//! Independent M2 checks: replay the feed into a reader's copy, then compare every
//! record with a whole read. No expected records come from the implementation's tests.
use super::*;
use cubarium_voxel::{Command as WorldCommand, Config};

const A: Site = Site { x: 2, y: 2, z: 2 };
const B: Site = Site { x: 5, y: 2, z: 2 };
const C: Site = Site { x: 8, y: 2, z: 2 };

fn fixture() -> (World, Flora) {
    let mut world = World::empty(Config {
        width: 12,
        depth: 8,
        height: 16,
        voxel_m: 0.25,
        seed: 31,
        ..Config::default()
    });
    for site in [A, B, C] {
        world.apply(WorldCommand::SetMaterial {
            x: site.x as i64,
            y: site.y,
            z: site.z,
            material: Material::Soil,
        });
    }
    let mut flora = Flora::new(FloraConfig {
        voxel_m: 0.25,
        ..FloraConfig::default()
    });
    for (site, species) in [
        (A, Species::Bloomcrown),
        (B, Species::Glowcap),
        (C, Species::Lanternberry),
    ] {
        let mut s = study::start_stand(&flora.config, species, study::Start::Adult);
        s.site = site;
        s.id = site.x as u64;
        s.reserve = 2.0;
        s.parcel = 1.0;
        s.nectar = 0.2;
        s.fruit = 0.3;
        s.crop.phase = CropPhase::Flower;
        if species == Species::Glowcap {
            s.foliage = 0.0;
            s.layer_stock.fill(0.0);
        }
        flora.stands.push(s);
        let mut g = Ground::new(site, 1.0);
        g.dead_wood = 0.4;
        g.litter = 0.5;
        g.carrion = 0.6;
        g.film = 0.7;
        flora.ground.push(g);
    }
    flora.refresh_crowns(Some(&world));
    (world, flora)
}

#[derive(Debug, PartialEq)]
struct Read {
    stands: Vec<Stand>,
    ground: Vec<Ground>,
    faces: Vec<CoveredFace>,
}

impl Read {
    fn whole(f: &Flora) -> Self {
        let v = f.view();
        Self {
            stands: v.stands.to_vec(),
            ground: v.ground.to_vec(),
            faces: (0..v.cover.face_count())
                .map(|i| *v.cover.in_slot(i).unwrap())
                .collect(),
        }
    }

    fn replay(&mut self, f: &Flora, cursor: TouchCursor, label: &str) {
        let v = f.view();
        let delta = v
            .touched_since(cursor)
            .expect("a listed operation preserves the reader's cursor");
        for &i in delta.stands.iter() {
            self.stands[i as usize] = v.stands[i as usize];
        }
        for &site in delta.ground {
            let g = v.ground_at(site).expect("listed ground exists").clone();
            match self.ground.binary_search_by_key(&site, |g| g.site) {
                Ok(i) => self.ground[i] = g,
                Err(i) => self.ground.insert(i, g),
            }
        }
        for &i in delta.faces {
            self.faces[i as usize] = *v.cover.in_slot(i as usize).unwrap();
        }
        assert_eq!(
            *self,
            Self::whole(f),
            "feed replay differs from full read after {label}"
        );
    }
}

fn changed(f: &mut Flora, label: &str, op: impl FnOnce(&mut Flora)) {
    let mut read = Read::whole(f);
    let cursor = f.view().touch_cursor();
    op(f);
    assert_ne!(read, Read::whole(f), "fixture: {label} must move a record");
    read.replay(f, cursor, label);
}

#[test]
fn fm2_takes_deposits_and_visits_replay_as_a_whole_read() {
    let (_, mut f) = fixture();
    changed(&mut f, "foliage", |f| {
        assert!(f.take_foliage(A, 0.001).is_some());
    });
    changed(&mut f, "insect foliage", |f| {
        assert!(f.take_foliage_by_insects(A, 0.001).is_some());
    });
    changed(&mut f, "sap", |f| {
        assert!(f.take_sap(A, 0.001).is_some());
    });
    changed(&mut f, "mycelium", |f| {
        assert!(f.take_mycelium(B, 0.001).is_some());
    });
    changed(&mut f, "fruit", |f| {
        assert!(f.take_stand_fruit(C, 0.01).is_some());
    });
    changed(&mut f, "visit", |f| {
        assert!(f.visit_stand(A));
    });
    changed(&mut f, "sip within one crown generation", |f| {
        assert!(f.take_stand_nectar(A, 0.01).is_some());
    });
    changed(&mut f, "dead wood", |f| {
        assert!(f.take_dead_wood(A, 0.01).is_some());
    });
    changed(&mut f, "litter", |f| {
        assert!(f.take_litter(A, 0.01).is_some());
    });
    changed(&mut f, "carrion", |f| {
        assert!(f.take_carrion(A, 0.01).is_some());
    });
    changed(&mut f, "film", |f| {
        assert!(f.take_film(A, 0.01).is_some());
    });
    for kind in [
        DepositKind::Litter,
        DepositKind::DeadWood,
        DepositKind::Carrion,
    ] {
        changed(&mut f, "deposit", |f| {
            assert!(f.deposit(
                B,
                Deposit {
                    kind,
                    organic: 0.01,
                    mineral: 0.001,
                    energy: 0.01
                }
            ));
        });
    }
    changed(&mut f, "stand seed deposit", |f| {
        assert!(f.deposit_seeds(B, Species::Lanternberry, 0.01, 0.001, 0.01));
    });
    changed(&mut f, "vine seed deposit", |f| {
        assert!(f.deposit_vine_seeds(B, 0.01, 0.001, 0.01));
    });
}

#[test]
fn fm2_carcass_move_exposure_and_seed_only_colony_return_replay() {
    let (_, mut f) = fixture();
    changed(&mut f, "carcass lay", |f| {
        assert!(f.lay_carcass(
            A,
            Carcass {
                lineage: 1,
                heading_rad: 0.3,
                organic: 0.6
            }
        ));
    });
    // A destination with no corpse or carrion: both ends of the move matter.
    f.ground[1].carrion = 0.0;
    changed(&mut f, "carcass move", |f| {
        assert!(f.move_carcass(A, B));
    });
    let exposed = Site { x: 1, ..A }; // insertion before every existing ground slot
    changed(&mut f, "expose", |f| f.expose(&[exposed]));
    f.config.spoil_seeds = SpoilSeeds::Ride;
    // No ordinary pools: a nested deposit must not accidentally cover a missing
    // return_from_colony listing site.
    changed(&mut f, "seed-only colony return", |f| {
        assert!(
            f.return_from_colony(
                exposed,
                DugParcel {
                    seeds: vec![SeedCohort {
                        species: Species::Lanternberry,
                        organic: 0.02,
                        mineral: 0.001,
                        bin_start_tick: 0
                    }],
                    ..DugParcel::default()
                }
            )
            .is_ok()
        );
    });
}

#[test]
fn fm2_burr_pickup_walk_drop_and_carrier_death_replay() {
    let (w, mut f) = fixture();
    f.config.bloomcrown.burr_pickup = 1.0;
    f.config.bloomcrown.burr_retention_mean_m = 0.01;
    let carrier = |site: Site| Carrier {
        id: 17,
        site,
        x_m: (site.x as f64 + 0.5) * 0.25,
        z_m: (site.z as f64 + 0.5) * 0.25,
        grounded: true,
        coat: 1.0,
    };
    f.carry_burrs(&w, &[carrier(B)]);
    changed(&mut f, "burr pickup", |f| f.carry_burrs(&w, &[carrier(A)]));
    assert_eq!(f.burrs.len(), 1, "fixture: guaranteed pickup");
    f.burrs[0].hold_m = 0.01; // deterministic retention, independent of the draw
    changed(&mut f, "walking burr drop", |f| {
        f.carry_burrs(&w, &[carrier(C)])
    });
    assert!(f.burrs.is_empty());
    changed(&mut f, "second pickup", |f| {
        f.carry_burrs(&w, &[carrier(A)])
    });
    changed(&mut f, "burr dropped at carrier death", |f| {
        f.carry_burrs(&w, &[])
    });
    assert!(f.burrs.is_empty());
}

#[test]
fn fm2_vine_crop_sip_fruit_and_visit_replay() {
    let (mut w, mut f) = fixture();
    let face = Face::new(A.x + 1, A.y + 1, A.z, FaceDir::NegX);
    w.apply(WorldCommand::SetMaterial {
        x: face.x as i64,
        y: face.y,
        z: face.z,
        material: Material::Rock,
    });
    assert!(
        f.seed_vine(
            &w,
            VineSeed {
                root: A,
                first: face,
                reserve: 1.0,
                lineage: None
            }
        )
        .is_some()
    );
    assert!(f.set_spur(face, SpurPhase::Flower, 0.1));
    f.refresh_crowns(Some(&w));
    changed(&mut f, "vine visit", |f| {
        assert!(f.visit_face(face));
    });
    changed(&mut f, "vine sip", |f| {
        assert!(f.take_nectar(face, 0.01).is_some());
    });
    changed(&mut f, "vine crop", |f| {
        assert!(f.crop(face, 0.001).is_some());
    });
    assert!(f.set_spur(face, SpurPhase::Fruit, 0.1));
    changed(&mut f, "vine fruit", |f| {
        assert!(f.take_fruit(face, 0.01).is_some());
    });
}

#[test]
fn fm2_cursors_survive_two_readers_but_expire_at_step_and_refresh() {
    let (w, mut f) = fixture();
    // The whole step's contract (PLANT-SPREAD F: a spread step's slices never begin the list
    // afresh, they close epochs; `plant_spread` covers those).
    let mut config = f.config().clone();
    config.plant_slices = 1;
    f.replace_config(config).expect("config");
    let mut slow = Read::whole(&f);
    let mut fast = Read::whole(&f);
    let slow_cursor = f.view().touch_cursor();
    assert!(f.take_stand_nectar(A, 0.01).is_some());
    fast.replay(&f, slow_cursor, "first read");
    let fast_cursor = f.view().touch_cursor();
    assert!(f.take_litter(B, 0.01).is_some());
    fast.replay(&f, fast_cursor, "take between reads");
    slow.replay(&f, slow_cursor, "independent reader catches up");

    let stale = f.view().touch_cursor();
    let plan = f
        .begin_planned_clocked(&w, 1)
        .expect("world tick zero is a plant step");
    assert!(
        f.view().touched_since(stale).is_none(),
        "step must invalidate before its crown refresh"
    );
    let mut plan = plan;
    f.read_planned(&mut plan, &w, 1);
    f.plan_drink(&mut plan, &w, 1);
    f.finish_planned(plan, &w, 1);
    f.refresh_crowns(Some(&w));
    let stale = f.view().touch_cursor();
    f.refresh_crowns(Some(&w));
    assert!(
        f.view().touched_since(stale).is_none(),
        "refresh expires even an empty cursor"
    );
    changed(&mut f, "first entry after refresh", |f| {
        assert!(f.take_litter(B, 0.01).is_some());
    });
}
