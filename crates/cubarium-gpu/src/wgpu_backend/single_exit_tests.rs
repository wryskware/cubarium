//! CORE-3070 / SHADER-3070: every WGSL module the app can build a pipeline from keeps the RTX
//! 3070's three shader rules ([`super::rtx3070_rules`]: single exit for struct-returning
//! callees, no `return` inside a loop in a callee, at most 13 storage buffers a stage). CPU
//! only: naga parses each source; nothing reaches a device. The GPU water's module is checked
//! by `cubarium-water-gpu/tests/it/rtx3070_rules.rs` with the same rules.
//!
//! The list cannot silently miss a module: [`every_module_the_crate_builds_is_listed`] counts
//! the shader-module call sites in this crate's non-test code against [`SITES`], and requires
//! every function of every WGSL file that code includes to appear in a listed source.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::mesh_core::{glyph_raster_source, one_sample, shade_sources, terrain_raster_source, water};
use super::render_core::{self, fine, fine_live, life, particles};
use super::rtx3070_rules::{STORAGE_BUFFERS, loop_returns, multi_exit, parse, report, storage_buffers};
use super::shader::ALL;

/// Every WGSL module the app builds pipelines from, by a name for the report.
fn sources() -> Vec<(String, String)> {
    let core = render_core::source().unwrap();
    let shade = shade_sources().unwrap();
    let direct = water::direct_source(&shade[1]).unwrap();
    let mut out = vec![
        ("core".to_owned(), core.clone()),
        ("world sun depth".to_owned(), render_core::sun_map::source().unwrap()),
        ("core post".to_owned(), render_core::POST.to_owned()),
        ("core bricks".to_owned(), render_core::BRICKS.to_owned()),
        ("core bloom".to_owned(), include_str!("../../shaders/rcore_bloom.wgsl").to_owned()),
        ("core skycut".to_owned(), format!("{core}\n{}", render_core::strip_imports(render_core::skycut::SKYCUT))),
        ("core particles".to_owned(), particles::source().unwrap()),
        ("core plan".to_owned(), render_core::plan_pass::SOURCE.to_owned()),
        ("core plan marks".to_owned(), include_str!("../../shaders/rcore_plan_marks.wgsl").to_owned()),
        ("fine".to_owned(), fine::fine_source().unwrap()),
        ("fine live compute".to_owned(), fine_live::live_compute_source().to_owned()),
        ("fine live draw".to_owned(), fine_live::live_draw_source().unwrap()),
        ("life figure".to_owned(), life::figure_source().unwrap()),
        ("life plant".to_owned(), life::plant_source().unwrap()),
        ("life plant (feed life)".to_owned(), life::plant_source_for(true).unwrap()),
        ("life expand".to_owned(), super::life_feed::EXPAND_WGSL.to_owned()),
        ("life colour".to_owned(), super::life_feed::COLOUR_WGSL.to_owned()),
        ("life colour (paged)".to_owned(), super::life_feed::plant_shader::colour()),
        ("canopy build (paged)".to_owned(), super::life_feed::plant_shader::canopy()),
        ("glow build".to_owned(), include_str!("../../shaders/glow_build.wgsl").to_owned()),
        ("glow terrain".to_owned(), include_str!("../../shaders/glow_terrain.wgsl").to_owned()),
        ("life cull".to_owned(), include_str!("../../shaders/life_cull.wgsl").to_owned()),
        ("life scan".to_owned(), include_str!("../../shaders/life_scan.wgsl").to_owned()),
        ("plant occupancy".to_owned(), include_str!("../../shaders/plant_occupancy.wgsl").to_owned()),
        ("plant resolve".to_owned(), include_str!("../../shaders/plant_resolve.wgsl").to_owned()),
        ("feed scatter".to_owned(), super::world_feed::SOURCE.to_owned()),
        ("feed sky".to_owned(), super::world_feed::sky::SOURCE.to_owned()),
        ("feed compose".to_owned(), super::world_feed::life_bins::LifeBins::compose_source(super::world_feed::compose::SOURCE)),
        ("feed roof".to_owned(), super::world_feed::derive::ROOF_SOURCE.to_owned()),
        ("mesh terrain raster".to_owned(), terrain_raster_source()),
        ("mesh glyph raster".to_owned(), glyph_raster_source(&core)),
        ("water raster".to_owned(), water::RASTER.to_owned()),
        ("mesh shade (1 sample)".to_owned(), shade[0].clone()),
        ("mesh shade".to_owned(), shade[1].clone()),
        ("water direct (1 sample)".to_owned(), one_sample(&direct)),
        ("water direct".to_owned(), direct),
        ("walk skip".to_owned(), include_str!("../../shaders/walk_skip.wgsl").to_owned()),
        ("sky bake".to_owned(), super::sky_bake::SOURCE.to_owned()),
        ("present".to_owned(), include_str!("../../shaders/present.wgsl").to_owned()),
    ];
    for shader in ALL {
        out.push((shader.name().to_owned(), shader.runtime_source().to_owned()));
    }
    #[cfg(feature = "rtx")]
    {
        out.push(("mesh rtx (1 sample)".to_owned(), super::mesh_core::rtx::source(false).unwrap()));
        out.push(("mesh rtx".to_owned(), super::mesh_core::rtx::source(true).unwrap()));
        out.push(("plant rtx".to_owned(), life::plant_hw_source().unwrap()));
        out.push(("plant rtx (feed life)".to_owned(), life::plant_hw_source_for(true).unwrap()));
        for (ms, direct) in [(false, false), (false, true), (true, false), (true, true)] {
            out.push((format!("water rtx ms={ms} direct={direct}"), water::rtx_source(ms, direct).unwrap()));
        }
    }
    out
}

