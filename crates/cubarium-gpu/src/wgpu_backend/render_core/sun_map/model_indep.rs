//! SUN-MAP-TESTS: independent tests of the sun map's model (`model.rs`, which the shaders
//! follow step for step) at the edges of SUN-MAP-SHARE's three rules: **corners** (a texel's
//! two-bit code), **square** (the builder counts a cell only where its shadow meets the
//! texel's own square) and **own** (an ask whose own cell is a whole caster is dark).
//!
//! The law: a sure answer (lit or dark) is the ray's; a wrong pixel is never acceptable.
//! Every expectation here comes from [`truth`], a brute-force ray of this file (each caster
//! cell's box, with its ring and torus images, met by the ray in `f64`, with a margin either
//! side so that a ray grazing a face, edge or corner is left out rather than guessed), or from
//! geometry worked by hand in the comments. Nothing here reads the model's own ray
//! (`World::ray`) or copies the builder's walk.
#![forbid(unsafe_code)]

use super::model::{Frame, I3, Lazy, Rules, SUN_MARCH, V3, World};

/// What the sun ray from an ask gives, by brute force.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Truth {
    Lit,
    Dark,
    /// Some but not all of the sun: a part-way cell on the ray and no whole caster.
    Part,
    /// The ray passes within `EPS` of a caster's box without entering it by `EPS`: which side
    /// `f32` puts it on is not this oracle's to say.
    Unclear,
}

/// The oracle's margin (voxels). The march is `f32` over a few hundred voxels at most
/// (relative error 6e-8, so under 1e-5 here), and a sun component under 1e-7 that the march
/// treats as none drifts under 1e-5 over the rays these scenes cast.
const EPS: f64 = 2e-5;

/// A world as a list of cells, kept apart from the model's `World` so the oracle reads only
/// what the test put there.
#[derive(Clone)]
struct Scene {
    w: i32,
    h: i32,
    d: i32,
    wrap_z: bool,
    top: i32,
    cells: Vec<(I3, f32)>,
}

impl Scene {
    fn new(w: i32, h: i32, d: i32, wrap_z: bool) -> Self {
        Self { w, h, d, wrap_z, top: h, cells: Vec::new() }
    }
    fn put(&mut self, c: I3, op: f32) {
        assert!((0..self.w).contains(&c[0]) && (0..self.h).contains(&c[1]) && (0..self.d).contains(&c[2]), "fixture: {c:?} off the scene");
        self.cells.retain(|(k, _)| *k != c);
        if op > 0.0 {
            self.cells.push((c, op));
        }
    }
    fn floor(mut self) -> Self {
        for x in 0..self.w {
            for z in 0..self.d {
                self.put([x, 0, z], 1.0);
            }
        }
        self
    }
    /// The opacity of cell `c` in any lap: open above the cut and off a strip's ends.
    fn op(&self, c: I3) -> f32 {
        if c[1] < 0 || c[1] >= self.top || (!self.wrap_z && !(0..self.d).contains(&c[2])) {
            return 0.0;
        }
        let k = [c[0].rem_euclid(self.w), c[1], if self.wrap_z { c[2].rem_euclid(self.d) } else { c[2] }];
        self.cells.iter().find(|(n, _)| *n == k).map_or(0.0, |&(_, op)| op)
    }
    fn world(&self) -> World {
        let mut world = World::new(self.w, self.h, self.d, self.wrap_z);
        world.top = self.top;
        for &(c, op) in &self.cells {
            world.set(c, op);
        }
        world
    }
}

/// The interval of `t` over which `p + t s` lies inside the unit box at `lo` grown by `g`
/// (shrunk where `g < 0`), open at its ends.
fn slab(p: [f64; 3], s: [f64; 3], lo: [f64; 3], g: f64) -> Option<(f64, f64)> {
    let (mut a, mut b) = (f64::NEG_INFINITY, f64::INFINITY);
    for i in 0..3 {
        let (l, h) = (lo[i] - g, lo[i] + 1.0 + g);
        if s[i] == 0.0 {
            if !(p[i] > l && p[i] < h) {
                return None;
            }
        } else {
            let (t0, t1) = ((l - p[i]) / s[i], (h - p[i]) / s[i]);
            a = a.max(t0.min(t1));
            b = b.min(t0.max(t1));
        }
    }
    (a < b).then_some((a, b))
}

