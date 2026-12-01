//! FLOOD-TICK-TESTS (independent pass): the motor's sub-step and walk as main had them
//! before the flood-tick package (f4795018f, unchanged on main 9733dfabc), copied verbatim
//! as the slow reference, and a sweep holding the package's `advance_candidate` (its level
//! band shortcut and its skipped depth read at an unbounded wade depth) to it, bit for bit,
//! over small hand-built worlds with ceilings, steps, overhangs and water.
#![forbid(unsafe_code)]

use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn old_advance_candidate(
    view: &VoxelView<'_>,
    px: f64,
    pz: f64,
    (fx, fz): (f64, f64),
    standing_y: u32,
    step: f64,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
    water_rule: Option<WaterRule>,
) -> Option<(f64, f64, f64, u32)> {
    let c = view.config;
    let v = c.voxel_m;
    let width_m = f64::from(c.width) * v;
    let depth_m = f64::from(c.depth) * v;
    // A centre ending exactly on a plane still belongs to the open side it
    // approached. floor already does this in the negative direction. Keep the
    // positive-direction pose in that column too, including just before wrap.
    // Contact consumes the stride normally, without a false wall slide.
    let directional = step_limits.up != step_limits.down;
    let endpoint = |start: f64, direction: f64| {
        let end = start + direction * step;
        if directional && end > start && end == (end / v).round() * v {
            end.next_down()
        } else {
            end
        }
    };
    let end_x = endpoint(px, fx);
    let end_z = endpoint(pz, fz);
    let (mut nx, mut nz) = (end_x, end_z);
    // Wrap on x, and on z for a torus; a strip's z ends clamp as walls.
    nx = nx.rem_euclid(width_m);
    if c.topology.wraps_z() {
        nz = c.wrap_m().canon(nx, nz)?.1;
    } else if nz < r {
        nz = r;
    } else if nz > depth_m - r {
        nz = depth_m - r;
    }
    let cz = (nz / v).floor();
    let cz = c.wrap().z(cz as i64)?;
    let cx = ((nx / v).floor() as i64).rem_euclid(i64::from(c.width));
    // The step rule: the centre column's support face nearest the body's own standing
    // layer, within the step. No such face is a wall or a cliff edge, and refuses.
    let ny = step_target_layer(view, cx, cz as u32, standing_y, step_limits)?;
    // The body rests on the highest ground under its disc while it straddles a riser,
    // so the clearance is checked from there: every one of the `headroom` layers over
    // it, in one pass over the columns the disc can overlap.
    let cells = disc_box(v, nx, nz, r);
    // With directional steps, change support at the lip. A second riser can be
    // reachable from the shelf but solid from the approach. Carrying the old
    // layer past the lip made the rise depend on a tick ending exactly there.
    let ground_from = if ny != standing_y && directional {
        let end = (end_x, if c.topology.wraps_z() { end_z } else { nz });
        let lip = column_entry((px, pz), end, v);
        // A point contact alone cannot establish the new support. The centre
        // must enter it, with clearance from both sides of the crossing.
        if !pose_clear(view, lip.0, lip.1, standing_y, r, headroom, step_limits)
            || !pose_clear(view, lip.0, lip.1, ny, r, headroom, step_limits)
        {
            return None;
        }
        // Keep the upper headroom check when lowering the body.
        ny.max(standing_y)
    } else {
        standing_y
    };
    let clearance = disc_ground_layer(view, cells, nx, nz, r, ground_from, step_limits)
        .max(standing_y.max(ny));
    let hits = headroom > 0 && disc_hits_solid(view, cells, nx, nz, clearance + 1, clearance + headroom, r);
    if hits || (ny < standing_y && !pose_clear(view, nx, nz, ny, r, headroom, step_limits)) {
        // EDGE-2, out of a wall: a body whose disc is already caught in solid where it
        // stands (it grew against a wall, or came down a stem or a vine beside one) may take
        // a step that leaves it no deeper in it; a clear body never enters. TRAPS: "no
        // deeper", not "less deep": along a wall it is caught in (a juvenile grown wider than
        // its ledge, a loftstrider grown against an overhang's side) a step keeps the same
        // depth, and "less deep" refused every heading but the one straight out.
        let here = pose_penetration(view, px, pz, standing_y, r, headroom, step_limits);
        if !(here > 0.0) {
            return None;
        }
        let mut there = if hits { disc_penetration(view, cells, nx, nz, clearance + 1, clearance + headroom, r) } else { 0.0 };
        if ny < standing_y {
            there = there.max(pose_penetration(view, nx, nz, ny, r, headroom, step_limits));
        }
        if !(there <= here + PENETRATION_EPS_M) {
            return None;
        }
    }
    // A water-bound body (roster R2b): another face must have standing water within its
    // margin, or the step is refused as a wall's is.
    if let Some(rule) = water_rule {
        let hz = if c.topology.wraps_z() { c.wrap().z((pz / v).floor() as i64)? } else { ((pz / v).floor().max(0.0) as u32).min(c.depth.saturating_sub(1)) };
        let hx = ((px / v).floor() as i64).rem_euclid(i64::from(c.width));
        let same_face = (hx, hz) == (cx, cz as u32) && ny == standing_y;
        if !same_face && !rule.admits(view, cx, ny, cz as u32) {
            return None;
        }
    }
    let there = view.water_depth_m(cx, ny, cz as u32);
    if there > wade_depth_m {
        // The escape: within the face it stands on, or to a face shallower than it.
        let hz = if c.topology.wraps_z() { c.wrap().z((pz / v).floor() as i64)? } else { ((pz / v).floor().max(0.0) as u32).min(c.depth.saturating_sub(1)) };
        let hx = ((px / v).floor() as i64).rem_euclid(i64::from(c.width));
        let same_face = (hx, hz) == (cx, cz as u32) && ny == standing_y;
        // No deeper (roster mechanics fix 2): across a flat-bottomed pool every face is as
        // deep as the next, and "strictly shallower" held a body in place until it drowned.
        // EDGE: within `LEVEL_TOLERANCE_M`, as a stream's surface slopes by millimetres a
        // column (a seedporter stood 30 min in a stream, the face upstream 2 mm deeper).
        if !same_face && !(there <= view.water_depth_m(hx, standing_y, hz) + LEVEL_TOLERANCE_M) {
            return None;
        }
    }
    // The projection of the move onto the heading, wrap-aware, so a clamp at the z
    // ends is delivered as the short move it is.
    let mut dx = nx - px;
    if dx > width_m / 2.0 {
        dx -= width_m;
    } else if dx < -width_m / 2.0 {
        dx += width_m;
    }
    let dz = if c.topology.wraps_z() { c.wrap_m().delta((px, pz), (nx, nz)).1 } else { nz - pz };
    Some((nx, nz, (dx * fx + dz * fz).max(0.0), ny))
}

