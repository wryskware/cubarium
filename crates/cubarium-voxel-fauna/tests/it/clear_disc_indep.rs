//! Always do ground lift then headroom; never infer clearance from an empty band.
use cubarium_voxel::{Config, Material, Topology, VoxelView, World};
use cubarium_voxel_fauna::{Body, StepLimits, disc_clear_on_face};
use cubarium_voxel_flora::Site;

const V: f64 = 0.25;

fn body(radius: f64, room: u32) -> Body {
    Body {
        length_m: radius * 2.0,
        width_m: radius * 2.0,
        height_m: f64::from(room) * V,
        eye_m: 0.0,
        mouth_floor_m: 0.0,
        mouth_ceiling_m: 0.0,
        contact_m: 0.0,
        mouth_reach_m: 0.0,
    }
}

fn fixture(topology: Topology, floor: u32, solids: &[(u32, u32, u32, Material)]) -> World {
    let c = Config {
        width: 5,
        depth: 5,
        height: floor + 12,
        voxel_m: V,
        topology,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for x in 0..c.width {
        for z in 0..c.depth {
            cells[c.index(i64::from(x), floor, z)] = Material::Rock;
        }
    }
    for &(x, y, z, m) in solids {
        cells[c.index(i64::from(x), y, z)] = m;
    }
    World::from_terrain(c, cells).unwrap()
}

// Public column queries implement the original two passes. Radius membership is
// evaluated separately, with a strict circle/square intersection at tangency.
fn full(view: &VoxelView<'_>, face: Site, radius: f64, room: u32, step: StepLimits) -> (bool, u32) {
    let (cx, cz) = ((f64::from(face.x) + 0.5) * V, (f64::from(face.z) + 0.5) * V);
    let mut columns = Vec::new();
    for x in ((cx - radius) / V).floor() as i64..=((cx + radius) / V).floor() as i64 {
        for z in ((cz - radius) / V).floor() as i64..=((cz + radius) / V).floor() as i64 {
            let Some(wz) = view.config.wrap().z(z) else {
                continue;
            };
            let dx = (x as f64 * V - cx).max(0.0).max(cx - (x + 1) as f64 * V);
            let dz = (z as f64 * V - cz).max(0.0).max(cz - (z + 1) as f64 * V);
            if dx * dx + dz * dz < radius * radius {
                columns.push((x, wz));
            }
        }
    }
    let ground = columns
        .iter()
        .filter_map(|&(x, z)| view.nearest_support(x, z, face.y, step.down, step.up))
        .fold(face.y, u32::max);
    (
        room == 0
            || columns
                .iter()
                .all(|&(x, z)| !view.solid_in(x, z, ground + 1, ground + room)),
        ground,
    )
}

#[test]
fn clear_disc_boundaries_equal_full_check_for_every_small_fixture_pose() {
    let mut counts = [0usize; 3];
    for topology in [Topology::Ring, Topology::Torus] {
        for floor in [3, 125, 127, 128] {
            for (up, room) in [(0, 4), (1, 4), (4, 1), (4, 3)] {
                // The last case is crucial: exact-step support lifts the body into a
                // roof beyond the shortcut band; merely seeing the step is insufficient.
                let patterns = [
                    vec![],
                    vec![(2, floor + up, 2, Material::Rock)],
                    vec![(2, floor + up + 1, 2, Material::Rock)],
                    vec![(2, floor + room, 2, Material::Rock)],
                    vec![(2, floor + room + 1, 2, Material::Rock)],
                    vec![(3, floor + room, 2, Material::Rock)],
                    vec![(2, floor + room, 2, Material::Door)],
                    vec![
                        (3, floor, 2, Material::Air),
                        (3, floor + up, 2, Material::Rock),
                        (2, floor + up + room, 2, Material::Rock),
                    ],
                    vec![
                        (2, floor, 2, Material::Air),
                        (2, floor - 1, 2, Material::Rock),
                    ],
                ];
                for (pattern, solids) in patterns.iter().enumerate() {
                    let world = fixture(topology, floor, solids);
                    for (open, view) in [(false, world.view()), (true, world.view().doors_open())] {
                        for radius in [0.1, 0.125, 0.126, 0.4] {
                            let b = body(radius, room);
                            for x in 0..5 {
                                for z in 0..5 {
                                    for y in floor - 1..=floor + 1 {
                                        let face = Site { x, y, z };
                                        let step = StepLimits { up, down: 2 };
                                        let (want, ground) = full(&view, face, radius, room, step);
                                        let got = disc_clear_on_face(&view, &b, face, step);
                                        assert_eq!(
                                            got, want,
                                            "{topology:?} floor={floor} pattern={pattern} open={open} face={face:?} radius={radius} up={up} room={room} ground={ground}"
                                        );
                                        counts[usize::from(want)] += 1;
                                        counts[2] += usize::from(ground > y);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        counts.iter().all(|&n| n > 0),
        "fixture exercises blocked, clear and lifted poses: {counts:?}"
    );
}

#[test]
fn clear_disc_exact_step_lift_headroom_and_door_have_explicit_witnesses() {
    for floor in [3, 127, 128] {
        let face = Site {
            x: 2,
            y: floor,
            z: 2,
        };
        let step = StepLimits { up: 4, down: 2 };
        let lifted = fixture(
            Topology::Ring,
            floor,
            &[
                (3, floor, 2, Material::Air),
                (3, floor + 4, 2, Material::Rock),
                (2, floor + 5, 2, Material::Rock),
            ],
        );
        assert_eq!(full(&lifted.view(), face, 0.4, 1, step), (false, floor + 4));
        assert!(
            !disc_clear_on_face(&lifted.view(), &body(0.4, 1), face, step),
            "exact step must lift into the roof"
        );
        for material in [Material::Rock, Material::Door] {
            let w = fixture(Topology::Ring, floor, &[(3, floor + 4, 2, material)]);
            let small_step = StepLimits { up: 1, down: 2 };
            assert!(
                !disc_clear_on_face(&w.view(), &body(0.4, 4), face, small_step),
                "exact headroom, {material:?}"
            );
            if material == Material::Door {
                assert!(disc_clear_on_face(
                    &w.view().doors_open(),
                    &body(0.4, 4),
                    face,
                    small_step
                ));
            }
            assert!(
                disc_clear_on_face(&w.view(), &body(0.125, 4), face, small_step),
                "a tangent edge is clear"
            );
            assert!(
                !disc_clear_on_face(&w.view(), &body(0.126, 4), face, small_step),
                "just inside the disc blocks"
            );
        }
    }
}