/// The sun ray from `p` in (or on) cell `cell` toward `sun`, by brute force. As every sun ray
/// of the renderer does, it reads `cell` first (whatever side of it `p` is on), and from there
/// can only reach cells that are level with or sunward of `cell` on every axis (and level on an
/// axis the sun has under 1e-7 of: the ray's walk does not move along it). Above the cut and
/// off a strip's ends is open; the ray ends at the cut. A scene whose ray could run past the
/// march's reach (`SUN_MARCH` crossings) is not asked.
fn truth(sc: &Scene, p: V3, cell: I3, sun: V3) -> Truth {
    let s = sun.map(f64::from);
    let p64 = p.map(f64::from);
    assert!(s[1] > 0.0, "fixture: a sun below the horizon");
    // The march's first cell: above the cut or off a strip's end it stops, lit; below the
    // world it is dark.
    if cell[1] >= sc.top || (!sc.wrap_z && !(0..sc.d).contains(&cell[2])) {
        return Truth::Lit;
    }
    if cell[1] < 0 {
        return Truth::Dark;
    }
    let own = sc.op(cell);
    if own >= 1.0 {
        return Truth::Dark;
    }
    let t_out = (f64::from(sc.top) - p64[1]) / s[1];
    let cap = f64::from(SUN_MARCH) / (s[0].abs() + s[1].abs() + s[2].abs());
    assert!(t_out < cap - 2.0, "fixture: a ray from {p:?} could run past the march's reach");
    let moves: [bool; 3] = std::array::from_fn(|a| sun[a].abs() > 1e-7);
    let span = |a: usize| {
        let (x0, x1) = (p64[a], p64[a] + t_out * s[a]);
        (x0.min(x1) - 2.0, x0.max(x1) + 2.0)
    };
    let laps = |c: i32, n: i32, a: usize| {
        let (lo, hi) = span(a);
        let n = f64::from(n);
        ((lo - f64::from(c) - 1.0) / n).floor() as i32..=((hi - f64::from(c)) / n).ceil() as i32
    };
    let (mut part, mut unclear) = (own > 0.0, false);
    for &(c, op) in &sc.cells {
        if c[1] >= sc.top {
            continue;
        }
        for kx in laps(c[0], sc.w, 0) {
            for kz in if sc.wrap_z { laps(c[2], sc.d, 2) } else { 0..=0 } {
                let n = [c[0] + kx * sc.w, c[1], c[2] + kz * sc.d];
                if n == cell || (0..3).any(|a| if moves[a] { f64::from(n[a] - cell[a]) * s[a] < 0.0 } else { n[a] != cell[a] }) {
                    continue;
                }
                let lo = n.map(f64::from);
                if let Some((a, b)) = slab(p64, s, lo, -EPS)
                    && b.min(t_out) > a.max(0.0)
                {
                    if op >= 1.0 {
                        return Truth::Dark;
                    }
                    part = true;
                } else if let Some((a, b)) = slab(p64, s, lo, EPS)
                    && b.min(t_out + EPS) >= a.max(0.0)
                {
                    unclear = true;
                }
            }
        }
    }
    if unclear {
        Truth::Unclear
    } else if part {
        Truth::Part
    } else {
        Truth::Lit
    }
}

/// Asks round the cells of `sc` whose box meets `roi` (x, y, z ranges, cells): on each face
/// of each cell, points on a grid (finer on faces turned up, where shadows fall), with points
/// on and a hair inside the face's edges and corners, asked from the open cell across (as a
/// face's light is) and from the cell itself (an ask inside a caster: a plant's face inside its
/// crown, a figure in a log). `lap` copies them a whole ring (and torus) lap away.
fn asks(sc: &Scene, roi: [std::ops::Range<i32>; 3], lap: [i32; 3]) -> Vec<(V3, I3)> {
    const COARSE: [f32; 7] = [0.0, 1e-4, 0.3, 0.5, 0.7, 1.0 - 1e-4, 1.0];
    let fine: Vec<f32> = (0..=8).map(|i| i as f32 / 8.0).chain([1e-4, 1.0 - 1e-4]).collect();
    let mut out = Vec::new();
    for &(c, op) in &sc.cells {
        if !(0..3).all(|a| roi[a].contains(&c[a])) || c[1] >= sc.top {
            continue;
        }
        for (axis, dir) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
            let mut across = c;
            across[axis] += dir;
            let open = sc.op(across) < 1.0;
            let grid: &[f32] = if axis == 1 && dir > 0 { &fine } else { &COARSE };
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            for &i in grid {
                for &j in grid {
                    let mut p = c.map(|x| x as f32);
                    p[axis] += if dir > 0 { 1.0 } else { 0.0 };
                    p[a] += i;
                    p[b] += j;
                    let shift = |q: I3| std::array::from_fn(|k| q[k] + lap[k]);
                    let pl: V3 = std::array::from_fn(|k| p[k] + lap[k] as f32);
                    if open {
                        out.push((pl, shift(across)));
                    }
                    let coarse = COARSE.contains(&i) && COARSE.contains(&j);
                    if coarse && (op >= 1.0 || (i - 0.5).abs() < 0.3 && (j - 0.5).abs() < 0.3) {
                        out.push((pl, shift(c)));
                    }
                }
            }
        }
    }
    out
}

