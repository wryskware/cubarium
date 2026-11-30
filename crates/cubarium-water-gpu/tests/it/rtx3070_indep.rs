//! SHADER-3070-TESTS: the GPU water's single-exit rewrites (`surface_of`, `side_of`) give what
//! the originals (`rtx3070_originals.wgsl`, verbatim from `git show 2c08d9001^`) gave, run on
//! the CPU by the renderer tests' naga IR evaluator on the shipped module's text. CPU only.

#[path = "../../../cubarium-gpu/tests/it/rtx3070_eval.rs"]
mod eval;

use eval::{Eval, Rng, V, vu, with_originals};

const ORIGINALS: &str = include_str!("rtx3070_originals.wgsl");
/// `common.wgsl`'s ONE (a full cell) and NONE.
const ONE: u32 = 1 << 30;
const NONE: u32 = u32::MAX;

fn parse(source: &str) -> naga::Module {
    naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)))
}

const PLANE: u32 = 6;
const HEIGHT: u32 = 8;

/// One word of rows a column; `sky` the sky-open floor row per column (with `soil` in bit 16),
/// `wet` the wet-row masks, `free` by (row, column), `stk` the scan's (x, y) per column.
fn world(e: &mut Eval, colinfo: &[u32], wet: &[u32], free: &[u32], stk: &[[u32; 2]]) {
    e.set_field("P", "plane", V::U(PLANE));
    e.set_field("P", "height", V::U(HEIGHT));
    e.set_field("P", "words", V::U(1));
    e.set("colinfo", vu(colinfo));
    e.set("wet", vu(wet));
    e.set("free", vu(free));
    let mut colu = vec![0u32; 12 * PLANE as usize];
    for (c, s) in stk.iter().enumerate() {
        colu[12 * c] = s[0];
        colu[12 * c + 1] = s[1];
    }
    e.set("colu", vu(&colu));
}

fn stack(row: u32, lo: u32, hi: u32) -> V {
    V::C(vec![V::U(row), vu(&[lo, hi])])
}

#[test]
fn surface_of_and_side_of_rewrites_answer_as_the_originals() {
    let source = cubarium_water_gpu::shader_source();
    let (new, old) = (parse(&source), parse(&with_originals(&source, ORIGINALS, &["surface_of", "side_of"])));
    let (mut n, mut o) = (Eval::new(&new), Eval::new(&old));

    // By hand, one column a case:
    // 0: floor 2, dry at 2: the floor itself, head rows64(2) = 2 * 2^30.
    // 1: floor 2, wet; rows 2 full, 3 half: surface row 3, head 3 * 2^30 + 2^29 = 0xE000_0000.
    // 2: floor 0, full to the top: (height, rows64(8) = 8 * 2^30 = (0, 2)).
    // 3: no sky-open run (floor = height): (NONE, 0).
    // 4: floor 7 (the top row), wet but not full: (7, 7 * 2^30 + 5 = (0xC000_0005, 1)).
    // 5: floor 0, wet, row 0 not full (0): (0, 0).
    let colinfo = [2 | (1 << 16), 2, 0, HEIGHT, 7 | (1 << 16), 0];
    let wet = [0, 1 << 2, 0xff, 0, 1 << 7, 1];
    let mut free = vec![0u32; (HEIGHT * PLANE) as usize];
    let mut put = |c: u32, y: u32, v: u32| free[(y * PLANE + c) as usize] = v;
    put(1, 2, ONE);
    put(1, 3, ONE / 2);
    for y in 0..HEIGHT {
        put(2, y, ONE);
    }
    put(4, 7, 5);
    // side_of: column 0 scanned as a stack (x >> 16 == 1): (bed 2, row 7, frac 42, soil 1);
    // column 1 marked 2 << 16 (not a stack): (2, 2, 0, rock 0).
    let stk = [[(1 << 16) | 7, 42], [(2 << 16) | 7, 9], [0, 0], [0, 0], [1 << 16, 3], [0, 0]];
    world(&mut n, &colinfo, &wet, &free, &stk);
    let want = [
        stack(2, 2 << 30, 0),
        stack(3, 0xE000_0000, 0),
        stack(HEIGHT, 0, 2),
        stack(NONE, 0, 0),
        stack(7, 0xC000_0005, 1),
        stack(0, 0, 0),
    ];
    for (c, w) in want.iter().enumerate() {
        let got = n.call("surface_of", vec![V::U(c as u32)]);
        assert!(got.same(w), "surface_of({c}): {got:?}, want {w:?}");
    }
    assert!(n.call("side_of", vec![V::U(0)]).same(&vu(&[2, 7, 42, 1])));
    assert!(n.call("side_of", vec![V::U(1)]).same(&vu(&[2, 2, 0, 0])));

    // The grid: random floors (some at or past the top), wet masks and fills (empty, part,
    // full), and scan words with the stack mark set or not.
    let mut rng = Rng(11);
    for _ in 0..200 {
        let colinfo: Vec<u32> = (0..PLANE).map(|_| rng.below(u64::from(HEIGHT) + 2) as u32 | ((rng.below(2) as u32) << 16)).collect();
        let wet: Vec<u32> = (0..PLANE).map(|_| rng.next() as u32 & 0xff).collect();
        let free: Vec<u32> = (0..HEIGHT * PLANE).map(|_| [0, 1, ONE / 3, ONE - 1, ONE, ONE][rng.below(6) as usize]).collect();
        let stk: Vec<[u32; 2]> = (0..PLANE).map(|_| [((rng.below(3) as u32) << 16) | rng.below(9) as u32, rng.next() as u32]).collect();
        world(&mut n, &colinfo, &wet, &free, &stk);
        world(&mut o, &colinfo, &wet, &free, &stk);
        for c in 0..PLANE {
            for f in ["surface_of", "side_of"] {
                let (a, b) = (n.call(f, vec![V::U(c)]), o.call(f, vec![V::U(c)]));
                assert!(a.same(&b), "{f}({c}): rewrite {a:?}, original {b:?} (colinfo {colinfo:?}, wet {wet:?})");
            }
        }
    }
}
