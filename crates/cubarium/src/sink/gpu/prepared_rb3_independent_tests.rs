//! Independent, CPU-only laws for packet absorption, seam batches and typed packing.
#![forbid(unsafe_code)]
use super::*;
use crate::sink::gpu::voxel::snapshot::SnapshotCopier;
use cubarium_gpu::wgpu_backend::mesh_core::MeshPrep;
use proptest::{
    prelude::*,
    test_runner::{Config as PropConfig, RngSeed, TestRunner},
};

fn runner() -> TestRunner {
    TestRunner::new(PropConfig {
        cases: 12,
        rng_seed: RngSeed::Fixed(0x7262_3301),
        failure_persistence: None,
        ..PropConfig::default()
    })
}

fn pack(master: &[VoxelTexel], dims: (u32, u32, u32), brick: Option<u32>) -> Box<Prepared> {
    let mut owed = BrickOwed::new(dims.0, dims.1, dims.2);
    if let Some(b) = brick {
        owed.taken(&Carried {
            full: true,
            bricks: vec![],
        });
        owed.mark(b);
    }
    let (mut bytes, mut carried) = (vec![], Carried::default());
    write_upload(
        master,
        dims.0,
        dims.1,
        dims.2,
        &owed,
        &mut bytes,
        &mut carried,
    );
    Box::new(Prepared::bare(7, bytes, carried))
}

