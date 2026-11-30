//! CORE-3070 round 3: which functions only the crashing core entry points reach, and which
//! language features those functions use that the compiling entry points' functions do not.
//! CPU only: each source specialised (`core_modules::entry_module`, nothing inlined) per entry.
//!
//!   cargo run -p cubarium-gpu --example core_callgraph -- [spec bits] [--features] [--stores] [--loop-returns]
//!
//! Prints, per entry, the reachable functions; then the crash-only set (reached by a crashing
//! entry, by no compiling one, matched by name) with each function's features, and a
//! feature tally for the crash-only set against the rest. `--json` prints instead, per
//! crashing entry, the functions it reaches and its crash-only ones (the 3070 bisection's
//! keep lists, `scripts/lab/packages/core_3070_crash_3.py`).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};
use cubarium_gpu::wgpu_backend::render_core::core_modules::{entry_module, probe_source, spec_constants};
use cubarium_gpu::wgpu_backend::shader::{Shader, Specialization, constants_for};
use naga::{Block, Expression, Function, Handle, Module, Statement, TypeInner};

/// Round 2 (labd 1025-235414) on the 3070, spec 111011000001, from the WGSL.
const CRASH: &[(&str, &str)] = &[
    ("core", "refine"),
    ("core", "primary"),
    ("shade", "waterShade"),
    ("water", "waterShade"),
    ("water", "waterExtra"),
    ("water", "waterScreen"),
];
const PASS: &[(&str, &str)] = &[
    ("core", "atmos"),
    ("shade", "shade"),
    ("shade", "extra"),
    ("shade", "extraJob"),
    ("shade", "extraPlan"),
    ("shade1", "motion"),
    ("shade", "waterCount"),
    ("shade", "waterEmit"),
    ("shade", "waterTiles"),
];

#[derive(Default, Clone, Debug)]
struct Feat {
    ptr_args: Vec<String>,
    value_args: usize,
    ret: Option<String>,
    local_arrays: Vec<String>,
    local_structs: usize,
    loops: usize,
    loop_depth: usize,
    calls: usize,
    calls_in_loop: usize,
    return_in_loop: usize,
    early_returns: usize,
    breaks: usize,
    continues: usize,
    switches: usize,
    dyn_index_local: usize,
    dyn_index_value: usize,
    dyn_index_ptr_arg: usize,
    stores_through_ptr_arg: usize,
    private_stores: usize,
    private_rmw_in_loop: usize,
    /// The private globals stored inside a loop (round 4, `--stores`).
    in_loop_globals: Vec<String>,
    bool_in_struct_ret: bool,
    image_ops: usize,
    atomics: usize,
    barriers: usize,
    ray_query: usize,
    break_if: usize,
}

impl Feat {
    fn tags(&self) -> Vec<String> {
        let mut t = Vec::new();
        if !self.ptr_args.is_empty() {
            t.push(format!("ptr-args[{}]", self.ptr_args.join(" ")));
        }
        if let Some(r) = &self.ret {
            t.push(format!("returns {r}"));
        }
        if !self.local_arrays.is_empty() {
            t.push(format!("local arrays[{}]", self.local_arrays.join(" ")));
        }
        for (name, n) in [
            ("loops", self.loops),
            ("calls", self.calls),
            ("calls-in-loop", self.calls_in_loop),
            ("return-in-loop", self.return_in_loop),
            ("early-return", self.early_returns),
            ("break", self.breaks),
            ("continue", self.continues),
            ("break_if", self.break_if),
            ("switch", self.switches),
            ("dyn-idx-local", self.dyn_index_local),
            ("dyn-idx-value", self.dyn_index_value),
            ("dyn-idx-ptr-arg", self.dyn_index_ptr_arg),
            ("store-via-ptr-arg", self.stores_through_ptr_arg),
            ("private-store", self.private_stores),
            ("private-store-in-loop", self.private_rmw_in_loop),
            ("returns-struct-with-bool", usize::from(self.bool_in_struct_ret)),
            ("image", self.image_ops),
            ("atomic", self.atomics),
            ("barrier", self.barriers),
            ("rayquery", self.ray_query),
        ] {
            if n > 0 {
                t.push(format!("{name} {n}"));
            }
        }
        if self.loop_depth > 1 {
            t.push(format!("loop-depth {}", self.loop_depth));
        }
        t
    }
}

