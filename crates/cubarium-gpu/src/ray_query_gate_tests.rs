//! APP-LEAK, independent tests of the process-wide ray-query compile gate
//! (`pipeline_cache::ray_query_turn`): a cold ray-query compile on the RTX 3070 holds gigabytes
//! for minutes, so at most max(1, min(threads, MemTotal / budget)) may be in flight; every
//! ray-query pipeline goes through the gate, nothing else does, a turn comes back on unwind, and
//! no holder of a turn waits on another turn (a deadlock where the limit is one, as on wardian).
//!
//! The gate tests use their own `Turns` and bounded channel waits (never sleeps for readiness).
//! The source tests read this crate's non-test code: only this crate can take a turn
//! (`ray_query_turn` is `pub(crate)`), so the scan covers every holder.

use crate::pipeline_cache::{RAY_QUERY_COMPILE_BYTES, Turns, compiles_for, mem_total_bytes, ray_query_compiles, ray_query_turn_of};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

/// Bound on anything that should happen (a thread entering or finishing): generous, a fail
/// only when it never happens.
const WAIT: Duration = Duration::from_secs(10);
/// How long something that must not happen (a caller past a full gate) is watched for. A gate
/// that lets it through does so in microseconds.
const QUIET: Duration = Duration::from_millis(200);

/// One caller holding (or waiting for) a turn on its own thread: it sends `id` on entering,
/// keeps the turn until released or its `Caller` is dropped, then returns or, with `unwind`,
/// panics. (Never released by a timeout: a holder timing out would let a stuck gate pass.)
struct Caller {
    release: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
}

fn caller(turns: &'static Turns, limit: usize, id: usize, entered: &mpsc::Sender<usize>, unwind: bool) -> Caller {
    let (release, released) = mpsc::channel::<()>();
    let (finished, done) = mpsc::channel();
    let entered = entered.clone();
    std::thread::spawn(move || {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ray_query_turn_of(turns, limit, || {
                let _ = entered.send(id);
                // Until released, or until the test drops its `Caller` (also when it fails).
                let _ = released.recv();
                assert!(!unwind, "a ray-query compile that unwinds (this test's own panic)");
            })
        }));
        let _ = finished.send(());
    });
    Caller { release, done }
}

fn entered_in_time(entered: &mpsc::Receiver<usize>, what: &str) -> usize {
    entered.recv_timeout(WAIT).unwrap_or_else(|e| panic!("{what}: nobody entered within {WAIT:?} ({e:?})"))
}

fn nobody_enters(entered: &mpsc::Receiver<usize>, what: &str) {
    match entered.recv_timeout(QUIET) {
        Err(RecvTimeoutError::Timeout) => {}
        other => panic!("{what}: a caller got past a full gate ({other:?})"),
    }
}

fn finish(c: Caller, what: &str) {
    let _ = c.release.send(());
    c.done.recv_timeout(WAIT).unwrap_or_else(|e| panic!("{what}: the holder did not finish within {WAIT:?} ({e:?})"));
}

/// The limit is both a ceiling and what the gate actually admits: three at once under three
/// (not one, not four), the fourth exactly when one returns, and every slot back afterwards.
#[test]
fn the_gate_admits_exactly_its_limit_at_once_and_the_next_when_one_returns() {
    static TURNS: Turns = Turns::new();
    let (tx, entered) = mpsc::channel();
    let mut callers: Vec<Option<Caller>> = (0..4).map(|id| Some(caller(&TURNS, 3, id, &tx, false))).collect();
    let mut inside: Vec<usize> = (0..3).map(|_| entered_in_time(&entered, "limit 3, four callers")).collect();
    nobody_enters(&entered, "limit 3 with three holding");
    let first = inside.remove(0);
    finish(callers[first].take().unwrap(), "the first holder");
    let fourth = entered_in_time(&entered, "a turn given back");
    assert!(!inside.contains(&fourth) && fourth != first, "the waiting caller entered, not a holder again ({fourth})");
    for c in callers.into_iter().flatten() {
        finish(c, "the rest");
    }
    // Every slot came back: three fresh callers all get in at once again.
    let again: Vec<Caller> = (10..13).map(|id| caller(&TURNS, 3, id, &tx, false)).collect();
    for _ in 0..3 {
        entered_in_time(&entered, "after every turn was given back");
    }
    for c in again {
        finish(c, "the fresh callers");
    }
}

