//! Can a body get all the way around the ring on foot? On a torus: around it both ways?
//!
//! A hard constraint on generation, not a simulation: incision that cuts a slot across
//! the strip, or a wall it raises, would leave a habitat with two halves and no route
//! between them. The ecology never says so out loud — a browser simply never arrives —
//! so the generator answers it here, once, in the open.
//!
//! The ground is the world's own **support faces** ([`crate::world::View::is_support`]):
//! a solid voxel with void over it, at any depth. Two faces are a step apart when their
//! columns are face-neighbours in `(x, z)` and the rise between them is within
//! `step_m`. `x` wraps; on a ring front and back are walls, on a torus `z` wraps too.
//!
//! On a torus (WRAP-TERRAIN, `design/wrap-both-ways-plan-2026-10-23.md` §4.2) the gate is
//! counted across both seams: one component of the step graph goes round in `x`, as the
//! ring's does, and a body in it can step across the `x` seam and across the `z` seam, so
//! both seams are real routes ([`around_the_torus`]). Going round in `z` is not asked: the
//! terrarium's scarp (Wrysk 2026-10-23, the plan's §6 Q2 option A) is a cliff all round `x`
//! that no walker climbs, by design, and a torus cut along one loop is still connected.
//! [`torus_routes`] reports every component's answers, `z` included. [`around_the_ring`]
//! asks the torus question of a torus and the ring's of a ring, so the generator's and the
//! founding's gate is one call.
//!
//! # One rule, three consumers
//!
//! That adjacency is the **founder step rule**
//! (`design/handoffs/voxel-founder-step-2026-09-22.md`): a body may move between
//! face-neighbouring support faces whose standing layers differ by at most its climb.
//! It is written here, once, in [`climb_voxels`] and [`components`], because this crate
//! is below both the fauna crate and the host: the generator's ring gate, the fauna
//! crate's `walkable_components` (and through it the edible-stock observer) and the
//! seeder's feeding-face adjacency all answer the question with these.

use crate::World;
use cubarium_rules::wrap::Wrap;

