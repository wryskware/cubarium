//! Small debug seam checks for WRAP-FAUNA-PORT. Route splice and flight live in the route half.
use crate::{Body, Pose, StepLimits};
use cubarium_voxel::{fixture, Command, Material, Wrap};

fn body() -> Body {
    Body { length_m: 0.1, width_m: 0.04, height_m: 0.1, eye_m: 0.08,
        mouth_floor_m: 0.0, mouth_ceiling_m: 0.1, contact_m: 0.05, mouth_reach_m: 0.06 }
}

#[test]
fn walking_crosses_z_and_the_corner_without_losing_distance() {
    let world = fixture::flat(fixture::torus(8, 8, 8), 1);
    let view = world.view();
    let wrap = view.config.wrap_m();
    let mut manifest = crate::Manifest::loftstrider();
    manifest.cruise_m_per_s = 1.0;
    for heading in [0.0, std::f64::consts::FRAC_PI_4] {
        let mut p = Pose { x: 1.999, z: 1.999, heading_rad: heading, y_m: 0.5 };
        let from = (p.x, p.z);
        let mut y = 1;
        let motion = crate::body::resolve_motion(&view, &mut p, &mut y, &manifest, &body(),
            0.0, StepLimits::default(), 0.0, crate::Actions { forward: 1.0, ..Default::default() });
        let expected = wrap.canon(from.0 + heading.sin() * cubarium_voxel::DT,
            from.1 + heading.cos() * cubarium_voxel::DT).unwrap();
        assert!((p.x - expected.0).abs() < 1e-12);
        assert!((p.z - expected.1).abs() < 1e-12);
        assert!((motion.delivered_forward - cubarium_voxel::DT).abs() < 1e-12);
        assert!(!motion.blocked);
        assert_eq!(y, 1);
    }
}

#[test]
fn seam_collision_reads_the_canonical_cell_without_aliasing_y() {
    let mut world = fixture::flat(fixture::torus(8, 8, 8), 1);
    world.apply(Command::SetMaterial { x: 3, y: 2, z: 0, material: Material::Rock });
    assert_eq!(crate::body::motor_walk(&world.view(), (0.875, 1.95), (0.875, 2.10),
        1, body().footprint_radius(), 0.0, 1, StepLimits::default(), Default::default()), None);
    let clear = fixture::flat(fixture::torus(8, 8, 8), 1);
    assert_eq!(crate::body::motor_walk(&clear.view(), (0.875, 1.95), (0.875, 2.10),
        1, body().footprint_radius(), 0.0, 1, StepLimits::default(), Default::default()), Some(1));
}

#[test]
fn poses_and_mouth_columns_wrap_both_axes() {
    let world = fixture::flat(fixture::torus(8, 8, 8), 1);
    let p = Pose { x: 1.999, z: 1.999, heading_rad: std::f64::consts::FRAC_PI_4, y_m: 0.5 };
    let cols = crate::body::mouth_columns(&world.view(), &p, &body());
    assert!(cols.iter().any(|&(x, z)| x == 0 && z == 0));
    let beyond = Pose { z: -0.01, ..p };
    assert_eq!(beyond.column_in(0.25, Wrap::torus(8, 8)), Some((7, 7)));
    assert_eq!(beyond.column(0.25, 8), None);
    assert!(crate::body::disc_covers_in(7, 7, 2, 4.0, Wrap::torus(8, 8), 0, 0));
    assert!(!crate::body::disc_covers(7, 7, 2, 4.0, 8, 8, 0, 0));
}

struct Empty;
impl crate::senses::CellOccupancy for Empty {
    fn other_body(&self, _: usize, _: u64) -> bool { false }
    fn environment(&self, _: usize) -> Option<crate::senses::Fine> { None }
    fn pool_top(&self, _: usize) -> Option<f64> { None }
}

#[test]
fn a_sight_ray_reads_through_the_z_seam_and_is_translation_invariant() {
    let mut world = fixture::flat(fixture::torus(8, 8, 8), 1);
    world.apply(Command::SetMaterial { x: 3, y: 3, z: 0, material: Material::Rock });
    let origin = (0.875, 0.875, 1.875);
    let hit = crate::senses::ray_first_hit_cell(&world.view(), &Empty, 0, origin, (0.0, 0.0, 1.0), 0.5).unwrap();
    assert_eq!(hit.2, world.config().index(3, 3, 0));
    assert!((hit.0 - 0.125).abs() < 1e-12);
    let rolled = fixture::rolled(&world, 2, 3);
    let shifted = (origin.0 + 0.5, origin.1, (origin.2 + 0.75) % 2.0);
    let twin = crate::senses::ray_first_hit_cell(&rolled.view(), &Empty, 0, shifted, (0.0, 0.0, 1.0), 0.5).unwrap();
    assert_eq!(hit.0, twin.0);
    assert_eq!(fixture::rolled_index(world.config(), hit.2, 2, 3), twin.2);
}

#[test]
fn pursuit_bearing_uses_the_short_z_delta() {
    let wrap = fixture::torus(8, 8, 8).wrap_m();
    let frame = crate::observe_v3::Frame { x: 0.875, z: 1.875, heading: 0.0, wrap, tick: 0 };
    let (sin, cos, distance) = frame.toward(0.875, 0.125);
    assert_eq!((sin, cos, distance), (0.0, 1.0, 0.25));
    let rolled = crate::observe_v3::Frame { x: 1.375, z: 0.625, ..frame };
    assert_eq!(frame.toward(0.875, 0.125), rolled.toward(1.375, 0.875));
    let t = crate::Tactics::default();
    let velocity = crate::pack::tactics::encircle_velocity((frame.x, frame.z), (0.875, 0.125), &[], 0.1, 1.0, &t, 1.0, wrap);
    assert!(velocity.1 > 0.0);
    assert_eq!(velocity, crate::pack::tactics::encircle_velocity((1.375, 0.625), (1.375, 0.875), &[], 0.1, 1.0, &t, 1.0, wrap));
}