/// A limit of zero (no memory to spare) still admits one at a time: not a deadlock with none
/// admitted, and not unbounded.
#[test]
fn a_zero_limit_admits_one_at_a_time() {
    static TURNS: Turns = Turns::new();
    let (tx, entered) = mpsc::channel();
    let a = caller(&TURNS, 0, 0, &tx, false);
    assert_eq!(entered_in_time(&entered, "limit 0, the first caller"), 0);
    let b = caller(&TURNS, 0, 1, &tx, false);
    nobody_enters(&entered, "limit 0 with one holding");
    finish(a, "the first holder");
    assert_eq!(entered_in_time(&entered, "limit 0, the second caller"), 1);
    finish(b, "the second holder");
}

/// A compile that panics gives its turn back and wakes the caller that was already waiting
/// for it (limit one: a leaked turn or a missed wake-up on the unwind path stalls every later
/// ray-query compile in the process).
#[test]
fn a_compile_that_unwinds_wakes_the_caller_waiting_for_its_turn() {
    static TURNS: Turns = Turns::new();
    let (tx, entered) = mpsc::channel();
    let holder = caller(&TURNS, 1, 0, &tx, true);
    assert_eq!(entered_in_time(&entered, "the unwinding holder"), 0);
    let waiter = caller(&TURNS, 1, 1, &tx, false);
    nobody_enters(&entered, "limit 1 with the unwinding one holding");
    finish(holder, "the unwinding holder");
    assert_eq!(entered_in_time(&entered, "the waiter after an unwind"), 1);
    finish(waiter, "the waiter");
}

/// The limit is the floor of memory over the per-compile budget, at the budget's edges, never
/// below one, never above the threads (huge memory, or no threads reported).
#[test]
fn ray_query_compiles_floor_memory_over_the_budget_and_clamp_at_both_ends() {
    let b = RAY_QUERY_COMPILE_BYTES;
    assert_eq!(compiles_for(Some(0), 8), 1, "no memory: still one");
    assert_eq!(compiles_for(Some(b - 1), 8), 1, "under one budget: still one");
    assert_eq!(compiles_for(Some(b), 8), 1);
    assert_eq!(compiles_for(Some(2 * b - 1), 8), 1, "the floor, not rounded up");
    assert_eq!(compiles_for(Some(2 * b), 8), 2);
    assert_eq!(compiles_for(Some(5 * b + b / 2), 8), 5);
    assert_eq!(compiles_for(Some(100 * b), 6), 6, "at most the threads");
    assert_eq!(compiles_for(Some(u64::MAX), 3), 3, "huge memory: the threads");
    assert_eq!(compiles_for(Some(100 * b), 0), 1, "no threads reported: one");
    assert_eq!(compiles_for(None, 0), 1);
}

/// `MemTotal` is found on its own line wherever it is, in kB; text it cannot read is unknown
/// (one compile at a time), never a wrapped or panicking number.
#[test]
fn mem_total_is_read_from_its_line_and_unreadable_text_is_unknown() {
    assert_eq!(mem_total_bytes("MemFree:  5 kB\nMemTotal:\t  2048 kB\nSwapTotal: 9 kB\n"), Some(2048 * 1024));
    for bad in ["", "MemTotal:\n", "MemTotal: lots kB\n", "MemTotal: -5 kB\n", "SwapTotal: 4096 kB\n"] {
        assert_eq!(mem_total_bytes(bad), None, "{bad:?}");
        assert_eq!(compiles_for(mem_total_bytes(bad), 16), 1, "{bad:?}: unknown memory, one");
    }
    // u64::MAX kB overflows bytes: unknown or saturated, never a small wrapped value.
    let r = mem_total_bytes("MemTotal: 18446744073709551615 kB\n");
    assert!(matches!(r, None | Some(u64::MAX)), "overflowing MemTotal read as {r:?}");
    assert!((1..=4).contains(&compiles_for(r, 4)));
}