#[derive(Default, Debug)]
struct Tally {
    asks: usize,
    lit: usize,
    dark: usize,
    unclear: usize,
    wrong: usize,
    first: Vec<String>,
}

impl Tally {
    fn line(&self) -> String {
        format!("{} asks ({} the oracle leaves out), answered {} lit and {} dark, {} wrong", self.asks, self.unclear, self.lit, self.dark, self.wrong)
    }
}

/// Each ask read from the map `frame` holds of `sc` (built as the device builds it: empty
/// bricks skipped) under `rules`, against [`truth`].
fn check(sc: &Scene, frame: Frame, rules: Rules, asks: &[(V3, I3)], what: &str, tally: &mut Tally) {
    let world = sc.world();
    let map = Lazy::new(&world, frame, true, rules);
    for &(p, cell) in asks {
        // Asks from past a strip's end are asked too (SUN-MAP-FIX2: the map leaves them to the
        // ray; `a_face_at_a_strips_end_asked_from_past_it_is_the_marchs`).
        let said = map.read(p, cell).said;
        let t = truth(sc, p, cell, frame.sun);
        tally.asks += 1;
        tally.unclear += usize::from(t == Truth::Unclear);
        tally.lit += usize::from(said == 1);
        tally.dark += usize::from(said == 0);
        let wrong = matches!((said, t), (1, Truth::Dark | Truth::Part) | (0, Truth::Lit | Truth::Part));
        if wrong {
            tally.wrong += 1;
            if tally.first.len() < 8 {
                tally.first.push(format!("{what}: ask {p:?} from cell {cell:?}: the map says {said}, the ray {t:?} (sun {:?}, pitch {})", frame.sun, frame.pitch));
            }
        }
    }
}

fn unit(v: V3) -> V3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|x| x / l)
}

/// The sun `up` degrees above the horizon toward `round` degrees about y from +x (toward +z).
fn sun_at(up: f32, round: f32) -> V3 {
    let (up, round) = (up.to_radians(), round.to_radians());
    [up.cos() * round.cos(), up.sin(), up.cos() * round.sin()]
}

/// The maps a test reads: the device's window fit round `focus` at 8 and 4 texels a voxel (the
/// second as wide as the device's 4096, its origin far up the sun), the first also laid off its
/// whole-voxel texel edges by an odd fraction of a texel along U and V, the second by half.
fn frames(sun: V3, focus: V3, top: i32) -> Vec<Frame> {
    let mut out = Vec::new();
    for (pitch, side) in [(8.0, 512), (4.0, 4096)] {
        let fit = Frame::fit(sun, focus, pitch, side, top);
        for (du, dv) in if pitch == 8.0 { [(0.0, 0.0), (0.37, 0.71)] } else { [(0.0, 0.0), (0.5, 0.5)] } {
            let mut f = fit;
            f.origin = std::array::from_fn(|a| f.origin[a] - (du * f.u[a] + dv * f.v[a]) / pitch);
            out.push(f);
        }
    }
    out
}

/// An L-shaped step one cell high round an inner corner: a floor (top at y = 1), and on it
/// cells at y = 1 where x >= 8 or z >= 10, so the inner corner's tread cell is (7, 1, 9).
fn step(w: i32, d: i32) -> Scene {
    let mut s = Scene::new(w, 6, d, false).floor();
    for x in 0..w {
        for z in 0..d {
            if x >= 8 || z >= 10 {
                s.put([x, 1, z], 1.0);
            }
        }
    }
    s
}

