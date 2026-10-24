//! Mechanism tests on small, hand-worked fixtures. Nothing here pins a look, a default or a
//! hash: every expectation comes from the inputs the test itself writes.
use super::compose::Arm;
use super::stack::{Cell, Field, Geo, K, Tarn, even_patches, table_row_for};
use super::{StackRecipe, readouts};
use crate::terrarium::terrace;
use crate::{Config, Landform, Topology, World};

const EPS: f64 = 1e-9;

/// The terrace law, worked by hand: storeys of 2 m over a foot at 0, the riser the last
/// quarter of each storey. A flat tread holds its level; half way up the riser the height is
/// half way to the next level; the law is continuous at every storey boundary and repeats
/// with the storey; a tread that climbs lifts its far edge by its share; the phase moves
/// every level with it.
#[test]
fn the_terrace_law_cuts_a_profile_into_storeys() {
    let t = |h: f64, phase: f64, tread: f64| terrace(h, 0.0, phase, 2.0, tread, 0.25);
    assert!(t(0.5, 0.0, 0.0).abs() < EPS && t(1.4, 0.0, 0.0).abs() < EPS, "a flat tread holds its level");
    // u = 0.875: smoothstep(0.75, 1, 0.875) = 0.5.
    assert!((t(1.75, 0.0, 0.0) - 1.0).abs() < EPS, "half way up the riser");
    for k in 0..4 {
        let b = 2.0 * k as f64;
        assert!((t(b - 1e-9, 0.0, 0.0) - b).abs() < 1e-6 && (t(b, 0.0, 0.0) - b).abs() < EPS, "continuous at {b}");
    }
    for h in [0.3, 1.1, 1.8, 2.6] {
        assert!((t(h + 2.0, 0.0, 0.1) - (t(h, 0.0, 0.1) + 2.0)).abs() < 1e-9, "repeats with the storey");
        assert!((t(h + 0.5, 0.5, 0.1) - (t(h, 0.0, 0.1) + 0.5)).abs() < 1e-9, "the phase moves the levels");
    }
    // A tread climbing a fifth of its storey: at u = 0.5 it stands 0.2 x 0.5 x 2 = 0.2 m up.
    assert!((t(1.0, 0.0, 0.2) - 0.2).abs() < EPS);
    let mut last = f64::NEG_INFINITY;
    for k in 0..800 {
        let h = k as f64 * 0.01;
        let v = t(h, 0.3, 0.15);
        assert!(v >= last - 1e-12, "never falls as the profile climbs ({h})");
        last = v;
    }
}

/// On a profile climbing 1 m per metre, a 2.5 m storey with a riser share of 0.02 rises over
/// 5 cm (a cliff: more than the walk's half-metre step in one 12.5 cm column), and with a
/// share of 0.45 over 1.125 m: its steepest stretch, 1.5 times the mean grade (smoothstep),
/// climbs 1.5 x 2.5 / 1.125 x 0.125 = 0.42 m a column, inside the step.
#[test]
fn a_riser_is_a_cliff_or_a_slope_by_its_share() {
    let steepest = |riser: f64| {
        (0..400)
            .map(|k| {
                let x = k as f64 * 0.125;
                terrace(x + 0.125, 0.0, 0.0, 2.5, 0.0, riser) - terrace(x, 0.0, 0.0, 2.5, 0.0, riser)
            })
            .fold(0.0, f64::max)
    };
    assert!(steepest(0.02) > 0.5, "a cliff: {}", steepest(0.02));
    let slope = steepest(0.45);
    assert!(slope < 0.5 && slope > 0.3, "a steep, walkable slope: {slope}");
}