/// This machine's limit (the real `/proc/meminfo` and thread count) is the specified formula,
/// worked here from the file directly.
#[test]
fn this_machines_limit_follows_its_meminfo_and_threads() {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let kib: Option<u64> = std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| {
        m.lines().find_map(|l| l.strip_prefix("MemTotal:").and_then(|v| v.split_whitespace().next()?.parse().ok()))
    });
    let expected = kib.map_or(1, |k| ((k * 1024 / RAY_QUERY_COMPILE_BYTES) as usize).min(threads).max(1));
    assert_eq!(ray_query_compiles(), expected, "MemTotal {kib:?} kB, {threads} threads");
}

/// Reading this crate's non-test Rust as text: comments and string contents blanked (offsets
/// kept), `#[cfg(test)] mod … { … }` blocks blanked, test-only files left out.
mod source {
    use std::path::Path;

    pub struct File {
        pub path: String,
        pub code: String,
    }

    pub struct Fn {
        pub name: String,
        pub open: usize,
        pub close: usize,
    }

    pub fn crate_files() -> Vec<File> {
        let mut out = Vec::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
        assert!(out.iter().any(|f| f.path.ends_with("pipeline_cache.rs")), "the crate's sources were not found");
        out
    }

    fn walk(dir: &Path, out: &mut Vec<File>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                if name != "core_tests" {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                out.push(File { path: p.to_string_lossy().into_owned(), code: without_test_mods(&blank(&text)) });
            }
        }
    }

    fn ident(c: u8) -> bool {
        c.is_ascii_alphanumeric() || c == b'_'
    }

    /// Comments and the insides of string and char literals as spaces (same byte offsets).
    pub fn blank(src: &str) -> String {
        let b = src.as_bytes();
        let mut o = b.to_vec();
        let mut i = 0;
        let n = b.len();
        while i < n {
            if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
                while i < n && b[i] != b'\n' {
                    o[i] = b' ';
                    i += 1;
                }
            } else if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                let mut depth = 0;
                while i < n {
                    if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        o[i] = b' ';
                        o[i + 1] = b' ';
                        i += 2;
                    } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        o[i] = b' ';
                        o[i + 1] = b' ';
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        if b[i] != b'\n' {
                            o[i] = b' ';
                        }
                        i += 1;
                    }
                }
            } else if b[i] == b'r' && (i == 0 || !ident(b[i - 1]) || b[i - 1] == b'b') && matches!(b.get(i + 1), Some(b'"') | Some(b'#')) {
                let mut j = i + 1;
                let mut hashes = 0;
                while b.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if b.get(j) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                j += 1;
                while j < n && !(b[j] == b'"' && b[j + 1..].iter().take(hashes).filter(|c| **c == b'#').count() == hashes) {
                    if b[j] != b'\n' {
                        o[j] = b' ';
                    }
                    j += 1;
                }
                i = j + 1 + hashes;
            } else if b[i] == b'"' {
                i += 1;
                while i < n && b[i] != b'"' {
                    if b[i] == b'\\' {
                        o[i] = b' ';
                        i += 1;
                    }
                    if i < n && b[i] != b'\n' {
                        o[i] = b' ';
                    }
                    i += 1;
                }
                i += 1;
            } else if b[i] == b'\'' {
                if b.get(i + 1) == Some(&b'\\') {
                    let end = (i + 2..n.min(i + 12)).find(|&k| b[k] == b'\'').unwrap_or(i + 1);
                    o[i + 1..end].fill(b' ');
                    i = end + 1;
                } else if b.get(i + 2) == Some(&b'\'') {
                    o[i + 1] = b' ';
                    i += 3;
                } else {
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
        String::from_utf8_lossy(&o).into_owned()
    }

    /// The index of the bracket closing the one at `open`.
    pub fn matching(code: &str, open: usize) -> usize {
        let b = code.as_bytes();
        let (o, c) = match b[open] {
            b'(' => (b'(', b')'),
            b'{' => (b'{', b'}'),
            b'[' => (b'[', b']'),
            x => panic!("not a bracket: {}", x as char),
        };
        let mut depth = 0usize;
        for (k, &x) in b.iter().enumerate().skip(open) {
            if x == o {
                depth += 1;
            } else if x == c {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
        }
        panic!("unbalanced {} at {open}", o as char)
    }

    fn without_test_mods(code: &str) -> String {
        let mut out = code.to_owned();
        let mut from = 0;
        while let Some(at) = code[from..].find("#[cfg(test)]").map(|k| k + from) {
            from = at + 1;
            let mut rest = code[at + "#[cfg(test)]".len()..].trim_start();
            while rest.starts_with("#[") {
                let k = code.len() - rest.len();
                rest = code[matching(code, k + 1) + 1..].trim_start();
            }
            let rest = rest.strip_prefix("pub(crate) ").or_else(|| rest.strip_prefix("pub ")).unwrap_or(rest);
            if let Some(m) = rest.strip_prefix("mod ") {
                let k = code.len() - m.len();
                let head = &code[k..];
                let brace = head.find(['{', ';']).map(|j| j + k);
                if let Some(j) = brace.filter(|&j| code.as_bytes()[j] == b'{') {
                    let end = matching(code, j);
                    out.replace_range(at..=end, &" ".repeat(end + 1 - at));
                }
            }
        }
        out
    }

    /// Every `fn name … { body }` with its body's braces.
    pub fn fns(code: &str) -> Vec<Fn> {
        let b = code.as_bytes();
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(at) = code[from..].find("fn ").map(|k| k + from) {
            from = at + 3;
            if at > 0 && ident(b[at - 1]) {
                continue;
            }
            let rest = &code[at + 3..];
            let name: String = rest.trim_start().bytes().take_while(|c| ident(*c)).map(char::from).collect();
            if name.is_empty() {
                continue;
            }
            let mut depth = 0i32;
            let mut k = at + 3;
            let open = loop {
                match b.get(k) {
                    None => break None,
                    Some(b'(' | b'[') => depth += 1,
                    Some(b')' | b']') => depth -= 1,
                    Some(b';') if depth == 0 => break None,
                    Some(b'{') if depth == 0 => break Some(k),
                    _ => {}
                }
                k += 1;
            };
            if let Some(open) = open {
                out.push(Fn { name, open, close: matching(code, open) });
            }
        }
        out
    }

    /// Offsets of calls `name(` (not its definition, not part of a longer identifier).
    pub fn calls(code: &str, name: &str) -> Vec<usize> {
        let b = code.as_bytes();
        let pat = format!("{name}(");
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(at) = code[from..].find(&pat).map(|k| k + from) {
            from = at + 1;
            if at > 0 && ident(b[at - 1]) {
                continue;
            }
            if code[..at].trim_end().ends_with("fn") {
                continue;
            }
            out.push(at);
        }
        out
    }

    /// The argument spans `(open, close)` of every `name(…)` call.
    pub fn call_spans(code: &str, name: &str) -> Vec<(usize, usize)> {
        calls(code, name)
            .into_iter()
            .map(|at| {
                let open = at + name.len();
                (open, matching(code, open))
            })
            .collect()
    }

    pub fn inside(spans: &[(usize, usize)], at: usize) -> bool {
        spans.iter().any(|&(o, c)| o < at && at < c)
    }

    /// Line number of `at`, for messages.
    pub fn line(code: &str, at: usize) -> usize {
        code[..at].bytes().filter(|c| *c == b'\n').count() + 1
    }
}

use source::{call_spans, calls, crate_files, fns, inside, line};

/// The hardware sun's file and the shader builders for water, plants and figure receivers.
const RAY_QUERY_FILE: &str = "wgpu_backend/mesh_core/rtx.rs";
const RAY_QUERY_SOURCES: &[&str] = &[
    "rtx_source", "plant_hw_source_for", "plant_hw_source", "terrain_ray_source",
    "fine_hw_source", "figure_hw_source", "live_hw_source",
];
/// The calls that create (compile) a pipeline.
const PIPELINE_CALLS: &[&str] = &["compute_pipeline", "render_pipeline", "create_compute_pipeline", "create_render_pipeline"];

fn makes_ray_query_source(body: &str) -> bool {
    RAY_QUERY_SOURCES.iter().any(|s| !calls(body, s).is_empty()) || body.contains("rtx::source(") || body.contains("rtx::RTX")
}

fn pipeline_calls(body: &str) -> Vec<usize> {
    let mut v: Vec<usize> = PIPELINE_CALLS.iter().flat_map(|p| calls(body, p)).collect();
    v.sort();
    v
}

/// Every pipeline compiled from a ray-query module is created inside a `ray_query_turn`:
/// directly, or in a function called only from inside one. Catches a new or rewritten
/// ray-query compile site that bypasses the gate.
#[test]
fn every_ray_query_pipeline_is_created_inside_a_ray_query_turn() {
    let files = crate_files();
    let all_turns: Vec<(&str, Vec<(usize, usize)>)> = files.iter().map(|f| (f.code.as_str(), call_spans(&f.code, "ray_query_turn"))).collect();
    // `name` is only called from inside turns, and is called somewhere.
    let only_called_in_turns = |name: &str| {
        let mut n = 0;
        for (code, turns) in &all_turns {
            for at in calls(code, name) {
                n += 1;
                if !inside(turns, at) {
                    return false;
                }
            }
        }
        n > 0
    };
    let mut bypasses = Vec::new();
    let mut checked = Vec::new();
    let mut checked_sources = Vec::new();
    assert!(makes_ray_query_source("terrain_ray_source(&source)?"), "the scan misses direct terrain rays");
    for f in &files {
        let turns = call_spans(&f.code, "ray_query_turn");
        if f.path.ends_with(RAY_QUERY_FILE) {
            let made = pipeline_calls(&f.code);
            assert!(!made.is_empty(), "no pipeline creation found in {RAY_QUERY_FILE}: the scan is blind");
            checked.push(RAY_QUERY_FILE.to_owned());
            bypasses.extend(made.into_iter().filter(|&at| !inside(&turns, at)).map(|at| format!("{}:{}", f.path, line(&f.code, at))));
            continue;
        }
        for func in fns(&f.code) {
            let body = &f.code[func.open..=func.close];
            let made = pipeline_calls(body);
            if made.is_empty() && !calls(body, "terrain_ray_source").is_empty() {
                assert!(RAY_QUERY_SOURCES.contains(&func.name.as_str()), "unlisted terrain ray source builder: {}", func.name);
            }
            if made.is_empty() || !makes_ray_query_source(body) {
                continue;
            }
            checked_sources.extend(RAY_QUERY_SOURCES.iter().copied().filter(|s| !calls(body, s).is_empty()));
            checked.push(format!("{}::{}", f.path.rsplit('/').next().unwrap(), func.name));
            if only_called_in_turns(&func.name) {
                continue;
            }
            bypasses.extend(made.into_iter().map(|k| func.open + k).filter(|&at| !inside(&turns, at)).map(|at| format!("{}:{} (in fn {})", f.path, line(&f.code, at), func.name)));
        }
    }
    for want in ["water.rs", "life.rs", "fine_hw_sun.rs"] {
        assert!(checked.iter().any(|c| c.starts_with(want)), "no ray-query pipeline builder found in {want} (checked {checked:?}): the scan is blind");
    }
    for want in ["fine_hw_source", "figure_hw_source", "live_hw_source"] {
        assert!(checked_sources.contains(&want), "no receiver pipeline builder checked for {want}");
    }
    assert!(bypasses.is_empty(), "ray-query pipelines created outside ray_query_turn: {bypasses:#?}");
}

const FIGURE_FILE: &str = "wgpu_backend/render_core/life.rs";

/// The counted layer reuses its shader, so there is no source builder to follow. Recognise
/// just its hardware turn and return the validated call's argument span so the no-wait
/// check can follow the named closure as well as the inline ones.
fn counted_figure_build(file: &source::File, open: usize, close: usize) -> Option<(usize, usize)> {
    if !file.path.ends_with(FIGURE_FILE) || file.code[open + 1..close].trim() != "build" {
        return None;
    }
    let method = fns(&file.code).into_iter().find(|g| g.name == "pipeline" && g.open < open && close < g.close)?;
    let (_, layer) = file.code[..method.open].rsplit_once("impl FigureLayer")?;
    let layer_open = method.open - layer.trim_start().len();
    if !file.code[layer_open..].starts_with('{') || source::matching(&file.code, layer_open) <= method.close {
        return None;
    }
    let body = &file.code[method.open..=method.close];
    // No other use of the closure, direct compile or turn in this method.
    let names = body.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|s| matches!(*s, "build" | "compile" | "ray_query_turn"));
    if !names.eq(["build", "compile", "ray_query_turn", "build", "build"]) {
        return None;
    }
    let &[(start, end)] = call_spans(body, "validated").as_slice() else { return None };
    let compact = |s: &str| s.split_whitespace().collect::<String>();
    let before = compact(&body[..start]);
    let args = compact(&body[start + 1..end]);
    let after = compact(&body[end + 1..]);
    let dispatch = if before.ends_with("letbuild=||{gpu.validated") {
        after.strip_prefix("};")?
    } else {
        before.strip_suffix("letbuild=||gpu.validated")?;
        after.strip_prefix(';')?
    };
    let callback = args.trim_end_matches(',').split_once(",||")?.1;
    let callback = callback.strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or(callback);
    let dispatch = dispatch.strip_prefix("#[cfg(feature=\"\")]").unwrap_or(dispatch);
    let hardware_only = concat!(
        "ifmatches!(self.shader.path,FigurePath::Hardware){",
        "returncrate::pipeline_cache::ray_query_turn(build);",
        "}build()",
    );
    if callback != "Ok(self.shader.compile(gpu,true))" || !dispatch.starts_with(hardware_only) {
        return None;
    }
    Some((method.open + start, method.open + end))
}

