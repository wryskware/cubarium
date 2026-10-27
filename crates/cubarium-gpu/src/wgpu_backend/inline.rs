//! SHADER-INLINE (2026-10-23): inline a naga module's function calls in naga IR, before wgpu
//! sees it, so the driver gets one flat fragment function (as glslc gave the ash renderer)
//! instead of naga's ~175 functions and ~600 calls. Safe Rust, no tool at build or run time.
//!
//! [`inline_calls`] rebuilds every entry point, and every function named in the keep list,
//! with each call to a function not on the list replaced by a copy of that function's body
//! (recursively); kept functions stay calls, and the functions no longer called are dropped.
//! A copied body:
//! - reads the call's argument expressions where it read its arguments (pointer arguments
//!   included: the callee's loads and stores go through the caller's pointer);
//! - gets its own copies of the callee's locals (inside a loop of the caller they are
//!   re-initialised at each call, as a real call would);
//! - uses the value of a body's only `return`, when it is the body's last statement, where
//!   the call's `CallResult` was (no local); else turns `return v` into a store to a result
//!   local, read there.
//! - moves what follows an `if` whose one branch returns on every path (and whose other has
//!   no return) into the end of that other branch: `if c { return a; } rest` becomes
//!   `if c { result = a; } else { rest }`, no flag. Any other return that is not the last
//!   thing the body does sets a `returned` flag: inside a loop or switch of the body it also
//!   breaks out, an `if returned { break; }` follows each such loop or switch nested in
//!   another, and the statements after it run under `if returned {} else { ... }`.
//!
//! The renderer specialises a module first ([`specialize`]: overrides set, `if`s on constants
//! replaced by the branch they take), so only the specialisation's live code is inlined, and
//! checks naga's SPIR-V writer accepts the result ([`write_spirv`]) before wgpu sees it.
//!
//! Expression evaluation order is the source's: each copied expression is emitted where its
//! source was. Atomics, barriers and workgroup uniform loads are copied (CORE-3070). Anything
//! it does not handle (ray queries, subgroup and cooperative operations, a return inside a
//! loop's continuing block) is an error, and so is
//! a result that fails naga's validator: the caller then builds the shader from its WGSL as
//! before (fail safe).
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow, bail, ensure};
use naga::{Arena, Block, Expression, Function, Handle, LocalVariable, Module, Span, Statement};

/// Bumped whenever the inliner's output changes, so the disk pipeline cache's key does.
pub const VERSION: u32 = 2;

/// What [`inline_calls`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Calls replaced by a body copy (nested copies counted).
    pub inlined: usize,
    /// Calls left in place, to kept functions.
    pub kept_calls: usize,
    /// Functions in the result besides the entry points.
    pub functions: usize,
}

/// `module` with every call inlined except calls to the functions named in `keep`; the
/// functions left unused are dropped and the result is validated (all validation flags).
/// Set a module's overrides first ([`specialize`]), as the renderer does: naga's override
/// pass run on an inlined module can fold a constant across an inlined call's boundary into
/// an expression emitted already (`ExpressionAlreadyInScope` when it revalidates).
pub fn inline_calls(
    module: &Module,
    keep: &[&str],
) -> Result<(Module, naga::valid::ModuleInfo, Report)> {
    let kept: HashSet<Handle<Function>> = module
        .functions
        .iter()
        .filter(|(_, f)| f.name.as_deref().is_some_and(|n| keep.contains(&n)))
        .map(|(h, _)| h)
        .collect();
    let mut report = Report::default();
    let mut out = module.clone();
    // The return flags' type (comparisons need no bool in the type arena, a local does).
    let flag_ty = out.types.insert(
        naga::Type {
            name: None,
            inner: naga::TypeInner::Scalar(naga::Scalar::BOOL),
        },
        Span::UNDEFINED,
    );
    for entry in &mut out.entry_points {
        let source = module
            .entry_points
            .iter()
            .find(|e| e.name == entry.name && e.stage == entry.stage)
            .map(|e| &e.function)
            .context("entry point")?;
        entry.function = rebuild(module, &kept, flag_ty, source, &mut report)
            .with_context(|| format!("entry point {}", entry.name))?;
    }
    // The kept functions the entry points still reach (through any function: inlining
    // keeps every call to a kept function wherever it was), rebuilt the same way.
    let mut reached: HashSet<Handle<Function>> = HashSet::new();
    let mut todo: Vec<Handle<Function>> = Vec::new();
    for entry in &module.entry_points {
        callees(&entry.function.body, &mut todo);
    }
    while let Some(h) = todo.pop() {
        if reached.insert(h) {
            callees(&module.functions[h].body, &mut todo);
        }
    }
    let live: HashSet<Handle<Function>> = kept.intersection(&reached).copied().collect();
    let mut rebuilt: HashMap<Handle<Function>, Function> = HashMap::new();
    for &h in &live {
        let f = &module.functions[h];
        rebuilt.insert(
            h,
            rebuild(module, &kept, flag_ty, f, &mut report)
                .with_context(|| format!("function {}", f.name.as_deref().unwrap_or("?")))?,
        );
    }
    // A new function arena in the source order (a callee before its callers, as naga needs).
    let mut functions = Arena::new();
    let mut remap: HashMap<Handle<Function>, Handle<Function>> = HashMap::new();
    for (h, _) in module.functions.iter() {
        if live.contains(&h) {
            let f = rebuilt.remove(&h).expect("rebuilt");
            remap.insert(h, functions.append(f, module.functions.get_span(h)));
        }
    }
    for (_, f) in functions.iter_mut() {
        patch_calls(f, &remap)?;
    }
    for entry in &mut out.entry_points {
        patch_calls(&mut entry.function, &remap)?;
    }
    report.functions = functions.len();
    out.functions = functions;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&out)
    .map_err(|e| anyhow!("the inlined module does not validate: {e:?}"))?;
    Ok((out, info, report))
}

