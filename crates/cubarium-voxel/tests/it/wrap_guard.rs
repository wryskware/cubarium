//! **No new `z` wall** (WRAP-CORE, `design/wrap-both-ways-plan-2026-10-23.md` §1.3): the sim
//! crates' sources hold the raw idioms that assume `z` ends — `z… >= …depth`, `z… < 0`,
//! `z… + 1 < …depth`, `min(…depth… - 1)` — only where [`ALLOWED`] says, file by file. On a
//! torus each of them is a wall that is not there (or, past a removed check, a read of the next
//! row up: `Config::index` aliases instead of panicking), so new code steps, spans and
//! canonicalises through `cubarium_rules::wrap` (`Config::wrap`, `Wrap::z`, `Wrap::z_span`,
//! `Wrap::neighbours4`, `WrapM::canon`) instead.
//!
//! The table is the reviewed baseline, exact both ways: a file over its count has a new wall
//! (use `Wrap`); a file under it was ported, so lower its row (the failure prints the whole
//! table as it now stands). What stays at the end of the WRAP-* ports is input validation —
//! a `z: u32` checked against the depth before it indexes — and ring-only paths.
//!
//! A line-level heuristic, not a parser: comment lines are skipped; an identifier "looks like
//! z" when its last segment is `z`, starts with `z_`, or is at most three letters starting or
//! ending in `z` (`nz`, `cz`, `z0`, `site.z`). `cubarium-rules/src/wrap.rs` is exempt.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The crates scanned: the simulation and its session, where the world's topology is read.
const CRATES: &[&str] = &[
    "cubarium-rules",
    "cubarium-voxel",
    "cubarium-voxel-fauna",
    "cubarium-voxel-flora",
    "cubarium-voxel-colony",
    "cubarium-voxel-sim",
    "cubarium-session",
];

