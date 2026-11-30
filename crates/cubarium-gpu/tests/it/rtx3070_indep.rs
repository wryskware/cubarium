//! SHADER-3070-TESTS: independent tests of the RTX 3070 shader rules' checker
//! (`src/wgpu_backend/rtx3070_rules.rs`, shared here by `#[path]` as the water crate shares
//! it) and of SHADER-3070's single-exit rewrites. CPU only: nothing opens a device.
//!
//! The checker is run on small hand-written WGSL whose verdicts follow from the three rules as
//! the module's header states them. The rewrites are run beside their originals
//! (`rtx3070_originals.wgsl`, verbatim from `git show 2c08d9001^`) by a small naga IR
//! evaluator (`rtx3070_eval.rs`) on the shipped shader text, on hand-worked cases (expected
//! values worked out below) and on deterministic grids that include each function's edges.

#[allow(dead_code)]
#[path = "../../src/wgpu_backend/rtx3070_rules.rs"]
mod rules;

use crate::rtx3070_eval::{Eval, Rng, V, function, vf, vi, vu, with_originals};

const ORIGINALS: &str = include_str!("rtx3070_originals.wgsl");

fn names(found: &[(String, Vec<(String, usize)>)]) -> Vec<(&str, Vec<(&str, usize)>)> {
    found.iter().map(|(e, f)| (e.as_str(), f.iter().map(|(n, k)| (n.as_str(), *k)).collect())).collect()
}

// ------------------------------------------------------------------ the checker

/// Rule 1 reaches through a call chain and into a `switch`; an entry point's own early
/// returns (even of a struct) and a scalar function's two returns are not its business.
#[test]
fn rule_1_finds_a_struct_callee_with_two_returns_two_calls_down() {
    let source = "struct S { a: f32 }
        struct FsOut { @location(0) c: vec4<f32> }
        fn leaf(x: f32) -> S { var s: S; if (x > 0.0) { s.a = 1.0; return s; } return s; }
        fn mid(x: f32) -> f32 { return leaf(x).a; }
        fn viaSwitch(k: u32) -> S { var s: S; switch (k) { case 0u: { return s; } default: {} } s.a = 2.0; return s; }
        fn twoScalar(x: f32) -> f32 { if (x > 0.0) { return 1.0; } return x; }
        fn single(x: f32) -> S { var s: S; s.a = twoScalar(x); return s; }
        @compute @workgroup_size(1) fn deep() { _ = mid(1.0); }
        @compute @workgroup_size(1) fn switched() { _ = viaSwitch(0u); }
        @fragment fn fs(@builtin(position) p: vec4<f32>) -> FsOut {
            if (p.x > single(1.0).a) { return FsOut(vec4(1.0)); }
            return FsOut(vec4(0.0));
        }
        @compute @workgroup_size(1) fn clean() { _ = single(2.0); }";
    let module = rules::parse("hand", source);
    assert_eq!(
        names(&rules::multi_exit(&module)),
        vec![("deep", vec![("leaf", 2)]), ("switched", vec![("viaSwitch", 2)]), ("fs", vec![]), ("clean", vec![])]
    );
    let (lines, entries) = rules::report(&[("hand".to_owned(), source.to_owned())], &[]);
    assert_eq!(entries, 4);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("deep") && lines[0].contains("leaf"), "{lines:?}");
}

