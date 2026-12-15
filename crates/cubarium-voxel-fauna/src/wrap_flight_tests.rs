//! **WRAP-FAUNA (route half): flight and the near queries across the z seam**
//! (`design/wrap-both-ways-plan-2026-10-23.md` §2.5: "fliers treat the z ends as walls ... on a
//! torus they cross"; the near queries' wall cells, the seam cell partial). On WRAP-CORE's
//! fixture worlds; each case beside its ring twin, expectations from the geometry. Run in a
//! debug build (§1.3).

use super::*;
use cubarium_voxel::{Command as WorldCommand, Material, Topology, World, fixture};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site};

/// The ground's top row.
const G: u32 = 2;

fn flat(w: u32, h: u32, d: u32, topology: Topology) -> World {
    let config = cubarium_voxel::Config { soil_hold_deg: 0.0, ..fixture::config(w, h, d, topology) };
    let mut world = fixture::flat(config, G);
    world.step_with(1);
    world
}

/// A flyer's disc over the first row reaching across the front: blocked by a ring's wall, free
/// on a torus; its floor and the support under a point past the depth are row 0's on a torus.
#[test]
fn a_flyer_at_the_front_crosses_on_a_torus_and_meets_the_wall_on_a_ring() {
    let (w, h, d) = (16u32, 10u32, 12u32);
    for topology in [Topology::Torus, Topology::Ring] {
        let world = flat(w, h, d, topology);
        let view = world.view();
        let v = view.config.voxel_m;
        let torus = topology == Topology::Torus;
        let shape = Shape { r: 0.6 * v, h: v };
        let base = f64::from(G + 2) * v;
        assert_eq!(blocked(&view, shape, 4.5 * v, 0.2 * v, base), !torus, "{topology:?}: a disc over the front edge");
        assert!(!blocked(&view, shape, 4.5 * v, 3.5 * v, base), "{topology:?}: a disc inside");
        let past = f64::from(d) * v + 0.5 * v;
        let below = support_below(&view, 4.5 * v, past, base);
        assert_eq!(below, torus.then_some(Site { x: 4, y: G, z: 0 }), "{topology:?}: the support under a point past the back");
        let cols = disc_columns(&view, 4.5 * v, 0.2 * v, shape.r);
        if torus {
            let rows: Vec<u32> = cols.expect("a torus has no front").iter().map(|&(_, z)| z).collect();
            assert!(rows.contains(&(d - 1)) && rows.contains(&0), "{topology:?}: the disc's rows across the seam: {rows:?}");
        } else {
            assert!(cols.is_none(), "{topology:?}: the disc leaves the strip");
        }
    }
}

/// A flyer moving `+z` from the last row keeps going across the seam on a torus, its `z` back
/// on the world; on a ring it stops at the back wall.
#[test]
fn a_flyer_moving_across_the_back_wraps_on_a_torus() {
    let (w, h, d) = (16u32, 10u32, 12u32);
    for topology in [Topology::Torus, Topology::Ring] {
        let world = flat(w, h, d, topology);
        let view = world.view();
        let v = view.config.voxel_m;
        let flora = Flora::new(FloraConfig::default());
        let fv = flora.view();
        let shape = Shape { r: 0.3 * v, h: v };
        let base = f64::from(G + 2) * v;
        let mut pose = crate::Pose { x: 4.5 * v, z: f64::from(d) * v - 0.5 * v, heading_rad: 0.0, y_m: base };
        let moved = move_through_air(&view, &fv, shape, 4.0 * v, 0.0, &mut pose, 2.0 * v, 0.0);
        if topology == Topology::Torus {
            assert!(!moved.blocked, "the torus has no back wall");
            assert!((pose.z - 1.5 * v).abs() < 1e-9, "two voxels on, across the seam: z {}", pose.z);
        } else {
            assert!(moved.blocked, "the ring's back wall");
            assert!(pose.z < f64::from(d) * v, "still on the strip: z {}", pose.z);
        }
    }
}