#[test]
fn a_counted_turn_must_guard_the_hardware_compile_and_only_that_compile() {
    let code = r#"
        impl FigureLayer {
            fn pipeline(&self, gpu: &Gpu, counted: bool) {
                let build = || gpu.validated("ray_query_turn(build)", || Ok(self.shader.compile(gpu, true)));
                #[cfg(feature = "rtx")]
                if matches!(self.shader.path, FigurePath::Hardware) {
                    return crate::pipeline_cache::ray_query_turn(build);
                }
                build()
            }
        }
    "#;
    let guarded = |src: &str| {
        let file = source::File { path: FIGURE_FILE.into(), code: source::blank(src) };
        call_spans(&file.code, "ray_query_turn").into_iter().any(|(o, c)| counted_figure_build(&file, o, c).is_some())
    };
    assert!(guarded(code));
    for (from, to) in [
        ("FigureLayer", "FigureLayers"),
        ("if matches!", "if !matches!"),
        ("FigurePath::Hardware", "FigurePath::March /* FigurePath::Hardware */"),
        ("let build =", "self.shader.compile(gpu, true); let build ="),
        ("if matches!", "build(); if matches!"),
        ("return crate", "crate"),
        ("turn(build);", "turn(other);"),
        ("self.shader.compile", "self.shader.recompile"),
    ] {
        assert!(!guarded(&code.replace(from, to)), "accepted {from} replaced by {to}");
    }
}