/// The reviewed baseline: lines with a raw `z`-end idiom, per file (paths from the repository
/// root). WRAP-CORE (2026-10-23) left `cubarium-voxel`'s water, world and edit-log rows at
/// their input validation (and the ring's own sky march); every other row is a layer
/// package's to port (WRAP-FAUNA, WRAP-FLORA, WRAP-APP, WRAP-TERRAIN).
const ALLOWED: &[(&str, usize)] = &[
    ("crates/cubarium-voxel-fauna/src/body.rs", 2),
    ("crates/cubarium-voxel-fauna/src/cone_speed_tests.rs", 2),
    ("crates/cubarium-voxel-fauna/src/edit.rs", 3),
    ("crates/cubarium-voxel-fauna/src/encounter.rs", 1),
    ("crates/cubarium-voxel-fauna/src/hot_path_tests.rs", 15),
    ("crates/cubarium-voxel-fauna/src/kick.rs", 1),
    ("crates/cubarium-voxel-fauna/src/lib.rs", 2),
    ("crates/cubarium-voxel-fauna/src/live_grid.rs", 1),
    ("crates/cubarium-voxel-fauna/src/near_tests.rs", 2),
    ("crates/cubarium-voxel-fauna/src/path_s0_tests.rs", 3),
    ("crates/cubarium-voxel-fauna/src/path_s3_tests.rs", 1),
    ("crates/cubarium-voxel-fauna/src/perception.rs", 2),
    // RS-RIMLING: input validation only: a founding cell (`Site`, u32) checked against the height
    // and depth before it indexes.
    ("crates/cubarium-voxel-fauna/src/pods.rs", 1),
    ("crates/cubarium-voxel-fauna/src/route_l0.rs", 3),
    ("crates/cubarium-voxel-fauna/src/scent.rs", 1),
    ("crates/cubarium-voxel-fauna/src/senses.rs", 4),
    // BELLWING-T1: `sip_plan` caps its row walk at one lap (`z1.min(z0 + depth - 1)`) and then
    // steps every row through `Wrap::z`, in the old guard walk's order (the sums are order-exact).
    // A lap cap, not a wall.
    ("crates/cubarium-voxel-fauna/src/step/act.rs", 2),
    ("crates/cubarium-voxel-fauna/src/step/controllers.rs", 1),
    ("crates/cubarium-voxel-fauna/src/vigil.rs", 1),
    ("crates/cubarium-voxel-flora/src/bloom.rs", 1),
    // Input validation only: the column index refuses (build) or falls back to the search
    // (find) for a stand whose `z: u32` lies off the world, before it indexes.
    // PLANT-SPREAD adds the slice patch's off-world check (a stand outside width x depth is refused).
    ("crates/cubarium-voxel-flora/src/columns.rs", 3),
    ("crates/cubarium-voxel-flora/src/cover.rs", 4),
    ("crates/cubarium-voxel-flora/src/edit.rs", 1),
    ("crates/cubarium-voxel-flora/src/film.rs", 1),
    // PLANT-SPREAD adds the crown reach index's off-world column check (`near_column` returns None).
    ("crates/cubarium-voxel-flora/src/lib.rs", 3),
    ("crates/cubarium-voxel-flora/src/seeds.rs", 2),
    // PLANT-SPREAD's slice map: two clamps of a column onto the table before it is read (input
    // validation; slices are dealt per canonical column), and its test's own neighbour walk,
    // which wraps when the world does and skips off-world rows when it does not.
    ("crates/cubarium-voxel-flora/src/spread.rs", 3),
    ("crates/cubarium-voxel-flora/src/step.rs", 6),
    // Ring only: the BRAIN-NEXT arena's closed edges (its own config; always a ring).
    ("crates/cubarium-voxel-sim/src/mode_scenes.rs", 1),
    // Input validation only: `SkyCone::contains` refuses a row off the world.
    ("crates/cubarium-voxel/src/edit_log.rs", 1),
    // Input validation only: the map editor's spring and declared cells checked before they
    // index (MAP-WATER).
    ("crates/cubarium-voxel/src/editor_water.rs", 1),
    // The strip generators' own (ridge, staged): their shore and rim stamps.
    ("crates/cubarium-voxel/src/generate.rs", 1),
    // The staged generator's front-facing notches (WRAP-TERRAIN: a torus runs the terrarium).
    ("crates/cubarium-voxel/src/hollows.rs", 4),
    // Input validation only: a raised lake's declared cell checked before it indexes.
    ("crates/cubarium-voxel/src/raised.rs", 1),
    // The profile frame the designed parts keep to (the scarp on a torus), the fixed view's
    // own measure, and a test fixture (WRAP-TERRAIN).
    ("crates/cubarium-voxel/src/terrarium.rs", 6),
    // Input validation only: a command's (`AddWater`, `RemoveWater`, ...), a seep's or the
    // founding stream's spring cell checked before it indexes.
    ("crates/cubarium-voxel/src/water.rs", 8),
    // Input validation (column queries, edits) and the ring's own sky march (a torus marches
    // in `ray_escapes_torus`).
    ("crates/cubarium-voxel/src/world.rs", 16),
];

/// Whether an identifier (maybe a field path) names a `z`.
fn zish(token: &str) -> bool {
    let s = token.rsplit('.').next().unwrap_or("");
    s == "z" || s.starts_with("z_") || (s.len() <= 3 && (s.starts_with('z') || s.ends_with('z')))
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.'
}

/// The identifier ending just before `end`, spaces skipped.
fn token_before(line: &[u8], end: usize) -> &str {
    let mut e = end;
    while e > 0 && line[e - 1] == b' ' {
        e -= 1;
    }
    let mut s = e;
    while s > 0 && ident_byte(line[s - 1]) {
        s -= 1;
    }
    std::str::from_utf8(&line[s..e]).unwrap_or("")
}

/// The expression starting at `from`, up to the next `|`, `&`, `;`, `{` or `,`.
fn expr_after(line: &[u8], from: usize) -> &str {
    let mut e = from;
    while e < line.len() && !b"|&;{,".contains(&line[e]) {
        e += 1;
    }
    std::str::from_utf8(&line[from.min(e)..e]).unwrap_or("")
}

fn skip_spaces(line: &[u8], mut i: usize) -> usize {
    while i < line.len() && line[i] == b' ' {
        i += 1;
    }
    i
}

