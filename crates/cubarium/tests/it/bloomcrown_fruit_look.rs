//! Independent checks of Wrysk's FRUIT-LOOK-TESTS requirements (2026-10-22).
//! Hand-built anatomy; no baked model counts, snapshots, or implementation formulas.
//! Look context: design/art-direction/Cubarium_Art_Direction_v0.1.md.

use std::collections::{BTreeMap, BTreeSet};

use cubarium::voxel::colours::{self, Lip};
use cubarium::voxel::fruit::{self, Dressed, FruitDraw};
use cubarium::voxel::model::{ModelCell, ModelLibrary, PlantModel, PlantStep, Tag};
use cubarium::voxel::stand::{Part, Stands, Style};
use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
use cubarium_voxel_flora::{
    Command, Crop, CropPhase, CropStage, Flora, FloraConfig, FloraView, Species, Stand,
};

const POD: [i32; 3] = [0, 3, 0];
const VM: f64 = 0.125;
const FILLS: [f64; 8] = [0.0, 0.01, 0.05, 0.2, 0.4, 0.6, 0.8, 1.0];

fn cell(offset: [i32; 3], tag: Tag) -> ModelCell {
    ModelCell {
        offset,
        material: 0,
        tag,
    }
}

fn crown() -> Vec<ModelCell> {
    let mut cells: Vec<_> = (0..POD[1]).map(|y| cell([0, y, 0], Tag::Trunk)).collect();
    // A continuous collar with a central pod, and four identifiable upright vanes.
    for x in -2..=2 {
        for z in -2..=2 {
            cells.push(cell([x, POD[1], z], Tag::Foliage(0)));
        }
    }
    for [x, z] in [[-2, 0], [2, 0], [0, -2], [0, 2]] {
        for y in POD[1] + 1..=9 {
            cells.push(cell([x, y, z], Tag::Foliage(1)));
        }
    }
    cells
}

fn dressed(stage: CropStage, fill: f64, scale: f64, vm: f64) -> Dressed {
    fruit::dress(
        &crown(),
        FruitDraw::new(stage, fill, scale).expect("fruit stage"),
        vm,
    )
}

fn plates(d: &Dressed) -> BTreeSet<[i32; 3]> {
    d.cells
        .iter()
        .filter(|c| c.tag == Tag::Fruit)
        .map(|c| c.offset)
        .collect()
}

fn adjacent(a: [i32; 3], b: [i32; 3]) -> bool {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .sum::<i32>()
        == 1
}

struct Scene {
    world: World,
    flora: Flora,
    stand: Stand,
    lib: ModelLibrary,
}

