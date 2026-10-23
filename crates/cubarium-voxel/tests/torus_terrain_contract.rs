//! WRAP-TERRAIN, an independent test pass (`design/wrap-both-ways-plan-2026-10-23.md` §4.1,
//! §4.2, §4.4, §5.1 TERRAIN, and "His call": on a torus the profile's back edge is a scarp and
//! there is no fixed view). Expectations come from the plan and from hand-built fixtures, not
//! from the implementation's output:
//!
//! - The noise is periodic **and continuous** across both seams. A field of reduced
//!   coordinates repeats bit for bit whatever its lattice does, so the bitwise check alone
//!   passes a lattice wrapped at the wrong count; the step across a seam must be no larger
//!   than a step inside.
//! - Erosion on a torus keeps the books across both seams: what one column loses another
//!   gains, no layer goes negative, bedrock never rises.
//! - The walk gate on hand-built worlds: the `x` seam sealed by a wall all round `z` and
//!   opened by a notch; a route round `x` and a crossing of the `z` seam held by two
//!   different components (no body can do both) and then joined; a diagonal staircase, the
//!   only way round, which winds both ways at once.
//! - Today's terrarium on a small torus, on seeds the implementer's tests do not use: no
//!   designed overhang (an arch, a hall mouth) opens onto the scarp's face, the creek's
//!   course is a chain of neighbouring columns that never crosses the scarp, runs from the
//!   spring to the lake, and never climbs above the spring's pool brim.
//! - The ring keeps its old geometry: no frame roll, ring noise, a creek that does not run
//!   round the seam. (Strip byte parity is the implementer's labd job, base/tip/base2.)
//!
//! Run once, in a debug build (the plan's §1.3 aliasing hazard).

use cubarium_voxel::fixture;
use cubarium_voxel::noise::{Plane, torus_noise, torus_noise_3d};
use cubarium_voxel::recipe::Erosion;
use cubarium_voxel::{Budget, CellEdit, Config, Heightfield, Landform, Material, Terrarium, Topology, World, erosion, terrarium, walk};

// --- noise -------------------------------------------------------------------------------

/// The largest step between neighbouring samples `h` apart along one line, inside the period
/// (`0..n-1` to `1..n`), and the step across the seam (sample `n - 1` to sample `0`).
fn steps_along(f: impl Fn(usize) -> f64, n: usize) -> (f64, f64) {
    let inside = (0..n - 1).map(|i| (f(i + 1) - f(i)).abs()).fold(0.0, f64::max);
    (inside, (f(0) - f(n - 1)).abs())
}

/// The seam steps of a field on a `cx × cz` torus, sampled every `h` metres along every
/// tenth line: both seams' largest steps against the largest inside step of that axis. A
/// smooth periodic field steps across a seam as it steps anywhere else; a lattice wrapped at
/// the wrong count jumps there by a sizable share of its range.
fn seam_against_inside(f: &dyn Fn(f64, f64) -> f64, cx: f64, cz: f64, h: f64) -> [(f64, f64); 2] {
    let (nx, nz) = ((cx / h).round() as usize, (cz / h).round() as usize);
    let (mut in_x, mut seam_x, mut in_z, mut seam_z) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for j in (0..nz).step_by(10) {
        let (i, s) = steps_along(|i| f(i as f64 * h, j as f64 * h), nx);
        in_x = in_x.max(i);
        seam_x = seam_x.max(s);
    }
    for i in (0..nx).step_by(10) {
        let (k, s) = steps_along(|j| f(i as f64 * h, j as f64 * h), nz);
        in_z = in_z.max(k);
        seam_z = seam_z.max(s);
    }
    [(in_x, seam_x), (in_z, seam_z)]
}