/// How many raw `z`-end idioms one source line holds.
fn idioms(line: &str) -> usize {
    if line.trim_start().starts_with("//") {
        return 0;
    }
    let b = line.as_bytes();
    let mut n = 0;
    for i in 0..b.len() {
        // `z… >= …depth`
        if b[i..].starts_with(b">=") && (i == 0 || b[i - 1] != b'>') {
            if zish(token_before(b, i)) && expr_after(b, i + 2).contains("depth") {
                n += 1;
            }
        }
        // `z… < 0` (or `< 0.0`)
        if b[i] == b'<' && b.get(i + 1).is_some_and(|&c| c != b'=' && c != b'<') && (i == 0 || b[i - 1] != b'<') {
            let j = skip_spaces(b, i + 1);
            if b.get(j) == Some(&b'0') {
                let mut k = j + 1;
                if b[k..].starts_with(b".0") {
                    k += 2;
                }
                let bounded = b.get(k).is_none_or(|&c| !(c.is_ascii_alphanumeric() || c == b'_' || c == b'.'));
                if bounded && zish(token_before(b, i)) {
                    n += 1;
                }
            }
        }
        // `z… + 1 < …depth`
        if b[i] == b'+' {
            let j = skip_spaces(b, i + 1);
            if b.get(j) == Some(&b'1') {
                let k = skip_spaces(b, j + 1);
                if b.get(k) == Some(&b'<') && b.get(k + 1) != Some(&b'<') {
                    if zish(token_before(b, i)) && expr_after(b, k + 1).contains("depth") {
                        n += 1;
                    }
                }
            }
        }
        // `min(…depth… - 1)`
        if b[i..].starts_with(b"min(") {
            let from = i + 4;
            let mut j = from;
            while j < b.len() && b[j] != b'(' && b[j] != b')' {
                j += 1;
            }
            if b.get(j) == Some(&b')') {
                let inner = std::str::from_utf8(&b[from..j]).unwrap_or("").trim_end();
                if let Some(rest) = inner.strip_suffix('1') {
                    let rest = rest.trim_end();
                    if let Some(head) = rest.strip_suffix('-') {
                        if head.contains("depth") {
                            n += 1;
                        }
                    }
                }
            }
        }
    }
    n
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

fn scan(root: &Path) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    for krate in CRATES {
        let mut files = Vec::new();
        rust_files(&root.join("crates").join(krate).join("src"), &mut files);
        for p in files {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if rel == "crates/cubarium-rules/src/wrap.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            let n: usize = text.lines().map(idioms).sum();
            if n > 0 {
                found.insert(rel, n);
            }
        }
    }
    found
}

#[test]
fn the_idioms_are_the_ones_the_heuristic_names() {
    assert_eq!(idioms("    if z >= c.depth {"), 1);
    assert_eq!(idioms("if nz < 0 || nz >= i64::from(c.depth) { continue }"), 2);
    assert_eq!(idioms("let z1 = (z + r).min(depth - 1);"), 1);
    assert_eq!(idioms("if z + 1 < self.depth { col + w }"), 1);
    assert_eq!(idioms("if site.z < 0.0 {"), 1);
    assert_eq!(idioms("    // if z >= c.depth {"), 0, "a comment line");
    assert_eq!(idioms("if zoom >= depth_limit {"), 0, "not a z");
    assert_eq!(idioms("if z >= c.height {"), 0, "not the depth");
    assert_eq!(idioms("if z <= 0 {"), 0, "not < 0");
    assert_eq!(idioms("x < 0.5"), 0, "not a z, not zero");
}

#[test]
fn no_new_z_wall_idioms_outside_the_wrap_helpers() {
    // The tree this test runs in (a job host keeps the binary across source snapshots).
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let root = Path::new(&manifest).join("../..").canonicalize().unwrap();
    let found = scan(&root);
    let allowed: BTreeMap<String, usize> = ALLOWED.iter().map(|&(p, n)| (p.to_string(), n)).collect();
    if found != allowed {
        let mut msg = String::new();
        for (path, &n) in &found {
            match allowed.get(path) {
                Some(&a) if a == n => {}
                Some(&a) if n > a => msg.push_str(&format!("  {path}: {n} raw z-end idioms, {a} allowed: step, span or canonicalise through cubarium_rules::wrap\n")),
                Some(&a) => msg.push_str(&format!("  {path}: {n}, down from {a}: lower its row\n")),
                None => msg.push_str(&format!("  {path}: {n} raw z-end idioms, none allowed: use cubarium_rules::wrap\n")),
            }
        }
        for (path, &a) in &allowed {
            if !found.contains_key(path) {
                msg.push_str(&format!("  {path}: none left, down from {a}: drop its row\n"));
            }
        }
        let table: String = found.iter().map(|(p, n)| format!("    (\"{p}\", {n}),\n")).collect();
        panic!("the z-wall baseline moved:\n{msg}\nthe table as it now stands:\n{table}");
    }
}