/// The suns the corner tests take: slanted from each quarter (so each side axis the code can
/// name has a sun component of its own, either way), a low sun, and suns nearly along the
/// landing plane's axis (y): one with x and z parts of 1e-3 and 5e-8 (under the 1e-7 the walk
/// and the reader treat as none), and straight down.
fn corner_suns() -> Vec<(&'static str, V3)> {
    vec![
        ("slanted, from -x and +z", unit([-1.0, 1.4, 0.45])),
        ("slanted, from -x and -z", unit([-0.7, 1.0, -0.6])),
        ("slanted, from +x and +z", unit([0.8, 1.1, 0.5])),
        ("slanted, from +x and -z", sun_at(38.0, -63.0)),
        ("low, 9 degrees", sun_at(9.0, 200.0)),
        ("nearly along y", unit([-1e-3, 1.0, 5e-8])),
        ("straight down", [0.0, 1.0, 0.0]),
    ]
}

fn report(what: &str, t: &Tally) {
    eprintln!("{what}: {}", t.line());
    assert_eq!(t.wrong, 0, "{what}: the map answered {} of {} asks against the ray: {:#?}", t.wrong, t.asks, t.first);
}

/// **Corners: at the inner corner of a step, with a caster level with, one cell sunward of
/// and one cell anti-sunward of the tread's cells along the side axis, the map never answers
/// against the ray.** A cell is put above the tread (y = 2) by the x riser's foot at x = 7
/// (level with the tread's last column), x = 6 (sunward of it for a sun from -x) or x = 8
/// (anti-sunward), and the same along z by the z riser (z = 9, 8, 10). Under each of
/// [`corner_suns`], every ask round the corner, on both maps of [`frames`] laid three ways.
///
/// And the rule is live, by hand: under a sun from -x the x riser's cells (x = 8, y = 1) lie
/// in front of the tread's plane (y = 1) and within the square of a texel whose line lands on
/// the tread within 0.1 voxel of the riser's foot (half a texel at 4 a voxel is 0.126 voxel
/// along U and V), so its code cannot be 0, while all of them are ahead of the tread's last
/// column (x = 7) along x, so code 1 (x) is true of it. A ray from the tread there goes toward
/// -x, away from the riser: lit. With the corner rule some such asks are answered lit that
/// the rule before it (a texel clear of everything in front of its plane, or nothing) could
/// not answer.
#[test]
fn corners_never_answer_against_the_ray_round_a_step() {
    let mut all = Tally::default();
    for (probe, cells) in [
        ("no probe", vec![]),
        ("level", vec![[7, 2, 4], [3, 2, 9]]),
        ("one cell sunward", vec![[6, 2, 4], [3, 2, 8]]),
        ("one cell anti-sunward", vec![[8, 2, 4], [3, 2, 10]]),
    ] {
        let mut sc = step(16, 16);
        for c in cells {
            sc.put(c, 1.0);
        }
        let asked = asks(&sc, [5..11, 0..4, 1..13], [0; 3]);
        for (name, sun) in corner_suns() {
            for f in frames(sun, [8.0, 1.0, 8.0], sc.top) {
                check(&sc, f, Rules::NOW, &asked, &format!("{probe}, {name}"), &mut all);
            }
        }
    }
    report("round a step", &all);
    assert!(all.lit > 0 && all.dark > 0, "fixture: the map answered nothing one way ({})", all.line());

    // The rule is live: asks on the tread 0.02 to 0.08 voxel from the riser's foot, far from
    // the z riser, under a sun from -x (and +z) at 4 texels a voxel.
    let sc = step(16, 16);
    let sun = unit([-1.0, 1.4, 0.45]);
    let foot: Vec<(V3, I3)> = (1..=4).flat_map(|i| (0..16).map(move |k| ([8.0 - 0.02 * i as f32, 1.0, 2.0 + 0.25 * k as f32], [7, 1, 2 + k / 4]))).collect();
    assert!(foot.iter().all(|&(p, c)| truth(&sc, p, c, sun) == Truth::Lit), "fixture: an ask at the riser's foot is not lit");
    let world = sc.world();
    let (mut gained, mut lost) = (0, 0);
    for f in frames(sun, [8.0, 1.0, 8.0], sc.top).into_iter().filter(|f| f.pitch == 4.0) {
        let (with, without) = (Lazy::new(&world, f, true, Rules::NOW), Lazy::new(&world, f, true, Rules { corners: false, ..Rules::NOW }));
        for &(p, c) in &foot {
            let (a, b) = (with.read(p, c).said, without.read(p, c).said);
            gained += usize::from(a == 1 && b != 1);
            lost += usize::from(a != 1 && b == 1);
        }
    }
    eprintln!("the riser's foot: {gained} asks answered lit by the corner rule alone, {lost} lit only without it");
    assert!(gained > 0, "the corner rule answers no ask at the riser's foot that the rule before it could not");
}

