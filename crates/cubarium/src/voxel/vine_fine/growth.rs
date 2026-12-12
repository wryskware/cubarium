use super::*;
use cubarium_voxel_flora::SpurPhase;

pub(super) struct Tree {
    runs: Vec<UV>,
    buds: Vec<(UV, f64)>,
    pub spot: UV,
}

fn line(mut a: UV, b: UV) -> Vec<UV> {
    let delta = [(b[0] - a[0]).abs(), (b[1] - a[1]).abs()];
    let mut err = delta[0] - delta[1];
    let mut path = vec![a];
    while a != b {
        let k = if (2 * err > -delta[1] && a[0] != b[0]) || a[1] == b[1] {
            0
        } else {
            1
        };
        err += if k == 0 { -delta[1] } else { delta[0] };
        a[k] += (b[k] - a[k]).signum();
        path.push(a);
    }
    path
}
fn seed(input: Input) -> i32 {
    let f = input.draw.face;
    let [x, y, z] = location(f);
    let id = input.draw.owner;
    hash(&[x, y, z, f.dir as i32, id as i32, (id >> 32) as i32]) as i32
}

pub(super) fn tree(
    w: &Wall<'_>,
    input: Input,
    solid: &impl Fn(Cell) -> bool,
    stems: &mut Layer,
) -> Tree {
    let f = input.draw.face;
    let h = seed(input);
    let node = [11, 12].map(|s| 2 + (hash(&[h, s]) % 4) as i32);
    let mut paths = Vec::new();
    let mut children = 0;
    let mut put = |p: Cell, tone, priority| {
        if w.air(p, 8, solid) {
            ink(
                stems,
                canonical(p, 8, w.world),
                Paint {
                    priority,
                    face: f,
                    tone,
                },
            );
        }
    };
    for side in 0..4 {
        let key = edge(f, side, w.world);
        let stair = w.stair(f, side);
        let links = w
            .neighbours(f, side)
            .chain(stair)
            .filter(|g| {
                let other = w.faces[g];
                other.draw.owner == input.draw.owner
                    && (input.parent == Some(*g) || other.parent == Some(f))
            })
            .map(Some);
        let root =
            (input.distance == 0 && side == if input.lip_root { 0 } else { 2 }).then_some(None);
        for link in links.chain(root) {
            let mut crossing = key;
            if link.is_some() && link == stair && side == 2 {
                crossing = edge(link.unwrap(), 0, w.world);
            }
            let ([x, y, z], a) = crossing;
            let t = 1 + (hash(&[x, y, z, a as i32, input.draw.owner as i32, 5]) % 6) as i32;
            let end = endpoint(side, t);
            let child = link.is_some_and(|g| w.faces[&g].parent == Some(f));
            children += usize::from(child);
            let (start, finish) = if child { (node, end) } else { (end, node) };
            let mid = [0, 1].map(|a| {
                ((start[a] + finish[a]) / 2 + (hash(&[h, side as i32, a as i32]) % 3) as i32 - 1)
                    .clamp(0, 7)
            });
            let mut path = line(start, mid);
            path.extend(line(mid, finish).into_iter().skip(1));
            paths.push(path);
            // At a convex fold both end cells touch the same outer corner.
            // Across a stair the lower riser owns the eight-cell tread.
            if link.is_some() && link == stair && side == 0 {
                let mut p = cell(f, 8, end, 0);
                p[1] += 1;
                let (_, _, n, sign) = axis(f.dir);
                for _ in 0..=8 {
                    put(p, Tone::Runner, 1);
                    p[n] -= sign;
                }
            } else if link.is_some_and(|g| location(g) == location(f) && g.dir != f.dir) {
                let mut p = cell(f, 8, end, 0);
                let (_, _, n, sign) = axis(link.unwrap().dir);
                p[n] += sign;
                put(p, Tone::Runner, 1);
            }
        }
    }
    let trunk = input.distance <= 1 || children >= 2;
    let tone = if input.distance <= 3 || trunk {
        Tone::OldRunner
    } else {
        Tone::Runner
    };
    for path in &paths {
        for (n, &uv) in path.iter().enumerate() {
            put(cell(f, 8, uv, 0), tone, 2);
            if let Some(q) = path.get(n + 1).filter(|_| trunk) {
                let wide = [uv[0] + (q[1] - uv[1]).abs(), uv[1] + (q[0] - uv[0]).abs()];
                put(cell(f, 8, wide, 0), tone, 2);
            }
        }
    }
    put(cell(f, 8, node, 0), Tone::Node, 3);
    for k in 0..if children == 0 { 2 } else { 1 } {
        let s = hash(&[h, 32, k]);
        let twig = line(node, [0, 1].map(|a| if s >> a & 1 == 0 { 1 } else { 6 }));
        for &uv in &twig {
            put(cell(f, 8, uv, 0), Tone::Runner, 1);
        }
        paths.push(twig);
    }
    let mut buds = Vec::new();
    for (pi, path) in paths.iter().enumerate() {
        let pi = pi as i32;
        let gap = 4 + (hash(&[h, pi, 33]) % 2) as usize;
        for n in (1 + (hash(&[h, pi, 34]) % 3) as usize..path.len()).step_by(gap) {
            let p = path[n];
            let q = path.get(n + 1).unwrap_or(&path[n - 1]);
            let r = hash(&[h, pi, n as i32, 35]);
            let sign = if (n / gap + r as usize) % 2 == 0 {
                -1
            } else {
                1
            };
            let mut away = [(p[1] - q[1]).abs() * sign, (p[0] - q[0]).abs() * sign];
            if f.dir != FaceDir::Down && away[1] > 0 {
                away = [0, -1];
            }
            let reach = 1 + ((r >> 3) % 2) as i32;
            let stalk = |m| [p[0] + away[0] * m, p[1] + away[1] * m];
            if r % 5 < 3 {
                for m in 1..=reach {
                    put(cell(f, 8, stalk(m), 0), Tone::Runner, 1);
                }
            }
            buds.push((stalk(reach + 1), unit(&[h, pi, n as i32, 36])));
        }
    }
    let runs: Vec<_> = paths.into_iter().flatten().collect();
    // Keep the entire five-wide fan above its own front cell, including the longest tube.
    let spots: Vec<_> = runs
        .iter()
        .filter(|p| (2..=5).contains(&p[0]) && (4..=7).contains(&p[1]))
        .collect();
    let spot = spots
        .get(hash(&[h, 43]) as usize % spots.len().max(1))
        .map_or([node[0], node[1].max(4)], |&&p| p);
    Tree { runs, buds, spot }
}

