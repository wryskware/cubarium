//! WARDIAN-FLOOD, independent pass: **no kernel writes a u64 subtraction floored at zero
//! itself.** On wardian's RTX 3070 (NVIDIA 615.78.08) every form a compiler can read as one
//! saturating u64 subtraction came out wrong: `a - min(a, b)` (`min64` or the builtin, directly,
//! through a `let`, or through a `var` that holds the min), `a - b` under a guard comparing `a`
//! and `b` (`if b < a { d = a - b }`), the same inside a `select`, and `a - t` where `t` is a
//! `var` set to the smaller of two values by an `if` on `a` (add_col's old
//! `var t = room; if left < room { t = left } left = left - t`). The fix routes every such
//! subtraction through `sub_floor64` (u32 halves). This walks the water's whole WGSL module as
//! naga reads it and names every u64 subtraction outside the u64 helpers (`int64.wgsl`, held
//! against the CPU on the device by `tests/gpu_int64.rs`) that has one of those shapes, so a
//! site the fix missed, or one written later, fails here without a GPU.
//!
//! It is a shape check, not a proof: a floored subtraction spelt some other way (a min computed
//! in another function and passed in, a guard two `if`s away from the store) is not seen. Plain
//! `a - b` (no floor) reads true on the 3070 and is not flagged.

use naga::{BinaryOperator, Block, Expression, Handle, MathFunction, Module, Scalar, ScalarKind, Statement, TypeInner};
use std::collections::HashSet;

/// An operand with its casts stripped and a `var`'s loads named by the variable, so the guard
/// `if depth_u > u64(retain_u)` and the subtraction `depth_u - u64(retain_u)` compare equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Var(usize),
    Arg(u32),
    Global(usize),
    Expr(usize),
}

struct Fun<'a> {
    src: &'a str,
    module: &'a Module,
    f: &'a naga::Function,
    info: &'a naga::valid::FunctionInfo,
}

fn strip(f: &naga::Function, mut e: Handle<Expression>) -> Handle<Expression> {
    while let Expression::As { expr, .. } = f.expressions[e] {
        e = expr;
    }
    e
}

impl Fun<'_> {
    /// The source line an expression comes from, for the failure message.
    fn at(&self, e: Handle<Expression>) -> String {
        let span = self.f.expressions.get_span(e);
        if !span.is_defined() {
            return format!("expression {}", e.index());
        }
        let l = span.location(self.src).line_number as usize;
        format!("`{}`", self.src.lines().nth(l.saturating_sub(1)).unwrap_or("").trim())
    }

    fn key(&self, e: Handle<Expression>) -> Key {
        let e = strip(self.f, e);
        match self.f.expressions[e] {
            Expression::Load { pointer } => match self.f.expressions[pointer] {
                Expression::LocalVariable(v) => Key::Var(v.index()),
                Expression::GlobalVariable(g) => Key::Global(g.index()),
                _ => Key::Expr(e.index()),
            },
            Expression::FunctionArgument(i) => Key::Arg(i),
            _ => Key::Expr(e.index()),
        }
    }

    fn is_u64(&self, e: Handle<Expression>) -> bool {
        matches!(
            self.info[e].ty.inner_with(&self.module.types),
            TypeInner::Scalar(Scalar { kind: ScalarKind::Uint, width: 8 })
        )
    }

    /// `min64(..)` or the builtin `min(..)`, casts stripped.
    fn is_min_call(&self, e: Handle<Expression>) -> bool {
        match self.f.expressions[strip(self.f, e)] {
            Expression::Math { fun: MathFunction::Min, .. } => true,
            Expression::CallResult(h) => self.module.functions[h].name.as_deref() == Some("min64"),
            _ => false,
        }
    }

    /// The comparison's two sides as keys, if `c` is `<`, `<=`, `>` or `>=`.
    fn compared(&self, c: Handle<Expression>) -> Option<(Key, Key)> {
        match self.f.expressions[c] {
            Expression::Binary { op, left, right }
                if matches!(
                    op,
                    BinaryOperator::Less | BinaryOperator::LessEqual | BinaryOperator::Greater | BinaryOperator::GreaterEqual
                ) =>
            {
                Some((self.key(left), self.key(right)))
            }
            _ => None,
        }
    }

    fn compares_pair(&self, c: Handle<Expression>, a: &Key, b: &Key) -> bool {
        self.compared(c).is_some_and(|(l, r)| (&l == a && &r == b) || (&l == b && &r == a))
    }
}