/// **Corners across the ring's seam, the torus's seam and the slicer's cut.** The step's
/// corner put on the seams (its riser cells at x = 0..3 and z = 0..2, the tread's last column
/// at x = 11 and z = 11, a lap away), asked from both laps; and the step with risers three
/// cells high cut at y = 2 and at y = 3 (the cut runs through the risers and the probes on
/// them). Each against [`truth`] under [`corner_suns`].
#[test]
fn corners_never_answer_against_the_ray_across_seams_and_the_cut() {
    let mut all = Tally::default();
    let mut torus = Scene::new(12, 6, 12, true).floor();
    for x in 0..12 {
        for z in 0..12 {
            if x < 4 || z < 3 {
                torus.put([x, 1, z], 1.0);
            }
        }
    }
    torus.put([11, 2, 6], 1.0);
    torus.put([6, 2, 11], 1.0);
    let mut seam_asks = asks(&torus, [0..12, 0..4, 0..12], [0; 3]);
    seam_asks.extend(asks(&torus, [8..12, 0..4, 0..12], [-12, 0, 0]));
    seam_asks.extend(asks(&torus, [0..12, 0..4, 8..12], [0, 0, -12]));
    for (name, sun) in corner_suns() {
        for f in frames(sun, [0.0, 1.0, 0.0], torus.top) {
            check(&torus, f, Rules::NOW, &seam_asks, &format!("ring and torus seams, {name}"), &mut all);
        }
    }
    let mut tall = step(16, 16);
    for x in 0..16 {
        for z in 0..16 {
            if x >= 8 || z >= 10 {
                tall.put([x, 2, z], 1.0);
                tall.put([x, 3, z], 1.0);
            }
        }
    }
    tall.put([7, 2, 4], 1.0);
    tall.put([6, 3, 6], 1.0);
    tall.put([3, 2, 9], 1.0);
    for top in [2, 3] {
        let mut cut = tall.clone();
        cut.top = top;
        let asked = asks(&cut, [5..11, 0..5, 1..13], [0; 3]);
        for (name, sun) in corner_suns() {
            for f in frames(sun, [8.0, 1.0, 8.0], cut.top) {
                check(&cut, f, Rules::NOW, &asked, &format!("cut at {top}, {name}"), &mut all);
            }
        }
    }
    report("seams and the cut", &all);
    assert!(all.lit > 0 && all.dark > 0, "fixture: the map answered nothing one way ({})", all.line());
}

/// **Corners: a line that lands on two lattice planes at once.** Under a sun straight down
/// (and one 1e-3 off it along x), the map laid so that texel centres fall on whole x (half a
/// texel off the fit's whole-voxel edges): those lines run down the step's riser face (x = 8)
/// and land on its top edge, on the planes y = 2 and x = 8 at once, where the code's side
/// axis cannot be told; the reader must not use code 1 or 2 there. Against [`truth`].
#[test]
fn corners_never_answer_against_the_ray_where_a_line_lands_on_an_edge() {
    let mut all = Tally::default();
    let mut sc = step(16, 16);
    sc.put([7, 2, 5], 1.0);
    sc.put([9, 2, 12], 1.0);
    let asked = asks(&sc, [5..11, 0..4, 1..14], [0; 3]);
    for sun in [[0.0, 1.0, 0.0], unit([1e-3, 1.0, 0.0]), unit([-1e-3, 1.0, 2e-3])] {
        for pitch in [8.0, 4.0] {
            let fit = Frame::fit(sun, [8.0, 1.0, 8.0], pitch, 512, sc.top);
            for (du, dv) in [(0.5, 0.0), (0.5, 0.5), (0.0, 0.5)] {
                let mut f = fit;
                f.origin = std::array::from_fn(|a| f.origin[a] - (du * f.u[a] + dv * f.v[a]) / pitch);
                check(&sc, f, Rules::NOW, &asked, &format!("lines on edges, sun {sun:?}"), &mut all);
            }
        }
    }
    report("lines on edges", &all);
}