/// A level-1 ground with a broad plateau at level 2; on the plateau a 3 x 3 stump reaching
/// level 3 and a 3 x 3 pit down at level 1. Patches under 20 columns join the level round
/// them; the plateau and the ground, both far larger, keep theirs.
#[test]
fn small_patches_join_the_level_round_them() {
    let (w, d) = (64usize, 64usize);
    let cell = |h: f64| Cell { h, storey: 2.0, riser: 0.1, ..Cell::default() };
    let plateau = |x: usize, z: usize| (16..48).contains(&x) && (16..48).contains(&z);
    let stump = |x: usize, z: usize| (20..23).contains(&x) && (20..23).contains(&z);
    let pit = |x: usize, z: usize| (40..43).contains(&x) && (40..43).contains(&z);
    let mut cells: Vec<Cell> = (0..w * d)
        .map(|i| {
            let (x, z) = (i % w, i / w);
            cell(if stump(x, z) {
                7.0
            } else if pit(x, z) {
                3.0
            } else if plateau(x, z) {
                5.0
            } else {
                3.0
            })
        })
        .collect();
    assert_eq!(cells[21 * w + 21].level(0.0), 3);
    assert_eq!(cells[41 * w + 41].level(0.0), 1);
    let moved = even_patches(&mut cells, w, d, 0.0, 20);
    assert_eq!(moved, 18, "the stump's and the pit's nine columns each");
    for z in 0..d {
        for x in 0..w {
            let want = if plateau(x, z) { 2 } else { 1 };
            assert_eq!(cells[z * w + x].level(0.0), want, "column ({x}, {z})");
        }
    }
}

/// A straight arm (no bend, no warp) 10 m long, 4 m wide at its start and half that at its
/// head: inside along its axis, its banks at the tapering half-width, rounded past its head.
#[test]
fn an_arm_is_a_tapering_valley() {
    let plane = crate::noise::Plane { x_m: 64.0, z_m: 64.0 };
    let arm = Arm {
        from: [10.0, 10.0],
        bearing: 0.0,
        length: 10.0,
        width: 4.0,
        taper: 0.5,
        bend: 0.0,
        warp_m: 0.0,
        warp_wavelength_m: 8.0,
        warp_octaves: 0,
        seed: 1,
    };
    let sdf = |p: [f64; 2]| arm.sdf(plane, [64.0, 64.0], p);
    // Half way along, the half-width is 2 x (1 - 0.5 x 0.5) = 1.5 m.
    assert!((sdf([15.0, 10.0]) + 1.5).abs() < EPS);
    assert!((sdf([15.0, 11.6]) - 0.1).abs() < 1e-9);
    assert!((sdf([15.0, 8.0]) - 0.5).abs() < 1e-9, "both banks");
    // Past the head (half-width 1 m) on the axis: two metres out.
    assert!((sdf([22.0, 10.0]) - 2.0).abs() < 1e-9);
    // Across the seam: the arm is periodic.
    assert!((sdf([15.0 + 64.0, 10.0 - 64.0]) - sdf([15.0, 10.0])).abs() < 1e-9);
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
        lake_radius_m: [6.0, 7.5],
        lake_warp_m: 1.5,
        lake_jitter_m: 1.5,
        lake_depth_m: 0.9,
        lake_deep_reach_m: 3.0,
        arms: 2,
        arm_length_m: [3.0, 6.0],
        arm_width_m: [2.5, 4.0],
        arm_warp_m: 1.0,
        arm_warp_wavelength_m: 6.0,
        basin_reach_m: 9.0,
        uplands: 4,
        upland_distance_m: [3.0, 7.0],
        upland_radius_m: [4.5, 7.0],
        upland_warp_m: 1.5,
        upland_warp_wavelength_m: 8.0,
        upland_soft_m: 3.0,
        accents: 1,
        accent_crest_m: [8.0, 9.0],
        shoulder_crest_m: [5.5, 7.0],
        crest_floor_m: 4.5,
        reach_m: [2.0, 5.0],
        reach_wavelength_m: 10.0,
        lead_m: [-0.75, 1.25],
        lead_wavelength_m: 8.0,
        storey_m: [1.5, 2.25],
        storey_wavelength_m: 8.0,
        drift_wavelength_m: 8.0,
        texture_wavelength_m: 6.0,
        min_tread_m2: 4.0,
        max_top_m: 9.0,
        spire_max_m: 10.0,
        // The small world is 16 m tall: no landmarks unless a test asks for them.
        landmarks: [0, 0],
        landmark_max_m: 9.0,
        arch_span_m: [3.0, 6.0],
        arch_window_m: 1.0,
        arch_width_m: 1.5,
        arch_skew_m: 2.5,
        arch_pier_m: 1.0,
        hall_size_m: [1.5, 1.0, 2.0],
        hall_roof_m: 0.5,
        tarn_radius_m: 1.25,
        tarn_rim_m: 0.5,
        tarn_min_height_m: 2.5,
        spill_max_m: 2.0,
        fall_reach_m: 12.0,
        spill_width_m: 1.0,
        ..StackRecipe::default()
    }
}

