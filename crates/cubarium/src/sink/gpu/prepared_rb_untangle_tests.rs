//! Independent packet laws; no device, renderer, timers or world stepping.
#![forbid(unsafe_code)]

use super::super::super::snapshot::{PackSnapshot, SnapshotCopier};
use super::*;
use proptest::{
    prelude::*,
    test_runner::{Config as PropConfig, RngSeed, TestRunner},
};

// Eight bricks, the last clipped: a one-brick upload really stays partial. With only
// two bricks write_upload promotes every edit to full, making an absorption test vacuous.
const DIMS: (u32, u32, u32) = (61, 8, 8);

fn world<const N: usize>(values: [u8; N]) -> Vec<VoxelTexel> {
    let (w, h, d) = DIMS;
    (0..w * h * d)
        .map(|i| {
            let value = values.get((i % w / 8) as usize).copied().unwrap_or(0);
            VoxelTexel([
                value,
                value.wrapping_mul(3),
                value.wrapping_add(5),
                value ^ 0x5a,
            ])
        })
        .collect()
}

fn packet(generation: u64, master: &[VoxelTexel], bricks: Option<&[u32]>) -> Box<Prepared> {
    let (w, h, d) = DIMS;
    let mut owed = BrickOwed::new(w, h, d);
    if let Some(bricks) = bricks {
        owed.taken(&Carried {
            full: true,
            bricks: Vec::new(),
        });
        for &b in bricks {
            owed.mark(b);
        }
    }
    let (mut voxels, mut carried) = (Vec::new(), Carried::default());
    write_upload(master, w, h, d, &owed, &mut voxels, &mut carried);
    if bricks.is_some() {
        assert!(!carried.full, "fixture must exercise partial absorption");
    }
    Box::new(Prepared::bare(generation, voxels, carried))
}

fn applied(front: &[VoxelTexel], p: &Prepared) -> Vec<VoxelTexel> {
    if p.carried.full {
        return p.voxels().to_vec();
    }
    let mut out = front.to_vec();
    let (w, h, d) = DIMS;
    apply_upload(p.voxels(), &p.carried, w, h, d, &mut out);
    out
}