impl Scene {
    fn new() -> Self {
        let mut world = World::empty(Config {
            width: 24,
            height: 24,
            depth: 12,
            ..Config::default()
        });
        world.apply(WorldCommand::SetMaterial {
            x: 10,
            y: 0,
            z: 5,
            material: Material::Soil,
        });
        let mut config = FloraConfig::default();
        for species in Species::ALL {
            // Give every species a crop: the species guard must work independently of its defaults.
            config.species_mut(species).fruit_cap = 1.0;
        }
        let mut flora = Flora::new(config);
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 10,
                z: 5,
                species: Species::Bloomcrown,
                wood: flora.config().bloomcrown.wood_max,
            }
        ));
        let mut stand = flora.view().stands[0];
        stand.moisture = 1.0;
        stand.nectar = 0.0;
        let mut lib = ModelLibrary::default();
        for species in Species::ALL {
            lib.insert_plant(
                species,
                PlantModel {
                    steps: vec![PlantStep {
                        height_m: 1.0,
                        radius_m: 1.0,
                        variants: vec![crown()],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        }
        Self {
            world,
            flora,
            stand,
            lib,
        }
    }

    fn crop(&self, species: Species, stage: CropStage, fill: f64) -> Stand {
        let mut stand = self.stand;
        stand.species = species;
        stand.wood = self.flora.config().species(species).wood_max;
        stand.fruit = fill;
        stand.fruit_rest_s = if stage == CropStage::Spent { 1.0 } else { 0.0 };
        stand.crop = Crop {
            phase: match stage {
                CropStage::Bare | CropStage::Spent => CropPhase::Idle,
                CropStage::Flower => CropPhase::Flower,
                CropStage::Swelling | CropStage::Ripe => CropPhase::Fruit,
            },
            to_make: if stage == CropStage::Swelling {
                1.0
            } else {
                0.0
            },
            ..Default::default()
        };
        assert_eq!(
            stand.crop_look(self.flora.config().species(species)).stage,
            stage
        );
        stand
    }

    fn stamp(&self, stand: Stand) -> Stands {
        let mut out = Stands::empty(24, 24, 12);
        out.set_plant_turn(false);
        out.set_emission(true);
        self.rebuild(&mut out, stand);
        out
    }

    fn rebuild(&self, out: &mut Stands, stand: Stand) {
        let stands = [stand];
        out.rebuild_with(
            &self.world.view(),
            FloraView {
                stands: (&stands).into(),
                ..self.flora.view()
            },
            &self.lib,
        );
    }
}

type Stamp = BTreeMap<(u32, u32, u32), (Part, Option<Tag>, Option<Style>, Option<[f32; 3]>)>;

fn stamp_cells(s: &Stands) -> Stamp {
    s.cells()
        .map(|p @ (x, y, z)| {
            let part = s.at(i64::from(x), i64::from(y), z);
            (
                p,
                (part, s.model_tag(part), s.style(part), s.emission(part)),
            )
        })
        .collect()
}

#[test]
fn only_bloomcrown_changes_its_model_for_a_crop() {
    let scene = Scene::new();
    for species in Species::ALL {
        let expected = species == Species::Bloomcrown;
        assert_eq!(
            fruit::draws(species),
            expected,
            "fruit routing for {species:?}"
        );
        let bare = stamp_cells(&scene.stamp(scene.crop(species, CropStage::Bare, 0.0)));
        for stage in [CropStage::Swelling, CropStage::Ripe] {
            let stand = scene.crop(species, stage, 1.0);
            assert_eq!(
                FruitDraw::of(&stand, scene.flora.config().species(species)).is_some(),
                expected
            );
            let drawn = stamp_cells(&scene.stamp(stand));
            let has_fruit = drawn.values().any(|c| c.1 == Some(Tag::Fruit));
            assert_eq!(
                has_fruit, expected,
                "stamped fruit on {species:?} {stage:?}"
            );
            if !expected {
                assert_eq!(
                    drawn, bare,
                    "{species:?}: crop must leave the model untouched"
                );
            }
        }
    }
}

#[test]
fn spent_bare_and_flower_keep_the_plain_unfolded_crown() {
    let scene = Scene::new();
    let expected: BTreeSet<_> = crown()
        .iter()
        .map(|c| (10 + c.offset[0], 1 + c.offset[1], 5 + c.offset[2]))
        .collect();
    let mut grid = scene.stamp(scene.crop(Species::Bloomcrown, CropStage::Spent, 0.0));
    let plain = stamp_cells(&grid);
    // Reuse the grid across the actual rest -> one Bare tick -> Flower order.
    for stage in [CropStage::Spent, CropStage::Bare, CropStage::Flower] {
        assert!(
            FruitDraw::new(stage, 0.0, 1.0).is_none(),
            "{stage:?}: no fruit or fold"
        );
        let stand = scene.crop(Species::Bloomcrown, stage, 0.0);
        assert!(FruitDraw::of(&stand, scene.flora.config().species(stand.species)).is_none());
        scene.rebuild(&mut grid, stand);
        let actual = stamp_cells(&grid);
        assert_eq!(actual, plain, "{stage:?}: no blink across the Bare tick");
        assert!(
            actual.values().all(|c| c.1 != Some(Tag::Fruit)),
            "{stage:?}: no fruit cells"
        );
        let anatomy: BTreeSet<_> = actual
            .keys()
            .map(|&(x, y, z)| (x as i32, y as i32, z as i32))
            .collect();
        assert_eq!(
            anatomy, expected,
            "{stage:?}: original pod and unfolded vanes"
        );
    }
}

#[test]
fn fruit_volume_follows_fill_instead_of_staying_constant_or_shrinking() {
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        let mut previous = BTreeSet::new();
        for fill in FILLS {
            let now = plates(&dressed(stage, fill, 1.0, VM / 2.0));
            assert!(!now.is_empty(), "{stage:?} fill {fill}: a fruit must exist");
            assert!(
                previous.is_subset(&now),
                "{stage:?} fill {fill}: growing fruit lost plates"
            );
            previous = now;
        }
        let small = plates(&dressed(stage, 0.2, 1.0, VM / 2.0)).len();
        let full = previous.len();
        assert!(
            full >= 2 * small,
            "fill 1 must be clearly larger than 0.2: {full} versus {small} plates"
        );
        // Five times the hanging material: allow a factor of two for voxel rounding.
        assert!(
            full <= 10 * small,
            "volume must roughly follow fill: {full} versus {small} plates"
        );
    }
}

/// Wrysk, 2026-10-23 (replaces the first pass's "the vanes fold into a collar"): the crown
/// gives way as the fruit grows, "some of the bloomcrown petals shrank or fell off". So an
/// outer vane above the pod shrinks down or falls, never rises or returns while the fruit
/// grows, and a full fruit stands clear of every vane above the pod over a collar that stays.
#[test]
fn vane_tips_shrink_or_fall_monotonically_as_fill_grows() {
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        for [x, z] in [[-2, 0], [2, 0], [0, -2], [0, 2]] {
            let tip = |fill| {
                dressed(stage, fill, 1.0, VM)
                    .cells
                    .into_iter()
                    .filter(|c| c.tag == Tag::Foliage(1) && c.offset[0] == x && c.offset[2] == z)
                    .map(|c| c.offset[1])
                    .max()
            };
            let mut previous = Some(9);
            for fill in FILLS {
                let now = tip(fill);
                match (previous, now) {
                    (None, Some(y)) => panic!("{stage:?} fill {fill}: a fallen vane came back at {y}"),
                    (Some(p), Some(y)) => assert!(y <= p, "{stage:?} fill {fill}: vane rose from {p} to {y}"),
                    _ => {}
                }
                previous = now;
            }
            assert!(
                tip(1.0).is_none_or(|y| y <= POD[1]),
                "{stage:?}: a full fruit leaves no vane above the pod at {x},{z}"
            );
        }
        let full = dressed(stage, 1.0, 1.0, VM);
        let collar = full
            .cells
            .iter()
            .filter(|c| c.tag == Tag::Foliage(0) && c.offset[1] == POD[1])
            .count();
        assert!(collar > 0, "{stage:?}: the collar under the fruit stays");
    }
}