/// main's `motor_walk`, calling the old sub-step.
#[allow(clippy::too_many_arguments)]
pub(crate) fn old_motor_walk(
    view: &VoxelView<'_>,
    (fx, fz): (f64, f64),
    (tx, tz): (f64, f64),
    standing_y: u32,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
) -> Option<u32> {
    let (dx, dz) = (tx - fx, tz - fz);
    let len = (dx * dx + dz * dz).sqrt();
    if !(len > 0.0) {
        return Some(standing_y);
    }
    let dir = (dx / len, dz / len);
    let v = view.config.voxel_m;
    let sub = (0.25 * v).min(r.max(1e-3));
    // SP-STUCK: prefer samples inside columns. On an equal-limit sweep the
    // old layer supplies the endpoint clearance. Sampling exactly at tangency
    // could grant that sweep an intermediate support it misses on open steps.
    // Directional steps resolve their change of support in advance_candidate.
    let on_line = |p: f64| {
        let k = p / v;
        (k - k.round()).abs() < 1e-9
    };
    let n0 = (len / sub).ceil().max(1.0) as u32;
    let n = (n0..n0 + 8)
        .find(|&n| (1..n).all(|k| {
            let t = f64::from(k) / f64::from(n);
            !on_line(fx + dx * t) && !on_line(fz + dz * t)
        }))
        .unwrap_or(n0);
    let width_m = f64::from(view.config.width) * v;
    let (mut px, mut pz, mut y) = (fx.rem_euclid(width_m), fz, standing_y);
    for _ in 0..n {
        let (nx, nz, moved, ny) = old_advance_candidate(view, px, pz, dir, y, len / f64::from(n), r, wade_depth_m, headroom, step_limits, None)?;
        if moved < 0.5 * len / f64::from(n) {
            return None;
        }
        (px, pz, y) = (nx, nz, ny);
    }
    Some(y)
}