/// Every u64 subtraction (with the `if` conditions it is evaluated under) and every store into a
/// local variable (with the same), in one walk of the function's body.
#[derive(Default)]
struct Walk {
    subs: Vec<(Handle<Expression>, Vec<Handle<Expression>>)>,
    stores: Vec<(usize, Handle<Expression>, Vec<Handle<Expression>>)>,
}

fn walk(fun: &Fun<'_>, block: &Block, conds: &mut Vec<Handle<Expression>>, out: &mut Walk) {
    for st in block.iter() {
        match st {
            Statement::Emit(range) => {
                for e in range.clone() {
                    if let Expression::Binary { op: BinaryOperator::Subtract, .. } = fun.f.expressions[e] {
                        if fun.is_u64(e) {
                            out.subs.push((e, conds.clone()));
                        }
                    }
                }
            }
            Statement::Store { pointer, value } => {
                if let Expression::LocalVariable(v) = fun.f.expressions[*pointer] {
                    out.stores.push((v.index(), *value, conds.clone()));
                }
            }
            Statement::If { condition, accept, reject } => {
                conds.push(*condition);
                walk(fun, accept, conds, out);
                walk(fun, reject, conds, out);
                conds.pop();
            }
            Statement::Block(b) => walk(fun, b, conds, out),
            Statement::Loop { body, continuing, .. } => {
                walk(fun, body, conds, out);
                walk(fun, continuing, conds, out);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    walk(fun, &case.body, conds, out);
                }
            }
            _ => {}
        }
    }
}

/// The floored-subtraction shapes in one function, as `name: why` lines.
fn floored_sites(fun: &Fun<'_>, name: &str) -> Vec<String> {
    let mut w = Walk::default();
    walk(fun, &fun.f.body, &mut Vec::new(), &mut w);
    let mut inits: Vec<(usize, Handle<Expression>)> = Vec::new();
    for (h, v) in fun.f.local_variables.iter() {
        if let Some(init) = v.init {
            inits.push((h.index(), init));
        }
    }
    let var_of = |e: Handle<Expression>| match fun.f.expressions[strip(fun.f, e)] {
        Expression::Load { pointer } => match fun.f.expressions[pointer] {
            Expression::LocalVariable(v) => Some(v.index()),
            _ => None,
        },
        _ => None,
    };
    let var_name = |v: usize| {
        fun.f.local_variables.iter().nth(v).and_then(|(_, l)| l.name.clone()).unwrap_or_else(|| format!("var#{v}"))
    };
    let mut out = Vec::new();
    for (e, conds) in &w.subs {
        let Expression::Binary { left: a, right: b, .. } = fun.f.expressions[*e] else { unreachable!() };
        let (ka, kb) = (fun.key(a), fun.key(b));
        let line = format!("{name}: {}", fun.at(*e));
        if fun.is_min_call(b) {
            out.push(format!("{line}: `a - min(..)`"));
            continue;
        }
        if let Some(v) = var_of(b) {
            let stored = inits.iter().filter(|(x, _)| *x == v).map(|(_, val)| (*val, Vec::new()));
            let stored: Vec<_> = stored.chain(w.stores.iter().filter(|(x, ..)| *x == v).map(|(_, val, c)| (*val, c.clone()))).collect();
            if stored.iter().any(|(val, _)| fun.is_min_call(*val)) {
                out.push(format!("{line}: `a - {}` where `{}` holds a min", var_name(v), var_name(v)));
                continue;
            }
            let min_by_if = stored.iter().any(|(_, cs)| {
                cs.iter().any(|&c| fun.compared(c).is_some_and(|(l, r)| l == ka || r == ka))
            });
            if min_by_if {
                out.push(format!("{line}: `a - {}` where `{}` is set under an `if` on `a`", var_name(v), var_name(v)));
                continue;
            }
        }
        if conds.iter().any(|&c| fun.compares_pair(c, &ka, &kb)) {
            out.push(format!("{line}: `a - b` under a guard comparing `a` and `b`"));
        }
    }
    // `select(.., a - b, cond on a and b)`.
    for (_, ex) in fun.f.expressions.iter() {
        if let Expression::Select { condition, accept, reject } = *ex {
            for arm in [accept, reject] {
                let arm = strip(fun.f, arm);
                if let Expression::Binary { op: BinaryOperator::Subtract, left, right } = fun.f.expressions[arm] {
                    if fun.is_u64(arm) && fun.compares_pair(condition, &fun.key(left), &fun.key(right)) {
                        out.push(format!("{name}: {}: `select` of `a - b` on a comparison of `a` and `b`", fun.at(arm)));
                    }
                }
            }
        }
    }
    out
}