#[test]
fn plates_form_one_supported_mass_at_the_pod_inside_the_plant_footprint() {
    let footprint: BTreeSet<_> = crown().iter().map(|c| [c.offset[0], c.offset[2]]).collect();
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        for vm in [VM, 2.0 * VM] {
            for scale in [0.001, 0.6, 1.0] {
                for fill in FILLS {
                    let d = dressed(stage, fill, scale, vm);
                    let p = plates(&d);
                    assert!(
                        p.contains(&POD),
                        "{stage:?} fill {fill}: fruit must replace the pod, not float"
                    );
                    assert!(
                        d.cells
                            .iter()
                            .any(|c| c.offset == [0, POD[1] - 1, 0] && c.tag == Tag::Trunk)
                    );
                    let unique: BTreeSet<_> = d.cells.iter().map(|c| c.offset).collect();
                    assert_eq!(
                        unique.len(),
                        d.cells.len(),
                        "a plate must replace, never overlap, the old pod"
                    );
                    for &[x, y, z] in &p {
                        assert!(
                            y >= POD[1] && footprint.contains(&[x, z]),
                            "plate {:?} left the plant's column",
                            [x, y, z]
                        );
                    }
                    let mut reached = BTreeSet::from([POD]);
                    let mut todo = vec![POD];
                    while let Some(at) = todo.pop() {
                        for &next in &p {
                            if adjacent(at, next) && reached.insert(next) {
                                todo.push(next);
                            }
                        }
                    }
                    assert_eq!(
                        reached.len(),
                        p.len(),
                        "{stage:?} fill {fill}: disconnected plates"
                    );
                }
            }
        }
    }
}

#[test]
fn neighbouring_plates_have_two_distinct_styles_with_the_same_colour() {
    let d = dressed(CropStage::Ripe, 1.0, 1.0, VM);
    let p: Vec<_> = d.cells.iter().filter(|c| c.tag == Tag::Fruit).collect();
    let materials: BTreeSet<_> = p.iter().map(|c| c.material).collect();
    assert_eq!(
        materials.len(),
        2,
        "plates need two alternating styles for seams"
    );
    for a in &p {
        for b in &p {
            if adjacent(a.offset, b.offset) {
                assert_ne!(a.material, b.material, "adjacent plates must have a seam");
                for band in 0..colours::BANDS {
                    assert_eq!(
                        colours::plant(Species::Bloomcrown, Tag::Fruit, a.material, band, true),
                        colours::plant(Species::Bloomcrown, Tag::Fruit, b.material, band, true),
                        "parity must not change the colour"
                    );
                }
            }
        }
    }
    let scene = Scene::new();
    let grid = scene.stamp(scene.crop(Species::Bloomcrown, CropStage::Ripe, 1.0));
    let p: Vec<_> = grid
        .cells()
        .filter_map(|(x, y, z)| {
            let part = grid.at(x.into(), y.into(), z);
            (grid.model_tag(part) == Some(Tag::Fruit))
                .then_some(([x as i32, y as i32, z as i32], part))
        })
        .collect();
    assert!(
        p.iter().any(|&(a, pa)| p.iter().any(|&(b, pb)| {
            adjacent(a, b)
                && a[1] == b[1]
                && pa.style() != pb.style()
                && grid.style(pa) == grid.style(pb)
        })),
        "stamping must preserve adjacent distinct styles of the same colour"
    );
}