/// **Square: a wall a cell thick seen edge-on, its shadow's edge at the edge of a texel's
/// square, the square's allowance, and a hair either side.** A wall of cells x = 8..10,
/// y = 1..4 at z = 7 under suns in the x-y plane: U is then +-z, so a cell's shadow across U
/// is exactly its own z extent (7..8), the wall's shadow on the floor a strip z = 7..8 with
/// straight edges, and the frame laid so that a texel's centre lies 0.0, 0.2, 0.45, 0.5,
/// 0.505, 0.51, 0.55 and 0.8 texel off the strip's edge (z = 8 and z = 7). Asks on the
/// floor across each edge at 1/64 voxel steps and 1e-4 either side of it. By hand: an ask at
/// z just under 8 under the wall's shadow is dark (its ray stays at that z, in the wall's
/// column, and meets the wall), one just over it lit (its ray never leaves z > 8); the
/// texel whose centre is 0.2 texel past the edge has the wall within its square (a square of
/// half 0.505 texel), so a reader of it must not call the shadow side lit. And an off-axis
/// sun over a lone pillar: cells inside the world-axis reach of a line but outside its U/V
/// slab, asked round the whole shadow's outline.
#[test]
fn square_never_answers_against_the_ray_at_a_shadows_edge() {
    let mut all = Tally::default();
    let mut wall = Scene::new(24, 6, 16, false).floor();
    for x in 8..10 {
        for y in 1..4 {
            wall.put([x, y, 7], 1.0);
        }
    }
    for sun in [unit([1.0, 1.0, 0.0]), unit([-1.0, 0.8, 0.0]), unit([1.0, 1.0, 1e-3])] {
        for pitch in [8.0f32, 4.0] {
            let fit = Frame::fit(sun, [8.0, 1.0, 8.0], pitch, 512, wall.top);
            // The floor across the strip's two edges, along the shadow.
            let mut asked = Vec::new();
            let (x0, x1) = if sun[0] > 0.0 { (4, 9) } else { (9, 14) };
            for edge in [7.0f32, 8.0] {
                for x in x0..x1 {
                    for k in -32..=32 {
                        let off = if k == -32 { -1e-4 } else if k == 32 { 1e-4 } else { k as f32 / 64.0 };
                        let p = [x as f32 + 0.5, 1.0, edge + off];
                        asked.push((p, [x, 1, p[2].floor() as i32]));
                    }
                }
            }
            for lay in [0.0, 0.2, 0.45, 0.5, 0.505, 0.51, 0.55, 0.8] {
                let mut f = fit;
                // U is +-z: lay the texel centres `lay` texel past whole z (the fit puts them
                // half a texel past it).
                let shift = (lay - 0.5) / pitch;
                f.origin = std::array::from_fn(|a| f.origin[a] + shift * f.u[a] * f.u[2].signum());
                check(&wall, f, Rules::NOW, &asked, &format!("the wall edge-on, sun {sun:?}, centres {lay} texel off"), &mut all);
            }
        }
    }
    let mut pillar = Scene::new(16, 6, 16, false).floor();
    for y in 1..4 {
        pillar.put([7, y, 7], 1.0);
    }
    pillar.put([8, 3, 7], 1.0);
    for sun in [unit([1.0, 1.0, 0.7]), unit([-0.4, 1.0, 0.9]), sun_at(20.0, 137.0)] {
        let mut asked = asks(&pillar, [6..10, 1..4, 6..9], [0; 3]);
        // The floor round the shadow on a grid of 1/24 voxel.
        for i in 0..24 * 12 {
            for k in 0..24 * 12 {
                let p = [1.0 + i as f32 / 24.0, 1.0, 1.0 + k as f32 / 24.0];
                if (i + k) % 3 == 0 {
                    asked.push((p, [p[0].floor() as i32, 1, p[2].floor() as i32]));
                }
            }
        }
        for f in frames(sun, [7.0, 1.0, 7.0], pillar.top) {
            check(&pillar, f, Rules::NOW, &asked, &format!("a lone pillar, sun {sun:?}"), &mut all);
        }
    }
    report("shadows' edges", &all);
    assert!(all.lit > 0 && all.dark > 0, "fixture: the map answered nothing one way ({})", all.line());
}