/// Rule 2 finds a `return` in a nested loop two calls down, in a `switch` inside a loop and
/// in a `while`; the same search written with `break`s, a return before a loop, and an entry
/// point's own return inside its loop pass.
#[test]
fn rule_2_finds_a_return_in_a_nested_loop_two_calls_down() {
    let source = "fn nested(n: u32) -> u32 {
            var t = 0u;
            for (var i = 0u; i < n; i++) { for (var j = 0u; j < n; j++) { if (i * j == 6u) { return i; } t += j; } }
            return t;
        }
        fn chain(n: u32) -> u32 { return nested(n) + 1u; }
        fn inSwitch(n: u32) -> u32 {
            var i = 0u;
            loop { switch (n) { case 1u: { return i; } default: {} } i++; if (i > n) { break; } }
            return 0u;
        }
        fn whileRet(n: u32) -> u32 { var i = 0u; while (i < n) { if (i == 3u) { return i; } i++; } return n; }
        fn broken(n: u32) -> u32 {
            var found = n;
            for (var i = 0u; i < n; i++) {
                for (var j = 0u; j < n; j++) { if (i * j == 6u) { found = i; break; } }
                if (found != n) { break; }
            }
            return found;
        }
        fn guarded(n: u32) -> u32 { if (n == 0u) { return 0u; } var s = 0u; for (var i = 0u; i < n; i++) { s += i; } return s; }
        @compute @workgroup_size(1) fn deep() { _ = chain(4u); }
        @compute @workgroup_size(1) fn switched() { _ = inSwitch(1u); }
        @compute @workgroup_size(1) fn whiled() { _ = whileRet(5u); }
        @compute @workgroup_size(1) fn clean() {
            for (var i = 0u; i < 4u; i++) { if (broken(i) + guarded(i) == 2u) { return; } }
        }";
    let module = rules::parse("hand", source);
    assert_eq!(
        names(&rules::loop_returns(&module)),
        vec![
            ("deep", vec![("nested", 1)]),
            ("switched", vec![("inSwitch", 1)]),
            ("whiled", vec![("whileRet", 1)]),
            ("clean", vec![]),
        ]
    );
}

/// Rule 3 counts, per entry point, the storage buffers it and every function it reaches
/// name: 14 through a two-deep chain is one too many; 13 passes, with a uniform, a storage
/// texture (not a buffer) and declared but unnamed buffers (not in the auto layout) beside.
#[test]
fn rule_3_counts_buffers_through_a_callee_chain_and_holds_at_13() {
    let mut src: String = (0..16).map(|k| format!("@group(0) @binding({k}) var<storage, read_write> b{k}: array<u32>;\n")).collect();
    src.push_str("@group(1) @binding(0) var<uniform> u: vec4<u32>;\n");
    src.push_str("@group(1) @binding(1) var tex: texture_storage_2d<r32uint, write>;\n");
    let touch = |ks: std::ops::Range<usize>| ks.map(|k| format!("b{k}[0] = 1u; ")).collect::<String>();
    // wide: 0..7 itself, 7..11 in its callee, 11..14 in the callee's callee: 14.
    src.push_str(&format!("fn wideLeaf() {{ {} }}\n", touch(11..14)));
    src.push_str(&format!("fn wideMid() {{ {} wideLeaf(); }}\n", touch(7..11)));
    src.push_str(&format!("@compute @workgroup_size(1) fn wide() {{ {} wideMid(); }}\n", touch(0..7)));
    // fit: the same with one buffer fewer in the deepest callee: 13; 13..16 unnamed by it.
    src.push_str(&format!("fn fitLeaf() {{ {} }}\n", touch(11..13)));
    src.push_str(&format!("fn fitMid() {{ {} fitLeaf(); }}\n", touch(7..11)));
    src.push_str(&format!(
        "@compute @workgroup_size(1) fn fit() {{ {} fitMid(); textureStore(tex, vec2(0i), vec4(u.x)); }}\n",
        touch(0..7)
    ));
    let module = rules::parse("wide", &src);
    assert_eq!(rules::storage_buffers(&module), vec![("wide".to_owned(), 14), ("fit".to_owned(), 13)]);
    let (lines, _) = rules::report(&[("wide".to_owned(), src)], &[]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("storage buffers: wide wide: 14"), "{lines:?}");
}

/// A loop-return exception excuses only the named function in the named source, never rule
/// 1, and one that no longer matches anything is reported.
#[test]
fn a_loop_return_exception_is_scoped_to_its_source_and_rule() {
    let walk = "fn walk(n: u32) -> u32 { loop { if (n > 0u) { return n; } break; } return 0u; }
        @compute @workgroup_size(1) fn e() { _ = walk(1u); }";
    let walk_s = "struct S { a: u32 }
        fn walkS(n: u32) -> S { var s: S; loop { if (n > 0u) { return s; } break; } return s; }
        @compute @workgroup_size(1) fn e() { _ = walkS(1u); }";
    let sources = [("A".to_owned(), walk.to_owned()), ("B".to_owned(), walk.to_owned()), ("C".to_owned(), walk_s.to_owned())];
    let excepted: &[(&str, &[&str])] = &[("A", &["walk", "gone"]), ("C", &["walkS"])];
    let (lines, _) = rules::report(&sources, excepted);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("loop return: B e") && l.contains("walk")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("no longer needed") && l.contains("A gone")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("single exit: C e") && l.contains("walkS")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.starts_with("loop return: A") || l.starts_with("loop return: C")), "{lines:?}");
}