/// VINE-VARY (option 3): leaf-height noise is one field in world space, the same for
/// every face, plane and owner, so it runs on across faces and around rounded walls. `p` is
/// a canonical quarter cell; `wavelength` is in quarter cells.
fn noise(w: &Wall<'_>, p: Cell, salt: u64, wavelength: f32) -> f32 {
    let field = PatchField {
        scales: [0.0; 3],
        weights: [0.0; 3],
        periods: [w.world.width, if w.world.topology.wraps_z() { w.world.depth } else { 0 }],
        contrast: Contrast::Smooth,
    };
    field.octave_3d(centre(p, 4), wavelength / 4.0, salt)
}

/// Distance from a quarter cell to each eighth-cell bud or runner. In units
/// of 1/16 voxel the offsets between their centres are small, exact integers.
fn leaf_dome(tree: &Tree, [i, j]: UV, l: f64) -> f64 {
    let distance_sq = |[u, v]: UV| {
        let dx = 4 * i + 1 - 2 * u;
        let dy = 4 * j + 1 - 2 * v;
        dx * dx + dy * dy
    };
    let mut dome: f64 = 0.0;
    let mut grow = |r: f64, d2: i32| {
        let rem = r - f64::from(d2).sqrt() * 0.25;
        if rem > 0.0 {
            dome = dome.max(0.7 + 1.2 * rem);
        }
    };
    for &(p, e) in &tree.buds {
        grow((0.3 + l + 0.8 * l * l) * (0.4 + 1.1 * e), distance_sq(p));
    }
    // All runner points have the same radius. Only the nearest can win.
    if l > 0.6 && let Some(d2) = tree.runs.iter().copied().map(distance_sq).min() {
        grow((l - 0.6) * 3.0, d2);
    }
    dome
}

