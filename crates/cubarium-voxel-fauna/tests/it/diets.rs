//! **The diets decisions §3 chose** (`design/handoffs/voxel-diets-2026-09-22.md`,
//! deliverable 1). Written before the rule.
//!
//! Today the browser bites glowcap caps as if they were leaves, the shredder eats
//! litter only, and carrion decomposes with no consumer (audit §2). The decision:
//!
//! - the browser eats **every vascular species'** foliage in its band and nothing
//!   fungal — a glowcap cap is not browser food;
//! - the shredder is a detritivore with **three** foods — litter at the standing face,
//!   glowcap cap tissue taken as a foliage bite from a stand whose layer intersects its
//!   band, and carrion at the standing face;
//! - the yield per food class is an authored placeholder on the shredder's physiology
//!   and the assimilation rule is unchanged.
//!
//! The claims here are the feeding edges and their conservation. The detritus **cue**
//! is a field property and is tested where the field lives
//! (`crates/cubarium-voxel-fauna/src/senses.rs`, `mod tests`), because `sample_cue` is
//! crate-private. Every test is at most a handful of ticks.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species as Plant,
    Trophic,
};

use cubarium_voxel_fauna::{
    Actions, Command as FaunaCommand, Diet, Fauna, FaunaConfig, Food, Founder, Manifest, Scripted,
    StartingStores, browser_mouth_foliage,
};

/// A flat world: 8 × 6 × 8 voxels at 0.25 m, soil 1..=2, ground support face at y = 2.
/// The same fixture `plant_layers.rs` and `mouth_reach.rs` use.
fn flat_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 8,
        height: 8,
        depth: 6,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock {
            mode: cubarium_voxel::weather::DayMode::Off,
            ..Default::default()
        },
        ..VoxelConfig::default()
    });
    for z in 0..6 {
        for x in 0..8 {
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
    world
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn seed(flora: &mut Flora, world: &World, x: i64, z: u32, species: Plant, wood: f64) -> Site {
    assert!(flora.apply(
        world,
        FloraCommand::Seed {
            x,
            z,
            species,
            wood,
        },
    ));
    let s = site(x as u32, z);
    assert!(
        flora.view().stands_on(s).first().expect("the seeded stand").foliage > 0.0,
        "the fixture needs a stand with foliage on it"
    );
    s
}

/// A founder at one column, facing `+z`, holding a full feed action for every tick.
fn feeding(fauna: &mut Fauna, world: &World, founder: Founder, x: i64, z: u32) -> u64 {
    assert!(fauna.apply(
        world,
        FaunaCommand::IntroduceFounder {
            x,
            z,
            founder,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0,
            },
            heading_rad: 0.0,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 0.0,
            turn: 0.0,
            feed: 1.0,
        }])),
    ));
    id
}

fn pool(flora: &Flora, s: Site, kind: DepositKind) -> (f64, f64, f64) {
    let fv = flora.view();
    let g = fv.ground_at(s).expect("a provisioned ground entry");
    match kind {
        DepositKind::Carrion => (g.carrion, g.carrion_mineral, g.carrion_energy),
        DepositKind::Litter => (g.litter, g.litter_mineral, g.litter_energy),
        DepositKind::DeadWood => (g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy),
    }
}

/// Both layers' books close on themselves, and what one lost is what the other gained.
fn ledgers_close(fauna: &Fauna, flora: &Flora, flora_organic_before: f64) {
    let av = fauna.view();
    let fv = flora.view();
    for (name, got, want) in [
        ("fauna organic", av.organic(), av.ledger.expected_organic()),
        ("fauna mineral", av.mineral(), av.ledger.expected_mineral()),
        ("fauna energy", av.energy(), av.ledger.expected_energy()),
        ("flora organic", fv.organic(), fv.ledger.expected_organic()),
        ("flora mineral", fv.mineral(), fv.ledger.expected_mineral()),
        ("flora energy", fv.energy(), fv.ledger.expected_energy()),
    ] {
        assert!(
            (got - want).abs() <= 1e-9 * got.abs().max(1.0),
            "the {name} ledger must close: {got} against {want}"
        );
    }
    // The plant layer lost exactly what the animal booked eating, minus what the
    // animal put back as dung.
    let lost = flora_organic_before - fv.organic();
    let net = av.ledger.eaten_organic_in - av.ledger.deposited_organic_out;
    assert!(
        (lost - net).abs() <= 1e-12 * lost.abs().max(1.0),
        "the plant layer lost {lost} and the animal booked {net}"
    );
}