/// A full-height wall across every column at row 10 of 40 parts a ring's air into rows `0..10`
/// and `11..40` (the larger the open air); on a torus the two meet across the seam, one air.
#[test]
fn the_open_air_joins_across_the_seam_on_a_torus() {
    let (w, h, d) = (8u32, 8u32, 40u32);
    for topology in [Topology::Torus, Topology::Ring] {
        let mut world = flat(w, h, d, topology);
        for x in 0..i64::from(w) {
            for y in G + 1..h {
                world.apply(WorldCommand::SetMaterial { x, y, z: 10, material: Material::Rock });
            }
        }
        world.step_with(1);
        let view = world.view();
        let air = OpenAir::build(&view, 2.0 * view.config.voxel_m);
        let (y, x) = (G + 1, 3);
        assert!(air.cell_is_open(x, y, 30), "{topology:?}: the larger side is the open air");
        assert_eq!(air.cell_is_open(x, y, 5), topology == Topology::Torus, "{topology:?}: rows 0..10 across the seam");
        assert!(!air.cell_is_open(x, y, 10), "{topology:?}: the wall");
    }
}

/// A covered wall face on the last row is the nearest from a point on the first row on a
/// torus (one voxel across the seam), found by the indexed search as by the scan; on a ring it
/// is the whole depth away and out of reach.
#[test]
fn the_nest_search_finds_a_wall_face_across_the_seam() {
    let (w, h, d) = (20u32, 10u32, 21u32);
    for topology in [Topology::Torus, Topology::Ring] {
        let mut world = flat(w, h, d, topology);
        let (px, pz) = (6u32, d - 1);
        for y in G + 1..=G + 4 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(px), y, z: pz, material: Material::Rock });
        }
        // The vine roots in soil beside the pillar.
        world.apply(WorldCommand::SetMaterial { x: i64::from(px + 1), y: G, z: pz, material: Material::Soil });
        world.step_with(1);
        let mut flora = Flora::new(FloraConfig::default());
        let id = flora.paint_vine(&world, Site { x: px + 1, y: G, z: pz }, 1.0).expect("fixture: a vine beside the pillar");
        // Grow over the pillar's sides a pass at a time (as GROW-TESTS' fixture does).
        for _ in 0..8 {
            let mut grew = false;
            for y in G + 1..=G + 4 {
                for dir in FaceDir::SIDES {
                    let f = Face::new(px, y, pz, dir);
                    if flora.view().cover.face(f).is_none() {
                        grew |= flora.cover_face(&world, id, f, 1.0);
                    }
                }
            }
            if !grew {
                break;
            }
        }
        let c = world.config();
        let v = c.voxel_m;
        let (qx, qz) = ((f64::from(px) + 0.5) * v, 0.5 * v);
        let (lo, hi) = (0.0, f64::from(h) * v);
        let reach = 2.0 * v;
        let fv = flora.view();
        let covered = fv.cover.iter().filter(|cf| cf.face.x == px && cf.face.z == pz && cf.face.dir != FaceDir::Down).count();
        assert!(covered > 0, "{topology:?}: fixture: the pillar's sides covered");
        let got = crate::near::nearest_wall_faces(c, &fv, qx, qz, lo, hi, reach, 64);
        let scan = crate::near::nearest_wall_faces_scan(c, &fv, qx, qz, lo, hi, reach, 64);
        assert_eq!(got, scan, "{topology:?}: the indexed search is the scan's");
        if topology == Topology::Torus {
            assert_eq!(got.len(), covered, "every covered side of the pillar, across the seam");
            for &(dist, f) in &got {
                assert!((dist - v).abs() < 1e-9, "one voxel across the seam: {dist} ({f:?})");
            }
        } else {
            assert!(got.is_empty(), "the ring's far row is out of reach: {got:?}");
        }
    }
}
