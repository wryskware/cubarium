//! The RTX 3070's shader rules (NVIDIA 615.78), checked on the CPU with naga; nothing reaches
//! a device. Shared by `single_exit_tests.rs` (every module the app builds in this crate) and
//! `cubarium-water-gpu/tests/it/rtx3070_rules.rs` (the GPU water's module) through `#[path]`, so
//! it uses naga alone.
//!
//! 1. CORE-3070 round 7 (5590ca75): the driver crashed compiling a pipeline whose entry point
//!    calls a struct-returning function with more than one `return` (rcFirst, rcProbeAt,
//!    rcProbeFrom, rcWaterWalk; labd rounds 4-6). Only called functions: an entry point's own
//!    early returns never crashed and stay.
//! 2. CORE-3070 round 6 (a4b1ae17): no function an entry point reaches returns from inside a
//!    loop. Again called functions only, as round 6 and `core_callgraph --loop-returns` hold it.
//! 3. At most [`STORAGE_BUFFERS`] storage buffers a stage: the shared device asks for 13
//!    (`wgpu_backend.rs`, `max_storage_buffers_per_shader_stage`). Counted per entry point (one
//!    entry point is one stage) as the storage-address-space globals it or a function it
//!    reaches names. That is the auto layout's count; an explicit layout that declares more
//!    entries visible to the stage counts those too, and wgpu checks that at creation.

use std::collections::BTreeSet;

use naga::{AddressSpace, Block, Expression, Function, Handle, Module, Statement, TypeInner};

/// The storage buffers a stage may bind on the shared device.
pub const STORAGE_BUFFERS: usize = 13;

pub fn parse(name: &str, source: &str) -> Module {
    naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)))
}

/// `return`s in `block`; with `in_loop`, only those inside a loop.
fn returns(block: &Block, in_loop: bool) -> usize {
    returns_at(block, !in_loop)
}

fn returns_at(block: &Block, counted: bool) -> usize {
    block
        .iter()
        .map(|s| match s {
            Statement::Return { .. } => usize::from(counted),
            Statement::Block(b) => returns_at(b, counted),
            Statement::If { accept, reject, .. } => returns_at(accept, counted) + returns_at(reject, counted),
            Statement::Switch { cases, .. } => cases.iter().map(|c| returns_at(&c.body, counted)).sum(),
            Statement::Loop { body, continuing, .. } => returns_at(body, true) + returns_at(continuing, true),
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

/// The functions `entry` reaches (not itself).
fn reached(module: &Module, entry: &Function) -> BTreeSet<Handle<Function>> {
    let mut seen = BTreeSet::new();
    let mut todo = Vec::new();
    calls(&entry.body, &mut todo);
    while let Some(h) = todo.pop() {
        if seen.insert(h) {
            calls(&module.functions[h].body, &mut todo);
        }
    }
    seen
}

fn name(module: &Module, h: Handle<Function>) -> String {
    module.functions[h].name.clone().unwrap_or_default()
}

/// Per entry point, the reached functions `bad` names (with its count), by name.
fn per_entry(module: &Module, bad: impl Fn(&Function) -> Option<usize>) -> Vec<(String, Vec<(String, usize)>)> {
    module
        .entry_points
        .iter()
        .map(|ep| {
            let found: BTreeSet<_> =
                reached(module, &ep.function).into_iter().filter_map(|h| bad(&module.functions[h]).map(|n| (name(module, h), n))).collect();
            (ep.name.clone(), found.into_iter().collect())
        })
        .collect()
}

/// Rule 1: per entry point, the struct-returning functions it reaches that return more than once.
pub fn multi_exit(module: &Module) -> Vec<(String, Vec<(String, usize)>)> {
    per_entry(module, |f| {
        let structured = f.result.as_ref().is_some_and(|r| matches!(module.types[r.ty].inner, TypeInner::Struct { .. }));
        let n = returns(&f.body, false);
        (structured && n > 1).then_some(n)
    })
}

/// Rule 2: per entry point, the functions it reaches that return from inside a loop.
pub fn loop_returns(module: &Module) -> Vec<(String, Vec<(String, usize)>)> {
    per_entry(module, |f| {
        let n = returns(&f.body, true);
        (n > 0).then_some(n)
    })
}

/// The storage-address-space globals `f`'s expressions name.
fn storage_globals(module: &Module, f: &Function, out: &mut BTreeSet<Handle<naga::GlobalVariable>>) {
    for (_, e) in f.expressions.iter() {
        if let Expression::GlobalVariable(g) = *e
            && matches!(module.global_variables[g].space, AddressSpace::Storage { .. })
        {
            out.insert(g);
        }
    }
}

/// Rule 3: per entry point (one stage), the storage buffers it and the functions it reaches name.
pub fn storage_buffers(module: &Module) -> Vec<(String, usize)> {
    module
        .entry_points
        .iter()
        .map(|ep| {
            let mut globals = BTreeSet::new();
            storage_globals(module, &ep.function, &mut globals);
            for h in reached(module, &ep.function) {
                storage_globals(module, &module.functions[h], &mut globals);
            }
            (ep.name.clone(), globals.len())
        })
        .collect()
}

/// Loop returns left on purpose: (source name, the functions in it that may return inside a
/// loop). Each must still do so, so that the list only shrinks.
pub type LoopExceptions<'a> = &'a [(&'a str, &'a [&'a str])];

/// What breaks the three rules in each of `sources` (name, WGSL), one line each, and the
/// number of entry points checked; `excepted` loop returns are not reported, and an exception
/// that no longer holds is.
pub fn report(sources: &[(String, String)], excepted: LoopExceptions<'_>) -> (Vec<String>, usize) {
    let mut lines = Vec::new();
    let mut entries = 0;
    let list = |found: &[(String, usize)], what: &str| found.iter().map(|(f, n)| format!("{f} ({n} {what})")).collect::<Vec<_>>().join(", ");
    for (name, source) in sources {
        let module = parse(name, source);
        entries += module.entry_points.len();
        for (entry, found) in multi_exit(&module) {
            if !found.is_empty() {
                lines.push(format!("single exit: {name} {entry}: {}", list(&found, "returns")));
            }
        }
        let allowed: &[&str] = excepted.iter().find(|(s, _)| s == name).map_or(&[], |(_, f)| f);
        let mut used = BTreeSet::new();
        for (entry, found) in loop_returns(&module) {
            let (kept, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|(f, _)| allowed.contains(&f.as_str()));
            used.extend(kept.into_iter().map(|(f, _)| f));
            if !found.is_empty() {
                lines.push(format!("loop return: {name} {entry}: {}", list(&found, "returns in loops")));
            }
        }
        for f in allowed.iter().filter(|f| !used.contains(**f)) {
            lines.push(format!("loop return exception no longer needed: {name} {f}"));
        }
        for (entry, n) in storage_buffers(&module) {
            if n > STORAGE_BUFFERS {
                lines.push(format!("storage buffers: {name} {entry}: {n} > {STORAGE_BUFFERS}"));
            }
        }
    }
    (lines, entries)
}