// ------------------------------------------------------------------ the rewrites

fn pair(source: &str, names: &[&str]) -> (naga::Module, naga::Module) {
    let old = with_originals(source, ORIGINALS, names);
    (rules::parse("rewrite", source), rules::parse("original", &old))
}

const LIVE_CS: &str = include_str!("../../shaders/rcore_fine_live_cs.wgsl");

/// liveTriBox: the rewrite, the original and the CPU's `fine_live::tri_box` agree on every
/// triangle of a grid of eighths (all arithmetic exact, so touching cases are exact ties),
/// and on hand-worked triangles that leave by each exit, the last one at the last step of
/// both loops.
#[test]
fn live_tri_box_rewrite_answers_as_the_original_and_the_cpu() {
    let (new, old) = pair(LIVE_CS, &["liveTriBox"]);
    let (mut n, mut o) = (Eval::new(&new), Eval::new(&old));
    let mut both = |t: [[f32; 3]; 3], h: f32| -> (bool, bool) {
        let args = || vec![vf(&t[0]), vf(&t[1]), vf(&t[2]), V::F(h)];
        (n.call("liveTriBox", args()).b(), o.call("liveTriBox", args()).b())
    };
    // (triangle, expected), h = 0.5, worked by hand:
    // - through the middle: no axis separates; the loops run to their ends.
    // - past the cube on every axis: the box test.
    // - the plane x + y + z = 1.625 misses the corner (x + y + z = 1.5 there): the normal test.
    // - x + y + z = 1.5 touches the corner (0.5, 0.5, 0.5) inside the triangle: touching counts.
    // - in z = 0, the edge v0 - v2 along x + y = 1.25: only cross(z, e2) = (0.5, 0.5, 0)
    //   separates (0.5 * 1.25 = 0.625 > r = 0.5): the last step of both loops.
    // - the same edge along x + y = 1: 0.5 = r, a touch: overlaps.
    let cases: [([[f32; 3]; 3], bool); 6] = [
        ([[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]], true),
        ([[0.75, 0.75, 0.75], [1.0, 0.75, 0.75], [0.75, 1.0, 0.75]], false),
        ([[1.625, 0.0, 0.0], [0.0, 1.625, 0.0], [0.0, 0.0, 1.625]], false),
        ([[1.5, 0.0, 0.0], [0.0, 1.5, 0.0], [0.0, 0.0, 1.5]], true),
        ([[0.875, 0.375, 0.0], [0.875, 0.875, 0.0], [0.375, 0.875, 0.0]], false),
        ([[0.75, 0.25, 0.0], [0.75, 0.75, 0.0], [0.25, 0.75, 0.0]], true),
    ];
    for (t, want) in cases {
        assert_eq!(both(t, 0.5), (want, want), "{t:?}");
        assert_eq!(cubarium_gpu::fine_live::tri_box(t[0], t[1], t[2], 0.5), want, "the CPU reference on {t:?}");
    }
    let mut rng = Rng(3070);
    let (mut hits, mut misses) = (0, 0);
    for _ in 0..3000 {
        let t: [[f32; 3]; 3] = std::array::from_fn(|_| std::array::from_fn(|_| (rng.below(25) as f32 - 12.0) / 8.0));
        let (a, b) = both(t, 0.5);
        assert_eq!(a, b, "rewrite and original differ on {t:?}");
        assert_eq!(a, cubarium_gpu::fine_live::tri_box(t[0], t[1], t[2], 0.5), "shader and CPU differ on {t:?}");
        if a { hits += 1 } else { misses += 1 }
    }
    assert!(hits > 300 && misses > 300, "the grid tests both answers: {hits} hits, {misses} misses");
    // A NaN corner: whatever the answer, the same one.
    let t = [[f32::NAN, 0.0, 0.0], [0.25, 0.0, 0.0], [0.0, 0.25, 0.0]];
    let (a, b) = both(t, 0.5);
    assert_eq!(a, b);
}

