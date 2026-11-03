//! WATER-RQ: how big a compute entry point is once every call is inlined, as NVIDIA's compiler
//! sees it (it inlines everything), and which callees make it so. CPU only: the probe source
//! (`core_modules::probe_source`), specialised for the spec bits, never inlined for real (the
//! inliner refuses ray queries), sized by walking the call tree.
//!
//!   cargo run -p cubarium-gpu --features rtx --example inline_size -- <source> <entry> [spec bits] [top N]
//!
//! Prints the entry's inlined size (expressions plus statements, every call site counted with
//! its callee's inlined size), the ray-query statements and loops it reaches inlined, then the
//! functions by the share of the total their copies make (copies x inlined size).
#![forbid(unsafe_code)]

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use cubarium_gpu::wgpu_backend::render_core::core_modules::{probe_source, spec_constants};
use naga::{Block, Function, Handle, Module, Statement};

#[derive(Clone, Copy, Default)]
struct Size {
    nodes: u64,
    rq: u64,
    loops: u64,
}

fn walk(block: &Block, own: &mut Size, calls: &mut Vec<Handle<Function>>) {
    for s in block.iter() {
        own.nodes += 1;
        match s {
            Statement::Call { function, .. } => calls.push(*function),
            Statement::Block(b) => walk(b, own, calls),
            Statement::If { accept, reject, .. } => {
                walk(accept, own, calls);
                walk(reject, own, calls);
            }
            Statement::Switch { cases, .. } => cases.iter().for_each(|c| walk(&c.body, own, calls)),
            Statement::Loop { body, continuing, .. } => {
                own.loops += 1;
                walk(body, own, calls);
                walk(continuing, own, calls);
            }
            Statement::RayQuery { .. } => own.rq += 1,
            _ => {}
        }
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let name = args.next().context("source")?;
    let entry = args.next().context("entry")?;
    let bits = args.next().unwrap_or_else(|| "111011000001".into());
    let top: usize = args.next().map(|s| s.parse()).transpose()?.unwrap_or(25);
    let source = probe_source(&name)?;
    let mut spec = [false; 13];
    for (i, c) in bits.chars().enumerate().take(13) {
        spec[i] = c == '1';
    }
    let constants = spec_constants(&source, spec, false)?;
    let module = naga::front::wgsl::parse_str(&source).map_err(|e| anyhow!("{}", e.emit_to_string(&source)))?;
    let module: Module = cubarium_gpu::wgpu_backend::inline::specialize(&module, &constants)?;
    let ep = module.entry_points.iter().find(|e| e.name == entry).context("no such entry")?;

    // Own sizes and call lists.
    let mut own: HashMap<Handle<Function>, (Size, Vec<Handle<Function>>)> = HashMap::new();
    for (h, f) in module.functions.iter() {
        let mut s = Size { nodes: f.expressions.len() as u64, ..Default::default() };
        let mut calls = Vec::new();
        walk(&f.body, &mut s, &mut calls);
        own.insert(h, (s, calls));
    }
    // Inlined sizes, memoised (no recursion in WGSL).
    fn inlined(h: Handle<Function>, own: &HashMap<Handle<Function>, (Size, Vec<Handle<Function>>)>, memo: &mut HashMap<Handle<Function>, Size>) -> Size {
        if let Some(s) = memo.get(&h) {
            return *s;
        }
        let (mut s, calls) = own[&h].clone();
        for c in calls {
            let c = inlined(c, own, memo);
            s.nodes += c.nodes;
            s.rq += c.rq;
            s.loops += c.loops;
        }
        memo.insert(h, s);
        s
    }
    let mut memo = HashMap::new();
    let mut root = Size { nodes: ep.function.expressions.len() as u64, ..Default::default() };
    let mut calls = Vec::new();
    walk(&ep.function.body, &mut root, &mut calls);
    // Copies of each function in the fully inlined entry.
    let mut copies: HashMap<Handle<Function>, u64> = HashMap::new();
    let mut stack: Vec<(Handle<Function>, u64)> = calls.iter().map(|&c| (c, 1)).collect();
    // Aggregate by multiplicity per call edge: walk the tree counting paths.
    let mut total = root;
    for &c in &calls {
        let s = inlined(c, &own, &mut memo);
        total.nodes += s.nodes;
        total.rq += s.rq;
        total.loops += s.loops;
    }
    while let Some((h, n)) = stack.pop() {
        *copies.entry(h).or_default() += n;
        for &c in &own[&h].1 {
            stack.push((c, n));
        }
    }
    println!("{name} {entry} spec {bits}: inlined size {} (own {}), ray-query statements {}, loops {}", total.nodes, root.nodes, total.rq, total.loops);
    let mut rows: Vec<(u64, u64, u64, String)> = copies
        .iter()
        .map(|(h, n)| {
            let s = inlined(*h, &own, &mut memo);
            (n * s.nodes, *n, s.nodes, module.functions[*h].name.clone().unwrap_or_default())
        })
        .collect();
    rows.sort_by(|a, b| b.cmp(a));
    println!("{:>9} {:>6} {:>7} {:>5}  function", "share", "copies", "size", "pct");
    for (share, n, size, f) in rows.into_iter().take(top) {
        println!("{share:>9} {n:>6} {size:>7} {:>4.1}%  {f}", 100.0 * share as f64 / total.nodes as f64);
    }
    Ok(())
}
