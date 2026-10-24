//! Mechanism tests on small, hand-worked fixtures. Nothing here pins a look, a default or a
//! hash: every expectation comes from the inputs the test itself writes.
use super::compose::Joints;
use super::stack::{Field, Geo, K, RampPlan, stack_law, table_row_for};
use super::{StackRecipe, readouts};
use crate::{Config, Landform, Topology, World};

const EPS: f64 = 1e-9;

/// A round mass: storey heights 2, 1.5, 3 on a 2 m foot; the second steps back 2 m, the third
/// 3 m more. Sheer risers. Depth inside the footprint decides the height.
#[test]
fn storeys_stack_by_their_insets_and_a_negative_inset_lays_a_lip() {
    let storeys = [2.0, 1.5, 3.0];
    let insets = [0.0, 2.0, 3.0];
    let at = |sdf: f64| stack_law(sdf, 2.0, &storeys, &insets, 0.0, 0.6, 0.5);
    assert_eq!(at(1.0).height, None, "outside the footprint the mass stands nowhere");
    assert!((at(-1.0).height.unwrap() - 4.0).abs() < EPS, "first storey only");
    assert!((at(-3.0).height.unwrap() - 5.5).abs() < EPS, "past the 2 m step-back");
    assert!((at(-6.0).height.unwrap() - 8.5).abs() < EPS, "past both step-backs");
    assert_eq!(at(-6.0).done, 3);
    assert!(at(-3.0).lip.is_none() && at(-1.0).lip.is_none());

    // The third storey's inset goes negative: it stands flush on the second (one sheer
    // face of 4.5 m) and lays a lip half a metre past that face, 0.5 m thick.
    let lipped = [0.0, 2.0, -0.5];
    let at = |sdf: f64| stack_law(sdf, 2.0, &storeys, &lipped, 0.0, 0.6, 0.5);
    assert!((at(-3.0).height.unwrap() - 8.5).abs() < EPS);
    let under = at(-1.8);
    assert!((under.height.unwrap() - 4.0).abs() < EPS, "the lip hangs over the first tread");
    let lip = under.lip.expect("a lip within its reach");
    assert!((lip[1] - 8.5).abs() < EPS && (lip[0] - 8.0).abs() < EPS);
    assert!(at(-1.4).lip.is_none(), "beyond min(-inset, lip_m) the lip has ended");

    // A riser with a run rises over it: half way up at half the run (smoothstep).
    let run = stack_law(-0.25, 2.0, &[2.0], &[0.0], 0.5, 0.0, 0.5);
    assert!((run.height.unwrap() - 3.0).abs() < EPS);
    assert_eq!(run.done, 0);
}

/// Walk a ramp plan from its start: it never climbs, never drops faster than its steepest
/// grade, and starts level at the top. Returns the heights every eighth of a metre.
fn walk_plan(r: &StackRecipe, plan: &RampPlan, to: f64) -> Vec<f64> {
    let hs: Vec<f64> = (0..=(to / 0.125) as usize).map(|k| plan.height(r, k as f64 * 0.125)).collect();
    assert!((hs[0] - plan.top_m).abs() < EPS && (plan.height(r, r.ramp_top_m) - plan.top_m).abs() < EPS);
    for w in hs.windows(2) {
        assert!(w[1] <= w[0] + EPS, "a ramp never climbs on its way down");
        assert!(w[0] - w[1] <= r.ramp_grade_max * 0.125 + EPS, "no step steeper than ramp_grade_max");
    }
    hs
}

