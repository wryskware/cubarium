//! GLOWCAP-3-DRAW (implementer checks): a saprotroph draws by its caps, not its mycelium
//! ([`cap_wood`]), and a capless one draws nothing, on the full and the change-only rebuild;
//! a plant still draws by its wood.

use super::*;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig};

fn world() -> World {
    let mut world = World::empty(Config { width: 32, height: 16, depth: 4, ..Config::default() });
    for z in 0..4 {
        for x in 0..32 {
            for y in 0..=3 {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A glowcap model in two sizes: one cap cell at the low end of its height range, a stem
/// under a cap at the top.
fn lib(sc: &cubarium_voxel_flora::SpeciesConfig) -> ModelLibrary {
    let leaf = Tag::Foliage(MAX_FOLIAGE_LAYERS as u8);
    let step = |height_m: f64, cells: &[([i32; 3], Tag)]| model::PlantStep {
        height_m,
        radius_m: sc.crown_radius_m[0],
        variants: vec![cells.iter().map(|&(offset, tag)| ModelCell { offset, material: 0, tag }).collect()],
        ..Default::default()
    };
    let mut lib = ModelLibrary::default();
    lib.insert_plant(
        Species::Glowcap,
        model::PlantModel {
            steps: vec![
                step(sc.crown_height_m[0], &[([0, 0, 0], leaf)]),
                step(sc.crown_height_m[1], &[([0, 0, 0], Tag::Trunk), ([0, 1, 0], leaf)]),
            ],
            ..Default::default()
        },
    );
    lib
}

/// The cells `stand` draws alone on [`world`], sorted, with whether each is a trunk cell.
fn drawn(stands: &mut Stands, world: &World, flora: &Flora, lib: Option<&ModelLibrary>, stand: Stand) -> Vec<(u32, u32, u32, bool)> {
    let list = [stand];
    let fv = FloraView { stands: (&list).into(), ..flora.view() };
    let view = world.view();
    match lib {
        Some(lib) => stands.rebuild_with(&view, fv, lib),
        None => stands.rebuild(&view, fv),
    }
    let mut out: Vec<_> = stands
        .cells()
        .filter_map(|(x, y, z)| match stands.at(i64::from(x), i64::from(y), z) {
            Part::None => None,
            p => Some((x, y, z, matches!(p, Part::Trunk(_)))),
        })
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn a_glowcap_draws_by_its_caps_and_one_without_caps_draws_nothing() {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let sc = flora.config().species(Species::Glowcap).clone();
    assert!(flora.apply(&world, Command::Seed { x: 7, z: 1, species: Species::Glowcap, wood: sc.wood_max }));
    let full = *flora.view().stands.iter().find(|s| s.species == Species::Glowcap).expect("seeded");
    assert!((full.foliage - sc.alpha * sc.wood_max).abs() < 1e-12, "fixture: a seeded glowcap at full caps");
    // Caps for a third of the bare-face mycelium: past alive_min, and nearer the low step.
    let small_caps = sc.alpha * (sc.wood_max / 3.0);
    assert!(sc.wood_max / 3.0 > sc.alive_min, "fixture: a third of wood_max is a living stand's size");
    let lib = lib(&sc);
    let big = 10.0 * sc.wood_max;
    for incremental in [false, true] {
        let mut stands = Stands::empty(32, 16, 4);
        stands.set_incremental(incremental);
        let mut draw = |s: Stand, l: Option<&ModelLibrary>| drawn(&mut stands, &world, &flora, l, s);
        let reference = draw(full, Some(&lib));
        assert_eq!(reference.len(), 2, "full caps: the tall step, stem and cap: {reference:?}");
        // A mycelium ten times the bare face's, with the same caps: the same picture.
        assert_eq!(draw(Stand { wood: big, ..full }, Some(&lib)), reference, "incremental {incremental}");
        // A full-sized mycelium with a third of its caps: the small step.
        let small = draw(Stand { foliage: small_caps, ..full }, Some(&lib));
        assert_eq!(small.len(), 1, "a third of the caps draws the one-cell step: {small:?}");
        assert!(!small[0].3, "and that cell is the cap");
        // No caps, and caps under a living stand's full set: nothing at all, whatever the
        // mycelium; then the caps flush again and it is back.
        for foliage in [0.0, 0.5 * sc.alpha * sc.alive_min] {
            assert!(draw(Stand { wood: big, foliage, ..full }, Some(&lib)).is_empty(), "caps {foliage}, incremental {incremental}");
        }
        assert_eq!(draw(full, Some(&lib)), reference, "the caps back, incremental {incremental}");
        // The glyph path (no models) hides it too.
        assert!(!draw(full, None).is_empty());
        assert!(draw(Stand { foliage: 0.0, ..full }, None).is_empty(), "the glyph of a capless glowcap");
    }
}

#[test]
fn a_plant_draws_by_its_own_wood_whatever_its_leaves() {
    let config = FloraConfig::default();
    let world = world();
    let mut flora = Flora::new(config.clone());
    let sp = Species::Umbrellafrond;
    let sc = config.species(sp).clone();
    assert!(flora.apply(&world, Command::Seed { x: 7, z: 1, species: sp, wood: sc.wood_max }));
    let stand = *flora.view().stands.iter().find(|s| s.species == sp).expect("seeded");
    for foliage in [0.0, 0.5 * stand.foliage, stand.foliage] {
        assert_eq!(cap_wood(&Stand { foliage, ..stand }, &sc), Some(stand.wood), "foliage {foliage}");
    }
    let mut stands = Stands::empty(32, 16, 4);
    assert!(!drawn(&mut stands, &world, &flora, None, Stand { foliage: 0.0, ..stand }).is_empty(), "a leafless plant still draws");
}

/// REED-ROOTSTOCK: a dormant rootstock (a cured stand of a species with
/// `rootstock_after_s`) is all below ground and draws nothing, on the full and the
/// change-only rebuild; awake, the same stand draws again.
#[test]
fn a_dormant_rootstock_draws_nothing_and_draws_again_when_it_sprouts() {
    let config = FloraConfig::default();
    let world = world();
    let mut flora = Flora::new(config.clone());
    let sp = Species::Siphonreed;
    let sc = config.species(sp).clone();
    assert!(sc.rootstock_after_s > 0.0, "fixture: the reed has a rootstock");
    assert!(flora.apply(&world, Command::Seed { x: 7, z: 1, species: sp, wood: sc.wood_max }));
    let green = *flora.view().stands.iter().find(|s| s.species == sp).expect("seeded");
    let dormant = Stand { cured: true, foliage: 0.0, layer_stock: [0.0; MAX_FOLIAGE_LAYERS], ..green };
    for incremental in [false, true] {
        let mut stands = Stands::empty(32, 16, 4);
        stands.set_incremental(incremental);
        let mut draw = |s: Stand| drawn(&mut stands, &world, &flora, None, s);
        assert!(!draw(green).is_empty(), "the green reed draws, incremental {incremental}");
        assert!(draw(dormant).is_empty(), "the dormant rootstock draws nothing, incremental {incremental}");
        assert!(!draw(Stand { cured: false, ..dormant }).is_empty(), "sprouted, it draws, incremental {incremental}");
    }
}

/// REED-ROOTSTOCK, independent pass: a dormant rootstock is hidden for being dormant, not
/// for being leafless (one that kept some of its shoots' foliage still draws nothing), and
/// a dormant stand of a species without a rootstock draws as before — the same reed with
/// its rootstock switched off, and another species.
#[test]
fn only_a_rootstock_hides_when_dormant_whatever_foliage_it_kept() {
    let world = world();
    let reed = Species::Siphonreed;
    let frond = Species::Umbrellafrond;
    let mut with = FloraConfig::default();
    with.species_mut(reed).cure_shed = 0.5;
    assert!(with.species(reed).rootstock_after_s > 0.0, "fixture: the reed has a rootstock");
    assert_eq!(with.species(frond).rootstock_after_s, 0.0, "fixture: the frond has none");
    let mut without = with.clone();
    without.species_mut(reed).rootstock_after_s = 0.0;
    for (config, rootstock) in [(with, true), (without, false)] {
        let mut flora = Flora::new(config.clone());
        for (x, sp) in [(7, reed), (20, frond)] {
            let wood = config.species(sp).wood_max;
            assert!(flora.apply(&world, Command::Seed { x, z: 1, species: sp, wood }));
        }
        let green = |sp: Species| *flora.view().stands.iter().find(|s| s.species == sp).expect("seeded");
        let (r, f) = (green(reed), green(frond));
        let half = Stand { cured: true, foliage: 0.5 * r.foliage, ..r };
        for incremental in [false, true] {
            let mut stands = Stands::empty(32, 16, 4);
            stands.set_incremental(incremental);
            let mut draw = |s: Stand| drawn(&mut stands, &world, &flora, None, s);
            assert!(!draw(r).is_empty(), "the green reed draws, rootstock {rootstock}");
            assert_eq!(draw(half).is_empty(), rootstock, "a dormant reed that kept half its foliage, rootstock {rootstock}, incremental {incremental}");
            assert!(!draw(Stand { cured: false, ..half }).is_empty(), "awake again it draws, incremental {incremental}");
            assert!(!draw(Stand { cured: true, ..f }).is_empty(), "a dormant frond draws as before, incremental {incremental}");
        }
    }
}