fn validated(src: &str) -> (Module, naga::valid::ModuleInfo) {
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::SHADER_INT64)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    (module, info)
}

/// Every flagged site in a module, functions in `skip` left out.
fn sites(src: &str, skip: &HashSet<String>) -> Vec<String> {
    let (module, info) = validated(src);
    let mut out = Vec::new();
    for (h, f) in module.functions.iter() {
        let name = f.name.clone().unwrap_or_default();
        if skip.contains(&name) {
            continue;
        }
        out.extend(floored_sites(&Fun { src, module: &module, f, info: &info[h] }, &name));
    }
    for (i, ep) in module.entry_points.iter().enumerate() {
        out.extend(floored_sites(&Fun { src, module: &module, f: &ep.function, info: info.get_entry_point(i) }, &ep.name));
    }
    out
}

/// The shapes the 3070 miscompiles, each in a function of its own (wrapped in the u64 helpers),
/// and the plain and helper forms that must not be flagged.
const SHAPES: &str = r#"
fn via_min64(a: u64, b: u64) -> u64 { return a - min64(a, b); }
fn via_builtin_min(a: u64, b: u64) -> u64 { return a - min(b, a); }
fn via_let(a: u64, b: u64) -> u64 { let t = min64(a, b); return a - t; }
fn via_var(a: u64, b: u64) -> u64 { var t = min64(b, a); var x = a; x = x - t; return x; }
fn via_guard(a: u64, b: u64) -> u64 { var d = 0lu; if b < a { d = a - b; } return d; }
fn via_guard_cast(a: u64, b: u32) -> u64 { var d = 0lu; if a > u64(b) { d = a - u64(b); } return d; }
fn via_select(a: u64, b: u64) -> u64 { return select(0lu, a - b, a > b); }
fn via_if_min(a: u64, room: u32) -> u64 { var left = a; var t = room; if left < u64(room) { t = u32(left); } left = left - u64(t); return left; }
fn plain(a: u64, b: u64) -> u64 { return a - b; }
fn helper(a: u64, b: u64) -> u64 { return sub_floor64(a, b); }
fn other_guard(a: u64, b: u64, c: u64) -> u64 { var d = 0lu; if c < a { d = a - b; } return d; }
"#;

const FLOORED: [&str; 8] =
    ["via_min64", "via_builtin_min", "via_let", "via_var", "via_guard", "via_guard_cast", "via_select", "via_if_min"];

fn helper_names() -> HashSet<String> {
    let (module, _) = validated(cubarium_water_gpu::int64_source());
    module.functions.iter().filter_map(|(_, f)| f.name.clone()).collect()
}

#[test]
fn the_check_sees_each_shape_the_3070_miscompiles_and_nothing_else() {
    let src = format!("{}\n{SHAPES}", cubarium_water_gpu::int64_source());
    let found = sites(&src, &helper_names());
    for f in FLOORED {
        assert!(found.iter().any(|s| s.starts_with(&format!("{f}:"))), "the {f} shape is not seen; found {found:#?}");
    }
    for f in ["plain", "helper", "other_guard"] {
        assert!(!found.iter().any(|s| s.starts_with(&format!("{f}:"))), "{f} is flagged and is no floored subtraction: {found:#?}");
    }
}

#[test]
fn no_kernel_floors_a_u64_subtraction_itself() {
    let helpers = helper_names();
    assert!(helpers.contains("sub_floor64"), "fixture: int64.wgsl defines sub_floor64");
    let found = sites(&cubarium_water_gpu::shader_source(), &helpers);
    assert!(
        found.is_empty(),
        "u64 subtractions floored at zero outside sub_floor64 (the RTX 3070 miscompiles these):\n{}",
        found.join("\n")
    );
}
