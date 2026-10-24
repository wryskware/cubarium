//! Mechanism tests on small, hand-worked fixtures. Nothing here pins a look, a default or a
//! hash: every expectation comes from the inputs the test itself writes.
use super::stack::{Geo, stack_law, table_row_for};
use super::{StackRecipe, readouts};
use crate::{Config, Landform, Topology, World};

const EPS: f64 = 1e-9;

/// A round mass: storey heights 2, 1.5, 3 on a 2 m foot; the second steps back 2 m, the third
/// 3 m more. Sheer risers, no roll. Depth inside the footprint decides the height.
#[test]
fn storeys_stack_by_their_insets_and_a_negative_inset_lays_a_lip() {
    let storeys = [2.0, 1.5, 3.0];
    let insets = [0.0, 2.0, 3.0];
    let at = |sdf: f64| stack_law(sdf, 2.0, &storeys, &insets, 0.0, 0.0, None, 0.6, 0.5);
    assert_eq!(at(1.0).height, None, "outside the footprint the mass stands nowhere");
    assert!((at(-1.0).height.unwrap() - 4.0).abs() < EPS, "first storey only");
    assert!((at(-3.0).height.unwrap() - 5.5).abs() < EPS, "past the 2 m step-back");
    assert!((at(-6.0).height.unwrap() - 8.5).abs() < EPS, "past both step-backs");
    assert_eq!(at(-6.0).done, 3);
    assert!(at(-3.0).lip.is_none() && at(-1.0).lip.is_none());

    // The third storey's inset goes negative: it stands flush on the second (one sheer
    // face of 4.5 m) and lays a lip half a metre past that face, 0.5 m thick.
    let lipped = [0.0, 2.0, -0.5];
    let at = |sdf: f64| stack_law(sdf, 2.0, &storeys, &lipped, 0.0, 0.0, None, 0.6, 0.5);
    assert!((at(-3.0).height.unwrap() - 8.5).abs() < EPS);
    let under = at(-1.8);
    assert!((under.height.unwrap() - 4.0).abs() < EPS, "the lip hangs over the first tread");
    let lip = under.lip.expect("a lip within its reach");
    assert!((lip[1] - 8.5).abs() < EPS && (lip[0] - 8.0).abs() < EPS);
    assert!(at(-1.4).lip.is_none(), "beyond min(-inset, lip_m) the lip has ended");

    // A riser with a run rises over it: half way up at half the run (smoothstep).
    let run = stack_law(-0.25, 2.0, &[2.0], &[0.0], 0.5, 0.0, None, 0.0, 0.5);
    assert!((run.height.unwrap() - 3.0).abs() < EPS);
    assert_eq!(run.done, 0);
}

#[test]
fn a_ramp_grades_every_riser_centred_on_its_boundary_and_lays_no_lip() {
    let storeys = [2.0, 1.5];
    let insets = [0.0, -0.5];
    // Grade 0.5: a 2 m storey rises over 4 m, from 2 m outside its boundary to 2 m inside.
    let at = |sdf: f64| stack_law(sdf, 1.0, &storeys, &insets, 0.0, 0.0, Some(0.5), 0.6, 0.5);
    assert_eq!(at(2.5).height, None, "before the ramp starts");
    assert!((at(0.0).height.unwrap() - (1.0 + 1.0 + 0.75)).abs() < EPS, "half of each storey at their shared boundary");
    // A metre outside: a quarter of the first storey's run (0.5 m) and a sixth of the
    // second's (0.25 m).
    assert!((at(1.0).height.unwrap() - 1.75).abs() < EPS);
    assert!((at(-3.0).height.unwrap() - 4.5).abs() < EPS);
    assert!(at(0.2).lip.is_none());
}