/// A climb height in metres as whole voxels, **rounded to nearest**: the one conversion
/// of a physical climb to a layer count, applied at the consumer and never inside a
/// body's definition (`design/voxel-encounter-contract-2026-09-21.md` §4).
///
/// The founders' placeholders (`design/backlog.md` §1) are the browser's 0.25 m — two
/// voxels on the 0.125 m `small` preset, one on the 0.25 m `default` and `wide` — and
/// the shredder's 0.125 m, one voxel on both. A non-finite or negative height is no
/// climb at all.
pub fn climb_voxels(climb_m: f64, voxel_m: f64) -> u32 {
    if !climb_m.is_finite() || climb_m <= 0.0 || !voxel_m.is_finite() || voxel_m <= 0.0 {
        return 0;
    }
    (climb_m / voxel_m).round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// The connected components of a set of support faces under the step rule: a component
/// id per face, in the order of `faces`.
///
/// Two faces are joined when their columns are face-neighbours in `(x, z)` — `x` wraps
/// over `width`, the strip's `z` ends are walls — and their layers differ by at most
/// `climb`. `climb = 0` is the level rule this replaced. Nothing here filters the face
/// set: headroom, wade depth and whatever else makes a face standable are the caller's,
/// because they are the caller's body's.
pub fn components(faces: &[(u32, u32, u32)], width: u32, climb: u32) -> Vec<usize> {
    components_linked(faces, width, climb, &[])
}

/// [`components_linked`] on a world's own topology: on a torus the `z` seam joins its faces
/// as the `x` seam does; on a ring this is [`components_linked`] exactly.
pub fn components_on(faces: &[(u32, u32, u32)], wrap: Wrap, climb: u32, links: &[(usize, usize)]) -> Vec<usize> {
    joined(faces, wrap, climb, links)
}

/// [`components`], with `links` — pairs of indices into `faces` — joined as well: the
/// edges a caller's own rule adds to the step rule's, such as a wall a climber goes up and
/// down (`cubarium-voxel-fauna`'s route maps, package mobility).
pub fn components_linked(
    faces: &[(u32, u32, u32)],
    width: u32,
    climb: u32,
    links: &[(usize, usize)],
) -> Vec<usize> {
    // A ring as deep as any face: the `+z` step past the last row finds no face, as before.
    joined(faces, Wrap::ring(width, u32::MAX), climb, links)
}

fn joined(faces: &[(u32, u32, u32)], wrap: Wrap, climb: u32, links: &[(usize, usize)]) -> Vec<usize> {
    let width = wrap.width;
    let index: rustc_hash::FxHashMap<(u32, u32, u32), usize> =
        faces.iter().enumerate().map(|(i, &f)| (f, i)).collect();
    let mut union = Union::new(faces.len());
    for &(a, b) in links {
        if a < faces.len() && b < faces.len() {
            union.join(a, b);
        }
    }
    let climb = i64::from(climb);
    for (i, &(x, y, z)) in faces.iter().enumerate() {
        for (dx, dz) in [(1i64, 0i64), (0, 1)] {
            let nx = (i64::from(x) + dx).rem_euclid(i64::from(width.max(1))) as u32;
            let Some(nz) = wrap.z(i64::from(z) + dz) else { continue };
            for dy in -climb..=climb {
                let ny = i64::from(y) + dy;
                if ny < 0 {
                    continue;
                }
                if let Some(&j) = index.get(&(nx, ny as u32, nz as u32)) {
                    union.join(i, j);
                }
            }
        }
    }
    (0..faces.len()).map(|i| union.find(i)).collect()
}

/// Whether a closed route around the ring exists, stepping at most `step_m` in height
/// between neighbouring support faces — the rise converted by [`climb_voxels`], the same
/// conversion every other consumer of the step rule uses.
///
/// Answered on the **double cover**: the ring is unrolled twice, side by side, with no
/// wrap, and the question becomes whether some face in the first copy is connected to
/// the same face in the second. A path between the two is a walk that gained a whole
/// circumference of `x`, and since the ring's own graph is that walk glued end to end, it
/// is a closed route. Asking it this way costs two copies of the face list instead of a
/// copy per column of displacement.
pub fn around_the_ring(world: &World, step_m: f64) -> bool {
    if world.config().topology.wraps_z() {
        return around_the_torus(world, step_m);
    }
    let c = world.config().clone();
    let v = world.view();
    let (w, d) = (c.width as usize, c.depth as usize);
    let rise = i64::from(climb_voxels(step_m, c.voxel_m));

    // Support faces per column of the unrolled strip, ascending in y.
    let faces: Vec<Vec<u32>> = (0..w)
        .flat_map(|x| (0..d).map(move |z| (x, z)))
        .map(|(x, z)| v.supports_in_column(x as i64, z as u32))
        .collect();
    let column = |x: usize, z: usize| &faces[(x % w) * d + z];
    let total: usize = faces.iter().map(|f| f.len()).sum();
    if total == 0 {
        return false;
    }
    // Node ids over two copies of the ring: the first face of column `x, z` sits at
    // `offset[x * d + z]`.
    let mut offset = vec![0usize; 2 * w * d + 1];
    for x in 0..2 * w {
        for z in 0..d {
            offset[x * d + z + 1] = offset[x * d + z] + column(x, z).len();
        }
    }
    let nodes = offset[2 * w * d];
    let mut union = Union::new(nodes);
    let link = |union: &mut Union, ax: usize, az: usize, bx: usize, bz: usize| {
        let (a, b) = (column(ax, az), column(bx, bz));
        for (i, &ay) in a.iter().enumerate() {
            for (j, &by) in b.iter().enumerate() {
                if (ay as i64 - by as i64).abs() <= rise {
                    union.join(offset[ax * d + az] + i, offset[bx * d + bz] + j);
                }
            }
        }
    };
    for x in 0..2 * w {
        for z in 0..d {
            if x + 1 < 2 * w {
                link(&mut union, x, z, x + 1, z);
            }
            if z + 1 < d {
                link(&mut union, x, z, x, z + 1);
            }
        }
    }
    (0..w).any(|x| {
        (0..d).any(|z| {
            (0..column(x, z).len()).any(|i| {
                union.find(offset[x * d + z] + i) == union.find(offset[(x + w) * d + z] + i)
            })
        })
    })
}

/// What one component of a torus's step graph can do ([`torus_routes`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Routes {
    /// Support faces in it.
    pub faces: usize,
    /// It holds a closed walk that crosses the `x` seam a net number of times other than
    /// zero (round the ring), and one that crosses the `z` seam so (round the other way). A
    /// walk round both at once counts for both.
    pub round_x: bool,
    pub round_z: bool,
    /// A step of it crosses the `x` seam (column `width - 1` to `0`), and one the `z` seam.
    pub seam_x: bool,
    pub seam_z: bool,
}

