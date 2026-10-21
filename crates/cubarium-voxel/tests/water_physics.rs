//! **Physical checks on the surface water** (PIPES-TESTS, 2026-10-20), written before the
//! virtual-pipes rewrite from Astra's review
//! (`design/7_Research/astra-water-flow-review-2026-10-20.md`, "Proposed invariants" and
//! the six checks at its end).
//!
//! Every expectation here comes from hydraulics or a conservation law worked out in the
//! comments, never from what the solver happens to produce. Each fixture is a small
//! bedrock world (`World::empty`, bedrock everywhere solid, so no pore storage and no
//! infiltration), at the live cell size of 0.125 m, with every knob the water law reads
//! set explicitly in [`cfg`]. Water comes in only through `Command::AddWater`, so the
//! ledger's `user_in` is the whole inflow and `stored - expected` is the conservation
//! residual (check 8, asserted in every fixture through [`assert_conserved`]).
//!
//! Tests today's law fails carry `#[ignore = "fails on today's law ..."]` with the value
//! measured on main 6c312751; run them with `--run-ignored all`.

use cubarium_voxel::{Command, Config, DT, Material, World};

/// Live cell size: 0.125 m, so one cell holds 1/512 m³.
const VOXEL_M: f64 = 0.125;
const CELL_M3: f64 = VOXEL_M * VOXEL_M * VOXEL_M;
/// One tick's worth of seconds, as ticks per second.
const HZ: f64 = 1.0 / DT;

/// The retention allowance: water an unsourced exposed surface may keep as a film, metres.
/// A millimetre is the order a wetted rock face holds by surface tension, and it is under a
/// hundredth of a cell (0.008 cells), so any macroscopic pool fails it by orders of magnitude.
const FILM_M: f64 = 1e-3;

fn cfg(width: u32, height: u32, depth: u32, substeps: u32) -> Config {
    Config {
        width,
        height,
        depth,
        voxel_m: VOXEL_M,
        seed: 7,
        water_substeps: substeps,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        // No per-substep cap and no deadband: both are numerical aids of today's exchange,
        // and every tolerance below is far wider than either would leave behind.
        free_transfer_cap: 0.0,
        free_flow_deadband: 0.0,
        water_sleep: cubarium_voxel::WaterSleep {
            enabled: false,
            ..cubarium_voxel::WaterSleep::default()
        },
        ..Config::default()
    }
}

/// Solid bedrock in column `(x, z)` from `y = 0` up to and including `top`.
fn bed(w: &mut World, x: i64, z: u32, top: u32) {
    for y in 1..=top {
        w.apply(Command::SetMaterial {
            x,
            y,
            z,
            material: Material::Bedrock,
        });
    }
}

/// `bed` across the whole depth.
fn bed_all(w: &mut World, x: i64, top: u32) {
    for z in 0..w.config().depth {
        bed(w, x, z, top);
    }
}

/// Pour `cells` of water into column `(x, z)` from its lowest void upward, as if it had
/// already settled there. Returns the m³ accepted.
fn pour(w: &mut World, x: i64, z: u32, cells: f64) -> f64 {
    let mut left = cells * CELL_M3;
    let mut got = 0.0;
    for y in 0..w.config().height {
        if left <= 1e-15 {
            break;
        }
        let a = w.apply(Command::AddWater {
            x,
            y,
            z,
            volume_m3: left,
        });
        left -= a;
        got += a;
    }
    got
}

/// Water in column `(x, z)`, cells.
fn column(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    (0..w.config().height).map(|y| v.free_at(x, y, z)).sum()
}

/// Water over a set of x columns (all z), cells.
fn columns(w: &World, xs: impl IntoIterator<Item = i64>) -> f64 {
    let depth = w.config().depth;
    xs.into_iter()
        .map(|x| (0..depth).map(|z| column(w, x, z)).sum::<f64>())
        .sum()
}

/// Free-surface head of a wet column over a bed whose top solid row is `bed_top`: the bed
/// plus the water standing on it, in cells.
fn head(w: &World, x: i64, z: u32, bed_top: u32) -> f64 {
    bed_top as f64 + 1.0 + column(w, x, z)
}