#[test]
fn torus_noise_is_continuous_across_both_seams_not_only_periodic() {
    // A non-square torus whose cell counts differ (5 cells round x, 3 round z), so a lattice
    // index wrapped with the other axis' count lands on the wrong gradient at the seam.
    let (cx, cz) = (20.0, 12.0);
    let h = 1.0 / 32.0; // a 128th of a cell or finer: the inside max is the field's slope
    let fields: [(&str, Box<dyn Fn(f64, f64) -> f64>); 2] = [
        ("2d", Box::new(move |x, z| torus_noise(x, z, cx, 5, cz, 3, 17))),
        ("3d", Box::new(move |x, z| torus_noise_3d(x, 1.3, z, cx, 5, cz, 3, 17))),
    ];
    for (name, f) in &fields {
        let [(in_x, seam_x), (in_z, seam_z)] = seam_against_inside(f.as_ref(), cx, cz, h);
        // Sanity: the field moves at all along each axis, so the bound below is not 0 <= 0.
        assert!(in_x > 1e-4 && in_z > 1e-4, "{name}: a flat field proves nothing: {in_x} {in_z}");
        // Any one step of a smooth field is at most its sampled maximum, give or take how
        // much the slope changes in one sample (a 1/128 of a cell here); 1.5x is loose.
        assert!(seam_x <= 1.5 * in_x, "{name}: the x seam jumps {seam_x:.4}, inside steps at most {in_x:.4}");
        assert!(seam_z <= 1.5 * in_z, "{name}: the z seam jumps {seam_z:.4}, inside steps at most {in_z:.4}");
        // The corner: from (C_x - h, C_z - h) to (0, 0) is a diagonal step like any other.
        let corner = (f(0.0, 0.0) - f(cx - h, cz - h)).abs();
        assert!(corner <= 1.5 * (in_x + in_z), "{name}: the corner jumps {corner:.4}");
    }
}

#[test]
fn a_torus_worlds_plane_is_continuous_and_bitwise_periodic_through_fbm_and_ridged() {
    // The plane a generator reads off its config: a 96 x 80 torus at 0.125 m is 12 m by
    // 10 m, wavelengths that are no whole fraction of either circumference.
    let c = Config { width: 96, height: 32, depth: 80, voxel_m: 0.125, topology: Topology::Torus, ..Config::default() };
    let plane = Plane::of(&c);
    assert!(plane.wraps_z(), "a torus config's plane wraps z");
    let (cx, cz) = (96.0 * 0.125, 80.0 * 0.125);
    let ladder = cubarium_voxel::noise::Ladder { wavelength_m: 7.0, octaves: 4, persistence: 0.5, lacunarity: 2.0 };
    let fbm = move |x: f64, z: f64| plane.fbm(x, z, &ladder, 0.25, 5);
    let ridged = move |x: f64, z: f64| plane.ridged(x, z, &ladder, 0.25, 5);
    let warp = move |x: f64, z: f64| plane.noise_cells(x, z + 50.0, 2, 5.5, 3);
    let fields: [(&str, &dyn Fn(f64, f64) -> f64); 3] = [("fbm", &fbm), ("ridged", &ridged), ("warp", &warp)];
    for (name, f) in fields {
        let [(in_x, seam_x), (in_z, seam_z)] = seam_against_inside(f, cx, cz, 1.0 / 64.0);
        assert!(in_x > 1e-4 && in_z > 1e-4, "{name}: flat");
        assert!(seam_x <= 1.5 * in_x, "{name}: x seam {seam_x:.4} against {in_x:.4}");
        assert!(seam_z <= 1.5 * in_z, "{name}: z seam {seam_z:.4} against {in_z:.4}");
        // Bitwise periodic at voxel centres (exact binary fractions, so `x + C` is exact).
        for i in (0..96).step_by(7) {
            for j in (0..80).step_by(5) {
                let (x, z) = ((i as f64 + 0.5) * 0.125, (j as f64 + 0.5) * 0.125);
                let here = f(x, z).to_bits();
                assert_eq!(here, f(x + cx, z).to_bits(), "{name} ({i}, {j}) one lap in x");
                assert_eq!(here, f(x, z + cz).to_bits(), "{name} ({i}, {j}) one lap in z");
                assert_eq!(here, f(x - cx, z - 2.0 * cz).to_bits(), "{name} ({i}, {j}) laps (-1, -2)");
            }
        }
    }
}

// --- erosion -----------------------------------------------------------------------------

