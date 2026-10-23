//! Periodic metre-space channels. Smoothing is accepted only when the complete
//! raster course remains simple and admits incision without filling or sill cuts.
use super::Settings;
use anyhow::{Result, bail, ensure};
use cubarium_rules::wrap::Wrap;

#[derive(Debug)]
pub(super) struct Course {
    pub columns: Vec<usize>,
    pub distance_m: Vec<f64>,
    pub minimum: Vec<f64>,
    /// Dense samples of the accepted curve, paired with their course column.
    pub samples: Vec<([f64; 2], usize, f64)>,
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}
fn mix(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}
fn column(wrap: Wrap, cell: f64, p: [f64; 2]) -> usize {
    let (x, z) = wrap
        .col((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64)
        .unwrap();
    (z * wrap.width + x) as usize
}

/// Keep meaningful bends without adding interpolation knots along grid-aligned
/// runs. Repeated collinear knots would pin the spline back onto a ruled line.
fn controls(points: &[[f64; 2]], tolerance: f64) -> Vec<[f64; 2]> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut pending = vec![(0, points.len() - 1)];
    while let Some((first, last)) = pending.pop() {
        let a = points[first];
        let b = points[last];
        let length2 = distance(a, b).powi(2);
        let mut furthest = None;
        let mut error = tolerance;
        for (i, &p) in points.iter().enumerate().take(last).skip(first + 1) {
            let t = if length2 > 0.0 {
                ((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / length2
            } else {
                0.0
            };
            let deviation = distance(p, mix(a, b, t.clamp(0.0, 1.0)));
            if deviation > error {
                error = deviation;
                furthest = Some(i);
            }
        }
        if let Some(i) = furthest {
            keep[i] = true;
            pending.push((first, i));
            pending.push((i, last));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(&p, keep)| keep.then_some(p))
        .collect()
}

/// Natural cubic derivatives couple the whole course, so a straight grid run
/// between bends does not survive as a ruled segment. Shared Hermite tangents
/// keep the curve C1 even when clearance requires less overshoot. Endpoints stay
/// fixed; all knot distances and derivatives are in metres.
pub(super) fn smooth(points: &[[f64; 2]], tension: f64, cell: f64) -> Vec<[f64; 2]> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let h: Vec<_> = points.windows(2).map(|p| distance(p[0], p[1])).collect();
    let mut second = vec![[0.0; 2]; n];
    let mut diagonal = vec![1.0; n];
    let mut upper = vec![0.0; n];
    for i in 1..n - 1 {
        let lower = h[i - 1] / diagonal[i - 1];
        diagonal[i] = 2.0 * (h[i - 1] + h[i]) - lower * upper[i - 1];
        upper[i] = h[i];
        for axis in 0..2 {
            second[i][axis] = 6.0
                * ((points[i + 1][axis] - points[i][axis]) / h[i]
                    - (points[i][axis] - points[i - 1][axis]) / h[i - 1])
                - lower * second[i - 1][axis];
        }
    }
    for i in (1..n - 1).rev() {
        for axis in 0..2 {
            second[i][axis] = (second[i][axis] - upper[i] * second[i + 1][axis]) / diagonal[i];
        }
    }
    let mut tangent = vec![[0.0; 2]; n];
    for i in 0..n - 1 {
        for axis in 0..2 {
            tangent[i][axis] = ((points[i + 1][axis] - points[i][axis]) / h[i]
                - h[i] * (2.0 * second[i][axis] + second[i + 1][axis]) / 6.0)
                * tension;
        }
    }
    for axis in 0..2 {
        tangent[n - 1][axis] = ((points[n - 1][axis] - points[n - 2][axis]) / h[n - 2]
            + h[n - 2] * (second[n - 2][axis] + 2.0 * second[n - 1][axis]) / 6.0)
            * tension;
    }
    let mut out = vec![points[0]];
    for i in 0..n - 1 {
        // Numerical tessellation only: eight samples per voxel edge.
        let steps = (h[i] / (cell * 0.125)).ceil().max(2.0) as usize;
        for k in 1..=steps {
            let t = k as f64 / steps as f64;
            let t2 = t * t;
            let t3 = t2 * t;
            let mut p = [0.0; 2];
            for axis in 0..2 {
                p[axis] = (2.0 * t3 - 3.0 * t2 + 1.0) * points[i][axis]
                    + (t3 - 2.0 * t2 + t) * h[i] * tangent[i][axis]
                    + (-2.0 * t3 + 3.0 * t2) * points[i + 1][axis]
                    + (t3 - t2) * h[i] * tangent[i + 1][axis];
            }
            out.push(p);
        }
    }
    out
}

/// Subcell sampling preserves every polyline vertex; resampling only at regular
/// intervals would silently replace bends with chords near protected ground.
fn dense(points: &[[f64; 2]], cell: f64) -> Vec<([f64; 2], f64)> {
    let mut out = vec![(points[0], 0.0)];
    let mut arc = 0.0;
    for edge in points.windows(2) {
        let length = distance(edge[0], edge[1]);
        let steps = (length / (cell * 0.25)).ceil().max(1.0) as usize;
        let mut breaks: Vec<_> = (0..=steps).map(|k| k as f64 / steps as f64).collect();
        // Split at every crossed grid line, including subcell slivers. A fixed
        // sampling interval alone can miss a protected cell at a near-corner.
        for axis in 0..2 {
            let delta = edge[1][axis] - edge[0][axis];
            if delta.abs() < 1e-15 {
                continue;
            }
            let lo = (edge[0][axis].min(edge[1][axis]) / cell).floor() as i64;
            let hi = (edge[0][axis].max(edge[1][axis]) / cell).floor() as i64;
            for line in lo + 1..=hi {
                let t = (line as f64 * cell - edge[0][axis]) / delta;
                if t > 0.0 && t < 1.0 {
                    breaks.push(t);
                }
            }
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        for interval in breaks.windows(2) {
            let t = (interval[0] + interval[1]) * 0.5;
            out.push((mix(edge[0], edge[1], t), arc + t * length));
        }
        out.push((edge[1], arc + length));
        arc += length;
    }
    out
}

fn raster_course(
    points: &[[f64; 2]],
    surface: &[f64],
    floor: &[f64],
    wrap: Wrap,
    cell: f64,
) -> Option<Course> {
    let mut out = Course {
        columns: vec![],
        distance_m: vec![],
        minimum: vec![],
        samples: vec![],
    };
    let mut seen = vec![false; surface.len()];
    for (p, arc) in dense(points, cell) {
        let i = column(wrap, cell, p);
        if out.columns.last() != Some(&i) {
            if seen[i] {
                return None;
            }
            if let Some(&last) = out.columns.last() {
                // Diagonally touching voxels do not carry face-to-face water.
                // Include the feasible side of an exact corner crossing.
                if let Some(bridges) = super::basins::diagonal_bridges(wrap, last, i) {
                    let bridge = bridges
                        .into_iter()
                        .filter(|&j| !seen[j])
                        .filter(|&j| {
                            floor[j] <= surface[last].min(surface[i]) && surface[j] >= floor[i]
                        })
                        .min_by(|&a, &b| floor[a].total_cmp(&floor[b]))?;
                    seen[bridge] = true;
                    out.columns.push(bridge);
                    out.distance_m.push(arc);
                }
            }
            seen[i] = true;
            out.columns.push(i);
            out.distance_m.push(arc);
        }
        out.samples.push((p, out.columns.len() - 1, arc));
    }
    let mut required = f64::NEG_INFINITY;
    out.minimum.resize(out.columns.len(), 0.0);
    for (k, &i) in out.columns.iter().enumerate().rev() {
        required = required.max(floor[i]);
        if required > surface[i] {
            return None;
        }
        out.minimum[k] = required;
    }
    Some(out)
}

pub(super) fn course(
    route: &[usize],
    surface: &[f64],
    floor: &[f64],
    wrap: Wrap,
    cell: f64,
    s: &Settings,
) -> Result<Course> {
    ensure!(!route.is_empty(), "empty channel route");
    let first = route[0];
    let mut points = vec![[
        (first % wrap.width as usize) as f64 * cell + cell * 0.5,
        (first / wrap.width as usize) as f64 * cell + cell * 0.5,
    ]];
    for edge in route.windows(2) {
        let (a, b) = (edge[0], edge[1]);
        let p = *points.last().unwrap();
        points.push([
            p[0] + wrap.dx(
                (a % wrap.width as usize) as i64,
                (b % wrap.width as usize) as i64,
            ) as f64
                * cell,
            p[1] + wrap.dz(
                (a / wrap.width as usize) as i64,
                (b / wrap.width as usize) as i64,
            ) as f64
                * cell,
        ]);
    }
    // Two smoothing supports are the longest unresolved straight raster reach.
    // Check the actual carved cells, since subvoxel spline curvature can otherwise
    // leave a visibly ruled trench. Search only bounded derivative/clearance scales.
    let max_straight = (2.0 * s.channel_smooth_m / cell).ceil().max(1.0) as usize;
    let mut best_straight = usize::MAX;
    for attempt in 0..8 {
        let scale = 2.0_f64.powi(attempt);
        let controls = controls(&points, s.channel_smooth_m / scale);
        for tension in [1.0, 2.0, 0.5, 4.0, 0.25] {
            let rounded = smooth(&controls, tension, cell);
            if let Some(out) = raster_course(&rounded, surface, floor, wrap, cell) {
                let straight = longest_axis_run(&out.columns, wrap);
                best_straight = best_straight.min(straight);
                if straight <= max_straight && gentle_turns(&out.samples) {
                    return Ok(out);
                }
            }
        }
    }
    bail!(
        "no simple smoothed channel fits protected sills and incision budget (shortest axis run {best_straight} cells, limit {max_straight})"
    )
}

fn longest_axis_run(columns: &[usize], wrap: Wrap) -> usize {
    let w = wrap.width as usize;
    let mut previous = None;
    let mut run = 0;
    let mut longest = 0;
    for pair in columns.windows(2) {
        let step = (
            wrap.dx((pair[0] % w) as i64, (pair[1] % w) as i64),
            wrap.dz((pair[0] / w) as i64, (pair[1] / w) as i64),
        );
        run = if previous == Some(step) { run + 1 } else { 1 };
        if step.0 == 0 || step.1 == 0 {
            longest = longest.max(run);
        }
        previous = Some(step);
    }
    longest
}

fn gentle_turns(samples: &[([f64; 2], usize, f64)]) -> bool {
    let mut previous: Option<[f64; 2]> = None;
    for pair in samples.windows(2) {
        let (a, b) = (pair[0].0, pair[1].0);
        let v = [b[0] - a[0], b[1] - a[1]];
        if v[0].hypot(v[1]) < 1e-12 {
            continue;
        }
        if previous.is_some_and(|u| u[0] * v[0] + u[1] * v[1] <= 0.0) {
            return false;
        }
        previous = Some(v);
    }
    true
}

/// Taper and gentle arc-length variation; translations cannot change either.
fn profile(s: &Settings, arc: f64, length: f64) -> f64 {
    let t = if length > 0.0 { arc / length } else { 0.0 };
    let taper =
        s.channel_end_scale + (1.0 - s.channel_end_scale) * (std::f64::consts::PI * t).sin();
    taper
        * (1.0 + s.channel_variation * (std::f64::consts::TAU * arc / s.channel_variation_m).sin())
}

pub(super) fn incise(
    course: &Course,
    surface: &[f64],
    floor: &[f64],
    wrap: Wrap,
    cell: f64,
    s: &Settings,
) -> Result<Vec<f64>> {
    let mut cuts = surface.to_vec();
    let length = course.samples.last().unwrap().2;
    let mut grade = surface[course.columns[0]];
    let mut previous_arc = 0.0;
    let mut beds = Vec::with_capacity(course.columns.len());
    for (k, &i) in course.columns.iter().enumerate() {
        let arc = course.distance_m[k];
        let target = surface[i] - s.channel_depth_m * profile(s, arc, length);
        grade = (grade - s.channel_grade * (arc - previous_arc))
            .min(target)
            .max(course.minimum[k]);
        ensure!(
            grade <= surface[i] && grade >= floor[i],
            "channel bed violates incision limits"
        );
        beds.push(grade);
        previous_arc = arc;
    }
    for &(p, k, arc) in &course.samples {
        let radius = s.channel_width_m * 0.5 * profile(s, arc, length);
        let reach = (radius / cell).ceil() as i64;
        let (x, z) = ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                let d = distance(
                    p,
                    [
                        (x + dx) as f64 * cell + cell * 0.5,
                        (z + dz) as f64 * cell + cell * 0.5,
                    ],
                );
                if d >= radius {
                    continue;
                }
                let (nx, nz) = wrap.col(x + dx, z + dz).unwrap();
                let j = (nz * wrap.width + nx) as usize;
                // Rounded cross-section, clipped by the exact per-column floor.
                // Protected shells narrow the brush; they are never excavated.
                let blend = 1.0 - (d / radius).powi(2);
                let bed = surface[j] + (beds[k] - surface[j]).min(0.0) * blend;
                cuts[j] = cuts[j].min(bed.max(floor[j]));
            }
        }
    }
    // Overlapping downstream brush discs cannot create a pit before a sill.
    for (&i, &bed) in course.columns.iter().zip(&beds) {
        cuts[i] = bed;
    }
    ensure!(
        course.columns.windows(2).all(|p| cuts[p[1]] <= cuts[p[0]]),
        "channel bed climbs"
    );
    Ok(cuts)
}

#[cfg(test)]
mod tests {
    use super::super::basins;
    use super::*;
    use std::collections::HashSet;

    fn route(
        surface: &[f64],
        floor: &[f64],
        hardness: &[f64],
        wrap: Wrap,
        cell: f64,
        spring: usize,
        lake: usize,
        origin: [i64; 2],
        s: &Settings,
    ) -> Vec<usize> {
        let (_, receiver) = basins::incision_routing_at(
            surface, floor, hardness, wrap, cell, spring, lake, origin, s,
        );
        let mut out = vec![spring];
        while *out.last().unwrap() != lake {
            let next = receiver[*out.last().unwrap()];
            assert!(next < surface.len(), "fixture must have a feasible route");
            assert!(!out.contains(&next), "least-cost course loops");
            out.push(next);
        }
        out
    }

    #[test]
    fn protected_sill_detour_is_curved_simple_and_translation_invariant() {
        let wrap = Wrap::torus(64, 48);
        let cell = 0.125;
        let s = Settings {
            channel_smooth_m: 0.5,
            channel_width_m: 0.5,
            channel_depth_m: 0.1,
            channel_max_cut_m: 1.0,
            ..Settings::default()
        };
        // A bend is resolved over two smoothing-control spans. This metre-space
        // bound is fixed by the fixture's design, never inferred from its output.
        let max_straight_m = 2.0 * s.channel_smooth_m;
        let max_straight_cells = (max_straight_m / cell).ceil() as usize;
        let mut reference = None;
        for (dx, dz) in [(0, 0), (40, 0), (0, 30), (40, 30)] {
            let at = |x: i64, z: i64| {
                let (x, z) = wrap.col(x + dx, z + dz).unwrap();
                (z * wrap.width + x) as usize
            };
            let mut h = vec![8.0; wrap.columns()];
            let mut hard = vec![1.0; h.len()];
            for z in 5..43 {
                for x in 8..=55 {
                    let centre = 24.0 + 5.0 * (std::f64::consts::TAU * (x - 8) as f64 / 47.0).sin();
                    let cross = z as f64 - centre;
                    h[at(x, z)] = 4.0 - 0.04 * (x - 8) as f64 + 0.012 * cross * cross;
                    hard[at(x, z)] = (cross.abs() / 8.0).min(1.0);
                }
            }
            let mut floor: Vec<_> = h.iter().map(|y| y - s.channel_max_cut_m).collect();
            let unprotected = floor.clone();
            let mut protected = vec![false; h.len()];
            // A retained lip interrupts the valley. Its height exceeds the
            // upstream low reach, so incision must go around its shoulder.
            for z in 20..=28 {
                for x in 29..=33 {
                    if ((x - 31) as f64 / 3.0).powi(2) + ((z - 24) as f64 / 5.0).powi(2) <= 1.0 {
                        h[at(x, z)] = 3.8;
                        floor[at(x, z)] = 3.8;
                        protected[at(x, z)] = true;
                    }
                }
            }
            let (spring, lake) = (at(8, 24), at(55, 24));
            let natural = route(
                &h,
                &unprotected,
                &hard,
                wrap,
                cell,
                spring,
                lake,
                [dx, dz],
                &s,
            );
            assert!(
                natural.iter().any(|&i| protected[i]),
                "fixture's natural course must meet the lip"
            );
            let raw = route(&h, &floor, &hard, wrap, cell, spring, lake, [dx, dz], &s);
            let course = course(&raw, &h, &floor, wrap, cell, &s).unwrap();
            assert!(
                !course.columns.iter().any(|&i| protected[i]),
                "detour cuts through lip"
            );
            assert_eq!(
                course.columns.iter().collect::<HashSet<_>>().len(),
                course.columns.len()
            );
            // Straightness and turning are measured on the curve actually used
            // by the incision brush, not on a staircase of voxel-centre steps.
            let mut straight = 0.0_f64;
            let mut longest = 0.0_f64;
            let mut previous: Option<[f64; 2]> = None;
            for pair in course.samples.windows(2) {
                let a = pair[0].0;
                let b = pair[1].0;
                let v = [b[0] - a[0], b[1] - a[1]];
                let len = v[0].hypot(v[1]);
                if len < 1e-12 {
                    continue;
                }
                if v[0].abs() < 1e-12 || v[1].abs() < 1e-12 {
                    straight += len;
                } else {
                    straight = 0.0;
                }
                longest = longest.max(straight);
                if let Some(u) = previous {
                    assert!(
                        u[0] * v[0] + u[1] * v[1] > 0.0,
                        "right-angle or sharper turn"
                    );
                }
                previous = Some(v);
            }
            assert!(
                longest <= max_straight_cells as f64 * cell,
                "axis run {longest} m exceeds {max_straight_cells} cells"
            );
            let mut run_cells = 0;
            let mut previous_step = None;
            for pair in course.columns.windows(2) {
                let step = (
                    wrap.dx((pair[0] % 64) as i64, (pair[1] % 64) as i64),
                    wrap.dz((pair[0] / 64) as i64, (pair[1] / 64) as i64),
                );
                run_cells = if previous_step == Some(step) {
                    run_cells + 1
                } else {
                    1
                };
                assert!(
                    run_cells <= max_straight_cells,
                    "carved voxel axis run exceeds {max_straight_cells} cells"
                );
                previous_step = Some(step);
            }
            let cuts = incise(&course, &h, &floor, wrap, cell, &s).unwrap();
            for i in 0..h.len() {
                assert!(cuts[i] <= h[i] && cuts[i] >= floor[i]);
                if protected[i] {
                    assert_eq!(cuts[i], h[i]);
                }
            }
            assert!(course.columns.windows(2).all(|p| cuts[p[1]] <= cuts[p[0]]));
            let local: Vec<_> = course
                .columns
                .iter()
                .map(|&i| {
                    let (x, z) = wrap
                        .col((i % 64) as i64 - dx, (i / 64) as i64 - dz)
                        .unwrap();
                    (z * 64 + x, cuts[i])
                })
                .collect();
            if let Some(ref expected) = reference {
                let expected: &Vec<(u32, f64)> = expected;
                assert_eq!(local.len(), expected.len());
                for ((i, y), (j, other)) in local.iter().zip(expected) {
                    assert_eq!(i, j);
                    assert!((y - other).abs() < 1e-12, "translated bed differs");
                }
            } else {
                reference = Some(local);
            }
        }
    }

    #[test]
    fn hardness_changes_the_least_cost_course_on_level_ground() {
        let wrap = Wrap::torus(12, 9);
        let h = vec![3.0; wrap.columns()];
        let floor = vec![2.0; h.len()];
        let mut hard = vec![0.0; h.len()];
        let (spring, lake) = (4 * 12 + 2, 4 * 12 + 7);
        let s = Settings {
            channel_hardness_cost: 20.0,
            ..Settings::default()
        };
        let soft = route(&h, &floor, &hard, wrap, 0.125, spring, lake, [0, 0], &s);
        for x in 3..7 {
            hard[4 * 12 + x] = 1.0;
        }
        let resistant = route(&h, &floor, &hard, wrap, 0.125, spring, lake, [0, 0], &s);
        assert_ne!(soft, resistant);
        assert!(resistant.iter().all(|&i| hard[i] == 0.0));
    }

    #[test]
    fn smoothing_cannot_loop_or_cross_an_uncuttable_floor() {
        let wrap = Wrap::torus(8, 8);
        let h = vec![2.0; wrap.columns()];
        let mut floor = vec![1.0; h.len()];
        let p = [[1.5, 1.5], [3.5, 1.5], [3.5, 3.5], [1.5, 1.5]];
        assert!(raster_course(&p, &h, &floor, wrap, 1.0).is_none());
        floor[2 * 8 + 2] = 3.0;
        assert!(raster_course(&[[1.5, 2.5], [3.5, 2.5]], &h, &floor, wrap, 1.0).is_none());
        floor[2 * 8 + 2] = 1.0;
        floor[1 * 8 + 2] = 3.0;
        assert!(
            raster_course(&[[1.9, 1.0], [2.1, 2.9]], &h, &floor, wrap, 1.0).is_none(),
            "near-corner segment must see its thin protected-cell crossing"
        );
    }
}