#[test]
fn rb_skipped_snapshots_equal_the_latest_full_pack() {
    let strategy = prop::collection::vec((0u32..8, 1u8..240, any::<bool>(), 0u8..4), 2..25);
    let mut runner = TestRunner::new(PropConfig {
        cases: 48,
        rng_seed: RngSeed::Fixed(0x7262_756e_7461_6e67),
        failure_persistence: None,
        ..PropConfig::default()
    });
    runner
        .run(&strategy, |steps| {
            let h = Handover::default();
            h.reset(41, DIMS);
            let mut values = [0u8; 8];
            let mut front = world(values);
            let mut adopted = 0;
            for (i, &(brick, value, full, action)) in steps.iter().enumerate() {
                values[brick as usize] = value;
                let latest = world(values); // Independent full-volume reference, no delta code.
                let bricks = [brick];
                h.publish(packet(41, &latest, if full { None } else { Some(&bricks) }));
                if action != 0 {
                    let p = h
                        .take(41, adopted)
                        .expect("newest packet must name the held base");
                    prop_assert_eq!(p.base, adopted);
                    prop_assert_eq!(p.seq, i as u64 + 1);
                    if action == 1 {
                        h.give_back(p);
                    } else {
                        adopted = p.seq;
                        front = applied(&front, &p);
                        prop_assert!(front == latest, "an absorbed brick was lost at step {i}");
                    }
                }
            }
            if let Some(p) = h.take(41, adopted) {
                front = applied(&front, &p);
            }
            prop_assert!(
                front == world(values),
                "newest snapshot differs from full pack"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn rb_whole_and_give_back_survive_a_newer_publication() {
    // Whatever the slot hands out first (the returned packet, or a newer one that absorbed
    // it), adopting everything it hands out must reach the newest world, keep a whole volume
    // whole, and never apply a packet off its base.
    fn drain(h: &Handover, front: &mut Vec<VoxelTexel>, adopted: &mut u64, full: bool) {
        let mut first = true;
        while let Some(p) = h.take(9, *adopted) {
            assert_eq!(p.base, *adopted, "a packet was handed out off its base");
            assert!(p.seq > *adopted, "a packet went backwards");
            if full && first {
                assert!(p.carried.full, "an absorbed or returned whole volume must remain whole");
            }
            first = false;
            *front = applied(front, &p);
            *adopted = p.seq;
        }
    }
    for full in [false, true] {
        let h = Handover::default();
        h.reset(9, DIMS);
        h.publish(packet(
            9,
            &world([7, 0]),
            if full { None } else { Some(&[0]) },
        ));
        let refused = h.take(9, 0).unwrap();
        // Pack completes while the presenter discovers its staging ring is occupied.
        h.publish(packet(9, &world([7, 8]), Some(&[1])));
        h.give_back(refused);
        let (mut front, mut adopted) = (world([0, 0]), 0);
        let p = h
            .take(9, 0)
            .expect("the returned packet, or a newer one that absorbed it, must be handed out");
        let seq = p.seq;
        // Refused again with nothing newer published: it must be retriable as it was.
        h.give_back(p);
        let retry = h
            .take(9, 0)
            .expect("a refusal with no newer publication must be retriable");
        assert_eq!(retry.seq, seq, "a retried refusal came back as a different packet");
        h.give_back(retry);
        drain(&h, &mut front, &mut adopted, full);
        assert_eq!(adopted, 2, "the newest publication was never adopted");
        assert!(front == world([7, 8]), "give-back lost an update");
    }
}

#[test]
fn rb_exact_base_and_late_old_world_packets() {
    for newer_waiting in [false, true] {
        let h = Handover::default();
        h.reset(17, DIMS);
        h.publish(packet(17, &world([2, 0]), Some(&[0])));
        let old_in_flight = h.take(17, 0).unwrap();
        h.reset(18, DIMS);
        if newer_waiting {
            h.publish(packet(18, &world([3, 4]), None));
        }
        h.give_back(old_in_flight);
        if !newer_waiting {
            assert!(
                !h.waiting(),
                "late old-world give-back repopulated the reset slot"
            );
            h.publish(packet(18, &world([3, 4]), None));
        }
        h.publish(packet(17, &world([99, 99]), None));
        assert!(
            h.take(17, 0).is_none(),
            "old generation took the new world's packet"
        );
        assert!(h.take(18, 1).is_none(), "future base accepted");
        let first = h
            .take(18, 0)
            .expect("late old-world work replaced the new packet");
        assert_eq!((first.generation, first.seq, first.base), (18, 1, 0));
        assert!(applied(&world([0, 0]), &first) == world([3, 4]));
        h.publish(packet(18, &world([5, 4]), Some(&[0])));
        for wrong in [0, 2, u64::MAX] {
            assert!(
                h.take(18, wrong).is_none(),
                "packet applied on wrong base {wrong}"
            );
            assert!(h.waiting(), "base rejection consumed the packet");
        }
        let next = h.take(18, 1).expect("exact base refused");
        assert_eq!((next.seq, next.base), (2, 1));
    }
}

/// A real pack-side fixture; flat lighting keeps it strictly CPU-only.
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
        spare: Vec::new(),
        encoder: None,
        fed: false,
        held_lists: None,
        feed_now: f64::NEG_INFINITY,
    }
}

fn prepare(
    side: &mut PackSide,
    world: &cubarium_voxel::World,
    copies: &mut (SnapshotCopier, PackSnapshot),
) -> Box<Prepared> {
    use cubarium_voxel_fauna::{Fauna, FaunaConfig};
    use cubarium_voxel_flora::{Flora, FloraConfig};
    let (copier, snapshot) = copies;
    copier.fill(
        &world.view(),
        Flora::new(FloraConfig::default()).view(),
        Fauna::new(FaunaConfig::default()).view(),
        snapshot,
    );
    match side.prepare(snapshot, PrepCtx::default()) {
        Prep::Ready(p) => p,
        Prep::AwaitingLight => panic!("flat CPU fixture requested a lighting wait"),
    }
}

#[test]
fn rb_water_and_pore_wetness_do_not_make_mesh_work() {
    use cubarium_voxel::{Command, Config, Material, World};
    let c = Config {
        width: 32,
        height: 8,
        depth: 8,
        ..Config::default()
    };
    let mut world = World::empty(c.clone());
    let cap = c.materials.pore_capacity(Material::Soil) * c.voxel_volume();
    // SetMaterial absorbs the existing free water into the new soil's pores.
    world.apply(Command::AddWater {
        x: 4,
        y: 1,
        z: 2,
        volume_m3: cap,
    });
    world.apply(Command::SetMaterial {
        x: 4,
        y: 1,
        z: 2,
        material: Material::Soil,
    });
    let mut side = side(&c);
    let mut copies = (SnapshotCopier::new(1), PackSnapshot::default());
    // RB-UNTANGLE-4: the pack's classes are those the presenter's meshes were made from (the
    // texels at the split), built before its first pack moves them: the soil set before this
    // first (full) pack is a class change it meshes (chunk bricks), where it used to owe whole
    // meshes. Either way it is mesh work, never nothing.
    assert!(matches!(
        prepare(&mut side, &world, &mut copies).shape,
        CoreShape::Whole | CoreShape::Bricks(_)
    ), "the soil's class change made no mesh work");
    for (what, edit) in [
        (
            "water",
            Command::AddWater {
                x: 20,
                y: 2,
                z: 2,
                volume_m3: c.voxel_volume(),
            },
        ),
        (
            "pore wetness",
            Command::WithdrawPore {
                x: 4,
                y: 1,
                z: 2,
                volume_m3: cap,
            },
        ),
    ] {
        world.apply(edit);
        let p = prepare(&mut side, &world, &mut copies);
        assert!(
            !p.carried.full && !p.carried.bricks.is_empty(),
            "{what}: fixture changed no texels"
        );
        assert_eq!(p.shape, CoreShape::Nothing, "{what} reclassified shape");
        assert!(
            p.meshes().is_empty() && p.whole.is_none(),
            "{what} made meshes"
        );
    }
    world.apply(Command::SetMaterial {
        x: 15,
        y: 2,
        z: 2,
        material: Material::Rock,
    });
    let p = prepare(&mut side, &world, &mut copies);
    assert_eq!(
        p.shape,
        CoreShape::Bricks(vec![1]),
        "only the edited 8-cube brick changes class"
    );
    let chunks: Vec<_> = p.meshes().iter().map(|(c, _)| *c).collect();
    assert_eq!(
        chunks,
        vec![[0, 0, 0], [1, 0, 0]],
        "face neighbour's mesh was omitted or unrelated chunks meshed"
    );
    // Rock -> bedrock changes the terrain colour byte while preserving its mesh class.
    world.apply(Command::SetMaterial {
        x: 15,
        y: 2,
        z: 2,
        material: Material::Bedrock,
    });
    let colour = prepare(&mut side, &world, &mut copies);
    assert!(
        !colour.carried.full && !colour.carried.bricks.is_empty(),
        "colour fixture changed no texels"
    );
    assert_eq!(
        colour.shape,
        CoreShape::Nothing,
        "colour alone reclassified shape"
    );
    assert!(
        colour.meshes().is_empty() && colour.whole.is_none(),
        "colour alone made meshes"
    );
}