/// A heightfield `w × d` at 0.25 m on a torus or a ring, its surface `elevation(x, z)`, a
/// 0.3 m mantle of sediment over bedrock, and hardness `hard(x, z)`.
fn heightfield(w: usize, d: usize, wrap_z: bool, elevation: impl Fn(usize, usize) -> f64, hard: impl Fn(usize, usize) -> f64) -> Heightfield {
    let (cell, mantle) = (0.25, 0.3);
    let surface: Vec<f64> = (0..w * d).map(|i| elevation(i % w, i / w)).collect();
    Heightfield {
        width: w,
        depth: d,
        cell_m: cell,
        circumference_m: w as f64 * cell,
        wrap_z,
        bedrock_m: surface.iter().map(|e| e - mantle).collect(),
        sediment_m: vec![mantle; w * d],
        hardness: (0..w * d).map(|i| hard(i % w, i / w)).collect(),
        discharge: vec![0.0; w * d],
        spill_m: surface,
        hard_cap: vec![false; w * d],
        pool_rock: vec![i32::MAX; w * d],
        pool_spill: vec![i32::MIN; w * d],
        budget: Budget::default(),
    }
}

#[test]
fn erosion_on_a_torus_keeps_the_books_with_its_basin_on_the_corner() {
    // The basin's floor is column (0, 0): every slope into it on the -x and -z sides runs
    // through a seam, and the corner column (w-1, d-1) drains across both at once. Hardness
    // varies, so bedrock is cut unevenly.
    let (w, d) = (12usize, 10usize);
    let wrap = cubarium_voxel::Wrap::torus(w as u32, d as u32);
    let elevation = |x: usize, z: usize| {
        let (dx, dz) = (wrap.dx(0, x as i64) as f64, wrap.dz(0, z as i64) as f64);
        2.0 + 0.2 * (dx * dx + dz * dz).sqrt() + 0.03 * ((x * 7 + z * 3) % 5) as f64
    };
    let hard = |x: usize, z: usize| 0.2 + 0.1 * ((x + 2 * z) % 6) as f64;
    let start = heightfield(w, d, true, elevation, hard);
    let mut f = start.clone();
    let e = Erosion { iterations: 40, ..Erosion::DEFAULT };
    erosion::erode(&mut f, &e, 0.45, |x, z, _| hard(x, z));

    let total = |g: &Heightfield| (0..w * d).map(|i| g.bedrock_m[i] + g.sediment_m[i]).sum::<f64>();
    let (before, after) = (total(&start), total(&f));
    assert!((after - before).abs() <= 1e-9 * before, "material made or lost: {before} -> {after}");
    for i in 0..w * d {
        assert!(f.sediment_m[i] >= -1e-12, "column {i}: negative sediment {}", f.sediment_m[i]);
        assert!(f.bedrock_m[i] <= start.bedrock_m[i] + 1e-12, "column {i}: bedrock rose");
        assert!(f.bedrock_m[i].is_finite() && f.sediment_m[i].is_finite(), "column {i}: not finite");
    }
    assert!(f.budget.imbalance_m().abs() <= 1e-9 * (f.budget.removed_bedrock_m + f.budget.removed_sediment_m).max(1.0), "{:?}", f.budget);
    assert!(f.budget.removed_bedrock_m + f.budget.removed_sediment_m > 1e-3, "nothing moved, so the books prove nothing: {:?}", f.budget);
    // Something reached the floor. (That flux crosses the z seam is the implementer's wedge
    // test in erosion.rs; the floor's own gain is bounded by its basin, not its catchment, so
    // it does not tell a torus from its ring twin.)
    let gained = f.bedrock_m[0] + f.sediment_m[0] - (start.bedrock_m[0] + start.sediment_m[0]);
    assert!(gained > 0.0, "the basin floor at (0, 0) gained nothing");
}

// --- the walk gate -----------------------------------------------------------------------

/// A 0.25 m step at the fixtures' 0.25 m cells: one voxel.
const STEP_M: f64 = 0.25;

fn air(world: &mut World, x: u32, ys: std::ops::RangeInclusive<u32>, z: u32) {
    let edits: Vec<CellEdit> = ys.map(|y| CellEdit { x: i64::from(x), y, z, material: Material::Air }).collect();
    world.apply_batch(&edits);
}

#[test]
fn a_wall_all_round_z_on_the_x_seam_closes_the_gate_and_a_notch_opens_it() {
    // Floor at row 3; column x = w-1 stands to row 9 all round z. The floor crosses the z
    // seam but never the x seam; the wall's top crosses the z seam and goes nowhere in x.
    let (w, d) = (12u32, 10u32);
    let mut world = fixture::terrain(fixture::torus(w, 16, d), |x, _| if x == w - 1 { 9 } else { 3 });
    assert!(!walk::around_the_torus(&world, STEP_M), "nobody crosses the x seam: {:?}", walk::torus_routes(&world, STEP_M));
    assert!(!walk::around_the_ring(&world, STEP_M), "the generator's gate asks a torus the same");
    // A notch through the wall at z = 3, down to the floor.
    air(&mut world, w - 1, 4..=9, 3);
    assert!(walk::around_the_torus(&world, STEP_M), "{:?}", walk::torus_routes(&world, STEP_M));
}