// ------------------------------------------------------------------ the claims

/// (R0) **The diet is a list, and a mouth takes nothing off it.** The shredder's own
/// fixture — one glowcap whose cap sits in its band — with `CapTissue` struck from its
/// diet: it never bites the cap. With litter at its face too, it takes the litter, so the
/// list (not the lineage) is what decides.
#[test]
fn a_founder_whose_diet_lacks_cap_tissue_never_takes_the_cap_in_its_band() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let wood_max = flora.config().species(Plant::Glowcap).wood_max;
    let s = seed(&mut flora, &world, 2, 2, Plant::Glowcap, wood_max);
    let foliage_before = flora.view().stands_on(s).first().expect("the stand").foliage;

    let mut config = FaunaConfig::default();
    config.founders[Founder::Blind.index()].diet =
        cubarium_voxel_fauna::Diet::of(&[Food::Litter, Food::Carrion]);
    let mut fauna = Fauna::new(config);
    let _ = feeding(&mut fauna, &world, Founder::Blind, 2, 2);
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }
    let l = &fauna.view().ledger;
    assert_eq!(l.bites, 0, "nothing on its list is at the mouth: {:?}", l.bites_by_food);
    assert_eq!(
        flora.view().stands_on(s).first().expect("the stand").foliage,
        foliage_before,
        "the cap is untouched"
    );

    // Litter at the face: the same mouth takes it, and still not the cap.
    assert!(flora.deposit(
        s,
        Deposit {
            kind: DepositKind::Litter,
            organic: 1e-4,
            mineral: 2e-6,
            energy: 2e-4,
        },
    ));
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }
    let l = &fauna.view().ledger;
    assert!(l.bites_by_food[Food::Litter.index()] >= 1, "it eats the litter: {:?}", l.bites_by_food);
    assert_eq!(l.bites_by_food[Food::CapTissue.index()], 0, "and never the cap");
    assert_eq!(
        flora.view().stands_on(s).first().expect("the stand").foliage,
        foliage_before,
        "the cap is still untouched"
    );
}

/// (1) **A blind mouth whose diet holds cap tissue eats a glowcap cap.** No litter and
/// no carrion anywhere, one glowcap whose cap sits in the band: the bite comes out of the
/// cap's foliage as a foliage withdrawal, is booked under the cap-tissue food class, and
/// both ledgers close. Since roster R1 the shipped shredder eats no caps (the capgnawer
/// does), so the fixture gives this shredder the pre-R1 diet `[litter, cap_tissue,
/// carrion]`: the mouth rule is what is under test.
#[test]
fn a_blind_mouth_whose_diet_holds_caps_eats_the_glowcap_cap_in_its_band() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    assert_eq!(
        flora.config().species(Plant::Glowcap).trophic,
        Trophic::Saprotroph,
        "the fixture's fungal species"
    );
    let wood_max = flora.config().species(Plant::Glowcap).wood_max;
    let s = seed(&mut flora, &world, 2, 2, Plant::Glowcap, wood_max);
    let foliage_before = flora.view().stands_on(s).first().expect("the stand").foliage;
    let organic_before = flora.view().organic();
    assert_eq!(
        flora.view().ground_at(s).map_or(0.0, |g| g.litter),
        0.0,
        "there must be no litter for this to be the cap's bite"
    );

    let mut config = FaunaConfig::default();
    config.founders[Founder::Blind.index()].diet =
        Diet::of(&[Food::Litter, Food::CapTissue, Food::Carrion]);
    let mut fauna = Fauna::new(config);
    let _ = feeding(&mut fauna, &world, Founder::Blind, 2, 2);
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }

    let l = &fauna.view().ledger;
    assert_eq!(l.bites, 1, "one attempt, one bite");
    assert_eq!(
        l.bites_by_food[Food::CapTissue.index()],
        1,
        "the bite is cap tissue, not litter or carrion: {:?}",
        l.bites_by_food
    );
    assert_eq!(l.bites_by_food[Food::Litter.index()], 0);
    assert_eq!(l.bites_by_food[Food::Carrion.index()], 0);
    assert_eq!(
        l.bites_by_plant[Plant::Glowcap.index()],
        1,
        "and it came off the glowcap"
    );
    let foliage_after = flora.view().stands_on(s).first().expect("the stand").foliage;
    assert!(
        foliage_after < foliage_before,
        "the cap lost tissue: {foliage_before} -> {foliage_after}"
    );
    assert!(
        (l.eaten_by_food[Food::CapTissue.index()] - (foliage_before - foliage_after)).abs()
            <= 1e-12,
        "what the food class booked is what the cap lost"
    );
    ledgers_close(&fauna, &flora, organic_before);
}