/// Only ray-query compiles take a turn: the hardware sun, builders of a ray-query source,
/// and the hardware draw that counts with a reused shader. A gate on a generic path
/// would serialise every compile behind the 3070's minutes-long ones.
#[test]
fn only_ray_query_compiles_take_a_turn() {
    let mut stray = Vec::new();
    let mut seen = 0;
    let mut counted = 0;
    for f in crate_files() {
        let funcs = fns(&f.code);
        for (open, close) in call_spans(&f.code, "ray_query_turn") {
            seen += 1;
            if f.path.ends_with(RAY_QUERY_FILE) {
                continue;
            }
            if counted_figure_build(&f, open, close).is_some() {
                counted += 1;
                continue;
            }
            let enclosing = funcs.iter().filter(|g| g.open < open && close < g.close).max_by_key(|g| g.open);
            let justified = enclosing.is_some_and(|g| {
                let body = &f.code[g.open..=g.close];
                makes_ray_query_source(body)
                    || funcs.iter().any(|h| !calls(&f.code[open..=close], &h.name).is_empty() && makes_ray_query_source(&f.code[h.open..=h.close]))
            });
            if !justified {
                stray.push(format!("{}:{}", f.path, source::line(&f.code, open)));
            }
        }
    }
    assert!(seen > 0, "no ray_query_turn call found: the scan is blind");
    assert_eq!(counted, 1, "the counted figure compile must take a turn exactly on FigurePath::Hardware");
    assert!(stray.is_empty(), "ray_query_turn taken where no ray-query module is compiled: {stray:#?}");
}