/// SUN-MAP-FIX2: **Square: a whole cell asked from on its own edge, where that edge lies on
/// the border between two texels' squares.** Under a sun in the x-y plane from -x, U is -z,
/// and under one in the z-y plane from +z, U is -x: the device's window then puts its texels'
/// borders on whole z (or x), on the cells' own faces. A lone cube in the air, a pillar and a
/// slab on a floor, each asked from inside itself on a grid of its faces with their edges and
/// corners, under suns 9, 30 and 60 degrees up. By hand: an ask on the cube's edge at z = 8
/// (its -z face) is inside the cube (dark: the ray reads the cell it leaves from first); the
/// texel it reads lies across the border, its square (half a texel, U = -z) reaching from
/// z = 8 - 1/pitch to z = 8 exactly, so the cube's shadow (z 8..9) meets that square at its
/// edge alone, and the builder's `f32` decides whether it counts: a square of half exactly half
/// a texel can leave the cube out, its code 0, and the ask is then answered lit. The allowance
/// (`SM_REACH`, 0.505 texel, and `SM_REACH_F32`) counts it. The tests before this caught a
/// square of exactly half a texel only at the torus's seam (the corner x = 0, z = 0, where
/// U = 0 under any sun).
#[test]
fn square_holds_a_whole_cell_asked_from_its_own_edge_on_a_texels_border() {
    let mut sc = Scene::new(16, 7, 16, false).floor();
    sc.put([8, 3, 8], 1.0);
    for y in 1..4 {
        sc.put([5, y, 10], 1.0);
    }
    for x in 9..12 {
        sc.put([x, 1, 4], 1.0);
    }
    let asked: Vec<(V3, I3)> = asks(&sc, [3..13, 1..5, 3..12], [0; 3]).into_iter().filter(|&(_, c)| sc.op(c) >= 1.0).collect();
    let mut all = Tally::default();
    let mut inside = 0;
    for up in [9.0f32, 30.0, 60.0] {
        for sun in [sun_at(up, 180.0), sun_at(up, 90.0)] {
            for f in frames(sun, [8.0, 2.0, 8.0], sc.top) {
                check(&sc, f, Rules::NOW, &asked, &format!("a whole cell asked from its own edge, sun {sun:?}"), &mut all);
                inside += asked.len();
            }
        }
    }
    report("whole cells asked from their own edges", &all);
    assert!(inside > 0 && all.dark > 0, "fixture: no ask from inside a whole cell answered ({})", all.line());
}

/// **Own: an ask from inside a whole caster is dark, and one from inside a part-way cell is
/// never answered from the map's lit side.** Cells on a floor: a whole one standing on it
/// (a log), a whole one in the air (a crown cell, a hard interim animal), a part-way one in
/// the air (a fading trunk or crown cell, half way) over a floor whose texels' lines cross it,
/// and a whole one under a part-way one. By hand: every ray reads the cell it leaves from
/// first, so an ask inside a whole cell is dark whatever lies sunward, and one inside a
/// part-way cell is part light unless a whole caster lies on its ray; the floor under the
/// part-way cell's shadow is part light (the map must leave it to the ray). The model's own
/// rule takes any whole cell; the shaders' (`smOwnShade`) take every whole cell but terrain,
/// a subset, so this bounds them too. Under suns from four quarters, a low one and straight
/// down.
#[test]
fn own_asks_inside_a_whole_cell_are_dark_and_part_way_ones_are_never_lit() {
    let mut sc = Scene::new(16, 7, 16, false).floor();
    sc.put([4, 1, 4], 1.0);
    sc.put([10, 4, 5], 1.0);
    sc.put([6, 3, 11], 0.5);
    sc.put([11, 2, 11], 1.0);
    sc.put([11, 3, 11], 0.6);
    let mut tally = Tally::default();
    let mut inside_whole = 0;
    let suns = [unit([1.0, 1.2, 0.4]), unit([-0.6, 1.0, -0.9]), unit([0.3, 1.0, -0.2]), sun_at(12.0, 75.0), [0.0, 1.0, 0.0]];
    let mut asked = asks(&sc, [2..14, 1..7, 2..14], [0; 3]);
    // The floor, where the cells' shadows fall, a quarter voxel apart.
    for i in 4..60 {
        for k in 4..60 {
            let p = [i as f32 / 4.0 + 0.01, 1.0, k as f32 / 4.0 + 0.02];
            asked.push((p, [i / 4, 1, k / 4]));
        }
    }
    for sun in suns {
        for f in frames(sun, [8.0, 2.0, 8.0], sc.top) {
            check(&sc, f, Rules::NOW, &asked, &format!("own cells, sun {sun:?}"), &mut tally);
            let world = sc.world();
            let map = Lazy::new(&world, f, true, Rules::NOW);
            for &(p, cell) in &asked {
                if sc.op(cell) >= 1.0 && cell[1] > 0 {
                    inside_whole += 1;
                    assert_eq!(map.read(p, cell).said, 0, "an ask at {p:?} inside the whole cell {cell:?} is not answered dark (sun {sun:?}, pitch {})", f.pitch);
                }
            }
        }
    }
    assert!(inside_whole > 0);
    report("own cells", &tally);
}