/// A bare field over the small config's grid: `ground(p)` at each column's local point,
/// `mass(p)` naming the upland standing there.
fn hand_field(c: &Config, ground: impl Fn([f64; 2]) -> f64, mass: impl Fn([f64; 2]) -> bool) -> Field {
    let g = Geo::new(c, [0.0, 0.0]);
    let n = g.w * g.d;
    Field {
        geo: g,
        ground: (0..n).map(|i| ground(g.local(i))).collect(),
        loose: vec![0.0; n],
        slabs: vec![[[0.0; 2]; K]; n],
        mass_of: (0..n).map(|i| if mass(g.local(i)) { 0 } else { u16::MAX }).collect(),
        sheer: vec![0.0; n],
        spire: vec![false; n],
        protect: vec![false; n],
        course: Vec::new(),
        channel: vec![false; n],
        lake_columns: Vec::new(),
        top_columns: Vec::new(),
        mass_top_m: Vec::new(),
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
    // Two uplands 14 m apart on z = 16 in the one cell (short of half the world, so the
    // pair faces across the valley); between them a valley at 1 m from the square face
    // x = 12 to the oblique face x = 18 + (z - 16), both 6 m high.
    comp.uplands.truncate(2);
    for (m, x) in comp.uplands.iter_mut().zip([8.0, 22.0]) {
        m.cell = 0;
        m.blob.centre = [x, 16.0];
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
        let r = StackRecipe { erosion_cap_hardness: cap, erosion_mantle_m: 0.25, ..small_recipe() };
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

/// A tread at 6 m (x from 6 to 20 m) breaking off in a cliff to ground at 1 m, the table at
/// 1.5 m; under x = 6 m it slopes down to the ground at x = 0 (so the torus has one cliff):
/// the tarn sits on the tread and spills over the cliff (+x), not down the slope. Laid, the water under
/// its sill is held inside the bowl; the spillway's bed is the sill from the outline to the
/// lip, and the ground just past the lip has fallen away under it.
#[test]
fn a_tarn_holds_to_its_sill_and_spills_over_its_lip() {
    let c = small_config(1);
    let r = small_recipe();
    let ground = |p: [f64; 2]| if p[0] >= 20.0 { 1.0 } else if p[0] >= 6.0 { 6.0 } else { 1.0 + 5.0 * p[0] / 6.0 };
    let f = hand_field(&c, ground, |p| p[0] < 20.0);
    let table = 1.5;
    let t: Tarn = super::stack::find_tarn(&f, &r, table, &[]).expect("a tarn on the tread");
    assert!((t.u[0] - 1.0).abs() < 1e-9, "it spills toward the cliff: {:?}", t.u);
    assert!((t.sill_m - (6.0 - r.tarn_freeboard_m)).abs() < EPS && (t.floor_m - (t.sill_m - r.tarn_depth_m)).abs() < EPS);
    assert!((t.drop_m - (t.sill_m - table)).abs() < EPS && t.sheer_m >= 4.5, "the cliff is the fall: {}", t.sheer_m);
    let mut laid = f.clone();
    super::stack::lay_tarn(&mut laid, &r, &t);
    let g = laid.geo;
    // Water under the sill: the columns under it joined to the centre stay in the bowl.
    let start = g.col(t.centre);
    let mut seen = vec![false; g.w * g.d];
    let mut stack = vec![start];
    seen[start] = true;
    while let Some(i) = stack.pop() {
        let d = g.delta(t.centre, g.local(i));
        assert!(d[0].hypot(d[1]) <= t.radius * (1.0 + super::stack::Tarn::LOBES) + 0.5 * c.voxel_m, "the water escapes at {d:?}");
        let (x, z) = (i % g.w, i / g.w);
        for j in [z * g.w + (x + 1) % g.w, z * g.w + (x + g.w - 1) % g.w, ((z + 1) % g.d) * g.w + x, ((z + g.d - 1) % g.d) * g.w + x] {
            if !seen[j] && laid.ground[j] < t.sill_m - EPS {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    assert!((laid.ground[start] - t.floor_m).abs() < EPS, "the floor at the centre");
    let head = t.radius_at(0.0);
    let mut s = head + c.voxel_m;
    while s < t.lip_t - c.voxel_m {
        assert!((laid.ground[g.col(g.at(t.centre, t.u, s))] - t.sill_m).abs() < EPS, "spillway bed at {s}");
        s += 0.5 * c.voxel_m;
    }
    assert!(laid.ground[g.col(g.at(t.centre, t.u, t.lip_t + 0.5 * c.voxel_m))] < t.sill_m - 0.25, "past the lip");
}

/// The whole pipeline on a 32 m torus: geometry passes its containment audit and its walk
/// gate on both seams; the tarn is declared, founded full and sealed; forty seconds of water
/// carry its feed over the lip and down the course; the ledger closes.
#[test]
fn a_small_stacked_world_founds_its_tarn_and_the_fall_runs() {
    // Not every world finds a site (then the spring rises on the tallest upland); the first
    // of a few seeds that does is the fixture.
    let (c, made, stack, tarn) = (1..=4)
        .find_map(|seed| {
            let c = small_config(seed);
            let Landform::Planned(ref s) = c.landform else { unreachable!() };
            let plan = s.layout(&c);
            let made = crate::terrain_plan::prepare(&c, s, &plan).expect("prepared");
            let stack = made.report.stack.clone().expect("stack report");
            let tarn = stack.tarn.clone()?;
            Some((c, made, stack, tarn))
        })
        .expect("a tarn on one of these worlds");
    let walk = made.walk_routes(0.5);
    assert!(walk.iter().any(|r| r.round_x && r.seam_x && r.seam_z));
    assert!(stack.water_share > 0.0 && made.sites[0].capacity_m3 > 0.0);
    assert_eq!(made.raised.len(), 1);
    let mut world = World::new(c.clone());
    assert!(world.view().total_residual().abs() < 1e-8);
    let extents = crate::raised::extents(&world);
    let e = extents[0].as_ref().expect("the tarn stands");
    let held = |w: &World| -> f64 {
        e.cells.iter().map(|&i| {
            let (x, y, z) = w.config().coords(i);
            w.view().free_at(x as i64, y, z)
        }).sum::<f64>() * c.voxel_volume()
    };
    assert!((held(&world) - tarn.volume_m3).abs() < 0.05 * tarn.volume_m3, "founded full: {} of {}", held(&world), tarn.volume_m3);
    // Under the lip: the course past the first drop of more than a metre under the sill.
    let v = c.voxel_m;
    let sill_row = (tarn.sill_m / v).round() as u32;
    let surf = |w: &World, x: u32, z: u32| w.view().surface_y(x as i64, z).map_or(0, |y| y + 1);
    let below: Vec<(u32, u32)> = made.river.iter().copied().skip_while(|&(x, z)| surf(&world, x, z) + 4 > sill_row).take(8).collect();
    assert!(!below.is_empty(), "the course drops under its sill");
    // Over the table: the fall's water, not the lake's.
    let water_below = |w: &World| -> f64 {
        below.iter().map(|&(x, z)| (made.lake_datum_y..c.height).map(|y| w.view().free_at(x as i64, y, z)).sum::<f64>()).sum::<f64>()
            * c.voxel_volume()
    };
    let before = water_below(&world);
    // The feed first tops the tarn and wets the spillway; 40 s carry it down the face.
    for _ in 0..800 {
        world.step();
    }
    let after = water_below(&world);
    assert!(after > 1e-4 && after > before, "the fall carries water past the lip: {before} m3 then {after} m3");
    assert!(held(&world) > 0.9 * tarn.volume_m3, "the tarn keeps its water: {}", held(&world));
    assert!(world.view().total_residual().abs() < 1e-6, "the books close: {}", world.view().total_residual());
}


/// Round 4's draws leave the layout stream alone: with low shoulders and sheerness the
/// lakes, the arms and every upland's footprint are those of the same seed without them.
/// In every cell the softest of the masses over the crest floor takes the spread's first end
/// and the sheerest its second (neither all soft nor all sheer), every sheerness within the
/// spread; the low shoulders are as many as asked, never an accent
/// nor one of the arch's gate pair, their crests in the low range.
#[test]
fn low_shoulders_and_sheerness_are_drawn_per_cell_without_moving_the_layout() {
    let streams = crate::terrain_plan::Streams::default();
    for seed in 1..=4u64 {
        let c = small_config(seed);
        // Four cells; crest ranges kept apart so each upland's class reads off its crest.
        let base = StackRecipe { cell_m: 16.0, accent_crest_m: [8.0, 9.0], shoulder_crest_m: [5.5, 7.0], ..small_recipe() };
        let plain = StackRecipe { low_shoulders: 0, sheer_spread: [0.0, 0.0], ..base.clone() };
        let r = StackRecipe { low_shoulders: 1, low_crest_m: [2.0, 3.0], sheer_spread: [0.2, 0.9], ..base };
        let (a, b) = (super::compose::compose(&c, &plain, &streams), super::compose::compose(&c, &r, &streams));
        assert_eq!(a.cells, 4);
        assert_eq!(a.lakes, b.lakes, "seed {seed}: lakes");
        assert_eq!(a.arms, b.arms, "seed {seed}: arms");
        for (x, y) in a.uplands.iter().zip(&b.uplands) {
            assert_eq!(x.blob, y.blob, "seed {seed}: upland footprints");
        }
        for k in 0..b.cells {
            let ups: Vec<(usize, &super::compose::Upland)> =
                b.uplands.iter().filter(|u| u.cell == k).enumerate().collect();
            let sheer: Vec<f64> = ups.iter().filter(|(_, u)| u.crest_m > 3.0).map(|(_, u)| u.sheer).collect();
            assert!(ups.iter().all(|(_, u)| (0.2 - EPS..=0.9 + EPS).contains(&u.sheer)), "every sheerness in the spread");
            let lo = sheer.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = sheer.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            assert!((lo - 0.2).abs() < EPS && (hi - 0.9).abs() < EPS, "seed {seed} cell {k}: sheer {sheer:?}");
            let low: Vec<usize> = ups.iter().filter(|(_, u)| u.crest_m <= 3.0).map(|&(i, _)| i).collect();
            assert_eq!(low.len(), 1, "seed {seed} cell {k}: one low shoulder");
            assert!(low.iter().all(|&i| i >= 2), "seed {seed} cell {k}: the gate pair is never low");
            assert!(ups.iter().all(|(_, u)| u.crest_m <= 3.0 || u.crest_m >= 5.5), "every other crest in its own range");
        }
    }
}

/// A low shoulder lowers the land under the crest floor: with one upland's crest 2 m under
/// the floor the stack stands nowhere higher than with that upland gone (the land between
/// uplands rising to the floor), and over a metre lower somewhere (patches, roll, spires
/// and sheerness off, so the terrace law is monotone in the profile).
#[test]
fn a_low_shoulder_lowers_the_crest_over_its_footprint() {
    let c = small_config(2);
    let r = StackRecipe { min_tread_m2: 0.0, roll_m: 0.0, spires: 0, sheer_spread: [0.0, 0.0], ..small_recipe() };
    let comp = super::compose::compose(&c, &r, &crate::terrain_plan::Streams::default());
    let m = comp.uplands.iter().position(|u| u.crest_m >= r.crest_floor_m).expect("an upland over the floor");
    let mut gone = comp.clone();
    gone.uplands.remove(m);
    let mut lowered = comp.clone();
    lowered.uplands[m].crest_m = r.crest_floor_m - 2.0;
    let floor_only = super::stack::build(&c, &r, &gone, [0.0, 0.0]);
    let low = super::stack::build(&c, &r, &lowered, [0.0, 0.0]);
    assert!(low.ground.iter().zip(&floor_only.ground).all(|(a, b)| *a <= b + EPS), "nowhere higher");
    let drop = low.ground.iter().zip(&floor_only.ground).map(|(a, b)| b - a).fold(0.0, f64::max);
    assert!(drop > 1.0, "lower somewhere: {drop}");
}

/// Sheer land stands steeper: the same composition with every upland fully sheer has more
/// cliff columns (slope over 2) than with every upland soft.
#[test]
fn sheer_uplands_stand_steeper_than_soft_ones() {
    let c = small_config(5);
    let cliffs = |sheer: f64| {
        let r = StackRecipe { sheer_spread: [sheer, sheer], ..small_recipe() };
        let comp = super::compose::compose(&c, &r, &crate::terrain_plan::Streams::default());
        let f = super::stack::build(&c, &r, &comp, [0.0, 0.0]);
        let wrap = c.wrap();
        (0..f.ground.len())
            .filter(|&i| {
                let [w, e, s, n] = wrap.neighbours4(i);
                let gx = (f.ground[e] - f.ground[w]) / (2.0 * c.voxel_m);
                let gz = (f.ground[n] - f.ground[s]) / (2.0 * c.voxel_m);
                gx.hypot(gz) > 2.0
            })
            .count()
    };
    let (soft, sheer) = (cliffs(0.0), cliffs(1.0));
    assert!(sheer > soft, "sheer {sheer} soft {soft}");
}

/// The caprock where the land is sheer, worked by hand (no soft beds): a metre under a 6 m
/// top is plain rock on the soft (cap 0.5 m) and caprock on the sheer (cap 1.25 m); two
/// metres under it the plain rock is the sheer rock's hardness; between, the cap's depth and
/// the rock's hardness follow the sheerness.
#[test]
fn sheer_land_has_a_deeper_harder_caprock() {
    let r = StackRecipe {
        soft_bed_share: 0.0,
        erosion_cap_m: 0.5,
        sheer_cap_m: 1.25,
        erosion_cap_hardness: 0.95,
        erosion_rock_hardness: 0.6,
        sheer_rock_hardness: 0.8,
        ..small_recipe()
    };
    let h = |at: f64, sheer: f64| super::erode::hardness_at(&r, false, true, 6.0, at, 0.0, sheer);
    assert!((h(5.0, 0.0) - 0.6).abs() < EPS);
    assert!((h(5.0, 1.0) - 0.95).abs() < EPS);
    assert!((h(4.0, 1.0) - 0.8).abs() < EPS);
    assert!((h(4.0, 0.5) - 0.7).abs() < EPS);
    // Cap depth 0.875 m at half sheer: 0.8 m under the top is cap, 0.9 m is rock.
    assert!((h(5.2, 0.5) - 0.95).abs() < EPS && (h(5.1, 0.5) - 0.7).abs() < EPS);
    assert_eq!(super::erode::hardness(&r, false, true, 6.0, 5.0, 0.0), h(5.0, 0.0), "the soft country as round 3");
    assert!((super::erode::hardness_at(&r, false, false, 6.0, 5.9, 0.0, 1.0) - 0.8).abs() < EPS, "off a mass, no cap");
}

/// A small recipe with landmarks: six uplands, one low shoulder (its crest under the floor,
/// so it can be told apart), one or two landmarks with summits well over every other crest
/// and under the small world's 15.25 m ceiling.
fn landmark_recipe() -> StackRecipe {
    StackRecipe {
        uplands: 6,
        arms: 2,
        low_shoulders: 1,
        low_crest_m: [2.0, 3.0],
        landmarks: [1, 2],
        landmark_crest_m: [11.0, 12.0],
        landmark_max_m: 12.5,
        landmark_core_m: [1.0, 3.0],
        ..small_recipe()
    }
}

/// Landmarks are drawn per cell within their range among the uplands that are neither the
/// arch's gate nor a low shoulder nor spared, with summits in their range; the lakes, arms
/// and every other upland are exactly as composed without landmarks, and a landmark keeps
/// its footprint, crest and sheerness and only gains its rise.
#[test]
fn landmarks_are_drawn_among_the_free_uplands_and_leave_the_rest_as_they_were() {
    let r = landmark_recipe();
    let plain_r = StackRecipe { landmarks: [0, 0], ..r.clone() };
    let streams = crate::terrain_plan::Streams::default();
    let mut counts = [0usize; 3];
    for seed in 1..=24 {
        let c = small_config(seed);
        let plain = super::compose::compose(&c, &plain_r, &streams);
        let comp = super::compose::compose(&c, &r, &streams);
        assert_eq!(comp.lakes, plain.lakes, "seed {seed}: lakes");
        assert_eq!(comp.arms, plain.arms, "seed {seed}: arms");
        assert_eq!(comp.uplands.len(), plain.uplands.len());
        let mut per_cell = vec![0usize; comp.cells];
        for (i, (u, p)) in comp.uplands.iter().zip(&plain.uplands).enumerate() {
            assert!(!p.landmark && p.rise_m == 0.0, "seed {seed}: no landmark without them");
            if !u.landmark {
                assert_eq!(u, p, "seed {seed} upland {i}: not a landmark, as without them");
                continue;
            }
            per_cell[u.cell] += 1;
            assert!(u.gate.is_none(), "seed {seed} upland {i}: a landmark is never the arch's gate");
            assert!(p.crest_m >= r.crest_floor_m, "seed {seed} upland {i}: a landmark is never a low shoulder");
            assert!((r.landmark_crest_m[0]..=r.landmark_crest_m[1]).contains(&u.summit_m), "seed {seed}: summit {}", u.summit_m);
            assert!(u.rise_m >= 0.0 && u.top_crest_m() == u.summit_m);
            let back = super::compose::Upland { landmark: false, rise_m: 0.0, summit_m: 0.0, ..u.clone() };
            assert_eq!(&back, p, "seed {seed} upland {i}: the same footprint, crest and sheerness");
        }
        for (k, &n) in per_cell.iter().enumerate() {
            assert!(n <= r.landmarks[1] as usize, "seed {seed} cell {k}: {n} landmarks");
            counts[n.min(2)] += 1;
        }
        // A spared upland is never a landmark; sparing every landmark leaves the others.
        let marked: Vec<usize> = (0..comp.uplands.len()).filter(|&i| comp.uplands[i].landmark).collect();
        let spared = super::compose::compose_sparing(&c, &r, &streams, &marked);
        assert!(marked.iter().all(|&i| !spared.uplands[i].landmark), "seed {seed}: spared uplands stay as they were");
    }
    assert!(counts[1] > 0 && counts[2] > 0, "both one and two landmarks are drawn: {counts:?}");
}

/// A landmark only raises its core: built with patches, roll and spires off (the terrace law
/// then monotone in the profile), the land is nowhere lower than without landmarks, higher
/// somewhere by more than a storey, never over the highest summit, and exactly as without
/// them wherever no landmark reaches (past its footprint's reach and the plan's warp), where
/// it also keeps under `max_top_m`.
#[test]
fn a_landmark_raises_its_core_to_its_summit_and_nothing_else() {
    let r = StackRecipe { min_tread_m2: 0.0, roll_m: 0.0, spires: 0, ..landmark_recipe() };
    let plain_r = StackRecipe { landmarks: [0, 0], ..r.clone() };
    let streams = crate::terrain_plan::Streams::default();
    let mut raised_somewhere = false;
    for seed in 1..=6 {
        let c = small_config(seed);
        let comp = super::compose::compose(&c, &r, &streams);
        let plain = super::compose::compose(&c, &plain_r, &streams);
        let f = super::stack::build(&c, &r, &comp, [0.0, 0.0]);
        let f0 = super::stack::build(&c, &plain_r, &plain, [0.0, 0.0]);
        let marks: Vec<&super::compose::Upland> = comp.uplands.iter().filter(|u| u.landmark).collect();
        let summit = marks.iter().map(|u| u.summit_m).fold(r.max_top_m, f64::max);
        let margin = 2.0 * r.plan_warp_m * 2.0;
        for i in 0..f.ground.len() {
            assert!(f.ground[i] >= f0.ground[i] - EPS, "seed {seed}: column {i} lower with a landmark");
            assert!(f.ground[i] <= summit + EPS, "seed {seed}: column {i} over the summit");
            let p = f.geo.local(i);
            let away = marks.iter().all(|u| {
                let d = f.geo.delta(u.blob.centre, p);
                d[0].hypot(d[1]) > u.blob.reach() + margin
            });
            if away {
                assert!((f.ground[i] - f0.ground[i]).abs() < EPS, "seed {seed}: column {i} away from every landmark changed");
                assert!(f.ground[i] <= r.max_top_m + EPS);
            }
        }
        let storey = r.storey_m[1] * r.sheer_storey_scale;
        raised_somewhere |= !marks.is_empty() && f.ground.iter().zip(&f0.ground).any(|(a, b)| a - b > storey);
    }
    assert!(raised_somewhere, "a landmark stands more than a storey over the land without it");
}

/// The tarn is never sited on a barred upland (the landmarks): the tread that holds one
/// holds none once its upland is barred.
#[test]
fn no_tarn_on_a_barred_upland() {
    let c = small_config(1);
    let r = small_recipe();
    let ground = |p: [f64; 2]| if p[0] >= 20.0 { 1.0 } else if p[0] >= 6.0 { 6.0 } else { 1.0 + 5.0 * p[0] / 6.0 };
    let f = hand_field(&c, ground, |p| p[0] < 20.0);
    assert!(super::stack::find_tarn(&f, &r, 1.5, &[false]).is_some());
    assert!(super::stack::find_tarn(&f, &r, 1.5, &[true]).is_none());
}

/// Landmarks need a world taller than their highest summit: the default recipe on the
/// 512-column 0.125 m torus is refused 16 m tall and accepted 32 m tall, and without
/// landmarks the 16 m world is accepted as before.
#[test]
fn landmarks_need_a_world_taller_than_their_summit() {
    let world = |height: u32| Config { width: 512, depth: 512, height, voxel_m: 0.125, topology: Topology::Torus, ..Config::default() };
    let r = StackRecipe::default();
    let refused = r.validate(&world(128)).expect_err("a 16 m world under a 24.5 m summit");
    assert!(refused.to_string().contains("height"), "the refusal names the world's height: {refused}");
    r.validate(&world(256)).expect("a 32 m world");
    StackRecipe { landmarks: [0, 0], ..r }.validate(&world(128)).expect("no landmarks, the 16 m world");
}
