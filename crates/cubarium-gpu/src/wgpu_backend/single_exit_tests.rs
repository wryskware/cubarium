//! CORE-3070: the RTX 3070's driver (615.78) crashes compiling a pipeline whose entry point
//! calls a struct-returning function with more than one `return` (rcFirst, rcProbeAt,
//! rcProbeFrom, rcWaterWalk; labd rounds 4-6). Every module the app can build keeps such
//! functions single exit. CPU only: naga parses each source; nothing reaches a device.

use std::collections::BTreeSet;

use naga::{Block, Function, Handle, Module, Statement, TypeInner};

use super::mesh_core::{glyph_raster_source, one_sample, shade_sources, terrain_raster_source, water};
use super::render_core::{self, fine, fine_live, life, particles};
use super::shader::ALL;

/// Every WGSL module the app builds pipelines from, by a name for the report.
fn sources() -> Vec<(String, String)> {
    let core = render_core::source().unwrap();
    let shade = shade_sources().unwrap();
    let direct = water::direct_source(&shade[1]).unwrap();
    let mut out = vec![
        ("core".to_owned(), core.clone()),
        ("core post".to_owned(), render_core::POST.to_owned()),
        ("core bricks".to_owned(), render_core::BRICKS.to_owned()),
        ("core bloom".to_owned(), include_str!("../../shaders/rcore_bloom.wgsl").to_owned()),
        ("core skycut".to_owned(), format!("{core}\n{}", render_core::strip_imports(render_core::skycut::SKYCUT))),
        ("core particles".to_owned(), particles::source().unwrap()),
        ("fine".to_owned(), fine::fine_source().unwrap()),
        ("fine live compute".to_owned(), fine_live::live_compute_source().to_owned()),
        ("fine live draw".to_owned(), fine_live::live_draw_source().unwrap()),
        ("life figure".to_owned(), life::figure_source().unwrap()),
        ("life plant".to_owned(), life::plant_source().unwrap()),
        ("mesh terrain raster".to_owned(), terrain_raster_source()),
        ("mesh glyph raster".to_owned(), glyph_raster_source(&core)),
        ("water raster".to_owned(), water::RASTER.to_owned()),
        ("mesh shade (1 sample)".to_owned(), shade[0].clone()),
        ("mesh shade".to_owned(), shade[1].clone()),
        ("water direct (1 sample)".to_owned(), one_sample(&direct)),
        ("water direct".to_owned(), direct),
        ("walk skip".to_owned(), include_str!("../../shaders/walk_skip.wgsl").to_owned()),
        ("sky bake".to_owned(), super::sky_bake::SOURCE.to_owned()),
    ];
    for shader in ALL {
        out.push((shader.name().to_owned(), shader.runtime_source().to_owned()));
    }
    #[cfg(feature = "rtx")]
    {
        out.push(("mesh rtx (1 sample)".to_owned(), super::mesh_core::rtx::source(false).unwrap()));
        out.push(("mesh rtx".to_owned(), super::mesh_core::rtx::source(true).unwrap()));
        out.push(("plant rtx".to_owned(), life::plant_hw_source().unwrap()));
        for (ms, direct) in [(false, false), (false, true), (true, false), (true, true)] {
            out.push((format!("water rtx ms={ms} direct={direct}"), water::rtx_source(ms, direct).unwrap()));
        }
    }
    out
}

fn returns(block: &Block) -> usize {
    block
        .iter()
        .map(|s| match s {
            Statement::Return { .. } => 1,
            Statement::Block(b) => returns(b),
            Statement::If { accept, reject, .. } => returns(accept) + returns(reject),
            Statement::Switch { cases, .. } => cases.iter().map(|c| returns(&c.body)).sum(),
            Statement::Loop { body, continuing, .. } => returns(body) + returns(continuing),
            _ => 0,
        })
        .sum()
}

fn calls(block: &Block, out: &mut Vec<Handle<Function>>) {
    for s in block.iter() {
        match s {
            Statement::Call { function, .. } => out.push(*function),
            Statement::Block(b) => calls(b, out),
            Statement::If { accept, reject, .. } => {
                calls(accept, out);
                calls(reject, out);
            }
            Statement::Switch { cases, .. } => cases.iter().for_each(|c| calls(&c.body, out)),
            Statement::Loop { body, continuing, .. } => {
                calls(body, out);
                calls(continuing, out);
            }
            _ => {}
        }
    }
}

/// Per entry point, the struct-returning functions it reaches that return more than once.
fn multi_exit(module: &Module) -> Vec<(String, Vec<(String, usize)>)> {
    let bad = |h: Handle<Function>| {
        let f = &module.functions[h];
        let structured = f.result.as_ref().is_some_and(|r| matches!(module.types[r.ty].inner, TypeInner::Struct { .. }));
        let n = returns(&f.body);
        (structured && n > 1).then(|| (f.name.clone().unwrap_or_default(), n))
    };
    module
        .entry_points
        .iter()
        .map(|ep| {
            let mut seen = BTreeSet::new();
            let mut todo = Vec::new();
            calls(&ep.function.body, &mut todo);
            while let Some(h) = todo.pop() {
                if seen.insert(h) {
                    calls(&module.functions[h].body, &mut todo);
                }
            }
            let found: BTreeSet<_> = seen.into_iter().filter_map(bad).collect();
            (ep.name.clone(), found.into_iter().collect())
        })
        .collect()
}

#[test]
fn no_entry_point_reaches_a_struct_returning_function_with_two_returns() {
    let mut report = Vec::new();
    let mut entries = 0;
    for (name, source) in sources() {
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&source)));
        for (entry, found) in multi_exit(&module) {
            entries += 1;
            if !found.is_empty() {
                let list: Vec<_> = found.iter().map(|(f, n)| format!("{f} ({n} returns)")).collect();
                report.push(format!("{name} {entry}: {}", list.join(", ")));
            }
        }
    }
    eprintln!("{entries} entry points checked");
    assert!(report.is_empty(), "CORE-3070: make these single exit:\n{}", report.join("\n"));
}

#[test]
fn the_check_sees_a_second_return_and_only_in_a_struct_returning_callee() {
    let source = "struct S { a: f32 }
        fn two(x: f32) -> S { var s: S; if (x > 0.0) { return s; } s.a = x; return s; }
        fn scalar(x: f32) -> f32 { if (x > 0.0) { return 1.0; } return x; }
        fn one(x: f32) -> S { var s: S; s.a = x; return s; }
        @compute @workgroup_size(1) fn hits() { _ = two(1.0); }
        @compute @workgroup_size(1) fn clean() { _ = one(scalar(1.0)); }";
    let module = naga::front::wgsl::parse_str(source).unwrap();
    let found = multi_exit(&module);
    assert_eq!(found, vec![("hits".to_owned(), vec![("two".to_owned(), 2)]), ("clean".to_owned(), vec![])]);
}