#[test]
fn the_area_share_table_floods_the_share_and_keeps_to_its_range() {
    let v = 0.125;
    // A quarter of the columns stand at row 8, the rest at row 20 (surface = row * v).
    let ground: Vec<f64> = (0..400).map(|i| if i % 4 == 0 { 8.0 * v } else { 20.0 * v }).collect();
    let wide = [0.0, 10.0];
    // A fifth of the area: the low quarter floods with the table one row over it.
    assert_eq!(table_row_for(&ground, v, 0.2, wide), 9);
    // Exactly the low quarter still needs only that row.
    assert_eq!(table_row_for(&ground, v, 0.25, wide), 9);
    // More than the low quarter takes the high ground too.
    assert_eq!(table_row_for(&ground, v, 0.3, wide), 21);
    // The range wins over the share, both ways.
    assert_eq!(table_row_for(&ground, v, 0.3, [0.0, 2.0]), 16);
    assert_eq!(table_row_for(&ground, v, 0.2, [1.5, 10.0]), 12);
}

#[test]
fn readouts_count_flat_high_steep_and_wet_ground() {
    let wrap = cubarium_rules::wrap::Wrap::torus(8, 8);
    let v = 0.5;
    // Rows 0..4 at 1 m, rows 4..8 at 7 m: a cliff along both row boundaries (z wraps).
    let surface: Vec<f64> = (0..64).map(|i| if i / 8 < 4 { 1.0 } else { 7.0 }).collect();
    // Two separate wet patches in the low half: one of 3 columns, one single column.
    let mut wet = vec![false; 64];
    for i in [0, 1, 2, 13] {
        wet[i] = true;
    }
    let r = readouts(&surface, &wet, wrap, v, 2);
    assert!((r.above_6m - 0.5).abs() < EPS);
    assert!((r.flat - 0.5).abs() < EPS, "half the columns share the commonest height");
    // Central differences over 2 cells: the rows either side of each boundary are steep.
    assert!((r.cliff - 0.5).abs() < EPS);
    assert!((r.water - 4.0 / 64.0).abs() < EPS);
    assert_eq!(r.water_bodies, 1, "the single wet column is under the size floor");
}

/// A recipe at half the default's size, for a 32 m torus at 0.25 m.
fn small_recipe() -> StackRecipe {
    StackRecipe {
        cell_m: 32.0,
        table_m: 2.5,
        table_range_m: [0.5, 1.0],
        lake_radius_m: [7.0, 8.5],
        lake_warp_m: 1.5,
        lake_jitter_m: 1.5,
        lake_depth_m: 0.9,
        lake_deep_reach_m: 3.0,
        lowland_rise_m: 1.5,
        lowland_reach_m: 7.0,
        lowland_wavelength_m: 6.0,
        masses: 5,
        mass_distance_m: [10.5, 13.5],
        mass_radius_m: [5.5, 7.5],
        mass_warp_m: 1.5,
        mass_warp_wavelength_m: 8.0,
        storeys: [2, 3],
        storey_m: [1.0, 2.0],
        max_top_m: 9.0,
        inset_m: [0.6, 1.2],
        inset_swing_m: 1.0,
        inset_wavelength_m: 6.0,
        ramp_width_m: 1.5,
        spire_max_m: 10.0,
        arch_span_m: [3.0, 6.0],
        arch_window_m: 1.0,
        arch_width_m: 1.5,
        arch_widen_m: 0.5,
        hall_size_m: [1.5, 1.0, 2.0],
        hall_roof_m: 0.5,
        ..StackRecipe::default()
    }
}

fn small_config(seed: u64) -> Config {
    let mut s = crate::terrain_plan::Settings::default();
    s.stack = Some(small_recipe());
    s.random_translation = false;
    s.water.inventory_m = 2.75;
    Config {
        seed,
        width: 128,
        depth: 128,
        height: 64,
        voxel_m: 0.25,
        topology: Topology::Torus,
        landform: Landform::Planned(s),
        ..Config::default()
    }
}