/// naga's SPIR-V options as wgpu 30's Vulkan backend sets them for a Vulkan 1.3 device
/// (`wgpu-hal` `vulkan/adapter.rs`), runtime checks on; `robust` is the device having
/// robust buffer and image access (the 5090 does: those bounds checks are then left out).
pub fn spirv_options(robust: bool) -> naga::back::spv::Options<'static> {
    use naga::back::spv::WriterFlags;
    use naga::proc::BoundsCheckPolicy::{Restrict, Unchecked};
    let device = if robust { Unchecked } else { Restrict };
    naga::back::spv::Options {
        lang_version: (1, 6),
        flags: WriterFlags::LABEL_VARYINGS | WriterFlags::FORCE_POINT_SIZE,
        capabilities: None,
        bounds_check_policies: naga::proc::BoundsCheckPolicies {
            index: Restrict,
            buffer: device,
            image_load: device,
            binding_array: Unchecked,
        },
        force_loop_bounding: true,
        ray_query_initialization_tracking: true,
        emit_int_div_checks: true,
        use_storage_input_output_16: false,
        zero_initialize_workgroup_memory: naga::back::spv::ZeroInitializeWorkgroupMemoryMode::Native,
        // wgpu passes the pipeline layout's binding map; without one, bindings stand as written.
        fake_missing_bindings: true,
        ..naga::back::spv::Options::default()
    }
}

/// naga's SPIR-V for `module`, the way wgpu's Vulkan backend writes it (`wgpu-hal`
/// `vulkan/device.rs`): a module without overrides as it stands, all entry points at once;
/// one with overrides per entry point, after `process_overrides` sets them from `constants`
/// (which also drops what that entry point does not reach). A backend error is an error, and
/// so is a backend panic (caught here: naga's validator passes modules its SPIR-V writer
/// cannot write), so a caller can fall back before wgpu ever sees the module.
pub fn write_spirv(
    module: &Module,
    info: &naga::valid::ModuleInfo,
    constants: &naga::back::PipelineConstants,
    options: &naga::back::spv::Options,
) -> Result<Vec<Vec<u32>>> {
    let run = || -> Result<Vec<Vec<u32>>> {
        if module.overrides.is_empty() {
            return Ok(vec![
                naga::back::spv::write_vec(module, info, options, None)
                    .map_err(|e| anyhow!("write SPIR-V: {e}"))?,
            ]);
        }
        module
            .entry_points
            .iter()
            .map(|entry| {
                let (module, info) = naga::back::pipeline_constants::process_overrides(
                    module,
                    info,
                    Some((entry.stage, &entry.name)),
                    constants,
                )
                .map_err(|e| anyhow!("{}: resolve overrides: {e:?}", entry.name))?;
                let pipeline = naga::back::spv::PipelineOptions {
                    shader_stage: entry.stage,
                    entry_point: entry.name.clone(),
                };
                naga::back::spv::write_vec(&module, &info, options, Some(&pipeline))
                    .map_err(|e| anyhow!("{}: write SPIR-V: {e}", entry.name))
            })
            .collect()
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(result) => result,
        Err(panic) => {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("(no message)");
            bail!("naga's SPIR-V writer panicked: {message}")
        }
    }
}

/// `module` with its overrides set from `constants` (naga's `process_overrides`, as wgpu does
/// at pipeline creation) and every `if` whose condition is then a constant replaced by the
/// branch it takes: the specialisation's dead code goes before it is inlined (spirv-opt's
/// `--eliminate-dead-branches` before `--inline-entry-points-exhaustive`). The result has no
/// overrides, so a pipeline built from it sets no constants.
pub fn specialize(module: &Module, constants: &naga::back::PipelineConstants) -> Result<Module> {
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(module)
    .map_err(|e| anyhow!("the module does not validate: {e:?}"))?;
    let (resolved, _) =
        naga::back::pipeline_constants::process_overrides(module, &info, None, constants)
            .map_err(|e| anyhow!("resolve overrides: {e}"))?;
    // naga keeps the override declarations it did not compact away (for reflection), but
    // no expression refers to them any more: they go, and a pipeline built from the result
    // sets no constants (naga's validator checks no reference was left).
    let mut out = resolved.into_owned();
    out.overrides = Arena::new();
    let (constants, globals) = (&out.constants, &out.global_expressions);
    let prune_function = |f: &mut Function| {
        let body = std::mem::take(&mut f.body);
        f.body = prune(body, &|h| const_bool(&f.expressions, constants, globals, h));
    };
    for (_, f) in out.functions.iter_mut() {
        prune_function(f);
    }
    for e in &mut out.entry_points {
        prune_function(&mut e.function);
    }
    Ok(out)
}

/// The value of a boolean expression made of literals and constants, if it is one.
fn const_bool(
    exprs: &Arena<Expression>,
    constants: &Arena<naga::Constant>,
    globals: &Arena<Expression>,
    h: Handle<Expression>,
) -> Option<bool> {
    fn eval(
        arena: &Arena<Expression>,
        constants: &Arena<naga::Constant>,
        globals: &Arena<Expression>,
        h: Handle<Expression>,
    ) -> Option<bool> {
        use naga::{BinaryOperator as B, UnaryOperator as U};
        let ev = |h| eval(arena, constants, globals, h);
        match arena[h] {
            Expression::Literal(naga::Literal::Bool(b)) => Some(b),
            Expression::Constant(c) => eval(globals, constants, globals, constants[c].init),
            Expression::Unary {
                op: U::LogicalNot,
                expr,
            } => ev(expr).map(|b| !b),
            Expression::Binary { op, left, right } => match (op, ev(left), ev(right)) {
                (B::LogicalAnd, Some(false), _) | (B::LogicalAnd, _, Some(false)) => Some(false),
                (B::LogicalAnd, Some(true), Some(true)) => Some(true),
                (B::LogicalOr, Some(true), _) | (B::LogicalOr, _, Some(true)) => Some(true),
                (B::LogicalOr, Some(false), Some(false)) => Some(false),
                (B::Equal, Some(a), Some(b)) => Some(a == b),
                (B::NotEqual, Some(a), Some(b)) => Some(a != b),
                _ => None,
            },
            _ => None,
        }
    }
    eval(exprs, constants, globals, h)
}