/// (2) **A shredder eats carrion.** A corpse on the face it stands on, nothing else:
/// the withdrawal takes the pool's organic, mineral and energy at the pool's own
/// density, and both ledgers close.
#[test]
fn a_shredder_standing_on_carrion_eats_it_and_the_pool_conserves() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let s = site(2, 2);
    assert!(flora.deposit(
        s,
        Deposit {
            kind: DepositKind::Carrion,
            organic: 0.01,
            mineral: 0.01 * 0.05,
            energy: 0.01 * 2.0,
        },
    ));
    let (organic_before, mineral_before, energy_before) = pool(&flora, s, DepositKind::Carrion);
    let flora_organic_before = flora.view().organic();

    let mut fauna = Fauna::new(FaunaConfig::default());
    let _ = feeding(&mut fauna, &world, Founder::Blind, 2, 2);
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }

    let l = &fauna.view().ledger;
    assert_eq!(
        l.bites_by_food[Food::Carrion.index()],
        1,
        "the bite is carrion: {:?}",
        l.bites_by_food
    );
    let (organic_after, mineral_after, energy_after) = pool(&flora, s, DepositKind::Carrion);
    let took = organic_before - organic_after;
    assert!(took > 0.0, "the corpse lost organic matter");
    assert!(
        (l.eaten_by_food[Food::Carrion.index()] - took).abs() <= 1e-12,
        "the food class booked {} and the pool lost {took}",
        l.eaten_by_food[Food::Carrion.index()]
    );
    // Pro rata at the pool's own density: the fractions left are the fractions it had.
    let share = took / organic_before;
    assert!(
        (mineral_before - mineral_after - share * mineral_before).abs() <= 1e-15,
        "the mineral left pro rata: {mineral_before} -> {mineral_after}"
    );
    assert!(
        (energy_before - energy_after - share * energy_before).abs() <= 1e-15,
        "the energy left pro rata: {energy_before} -> {energy_after}"
    );
    ledgers_close(&fauna, &flora, flora_organic_before);
}

/// The same hungry, stationary colonist and carcass, with only the ground-food switch
/// changed. There is no colony manager or store in this fauna-only fixture.
fn colonist_at_carrion(scavenge: bool) -> (Fauna, Flora, f64) {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let s = site(2, 2);
    assert!(flora.deposit(s, Deposit {
        kind: DepositKind::Carrion,
        organic: 1.0,
        mineral: 0.05,
        energy: 2.0,
    }));
    let mut config = FaunaConfig::default();
    let phys = &mut config.founders[Founder::Colonist.index()];
    phys.diet = Diet::of(&[Food::Fruit, Food::Carrion]);
    phys.hunter = None;
    phys.opportunist = false;
    phys.gut = cubarium_voxel_fauna::Gut::of(1.0, 10.0);
    phys.core.bite_half_stock = 0.001;
    phys.scavenge_carrion = scavenge;
    let mut fauna = Fauna::new(config);
    let id = feeding(&mut fauna, &world, Founder::Colonist, 2, 2);
    fauna.body_mut(id).eating = true;
    let before = pool(&flora, s, DepositKind::Carrion).0;
    for _ in 0..40 {
        fauna.step(&world, &mut flora);
    }
    assert!(fauna.view().animal(id).is_some(), "fixture: the hungry colonist survives");
    let taken = before - pool(&flora, s, DepositKind::Carrion).0;
    (fauna, flora, taken)
}

#[test]
fn a_hungry_colonist_with_ground_carrion_off_takes_no_carcass_bite() {
    let (control, _, control_taken) = colonist_at_carrion(true);
    assert!(control_taken > 0.0 && control.view().ledger.bites_by_food[Food::Carrion.index()] > 0,
        "fixture: enabling ground carrion produces a bite in the same forty ticks");
    let (fauna, _, taken) = colonist_at_carrion(false);
    assert_eq!(fauna.view().ledger.bites_by_food[Food::Carrion.index()], 0,
        "a hungry colonist with the switch off never bites ground carrion");
    assert_eq!(taken, 0.0, "the carcass pool is untouched");
}

#[test]
fn enabling_ground_carrion_keeps_the_colonists_old_bite() {
    let (fauna, _, taken) = colonist_at_carrion(true);
    assert!(taken > 0.0, "the enabled mouth takes carrion off the ground");
    assert!((fauna.view().ledger.eaten_by_food[Food::Carrion.index()] - taken).abs() < 1e-12,
        "the bite is booked as carrion");
}

