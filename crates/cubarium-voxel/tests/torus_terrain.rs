//! WRAP-TERRAIN (`design/wrap-both-ways-plan-2026-10-23.md` §4, §5.1): terrain on a torus.
//!
//! - The walk gate on both seams ([`walk::around_the_torus`], [`walk::torus_routes`]) on
//!   CORE's fixture worlds, hand-built so the answer is known: flat ground goes round both
//!   ways; a cliff band all round `x` stops the `z` loop but not the gate; a cliff band on the
//!   seam row closes the `z` seam and the gate, and a ramp through it opens both again.
//! - The hollows rule on a torus: no fixed view, so a floor no ring camera could see is seen,
//!   and sky-connected void across the `z` seam is not isolated.
//! - Today's terrarium on a small torus: the `z` seam is no rougher than the inside, the walk
//!   gate passes, the spring reaches the lake, and the build is deterministic.
//!
//! Run once, in a debug build (the plan's §1.3 aliasing hazard: a `z = depth` that slips past
//! a removed check reads the next row up in release).

use cubarium_voxel::fixture;
use cubarium_voxel::{CellEdit, Config, Landform, Material, Terrarium, Topology, World, generate, hollows, terrarium, walk};

/// A one-voxel step at 0.25 m cells: a 0.25 m climb.
const STEP_M: f64 = 0.25;

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply_batch(&[CellEdit { x: i64::from(x), y, z, material: m }]);
}

/// A torus `w × 16 × d` of bedrock to row 3 with a band of rows `rows` raised to row 9 all
/// round `x`, a cliff of six voxels no 0.25 m step climbs.
fn banded(w: u32, d: u32, rows: std::ops::Range<u32>) -> World {
    fixture::terrain(fixture::torus(w, 16, d), |_, z| if rows.contains(&z) { 9 } else { 3 })
}

#[test]
fn flat_ground_on_a_torus_goes_round_both_ways_and_crosses_both_seams() {
    let world = fixture::flat(fixture::torus(12, 16, 10), 3);
    let routes = walk::torus_routes(&world, STEP_M);
    assert_eq!(routes.len(), 1, "one floor, one component: {routes:?}");
    let r = routes[0];
    assert_eq!(r.faces, 12 * 10);
    assert!(r.round_x && r.round_z && r.seam_x && r.seam_z, "{r:?}");
    assert!(walk::around_the_torus(&world, STEP_M));
    assert!(walk::around_the_ring(&world, STEP_M), "the gate asks a torus the torus question");
}

#[test]
fn a_cliff_band_round_x_stops_the_z_loop_but_both_seams_stay_routes() {
    // Rows 4 and 5 stand six voxels up: nobody walks over them in `z`, but the floor either
    // side is one floor across the `z` seam (rows 6..9, 0..3), which crosses both seams.
    let world = banded(12, 10, 4..6);
    let routes = walk::torus_routes(&world, STEP_M);
    let floor = routes[0];
    assert_eq!(floor.faces, 12 * 8, "{routes:?}");
    assert!(floor.round_x && !floor.round_z, "the band is a wall in z: {floor:?}");
    assert!(floor.seam_x && floor.seam_z, "{floor:?}");
    assert!(walk::around_the_torus(&world, STEP_M));
}

#[test]
fn a_cliff_band_on_the_seam_row_closes_the_z_seam_and_a_ramp_through_it_opens_it() {
    let (w, d) = (12u32, 10u32);
    let mut world = banded(w, d, d - 1..d);
    let floor = walk::torus_routes(&world, STEP_M)[0];
    assert!(floor.round_x && floor.seam_x && !floor.seam_z && !floor.round_z, "{floor:?}");
    assert!(!walk::around_the_torus(&world, STEP_M), "no step of the floor crosses the z seam");

    // A notch through the band at x = 5, down to the floor: a walker crosses the seam, and
    // goes round in z through it.
    for y in 4..=9 {
        set(&mut world, 5, y, d - 1, Material::Air);
    }
    let floor = walk::torus_routes(&world, STEP_M)[0];
    assert!(floor.seam_z && floor.round_z && floor.round_x, "{floor:?}");
    assert!(walk::around_the_torus(&world, STEP_M));
}

#[test]
fn the_ring_gate_is_unchanged_on_a_ring_fixture() {
    // The same banded world on a ring: the band at the back row is the strip's back, the
    // floor in front still goes round the ring.
    let (w, d) = (12u32, 10u32);
    let world = fixture::terrain(fixture::ring(w, 16, d), |_, z| if z == d - 1 { 9 } else { 3 });
    assert!(walk::around_the_ring(&world, STEP_M));
    let wall = fixture::terrain(fixture::ring(w, 16, d), |x, _| if x == 4 { 9 } else { 3 });
    assert!(!walk::around_the_ring(&wall, STEP_M), "a wall across the strip still closes the ring");
}