/// **Check 8, conservation**: stored − initial − net in stays at rounding. Relative 1e-9 of
/// the larger of what is stored and what came in, floored at a cell's 1e-9.
fn assert_conserved(w: &World, what: &str) {
    let v = w.view();
    let stored = v.stored_m3();
    let residual = stored - v.ledger.expected_stored();
    let scale = stored.max(v.ledger.user_in).max(CELL_M3);
    assert!(
        residual.abs() <= 1e-9 * scale,
        "{what}: ledger residual {residual:e} m³ against {stored} m³ stored"
    );
}

// ---------------------------------------------------------------- 1. a crest drains

/// Bed top row of a convex crest at `x`: peak at `PEAK_X`, falling 1, 1, 2, 2, 3, 3 cells
/// per column away from it (each drop at least the one before, so every column is above
/// both its outward neighbours and the profile is convex), then a valley on the floor that
/// wraps round the ring and can hold everything.
const PEAK_X: i64 = 20;
const CREST_HALF: i64 = 6;
fn crest_bed(x: i64) -> Option<u32> {
    let drop = [0, 1, 2, 4, 6, 9, 12];
    let d = (x - PEAK_X).unsigned_abs() as usize;
    drop.get(d).map(|k| 14 - k)
}

/// A 40-column ring two cells deep (0.25 m), with a 5 cm film (0.4 cells) on every crest
/// column and no source of any kind.
fn crest(substeps: u32) -> World {
    let mut w = World::empty(cfg(40, 20, 2, substeps));
    for x in PEAK_X - CREST_HALF..=PEAK_X + CREST_HALF {
        let top = crest_bed(x).unwrap();
        bed_all(&mut w, x, top);
        for z in 0..2 {
            pour(&mut w, x, z, 0.4);
        }
    }
    w
}

fn crest_water_cells(w: &World) -> f64 {
    columns(w, PEAK_X - CREST_HALF..=PEAK_X + CREST_HALF)
}

/// **An unsourced convex crest drains to a film** (Astra invariant: "An unsourced exposed
/// crest drains to a negligible retained film"). Wrysk's hill held water 1–2 voxels deep on
/// its crest; with nothing feeding it and every neighbour lower, the crest has nothing to
/// hold water with. Physical scale: a 5 cm sheet at Manning n = 0.1 on slopes of 1:1 and
/// steeper runs at v = h^(2/3) S^(1/2) / n ≈ 1.4 m/s and leaves the 0.75 m flank in about
/// half a second; ten seconds is twenty times that. Defect caught: a crest that keeps a pool (a
/// drive that dies on thin water, a deadband or minimum spread that strands a sheet).
#[test]
fn an_unsourced_convex_crest_drains_to_a_film_in_ten_seconds() {
    let mut w = crest(4);
    let start = crest_water_cells(&w);
    assert!(start > 10.0, "fixture poured only {start} cells");
    for _ in 0..(10.0 * HZ) as u32 {
        w.step();
    }
    let area_cells = ((2 * CREST_HALF + 1) * 2) as f64;
    let left_m = crest_water_cells(&w) / area_cells * VOXEL_M;
    assert!(
        left_m <= FILM_M,
        "after 10 s the crest still holds {:.3} mm of water over its area (allowance {} mm)",
        left_m * 1e3,
        FILM_M * 1e3
    );
    // All of it is somewhere: what left the crest is in the valley, none was lost.
    assert_conserved(&w, "crest");
}

// ---------------------------------------------------------------- 2. a bowl holds its storage

/// A four-column bowl (x = 8..=11) on a bed at row 2, closed by a high wall at x = 7 (top
/// row 9) and a low sill at x = 12 (top row 5), with a floor-level valley beyond the sill
/// that wraps round to the wall. Geometric storage below the sill top: rows 3..=5, three
/// cells per column, 4 × 2 × 3 = 24 cells.
const BOWL: std::ops::RangeInclusive<i64> = 8..=11;
const BOWL_BED: u32 = 2;
const SILL_TOP: u32 = 5;
const BOWL_STORAGE_CELLS: f64 = 4.0 * 2.0 * (SILL_TOP - BOWL_BED) as f64;