/// `block` with each `if` on a constant condition replaced by the branch it takes.
fn prune(block: Block, cond: &dyn Fn(Handle<Expression>) -> Option<bool>) -> Block {
    let mut out = Block::with_capacity(block.len());
    for (s, span) in block.span_into_iter() {
        match s {
            Statement::If {
                condition,
                accept,
                reject,
            } => match cond(condition) {
                Some(taken) => {
                    // The branch taken, in place (its expressions stay in scope after it,
                    // which validates as well); what follows a branch that cannot fall
                    // through is unreachable, and goes.
                    let b = prune(if taken { accept } else { reject }, cond);
                    let ends = ends(&b);
                    out.extend_block(b);
                    if ends {
                        return out;
                    }
                }
                None => out.push(
                    Statement::If {
                        condition,
                        accept: prune(accept, cond),
                        reject: prune(reject, cond),
                    },
                    span,
                ),
            },
            Statement::Block(b) => out.push(Statement::Block(prune(b, cond)), span),
            Statement::Switch { selector, cases } => out.push(
                Statement::Switch {
                    selector,
                    cases: cases
                        .into_iter()
                        .map(|c| naga::SwitchCase {
                            body: prune(c.body, cond),
                            ..c
                        })
                        .collect(),
                },
                span,
            ),
            Statement::Loop {
                body,
                continuing,
                break_if,
            } => out.push(
                Statement::Loop {
                    body: prune(body, cond),
                    continuing: prune(continuing, cond),
                    break_if,
                },
                span,
            ),
            s => out.push(s, span),
        }
    }
    out
}

/// `block` cannot fall through to the statement after it.
fn ends(block: &Block) -> bool {
    match block.last() {
        // (Not `discard`: what runs after one is not assumed here.)
        Some(Statement::Return { .. } | Statement::Break | Statement::Continue) => true,
        Some(Statement::Block(b)) => ends(b),
        Some(Statement::If { accept, reject, .. }) => ends(accept) && ends(reject),
        _ => false,
    }
}

fn callees(block: &Block, out: &mut Vec<Handle<Function>>) {
    for s in block.iter() {
        match s {
            Statement::Call { function, .. } => out.push(*function),
            Statement::Block(b) => callees(b, out),
            Statement::If { accept, reject, .. } => {
                callees(accept, out);
                callees(reject, out);
            }
            Statement::Switch { cases, .. } => cases.iter().for_each(|c| callees(&c.body, out)),
            Statement::Loop {
                body, continuing, ..
            } => {
                callees(body, out);
                callees(continuing, out);
            }
            _ => {}
        }
    }
}