pub(super) fn clumps(
    w: &Wall<'_>,
    input: Input,
    look: &Look,
    tree: &Tree,
    solid: &impl Fn(Cell) -> bool,
    q: &mut Layer,
) {
    let f = input.draw.face;
    let own = look.growth(input.draw);
    if own <= 0.0 {
        return;
    }
    let near: [Option<Face>; 4] =
        std::array::from_fn(|s| w.neighbours(f, s).min_by_key(|g| (g.dir != f.dir, *g)));
    // VINE-VARY (option 3): a side with no neighbour on the face's edge but a vine face one
    // plane in or out (a stair step of a rounded wall) grows and bevels as a covered side.
    let step: [Option<Face>; 4] = std::array::from_fn(|s| near[s].is_none().then(|| w.step(f, s)).flatten());
    let edges: [f64; 4] = std::array::from_fn(|s|
        (own + near[s].or(step[s]).map_or(0.0, |g| look.growth(w.faces[&g].draw))) * 0.5);
    let drift = &look.drift;
    let bare = [0, 1, 2, 3].map(|s| near[s].is_none() && step[s].is_none());
    // Four quarters and at most two more over each edge, in [i, j] order.
    const SPAN: std::ops::Range<i32> = -2..6;
    let slot = |v: i32| (v - SPAN.start) as usize;
    let mut depths = [[(0, 0.0); 8]; 8];
    for i in SPAN {
        for j in SPAN {
            let margins = [3 - j, 3 - i, j, i];
            let mut outside = margins.iter().enumerate().filter(|(_, d)| **d < 0);
            let mut limit = 3;
            if let Some((s, d)) = outside.next() {
                if outside.next().is_some() {
                    continue;
                }
                if !near[s].is_some_and(|g| g.dir == f.dir) {
                    if *d < -1 {
                        continue;
                    }
                    limit = 2;
                }
            }
            let uv = [i, j];
            let [x, y] = uv.map(|a| ((f64::from(a) + 0.5) / 2.0 - 1.0).clamp(-1.0, 1.0));
            let (a, b) = (
                edges[if x < 0.0 { 3 } else { 1 }],
                edges[if y < 0.0 { 2 } else { 0 }],
            );
            let (x, y) = (x.abs(), y.abs());
            let l = own * (1.0 - x) * (1.0 - y)
                + a * x * (1.0 - y)
                + b * (1.0 - x) * y
                + (a + b) * 0.5 * x * y;
            if l <= 0.02 {
                continue;
            }
            let dome = if l >= 0.9 && margins.iter().all(|&v| v >= 0) {
                3.0
            } else {
                leaf_dome(tree, uv, l)
            };
            if dome == 0.0 {
                continue;
            }
            let p = canonical(cell(f, 4, uv, 0), 4, w.world);
            let addr = |s| unit(&[p[0], p[1], p[2], s]);
            // All bare sides use this column's wobble. The closest bare side
            // always has the tightest bevel. Covered sides never need wobble.
            let margin = (0..4).filter(|&s| bare[s]).map(|s| margins[s]).min();
            let wobble = || 0.7 * f64::from(noise(w, p, 31, 2.3)) + 0.3 * addr(32);
            if let Some(m) = margin && m <= 0 {
                let t = wobble();
                limit = if m < 0 {
                    i32::from(t > 0.55)
                } else {
                    i32::from(t >= 0.3) + i32::from(t >= 0.62)
                };
                if limit == 0 {
                    continue;
                }
            }
            // VINE-VARY (option 1): the world drift thins the carpet where its field is low.
            let patch = drift.at(w.world, centre(p, 4));
            let field = |n: f64| (0.5 + 0.7 * l).min(1.0)
                * (0.45 + 4.0 * n + 0.6 * (addr(7) - 0.5)) * f64::from(drift.thickness(patch));
            // The second octave can only add height. Skip it if the first
            // already rounds up to the dome or edge limit.
            let n = 0.62 * f64::from(noise(w, p, 1, 5.3));
            let mut height = limit.min(dome.round() as i32);
            if field(n) < f64::from(height) - 0.5 {
                let full = n + 0.38 * f64::from(noise(w, p, 2, 2.3));
                height = height.min(field(full).round() as i32);
            }
            if height == 3 && margin == Some(1) && wobble() < 0.45 {
                height = 2;
            }
            depths[slot(i)][slot(j)] = (height, patch);
        }
    }
    let mut put = |p, tone, priority| {
        ink(q, canonical(p, 4, w.world), Paint { priority, face: f, tone });
    };
    let depth = |[i, j]: UV| {
        depths.get(slot(i)).and_then(|row| row.get(slot(j))).map_or(0, |d| d.0)
    };
    let (_, _, n, sign) = axis(f.dir);
    for i in SPAN {
        for j in SPAN {
            let (height, patch) = depths[slot(i)][slot(j)];
            if height == 0 {
                continue;
            }
            // All three possible quarters are in one world voxel. A blocked
            // column still counts as a neighbour when finding crests.
            let mut p = cell(f, 4, [i, j], 0);
            if !w.air(p, 4, solid) {
                continue;
            }
            let crest = height == 3
                || (height == 2
                    && [[i - 1, j], [i + 1, j], [i, j - 1], [i, j + 1]]
                        .into_iter().all(|uv| depth(uv) < 2));
            let tip = crest && {
                let [x, y, z] = canonical(p, 4, w.world);
                unit(&[x, y, z, 9]) < 0.16
            };
            let priority = if (0..4).contains(&i) && (0..4).contains(&j) { 6 } else { 5 };
            for k in 0..height {
                let relief = if k + 1 == height && tip {
                    1.0
                } else if height >= 2 {
                    0.5
                } else {
                    0.0
                };
                put(p, drift.tone(relief, patch), priority);
                p[n] += sign;
            }
        }
    }
    let h = seed(input);
    let under = f.dir == FaceDir::Down;
    for i in 0..4 {
        for j in if under { 0..4 } else { -1..0 } {
            if unit(&[h, i, j, 51]) >= if under { 0.3 } else { 0.55 }
                || own <= 0.08 + 0.5 * unit(&[h, i, j, 56])
            {
                continue;
            }
            let k = if under {
                0
            } else {
                (hash(&[h, i, 52]) % 2) as i32
            };
            let mut p = cell(f, 4, [i, j], k);
            let patch = drift.at(w.world, centre(canonical(p, 4, w.world), 4));
            let len = 1
                + i32::from(under)
                + (unit(&[h, i, j, 53]).powf(1.5) * 7.0 * (0.3 + 0.7 * own)) as i32;
            for m in 0..len {
                let mut behind = p;
                behind[n] -= sign * (1 + k);
                if !w.air(p, 4, solid) || (!under && !w.air(behind, 4, solid)) {
                    break;
                }
                put(p, drift.tone(if m + 1 == len { 1.0 } else { 0.5 }, patch), 4);
                p[1] -= 1;
            }
        }
    }
}