const ROWS_PRELUDE: &str = "@group(0) @binding(0) var<storage, read> rowOf: array<u32>;
@group(0) @binding(1) var<storage, read> rows: array<Row>;
";

fn row(i: f32) -> V {
    // wood (i, 2i, 3i, i/8), the other three offset so that a mixed-up field shows.
    V::C((0..4).map(|f| vf(&[i + f as f32 * 10.0, 2.0 * i, 3.0 * i, i / 8.0])).collect())
}

/// blendRows, startRow, shownRow: the rewrites give the originals' rows bit for bit over
/// shares including NaN, the infinities and exactly 1, and over keys, captured starts and
/// fades on both sides of each test; hand-worked values pin the paths.
#[test]
fn life_rows_rewrites_answer_as_the_originals() {
    let src = format!("{ROWS_PRELUDE}{}", include_str!("../../shaders/life_rows.wgsl"));
    let (new, old) = pair(&src, &["blendRows", "startRow", "shownRow"]);
    let set = |e: &mut Eval| {
        e.set("rows", V::C((0..10).map(|i| row(i as f32)).collect()));
        // Keys 0..5 map to table rows 3, 1, 7 (past the table's 5: row 0), 2, 4.
        e.set("rowOf", vu(&[3, 1, 7, 2, 4]));
    };
    let (mut n, mut o) = (Eval::new(&new), Eval::new(&old));
    set(&mut n);
    set(&mut o);

    // blendRows over the shares.
    let (a, b) = (row(2.0), row(6.0));
    for s in [f32::NAN, f32::NEG_INFINITY, -0.5, 0.0, 0.25, 0.5, 0.999, 1.0, 1.000_000_1, 2.0, f32::INFINITY] {
        let args = || vec![a.clone(), b.clone(), V::F(s)];
        let (x, y) = (n.call("blendRows", args()), o.call("blendRows", args()));
        assert!(x.same(&y), "blendRows at {s}: rewrite {x:?}, original {y:?}");
    }
    // By hand: from 1 on, b itself; at a half, the midpoint with b's alpha; a NaN share
    // blends (the original's `s >= 1.0` is false for NaN), so the colour is NaN, the alpha b's.
    assert!(n.call("blendRows", vec![a.clone(), b.clone(), V::F(1.0)]).same(&b));
    let half = n.call("blendRows", vec![a.clone(), b.clone(), V::F(0.5)]);
    assert!(half.parts()[0].same(&vf(&[4.0, 8.0, 12.0, 0.75])), "{half:?}");
    let nan = n.call("blendRows", vec![a.clone(), b.clone(), V::F(f32::NAN)]);
    let w = nan.parts()[0].parts();
    assert!(w[0].f().is_nan() && w[1].f().is_nan() && w[2].f().is_nan() && w[3].f() == 0.75, "{nan:?}");

    // shownRow over a grid; the view's table starts at rows[4] and has 5 rows.
    let view = |fade: f32| V::C(vec![V::U(4), V::U(5), V::U(5), V::F(fade)]);
    const FROM: u32 = 0x8000_0000;
    let mut runs = 0;
    for key in 0..7u32 {
        for prev in [0, 1, 2, 3, 6, key, FROM, FROM | 1, FROM | 2] {
            for from_at in [0u32, 1, 2] {
                for (t0, now, fade) in [(0.0, 0.0, 1.0), (0.0, 0.5, 1.0), (0.0, 2.0, 1.0), (0.0, 0.25, 0.0), (1.0, 1.25, 0.5), (0.0, 1.0, 1.0)] {
                    let args = || vec![view(fade), V::U(key), V::U(prev), V::U(from_at), V::F(t0), V::F(now)];
                    let (x, y) = (n.call("shownRow", args()), o.call("shownRow", args()));
                    assert!(x.same(&y), "shownRow key {key} prev {prev:#x} fromAt {from_at} t0 {t0} now {now} fade {fade}");
                    runs += 1;
                }
            }
        }
    }
    assert!(runs > 1000);
    // By hand: key 0 -> table row 3 = rows[7]; prev captured index 1 at fromAt 2 -> rows[2];
    // half way: wood ((2 + 7) / 2, 9, 13.5) with rows[7]'s alpha 7/8.
    let r = n.call("shownRow", vec![view(1.0), V::U(0), V::U(FROM | 1), V::U(2), V::F(0.0), V::F(0.5)]);
    assert!(r.parts()[0].same(&vf(&[4.5, 9.0, 13.5, 0.875])), "{r:?}");
    // prev == key: the key's row, whatever the fade (key 1 -> table row 1 = rows[5]).
    assert!(n.call("shownRow", vec![view(1.0), V::U(1), V::U(1), V::U(0), V::F(0.0), V::F(0.0)]).same(&row(5.0)));
    // A captured prev without a region (fromAt 0) starts from the key row of its index (1 ->
    // rows[5]); at the fade's start the share is 0, so that row.
    let r = n.call("shownRow", vec![view(1.0), V::U(3), V::U(FROM | 1), V::U(0), V::F(0.0), V::F(0.0)]);
    assert!(r.parts()[0].same(&vf(&[5.0, 10.0, 15.0, 0.75])), "start of rows[5], alpha of key 3's rows[6]: {r:?}");
}