fn bowl() -> World {
    let mut w = World::empty(cfg(24, 14, 2, 4));
    bed_all(&mut w, 7, 9);
    for x in BOWL {
        bed_all(&mut w, x, BOWL_BED);
    }
    bed_all(&mut w, 12, SILL_TOP);
    w
}

fn outside_bowl_cells(w: &World) -> f64 {
    columns(w, (0..24).filter(|x| !BOWL.contains(x)))
}

/// **Water that has not reached a sill never crosses it, and connected water levels.**
/// 1.8 cells heaped in one bowl column, head 4.8 cells, below the sill top at 6: the heap
/// spreads over the bowl (0.45 cells in each column, a common surface at 3.45) and nothing
/// may reach the valley, not even a sliver. Defect caught: flow through or over a wall the
/// water never reached (a pipe that ignores the face's sill, momentum that overshoots it),
/// or a bowl that does not level.
#[test]
fn water_below_the_sill_stays_in_the_bowl_and_levels() {
    let mut w = bowl();
    for z in 0..2 {
        pour(&mut w, 8, z, 1.8);
    }
    for _ in 0..(10.0 * HZ) as u32 {
        w.step();
    }
    let outside = outside_bowl_cells(&w);
    assert!(outside < 1e-9, "{outside:e} cells crossed an unreached sill");
    let heads: Vec<f64> = BOWL
        .flat_map(|x| (0..2).map(move |z| (x, z)))
        .map(|(x, z)| head(&w, x, z, BOWL_BED))
        .collect();
    let (lo, hi) = heads
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), &h| (a.min(h), b.max(h)));
    // One millimetre of spread, the film allowance, after ten seconds of levelling 0.5 m.
    assert!(
        (hi - lo) * VOXEL_M <= FILM_M,
        "bowl surface spread {:.3} mm (heads {lo:.4}..{hi:.4} cells)",
        (hi - lo) * VOXEL_M * 1e3
    );
    assert!((hi - 3.45).abs() < 0.01, "bowl level {hi} cells, expected 3.45");
    assert_conserved(&w, "bowl below sill");
}

/// **A bowl filled past its sill keeps exactly its geometric storage.** 4.5 cells poured into
/// every bowl column (level 7.5, 1.5 cells over the sill top, under the high wall's 10).
/// The excess has to leave over the sill; the storage below the sill top has nowhere to go.
///
/// Two-sided, with different tolerances on each side, because the physics is one-sided:
/// - **below**: the bowl may never hold less than its storage. Draining it requires water to
///   leave through a wall or from below the crest of the face it crosses. Rounding only
///   (1e-6 cells per bowl column).
/// - **above**: the head over a weir decays as a power law and reaches zero only in infinite
///   time. For a free overfall, q = 1.7 H^1.5 per metre of crest; over this 0.25 m crest from
///   a 0.125 m² bowl, H^-0.5 grows by 1.7 per second, so from H = 0.19 m it is under 1 mm by
///   about 17 s. At 30 s, allow the film (1 mm) over the bowl.
///
/// Defect caught: a sill that leaks (bowl ends low), or one that dams more than its height
/// (a stranded surcharge, the "water deeper on the crest" symptom in miniature).
#[test]
fn an_overfull_bowl_keeps_exactly_its_storage_below_the_sill() {
    let mut w = bowl();
    for x in BOWL {
        for z in 0..2 {
            pour(&mut w, x, z, 4.5);
        }
    }
    for _ in 0..(30.0 * HZ) as u32 {
        w.step();
    }
    let held = columns(&w, BOWL);
    let tight = 1e-6 * 8.0;
    assert!(
        held >= BOWL_STORAGE_CELLS - tight,
        "the bowl drained below its sill: holds {held} cells of {BOWL_STORAGE_CELLS}"
    );
    let film_cells = FILM_M / VOXEL_M * 8.0;
    assert!(
        held <= BOWL_STORAGE_CELLS + film_cells,
        "after 30 s the bowl still holds {:.3} mm over its sill (allowance {} mm)",
        (held - BOWL_STORAGE_CELLS) / 8.0 * VOXEL_M * 1e3,
        FILM_M * 1e3
    );
    assert_conserved(&w, "overfull bowl");
}