/// Rock to row 9 everywhere, with a roofed room at rows 4..=6 under row 0 of `z` and a shaft
/// up to the sky from the same room at the last row: the room is one void across the seam.
fn room_across_the_seam(topology: Topology) -> World {
    let (w, h, d) = (8u32, 14u32, 8u32);
    let mut world = fixture::flat(fixture::config(w, h, d, topology), 9);
    for x in 2..5 {
        for y in 4..=6 {
            set(&mut world, x, y, 0, Material::Air);
            set(&mut world, x, y, d - 1, Material::Air);
        }
    }
    // The shaft, at the last row only.
    for y in 7..=9 {
        set(&mut world, 3, y, d - 1, Material::Air);
    }
    world
}

#[test]
fn void_across_the_z_seam_reaches_the_sky_on_a_torus_and_is_cut_off_on_a_ring() {
    let ring = room_across_the_seam(Topology::Ring);
    let torus = room_across_the_seam(Topology::Torus);
    let c = ring.config().clone();
    let row0: Vec<usize> = (2..5).flat_map(|x| (4..=6).map(move |y| (x, y))).map(|(x, y)| c.index(x, y, 0)).collect();
    let isolated_ring = generate::isolated_voids(&ring);
    assert!(row0.iter().all(|i| isolated_ring.contains(i)), "on a ring the room at row 0 is sealed");
    let isolated_torus = generate::isolated_voids(&torus);
    assert!(isolated_torus.is_empty(), "on a torus it reaches the sky through the last row: {isolated_torus:?}");
}

#[test]
fn a_torus_has_no_fixed_view_so_every_floor_is_seen() {
    // A floor deep behind a tall front: a ring's 30° section through z = 0 cannot see it.
    let make = |topology| fixture::terrain(fixture::config(8, 20, 12, topology), |_, z| if z < 3 { 14 } else { 3 });
    let (ring, torus) = (make(Topology::Ring), make(Topology::Torus));
    assert!(!hollows::floor_is_visible(&ring, 4, 4, 8), "the ring's camera is hidden by the front");
    assert!(hollows::floor_is_visible(&torus, 4, 4, 8), "a torus has no camera to hide it from");
}

/// Today's terrarium (the desktop preset) on a small torus: 16 m round both ways, 12 m tall.
fn small_torus(seed: u64) -> (World, terrarium::Report) {
    let t = Terrarium::DESK;
    let config = Config {
        width: 128,
        height: 96,
        depth: 128,
        voxel_m: 0.125,
        topology: Topology::Torus,
        seed,
        landform: Landform::Terrarium(t),
        ..Config::default()
    };
    let (world, report) = World::new_reporting(config);
    (world, report.expect("a terrarium reports its build"))
}

#[test]
fn the_terrarium_on_a_small_torus_has_a_smooth_z_seam_a_walk_round_and_a_creek_to_the_lake() {
    for seed in 1u64..=8 {
        let (world, report) = small_torus(seed);
        let steps = terrarium::seam_steps(&world);
        assert!(steps.seam_z <= steps.inside_z, "seed {seed}: the z seam steps rougher than inside: {steps:?}");
        assert!(steps.rank_z > 0.0, "seed {seed}: the z seam is rougher than every inside line: {steps:?}");
        // The x seam is the ring's own, exactly periodic by construction; a designed feature
        // may run along it, so it is held to the line rank, not the pooled figure.
        assert!(steps.rank_x > 0.0, "seed {seed}: the x seam is rougher than every inside line: {steps:?}");
        assert!(walk::around_the_ring(&world, 0.5), "seed {seed}: no 0.5 m walk round x across both seams");
        assert!(report.river.len() > 1, "seed {seed}: no creek");
        assert!(terrarium::spring_reaches_lake(&world), "seed {seed}: the spring's water does not reach the lake: {:?}", terrarium::spring_rise_to_lake(&world));
    }
}

#[test]
fn the_scarp_stands_half_a_world_from_the_seam() {
    // The profile's back edge, the scarp, is a cliff between the array rows either side of
    // `scarp_row`: the column tops fall from the crest to the lowland there, for most `x`.
    let (world, _) = small_torus(1);
    let c = world.config().clone();
    let s = terrarium::scarp_row(&c);
    assert_eq!(s, c.depth / 2);
    let top = |x: u32, z: u32| world.view().surface_y(i64::from(x), z).unwrap_or(0) as i64;
    let falls = (0..c.width).filter(|&x| top(x, s - 1) - top(x, s) >= 8).count();
    assert!(falls * 2 > c.width as usize, "the scarp falls a metre or more in only {falls} of {} columns", c.width);
}