/// The torus gate: some component goes round in `x` and steps across both seams. See the
/// module header for why going round in `z` is not asked.
pub fn around_the_torus(world: &World, step_m: f64) -> bool {
    torus_routes(world, step_m).iter().any(|r| r.round_x && r.seam_x && r.seam_z)
}

/// Every component of the step graph on a torus world (any world, read with `z` wrapping),
/// largest first: [`around_the_ring`]'s faces and step rule, `z` wrapping as `x` does.
///
/// Answered with a union-find that carries **laps**: each face holds its offset, in whole
/// laps of `(x, z)`, from its root. An edge across a seam carries a lap; an edge that joins
/// two faces already in one component closes a loop, and the loop's winding is the two
/// faces' offsets and the edge's lap together. A component goes round in `x` when one of its
/// loops winds in `x`, and likewise in `z`.
pub fn torus_routes(world: &World, step_m: f64) -> Vec<Routes> {
    let c = world.config().clone();
    let v = world.view();
    let (w, d) = (c.width as usize, c.depth as usize);
    let faces: Vec<Vec<u32>> = (0..d)
        .flat_map(|z| (0..w).map(move |x| (x, z)))
        .map(|(x, z)| v.supports_in_column(x as i64, z as u32))
        .collect();
    torus_columns(&faces, c.width, c.depth, climb_voxels(step_m, c.voxel_m))
}

/// Shared static graph for prepared geometry and a live world's support faces.
pub(crate) fn torus_columns(faces: &[Vec<u32>], width: u32, depth: u32, climb: u32) -> Vec<Routes> {
    let (w, d) = (width as usize, depth as usize);
    assert_eq!(faces.len(), w * d);
    let wrap = Wrap::torus(width, depth);
    let rise = i64::from(climb);
    let mut offset = vec![0usize; w * d + 1];
    for col in 0..w * d {
        offset[col + 1] = offset[col] + faces[col].len();
    }
    let nodes = offset[w * d];
    let mut laps = Laps::new(nodes);
    for col in 0..w * d {
        let (x, z) = (col % w, col / w);
        // `+x` and `+z`, each with the lap its step makes.
        let [_, east, _, south] = wrap.neighbours4(col);
        for (nb, lap) in [(east, (i64::from(x + 1 == w), 0)), (south, (0, i64::from(z + 1 == d)))] {
            for (i, &ay) in faces[col].iter().enumerate() {
                for (j, &by) in faces[nb].iter().enumerate() {
                    if (i64::from(ay) - i64::from(by)).abs() <= rise {
                        laps.join(offset[col] + i, offset[nb] + j, lap);
                    }
                }
            }
        }
    }
    let mut out: rustc_hash::FxHashMap<usize, Routes> = rustc_hash::FxHashMap::default();
    for i in 0..nodes {
        let r = laps.root(i);
        let f = laps.flags[r];
        let e = out.entry(r).or_default();
        e.faces += 1;
        (e.round_x, e.round_z, e.seam_x, e.seam_z) = (f.round.0, f.round.1, f.seam.0, f.seam.1);
    }
    let mut out: Vec<Routes> = out.into_values().collect();
    out.sort_by(|a, b| b.faces.cmp(&a.faces));
    out
}

/// What a component of [`Laps`] has shown: loops round each axis, steps across each seam.
#[derive(Clone, Copy, Debug, Default)]
struct Flags {
    round: (bool, bool),
    seam: (bool, bool),
}

impl Flags {
    fn or(self, o: Flags) -> Flags {
        Flags {
            round: (self.round.0 | o.round.0, self.round.1 | o.round.1),
            seam: (self.seam.0 | o.seam.0, self.seam.1 | o.seam.1),
        }
    }
}

/// Union-find with lap offsets (see [`torus_routes`]): `parent`, each node's laps from its
/// parent, and per root what its component has shown.
struct Laps {
    parent: Vec<usize>,
    lap: Vec<(i64, i64)>,
    flags: Vec<Flags>,
}