const SKY: &str = concat!(include_str!("../../shaders/sky_bake.wgsl"), "\n", include_str!("../../shaders/sky_fan.wgsl"));

/// A sky world: `w` x `h` x `d` cells, `solid` at (x, y, z).
fn sky_world(e: &mut Eval, (w, h, d): (u32, u32, u32), top: i32, wrap: bool, solid: &dyn Fn(u32, u32, u32) -> bool) {
    e.set_field("p", "w", V::U(w));
    e.set_field("p", "h", V::U(h));
    e.set_field("p", "d", V::U(d));
    e.set_field("p", "top", V::I(top));
    e.set_field("p", "wrapZ", V::U(u32::from(wrap)));
    let mut bits = vec![0u32; (w * h * d).div_ceil(32) as usize];
    for y in 0..h {
        for z in 0..d {
            for x in 0..w {
                if solid(x, y, z) {
                    let i = (y * d + z) * w + x;
                    bits[(i / 32) as usize] |= 1 << (i % 32);
                }
            }
        }
    }
    e.set("solid", vu(&bits));
}

/// Rays as (dx, dy, dz) step lists.
fn sky_rays(e: &mut Eval, rays: &[&[[i32; 3]]]) {
    let mut steps = Vec::new();
    let mut table = Vec::new();
    for r in rays {
        table.push(vu(&[steps.len() as u32, r.len() as u32, 0, 0]));
        steps.extend(r.iter().map(|s| vi(&[s[0], s[1], s[2], 0])));
    }
    if steps.is_empty() {
        steps.push(vi(&[0; 4]));
    }
    e.set("steps", V::C(steps));
    e.set("rays", V::C(table));
}