/// The stack is sampled in the composition's own frame: moving the origin by whole voxels
/// rolls the whole field by that many columns, across both seams.
#[test]
fn the_stack_is_periodic_and_moves_with_its_origin() {
    let c = small_config(3);
    let r = small_recipe();
    let streams = crate::terrain_plan::Streams::default();
    let comp = super::compose::compose(&c, &r, &streams);
    let a = super::stack::build(&c, &r, &comp, [0.0, 0.0]);
    let (sx, sz) = (37usize, 91usize);
    let b = super::stack::build(&c, &r, &comp, [sx as f64 * c.voxel_m, sz as f64 * c.voxel_m]);
    let (w, d) = (c.width as usize, c.depth as usize);
    for z in 0..d {
        for x in 0..w {
            let moved = ((z + sz) % d) * w + (x + sx) % w;
            assert!((a.ground[z * w + x] - b.ground[moved]).abs() < 1e-6, "column ({x},{z})");
        }
    }
    // The roll carried the composition's own seams (local 0 / 32 m) into the interior of
    // `b` at columns 36|37 and 90|91, and the world's seams into the interior of `a`: the
    // field is one periodic function, so neither seam is special.
}

/// The ramp guarantee on a hand-built mass: sheer storeys on a round footprint are out of
/// reach at a half-metre climb, and the graded corridor joins the top to the ground.
#[test]
fn a_ramp_corridor_joins_a_sheer_mass_top_to_the_ground() {
    let (n, v) = (96usize, 0.125);
    let storeys = [1.75, 1.25, 2.0];
    let insets = [0.0, 1.0, 1.25];
    let centre = 48.0 * v;
    let heights = |ramp: bool| -> Vec<u32> {
        (0..n * n)
            .map(|i| {
                let (x, z) = ((i % n) as f64 + 0.5, (i / n) as f64 + 0.5);
                let (dx, dz) = (x * v - centre, z * v - centre);
                let sdf = dx.hypot(dz) - 4.5;
                let in_corr = ramp && dx > 0.0 && dz.abs() < 0.75;
                let law = stack_law(sdf, 0.5, &storeys, &insets, 0.0, 0.0, in_corr.then_some(0.75), 0.0, 0.5);
                (law.height.unwrap_or(0.5) / v).round() as u32
            })
            .collect()
    };
    let wrap = cubarium_rules::wrap::Wrap::torus(n as u32, n as u32);
    let climb = crate::walk::climb_voxels(0.5, v);
    let joined = |h: &[u32]| {
        let faces: Vec<(u32, u32, u32)> = (0..n * n).map(|i| ((i % n) as u32, h[i], (i / n) as u32)).collect();
        let ids = crate::walk::components_on(&faces, wrap, climb, &[]);
        let top = 48 * n + 48;
        ids[top] == ids[0]
    };
    let sheer = heights(false);
    assert!(sheer[48 * n + 48] as f64 * v > 5.0 - 1e-9);
    assert!(!joined(&sheer), "no step up a sheer stack");
    assert!(joined(&heights(true)), "the corridor is a walkable way up");
}

/// The whole pipeline on a 32 m torus: geometry passes its containment audit, every mass's
/// top tread is reachable, the walk gate holds both seams, and the founded world keeps its
/// table lake with a closed ledger.
#[test]
fn a_small_stacked_world_keeps_its_lake_routes_and_seams() {
    let c = small_config(1);
    let Landform::Planned(ref s) = c.landform else { unreachable!() };
    let plan = s.layout(&c);
    let made = crate::terrain_plan::prepare(&c, s, &plan).expect("prepared");
    let stack = made.report.stack.clone().expect("stack report");
    let routes = stack.mass_routes(&made.volume, 0.5);
    assert!(routes.iter().all(|&ok| ok), "every mass has a way up: {routes:?}");
    let walk = made.walk_routes(0.5);
    assert!(walk.iter().any(|r| r.round_x && r.seam_x && r.seam_z));
    assert!(stack.water_share > 0.0 && made.sites[0].capacity_m3 > 0.0);
    let datum = made.lake_datum_y;
    let mut world = World::new(c.clone());
    world.settle(3);
    assert!(crate::hydrate::lake(&world).visible_m2 > 0.0);
    assert!(world.view().total_residual().abs() < 1e-8);
    // The table is charged to the lake's surface, so the lake stands on the aquifer.
    assert!(world.aquifer_head_m() + c.voxel_m >= f64::from(datum - 1) * c.voxel_m);
    let geo = Geo::new(&c, [0.0, 0.0]);
    assert_eq!(geo.w, 128);
}
