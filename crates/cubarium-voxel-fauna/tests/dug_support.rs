//! **J-DIG-BUILD-TESTS** (independent pass): the animal layer's new support rule
//! (`step/begin.rs` `terrain()`, colony P1 J-DIG-BUILD): a body whose support face is dug away
//! lands on the highest support face below it in its column. A walker takes DROP's landing
//! wound — the drop beyond its step down, counted to the water's surface when the water there
//! is deeper than it wades — and a wound of 1 is a `Fell` death; a perched flyer starts to
//! fall; only a covered face (or nothing below) still unlists a body (`Removed`).
//!
//! Expectations are hand-worked from each fixture's geometry (cells × the voxel edge) and the
//! rule's own terms read off the config the test builds (`step_down_m`, `wound_per_m`); no
//! shipped number is pinned. Bodies come back without controllers (a serde round trip of the
//! layer), so nothing but the rule under test moves them in the one tick each case steps.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{
    surface_m, Actions, Command, Departure, Fauna, FaunaConfig, Founder, MobilityMode, Pose, Scripted, StartingStores,
};
use cubarium_voxel_flora::{Flora, FloraConfig};

const V: f64 = 0.125;
const W: u32 = 48;
const D: u32 = 48;
const H: u32 = 40;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 9;

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=FLOOR {
                let m = if y == FLOOR { Material::Soil } else { Material::Rock };
                w.apply(WorldCommand::SetMaterial { x, y, z, material: m });
            }
        }
    }
    w
}

fn set(w: &mut World, x: u32, ys: impl IntoIterator<Item = u32>, z: u32, m: Material) {
    for y in ys {
        w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
    }
}

/// The layer without controllers (the document carries none), its config put back on.
fn bare(fauna: Fauna) -> Fauna {
    let config = *fauna.config();
    let doc = serde_json::to_value(&fauna).expect("the layer as a document");
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the document reads");
    *fauna.config_mut() = config;
    fauna
}

/// Introduce `founder` on column `(x, z)`; its id, or `None` when the layer refuses it there.
fn introduce(fauna: &mut Fauna, world: &World, founder: Founder, x: u32, z: u32) -> Option<u64> {
    let before = fauna.view().ledger.births;
    let ok = fauna.apply(world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: StartingStores::FULL, heading_rad: 0.0 });
    (ok && fauna.view().ledger.births > before).then(|| fauna.view().animals.iter().map(|a| a.id).max().unwrap())
}

fn removed(fauna: &Fauna) -> u64 {
    fauna.view().ledger.departed(Departure::Removed)
}