#[test]
fn rb3_cpu_absorption_preserves_newest_texels_and_classes() {
    runner()
        .run(&prop::collection::vec(0u8..16, 2..6), |extra| {
            let dims = (32, 16, 16); // Sixteen bricks; five distinct edits exceed a quarter.
            let mut cells = vec![VoxelTexel::default(); (dims.0 * dims.1 * dims.2) as usize];
            let mut mesh = MeshPrep::new([32, 16, 16], false, bytemuck::cast_slice(&cells));
            let h = Handover::default();
            h.reset(7, dims);
            let mut first = pack(&cells, dims, None);
            first.set_shape(CoreShape::Whole, vec![]);
            first.set_whole(mesh.whole());
            h.publish_with(first, &cells);
            for b in [0u8, 1, 2, 3, 4].into_iter().chain(extra) {
                let b = u32::from(b);
                let cell = [(b % 4) * 8 + 1, ((b / 4) % 2) * 8 + 1, (b / 8) * 8 + 1];
                let i = ((cell[2] * 16 + cell[1]) * 32 + cell[0]) as usize;
                cells[i].0[0] = if cells[i].0[0] == 0 { 2 } else { 0 };
                let changed = mesh.update(
                    bytemuck::cast_slice(&cells),
                    &[(cell.map(|v| v / 8 * 8), [8; 3])],
                );
                let mut p = pack(&cells, dims, Some(b));
                p.set_shape(CoreShape::Bricks(vec![b]), changed);
                h.publish_with(p, &cells);
            }
            let mut p = h.take(7, 0).expect("merged packet on the original base");
            prop_assert!(p.carried.full);
            prop_assert!(
                p.voxels() == cells.as_slice(),
                "absorbed texels lost a newer edit"
            );
            prop_assert!(
                p.stage == cells,
                "the staging copy differs from the newest world"
            );
            let mut pending = PendingMeshes::default();
            pending.set_grid(dims, false);
            pending.merge(
                &p.shape,
                p.whole.take(),
                std::mem::take(&mut p.meshes),
                true,
            );
            pending.add_bricks(&p.after_whole);
            let mut classes = pending
                .batch(INSTALL_QUADS, dims, false)
                .whole
                .expect("the older whole survives")
                .classes;
            // No new packets: every remaining class batch drains from the same newest cells.
            while pending.pending() {
                let b = pending.batch(INSTALL_QUADS, dims, false);
                classes.reload(bytemuck::cast_slice(&cells), Some(&b.boxes));
            }
            prop_assert!(
                classes == Solid::from_cells([32, 16, 16], bytemuck::cast_slice(&cells)),
                "absorbed whole kept older classes"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn rb3_cpu_touching_chunks_share_a_visibility_batch() {
    runner()
        .run(&(1usize..5, 1usize..5), |(a, b)| {
            let dims = (96, 48, 64);
            // Ordinary x/y/z faces, x ring seam, and z torus seam.
            for (left, right, torus) in [
                ([1, 1, 1], [2, 1, 1], false),
                ([1, 0, 1], [1, 1, 1], false),
                ([1, 1, 1], [1, 1, 2], false),
                ([0, 1, 1], [5, 1, 1], false),
                ([1, 1, 0], [1, 1, 3], true),
            ] {
                let mut pending = PendingMeshes::default();
                pending.set_grid(dims, torus);
                // Separate packets exercise joining pending groups as well as classification.
                pending.merge(&CoreShape::Nothing, None, vec![(left, quads(1, a))], true);
                pending.merge(&CoreShape::Nothing, None, vec![(right, quads(2, b))], true);
                let batch = pending.batch(a.max(b) as u64, dims, false);
                let got = match batch.staged {
                    Some(g) => g,
                    None => batch.meshes,
                };
                prop_assert_eq!(
                    got.len(),
                    2,
                    "a face or seam neighbour landed a frame later"
                );
                prop_assert!(
                    got.iter().any(|(c, _)| *c == left) && got.iter().any(|(c, _)| *c == right)
                );
                prop_assert!(!pending.pending(), "one side of a seam was stranded");
            }
            Ok(())
        })
        .unwrap();
}

fn side(c: &cubarium_voxel::Config) -> PackSide {
    let cfg = VoxelConfig {
        textures: false,
        vine_tiles: false,
        lighting: crate::voxel::Lighting::Flat,
        sim: cubarium_session::SimParams {
            world: c.clone(),
            ..Default::default()
        },
        ..VoxelConfig::default()
    };
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, c).unwrap();
    let params = params_of(&cfg, proj, false);
    let textures = load_textures(&cfg, None, &params);
    PackSide {
        packer: Packer::new(
            &params,
            None,
            false,
            SpeciesFaces::of(&textures),
            Emission::of(&cfg),
        ),
        mirror: Mirror::default(),
        params,
        tops: Default::default(),
        awaiting_light: false,
        owed: BrickOwed::new(c.width, c.height, c.depth),
        sent: [0; SLOW_PLANES],
        mesh: None,
        plant_list: false,
        figures: false,
        weather_preview: false,
        force_rain: false,
        generation: 1,
        prepared: 0,
        whole_done: 0,
        spare: vec![],
        encoder: None,
        fed: false,
        held_lists: None,
        feed_now: f64::NEG_INFINITY,
    }
}

fn prepare(
    side: &mut PackSide,
    world: &cubarium_voxel::World,
    copier: &mut SnapshotCopier,
) -> Box<Prepared> {
    let mut snap = PackSnapshot::default();
    let flora = cubarium_voxel_flora::Flora::new(Default::default());
    let fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
    match side.prepare(&mut snap, PrepCtx::default()) {
        Prep::Ready(p) => p,
        Prep::AwaitingLight => panic!("flat CPU fixture requested lighting"),
    }
}

#[test]
fn rb3_cpu_dense_typed_packets_do_only_their_mesh_work() {
    use cubarium_voxel::{Command, Config, Material, World};
    let c = Config {
        width: 48,
        height: 16,
        depth: 16,
        ..Config::default()
    };
    for kind in ["water", "wetness", "colour", "terrain"] {
        let mut world = World::empty(c.clone());
        let cap = c.materials.pore_capacity(Material::Soil) * c.voxel_volume();
        for z in 0..c.depth {
            for x in 0..c.width {
                if kind == "wetness" {
                    world.apply(Command::AddWater {
                        x: i64::from(x),
                        y: 1,
                        z,
                        volume_m3: cap,
                    });
                }
                world.apply(Command::SetMaterial {
                    x: i64::from(x),
                    y: 1,
                    z,
                    material: if kind == "wetness" {
                        Material::Soil
                    } else {
                        Material::Rock
                    },
                });
            }
        }
        let mut side = side(&c);
        let mut copier = SnapshotCopier::new(1);
        prepare(&mut side, &world, &mut copier);
        for z in 0..c.depth {
            for x in 0..c.width {
                let edit = match kind {
                    "wetness" => Command::WithdrawPore {
                        x: i64::from(x),
                        y: 1,
                        z,
                        volume_m3: cap,
                    },
                    "colour" => Command::SetMaterial {
                        x: i64::from(x),
                        y: 1,
                        z,
                        material: Material::Bedrock,
                    },
                    _ => Command::AddWater {
                        x: i64::from(x),
                        y: 2,
                        z,
                        volume_m3: c.voxel_volume(),
                    },
                };
                world.apply(edit);
            }
        }
        if kind == "terrain" {
            world.apply(Command::SetMaterial {
                x: 15,
                y: 1,
                z: 5,
                material: Material::Air,
            });
        }
        let p = prepare(&mut side, &world, &mut copier);
        assert!(
            p.carried.full,
            "{kind}: fixture must exercise a dense whole-volume packet"
        );
        assert!(
            p.whole.is_none(),
            "{kind}: an unsolicited whole-world mesh was made"
        );
        let chunks: Vec<_> = p.meshes().iter().map(|(c, _)| *c).collect();
        if kind == "terrain" {
            assert_eq!(
                chunks,
                vec![[0, 0, 0], [1, 0, 0]],
                "dense terrain must mesh exactly the dig and its face neighbour"
            );
        } else {
            assert!(
                chunks.is_empty() && p.shape == CoreShape::Nothing,
                "{kind}: a nonshape packet made mesh work"
            );
        }
    }
}

#[test]
fn rb3_cpu_density_promotion_keeps_all_absorbed_bricks() {
    runner()
        .run(&prop::collection::vec(1u8..=250, 7..10), |values| {
            let dims = (32, 16, 16);
            let mut cells = vec![VoxelTexel::default(); (dims.0 * dims.1 * dims.2) as usize];
            let h = Handover::default();
            h.reset(7, dims);
            let total_bricks = 16;
            let promotion = (1..=total_bricks)
                .find(|&n| cubarium_gpu::voxel::bricks_go_whole(n, total_bricks, cells.len()))
                .unwrap();
            for (b, value) in values.into_iter().enumerate() {
                let cell = [(b % 4) * 8 + 1, ((b / 4) % 2) * 8 + 1, (b / 8) * 8 + 1];
                cells[(cell[2] * 16 + cell[1]) * 32 + cell[0]] = VoxelTexel([value, value, 0, 0]);
                h.publish_with(pack(&cells, dims, Some(b as u32)), &cells);
                if b == 1 {
                    let returned = h.take(7, 0).unwrap();
                    prop_assert!(!returned.carried.full);
                    h.give_back(returned);
                }
            }
            let p = h.take(7, 0).unwrap();
            prop_assert!(p.absorbed as usize + 1 >= promotion);
            prop_assert!(
                p.carried.full,
                "absorbed bricks past the exposed density threshold stayed incremental"
            );
            prop_assert!(
                p.voxels() == cells.as_slice(),
                "density promotion lost an absorbed brick"
            );
            prop_assert!(
                p.stage == cells,
                "density promotion left an older staging copy"
            );
            Ok(())
        })
        .unwrap();
}