fn type_name(module: &Module, ty: Handle<naga::Type>) -> String {
    let t = &module.types[ty];
    if let Some(n) = &t.name {
        return n.clone();
    }
    match &t.inner {
        TypeInner::Array { base, size, .. } => format!(
            "array<{}, {}>",
            type_name(module, *base),
            match size {
                naga::ArraySize::Constant(n) => n.to_string(),
                _ => "?".into(),
            }
        ),
        TypeInner::Pointer { base, space } => format!("ptr<{space:?}, {}>", type_name(module, *base)),
        other => format!("{other:?}").chars().take(40).collect(),
    }
}

/// What a pointer expression points into: a local, a function argument, or other.
enum Root {
    Local,
    Arg,
    Private,
    Other,
}

fn root(f: &Function, mut h: Handle<Expression>) -> Root {
    loop {
        match f.expressions[h] {
            Expression::LocalVariable(_) => return Root::Local,
            Expression::FunctionArgument(_) => return Root::Arg,
            Expression::GlobalVariable(_) => return Root::Private,
            Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => h = base,
            _ => return Root::Other,
        }
    }
}

fn walk(block: &Block, depth: usize, f: &mut Feat, func: &Function, module: &Module) {
    for s in block.iter() {
        match s {
            Statement::Block(b) => walk(b, depth, f, func, module),
            Statement::If { accept, reject, .. } => {
                walk(accept, depth, f, func, module);
                walk(reject, depth, f, func, module);
            }
            Statement::Switch { cases, .. } => {
                f.switches += 1;
                cases.iter().for_each(|c| walk(&c.body, depth, f, func, module));
            }
            Statement::Loop { body, continuing, break_if } => {
                f.loops += 1;
                f.loop_depth = f.loop_depth.max(depth + 1);
                if break_if.is_some() {
                    f.break_if += 1;
                }
                walk(body, depth + 1, f, func, module);
                walk(continuing, depth + 1, f, func, module);
            }
            Statement::Break => f.breaks += 1,
            Statement::Continue => f.continues += 1,
            Statement::Return { .. } => {
                if depth > 0 {
                    f.return_in_loop += 1;
                }
            }
            Statement::Call { .. } => {
                f.calls += 1;
                if depth > 0 {
                    f.calls_in_loop += 1;
                }
            }
            Statement::Store { pointer, .. } => {
                match root(func, *pointer) {
                    Root::Arg => f.stores_through_ptr_arg += 1,
                    Root::Private => {
                        let mut h = *pointer;
                        while let Expression::Access { base, .. } | Expression::AccessIndex { base, .. } = func.expressions[h] {
                            h = base;
                        }
                        if let Expression::GlobalVariable(g) = func.expressions[h] {
                            if module.global_variables[g].space == naga::AddressSpace::Private {
                                f.private_stores += 1;
                                if depth > 0 {
                                    f.private_rmw_in_loop += 1;
                                    f.in_loop_globals.push(module.global_variables[g].name.clone().unwrap_or_default());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Statement::ImageStore { .. } | Statement::ImageAtomic { .. } => f.image_ops += 1,
            Statement::Atomic { .. } => f.atomics += 1,
            Statement::ControlBarrier(_) | Statement::MemoryBarrier(_) | Statement::WorkGroupUniformLoad { .. } => f.barriers += 1,
            Statement::RayQuery { .. } => f.ray_query += 1,
            _ => {}
        }
    }
}

/// Returns that are not the body's last statement (anywhere nested).
fn early_returns(block: &Block, last: bool) -> usize {
    let n = block.len();
    let mut count = 0;
    for (i, s) in block.iter().enumerate() {
        let is_last = last && i + 1 == n;
        count += match s {
            Statement::Return { .. } => usize::from(!is_last),
            Statement::Block(b) => early_returns(b, is_last),
            Statement::If { accept, reject, .. } => early_returns(accept, is_last) + early_returns(reject, is_last),
            Statement::Switch { cases, .. } => cases.iter().map(|c| early_returns(&c.body, false)).sum(),
            Statement::Loop { body, continuing, .. } => early_returns(body, false) + early_returns(continuing, false),
            _ => 0,
        };
    }
    count
}

fn features(module: &Module, info: &naga::valid::FunctionInfo, func: &Function) -> Feat {
    let mut f = Feat::default();
    for a in &func.arguments {
        match module.types[a.ty].inner {
            TypeInner::Pointer { space, base } => f.ptr_args.push(format!("{space:?}:{}", type_name(module, base))),
            _ => f.value_args += 1,
        }
    }
    if let Some(r) = &func.result {
        match module.types[r.ty].inner {
            TypeInner::Struct { ref members, .. } => {
                f.ret = Some(type_name(module, r.ty));
                f.bool_in_struct_ret = members.iter().any(|m| matches!(module.types[m.ty].inner, TypeInner::Scalar(s) if s.kind == naga::ScalarKind::Bool));
            }
            TypeInner::Array { .. } => f.ret = Some(type_name(module, r.ty)),
            _ => {}
        }
    }
    for (_, l) in func.local_variables.iter() {
        match module.types[l.ty].inner {
            TypeInner::Array { .. } => f.local_arrays.push(type_name(module, l.ty)),
            TypeInner::Struct { .. } => f.local_structs += 1,
            _ => {}
        }
    }
    for (h, e) in func.expressions.iter() {
        match *e {
            Expression::Access { base, .. } => {
                let base_ty = info[base].ty.inner_with(&module.types);
                match base_ty {
                    TypeInner::Pointer { .. } | TypeInner::ValuePointer { .. } => match root(func, base) {
                        Root::Local => f.dyn_index_local += 1,
                        Root::Arg => f.dyn_index_ptr_arg += 1,
                        Root::Private | Root::Other => {}
                    },
                    TypeInner::Array { .. } => f.dyn_index_value += 1,
                    _ => {}
                }
            }
            Expression::ImageSample { .. } | Expression::ImageLoad { .. } => f.image_ops += 1,
            Expression::RayQueryProceedResult | Expression::RayQueryGetIntersection { .. } => f.ray_query += 1,
            _ => {}
        }
        let _ = h;
    }
    walk(&func.body, 0, &mut f, func, module);
    f.early_returns = early_returns(&func.body, true);
    f
}

struct Entry {
    label: String,
    reached: BTreeMap<String, Feat>,
    depth: usize,
    body: Feat,
}

fn analyse(label: &str, source: &str, entry: &str, constants: &naga::back::PipelineConstants) -> Result<Entry> {
    let parsed = naga::front::wgsl::parse_str(source).map_err(|e| anyhow!("{}", e.emit_to_string(source)))?;
    let all: Vec<String> = parsed.functions.iter().filter_map(|(_, f)| f.name.clone()).collect();
    let module = entry_module(source, constants, &[entry], &all)?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| anyhow!("{e:?}"))?;
    let ep = module.entry_points.iter().position(|e| e.name == entry).ok_or_else(|| anyhow!("no entry {entry}"))?;
    let mut reached = BTreeMap::new();
    let mut depth_of: BTreeMap<Handle<Function>, usize> = BTreeMap::new();
    fn calls(b: &Block, out: &mut Vec<Handle<Function>>) {
        for s in b.iter() {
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
    // Depth: longest call chain below each function (the arena is callee-before-caller).
    for (h, f) in module.functions.iter() {
        let mut c = Vec::new();
        calls(&f.body, &mut c);
        let d = c.iter().map(|x| depth_of.get(x).copied().unwrap_or(0) + 1).max().unwrap_or(0);
        depth_of.insert(h, d);
    }
    let mut todo = Vec::new();
    calls(&module.entry_points[ep].function.body, &mut todo);
    let depth = todo.iter().map(|x| depth_of[x] + 1).max().unwrap_or(0);
    while let Some(h) = todo.pop() {
        let f = &module.functions[h];
        let name = f.name.clone().unwrap_or_default();
        if reached.contains_key(&name) {
            continue;
        }
        reached.insert(name, features(&module, &info[h], f));
        calls(&f.body, &mut todo);
    }
    let body = features(&module, info.get_entry_point(ep), &module.entry_points[ep].function);
    Ok(Entry { label: label.to_owned(), reached, depth, body })
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bits = args.iter().find(|a| a.chars().all(|c| c == '0' || c == '1') && a.len() == 12).cloned().unwrap_or("111011000001".into());
    let json = args.iter().any(|a| a == "--json");
    let stores = args.iter().any(|a| a == "--stores");
    let loop_returns = args.iter().any(|a| a == "--loop-returns");
    let mut spec = [false; 13];
    for (i, c) in bits.chars().enumerate() {
        spec[i] = c == '1';
    }
    let mut crash = Vec::new();
    let mut pass = Vec::new();
    for (list, out) in [(CRASH, &mut crash), (PASS, &mut pass)] {
        for &(src, entry) in list {
            let source = probe_source(src)?;
            let constants = spec_constants(&source, spec, false)?;
            out.push(analyse(&format!("{src}:{entry}"), &source, entry, &constants)?);
        }
    }
    // The walk (compiles on the 3070 from WGSL, uninlined): the voxel fragment shader.
    let walk_src = Shader::Voxel.runtime_source();
    let parsed = naga::front::wgsl::parse_str(walk_src).map_err(|e| anyhow!("{}", e.emit_to_string(walk_src)))?;
    let constants: naga::back::PipelineConstants = constants_for(&parsed, Specialization(spec), false).into_iter().collect();
    for ep in &parsed.entry_points {
        pass.push(analyse(&format!("walk:{}", ep.name), walk_src, &ep.name, &constants)?);
    }
    let passed: BTreeSet<&String> = pass.iter().flat_map(|e| e.reached.keys()).collect();
    let mut only: BTreeMap<String, (Feat, Vec<String>)> = BTreeMap::new();
    for e in &crash {
        for (name, f) in &e.reached {
            if !passed.contains(name) {
                only.entry(name.clone()).or_insert_with(|| (f.clone(), Vec::new())).1.push(e.label.clone());
            }
        }
    }
    if stores {
        // Every reached function that stores a private global inside a loop, and which
        // entries reach it (crash or pass).
        let mut sites: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
        for e in crash.iter().chain(&pass) {
            let crashing = crash.iter().any(|c| c.label == e.label);
            for (name, f) in e.reached.iter().map(|(n, f)| (n.clone(), f)).chain([(format!("{} (entry)", e.label), &e.body)]) {
                if !f.in_loop_globals.is_empty() {
                    let row = sites.entry(name).or_insert_with(|| (f.in_loop_globals.clone(), Vec::new()));
                    row.1.push(format!("{}{}", if crashing { "CRASH " } else { "pass " }, e.label));
                }
            }
        }
        println!("spec {bits}: private globals stored inside a loop");
        for (name, (globals, by)) in &sites {
            println!("  {name}: {} [{}]", globals.join(" "), by.join(", "));
        }
        return Ok(());
    }
    if loop_returns {
        // Round 6: every reached function (and entry body) that returns from inside a loop,
        // whether it returns a struct, and which entries reach it (crash or pass).
        let mut sites: BTreeMap<String, (Feat, Vec<String>)> = BTreeMap::new();
        for e in crash.iter().chain(&pass) {
            let crashing = crash.iter().any(|c| c.label == e.label);
            for (name, f) in e.reached.iter().map(|(n, f)| (n.clone(), f)).chain([(format!("{} (entry)", e.label), &e.body)]) {
                if f.return_in_loop > 0 {
                    let row = sites.entry(name).or_insert_with(|| (f.clone(), Vec::new()));
                    row.1.push(format!("{}{}", if crashing { "CRASH " } else { "pass " }, e.label));
                }
            }
        }
        println!("spec {bits}: functions returning from inside a loop");
        for (name, (f, by)) in &sites {
            let ret = f.ret.clone().unwrap_or_else(|| "scalar/vector/none".into());
            println!("  {name}: return-in-loop {}, returns {ret} [{}]", f.return_in_loop, by.join(", "));
        }
        return Ok(());
    }
    if json {
        let quote = |v: Vec<&String>| v.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ");
        let rows: Vec<String> = crash
            .iter()
            .map(|e| {
                let reached: Vec<&String> = e.reached.keys().collect();
                let suspects: Vec<&String> = e.reached.keys().filter(|n| !passed.contains(n)).collect();
                // Round 5: the reached functions holding a loop (single-keep order).
                let loops: Vec<&String> = e.reached.iter().filter(|(_, f)| f.loops > 0).map(|(n, _)| n).collect();
                format!(
                    "  \"{}\": {{\"reached\": [{}], \"suspects\": [{}], \"loops\": [{}]}}",
                    e.label,
                    quote(reached),
                    quote(suspects),
                    quote(loops)
                )
            })
            .collect();
        println!("{{\"spec\": \"{bits}\",\n{}\n}}", rows.join(",\n"));
        return Ok(());
    }
    println!("spec {bits}");
    for e in crash.iter().chain(&pass) {
        let crashing = crash.iter().any(|c| c.label == e.label);
        println!(
            "{} {}: {} functions reached, call depth {}; entry body: {}",
            if crashing { "CRASH" } else { "pass " },
            e.label,
            e.reached.len(),
            e.depth,
            e.body.tags().join(", ")
        );
    }
    let common: Vec<&String> = only.iter().filter(|(_, (_, by))| by.len() == crash.len()).map(|(n, _)| n).collect();
    println!("\nreached by every crashing entry and no compiling one: {}", common.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    println!("\ncrash-only functions ({}):", only.len());
    for (name, (f, by)) in &only {
        println!("  {name} [{}]: {}", by.join(" "), f.tags().join(", "));
    }
    // Tally: how many functions with each feature, crash-only vs reached by a passing entry.
    let mut all_pass: BTreeMap<String, Feat> = BTreeMap::new();
    for e in &pass {
        for (n, f) in &e.reached {
            all_pass.insert(n.clone(), f.clone());
        }
    }
    let tally = |fs: &mut dyn Iterator<Item = &Feat>| {
        let mut t: BTreeMap<String, usize> = BTreeMap::new();
        for f in fs {
            for tag in f.tags() {
                let key: String = tag.split([' ', '[']).next().unwrap_or("").to_owned();
                *t.entry(key).or_default() += 1;
            }
            if f.local_structs > 0 {
                *t.entry("local-struct".into()).or_default() += 1;
            }
        }
        t
    };
    let a = tally(&mut only.values().map(|(f, _)| f));
    let b = tally(&mut all_pass.values());
    println!("\nfeature: functions with it, crash-only ({}) / passing-reached ({})", only.len(), all_pass.len());
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for k in keys {
        println!("  {k}: {} / {}", a.get(k).unwrap_or(&0), b.get(k).unwrap_or(&0));
    }
    Ok(())
}