/// **Every lineage, on the seam: dug out from under, it lands one face down and is never
/// unlisted.** Each founder the layer takes on open ground stands on a one-cell soil cap over
/// rock, alternately on column 0 and column W−1 (the ring's seam); the cap cell under it is
/// dug. After one tick it is still listed, nothing is `Removed`, and a walker (on the ground
/// when placed) stands on the rock face one cell down, in its own column, at that face's
/// surface, with one drop of exactly one cell booked and DROP's wound for it (the cell beyond
/// its step down). A perched or flying body is only required to stay listed here (its rules are
/// the next tests'). Catches: the pre-J-DIG-BUILD removal; a landing on the lowest support
/// instead of the highest; a column read unwrapped at the seam; a drop booked in the wrong
/// unit or under another lineage.
#[test]
fn every_lineage_dug_out_on_the_seam_lands_one_face_down_and_stays_listed() {
    let mut taken = Vec::new();
    for (k, founder) in Founder::ALL.into_iter().enumerate() {
        let mut world = plain();
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(FaunaConfig::default());
        let x = if k % 2 == 0 { 0 } else { W - 1 };
        let Some(id) = introduce(&mut fauna, &world, founder, x, D / 2) else { continue };
        let mut fauna = bare(fauna);
        let a = *fauna.view().animal(id).unwrap();
        if a.site.y != FLOOR {
            continue; // placed somewhere other than the open floor (a flyer aloft): not this case
        }
        taken.push(founder);
        let ground = a.mobility.mode == MobilityMode::Ground;
        set(&mut world, a.site.x, [FLOOR], a.site.z, Material::Air);
        fauna.step(&world, &mut flora);
        let after = fauna.view().animal(id).copied();
        assert!(after.is_some(), "{founder:?}: dug out from under, it is still listed");
        assert_eq!(removed(&fauna), 0, "{founder:?}: nothing removed");
        if !ground {
            continue;
        }
        let b = after.unwrap();
        assert_eq!((b.site.x, b.site.y, b.site.z), (a.site.x, FLOOR - 1, a.site.z), "{founder:?}: on the face one down, its own column");
        assert!((b.pose.y_m - surface_m(FLOOR - 1, V)).abs() < 1e-9, "{founder:?}: at that face's surface, y_m {}", b.pose.y_m);
        let l = fauna.view().ledger;
        let i = founder.index();
        let phys = fauna.config().founder(founder);
        let wound = phys.drop.wound_per_m * (V - phys.step_down_m).max(0.0);
        assert_eq!(l.drops_by_founder[i], 1, "{founder:?}: one drop booked");
        assert!((l.drop_m_by_founder[i] - V).abs() < 1e-12, "{founder:?}: a one-cell drop, {} m", l.drop_m_by_founder[i]);
        assert!((l.drop_wound_by_founder[i] - wound).abs() < 1e-12, "{founder:?}: DROP's wound beyond the step down");
    }
    for must in [Founder::Chorister, Founder::Browser, Founder::Colonist, Founder::Lanternjaw, Founder::Loftstrider] {
        assert!(taken.contains(&must), "fixture: {must:?} was placed on the floor ({taken:?})");
    }
}

/// A Veilhound on the floor of column `(x, z)` with a cave (air in `4..=6`) under its column,
/// the roof rock `7..FLOOR`.
fn over_a_cave() -> (World, Fauna, u64, (u32, u32)) {
    let mut world = plain();
    let (x, z) = (20, 20);
    set(&mut world, x, 4..=6, z, Material::Air);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let id = introduce(&mut fauna, &world, Founder::Chorister, x, z).expect("a Veilhound");
    let fauna = bare(fauna);
    let a = fauna.view().animal(id).unwrap();
    assert_eq!((a.site.x, a.site.y, a.site.z), (x, FLOOR, z), "fixture: on the floor over the cave");
    (world, fauna, id, (x, z))
}

/// **Over a cave it lands on the highest support below, the roof first, then the cave's
/// floor.** Digging the cap leaves the roof's top (y = FLOOR − 1) as the highest support face:
/// it lands there (one cell). Digging the roof through (y = 7, 8) next leaves the cave's floor
/// (y = 3): it lands there, five cells further. Hand-worked: drops 1 and 5 cells, 0.75 m in
/// all, two drops. Catches: falling to the column's lowest face, or through the cave's roof.
#[test]
fn over_a_cave_it_lands_on_the_roof_then_on_the_caves_floor() {
    let (mut world, mut fauna, id, (x, z)) = over_a_cave();
    let mut flora = Flora::new(FloraConfig::default());
    set(&mut world, x, [FLOOR], z, Material::Air);
    fauna.step(&world, &mut flora);
    assert_eq!(fauna.view().animal(id).map(|a| a.site.y), Some(FLOOR - 1), "on the cave's roof");
    set(&mut world, x, 7..FLOOR, z, Material::Air);
    fauna.step(&world, &mut flora);
    let a = fauna.view().animal(id).copied().expect("still listed");
    assert_eq!((a.site.x, a.site.y, a.site.z), (x, 3, z), "on the cave's floor");
    let l = fauna.view().ledger;
    let i = Founder::Chorister.index();
    assert_eq!(l.drops_by_founder[i], 2);
    assert!((l.drop_m_by_founder[i] - 6.0 * V).abs() < 1e-12, "1 + 5 cells: {} m", l.drop_m_by_founder[i]);
    assert_eq!(removed(&fauna), 0);
}