#[cfg(test)]
pub(crate) mod sweep {
    use super::*;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};

    /// SplitMix64: a fixed, replayable input sequence (the seed is in every failure message).
    pub(crate) struct Mix(pub(crate) u64);

    impl Mix {
        pub(crate) fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        pub(crate) fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        pub(crate) fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
        pub(crate) fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
            xs[self.below(xs.len() as u64) as usize]
        }
    }

    /// A rough small world: bedrock at row 0, rock up to a random floor (0..=3) per column,
    /// an overhang slab one or two rows over the floor on about a third of the columns, and
    /// standing water one to three cells deep (the top one partly full) on about two fifths.
    pub(crate) fn rough_world(seed: u64, topology: Topology, voxel_m: f64) -> World {
        let (width, depth, height) = (10u32, 9u32, 9u32);
        let mut world = World::empty(VoxelConfig { width, depth, height, voxel_m, topology, ..VoxelConfig::default() });
        let mut r = Mix(seed);
        let cell = voxel_m * voxel_m * voxel_m;
        for z in 0..depth {
            for x in 0..width {
                let x = i64::from(x);
                let floor = r.below(4) as u32;
                for y in 1..=floor {
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
                let roof = (r.below(3) == 0).then(|| floor + 2 + r.below(2) as u32);
                if let Some(y) = roof {
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
                if r.below(5) < 2 {
                    let cells = 1 + r.below(3) as u32;
                    for k in 1..=cells {
                        let y = floor + k;
                        if Some(y) == roof || y + 1 >= height {
                            break;
                        }
                        let fill = if k == cells { 0.3 + 0.7 * r.unit() } else { 1.0 };
                        world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fill * cell });
                    }
                }
            }
        }
        world
    }

    /// The sub-step's outcome with its floats as bits (bit-equal, as the law asks).
    fn bits(o: Option<(f64, f64, f64, u32)>) -> Option<(u64, u64, u64, u32)> {
        o.map(|(x, z, d, y)| (x.to_bits(), z.to_bits(), d.to_bits(), y))
    }

    /// **The package's motor sub-step is main's, bit for bit, on rough worlds** (skipped
    /// depth read at an unbounded wade depth, level-band shortcut for the ground and head
    /// clearance): random poses, headings, strides, radii, headrooms (0 to 3), step limits
    /// (symmetric and directional), wade depths (dry-only to unbounded) and with or without
    /// the water rule, on a ring and a torus, at two voxel sizes. The sweep must also reach
    /// level sub-steps that are taken, level ones refused under a roof, and changes of layer,
    /// so each branch of the shortcut is compared, not just refusals.
    #[test]
    fn the_sub_step_is_mains_on_rough_worlds() {
        let (mut level_taken, mut level_refused, mut changed_layer) = (0, 0, 0);
        for (seed, topology, v) in [(11u64, Topology::Ring, 0.5), (12, Topology::Torus, 0.5), (13, Topology::Ring, 0.25), (14, Topology::Torus, 1.0)] {
            let world = rough_world(seed, topology, v);
            let view = world.view();
            let c = view.config;
            let mut r = Mix(seed ^ 0xF100D);
            for k in 0..6000 {
                let px = r.unit() * f64::from(c.width) * v;
                let pz = r.unit() * f64::from(c.depth) * v;
                let (cx, cz) = ((px / v).floor() as i64, (pz / v).floor() as u32);
                let Some(standing_y) = view.nearest_support(cx, cz, r.below(6) as u32, 6, 6) else { continue };
                let dir = if r.below(4) == 0 {
                    r.pick(&[(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)])
                } else {
                    let a = r.unit() * std::f64::consts::TAU;
                    (a.cos(), a.sin())
                };
                let radius = r.pick(&[0.05, 0.2, 0.3, 0.45, 0.7]) * v;
                let stride = (0.05 + 0.95 * r.unit()) * radius.min(0.25 * v).max(0.1 * v);
                let headroom = r.below(4) as u32;
                let limits = r.pick(&[(1, 1), (2, 2), (1, 2), (2, 1), (0, 1), (1, 0)]);
                let limits = StepLimits { up: limits.0, down: limits.1 };
                let wade = r.pick(&[0.0, 0.2 * v, v, 2.5 * v, f64::INFINITY]);
                let rule = (r.below(4) == 0).then_some(WaterRule { margin_m: 0.1 * v, land_moisture_min: None });
                let new = advance_candidate(&view, px, pz, dir, standing_y, stride, radius, wade, headroom, limits, rule);
                let old = old_advance_candidate(&view, px, pz, dir, standing_y, stride, radius, wade, headroom, limits, rule);
                assert_eq!(bits(new), bits(old),
                    "seed {seed} call {k}: ({px}, {pz}) on {standing_y} heading {dir:?} stride {stride} r {radius} head {headroom} {limits:?} wade {wade} rule {}", rule.is_some());
                let level = view.nearest_support(((px + dir.0 * stride).rem_euclid(f64::from(c.width) * v) / v).floor() as i64,
                    c.wrap().z(((pz + dir.1 * stride) / v).floor() as i64).unwrap_or(cz), standing_y, limits.down, limits.up) == Some(standing_y);
                match old {
                    Some((.., y)) if y != standing_y => changed_layer += 1,
                    Some(_) => level_taken += 1,
                    None if level && headroom > 0 => level_refused += 1,
                    None => {}
                }
            }
        }
        assert!(level_taken > 1000 && level_refused > 100 && changed_layer > 100,
            "the sweep reached each branch: level taken {level_taken}, level refused {level_refused}, changed layer {changed_layer}");
    }

    /// **The motor's whole walk is main's**: random walks of up to three columns on the same
    /// worlds, at the wade depths the wading search (unbounded) and the drop and node checks
    /// (finite) pass it.
    #[test]
    fn the_motor_walk_is_mains_on_rough_worlds() {
        let mut arrived = 0;
        for (seed, topology, v) in [(21u64, Topology::Ring, 0.5), (22, Topology::Torus, 0.5), (23, Topology::Torus, 0.25)] {
            let world = rough_world(seed, topology, v);
            let view = world.view();
            let c = view.config;
            let mut r = Mix(seed ^ 0x3A11);
            for k in 0..3000 {
                let (cx, cz) = (r.below(u64::from(c.width)) as i64, r.below(u64::from(c.depth)) as u32);
                let Some(y) = view.nearest_support(cx, cz, 4, 6, 6) else { continue };
                let from = ((cx as f64 + 0.5) * v, (f64::from(cz) + 0.5) * v);
                let (dx, dz) = (r.below(7) as f64 - 3.0, r.below(7) as f64 - 3.0);
                let to = (from.0 + dx * v, from.1 + dz * v);
                let radius = r.pick(&[0.1, 0.3, 0.45]) * v;
                let headroom = 1 + r.below(3) as u32;
                let limits = r.pick(&[(1, 1), (2, 1), (1, 2)]);
                let limits = StepLimits { up: limits.0, down: limits.1 };
                let wade = r.pick(&[0.2 * v, 1.5 * v, f64::INFINITY]);
                let new = motor_walk(&view, from, to, y, radius, wade, headroom, limits);
                let old = old_motor_walk(&view, from, to, y, radius, wade, headroom, limits);
                assert_eq!(new, old, "seed {seed} walk {k}: {from:?} -> {to:?} on {y} r {radius} head {headroom} {limits:?} wade {wade}");
                arrived += usize::from(old.is_some() && (dx, dz) != (0.0, 0.0));
            }
        }
        assert!(arrived > 300, "the sweep reached walks that arrive: {arrived}");
    }
}