/// **FRUIT-BUNCH: one bunch on the face** (Wrysk 2026-12-07 chose layout 3, "fewer and
/// bigger"): two spurs at twice the size round a point of the face, both in its phase, each
/// with its own shape. The sim hangs a bunch only on its bunch faces, so this is drawn only
/// where it holds one ([`accent`] draws nothing bare or spent).
pub(super) fn bunch(w: &Wall<'_>, input: Input, surface: &impl Fn(Cell) -> bool, solid: &impl Fn(Cell) -> bool, out: &mut Layer) {
    let s = seed(input);
    let h = hash(&[s, 91]);
    let centre = [(h % 8) as i32, ((h >> 12) % 8) as i32];
    for k in 0..2 {
        let hk = hash(&[s, k, 92]);
        let at = [(centre[0] + (hk % 9) as i32 - 4).clamp(0, 7), (centre[1] + ((hk >> 10) % 9) as i32 - 4).clamp(0, 7)];
        let mut one = input;
        one.draw.owner = one.draw.owner.wrapping_add(k as u64 * 7919);
        accent(w, one, at, 2, surface, solid, out);
    }
}

pub(super) fn accent(
    w: &Wall<'_>,
    input: Input,
    [i, j]: UV,
    scale: i32,
    surface: &impl Fn(Cell) -> bool,
    solid: &impl Fn(Cell) -> bool,
    out: &mut Layer,
) {
    let phase = input.draw.spur;
    if matches!(phase, SpurPhase::Bare | SpurPhase::Spent)
        || (input.draw.dormant && phase != SpurPhase::Fruit)
    {
        return;
    }
    let f = input.draw.face;
    let under = f.dir == FaceDir::Down;
    let top = |a, b| {
        (0..8)
            .rev()
            .find(|&k| surface(canonical(cell(f, 8, [a, b], k), 8, w.world)))
            .unwrap_or(-1)
    };
    let mut k = top(i, j) + 1;
    if !under {
        for a in -2..=2 {
            for b in 0..5 {
                k = k.max(1 + top(i + a, j - b));
            }
        }
    }
    let mut write = |p, tone| {
        if w.air(p, 8, solid) {
            ink(
                out,
                canonical(p, 8, w.world),
                Paint {
                    priority: 8,
                    face: f,
                    tone,
                },
            );
        }
    };
    for n in top(i, j) + 1..k {
        write(cell(f, 8, [i, j], n), Tone::Runner);
    }
    let mut put = |a: i32, h: i32, o: i32, tone| {
        for da in 0..scale {
            for dh in 0..scale {
                for dz in 0..scale {
                    let (a, h, o) = (a * scale + da, h * scale + dh, o * scale + dz);
                    let p = if under {
                        cell(f, 8, [i + a, j + o], k + h)
                    } else {
                        cell(f, 8, [i + a, j - h], k + o)
                    };
                    write(p, tone);
                }
            }
        }
    };
    let hs = hash(&[seed(input), 41]);
    put(0, 0, 0, Tone::Runner);
    match phase {
        SpurPhase::Flower => {
            put(0, 1, 0, Tone::Runner);
            let side = if hs & 1 == 0 { -1 } else { 1 };
            for branch in [0, side, -side]
                .into_iter()
                .take(if hs % 3 == 0 { 2 } else { 3 })
            {
                let h = if branch == 0 { 2 } else { 1 };
                put(branch, h, 0, Tone::Bell);
                let extra = branch != 0 || hs & 2 != 0;
                if extra {
                    put(2 * branch, h + 1, 0, Tone::Bell);
                }
                for o in 0..2 {
                    put(2 * branch, h + 1 + i32::from(extra), o, Tone::Tip);
                }
            }
        }
        SpurPhase::Fruit => {
            let s = (hs & 1) as i32;
            for (a, h, o) in [
                (0, 1, 0),
                (1, 1, 0),
                (-1 + s, 2, 0),
                (s, 2, 0),
                (1 + s, 2, 0),
                (s, 3, 0),
                (s, 2, 1),
            ] {
                put(a, h, o, Tone::Bead);
            }
            put(1 - s, 1, 1, Tone::Tip);
            if hs & 2 != 0 {
                put(s, 3, 1, Tone::Bead);
            }
            if hs & 4 != 0 {
                put(1 - s, 3, 0, Tone::Bead);
            }
            if hs & 8 != 0 {
                put(-1 + 2 * s, 2, 1, Tone::Tip);
            }
        }
        SpurPhase::Bud => {
            put(0, 1, 0, Tone::Runner);
            put(0, 2, 0, Tone::Bell);
        }
        _ => {}
    }
}