/// **A wound of 1 is a `Fell` death, not a removal.** The Veilhound's `wound_per_m` is set so a
/// 6-cell (0.75 m) drop wounds it far past 1; the cap and the cave's roof are dug at once. It
/// leaves the world as a death booked `Fell` under its own lineage, and nothing is `Removed`.
#[test]
fn a_drop_that_wounds_to_one_is_a_fell_death() {
    let (mut world, mut fauna, id, (x, z)) = over_a_cave();
    let phys = &mut fauna.config_mut().founders[Founder::Chorister.index()];
    phys.drop.wound_per_m = 1.0 / (0.75 - phys.step_down_m).max(1e-3) * 4.0;
    let mut flora = Flora::new(FloraConfig::default());
    set(&mut world, x, 7..=FLOOR, z, Material::Air);
    for _ in 0..3 {
        fauna.step(&world, &mut flora);
    }
    assert!(fauna.view().animal(id).is_none(), "the fall killed it");
    let l = fauna.view().ledger;
    assert_eq!(l.departed_founder(Founder::Chorister, Departure::Fell), 1, "booked Fell");
    assert_eq!(removed(&fauna), 0, "not a removal");
}

/// **Deep water softens the landing: the drop counts to the water's surface.** A Veilhound
/// (its wade depth set to 0.1 of its height) is dug out over a six-cell shaft to the face at
/// y = 3. Dry, the drop is 6 cells (0.75 m). With two voxels of free water standing on that face
/// (0.25 m deep, deeper than it wades) the drop is 0.75 − 0.25 = 0.5 m, and its wound is DROP's
/// for 0.5 m. Catches: water ignored, or the depth counted the wrong way.
#[test]
fn deep_water_below_counts_the_drop_to_its_surface() {
    let mut drops = Vec::new();
    for wet in [false, true] {
        let mut world = plain();
        let (x, z) = (20, 20);
        let mut config = FaunaConfig::default();
        config.founders[Founder::Chorister.index()].wade_height_fraction = 0.1;
        let mut fauna = Fauna::new(config);
        let id = introduce(&mut fauna, &world, Founder::Chorister, x, z).expect("a Veilhound");
        let mut fauna = bare(fauna);
        set(&mut world, x, 4..=FLOOR, z, Material::Air);
        if wet {
            for y in [4, 5] {
                let got = world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
                assert!(got > 0.0, "fixture: the shaft took water");
            }
        }
        let mut flora = Flora::new(FloraConfig::default());
        fauna.step(&world, &mut flora);
        let a = fauna.view().animal(id).copied().expect("still listed");
        assert_eq!(a.site.y, 3, "wet {wet}: on the shaft's floor");
        let l = fauna.view().ledger;
        let i = Founder::Chorister.index();
        let phys = fauna.config().founder(Founder::Chorister);
        drops.push((l.drop_m_by_founder[i], l.drop_wound_by_founder[i], phys.drop.wound_per_m * (l.drop_m_by_founder[i] - phys.step_down_m).max(0.0)));
    }
    assert!((drops[0].0 - 0.75).abs() < 1e-12, "dry: six cells, {} m", drops[0].0);
    assert!((drops[1].0 - 0.5).abs() < 1e-9, "wet: to the surface, {} m", drops[1].0);
    for (m, w, want) in drops {
        assert!((w - want).abs() < 1e-12, "the wound for {m} m is DROP's: {w} vs {want}");
    }
}

/// A bellwing put at exactly `y_m` over column `(x, z)`'s centre.
fn bellwing_at(fauna: &mut Fauna, world: &World, x: u32, z: u32, y_m: f64) -> u64 {
    let pose = Pose { x: (f64::from(x) + 0.5) * V, z: (f64::from(z) + 0.5) * V, heading_rad: 0.0, y_m };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: Founder::Bellwing, stores: StartingStores::FULL }), "fixture: a bellwing at {y_m} m");
    fauna.view().animals.iter().map(|a| a.id).max().unwrap()
}