/// A ramp in two flights, tower top (10 m) to plinth top (6 m) to ground (2 m), with both
/// grades and distances worked by hand.
#[test]
fn a_two_flight_ramp_lands_on_the_plinth_and_reaches_the_ground_by_its_edge() {
    let r = StackRecipe { ramp_grade: 1.0, ramp_grade_max: 3.0, ramp_top_m: 1.0, ..StackRecipe::default() };
    // Room for both flights at grade 1: the first runs 1 m level then 4 m down (lands at 5 m,
    // inside the tower's 6 m edge); the second leaves 4 m before the plinth's 12 m edge.
    let (back, plan) = RampPlan::new(&r, 10.0, 6.0, 2.0, 6.0, 12.0, 2.0);
    assert_eq!(back, 0.0, "with room the start stays at the tower's centre");
    assert!((plan.upper - 1.0).abs() < EPS && (plan.lower - 1.0).abs() < EPS);
    let hs = walk_plan(&r, &plan, 14.0);
    let at = |t: f64| hs[(t / 0.125).round() as usize];
    assert!((at(3.0) - 8.0).abs() < EPS);
    assert!((at(5.0) - 6.0).abs() < EPS && (at(8.0) - 6.0).abs() < EPS, "level along the landing");
    assert!((at(10.0) - 4.0).abs() < EPS && (at(12.0) - 2.0).abs() < EPS, "the ground by the plinth's edge");

    // Short of room: the 2 m tower needs 5 m, so the start moves back its full 1 m and the
    // first flight steepens to 4 m over 2 m (grade 2), landing just at the tower's edge (3 m
    // along); the 4 m drop to the ground takes the plinth's last 2 m at grade 2.
    let (back, plan) = RampPlan::new(&r, 10.0, 6.0, 2.0, 2.0, 4.0, 1.0);
    assert!((back - 1.0).abs() < EPS);
    assert!((plan.upper - 2.0).abs() < EPS && (plan.lower - 2.0).abs() < EPS);
    let hs = walk_plan(&r, &plan, 8.0);
    let at = |t: f64| hs[(t / 0.125).round() as usize];
    assert!((at(3.0) - 6.0).abs() < EPS && (at(5.0) - 2.0).abs() < EPS);

    // No room at all: the grade stops at its walkable limit and the flights run long.
    let (_, plan) = RampPlan::new(&r, 10.0, 6.0, 2.0, 0.25, 0.5, 0.0);
    assert!((plan.upper - 3.0).abs() < EPS && (plan.lower - 3.0).abs() < EPS);
    walk_plan(&r, &plan, 8.0);
}

/// Joint blocks partition the plane: each point's block holds the point, its four sides
/// bound it at the spacing (give or take the wander), the block holds its own centre, and
/// stepping just past a side lands in the neighbouring block.
#[test]
fn joint_blocks_partition_the_plane() {
    let j = Joints { yaw: 0.4, spacing: [1.5, 2.5], wander: 0.3, seed: 7 };
    for a in -40..40 {
        for b in -40..40 {
            let q = [a as f64 * 0.263 + 0.01, b as f64 * 0.241 - 0.02];
            let k = j.block(q);
            assert!(k.side.iter().all(|&s| s >= 0.0), "{q:?} {k:?}");
            for (axis, spacing) in [(0, j.spacing[0]), (2, j.spacing[1])] {
                let width = k.side[axis] + k.side[axis + 1];
                assert!(width > spacing * (1.0 - 2.0 * j.wander) - EPS && width < spacing * (1.0 + 2.0 * j.wander) + EPS);
            }
            assert_eq!(j.block(k.centre).key, k.key, "a block holds its centre");
            let dirs = [[-k.u[0], -k.u[1]], k.u, [-k.v[0], -k.v[1]], k.v];
            for (e, dir) in dirs.iter().enumerate() {
                let inside = [q[0] + dir[0] * 0.9 * k.side[e], q[1] + dir[1] * 0.9 * k.side[e]];
                let across = [q[0] + dir[0] * (k.side[e] + 1e-3), q[1] + dir[1] * (k.side[e] + 1e-3)];
                assert_eq!(j.block(inside).key, k.key);
                assert_ne!(j.block(across).key, k.key, "past side {e} of {q:?}");
            }
        }
    }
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
        plate_m: 2.0,
        lowland_swell_m: 0.5,
        lowland_swell_wavelength_m: 10.0,
        masses: 4,
        mass_distance_m: [10.5, 13.5],
        lake_margin_m: [-1.5, 0.5],
        mass_radius_m: [5.5, 7.5],
        mass_warp_m: 1.5,
        mass_warp_wavelength_m: 8.0,
        storeys: [3, 4],
        plinth_storeys: [1, 1],
        storey_m: [1.0, 2.0],
        max_top_m: 9.0,
        outcrops: 4,
        outcrop_radius_m: [1.5, 3.0],
        outcrop_storey_m: [0.5, 1.0],
        inset_m: [0.4, 1.0],
        inset_swing_m: 0.5,
        inset_wavelength_m: 6.0,
        joint_spacing_m: [1.0, 2.0],
        bay_m: [1.0, 2.0],
        ramp_width_m: 1.5,
        spire_max_m: 10.0,
        arch_span_m: [3.0, 6.0],
        arch_window_m: 1.0,
        arch_width_m: 1.5,
        arch_skew_m: 2.5,
        arch_pier_m: 1.0,
        hall_size_m: [1.5, 1.0, 2.0],
        hall_roof_m: 0.5,
        ..StackRecipe::default()
    }
}