/// Point `f`'s calls (and their results) at the compacted function arena.
fn patch_calls(
    f: &mut Function,
    remap: &HashMap<Handle<Function>, Handle<Function>>,
) -> Result<()> {
    let get = |h: &Handle<Function>| {
        remap
            .get(h)
            .copied()
            .context("a call to a dropped function")
    };
    for (_, e) in f.expressions.iter_mut() {
        if let Expression::CallResult(h) = e {
            *h = get(h)?;
        }
    }
    fn walk(
        block: &mut Block,
        get: &dyn Fn(&Handle<Function>) -> Result<Handle<Function>>,
    ) -> Result<()> {
        for (s, _) in block.span_iter_mut() {
            match s {
                Statement::Call { function, .. } => *function = get(function)?,
                Statement::Block(b) => walk(b, get)?,
                Statement::If { accept, reject, .. } => {
                    walk(accept, get)?;
                    walk(reject, get)?;
                }
                Statement::Switch { cases, .. } => {
                    for c in cases {
                        walk(&mut c.body, get)?;
                    }
                }
                Statement::Loop {
                    body, continuing, ..
                } => {
                    walk(body, get)?;
                    walk(continuing, get)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    walk(&mut f.body, &get)
}

/// `source` rebuilt with its calls to unkept functions inlined.
fn rebuild(
    module: &Module,
    kept: &HashSet<Handle<Function>>,
    flag_ty: Handle<naga::Type>,
    source: &Function,
    report: &mut Report,
) -> Result<Function> {
    let mut t = Target {
        module,
        kept,
        flag_ty,
        out: Function {
            name: source.name.clone(),
            arguments: source.arguments.clone(),
            result: source.result.clone(),
            local_variables: Arena::new(),
            expressions: Arena::new(),
            named_expressions: Default::default(),
            body: Block::new(),
            diagnostic_filter_leaf: source.diagnostic_filter_leaf,
        },
        pending: None,
        local_ptr: HashMap::new(),
        report,
        depth: 0,
    };
    let mut frame = Frame::new(source, None);
    frame.locals = source
        .local_variables
        .iter()
        .map(|(h, l)| {
            let init = l
                .init
                .map(|i| t.copy_tree_into(source, i, None))
                .transpose()?;
            Ok(t.out.local_variables.append(
                LocalVariable {
                    name: l.name.clone(),
                    ty: l.ty,
                    init,
                },
                source.local_variables.get_span(h),
            ))
        })
        .collect::<Result<_>>()?;
    let mut body = Block::new();
    t.statements(&mut frame, &source.body, &Ctx::ROOT, &mut body)?;
    t.flush(&mut body);
    for (h, name) in &source.named_expressions {
        if let Some(Some(n)) = frame.exprs.get(h.index()) {
            t.out.named_expressions.insert(*n, name.clone());
        }
    }
    t.out.body = body;
    Ok(t.out)
}

/// Where a statement sits within the function body being copied.
#[derive(Clone, Copy)]
struct Ctx {
    /// The statement ends the copied body (a return here needs no flag).
    tail: bool,
    /// Loops and switches between the statement and the copied body's top level.
    breakable: u32,
    /// The statement runs inside a loop of the function being built (any frame).
    in_loop: bool,
}
impl Ctx {
    const ROOT: Ctx = Ctx {
        tail: true,
        breakable: 0,
        in_loop: false,
    };
}

/// One function body being copied into the target: its expressions' and locals' new
/// handles, its arguments, and (when it is an inlined callee) where its returns go.
struct Frame<'f> {
    src: &'f Function,
    exprs: Vec<Option<Handle<Expression>>>,
    locals: Vec<Handle<LocalVariable>>,
    /// The call's argument values, for an inlined callee.
    args: Option<Vec<Handle<Expression>>>,
    ret: Option<Returns>,
}
struct Returns {
    /// The result local the returns store to; `None` for a void callee, and for one whose
    /// only return ends its body (its value is then used directly: `direct`).
    value: Option<Handle<LocalVariable>>,
    direct: Option<Handle<Expression>>,
    flag: Option<Handle<LocalVariable>>,
    name: String,
}

/// What an inlined call's `CallResult` becomes.
enum Inlined {
    Void,
    /// Loaded from this local after the body (several returns store to it).
    Local(Handle<LocalVariable>),
    /// The value of the body's one, final `return`, evaluated at the same block level.
    Value(Handle<Expression>),
}
impl<'f> Frame<'f> {
    fn new(src: &'f Function, args: Option<Vec<Handle<Expression>>>) -> Self {
        Self {
            src,
            exprs: vec![None; src.expressions.len()],
            locals: Vec::new(),
            args,
            ret: None,
        }
    }
}

struct Target<'a> {
    module: &'a Module,
    kept: &'a HashSet<Handle<Function>>,
    flag_ty: Handle<naga::Type>,
    out: Function,
    /// Emitted expressions not yet covered by an `Emit` statement.
    pending: Option<(Handle<Expression>, Handle<Expression>)>,
    local_ptr: HashMap<Handle<LocalVariable>, Handle<Expression>>,
    report: &'a mut Report,
    depth: u32,
}

impl Target<'_> {
    fn append(&mut self, e: Expression, span: Span) -> Handle<Expression> {
        self.out.expressions.append(e, span)
    }

    /// Mark `h` (just appended) as evaluated here.
    fn emit(&mut self, out: &mut Block, h: Handle<Expression>) {
        match self.pending {
            Some((first, last)) if last.index() + 1 == h.index() => self.pending = Some((first, h)),
            _ => {
                self.flush(out);
                self.pending = Some((h, h));
            }
        }
    }

    fn flush(&mut self, out: &mut Block) {
        if let Some((first, last)) = self.pending.take() {
            out.push(
                Statement::Emit(naga::Range::new_from_bounds(first, last)),
                Span::UNDEFINED,
            );
        }
    }

    fn push(&mut self, out: &mut Block, s: Statement, span: Span) {
        self.flush(out);
        out.push(s, span);
    }

    fn local(&mut self, l: Handle<LocalVariable>) -> Handle<Expression> {
        if let Some(&h) = self.local_ptr.get(&l) {
            return h;
        }
        let h = self.append(Expression::LocalVariable(l), Span::UNDEFINED);
        self.local_ptr.insert(l, h);
        h
    }

    fn new_local(&mut self, name: String, ty: Handle<naga::Type>) -> Handle<LocalVariable> {
        self.out.local_variables.append(
            LocalVariable {
                name: Some(name),
                ty,
                init: None,
            },
            Span::UNDEFINED,
        )
    }

    /// A fresh copy of the constant tree `h` of `src` (a local's initialiser): emitted into
    /// `emit` when given (a value to store), else left unemitted (a new local's `init`).
    fn copy_tree_into(
        &mut self,
        src: &Function,
        h: Handle<Expression>,
        mut emit: Option<&mut Block>,
    ) -> Result<Handle<Expression>> {
        let e = &src.expressions[h];
        let span = src.expressions.get_span(h);
        match e {
            Expression::FunctionArgument(_)
            | Expression::LocalVariable(_)
            | Expression::GlobalVariable(_)
            | Expression::CallResult(_) => bail!("a local initialiser that is not constant"),
            _ => {}
        }
        let mut ops = Vec::new();
        operands(e, &mut |o| ops.push(o));
        let mut mapped = HashMap::new();
        for o in ops {
            let n = self.copy_tree_into(src, o, emit.as_deref_mut())?;
            mapped.insert(o, n);
        }
        let copy = map_operands(e, &mut |o| Ok(mapped[&o]))?;
        let pre = copy.needs_pre_emit();
        let n = self.append(copy, span);
        if let (Some(block), false) = (emit, pre) {
            self.emit(block, n);
        }
        Ok(n)
    }

    /// The target handle for `h` of the frame's source: mapped already (emitted, or a
    /// statement's result), or a pre-emit expression copied now.
    fn expr(&mut self, fr: &mut Frame, h: Handle<Expression>) -> Result<Handle<Expression>> {
        if let Some(n) = fr.exprs[h.index()] {
            return Ok(n);
        }
        let e = &fr.src.expressions[h];
        let n = match *e {
            Expression::FunctionArgument(i) => match &fr.args {
                Some(args) => *args.get(i as usize).context("argument index")?,
                None => self.append(
                    Expression::FunctionArgument(i),
                    fr.src.expressions.get_span(h),
                ),
            },
            Expression::LocalVariable(l) => {
                let l = *fr.locals.get(l.index()).context("local index")?;
                self.local(l)
            }
            Expression::Literal(_)
            | Expression::Constant(_)
            | Expression::Override(_)
            | Expression::ZeroValue(_)
            | Expression::GlobalVariable(_) => {
                self.append(e.clone(), fr.src.expressions.get_span(h))
            }
            // A constant expression the source used without emitting (its kind needs no
            // evaluation point): copy it the same way.
            _ => {
                let mut ops = Vec::new();
                operands(e, &mut |o| ops.push(o));
                for o in ops {
                    self.expr(fr, o)?;
                }
                let copy = map_operands(e, &mut |o| fr.exprs[o.index()].context("operand"))?;
                self.append(copy, fr.src.expressions.get_span(h))
            }
        };
        fr.exprs[h.index()] = Some(n);
        Ok(n)
    }

    fn statements(
        &mut self,
        fr: &mut Frame,
        src: &Block,
        ctx: &Ctx,
        out: &mut Block,
    ) -> Result<()> {
        let list: Vec<(&Statement, &Span)> = src.span_iter().collect();
        self.statement_list(fr, &list, ctx, out)
    }

    fn statement_list(
        &mut self,
        fr: &mut Frame,
        list: &[(&Statement, &Span)],
        ctx: &Ctx,
        out: &mut Block,
    ) -> Result<()> {
        let inlined = fr.ret.is_some();
        for (i, &(s, &span)) in list.iter().enumerate() {
            let last = i + 1 == list.len();
            if inlined {
                if let Statement::Return { value } = *s {
                    // The callee's return: its value into the result local; the flag when
                    // something after it could run; out of the body's loops and switches.
                    if let Some(v) = value {
                        let v = self.expr(fr, v)?;
                        let direct = fr.ret.as_ref().is_some_and(|r| r.value.is_none());
                        if direct {
                            // The body's only return, last at its top level: the value as is.
                            ensure!(ctx.tail && ctx.breakable == 0, "a direct result not at the end");
                            fr.ret.as_mut().expect("returns").direct = Some(v);
                            return Ok(());
                        }
                        let slot = fr
                            .ret
                            .as_ref()
                            .and_then(|r| r.value)
                            .context("a value returned from a void function")?;
                        let p = self.local(slot);
                        self.push(
                            out,
                            Statement::Store {
                                pointer: p,
                                value: v,
                            },
                            span,
                        );
                    }
                    if ctx.breakable > 0 || !ctx.tail {
                        self.set_flag(fr, out, span)?;
                    }
                    if ctx.breakable > 0 {
                        self.push(out, Statement::Break, span);
                    }
                    return Ok(()); // the rest of this block is unreachable
                }
            }
            if inlined && ctx.breakable == 0 && !last {
                if let Statement::If {
                    condition,
                    ref accept,
                    ref reject,
                } = *s
                {
                    if self.if_with_rest(fr, (condition, accept, reject), span, &list[i + 1..], ctx, out)? {
                        return Ok(());
                    }
                }
            }
            let returns = inlined && contains_return(s);
            let sub = Ctx {
                tail: ctx.tail && last,
                ..*ctx
            };
            self.statement(fr, s, span, &sub, out)?;
            if !returns {
                continue;
            }
            let breakable = matches!(s, Statement::Loop { .. } | Statement::Switch { .. });
            if ctx.breakable > 0 {
                // Returns inside an `if` or block here already broke out of the enclosing
                // loop or switch; those inside a nested loop or switch broke out of that one
                // only.
                if breakable {
                    let flag = self.flag(fr)?;
                    let c = self.load(out, flag);
                    let mut accept = Block::new();
                    accept.push(Statement::Break, span);
                    self.push(
                        out,
                        Statement::If {
                            condition: c,
                            accept,
                            reject: Block::new(),
                        },
                        span,
                    );
                }
            } else if !last {
                // At the body's top level: the rest runs only if nothing returned.
                let flag = self.flag(fr)?;
                let c = self.load(out, flag);
                self.flush(out);
                let mut rest = Block::new();
                self.statement_list(fr, &list[i + 1..], ctx, &mut rest)?;
                self.flush(&mut rest);
                self.push(
                    out,
                    Statement::If {
                        condition: c,
                        accept: Block::new(),
                        reject: rest,
                    },
                    span,
                );
                return Ok(());
            }
        }
        Ok(())
    }

    /// An `if` of an inlined body, not in a loop or switch of it, with statements `rest`
    /// after it, when one branch cannot fall through (it returns on every path)
    /// and the other has no return: `rest` moves into the end of the other branch, so the
    /// returns need no flag (`if c { return a; } rest` is `if c { result = a; } else { rest }`).
    /// When neither branch falls through, `rest` is unreachable and goes. Else `false`: the
    /// caller uses the return flag.
    fn if_with_rest(
        &mut self,
        fr: &mut Frame,
        (condition, accept, reject): (Handle<Expression>, &Block, &Block),
        span: Span,
        rest: &[(&Statement, &Span)],
        ctx: &Ctx,
        out: &mut Block,
    ) -> Result<bool> {
        let (a_ends, r_ends) = (ends_returning(accept), ends_returning(reject));
        let (a_has, r_has) = (contains_return_block(accept), contains_return_block(reject));
        // Which branch, if any, gets `rest`.
        let gets_rest = match (a_ends, r_ends) {
            (true, true) => None,
            (true, false) if !r_has => Some(false),
            (false, true) if !a_has => Some(true),
            _ => return Ok(false),
        };
        let condition = self.expr(fr, condition)?;
        self.flush(out);
        let tail = Ctx { tail: true, ..*ctx };
        let mut branch = |this: &mut Self, src: &Block, with_rest: bool| -> Result<Block> {
            let mut b = Block::new();
            if with_rest {
                this.statements(fr, src, &Ctx { tail: false, ..*ctx }, &mut b)?;
                this.statement_list(fr, rest, ctx, &mut b)?;
            } else {
                this.statements(fr, src, &tail, &mut b)?;
            }
            this.flush(&mut b);
            Ok(b)
        };
        let accept = branch(self, accept, gets_rest == Some(true))?;
        let reject = branch(self, reject, gets_rest == Some(false))?;
        self.push(
            out,
            Statement::If {
                condition,
                accept,
                reject,
            },
            span,
        );
        Ok(true)
    }

    fn flag(&mut self, fr: &mut Frame) -> Result<Handle<LocalVariable>> {
        let r = fr
            .ret
            .as_mut()
            .context("a return flag outside an inlined body")?;
        if let Some(f) = r.flag {
            return Ok(f);
        }
        let ty = self.flag_ty;
        let name = format!("{}_returned", r.name);
        let f = self.new_local(name, ty);
        r.flag = Some(f);
        Ok(f)
    }

    fn set_flag(&mut self, fr: &mut Frame, out: &mut Block, span: Span) -> Result<()> {
        let f = self.flag(fr)?;
        let p = self.local(f);
        let t = self.append(
            Expression::Literal(naga::Literal::Bool(true)),
            Span::UNDEFINED,
        );
        self.push(
            out,
            Statement::Store {
                pointer: p,
                value: t,
            },
            span,
        );
        Ok(())
    }

    fn load(&mut self, out: &mut Block, l: Handle<LocalVariable>) -> Handle<Expression> {
        let p = self.local(l);
        let h = self.append(Expression::Load { pointer: p }, Span::UNDEFINED);
        self.emit(out, h);
        h
    }

    fn block(&mut self, fr: &mut Frame, src: &Block, ctx: &Ctx) -> Result<Block> {
        let mut b = Block::new();
        self.statements(fr, src, ctx, &mut b)?;
        self.flush(&mut b);
        Ok(b)
    }

    fn statement(
        &mut self,
        fr: &mut Frame,
        s: &Statement,
        span: Span,
        ctx: &Ctx,
        out: &mut Block,
    ) -> Result<()> {
        match *s {
            Statement::Emit(ref range) => {
                for h in range.clone() {
                    ensure!(fr.exprs[h.index()].is_none(), "an expression emitted twice");
                    let e = &fr.src.expressions[h];
                    let mut ops = Vec::new();
                    operands(e, &mut |o| ops.push(o));
                    for o in ops {
                        self.expr(fr, o)?;
                    }
                    let copy = map_operands(e, &mut |o| fr.exprs[o.index()].context("operand"))?;
                    ensure!(!copy.needs_pre_emit(), "a pre-emit expression in an Emit");
                    let n = self.append(copy, fr.src.expressions.get_span(h));
                    fr.exprs[h.index()] = Some(n);
                    self.emit(out, n);
                }
            }
            Statement::Block(ref b) => {
                let b = self.block(fr, b, ctx)?;
                self.push(out, Statement::Block(b), span);
            }
            Statement::If {
                condition,
                ref accept,
                ref reject,
            } => {
                let condition = self.expr(fr, condition)?;
                self.flush(out);
                let accept = self.block(fr, accept, ctx)?;
                let reject = self.block(fr, reject, ctx)?;
                self.push(
                    out,
                    Statement::If {
                        condition,
                        accept,
                        reject,
                    },
                    span,
                );
            }
            Statement::Switch {
                selector,
                ref cases,
            } => {
                let selector = self.expr(fr, selector)?;
                self.flush(out);
                let inner = Ctx {
                    tail: false,
                    breakable: ctx.breakable + 1,
                    ..*ctx
                };
                let cases = cases
                    .iter()
                    .map(|c| {
                        Ok(naga::SwitchCase {
                            value: c.value,
                            body: self.block(fr, &c.body, &inner)?,
                            fall_through: c.fall_through,
                        })
                    })
                    .collect::<Result<_>>()?;
                self.push(out, Statement::Switch { selector, cases }, span);
            }
            Statement::Loop {
                ref body,
                ref continuing,
                break_if,
            } => {
                ensure!(
                    !(fr.ret.is_some() && contains_return_block(continuing)),
                    "a return in a loop's continuing block"
                );
                self.flush(out);
                let inner = Ctx {
                    tail: false,
                    breakable: ctx.breakable + 1,
                    in_loop: true,
                };
                let body = self.block(fr, body, &inner)?;
                let mut cont = Block::new();
                self.statements(fr, continuing, &inner, &mut cont)?;
                let break_if = break_if.map(|h| self.expr(fr, h)).transpose()?;
                self.flush(&mut cont);
                self.push(
                    out,
                    Statement::Loop {
                        body,
                        continuing: cont,
                        break_if,
                    },
                    span,
                );
            }
            Statement::Break => self.push(out, Statement::Break, span),
            Statement::Continue => self.push(out, Statement::Continue, span),
            Statement::Kill => self.push(out, Statement::Kill, span),
            Statement::Return { value } => {
                // The function being rebuilt's own return (an inlined callee's is handled
                // in `statement_list`).
                let value = value.map(|v| self.expr(fr, v)).transpose()?;
                self.push(out, Statement::Return { value }, span);
            }
            Statement::Store { pointer, value } => {
                let pointer = self.expr(fr, pointer)?;
                let value = self.expr(fr, value)?;
                self.push(out, Statement::Store { pointer, value }, span);
            }
            Statement::ImageStore {
                image,
                coordinate,
                array_index,
                value,
            } => {
                let image = self.expr(fr, image)?;
                let coordinate = self.expr(fr, coordinate)?;
                let array_index = array_index.map(|h| self.expr(fr, h)).transpose()?;
                let value = self.expr(fr, value)?;
                self.push(
                    out,
                    Statement::ImageStore {
                        image,
                        coordinate,
                        array_index,
                        value,
                    },
                    span,
                );
            }
            Statement::Call {
                function,
                ref arguments,
                result,
            } => {
                let args = arguments
                    .iter()
                    .map(|&a| self.expr(fr, a))
                    .collect::<Result<Vec<_>>>()?;
                if self.kept.contains(&function) {
                    let result = result.map(|r| {
                        let n = self.append(
                            Expression::CallResult(function),
                            fr.src.expressions.get_span(r),
                        );
                        fr.exprs[r.index()] = Some(n);
                        n
                    });
                    self.report.kept_calls += 1;
                    self.push(
                        out,
                        Statement::Call {
                            function,
                            arguments: args,
                            result,
                        },
                        span,
                    );
                } else {
                    let value = self.inline(function, args, ctx, out)?;
                    if let Some(r) = result {
                        let n = match value {
                            Inlined::Void => bail!("a void call with a result"),
                            Inlined::Local(slot) => self.load(out, slot),
                            Inlined::Value(v) => v,
                        };
                        fr.exprs[r.index()] = Some(n);
                    }
                }
            }
            // CORE-3070: the render core's compute passes (the mesh shade's lists and counts).
            Statement::Atomic {
                pointer,
                fun,
                value,
                result,
            } => {
                let pointer = self.expr(fr, pointer)?;
                let value = self.expr(fr, value)?;
                let fun = match fun {
                    naga::AtomicFunction::Exchange { compare } => naga::AtomicFunction::Exchange {
                        compare: compare.map(|c| self.expr(fr, c)).transpose()?,
                    },
                    other => other,
                };
                let result = result.map(|r| self.result_of(fr, r)).transpose()?;
                self.push(
                    out,
                    Statement::Atomic {
                        pointer,
                        fun,
                        value,
                        result,
                    },
                    span,
                );
            }
            Statement::WorkGroupUniformLoad { pointer, result } => {
                let pointer = self.expr(fr, pointer)?;
                let result = self.result_of(fr, result)?;
                self.push(out, Statement::WorkGroupUniformLoad { pointer, result }, span);
            }
            Statement::ControlBarrier(b) => self.push(out, Statement::ControlBarrier(b), span),
            Statement::MemoryBarrier(b) => self.push(out, Statement::MemoryBarrier(b), span),
            ref other => bail!("unsupported statement {other:?}"),
        }
        Ok(())
    }

    /// A statement's result expression (an atomic's or a uniform load's: no operands, made
    /// by the statement, never emitted), copied for the statement's copy.
    fn result_of(&mut self, fr: &mut Frame, r: Handle<Expression>) -> Result<Handle<Expression>> {
        let e = &fr.src.expressions[r];
        ensure!(
            matches!(e, Expression::AtomicResult { .. } | Expression::WorkGroupUniformLoadResult { .. }),
            "a statement result that is not one"
        );
        ensure!(fr.exprs[r.index()].is_none(), "a statement result made twice");
        let n = self.append(e.clone(), fr.src.expressions.get_span(r));
        fr.exprs[r.index()] = Some(n);
        Ok(n)
    }

    /// Copy `function`'s body here with `args` as its arguments; its result local, if any.
    fn inline(
        &mut self,
        function: Handle<Function>,
        args: Vec<Handle<Expression>>,
        ctx: &Ctx,
        out: &mut Block,
    ) -> Result<Inlined> {
        ensure!(self.depth < 64, "calls nested too deep");
        let callee = &self.module.functions[function];
        ensure!(args.len() == callee.arguments.len(), "argument count");
        let name = callee
            .name
            .clone()
            .unwrap_or_else(|| format!("f{}", function.index()));
        self.flush(out);
        let mut fr = Frame::new(callee, Some(args));
        let mut init = Block::new();
        for (h, l) in callee.local_variables.iter() {
            let first = l
                .init
                .map(|i| self.copy_tree_into(callee, i, None))
                .transpose()?;
            let n = self.out.local_variables.append(
                LocalVariable {
                    name: l.name.clone(),
                    ty: l.ty,
                    init: first,
                },
                callee.local_variables.get_span(h),
            );
            fr.locals.push(n);
            if ctx.in_loop {
                // A real call would start its locals over each time round the loop.
                let v = match l.init {
                    Some(i) => self.copy_tree_into(callee, i, Some(&mut init))?,
                    None => self.append(Expression::ZeroValue(l.ty), Span::UNDEFINED),
                };
                let p = self.local(n);
                self.push(
                    &mut init,
                    Statement::Store {
                        pointer: p,
                        value: v,
                    },
                    Span::UNDEFINED,
                );
            }
        }
        // A body whose only return is its last statement needs no result local.
        let direct = matches!(callee.body.last(), Some(Statement::Return { value: Some(_) }))
            && callee.body.iter().filter(|s| contains_return(s)).count() == 1;
        let value = match &callee.result {
            Some(r) if !direct => Some(self.new_local(format!("{name}_result"), r.ty)),
            _ => None,
        };
        fr.ret = Some(Returns {
            value,
            direct: None,
            flag: None,
            name,
        });
        let mut body = Block::new();
        self.depth += 1;
        let inner = Ctx {
            tail: true,
            breakable: 0,
            in_loop: ctx.in_loop,
        };
        let done = self.statements(&mut fr, &callee.body, &inner, &mut body);
        self.depth -= 1;
        done.with_context(|| format!("inlining {}", fr.ret.as_ref().map_or("?", |r| &r.name)))?;
        self.flush(&mut body);
        if ctx.in_loop {
            if let Some(flag) = fr.ret.as_ref().and_then(|r| r.flag) {
                let p = self.local(flag);
                let f = self.append(
                    Expression::Literal(naga::Literal::Bool(false)),
                    Span::UNDEFINED,
                );
                self.push(
                    &mut init,
                    Statement::Store {
                        pointer: p,
                        value: f,
                    },
                    Span::UNDEFINED,
                );
            }
        }
        self.flush(&mut init);
        out.extend_block(init);
        out.extend_block(body);
        self.report.inlined += 1;
        Ok(match (value, fr.ret.and_then(|r| r.direct)) {
            (Some(slot), _) => Inlined::Local(slot),
            (None, Some(v)) => Inlined::Value(v),
            (None, None) if callee.result.is_none() => Inlined::Void,
            (None, None) => bail!("a direct result never returned"),
        })
    }
}

/// Every path through `block` ends in a `return` (it never falls through, and never leaves
/// by a `break` or `continue`).
fn ends_returning(block: &Block) -> bool {
    match block.last() {
        Some(Statement::Return { .. }) => true,
        Some(Statement::Block(b)) => ends_returning(b),
        Some(Statement::If { accept, reject, .. }) => ends_returning(accept) && ends_returning(reject),
        _ => false,
    }
}

fn contains_return(s: &Statement) -> bool {
    match s {
        Statement::Return { .. } => true,
        Statement::Block(b) => contains_return_block(b),
        Statement::If { accept, reject, .. } => {
            contains_return_block(accept) || contains_return_block(reject)
        }
        Statement::Switch { cases, .. } => cases.iter().any(|c| contains_return_block(&c.body)),
        Statement::Loop {
            body, continuing, ..
        } => contains_return_block(body) || contains_return_block(continuing),
        _ => false,
    }
}
fn contains_return_block(b: &Block) -> bool {
    b.iter().any(contains_return)
}

/// Every expression operand of `e`.
fn operands(e: &Expression, f: &mut dyn FnMut(Handle<Expression>)) {
    let _ = map_operands(e, &mut |h| {
        f(h);
        Ok(h)
    });
}

/// `e` with each expression operand replaced by `f(operand)`. Statement results and the
/// kinds the inliner does not handle are errors.
fn map_operands(
    e: &Expression,
    f: &mut dyn FnMut(Handle<Expression>) -> Result<Handle<Expression>>,
) -> Result<Expression> {
    use Expression as E;
    let mut o = |h: Option<Handle<Expression>>| h.map(&mut *f).transpose();
    Ok(match *e {
        E::Literal(_)
        | E::Constant(_)
        | E::Override(_)
        | E::ZeroValue(_)
        | E::FunctionArgument(_)
        | E::GlobalVariable(_)
        | E::LocalVariable(_) => e.clone(),
        E::Compose { ty, ref components } => E::Compose {
            ty,
            components: components
                .iter()
                .map(|&c| o(Some(c)).map(Option::unwrap))
                .collect::<Result<_>>()?,
        },
        E::Access { base, index } => E::Access {
            base: o(Some(base))?.unwrap(),
            index: o(Some(index))?.unwrap(),
        },
        E::AccessIndex { base, index } => E::AccessIndex {
            base: o(Some(base))?.unwrap(),
            index,
        },
        E::Splat { size, value } => E::Splat {
            size,
            value: o(Some(value))?.unwrap(),
        },
        E::Swizzle {
            size,
            vector,
            pattern,
        } => E::Swizzle {
            size,
            vector: o(Some(vector))?.unwrap(),
            pattern,
        },
        E::Load { pointer } => E::Load {
            pointer: o(Some(pointer))?.unwrap(),
        },
        E::ImageSample {
            image,
            sampler,
            gather,
            coordinate,
            array_index,
            offset,
            level,
            depth_ref,
            clamp_to_edge,
        } => E::ImageSample {
            image: o(Some(image))?.unwrap(),
            sampler: o(Some(sampler))?.unwrap(),
            gather,
            coordinate: o(Some(coordinate))?.unwrap(),
            array_index: o(array_index)?,
            offset: o(offset)?,
            level: match level {
                naga::SampleLevel::Auto => naga::SampleLevel::Auto,
                naga::SampleLevel::Zero => naga::SampleLevel::Zero,
                naga::SampleLevel::Exact(h) => naga::SampleLevel::Exact(o(Some(h))?.unwrap()),
                naga::SampleLevel::Bias(h) => naga::SampleLevel::Bias(o(Some(h))?.unwrap()),
                naga::SampleLevel::Gradient { x, y } => naga::SampleLevel::Gradient {
                    x: o(Some(x))?.unwrap(),
                    y: o(Some(y))?.unwrap(),
                },
            },
            depth_ref: o(depth_ref)?,
            clamp_to_edge,
        },
        E::ImageLoad {
            image,
            coordinate,
            array_index,
            sample,
            level,
        } => E::ImageLoad {
            image: o(Some(image))?.unwrap(),
            coordinate: o(Some(coordinate))?.unwrap(),
            array_index: o(array_index)?,
            sample: o(sample)?,
            level: o(level)?,
        },
        E::ImageQuery { image, query } => E::ImageQuery {
            image: o(Some(image))?.unwrap(),
            query: match query {
                naga::ImageQuery::Size { level } => naga::ImageQuery::Size { level: o(level)? },
                q => q,
            },
        },
        E::Unary { op, expr } => E::Unary {
            op,
            expr: o(Some(expr))?.unwrap(),
        },
        E::Binary { op, left, right } => E::Binary {
            op,
            left: o(Some(left))?.unwrap(),
            right: o(Some(right))?.unwrap(),
        },
        E::Select {
            condition,
            accept,
            reject,
        } => E::Select {
            condition: o(Some(condition))?.unwrap(),
            accept: o(Some(accept))?.unwrap(),
            reject: o(Some(reject))?.unwrap(),
        },
        E::Derivative { axis, ctrl, expr } => E::Derivative {
            axis,
            ctrl,
            expr: o(Some(expr))?.unwrap(),
        },
        E::Relational { fun, argument } => E::Relational {
            fun,
            argument: o(Some(argument))?.unwrap(),
        },
        E::Math {
            fun,
            arg,
            arg1,
            arg2,
            arg3,
        } => E::Math {
            fun,
            arg: o(Some(arg))?.unwrap(),
            arg1: o(arg1)?,
            arg2: o(arg2)?,
            arg3: o(arg3)?,
        },
        E::As {
            expr,
            kind,
            convert,
        } => E::As {
            expr: o(Some(expr))?.unwrap(),
            kind,
            convert,
        },
        E::ArrayLength(h) => E::ArrayLength(o(Some(h))?.unwrap()),
        ref other => bail!("unsupported expression {other:?}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::shader::{ALL, Shader};

    fn parse(source: &str) -> Module {
        naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)))
    }

    fn calls(block: &Block) -> Vec<Handle<Function>> {
        let mut out = Vec::new();
        callees(block, &mut out);
        out
    }

    /// CORE-3070: a compute pass's atomics, barriers and uniform loads inside an inlined
    /// call come through as statements of the entry point, each with its own result.
    #[test]
    fn atomics_barriers_and_uniform_loads_inline() {
        let module = parse(
            "struct L { n: atomic<u32>, m: atomic<i32> }\n\
             @group(0) @binding(0) var<storage, read_write> list: L;\n\
             var<workgroup> shared_n: u32;\n\
             fn take(k: u32) -> u32 {\n\
                 let a = atomicAdd(&list.n, k);\n\
                 let b = atomicCompareExchangeWeak(&list.m, 0, 1);\n\
                 storageBarrier();\n\
                 if (b.exchanged) { return a; }\n\
                 return a + 1u;\n\
             }\n\
             @compute @workgroup_size(8)\n\
             fn main(@builtin(local_invocation_index) li: u32) {\n\
                 if (li == 0u) { shared_n = take(2u); }\n\
                 let n = workgroupUniformLoad(&shared_n);\n\
                 atomicStore(&list.n, take(n));\n\
             }\n",
        );
        let (out, _, report) = inline_calls(&module, &[]).expect("inlines and validates");
        assert_eq!((report.inlined, report.functions), (2, 0));
        fn count(block: &Block, n: &mut [usize; 3]) {
            for s in block.iter() {
                match s {
                    Statement::Atomic { .. } => n[0] += 1,
                    Statement::ControlBarrier(_) | Statement::MemoryBarrier(_) => n[1] += 1,
                    Statement::WorkGroupUniformLoad { .. } => n[2] += 1,
                    Statement::Block(b) => count(b, n),
                    Statement::If { accept, reject, .. } => {
                        count(accept, n);
                        count(reject, n);
                    }
                    Statement::Loop { body, continuing, .. } => {
                        count(body, n);
                        count(continuing, n);
                    }
                    _ => {}
                }
            }
        }
        let mut n = [0; 3];
        count(&out.entry_points[0].function.body, &mut n);
        // Two copies of take's two atomics (naga's atomicStore is a plain Store); two copies of
        // its barrier; the entry's own uniform load.
        assert_eq!(n, [4, 2, 1]);
    }

    #[test]
    fn every_fragment_shader_inlines_and_validates() {
        for keep in [
            &[][..],
            &[
                "glyphFrontAt",
                "glyphCapAt",
                "vineDraw",
                "shadeFront",
                "shadeTop",
            ][..],
        ] {
            for shader in ALL
                .into_iter()
                .filter(|s| s.stage() == naga::ShaderStage::Fragment)
            {
                let module = parse(shader.runtime_source());
                let (out, _, report) = inline_calls(&module, keep)
                    .unwrap_or_else(|e| panic!("{} keep {keep:?}: {e:#}", shader.name()));
                for (_, f) in out.functions.iter() {
                    assert!(
                        keep.contains(&f.name.as_deref().unwrap_or("")),
                        "{}: {:?} left",
                        shader.name(),
                        f.name
                    );
                }
                let left = calls(&out.entry_points[0].function.body);
                assert!(
                    left.iter()
                        .all(|h| keep.contains(&out.functions[*h].name.as_deref().unwrap()))
                );
                eprintln!("{} keep {}: {report:?}", shader.name(), keep.len());
            }
        }
        let _ = Shader::Voxel;
    }
}