/// **A perched flyer whose ledge is dug starts to fall; it is not removed and takes no drop
/// wound.** A bellwing perched on the floor face (placed with its base on it) has that face
/// dug: after the tick it is listed, no longer perched on the gone face (flying, falling, or
/// landed again on the face below), at or above the face below, with no wound.
#[test]
fn a_perched_flyer_whose_face_is_dug_falls_instead_of_vanishing() {
    let mut world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = (20, 20);
    let id = bellwing_at(&mut fauna, &world, x, z, surface_m(FLOOR, V));
    let mut fauna = bare(fauna);
    let a = *fauna.view().animal(id).unwrap();
    assert_eq!(a.mobility.mode, MobilityMode::Perched, "fixture: perched on the floor");
    set(&mut world, a.site.x, [FLOOR], a.site.z, Material::Air);
    fauna.step(&world, &mut flora);
    let b = fauna.view().animal(id).copied().expect("still listed");
    assert_eq!(removed(&fauna), 0);
    assert!(b.mobility.mode != MobilityMode::Perched || b.site.y == FLOOR - 1, "not perched on the gone face: {:?} at {:?}", b.mobility.mode, b.site);
    assert!(b.pose.y_m >= surface_m(FLOOR - 1, V) - 1e-9, "never below the face it falls to: {}", b.pose.y_m);
    assert_eq!(b.wound, a.wound, "a flyer takes no drop wound");
}

/// DEFECT (J-DIG-BUILD-TESTS): **a flying body over a dug face is snapped down to the floor.**
/// `terrain()` sends every unsupported body that is not `Perched` down the walker's branch,
/// which sets `pose.y_m` to the landing face's surface: a bellwing hovering 1 m up over the
/// dug cell is moved 1.125 m down in one tick (a pop) and its height lost. A flyer in the air
/// stands on nothing, so a dig under it should leave its height alone (the hover holds its
/// height exactly: `flight_tests::a_bellwing_stays_aloft_paying_and_a_walker_there_is_refused`).
#[test]
#[ignore = "DEFECT: a hovering flyer over a dug face is teleported down to the floor below (begin.rs terrain walker branch)"]
fn defect_a_hovering_flyer_over_a_dug_face_keeps_its_height() {
    let mut world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = (20, 20);
    let y0 = surface_m(FLOOR, V) + 1.0;
    let id = bellwing_at(&mut fauna, &world, x, z, y0);
    let mut fauna = bare(fauna);
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]).lifting(0.0))));
    let a = *fauna.view().animal(id).unwrap();
    assert_eq!(a.mobility.mode, MobilityMode::Fly, "fixture: aloft");
    // Control: a tick of hover holds its height.
    fauna.step(&world, &mut flora);
    let y1 = fauna.view().animal(id).unwrap().pose.y_m;
    assert!((y1 - y0).abs() < 1e-9, "fixture: the hover holds its height ({y1} vs {y0})");
    let a = *fauna.view().animal(id).unwrap();
    set(&mut world, a.site.x, [a.site.y], a.site.z, Material::Air);
    fauna.step(&world, &mut flora);
    let b = fauna.view().animal(id).copied().expect("still listed");
    assert_eq!(b.mobility.mode, MobilityMode::Fly, "still flying");
    assert!((b.pose.y_m - y0).abs() < 1e-9, "its height kept: {} vs {y0}", b.pose.y_m);
}

/// **A colonist on a doorway's floor stays supported.** Door cells fill the colonist's column
/// over its face (as a built doorway does); the colonist reads the door as open, so its face
/// is still a support face: after a tick it stands where it stood, listed.
#[test]
fn a_colonist_on_a_doorways_floor_stays_where_it_stands() {
    let mut world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = (20, 20);
    let id = introduce(&mut fauna, &world, Founder::Colonist, x, z).expect("a colonist");
    let mut fauna = bare(fauna);
    let a = *fauna.view().animal(id).unwrap();
    set(&mut world, a.site.x, FLOOR + 1..=FLOOR + 8, a.site.z, Material::Door);
    fauna.step(&world, &mut flora);
    let b = fauna.view().animal(id).copied().expect("the colonist still stands");
    assert_eq!((b.site.x, b.site.y, b.site.z), (a.site.x, a.site.y, a.site.z));
    assert_eq!(removed(&fauna), 0);
}