/// A bare field over the small config's grid: `ground(p)` at each column's local point,
/// `mass(p)` naming the mass standing there.
fn hand_field(c: &Config, ground: impl Fn([f64; 2]) -> f64, mass: impl Fn([f64; 2]) -> bool) -> Field {
    let g = Geo::new(c, [0.0, 0.0]);
    let n = g.w * g.d;
    Field {
        geo: g,
        ground: (0..n).map(|i| ground(g.local(i))).collect(),
        loose: vec![0.0; n],
        slabs: vec![[[0.0; 2]; K]; n],
        mass_of: (0..n).map(|i| if mass(g.local(i)) { 0 } else { u16::MAX }).collect(),
        done: vec![0; n],
        spire: vec![false; n],
        protect: vec![false; n],
        ramp: vec![false; n],
        course: Vec::new(),
        channel: vec![false; n],
        lake_columns: Vec::new(),
        top_columns: Vec::new(),
        mass_top_m: Vec::new(),
        ramps: Vec::new(),
        lip_columns: 0,
        rubble_columns: 0,
        channel_cut_m3: 0.0,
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

/// An arch between a square face and an oblique one: every lateral line of the deck runs
/// out to rock at both ends (the far end following the oblique face, not stopping at the
/// centre line's abutment), and laying it covers each line face to face over a clear
/// opening.
#[test]
fn an_arch_reaches_rock_at_both_ends_of_every_line() {
    let c = small_config(1);
    let r = StackRecipe { arch_edge_rough_m: 0.0, ..small_recipe() };
    let streams = crate::terrain_plan::Streams::default();
    let mut comp = super::compose::compose(&c, &r, &streams);
    // Two towers 14 m apart on z = 16 in the one cell (short of half the world, so the
    // pair faces across the valley); between them a valley at 1 m from the square face
    // x = 12 to the oblique face x = 18 + (z - 16), both 6 m high.
    comp.masses.truncate(2);
    for (m, x) in comp.masses.iter_mut().zip([8.0, 22.0]) {
        m.cell = 0;
        m.tower.centre = [x, 16.0];
    }
    let oblique = |z: f64| 18.0 + (z - 16.0);
    let rock = |p: [f64; 2]| p[0] < 12.0 || p[0] > oblique(p[1]);
    let f = hand_field(&c, |p| if rock(p) { 6.0 } else { 1.0 }, |_| false);
    let table = 1.0;
    let sites = super::stack::find_arches(&f, &r, &comp, table);
    let site = sites[0].first().expect("an arch spans the valley").clone();
    assert_eq!(site.u, [1.0, 0.0]);
    let off = site.start[1] - 16.0;
    let step = 0.5 * c.voxel_m;
    for &(lat, a, b) in &site.lines {
        let z = 16.0 + off + lat;
        // Start at x = 8: the square face is 4 m along, the oblique one moves with z.
        assert!((a - 4.0).abs() <= c.voxel_m + step, "near end at the square face: {a} (lat {lat})");
        // The face is sampled at column centres: half a column of z moves it 0.125 m.
        assert!((b - (oblique(z) - 8.0)).abs() <= 2.0 * c.voxel_m + step, "far end on the oblique face: {b} (lat {lat})");
    }
    let widest = site.lines.iter().map(|l| l.2).fold(f64::NEG_INFINITY, f64::max);
    let narrowest = site.lines.iter().map(|l| l.2).fold(f64::INFINITY, f64::min);
    assert!(widest - narrowest > 0.5 * r.arch_width_m, "the far ends follow the oblique face");

    let (mut laid, mut site) = (f.clone(), site);
    super::stack::lay_arch(&mut laid, &r, &mut site, table);
    let g = laid.geo;
    for &(lat, a, b) in &site.lines {
        // Inside each end by a column (the nearest line decides each column).
        let mut t = a + c.voxel_m;
        while t <= b - c.voxel_m {
            let col = g.col([site.start[0] + t, site.start[1] + lat]);
            assert!(laid.top(col) >= site.top - EPS, "deck over ({t}, {lat})");
            t += step;
        }
    }
    let mid = g.col([site.start[0] + 0.5 * (site.span[0] + site.span[1]), site.start[1]]);
    let soffit = laid.slabs[mid].iter().filter(|q| q[1] > q[0]).map(|q| q[0]).fold(f64::INFINITY, f64::min);
    assert!(soffit - laid.ground[mid] >= r.arch_window_m, "the opening under the crown is clear");
}

/// Weathering a caprock mesa: the books close, rock never rises, the veneer comes down
/// the face into talus at the foot, and the hard cap loses less of its edge than a soft one.
#[test]
fn weathering_keeps_its_books_and_the_caprock_holds_its_edge() {
    let c = small_config(1);
    let mesa = |p: [f64; 2]| (p[0] - 16.0).abs().max((p[1] - 16.0).abs());
    let run = |cap: f64| {
        let r = StackRecipe { erosion_cap_hardness: cap, ..small_recipe() };
        let mut f = hand_field(&c, |p| if mesa(p) < 4.0 { 5.0 } else { 1.0 }, |p| mesa(p) < 4.0);
        let before = f.ground.clone();
        let e = super::erode::weather(&mut f, &r, 11);
        (before, f, e, r)
    };
    let (before, f, e, r) = run(0.95);
    let a = c.voxel_m * c.voxel_m;
    assert!(e.removed_m3 > 0.0);
    assert!((e.removed_m3 - e.deposited_m3 - e.in_transport_m3).abs() < 1e-6 * e.removed_m3);
    let change: f64 = f.ground.iter().zip(&before).map(|(x, y)| x - y).sum::<f64>() * a;
    assert!((change + e.in_transport_m3).abs() < 1e-6 * e.removed_m3.max(1.0), "nothing made or lost: {change}");
    let g = f.geo;
    for i in 0..g.w * g.d {
        assert!(f.ground[i] - f.loose[i] <= before[i] + EPS, "rock never rises");
    }
    let foot = (0..g.w * g.d).filter(|&i| (4.0..5.5).contains(&mesa(g.local(i))));
    let talus = foot.map(|i| f.loose[i]).fold(0.0, f64::max);
    assert!(talus > r.erosion_mantle_m + 0.5 * c.voxel_m, "talus at the foot: {talus}");
    // The rock cut from the mesa's outer metre, hard cap against a cap as soft as a soft bed.
    let edge_cut = |f: &Field| -> f64 {
        (0..g.w * g.d).filter(|&i| (3.0..4.0).contains(&mesa(g.local(i)))).map(|i| (before[i] - (f.ground[i] - f.loose[i])).max(0.0)).sum()
    };
    let (_, soft, _, _) = run(r.erosion_soft_bed_hardness);
    assert!(edge_cut(&f) < edge_cut(&soft), "hard {} soft {}", edge_cut(&f), edge_cut(&soft));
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