/// Every shader-module call site in this crate's non-test code (`create_shader_module(`,
/// `cached_shader_module(`), by file under `src/`, and the [`sources`] entries that cover
/// them. A new site fails [`every_module_the_crate_builds_is_listed`] until its module is in
/// [`sources`] and its count here.
const SITES: &[(&str, usize, &str)] = &[
    ("pipeline_cache.rs", 3, "Resident::shader (2), shader_keyed: the cache itself"),
    ("wgpu_backend.rs", 2, "cached_shader_module (the cache); present"),
    ("wgpu_backend/bloom.rs", 2, "ALL (fullscreen, bloom)"),
    ("wgpu_backend/flat.rs", 1, "ALL"),
    ("wgpu_backend/geometry.rs", 2, "ALL; a SPIR-V override (diagnostic)"),
    ("wgpu_backend/voxel.rs", 2, "ALL; a SPIR-V override (diagnostic)"),
    ("wgpu_backend/walk_skip.rs", 1, "walk skip"),
    ("wgpu_backend/sky_bake.rs", 1, "sky bake"),
    ("wgpu_backend/life_feed.rs", 2, "life expand, life colour (paged)"),
    ("wgpu_backend/life_planes.rs", 1, "canopy build (paged), glow build, life colour (paged), life expand, glow terrain"),
    ("wgpu_backend/life_draw.rs", 2, "life colour; probe_shown_cells (tests only)"),
    ("wgpu_backend/life_cull.rs", 1, "life cull, life scan"),
    ("wgpu_backend/world_feed.rs", 1, "feed scatter"),
    ("wgpu_backend/world_feed/sky.rs", 1, "feed sky"),
    ("wgpu_backend/world_feed/compose.rs", 1, "feed compose"),
    ("wgpu_backend/world_feed/derive.rs", 1, "core bricks, feed roof"),
    ("wgpu_backend/render_core.rs", 3, "core (CoreShader), core post, core bricks, ALL (fullscreen)"),
    ("wgpu_backend/render_core/core_modules.rs", 2, "CoreShader: its callers' sources; probe_compile (diagnostic)"),
    ("wgpu_backend/render_core/sky.rs", 1, "core bloom"),
    ("wgpu_backend/render_core/sun_map.rs", 1, "world sun depth"),
    ("wgpu_backend/render_core/skycut.rs", 1, "core skycut"),
    ("wgpu_backend/render_core/particles.rs", 1, "core particles"),
    ("wgpu_backend/render_core/plan_pass.rs", 1, "core plan"),
    ("wgpu_backend/render_core/plan_marks.rs", 1, "core plan marks"),
    ("wgpu_backend/render_core/plant_occupancy.rs", 1, "plant occupancy"),
    ("wgpu_backend/render_core/plant_resolve.rs", 1, "plant resolve"),
    ("wgpu_backend/render_core/fine.rs", 2, "fine (layer, sun)"),
    ("wgpu_backend/render_core/fine_live.rs", 2, "fine live compute, fine live draw"),
    ("wgpu_backend/render_core/life.rs", 5, "plant rtx (both), life plant (both), life figure, ALL (fullscreen, twice)"),
    ("wgpu_backend/mesh_core.rs", 3, "mesh terrain raster, core post, ALL (fullscreen)"),
    ("wgpu_backend/mesh_core/water.rs", 2, "water raster, water rtx"),
    ("wgpu_backend/mesh_core/rtx.rs", 1, "mesh rtx"),
];