/// No turn is held while taking another or waiting on a thread: with a limit of one (wardian),
/// a holder that joins a thread needing a turn (`RtxPipelines::build` joining
/// `compile_water_rtx`'s six compiles, say) or takes a second turn waits forever. Checks each
/// `ray_query_turn` closure and, transitively, the functions of its own file and
/// `pipeline_cache` it calls.
#[test]
fn no_turn_is_held_while_taking_another_or_waiting_on_a_thread() {
    let files = crate_files();
    let cache = files.iter().find(|f| f.path.ends_with("/pipeline_cache.rs")).unwrap();
    // The functions that take a turn themselves (and so must not be called holding one).
    let mut takers: Vec<String> = Vec::new();
    for f in &files {
        let turns = call_spans(&f.code, "ray_query_turn");
        for g in fns(&f.code) {
            if turns.iter().any(|&(o, _)| g.open < o && o < g.close) && g.name != "ray_query_turn" {
                takers.push(g.name);
            }
        }
    }
    assert!(!takers.is_empty());
    let waits = ["ray_query_turn(", "ray_query_turn_of(", "compile_turn(", "spawn(", "spawn_scoped(", "spawn_compile(", "thread::scope", ".join(", ".wait("];
    let mut found = Vec::new();
    for f in &files {
        for (open, close) in call_spans(&f.code, "ray_query_turn") {
            let mut todo = vec![(f, open, close, "the closure".to_owned())];
            if let Some((o, c)) = counted_figure_build(f, open, close) {
                todo.push((f, o, c, "the counted figure build".to_owned()));
            }
            let mut visited: Vec<(String, String)> = Vec::new();
            while let Some((file, o, c, what)) = todo.pop() {
                let text = &file.code[o + 1..c];
                for w in waits {
                    if text.contains(w) {
                        found.push(format!("{}:{} {what} holds a turn across `{w}`", f.path, line(&f.code, open)));
                    }
                }
                for t in &takers {
                    if !calls(text, t).is_empty() {
                        found.push(format!("{}:{} {what} holds a turn across `{t}`, which takes one", f.path, line(&f.code, open)));
                    }
                }
                // Follow calls into the same file's functions and `pipeline_cache`'s.
                for g_file in [file, cache] {
                    for g in fns(&g_file.code) {
                        let key = (g_file.path.clone(), g.name.clone());
                        if !visited.contains(&key) && !calls(text, &g.name).is_empty() && g.name != "ray_query_turn" {
                            visited.push(key);
                            todo.push((g_file, g.open, g.close, format!("fn {}", g.name)));
                        }
                    }
                }
            }
        }
    }
    assert!(found.is_empty(), "a turn held while waiting: {found:#?}");
}