#[test]
fn only_ripe_fruit_emits_and_only_on_its_marked_seams() {
    let scene = Scene::new();
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        let ripe = stage == CropStage::Ripe;
        let d = dressed(stage, 1.0, 1.0, VM);
        for c in d.cells.iter().filter(|c| c.tag == Tag::Fruit) {
            let glow = colours::plant_emission(
                Species::Bloomcrown,
                c.tag,
                c.material,
                FruitDraw::new(stage, 1.0, 1.0).unwrap().ripe,
                Lip::None,
            );
            assert_eq!(glow.is_some(), ripe, "{stage:?}: fruit seam emission");
            if let Some(glow) = glow {
                assert!(
                    !glow.whole && glow.rgb != 0,
                    "ripe seams glow, not the whole plate"
                );
            }
        }
        let grid = scene.stamp(scene.crop(Species::Bloomcrown, stage, 1.0));
        let mut count = 0;
        for (x, y, z) in grid.cells() {
            let part = grid.at(x.into(), y.into(), z);
            if grid.model_tag(part) == Some(Tag::Fruit) {
                count += 1;
                let emission = grid.emission(part);
                assert_eq!(
                    emission.is_some(),
                    ripe,
                    "{stage:?}: stamped plate emission"
                );
                if let Some(rgb) = emission {
                    assert!(
                        rgb.iter().any(|&c| c > 0.0),
                        "ripe emission must be nonzero"
                    );
                }
            }
        }
        assert!(count > 0, "emission check must see fruit cells");
    }
}

#[test]
fn smaller_plants_get_smaller_fruit_with_a_nonzero_floor() {
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        let mut previous = 0;
        for scale in [0.0, 0.001, 0.1, 0.35, 0.6, 1.0] {
            let count = plates(&dressed(stage, 1.0, scale, VM)).len();
            assert!(count > 0, "tiny plant scale {scale} lost its fruit");
            assert!(
                count >= previous,
                "scale {scale}: fruit shrank as the plant grew"
            );
            previous = count;
        }
        let tiny = plates(&dressed(stage, 1.0, 0.001, VM)).len();
        assert!(
            tiny < previous,
            "scale ignored: tiny and adult have {tiny} and {previous} plates"
        );
    }
    let scene = Scene::new();
    let adult = scene.crop(Species::Bloomcrown, CropStage::Ripe, 1.0);
    let mut young = adult;
    young.wood = adult.wood * 0.01;
    let count = |s: &Stand| {
        plates(&fruit::dress(
            &crown(),
            FruitDraw::of(s, &scene.flora.config().bloomcrown).unwrap(),
            VM,
        ))
        .len()
    };
    assert!(
        count(&young) > 0 && count(&young) < count(&adult),
        "stand size must reach the fruit draw"
    );
}

#[test]
fn stamp_quanta_absorb_tiny_fill_changes_but_keep_large_changes() {
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        for fill in [0.2, 0.35, 0.7] {
            let a = FruitDraw::new(stage, fill, 1.0).unwrap();
            let b = FruitDraw::new(stage, fill + 0.000001, 1.0).unwrap();
            assert_eq!(a, b, "tiny fill delta must share a restamp key");
            assert_eq!(
                fruit::dress(&crown(), a, VM),
                fruit::dress(&crown(), b, VM),
                "same quantum must give identical cells"
            );
        }
        let a = FruitDraw::new(stage, 0.2, 1.0).unwrap();
        let b = FruitDraw::new(stage, 1.0, 1.0).unwrap();
        assert_ne!(a, b, "large fill delta must change the restamp key");
        assert_ne!(
            plates(&fruit::dress(&crown(), a, VM)),
            plates(&fruit::dress(&crown(), b, VM)),
            "large fill delta must change the fruit"
        );
    }
}

#[test]
fn drawing_is_a_pure_function_of_stage_fill_and_scale() {
    for stage in [CropStage::Swelling, CropStage::Ripe] {
        for fill in [0.2, 0.55, 1.0] {
            for scale in [0.001, 0.6, 1.0] {
                let expected = dressed(stage, fill, scale, VM);
                for _ in 0..4 {
                    let _other = dressed(CropStage::Swelling, 0.13, 0.8, VM);
                    assert_eq!(
                        dressed(stage, fill, scale, VM),
                        expected,
                        "same stage/fill/scale must give identical cells"
                    );
                }
            }
        }
    }
}