#[test]
fn the_gate_needs_one_component_that_does_both_not_two_that_do_one_each() {
    // Every column empty to the world's floor (no face) except:
    // - P: rows 2..=4 all round x, floor at row 3. It goes round x over the x seam and never
    //   reaches the z seam.
    // - Q: columns 3..=6 of rows 8, 9 and 0, floor at row 3. It crosses the z seam and is
    //   nowhere near going round x.
    // No body stands in both, so no body can cross both seams: the gate is closed.
    let (w, d) = (12u32, 10u32);
    let in_p = |_x: u32, z: u32| (2..=4).contains(&z);
    let in_q = |x: u32, z: u32| (3..=6).contains(&x) && [8, 9, 0].contains(&z);
    let mut world = fixture::flat(fixture::torus(w, 16, d), 3);
    for z in 0..d {
        for x in 0..w {
            if !in_p(x, z) && !in_q(x, z) {
                air(&mut world, x, 0..=3, z);
            }
        }
    }
    let routes = walk::torus_routes(&world, STEP_M);
    assert_eq!(routes.len(), 2, "P and Q: {routes:?}");
    assert!(!walk::around_the_torus(&world, STEP_M), "two components each doing half: {routes:?}");
    // The bridge: one column of floor at (4, 1) joins Q's row 0 to P's row 2.
    world.apply_batch(&(0..=3).map(|y| CellEdit { x: 4, y, z: 1, material: Material::Bedrock }).collect::<Vec<_>>());
    let routes = walk::torus_routes(&world, STEP_M);
    assert_eq!(routes.len(), 1, "{routes:?}");
    assert!(walk::around_the_torus(&world, STEP_M), "{routes:?}");
}

#[test]
fn a_diagonal_staircase_is_a_way_round_and_winds_both_ways() {
    // An 8 x 8 torus of rock to row 9, with a floor at row 3 where (x - z) mod 8 is 0 or 1:
    // a two-wide diagonal band. Its only steps go +x then +z, so no row or column of floor
    // goes round on its own, but the band closes after 8 of each: a loop winding (1, 1).
    let n = 8u32;
    let world = fixture::terrain(fixture::torus(n, 16, n), |x, z| if (x + n - z) % n <= 1 { 3 } else { 9 });
    let routes = walk::torus_routes(&world, STEP_M);
    let band = routes.iter().find(|r| r.faces == 2 * n as usize).copied().unwrap_or_else(|| panic!("no band component: {routes:?}"));
    assert!(band.round_x && band.round_z && band.seam_x && band.seam_z, "{band:?}");
    assert!(walk::around_the_torus(&world, STEP_M));
}

// --- the terrarium on a torus ------------------------------------------------------------

/// Today's terrarium (the desktop preset) on a small torus, 16 m round both ways.
fn small(topology: Topology, seed: u64) -> (World, terrarium::Report) {
    let config = Config {
        width: 128,
        height: 96,
        depth: 128,
        voxel_m: 0.125,
        topology,
        seed,
        landform: Landform::Terrarium(Terrarium::DESK),
        ..Config::default()
    };
    let (world, report) = World::new_reporting(config);
    (world, report.expect("a terrarium reports its build"))
}

/// Shortest wrapped distance in columns on an axis of `n`.
fn around(a: u32, b: u32, n: u32) -> u32 {
    let o = (a + n - b) % n;
    o.min(n - o)
}

const SEEDS: [u64; 3] = [31, 47, 59];