/// escapes: hand-worked rays end at each of the march's exits (no steps, out of the top, off
/// an open z end, past `top`, a solid, the z seam on a torus), at the first or the last step;
/// then the rewrite and the original agree over every cell, ray and setting of a small world.
#[test]
fn sky_escapes_rewrite_answers_as_the_original() {
    let (new, old) = pair(SKY, &["escapes"]);
    let dims = (4u32, 6u32, 5u32);
    let up: &[[i32; 3]] = &[[0, 1, 0], [0, 2, 0]];
    let rays: [&[[i32; 3]]; 4] = [&[], up, &[[0, 1, 1]], &[[0, 0, 1], [0, 1, 1], [1, 2, 2]]];
    let mut n = Eval::new(&new);
    sky_rays(&mut n, &rays);
    let mut case = |top: i32, wrap: bool, solid: &dyn Fn(u32, u32, u32) -> bool, r: u32, at: (i32, i32, i32)| {
        sky_world(&mut n, dims, top, wrap, solid);
        n.call("escapes", vec![V::U(r), V::I(at.0), V::I(at.1), V::I(at.2)]).b()
    };
    let open = |_: u32, _: u32, _: u32| false;
    // No steps: nothing escapes.
    assert!(!case(5, false, &open, 0, (1, 0, 2)));
    // Straight up from the top row: the first step is past the world (sy >= h).
    assert!(case(5, false, &open, 1, (1, 5, 2)));
    // Straight up, the first step's cell solid: blocked, although the second step is clear.
    assert!(!case(5, false, &|x, y, z| (x, y, z) == (1, 1, 2), 1, (1, 0, 2)));
    // The first step clear, the second solid: blocked at the last step.
    assert!(!case(5, false, &|x, y, z| (x, y, z) == (1, 2, 2), 1, (1, 0, 2)));
    // Both clear and the second past `top` (2 > 1): escapes at the last step.
    assert!(case(1, false, &open, 1, (1, 0, 2)));
    // A solid first step hides the second's escape past `top`: the march ends at the solid.
    assert!(!case(1, false, &|x, y, z| (x, y, z) == (1, 1, 2), 1, (1, 0, 2)));
    // Both clear under a high top: the march ends without an exit: no.
    assert!(!case(5, false, &open, 1, (1, 0, 2)));
    // Off the far z end: open ends escape; on a torus it wraps to z = 0, solid there: no.
    assert!(case(5, false, &|_, _, z| z == 0, 2, (1, 0, 4)));
    assert!(!case(5, true, &|_, y, z| z == 0 && y == 1, 2, (1, 0, 4)));
    assert!(!case(5, true, &open, 2, (1, 0, 4)));

    // The grid: a random world per setting, every ray (seam crossings both ways, x wrapping).
    let mut rng = Rng(31);
    let mut grid_rays: Vec<Vec<[i32; 3]>> = rays.iter().map(|r| r.to_vec()).collect();
    for _ in 0..8 {
        let len = rng.below(6) as usize;
        grid_rays.push((0..len).map(|k| [rng.below(3) as i32 - 1, k as i32 / 2 + rng.below(2) as i32, rng.below(7) as i32 - 3]).collect());
    }
    let grid_refs: Vec<&[[i32; 3]]> = grid_rays.iter().map(Vec::as_slice).collect();
    let mut o = Eval::new(&old);
    sky_rays(&mut n, &grid_refs);
    sky_rays(&mut o, &grid_refs);
    let (mut yes, mut no) = (0, 0);
    for wrap in [false, true] {
        for top in [-1, 2, 5] {
            let cells: Vec<bool> = (0..dims.0 * dims.1 * dims.2).map(|_| rng.below(4) == 0).collect();
            let solid = |x: u32, y: u32, z: u32| cells[((y * dims.2 + z) * dims.0 + x) as usize];
            sky_world(&mut n, dims, top, wrap, &solid);
            sky_world(&mut o, dims, top, wrap, &solid);
            for r in 0..grid_refs.len() as u32 {
                for x in -1..=dims.0 as i32 {
                    for fy in 0..dims.1 as i32 {
                        for z in 0..dims.2 as i32 {
                            let args = || vec![V::U(r), V::I(x), V::I(fy), V::I(z)];
                            let (a, b) = (n.call("escapes", args()).b(), o.call("escapes", args()).b());
                            assert_eq!(a, b, "escapes ray {r} at ({x}, {fy}, {z}), top {top}, torus {wrap}");
                            if a { yes += 1 } else { no += 1 }
                        }
                    }
                }
            }
        }
    }
    assert!(yes > 200 && no > 200, "the grid tests both answers: {yes} escape, {no} blocked");
}

const MS_SHADE: &str = include_str!("../../shaders/mesh_shade.wgsl");
const RCORE: &str = include_str!("../../shaders/rcore.wgsl");

/// The text of the one-line `const name ...;` in `source`.
fn const_line<'a>(source: &'a str, name: &str) -> &'a str {
    source.lines().find(|l| l.starts_with(&format!("const {name} "))).unwrap_or_else(|| panic!("no const {name}"))
}