/// WGSL whose modules only the `rtx` feature builds (and [`sources`] lists).
const RTX_ONLY: &[&str] = &["shaders/mesh_rtx.wgsl"];

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// Whether `path` (under `src/`) holds tests only. Judged on the path below `src/`: a checkout
/// whose own folder name ends in `tests` is not a test folder.
fn test_file(path: &Path) -> bool {
    let s = path.strip_prefix(src_dir()).unwrap_or(path).to_string_lossy();
    s.ends_with("tests.rs") || s.contains("tests/") || s.ends_with("rtx3070_rules.rs")
}

/// `text` without its inline `#[cfg(test)] mod … { … }` blocks: the code the app compiles,
/// near enough (the block ends where its braces balance; braces in its strings are rare and
/// balanced here).
fn non_test(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("#[cfg(test)]") {
        let after = &rest[i + "#[cfg(test)]".len()..];
        let mut item = after.trim_start();
        // Further attributes on the same item (`#[forbid(unsafe_code)]`), a line each.
        while item.starts_with("#[") {
            item = item.split_once('\n').map_or("", |(_, r)| r).trim_start();
        }
        let open = item.find(['{', ';']);
        if item.starts_with("mod ") && open.is_some_and(|o| item.as_bytes()[o] == b'{') {
            out.push_str(&rest[..i]);
            let mut depth = 0usize;
            let mut end = item.len();
            for (k, c) in item.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = k + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            rest = &item[end..];
        } else {
            out.push_str(&rest[..i + "#[cfg(test)]".len()]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") && !test_file(&path) {
            out.push(path);
        }
    }
}

/// The function names a WGSL text defines.
fn wgsl_functions(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("fn "))
        .filter_map(|rest| rest.split(['(', '<', ' ']).next())
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_module_the_crate_builds_is_listed() {
    let src = src_dir();
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    files.sort();
    let mut found = BTreeMap::new();
    let mut included = BTreeMap::new();
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let code = non_test(&text);
        let rel = path.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        let n = code.matches("create_shader_module(").count() + code.matches("cached_shader_module(").count()
            - code.matches("fn cached_shader_module(").count();
        if n > 0 {
            found.insert(rel.clone(), n);
        }
        for mac in ["include_str!(\"", "include_wgsl!(\""] {
            for piece in code.split(mac).skip(1) {
                let file = piece.split('"').next().unwrap();
                if file.ends_with(".wgsl") {
                    let at = path.parent().unwrap().join(file);
                    included.entry(at.canonicalize().unwrap_or(at)).or_insert_with(|| rel.clone());
                }
            }
        }
    }
    let listed: BTreeMap<String, usize> = SITES.iter().map(|&(f, n, _)| (f.to_owned(), n)).collect();
    assert_eq!(
        found, listed,
        "shader-module call sites (non-test code under src/) differ from SITES: list each new module in sources() and its site in SITES"
    );

    let all: String = sources().into_iter().map(|(_, s)| s).collect::<Vec<_>>().join("\n");
    let mut missing = Vec::new();
    for (file, by) in &included {
        // Built only with the `rtx` feature, where sources() lists its modules.
        if !cfg!(feature = "rtx") && RTX_ONLY.iter().any(|f| file.ends_with(f)) {
            continue;
        }
        let text = std::fs::read_to_string(file).unwrap();
        for f in wgsl_functions(&text) {
            if !all.contains(&format!("fn {f}(")) && !all.contains(&format!("fn {f}<")) {
                missing.push(format!("{} (included by {by}): fn {f}", file.display()));
            }
        }
    }
    eprintln!("{} WGSL files included by the crate's code, {} module sites", included.len(), found.values().sum::<usize>());
    assert!(missing.is_empty(), "functions of WGSL the crate includes that no listed source holds (list the module in sources()):\n{}", missing.join("\n"));
}

/// The voxel renderer's walk (`shader::ALL`, world.wgsl and voxel.wgsl) returns from inside
/// its loops, as it did when CORE-3070 round 6 (a4b1ae17) made the render core's crashing
/// entries' callees loop-return free and left these ("the walk's own"): the rule is held where
/// the driver crashed and where a rewrite was one `break`, and these hot marches (sunReaches
/// has seven such returns) are not rewritten on a guess.
const WALK: &[&str] = &["highlighted", "nearerOwns", "posedFind", "reflectMarch", "sunReaches", "walkStart"];
const LOOP_EXCEPTIONS: &[(&str, &[&str])] = &[
    ("voxel.frag", WALK),
    ("voxel_weather.frag", WALK),
    ("figure.frag", &["sunReaches"]),
    ("plant_shade.frag", &["sunReaches"]),
];

