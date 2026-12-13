//! On the previous z lap the first chunk spans [-148, -132), entirely beyond
//! the sun's 128-cell reach. Its neighbour's back face at z = 31 - 148 = -117
//! can still shade the wall at z = 2. The trip costs 119 + 5.95 crossings.
//! Both casters sit in the fourth vertical chunk, in a block cut short in x and y.
use super::*;

#[test]
fn a_neighbours_shadow_crosses_the_seam_and_follows_its_edits() {
    let Some(gpu) = ray_gpu() else { return };
    let p = VoxelParams {
        width: 56, height: 52, depth: 148, raster_w: 56 * 4, wrap_z: true,
        // A bright, matte wall makes the shadow clear even at this very low sun.
        soil: [0.8; 3], sun: [0.0, 0.05, -1.0], reflect_cells: 64, ..params()
    };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    let mut rig = Rig { gpu, r, target, key: 0 };
    let len = (p.width * p.height * p.depth) as usize;
    let mut wall = Scene { cells: vec![VoxelTexel::default(); len], sky: vec![255; len] };
    for x in 40..56 {
        for y in 39..48 {
            put(&mut wall, &p, x, y, 2, Some(3));
        }
    }
    rig.load(&wall);
    let mut core = traced_core(&rig, &[FOUR_PLANT]);
    let view = CoreCamera::orthographic([48.0, 44.5, 2.0], 0.0, 15.0, 10.0).view(PIC);
    let look = CoreLook { haze: false, ..mesh(SunPath::HardwarePlantMarch) };
    let mut reference = rig.core();
    let walk = CoreLook { sun: SunPath::March, ..look };
    let _ = mesh_shot(&rig, &mut reference, &wall, &view, walk);
    let open = mesh_shot(&rig, &mut core, &wall, &view, look);
    assert!(core.hardware_sun_drawn());

    // Add both, move the right one within its chunk without changing the face
    // count, then remove and replace just that chunk's last and first faces.
    for (what, right, start) in [("added", Some(50), 43), ("moved", Some(53), 49), ("gone", None, 49), ("back", Some(50), 49)] {
        let mut scene = wall.clone();
        for centre in [Some(44), right].into_iter().flatten() {
            for x in centre - 1..=centre + 1 {
                for y in 49..52 {
                    put(&mut scene, &p, x, y, 30, Some(2));
                }
            }
        }
        rig.load(&scene);
        core.update_tiles(&rig.gpu, &[TileBox { x: start..55, z: 30..31 }]).unwrap();
        let shot = mesh_shot(&rig, &mut core, &scene, &view, look);
        assert!(core.hardware_sun_drawn(), "{what}: the frame did not trace");
        // The ordinary voxel march sees the same wall without using a BLAS.
        reference.update_tiles(&rig.gpu, &[TileBox { x: start..55, z: 30..31 }]).unwrap();
        let walked = mesh_shot(&rig, &mut reference, &scene, &view, walk);

        // Every ray from the middle wall cell reaches y = 49.95..50.95,
        // a full texel or more inside a caster if one exists at that x.
        for x in [44, 50, 53] {
            let shaded = x == 44 || right == Some(x);
            let mut seen = 0;
            for (i, &s) in open.surface.iter().enumerate() {
                if kind(s) != 1 || face(s) != 0 || s[0] != cell(x, 44, 2) {
                    continue;
                }
                assert_eq!(shot.surface[i][0], s[0], "{what}: lost the wall at x={x}");
                let light = |s: &Shot| (0..3).map(|c| i32::from(s.rgba[4 * i + c])).sum::<i32>();
                assert!(step(&shot.rgba, &walked.rgba, i) <= 1,
                    "{what}: x={x}, pixel {i}, open {}, march {}, traced {}", light(&open), light(&walked), light(&shot));
                let loss = light(&open) - light(&shot);
                // Ignore a few sRGB steps of rounding. Blocking direct sun on
                // this nearly sun-facing wall costs much more than that.
                assert!(if shaded { loss > 12 } else { loss.abs() <= 12 },
                    "{what}: x={x}, pixel {i}, expected shaded={shaded}, RGB sum fell by {loss}");
                seen += 1;
            }
            assert!(seen >= 10, "{what}: only {seen} wall pixels at x={x}");
        }
    }
    rig.no_errors();
}