// ---------------------------------------------------------------- 3, 4, 7. a steady stream

/// The reach: 1 m wide (8 cells in z between the no-flow front and back walls), on a 1:4
/// staircase — one cell of fall every four columns — from x = 2 to x = 49 (48 columns, 6 m,
/// 12 cells = 1.5 m of fall), bed top row 22 at the head. A high wall at x = 0..=1 stops water
/// going upstream round the ring. Beyond the last tread, a floor-level pit (x = 50..=63) holds
/// 14 × 8 × 10 = 1120 cells, more than 30 s of the largest inflow (42.4 L/s × 30 s = 651 cells).
const REACH_START: i64 = 2;
const REACH_LEN: i64 = 48;
const STREAM_WIDTH_Z: u32 = 8;
const STREAM_SLOPE: f64 = 0.25;

fn reach_bed(x: i64) -> u32 {
    22 - ((x - REACH_START) / 4) as u32
}

struct Stream {
    /// Mean water depth over the measured reach, metres, averaged over the last 5 s.
    depth_m: f64,
    /// The same over the 5 s before, for the steadiness check.
    depth_before_m: f64,
    /// Volume that reached the pit in the last 5 s, m³.
    outflow_m3: f64,
}

/// Run the reach at `q_m3_s`, delivered every tick spread evenly over the eight top-of-reach
/// columns (the spring's own once-a-tick delivery, but across the width, so the stream is
/// born uniform), for 30 s. The measured reach is x = 10..=41: eight columns clear of the
/// source and eight clear of the last lip. Depth is water volume over plan area, which is
/// the depth of a supported stream and is not fooled by how a cell's water is stacked.
fn stream(q_m3_s: f64, substeps: u32) -> (Stream, World) {
    let mut w = World::empty(cfg(64, 32, STREAM_WIDTH_Z, substeps));
    for x in 0..=1 {
        bed_all(&mut w, x, 30);
    }
    for x in REACH_START..REACH_START + REACH_LEN {
        bed_all(&mut w, x, reach_bed(x));
    }
    let per_column_cells = q_m3_s * DT / CELL_M3 / STREAM_WIDTH_Z as f64;
    let measured = (REACH_START + 8)..=(REACH_START + REACH_LEN - 9);
    let area_cells = (measured.clone().count() as u32 * STREAM_WIDTH_Z) as f64;
    let pit = || (REACH_START + REACH_LEN)..64;
    let ticks = (30.0 * HZ) as u32;
    let window = (5.0 * HZ) as u32;
    let (mut now, mut before) = (0.0, 0.0);
    let mut pit_at_window = 0.0;
    for t in 0..ticks {
        for z in 0..STREAM_WIDTH_Z {
            let got = pour(&mut w, REACH_START, z, per_column_cells);
            assert!(
                (got / CELL_M3 - per_column_cells).abs() < 1e-9,
                "the source column refused water"
            );
        }
        w.step();
        if t == ticks - window {
            pit_at_window = columns(&w, pit());
        }
        let d = columns(&w, measured.clone()) / area_cells * VOXEL_M;
        if t >= ticks - window {
            now += d;
        } else if t >= ticks - 2 * window {
            before += d;
        }
    }
    let out = Stream {
        depth_m: now / window as f64,
        depth_before_m: before / window as f64,
        outflow_m3: (columns(&w, pit()) - pit_at_window) * CELL_M3,
    };
    (out, w)
}