#[test]
fn ground_carrion_switch_reads_old_configs_and_preserves_the_guts_meat_diet() {
    let mut phys = cubarium_voxel_fauna::FounderPhysiology::placeholder(Founder::Colonist);
    phys.diet = Diet::of(&[Food::Fruit, Food::Carrion]);
    phys.opportunist = false;
    phys.scavenge_carrion = false;
    let mut doc = serde_json::to_value(phys).expect("physiology serializes");
    let off: cubarium_voxel_fauna::FounderPhysiology = serde_json::from_value(doc.clone()).expect("explicit switch reads");
    assert!(!off.scavenge_carrion);
    assert!(off.diet.eats(Food::Carrion), "stored meat remains a gut food");
    assert!(!off.eating_diet().eats(Food::Carrion), "the ground mouth excludes it");
    assert!(off.eating_diet().eats(Food::Fruit), "the other food remains available");
    doc.as_object_mut().unwrap().remove("scavenge_carrion");
    let old: cubarium_voxel_fauna::FounderPhysiology = serde_json::from_value(doc).expect("pre-switch config reads");
    assert!(old.scavenge_carrion, "a missing switch preserves earlier config behaviour");
    assert!(old.eating_diet().eats(Food::Carrion));
}

/// (3) **A browser does not bite a glowcap, and does bite a bloomcrown rosette.** The
/// same mouth, the same band, the same face: the only difference is whose tissue it is.
#[test]
fn a_browser_refuses_the_glowcap_and_takes_the_rosette() {
    let world = flat_world();
    let mut fungal = Flora::new(FloraConfig::default());
    let cap_wood_max = fungal.config().species(Plant::Glowcap).wood_max;
    let g = seed(&mut fungal, &world, 2, 2, Plant::Glowcap, cap_wood_max);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let id = feeding(&mut fauna, &world, Founder::Browser, 2, 2);
    assert_eq!(
        browser_mouth_foliage(
            &world.view(),
            &fungal.view(),
            fauna.view().config,
            fauna.view().animal(id).expect("the browser"),
        ),
        None,
        "fungal tissue is not in a browser's mouth"
    );
    let foliage_before = fungal.view().stands_on(g).first().expect("the stand").foliage;
    for _ in 0..5 {
        fauna.step(&world, &mut fungal);
    }
    assert_eq!(
        fauna.view().ledger.bites_by_plant[Plant::Glowcap.index()],
        0,
        "a browser never bites a glowcap"
    );
    assert_eq!(
        fungal.view().stands_on(g).first().expect("the stand").foliage,
        foliage_before,
        "and the cap is untouched"
    );

    // The same browser on a vascular stand of the same shape eats it.
    let mut vascular = Flora::new(FloraConfig::default());
    let crown_wood_max = vascular.config().species(Plant::Bloomcrown).wood_max;
    let b = seed(
        &mut vascular,
        &world,
        2,
        2,
        Plant::Bloomcrown,
        crown_wood_max,
    );
    let mut fauna = Fauna::new(FaunaConfig::default());
    let _ = feeding(&mut fauna, &world, Founder::Browser, 2, 2);
    let rosette_before = vascular
        .view()
        .layers_at(b)
        .next()
        .expect("a rosette")
        .stock;
    for _ in 0..5 {
        fauna.step(&world, &mut vascular);
    }
    assert_eq!(
        fauna.view().ledger.bites_by_plant[Plant::Bloomcrown.index()],
        1,
        "the rosette is food"
    );
    assert_eq!(
        fauna.view().ledger.bites_by_food[Food::Foliage.index()],
        1,
        "and it is booked as foliage: {:?}",
        fauna.view().ledger.bites_by_food
    );
    assert!(
        vascular
            .view()
            .layers_at(b)
            .next()
            .expect("a rosette")
            .stock
            < rosette_before,
        "the rosette was cropped"
    );
}

/// (4) **The cue channel kept its slot.** The diets did not touch a module slot, a
/// width or a taste mapping; contract v2 (P5-A) later renamed the cue to what it carries,
/// `Chem(detritus)`, in the same place.
#[test]
fn the_shredder_cue_keeps_its_slot() {
    let blind = Manifest::blind();
    let chem = blind
        .modules
        .iter()
        .find(|m| m.name == "Chem(detritus)")
        .expect("the shredder's one cue channel");
    assert_eq!((chem.offset, chem.width), (18, 3));
}