#[test]
fn every_module_the_app_builds_keeps_the_3070_rules() {
    let sources = sources();
    let (lines, entries) = report(&sources, LOOP_EXCEPTIONS);
    let most = sources
        .iter()
        .flat_map(|(name, s)| storage_buffers(&parse(name, s)).into_iter().map(move |(e, n)| (n, format!("{name} {e}"))))
        .max()
        .unwrap();
    eprintln!("{entries} entry points checked; most storage buffers a stage: {} ({})", most.0, most.1);
    assert!(lines.is_empty(), "the RTX 3070's shader rules (rtx3070_rules.rs) are broken:\n{}", lines.join("\n"));
}

#[test]
fn the_check_sees_a_second_return_and_only_in_a_struct_returning_callee() {
    let source = "struct S { a: f32 }
        fn two(x: f32) -> S { var s: S; if (x > 0.0) { return s; } s.a = x; return s; }
        fn scalar(x: f32) -> f32 { if (x > 0.0) { return 1.0; } return x; }
        fn one(x: f32) -> S { var s: S; s.a = x; return s; }
        @compute @workgroup_size(1) fn hits() { _ = two(1.0); }
        @compute @workgroup_size(1) fn clean() { _ = one(scalar(1.0)); }";
    let module = parse("hand", source);
    let found = multi_exit(&module);
    assert_eq!(found, vec![("hits".to_owned(), vec![("two".to_owned(), 2)]), ("clean".to_owned(), vec![])]);
}

#[test]
fn the_check_sees_a_return_in_a_loop_only_in_a_reached_callee() {
    // `inner` returns twice inside its loops (one nested in an `if`, one in a nested loop),
    // and once after them; `guard` returns before its loop only; `unreached` is reached by
    // no entry point; the entry point's own return inside its loop is not a callee's.
    let source = "fn inner(n: u32) -> u32 {
            for (var i = 0u; i < n; i++) { if (i == 3u) { return i; } loop { return 7u; } }
            return n;
        }
        fn guard(n: u32) -> u32 { if (n == 0u) { return 0u; } var s = 0u; for (var i = 0u; i < n; i++) { s += i; } return s; }
        fn unreached(n: u32) -> u32 { loop { return n; } }
        @compute @workgroup_size(1) fn hits() { _ = guard(inner(2u)); }
        @compute @workgroup_size(1) fn clean() { for (var i = 0u; i < 2u; i++) { if (guard(i) > 0u) { return; } } }";
    let module = parse("hand", source);
    assert_eq!(
        loop_returns(&module),
        vec![("hits".to_owned(), vec![("inner".to_owned(), 2)]), ("clean".to_owned(), vec![])]
    );
}

#[test]
fn the_check_counts_the_storage_buffers_a_stage_reaches() {
    // `both` names a through its callee and b itself; the uniform and the workgroup array are
    // not storage buffers; c is reached by `other` only, twice (counted once).
    let source = "@group(0) @binding(0) var<storage, read> a: array<u32>;
        @group(0) @binding(1) var<storage, read_write> b: array<u32>;
        @group(0) @binding(2) var<storage, read> c: array<u32>;
        @group(0) @binding(3) var<uniform> u: vec4<u32>;
        var<workgroup> w: array<u32, 4>;
        fn readA(i: u32) -> u32 { return a[i]; }
        @compute @workgroup_size(1) fn both() { b[0] = readA(u.x) + w[0]; }
        @compute @workgroup_size(1) fn other() { w[1] = c[0] + c[1]; }";
    let module = parse("hand", source);
    assert_eq!(storage_buffers(&module), vec![("both".to_owned(), 2), ("other".to_owned(), 1)]);

    // One past the limit (13 read buffers and the output): reported.
    let many: String = (0..STORAGE_BUFFERS).map(|i| format!("@group(0) @binding({i}) var<storage, read> s{i}: array<u32>;\n")).collect();
    let sum: Vec<String> = (0..STORAGE_BUFFERS).map(|i| format!("s{i}[0]")).collect();
    let source = format!("{many}@group(1) @binding(0) var<storage, read_write> o: array<u32>;\n@compute @workgroup_size(1) fn wide() {{ o[0] = {}; }}", sum.join(" + "));
    let (lines, _) = report(&[("wide".to_owned(), source)], &[]);
    assert_eq!(lines, vec![format!("storage buffers: wide wide: {} > {STORAGE_BUFFERS}", STORAGE_BUFFERS + 1)]);
}