/// msNeighbour: the first neighbour (rows from j = -1, then k = -1 from the left) whose key
/// matches, under the texel mask; none: (-1, -1). Hand-worked on a 3 x 3 image; then the
/// rewrite and the original agree over small images with repeated keys.
#[test]
fn ms_neighbour_rewrite_answers_as_the_original() {
    let prelude = format!(
        "{}\n@group(0) @binding(0) var<storage, read_write> msKeys: array<vec2<u32>>;\n",
        const_line(RCORE, "KEY_TEXEL")
    );
    let new = rules::parse("rewrite", &format!("{prelude}{}", function(MS_SHADE, "msNeighbour")));
    let old = rules::parse("original", &format!("{prelude}{}", function(ORIGINALS, "msNeighbour")));
    let (mut n, mut o) = (Eval::new(&new), Eval::new(&old));
    let keys = |e: &mut Eval, ks: &[[u32; 2]]| e.set("msKeys", V::C(ks.iter().map(|k| vu(k)).collect()));
    let near = |e: &mut Eval, p: [i32; 2], size: [i32; 2], want: [u32; 2]| -> Vec<i32> {
        let q = e.call("msNeighbour", vec![vi(&p), vi(&size), vu(&want)]);
        q.parts().iter().map(V::i).collect()
    };
    // 3 x 3: (7, 5) at (2, 0) (row j = -1 of the middle) with a band bit above the texel mask,
    // and at (0, 1) (row j = 0): from the middle the first is (2, 0).
    let mut img = vec![[0u32, 0]; 9];
    img[2] = [7, 5 | (1 << 24)];
    img[3] = [7, 5];
    keys(&mut n, &img);
    assert_eq!(near(&mut n, [1, 1], [3, 3], [7, 5]), vec![2, 0]);
    // From (0, 2) the clamped 3 x 3 reaches rows 1..2 and columns 0..1: only (0, 1).
    assert_eq!(near(&mut n, [0, 2], [3, 3], [7, 5]), vec![0, 1]);
    // From (2, 2): neither in reach; and a key nobody has: none.
    assert_eq!(near(&mut n, [2, 2], [3, 3], [7, 5]), vec![-1, -1]);
    assert_eq!(near(&mut n, [1, 1], [3, 3], [8, 5]), vec![-1, -1]);

    let mut rng = Rng(5);
    for size in [[3, 3], [4, 2], [1, 1], [2, 5]] {
        for _ in 0..6 {
            let img: Vec<[u32; 2]> = (0..size[0] * size[1]).map(|_| [rng.below(3) as u32, rng.below(3) as u32 | ((rng.below(4) as u32) << 13)]).collect();
            keys(&mut n, &img);
            keys(&mut o, &img);
            for y in 0..size[1] {
                for x in 0..size[0] {
                    for want in [[0u32, 0], [1, 2], [2, 1], [2, 2], [5, 0]] {
                        let (a, b) = (near(&mut n, [x, y], size, want), near(&mut o, [x, y], size, want));
                        assert_eq!(a, b, "msNeighbour at ({x}, {y}) of {size:?} for {want:?}");
                    }
                }
            }
        }
    }
}

const WORLD: &str = include_str!("../../shaders/world.wgsl");

