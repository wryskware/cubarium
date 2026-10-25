//! **BLOOMCROWN-FRUIT-TESTS: who eats the bloomcrown's fruit.** The plan's reading: only
//! seedporters and colonists eat it; the bellwings keep to nectar, which a trickle between
//! flowerings (`nectar_between_share`) offers them without making their sips pollinator
//! visits (only open flowers count visits).
//!
//! A hungry bellwing is put at the crown top of a bloomcrown that hangs a ripe fruit and, its
//! flowers long closed, holds only the trickle's nectar; it is held feeding. It drinks there
//! (the fixture's positive control: it is in reach and eating), takes none of the fruit, and
//! its sips book no visit to the crop. Explicit crop numbers, never the shipped ones.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Actions, Command, Fauna, FaunaConfig, Food, Founder, Pose, Scripted, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, CropPhase, CropStage, Flora, FloraConfig, Site, Species};

const V: f64 = 0.25;
const CAP: f64 = 2e-3;
const NECTAR_CAP: f64 = 0.01;
const BETWEEN: f64 = 0.5;

/// A 16 × 8 soil plain at 0.25 m, the clock at noon (the flora makes fruit and nectar).
fn noon_plain() -> World {
    let (width, depth) = (16u32, 8u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 12,
        depth,
        voxel_m: V,
        seed: 59,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// A bloomcrown that flowers 1 s, sets in full unvisited, swells fast, never drops, and
/// trickles nectar at half the cap between flowerings.
fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    let b = &mut c.bloomcrown;
    b.transpiration_m3_per_s = 0.0;
    b.propagule_rate = 0.0;
    b.fruit_per_s = 1e-2;
    b.fruit_cap = CAP;
    b.fruit_drop_s = 1e9;
    b.fruit_rest_s = 0.0;
    b.flower_s = 1.0;
    b.pollination_floor = 1.0;
    b.pollination_visits = 3.0;
    b.fruit_cost = 1.0;
    b.nectar_per_s = 1e-3;
    b.nectar_cap = NECTAR_CAP;
    b.nectar_between_share = BETWEEN;
    c
}

#[test]
fn a_bellwing_at_a_fruiting_crown_drinks_the_trickle_but_never_takes_the_fruit_or_pollinates() {
    let mut world = noon_plain();
    let mut flora = Flora::new(flora_config());
    let (x, z) = (6i64, 4u32);
    let wood = flora.config().bloomcrown.wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood }));
    let site = Site { x: x as u32, y: 2, z };
    // Ripe, and the trickle filled: well past the 1 s flowering and the 0.2 s swell.
    for _ in 0..200 {
        flora.step(&mut world);
    }
    let st = flora.view().stand_at(site).expect("the bloomcrown").clone();
    let look = st.crop_look(&flora.config().bloomcrown);
    assert_eq!(st.crop.phase, CropPhase::Fruit, "fixture: the crop has set");
    assert_eq!(look.stage, CropStage::Ripe, "fixture: the fruit is ripe: {look:?}");
    assert!((st.fruit - CAP).abs() <= 1e-12, "fixture: the whole fruit hangs: {}", st.fruit);
    assert!(st.nectar > 0.0 && st.nectar <= BETWEEN * NECTAR_CAP + 1e-15, "fixture: only the trickle's nectar: {}", st.nectar);
    let visits_before = flora.view().ledger.flower_visits[0];
    let top = flora
        .view()
        .layers_at(site)
        .filter(|l| l.foliage_index.is_some())
        .map(|l| l.cell)
        .max()
        .expect("a crown");
    let y_m = (top + 1) as f64 * V;

    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    let pose = Pose { x: (x as f64 + 0.5) * V, z: (f64::from(z) + 0.5) * V, heading_rad: 0.0, y_m };
    let hungry = StartingStores { body: 1.0, reserve: 0.3 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: Founder::Bellwing, stores: hungry }), "fixture: a bellwing at the crown");
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
    for _ in 0..60 {
        fauna.step(&world, &mut flora);
    }
    let l = &fauna.view().ledger;
    let bw = Founder::Bellwing.index();
    assert!(l.bites_by_founder_food[bw][Food::Nectar.index()] > 0, "fixture: the bellwing drank at the crown");
    assert_eq!(l.bites_by_founder_food[bw][Food::Fruit.index()], 0, "a bellwing takes no fruit");
    assert_eq!(l.fruit_eaten_by_plant[Species::Bloomcrown.index()], 0.0, "no bloomcrown fruit eaten");
    let st = flora.view().stand_at(site).expect("the bloomcrown").clone();
    assert!((st.fruit - CAP).abs() <= 1e-12, "the fruit still hangs whole: {}", st.fruit);
    assert_eq!(st.crop.visits, 0, "a sip at the trickle is no pollinator visit");
    assert_eq!(flora.view().ledger.flower_visits[0], visits_before, "no visit booked");
}
