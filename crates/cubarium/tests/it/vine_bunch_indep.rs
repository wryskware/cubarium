//! **FRUIT-BUNCH, the independent pass: the picture draws a bunch where the sim holds one**
//! (BUNCH-TESTS, 2026-12-07). A real plant layer (one vine over a rock wall's west faces, in
//! blooms of about 30 faces, bunches in squares of 4) is stepped until its bunches hang fruit;
//! its face draws ([`cubarium_voxel_flora::Cover::face_draws`]) are painted by the vine's
//! fine specimen ([`Wall::cubes`]) and cut to the coarser levels ([`levels`]). Every knob read
//! is set here; no colour or size is pinned, only relations to the sim and between levels.

use std::collections::BTreeSet;

use cubarium::voxel::vine_fine::{Input, Look, Tone, Wall, levels};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};

fn fruiting_wall() -> (World, Flora, Vec<Face>) {
    let depth = 16;
    let mut world = World::empty(VoxelConfig {
        width: 12,
        height: 18,
        depth,
        voxel_m: 0.25,
        seed: 9,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..depth {
        for x in 0..12 {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_reserve_min = 1e-9;
    v.spur_share = 1.0;
    v.bud_s = 1.0;
    v.flower_s = 1.0;
    v.fruit_s = 60.0;
    v.spent_s = 1.0;
    v.nectar_per_face_s = 1e-6;
    v.fruit_per_face_s = 2e-6;
    v.faces_per_bloom = 30.0;
    v.bloom_span_m = 4.0;
    v.bunch_square = 4;
    let mut flora = Flora::new(c);
    let wf = |y: u32, z: u32| Face::new(6, y, z, FaceDir::NegX);
    let id = flora.seed_vine(&world, VineSeed { root: Site { x: 5, y: 2, z: 0 }, first: wf(3, 0), reserve: 1e4, lineage: None }).expect("fixture: the vine");
    let mut faces = vec![wf(3, 0)];
    for z in 0..depth {
        for y in 3..=10 {
            if (y, z) != (3, 0) {
                assert!(flora.cover_face(&world, id, wf(y, z), 1.0), "fixture: cover {:?}", wf(y, z));
                faces.push(wf(y, z));
            }
        }
    }
    // Past the bud and the flower (1 s each): the bunches hang fruit.
    for _ in 0..((3.0 / DT).round() as usize) {
        flora.step(&mut world);
    }
    (world, flora, faces)
}

/// The fine cubes the vine's specimen paints for the layer's face draws.
fn paint(world: &World, flora: &Flora) -> std::collections::BTreeMap<[i32; 3], (Face, Tone)> {
    let inputs: Vec<Input> = flora.view().cover.face_draws().map(|draw| Input { draw, parent: None, distance: 0, lip_root: false }).collect();
    let view = world.view();
    let solid = |p: [i32; 3]| p[1] >= 0 && p[2] >= 0 && view.material_at(i64::from(p[0]), p[1] as u32, p[2] as u32).is_solid();
    Wall::new(world.config(), inputs).cubes(&Look::default(), solid)
}

/// **The picture draws a bunch on every face where the sim holds one and nowhere else.** The
/// faces painting beads are exactly the sim's faces in fruit, and those are bunches; no face
/// off the bunches paints a bell or a bead. Distinguishes a picture that still hangs a spur on
/// every covered face (the grid Wrysk asked to lose), places bunches by its own rule rather
/// than the sim's, or drops a bunch the sim holds.
#[test]
fn the_picture_hangs_beads_exactly_on_the_sims_fruiting_bunches() {
    let (world, flora, faces) = fruiting_wall();
    let cover = &flora.view().cover;
    let in_fruit: BTreeSet<Face> = faces.iter().copied().filter(|&f| cover.face(f).expect("covered").spur == SpurPhase::Fruit).collect();
    let bunches: BTreeSet<Face> = faces.iter().copied().filter(|&f| cover.is_bunch(cover.slot(f).expect("covered"))).collect();
    assert!(!in_fruit.is_empty() && in_fruit.len() * 4 < faces.len(), "fixture: a few faces in fruit ({} of {})", in_fruit.len(), faces.len());
    assert!(in_fruit.is_subset(&bunches), "fixture: only bunches fruit");
    let cubes = paint(&world, &flora);
    let beads: BTreeSet<Face> = cubes.values().filter(|v| v.1 == Tone::Bead).map(|v| v.0).collect();
    let accents: BTreeSet<Face> = cubes.values().filter(|v| v.1.is_accent()).map(|v| v.0).collect();
    assert_eq!(beads, in_fruit, "beads hang on exactly the sim's fruiting faces");
    assert!(accents.is_subset(&bunches), "no bell or bead off the sim's bunches: {:?}", accents.difference(&bunches).collect::<Vec<_>>());
}

/// **A coarser level keeps the bunches about their size.** Over the whole wall, the volume
/// drawn in a bell's or bead's colour at the quarter and the half levels (cells drawn times
/// their volume in finest cells) is within a factor of two of the finest level's: neither the
/// chunky squares of every corner filling a coarse cell nor the bunches vanishing far off.
/// Measured over all the wall's bunches, so one bunch's luck against the grid does not decide
/// it. Distinguishes a coarse rule that inflates accents (the ball rule alone) or one that
/// drops them.
#[test]
fn coarser_levels_keep_the_bunches_about_their_size() {
    let (world, flora, _) = fruiting_wall();
    let cubes = paint(&world, &flora);
    let accent = |c: u16| c == Tone::Bell as u16 || c == Tone::Bead as u16;
    let lv = levels(cubes.iter().map(|(p, v)| (*p, v.1)));
    let volume: Vec<f64> = lv
        .iter()
        .enumerate()
        .map(|(level, l)| {
            let n = l.drawn.iter().zip(&l.grid.colour).filter(|&(&d, &c)| d && accent(c)).count();
            n as f64 * 8f64.powi(level as i32)
        })
        .collect();
    assert!(volume[0] > 0.0, "fixture: bunches drawn at the finest level");
    for level in 1..3 {
        let ratio = volume[level] / volume[0];
        assert!((0.5..=2.0).contains(&ratio), "level {level}: accent volume {} against the finest {} (x{ratio:.2})", volume[level], volume[0]);
    }
}