/// **Manning normal depth** of a rectangular channel B wide at slope S and roughness n,
/// carrying Q: solves Q = (1/n) A R^(2/3) S^(1/2), A = B h, R = B h / (B + 2 h), by bisection.
/// An independent reference, not the solver's law. At Q = 10.6 L/s, B = 1 m, S = 0.25,
/// n = 0.1: h ≈ 2.53 cm (the wide-channel R ≈ h shortcut gives 2.49 cm).
fn manning_depth(q: f64, b: f64, s: f64, n: f64) -> f64 {
    let carried = |h: f64| {
        let a = b * h;
        let r = a / (b + 2.0 * h);
        a * r.powf(2.0 / 3.0) * s.sqrt() / n
    };
    let (mut lo, mut hi) = (0.0, 10.0);
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if carried(mid) < q {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

const Q_STREAM: f64 = 0.0106;
const N_ROUGH: f64 = 0.1;

/// The stream is through-flowing and not still filling or emptying: the pit takes in what
/// the source puts out (within 10 % over 5 s), and the reach's mean depth moved by under
/// 10 % between the last two 5 s windows. Without this, a depth reading means nothing.
fn assert_steady(s: &Stream, q: f64, what: &str) {
    let expect = q * 5.0;
    assert!(
        (s.outflow_m3 - expect).abs() <= 0.1 * expect,
        "{what}: not through-flowing — {:.4} m³ reached the pit in the last 5 s, the source put in {expect:.4}",
        s.outflow_m3
    );
    assert!(
        (s.depth_m - s.depth_before_m).abs() <= 0.1 * s.depth_m,
        "{what}: not settled — mean depth {:.2} cm, {:.2} cm 5 s earlier",
        s.depth_m * 100.0,
        s.depth_before_m * 100.0
    );
}

/// **A 10.6 L/s stream on a 1:4 slope runs a few centimetres deep** (Astra invariant: "Depth
/// adjusts so a specified Q can be carried by the wetted cross-section"; Wrysk's hill stood
/// 1–2 voxels deep).
///
/// The bound is 3 × the Manning normal depth at n = 0.1, i.e. 3 × 2.53 cm = 7.6 cm. Why:
/// n = 0.1 is already rough-channel territory (boulder beds; clean rock channels run
/// 0.03–0.05), which absorbs the staircase bed acting as roughness; the factor of three
/// allows for the once-a-tick source pulse and for Froude ≈ 2 flow that Manning's uniform
/// assumption does not strictly cover. And it sits **below one voxel** (12.5 cm), so the
/// reported symptom — a stream a voxel or two deep — fails it outright.
///
/// Upper bound only, as briefed. Today's law passes it on this wide reach by running *thin*:
/// 0.53 cm, under the Manning depth even for glass-smooth n = 0.01 (0.63 cm), a 2 m/s sheet.
#[test]
fn a_ten_litre_stream_on_a_one_in_four_slope_runs_a_few_centimetres_deep() {
    let (s, w) = stream(Q_STREAM, 4);
    assert_steady(&s, Q_STREAM, "10.6 L/s");
    let h_n = manning_depth(Q_STREAM, 1.0, STREAM_SLOPE, N_ROUGH);
    assert!((h_n - 0.0253).abs() < 5e-4, "reference depth {h_n}");
    assert!(
        s.depth_m <= 3.0 * h_n,
        "stream runs {:.2} cm deep; bound 3 × Manning {:.2} cm = {:.2} cm",
        s.depth_m * 100.0,
        h_n * 100.0,
        3.0 * h_n * 100.0
    );
    assert_conserved(&w, "stream 10.6 L/s");
}

/// **The same stream is not thinner than friction allows.** The lower half of the check above
/// (parent, 2026-10-20): no natural bed is smoother than Manning n = 0.01 (glass, finished
/// cement), so a stream running thinner than its n = 0.01 normal depth is moving faster than
/// any friction law lets it. Today's law runs 10.6 L/s at 2 m/s whatever the depth.
#[test]
#[ignore = "fails on today's law (Astra F1): 0.53 cm deep, under the 0.63 cm Manning depth at glass-smooth n = 0.01"]
fn a_ten_litre_stream_on_a_one_in_four_slope_is_no_thinner_than_glass_smooth_friction() {
    let (s, w) = stream(Q_STREAM, 4);
    assert_steady(&s, Q_STREAM, "10.6 L/s");
    let h_glass = manning_depth(Q_STREAM, 1.0, STREAM_SLOPE, 0.01);
    assert!(
        s.depth_m >= h_glass,
        "stream runs {:.2} cm deep; glass-smooth Manning depth is {:.2} cm",
        s.depth_m * 100.0,
        h_glass * 100.0
    );
    assert_conserved(&w, "stream 10.6 L/s");
}

/// **Conveyance grows with depth.** Four times the discharge on the same reach must deepen
/// the stream by clearly less than four times: in any law where the flowing section carries
/// more per unit depth as it deepens, Q ∝ h^m with m > 1 and depth grows as 4^(1/m) (Manning
/// m = 5/3: 2.30×; Chézy m = 3/2: 2.52×, the least depth-sensitive turbulent friction law).
/// A depth-independent face capacity — velocity the same at any depth, m = 1 — gives exactly
/// 4×, so the brief's "< 4" alone would pass it on rounding. The bound is 3.2× (m ≥ 1.19):
/// 27 % over Chézy for discretisation, well clear of m = 1. The stream must also actually
/// deepen (ratio > 1): more water cannot run thinner.
#[test]
#[ignore = "fails on today's law (Astra F1): 0.530 cm deep at 10.6 L/s, 2.120 cm at 42.4 L/s, ratio 4.00 \
            — the same 2 m/s at any depth"]
fn quadrupling_the_inflow_deepens_the_stream_by_less_than_four_times() {
    let (s1, w1) = stream(Q_STREAM, 4);
    let (s4, w4) = stream(4.0 * Q_STREAM, 4);
    assert_steady(&s1, Q_STREAM, "10.6 L/s");
    assert_steady(&s4, 4.0 * Q_STREAM, "42.4 L/s");
    let ratio = s4.depth_m / s1.depth_m;
    assert!(
        ratio > 1.0 && ratio <= 3.2,
        "depth {:.3} cm at Q, {:.3} cm at 4Q: ratio {ratio:.4} (Manning 2.30, bound 3.2)",
        s1.depth_m * 100.0,
        s4.depth_m * 100.0
    );
    assert_conserved(&w1, "stream Q");
    assert_conserved(&w4, "stream 4Q");
}

/// **Halving the timestep leaves the physics alone** (Astra invariant: "Reducing dt ...
/// converges to the same physical solution"; finding 5: today's per-substep coefficient
/// doubles capacity with the substep count). Substeps 4 → 8 halve the hydraulic step from
/// 12.5 ms to 6.25 ms. Two readings must each move by at most 15 %: the steady stream's depth,
/// and the volume the crest has shed at 0.25 s — half the ~0.5 s drain time worked out for
/// check 1, so mid-drain where a speed change shows (by 10 s both would read "drained").
///
/// Why 15 %: a consistent first-order scheme's error is proportional to the step; the
/// flow's own time scale here is a cell over a stream speed of about 1 m/s, ≈ 0.1 s, so the
/// 12.5 ms step carries an error of order 12.5 ms / 0.1 s ≈ 12 %, and the change on halving it
/// is about half the coarse error. 15 % passes any convergent scheme at this resolution and
/// fails a law whose transport rate is set per substep (a 2× change).
#[test]
#[ignore = "fails on today's law (Astra F5): stream depth 0.53 -> 0.26 cm (-50 %) at 8 substeps; \
            the crest part passes (shed by 0.25 s 10.00 -> 10.40 cells, +4 %)"]
fn halving_the_timestep_changes_stream_depth_and_crest_drainage_by_under_fifteen_percent() {
    let (coarse, wc) = stream(Q_STREAM, 4);
    let (fine, wf) = stream(Q_STREAM, 8);
    assert_steady(&coarse, Q_STREAM, "4 substeps");
    assert_steady(&fine, Q_STREAM, "8 substeps");
    let depth_change = (fine.depth_m - coarse.depth_m).abs() / coarse.depth_m;

    let shed = |substeps: u32| {
        let mut w = crest(substeps);
        let start = crest_water_cells(&w);
        for _ in 0..(0.25 * HZ) as u32 {
            w.step();
        }
        assert_conserved(&w, "crest at 0.25 s");
        start - crest_water_cells(&w)
    };
    let (shed4, shed8) = (shed(4), shed(8));
    assert!(shed4 > 0.0, "nothing left the crest in 0.25 s");
    let shed_change = (shed8 - shed4).abs() / shed4;
    assert!(
        depth_change <= 0.15 && shed_change <= 0.15,
        "stream depth {:.2} → {:.2} cm ({:.0} %); crest shed by 0.25 s {shed4:.3} → {shed8:.3} cells ({:.0} %)",
        coarse.depth_m * 100.0,
        fine.depth_m * 100.0,
        depth_change * 100.0,
        shed_change * 100.0
    );
    assert_conserved(&wc, "stream 4 substeps");
    assert_conserved(&wf, "stream 8 substeps");
}

// ---------------------------------------------------------------- 5. a second outlet

/// A tank column (x = 10, bed top row 10) held at 0.6 cells (7.5 cm) of water by topping it
/// back up after every tick. Exit 1, always: a ten-row drop on its right into a
/// floor-level pit (x = 11..=20, walled at x = 21). Exit 2, optional: on its left, a flat
/// channel at the tank's own bed level (x = 4..=9) whose water therefore stands only slightly
/// below the tank's, ending in a drop at x = 3 into a second pit (x = 22..=31 and 0..=3 round
/// the ring). Without exit 2, x = 9 is a wall above the tank's head. One cell deep, so every
/// exit leaves the same column. Returns the volume that left the tank over ticks 10..60.
fn tank_outflow(second_exit: bool) -> (f64, World) {
    let mut w = World::empty(cfg(32, 16, 1, 4));
    const TANK: i64 = 10;
    const TANK_BED: u32 = 10;
    const HOLD: f64 = 0.6;
    bed(&mut w, TANK, 0, TANK_BED);
    bed(&mut w, 21, 0, 14);
    if second_exit {
        for x in 4..=9 {
            bed(&mut w, x, 0, TANK_BED);
        }
    } else {
        bed(&mut w, 9, 0, 14);
    }
    let mut out = 0.0;
    for t in 0..60 {
        let short = HOLD - column(&w, TANK, 0);
        assert!(short >= -1e-12, "water came back into the tank: {short}");
        let added = pour(&mut w, TANK, 0, short) / CELL_M3;
        if t >= 10 {
            out += added;
        }
        w.step();
    }
    (out, w)
}

/// **A second outlet never reduces total outflow** (Astra invariant: "adding a downhill
/// outlet must not reduce existing unconstrained conductance"; finding 1's divisor: opening a
/// tiny second escape nearly halves the first). The tank's head is held, so exit 1 sees the
/// same driving head either way, and exit 2 can only add a parallel path: total outflow with
/// both is at least that with one. 1 % slack for the once-a-tick top-up, which lets a faster
/// draining tank sit fractionally lower between top-ups. Defect caught: dividing a column's
/// outflow among its exits instead of adding their conductances.
#[test]
#[ignore = "fails on today's law (Astra F1 divisor): two exits pass 25.34 cells over 2.5 s, \
            one exit alone 28.13 (0.90x)"]
fn a_second_outlet_never_reduces_total_outflow() {
    let (one, w1) = tank_outflow(false);
    let (two, w2) = tank_outflow(true);
    assert!(one > 0.0, "nothing left the tank through its one exit");
    assert!(
        two >= 0.99 * one,
        "one exit passes {one:.3} cells over 2.5 s, two exits {two:.3} ({:.2}x)",
        two / one
    );
    assert_conserved(&w1, "tank, one exit");
    assert_conserved(&w2, "tank, two exits");
}

// ---------------------------------------------------------------- 6. a lake at rest

/// **A lake at rest over stepped ground stays at rest** (Astra invariant: "a resting lake
/// over steps stays resting"; a well-balanced scheme's defining property). A closed box
/// (walls at x = 0 and x = 13), two cells deep, its floor in steps of 1 to 5 rows with a shore
/// at row 6 that stands above the water, filled to a common surface at 6.5 cells (row 6 half
/// full). Over 1000 ticks (50 s) no cell's water may change by more than 1e-9 of a cell and the
/// surface spread stays under 1e-9 cells. Exactly level water has zero driving gradient
/// everywhere; anything that moves it is the scheme inventing a force (a bed-slope source
/// that does not cancel the pressure term over a step, momentum seeded from nothing,
/// sub-cell rounding of the head).
#[test]
fn a_lake_at_rest_over_stepped_ground_stays_at_rest_for_a_thousand_ticks() {
    let mut w = World::empty(cfg(14, 12, 2, 4));
    bed_all(&mut w, 0, 11);
    bed_all(&mut w, 13, 11);
    let floor = [1u32, 2, 3, 3, 5, 4, 2, 1, 4, 6, 6, 5];
    for (i, &top) in floor.iter().enumerate() {
        let x = i as i64 + 1;
        bed_all(&mut w, x, top);
        if top < 6 {
            for z in 0..2 {
                pour(&mut w, x, z, (6.5 - (top as f64 + 1.0)).max(0.0));
            }
        }
    }
    let snapshot = |w: &World| -> Vec<f64> {
        let v = w.view();
        let mut out = Vec::new();
        for x in 0..14 {
            for z in 0..2 {
                for y in 0..12 {
                    out.push(v.free_at(x, y, z));
                }
            }
        }
        out
    };
    let before = snapshot(&w);
    for _ in 0..1000 {
        w.step();
    }
    let after = snapshot(&w);
    let moved = before
        .iter()
        .zip(&after)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(moved <= 1e-9, "a cell of the resting lake changed by {moved:e} cells");
    let mut heads = Vec::new();
    for (i, &top) in floor.iter().enumerate() {
        if top < 6 {
            for z in 0..2 {
                heads.push(head(&w, i as i64 + 1, z, top));
            }
        }
    }
    let spread = heads.iter().cloned().fold(f64::MIN, f64::max)
        - heads.iter().cloned().fold(f64::MAX, f64::min);
    assert!(spread <= 1e-9, "the lake surface spread to {spread:e} cells");
    // The shore stayed dry.
    for x in [10i64, 11] {
        for z in 0..2 {
            assert!(column(&w, x, z) == 0.0, "water climbed onto the shore at {x},{z}");
        }
    }
    assert_conserved(&w, "lake at rest");
}

// ---------------------------------------------------------------- 9. a sealed flooded tunnel

/// **A long sealed flooded tunnel levels its two shafts** (Astra finding 2, its exact
/// counterexample, in cells: `voxel_m` 1 m here because the finding is stated in cells).
/// Open shafts at x = 1 and x = 14 joined only through full water at y = 1 over x = 2..=13;
/// solid above the tunnel over x = 2..=13 up to the world top; walls at x = 0 and x = 15. Left
/// shaft head 3.5 cells, right 2.5. Connected water at rest has one hydraulic head: the 2
/// cells standing in the shafts above the tunnel roof line share out to 1.0 each, both heads
/// 3.0. Ten seconds is generous for a 12 m pressurised pipe.
#[test]
#[ignore = "caves keep the old confined rule; separate package"]
fn a_long_sealed_flooded_tunnel_levels_its_shafts() {
    let mut c = cfg(16, 8, 1, 4);
    c.voxel_m = 1.0;
    let mut w = World::empty(c);
    bed(&mut w, 0, 0, 7);
    bed(&mut w, 15, 0, 7);
    for x in 2..=13 {
        for y in 2..8 {
            w.apply(Command::SetMaterial {
                x,
                y,
                z: 0,
                material: Material::Bedrock,
            });
        }
        w.apply(Command::AddWater {
            x,
            y: 1,
            z: 0,
            volume_m3: 1.0,
        });
    }
    let add = |w: &mut World, x: i64, cells: f64| {
        let mut left = cells;
        for y in 1..8 {
            left -= w.apply(Command::AddWater {
                x,
                y,
                z: 0,
                volume_m3: left,
            });
        }
    };
    add(&mut w, 1, 2.5);
    add(&mut w, 14, 1.5);
    for _ in 0..(10.0 * HZ) as u32 {
        w.step();
    }
    let (l, r) = (1.0 + column(&w, 1, 0), 1.0 + column(&w, 14, 0));
    assert!(
        (l - 3.0).abs() < 0.01 && (r - 3.0).abs() < 0.01,
        "shaft heads {l:.4} and {r:.4} cells, both should be 3.0"
    );
    assert_conserved(&w, "sealed tunnel");
}