#[test]
fn on_a_torus_no_designed_overhang_opens_onto_the_scarps_face() {
    for seed in SEEDS {
        let (world, report) = small(Topology::Torus, seed);
        let c = world.config().clone();
        let s = terrarium::scarp_row(&c);
        let v = world.view();
        let top = |x: u32, z: u32| v.surface_y(i64::from(x), z).map_or(-1, |y| y as i64);
        // The scarp's face is the profile's last row (array row s - 1) where it stands over
        // the next lap's lowland (row s). Heightfield work (noise, erosion, talus) leaves no
        // overhang there, and the finish leaves at most voxel-scale lips. An opening under
        // rock at least a metre tall (a body's height: something you see into or walk
        // through) above the lowland is a designed part, an arch's window or a hall's mouth,
        // opening onto the face.
        let face = s - 1;
        let tall = (1.0 / c.voxel_m).round() as i64;
        let open: Vec<(u32, i64, i64)> = (0..c.width)
            .filter_map(|x| {
                let (hi, lo) = (top(x, face), top(x, s));
                let solid = |y: i64| v.material_at(i64::from(x), y as u32, face).is_solid();
                // The tallest run of void under the column's top and over the lowland.
                let (mut best, mut run, mut at) = (0i64, 0i64, 0i64);
                for y in (lo + 1).max(0)..hi {
                    run = if solid(y) { 0 } else { run + 1 };
                    if run > best {
                        (best, at) = (run, y + 1 - run);
                    }
                }
                (best >= tall).then_some((x, at, best))
            })
            .collect();
        assert!(
            open.is_empty(),
            "seed {seed}: overhangs open onto the scarp's face (row {face}) in {} columns, (x, void from row, rows) {open:?}; arches {}, halls {}",
            open.len(),
            report.arches,
            report.halls
        );
    }
}

#[test]
fn on_a_torus_the_creek_runs_from_spring_to_lake_without_crossing_the_scarp() {
    for seed in SEEDS {
        let (world, report) = small(Topology::Torus, seed);
        let c = world.config().clone();
        let (w, d) = (c.width, c.depth);
        let s = terrarium::scarp_row(&c);
        let v = world.view();
        let top = |x: u32, z: u32| v.surface_y(i64::from(x), z).map_or(-1, |y| y as i64);
        // Spring first, a chain of neighbouring columns (8-neighbours, wrapped).
        let river = &report.river;
        assert!(river.len() > 1, "seed {seed}: no creek");
        let frame = |z: u32| (z + d - s) % d; // the profile row
        for p in river.windows(2) {
            let ((ax, az), (bx, bz)) = (p[0], p[1]);
            assert!(around(ax, bx, w) <= 1 && around(az, bz, d) <= 1 && p[0] != p[1], "seed {seed}: the course jumps {:?} -> {:?}", p[0], p[1]);
            // Designed: it keeps to the frame, so no step goes over the scarp's edge.
            assert!(frame(az).abs_diff(frame(bz)) <= 1, "seed {seed}: the creek crosses the scarp at {:?} -> {:?}", p[0], p[1]);
        }
        let (sx, sy, sz) = world.spring_cell().expect("a spring");
        assert!(around(sx, river[0].0, w) <= 1 && around(sz, river[0].1, d) <= 1, "seed {seed}: the spring {:?} is not at the course's head {:?}", (sx, sz), river[0]);
        let &(ex, ez) = river.last().unwrap();
        assert!(
            world.lake_drain().iter().any(|&(x, _, z)| around(x, ex, w) <= 1 && around(z, ez, d) <= 1),
            "seed {seed}: the course ends at {:?}, away from the lake",
            (ex, ez)
        );
        // Water from the spring runs the course: no column of it stands higher than the
        // spring's pool can brim (a row over the spring cell).
        let high = river.iter().map(|&(x, z)| top(x, z) + 1).max().unwrap();
        assert!(high <= i64::from(sy) + 1, "seed {seed}: the course rises to row {high}, the spring is at row {sy}");
    }
}

#[test]
fn the_ring_keeps_its_unrolled_frame_and_its_creek_off_the_seam() {
    let (world, report) = small(Topology::Ring, 31);
    let c = world.config().clone();
    assert_eq!(terrarium::scarp_row(&c), 0, "a ring's frame is the array");
    assert!(!Plane::of(&c).wraps_z(), "a ring's noise does not wrap z");
    assert!(report.river.len() > 1, "no creek");
    // The ring's course never steps round the seam (column w - 1 to 0), as it never has.
    for p in report.river.windows(2) {
        assert!(p[0].0.abs_diff(p[1].0) <= 1, "the ring's creek runs round the seam at {:?} -> {:?}", p[0], p[1]);
    }
}