impl Laps {
    fn new(n: usize) -> Laps {
        Laps { parent: (0..n).collect(), lap: vec![(0, 0); n], flags: vec![Flags::default(); n] }
    }
    /// The root of `i` and `i`'s laps from it, compressing the path.
    fn find(&mut self, i: usize) -> (usize, (i64, i64)) {
        let mut path = Vec::new();
        let mut r = i;
        while self.parent[r] != r {
            path.push(r);
            r = self.parent[r];
        }
        // From the node nearest the root outward, each node's laps to the root.
        let mut acc = (0i64, 0i64);
        for &n in path.iter().rev() {
            acc = (acc.0 + self.lap[n].0, acc.1 + self.lap[n].1);
            self.lap[n] = acc;
            self.parent[n] = r;
        }
        (r, if path.is_empty() { (0, 0) } else { self.lap[i] })
    }
    fn root(&mut self, i: usize) -> usize {
        self.find(i).0
    }
    /// Join `a` and `b`, where `b` stands `lap` laps on from `a` (a step across a seam when
    /// `lap` is not zero).
    fn join(&mut self, a: usize, b: usize, lap: (i64, i64)) {
        let (ra, la) = self.find(a);
        let (rb, lb) = self.find(b);
        let step = Flags { round: (false, false), seam: (lap.0 != 0, lap.1 != 0) };
        if ra == rb {
            // A loop: from `a` across the edge to `b`, and back to `a` through the tree.
            let wind = (la.0 + lap.0 - lb.0, la.1 + lap.1 - lb.1);
            let looped = Flags { round: (wind.0 != 0, wind.1 != 0), seam: (false, false) };
            self.flags[ra] = self.flags[ra].or(step).or(looped);
            return;
        }
        // `rb` under `ra`: b = a + lap, so rb = b - lb = ra + la + lap - lb.
        self.parent[rb] = ra;
        self.lap[rb] = (la.0 + lap.0 - lb.0, la.1 + lap.1 - lb.1);
        self.flags[ra] = self.flags[ra].or(self.flags[rb]).or(step);
    }
}

/// Union-find with path halving. Small enough to keep here.
struct Union(Vec<usize>);

impl Union {
    fn new(n: usize) -> Union {
        Union((0..n).collect())
    }
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a] = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Material, World};

    /// A flat ring of rock with a lid of open sky over it.
    fn flat(width: u32, depth: u32) -> World {
        let config = Config {
            width,
            height: 16,
            depth,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut world = World::empty(config.clone());
        for z in 0..depth {
            for x in 0..width as i64 {
                for y in 1..=4 {
                    std::sync::Arc::make_mut(&mut world.material)[config.index(x, y, z)] = Material::Rock;
                }
            }
        }
        world
    }

    fn raise(world: &mut World, x: i64, z: u32, to: u32) {
        let c = world.config().clone();
        for y in 1..=to {
            std::sync::Arc::make_mut(&mut world.material)[c.index(x, y, z)] = Material::Rock;
        }
    }

    /// Flat ground is walkable; a wall three voxels high across the whole depth is not,
    /// until a ramp column either side of it at the front turns the climb into steps.
    #[test]
    fn a_wall_across_the_strip_closes_the_ring_and_a_ramp_opens_it() {
        let step_m = 0.5;
        let mut world = flat(16, 4);
        assert!(
            around_the_ring(&world, step_m),
            "flat ground is walkable all the way round"
        );

        // A wall at x = 8: 4 -> 7 is three voxels, 0.75 m, over the 0.5 m bound.
        for z in 0..4 {
            raise(&mut world, 8, z, 7);
        }
        world.rebuild_active_sets();
        assert!(
            !around_the_ring(&world, step_m),
            "a 0.75 m wall is a wall, not a step"
        );

        // One column of ramp either side of it, at the front: 4 -> 6 -> 7 -> 6 -> 4,
        // every step within the bound.
        raise(&mut world, 7, 0, 6);
        raise(&mut world, 9, 0, 6);
        world.rebuild_active_sets();
        assert!(
            around_the_ring(&world, step_m),
            "the ramp at the front opens the route again"
        );
    }
}