/// **A face at a non-wrapping strip's end, asked from the cell past the end, is the march's.**
/// By hand: a floor (cells y = 0) on a strip 8 deep; the ask is the centre of the -z face of
/// floor cell (3, 0, 0), p = (3.5, 0.5, 0.0), from the open cell across it, (3, 0, -1), past the
/// strip's end, as `rcLit` asks a face (from the cell across it). The sun leans toward +z, so
/// the ray from p runs into the floor cell. Every march of the renderer (`rcSun`,
/// `mrPlantSun`, `World::ray`) stops at once in a cell past a strip's end (`offZ`): it says
/// lit. The map must then not say dark.
///
/// SUN-MAP-FIX2 sharpens this to the law the map now keeps: it leaves such an ask to the ray
/// (-1), and so the bottom face of a floor cell asked from under the world (the march: dark).
/// Why not "not dark" alone: the ray an unsure ask gets is the one the frame draws with, and
/// the hardware's from past the strip's end does not stop there and can meet the floor's
/// faces (dark), so a lit answer would be as wrong on that path as a dark one is on the
/// march's. Nothing in a texel speaks of a cell off the world, so neither answer is sure.
#[test]
fn a_face_at_a_strips_end_asked_from_past_it_is_the_marchs() {
    let sc = Scene::new(8, 4, 8, false).floor();
    let world = sc.world();
    for (p, cell, ray) in [([3.5, 0.5, 0.0], [3, 0, -1], Truth::Lit), ([3.5, 0.0, 3.5], [3, -1, 3], Truth::Dark)] {
        for sun in [unit([0.2, 1.0, 0.6]), unit([-0.3, 1.0, 1.5])] {
            assert_eq!(truth(&sc, p, cell, sun), ray);
            for f in frames(sun, [4.0, 1.0, 2.0], sc.top) {
                let said = Lazy::new(&world, f, true, Rules::NOW).read(p, cell).said;
                assert_eq!(said, -1, "the map answers {said} at {p:?} asked from {cell:?}, off the world; the march stops there at once ({ray:?}) and the map must leave it to the ray (sun {sun:?}, pitch {})", f.pitch);
            }
        }
    }
}

/// **The reader's unnamed numbers are the model's.** `sun_map::tests::
/// the_models_allowances_are_the_shaders` pins the named constants; these the reader writes
/// in place: the landing plane's `f32` allowance (0.002 voxel), the sun component under which
/// an axis does not move (1e-7: the plane's axis, the code's side axis, the walk's reciprocal),
/// the witness's reach (two voxels short of `SUN_MARCH` crossings), the witness's margins, and
/// the asker's cell's allowance (1e-3). Each is found, once, in the shader that the model
/// copies (`rcore.wgsl`) and in the model, so the model's search tries the numbers the device
/// reads with. Fails if either side's number moves alone (or the line is rewritten: then read
/// both and set the pair again).
#[test]
fn the_readers_unnamed_numbers_are_the_models() {
    let rcore = include_str!("../../../../shaders/rcore.wgsl");
    let model = include_str!("model.rs");
    for (shader, ours) in [
        ("abs(h - m) <= (0.5 * unit + SM_TOL) * abs(sun) + 0.002", "(h[a] - m[a]).abs() <= (0.5 * unit + SM_TOL) * f.sun[a].abs() + 0.002"),
        ("usable = ons == 1 && abs(smOfF(sun, hit)) > 1e-7", "usable = ons == 1 && f.sun[hit].abs() > 1e-7"),
        ("abs(sideSun) > 1e-7", "if s.abs() > 1e-7 {"),
        ("f32(SUN_MARCH) / (abs(sun.x) + abs(sun.y) + abs(sun.z)) - 2.0", "SUN_MARCH as f32 / (f.sun[0].abs() + f.sun[1].abs() + f.sun[2].abs()) - 2.0"),
        ("tau > SM_IN && tau < reach", "tau > SM_IN && tau < reach"),
        ("min(inside.x, min(inside.y, inside.z)) >= SM_IN", ".min(c[a] as f32 + 1.0 - at[a]) >= SM_IN)"),
        ("all(abs(p - (vec3<f32>(cell) + 0.5)) <= vec3(0.5 + 1e-3))", "(p[a] - (cell[a] as f32 + 0.5)).abs() <= 0.5 + 1e-3"),
        ("select(vec3(1e30), 1.0 / d, abs(d) > vec3(1e-7))", "if x.abs() > 1e-7 { 1.0 / x } else { 1e30 }"),
    ] {
        assert_eq!(rcore.matches(shader).count(), 1, "rcore.wgsl no longer reads `{shader}`");
        assert!(model.contains(ours), "model.rs no longer reads `{ours}` (the shader's `{shader}`)");
    }
}