/// figureShades on a torus and a box: hand-worked, a figure in the map at the first, the
/// middle or the last lap copy shades, a copy the loop skips (`continue`) does not; then the
/// rewrite and the original agree over random maps and points.
#[test]
fn figure_shades_rewrite_answers_as_the_original() {
    let module = |wrap: bool, body: &str| {
        rules::parse(
            "figureShades",
            &format!(
                "struct Uniforms {{ figSun: vec4<f32>, figMap: vec4<f32> }}
                @group(0) @binding(0) var<uniform> u: Uniforms;
                @group(0) @binding(1) var figSunTex: texture_depth_2d;
                const W: i32 = 8; const D: i32 = 8; const H: i32 = 16; const WRAP_Z: bool = {wrap};
                {body}"
            ),
        )
    };
    let fresh = function(WORLD, "figureShades");
    let original = function(ORIGINALS, "figureShades");
    // The map: 8 wide, 24 rows (the torus's z runs a lap past either end); the sun leans in
    // z by half a row a unit of height, shifted 8 rows: zc = (z mod 8) - y / 2 + 8.
    let setup = |e: &mut Eval, map: Vec<f32>| {
        e.set_field("u", "figSun", vf(&[0.0, 0.5, -8.0, 1.0]));
        e.set_field("u", "figMap", vf(&[1.0, 1.0, 8.0, 24.0]));
        e.set_image("figSunTex", 8, map);
    };
    let torus = module(true, fresh);
    let mut n = Eval::new(&torus);
    let shades = |e: &mut Eval, texel: Option<(usize, usize)>, p: [f32; 3]| {
        let mut map = vec![0.0; 8 * 24];
        if let Some((x, y)) = texel {
            map[y * 8 + x] = 1.0; // top 16, over both points below
        }
        setup(e, map);
        e.call("figureShades", vec![vf(&p)]).b()
    };
    // p = (2.5, 4, 3.5): zc = 3.5 - 2 + 8 = 9.5: copies at rows 1.5, 9.5, 17.5 of column 2.
    let p = [2.5, 4.0, 3.5];
    assert!(shades(&mut n, Some((2, 1)), p), "first copy");
    assert!(shades(&mut n, Some((2, 9)), p), "middle copy");
    assert!(shades(&mut n, Some((2, 17)), p), "last copy (the loop's last step)");
    assert!(!shades(&mut n, None, p), "no figure");
    assert!(!shades(&mut n, Some((3, 9)), p), "a figure in the next column");
    // p = (2.5, 10, 0.5): zc = 0.5 - 5 + 8 = 3.5: the first copy (row -4.5) is skipped; the
    // others are rows 3.5 and 11.5.
    let q = [2.5, 10.0, 0.5];
    assert!(shades(&mut n, Some((2, 11)), q));
    assert!(!shades(&mut n, Some((2, 19)), q), "row 19 belongs to no copy of this point");

    let mut rng = Rng(7);
    for wrap in [true, false] {
        let (new, old) = (module(wrap, fresh), module(wrap, original));
        let (mut n, mut o) = (Eval::new(&new), Eval::new(&old));
        for _ in 0..10 {
            let map: Vec<f32> = (0..8 * 24).map(|_| if rng.below(6) == 0 { rng.below(17) as f32 / 16.0 } else { 0.0 }).collect();
            setup(&mut n, map.clone());
            setup(&mut o, map);
            for on in [0.0, 1.0] {
                let sun = vf(&[0.25, 0.5, -8.0, on]);
                n.set_field("u", "figSun", sun.clone());
                o.set_field("u", "figSun", sun);
                for _ in 0..60 {
                    let p = [rng.below(64) as f32 / 8.0, rng.below(64) as f32 / 4.0, rng.below(64) as f32 / 8.0];
                    let (a, b) = (n.call("figureShades", vec![vf(&p)]).b(), o.call("figureShades", vec![vf(&p)]).b());
                    assert_eq!(a, b, "figureShades at {p:?}, torus {wrap}, sun {on}");
                }
            }
        }
    }
}

/// The evaluator itself on a known case (so that agreement above is not two wrong answers
/// alike): a loop with `continue` and `break`, a switch, integer wrapping and a struct.
#[test]
fn the_evaluator_runs_control_flow_as_wgsl_does() {
    let module = rules::parse(
        "eval",
        "struct P { a: u32, b: i32 }
        fn f(n: u32) -> P {
            var s = 0u;
            var i = 0u;
            loop {
                if (i >= n) { break; }
                i++;
                if (i % 2u == 0u) { continue; }
                s += i;
            }
            var b = -1;
            switch (n) { case 3u: { b = 30; } case 4u, 5u: { b = 45; } default: { b = 0; } }
            return P(s - 10u, b);
        }",
    );
    let mut e = Eval::new(&module);
    // n = 5: odd i in 1..=5 sum to 9; 9 - 10 wraps.
    assert!(e.call("f", vec![V::U(5)]).same(&V::C(vec![V::U(u32::MAX), V::I(45)])));
    assert!(e.call("f", vec![V::U(3)]).same(&V::C(vec![V::U(4u32.wrapping_sub(10)), V::I(30)])));
    assert!(e.call("f", vec![V::U(9)]).same(&V::C(vec![V::U(15), V::I(0)])));
}
