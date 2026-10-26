//! SHADER-INLINE: the inlined module computes what the original does. A small naga IR
//! interpreter (scalars, vectors, arrays, structs, function-space pointers; the statements a
//! shader body uses) runs a function `run(n)` of the original module, calls and all, and the
//! same function of [`inline_calls`]'s result (kept on the keep list so it survives as a
//! function, with its callees inlined), over a range of `n`, and compares the results bit
//! for bit. The GPU side of the same check (wgpu compute, WGSL vs inlined naga) is in
//! `inline_gpu_tests`.
#![forbid(unsafe_code)]

use super::inline::inline_calls;
use naga::{Block, Expression, Function, Handle, Module, Statement};

#[derive(Clone, Debug, PartialEq)]
enum V {
    I(i32),
    U(u32),
    F(u32), // f32 bits, so results compare bit for bit
    B(bool),
    C(Vec<V>),
    P(usize, Vec<usize>),
}
impl V {
    fn i(&self) -> i32 {
        match *self {
            V::I(v) => v,
            V::U(v) => v as i32,
            ref v => panic!("not an integer: {v:?}"),
        }
    }
    fn f(&self) -> f32 {
        match *self {
            V::F(v) => f32::from_bits(v),
            ref v => panic!("not a float: {v:?}"),
        }
    }
    fn b(&self) -> bool {
        match *self {
            V::B(v) => v,
            ref v => panic!("not a bool: {v:?}"),
        }
    }
}

enum Flow {
    Normal,
    Break,
    Continue,
    Return(Option<V>),
}

struct Machine<'m> {
    module: &'m Module,
    memory: Vec<V>,
    steps: usize,
}

impl Machine<'_> {
    fn zero(&self, ty: Handle<naga::Type>) -> V {
        use naga::TypeInner as T;
        match self.module.types[ty].inner {
            T::Scalar(s) => scalar_zero(s),
            T::Vector { size, scalar } => V::C(vec![scalar_zero(scalar); size as usize]),
            T::Array {
                base,
                size: naga::ArraySize::Constant(n),
                ..
            } => V::C(vec![self.zero(base); n.get() as usize]),
            T::Struct { ref members, .. } => {
                V::C(members.iter().map(|m| self.zero(m.ty)).collect())
            }
            ref other => panic!("no zero for {other:?}"),
        }
    }

    fn read(&self, slot: usize, path: &[usize]) -> V {
        let mut v = &self.memory[slot];
        for &i in path {
            let V::C(items) = v else {
                panic!("path into a scalar")
            };
            v = &items[i];
        }
        v.clone()
    }

    fn write(&mut self, slot: usize, path: &[usize], value: V) {
        let mut v = &mut self.memory[slot];
        for &i in path {
            let V::C(items) = v else {
                panic!("path into a scalar")
            };
            v = &mut items[i];
        }
        *v = value;
    }

    fn call(&mut self, f: &Function, args: Vec<V>) -> Option<V> {
        let base = self.memory.len();
        let mut frame = FrameState {
            f,
            args,
            base,
            vals: vec![None; f.expressions.len()],
        };
        for (_, l) in f.local_variables.iter() {
            let v = match l.init {
                Some(i) => self.eval(&mut frame, i),
                None => self.zero(l.ty),
            };
            self.memory.push(v);
        }
        let flow = self.block(&mut frame, &f.body);
        self.memory.truncate(base);
        match flow {
            Flow::Return(v) => v,
            Flow::Normal => None,
            _ => panic!("break or continue out of a function"),
        }
    }

    fn value(&mut self, fr: &mut FrameState, h: Handle<Expression>) -> V {
        match &fr.vals[h.index()] {
            Some(v) => v.clone(),
            None => {
                assert!(
                    fr.f.expressions[h].needs_pre_emit() || is_const(&fr.f.expressions[h]),
                    "used before emit: {:?}",
                    fr.f.expressions[h]
                );
                self.eval(fr, h)
            }
        }
    }

    fn eval(&mut self, fr: &mut FrameState, h: Handle<Expression>) -> V {
        use naga::BinaryOperator as B;
        use naga::UnaryOperator as U;
        match fr.f.expressions[h] {
            Expression::Literal(l) => match l {
                naga::Literal::I32(v) => V::I(v),
                naga::Literal::U32(v) => V::U(v),
                naga::Literal::F32(v) => V::F(v.to_bits()),
                naga::Literal::Bool(v) => V::B(v),
                other => panic!("literal {other:?}"),
            },
            Expression::ZeroValue(ty) => self.zero(ty),
            Expression::Compose { ref components, .. } => V::C(
                components
                    .clone()
                    .into_iter()
                    .map(|c| self.value(fr, c))
                    .collect(),
            ),
            Expression::Splat { size, value } => V::C(vec![self.value(fr, value); size as usize]),
            Expression::FunctionArgument(i) => fr.args[i as usize].clone(),
            Expression::LocalVariable(l) => V::P(fr.base + l.index(), Vec::new()),
            Expression::Load { pointer } => match self.value(fr, pointer) {
                V::P(slot, path) => self.read(slot, &path),
                v => panic!("load from {v:?}"),
            },
            Expression::Access { base, index } => {
                let i = self.value(fr, index).i() as usize;
                index_into(self.value(fr, base), i)
            }
            Expression::AccessIndex { base, index } => {
                index_into(self.value(fr, base), index as usize)
            }
            Expression::Unary { op, expr } => match (op, self.value(fr, expr)) {
                (U::Negate, V::I(v)) => V::I(v.wrapping_neg()),
                (U::Negate, V::F(v)) => V::F((-f32::from_bits(v)).to_bits()),
                (U::LogicalNot, V::B(v)) => V::B(!v),
                (U::BitwiseNot, V::I(v)) => V::I(!v),
                (op, v) => panic!("{op:?} {v:?}"),
            },
            Expression::Binary { op, left, right } => {
                let (l, r) = (self.value(fr, left), self.value(fr, right));
                match (&l, &r) {
                    (V::I(a), V::I(b)) => {
                        let (a, b) = (*a, *b);
                        match op {
                            B::Add => V::I(a.wrapping_add(b)),
                            B::Subtract => V::I(a.wrapping_sub(b)),
                            B::Multiply => V::I(a.wrapping_mul(b)),
                            B::Divide => V::I(if b == 0 { a } else { a.wrapping_div(b) }),
                            B::Modulo => V::I(if b == 0 { 0 } else { a.wrapping_rem(b) }),
                            B::And => V::I(a & b),
                            B::InclusiveOr => V::I(a | b),
                            B::ExclusiveOr => V::I(a ^ b),
                            B::Equal => V::B(a == b),
                            B::NotEqual => V::B(a != b),
                            B::Less => V::B(a < b),
                            B::LessEqual => V::B(a <= b),
                            B::Greater => V::B(a > b),
                            B::GreaterEqual => V::B(a >= b),
                            op => panic!("i32 {op:?}"),
                        }
                    }
                    (V::F(_), V::F(_)) => {
                        let (a, b) = (l.f(), r.f());
                        let f = |x: f32| V::F(x.to_bits());
                        match op {
                            B::Add => f(a + b),
                            B::Subtract => f(a - b),
                            B::Multiply => f(a * b),
                            B::Divide => f(a / b),
                            B::Less => V::B(a < b),
                            B::Greater => V::B(a > b),
                            B::Equal => V::B(a == b),
                            op => panic!("f32 {op:?}"),
                        }
                    }
                    (V::B(a), V::B(b)) => match op {
                        B::LogicalAnd | B::And => V::B(*a && *b),
                        B::LogicalOr | B::InclusiveOr => V::B(*a || *b),
                        B::Equal => V::B(a == b),
                        B::NotEqual => V::B(a != b),
                        op => panic!("bool {op:?}"),
                    },
                    _ => panic!("{op:?} on {l:?}, {r:?}"),
                }
            }
            Expression::Select {
                condition,
                accept,
                reject,
            } => {
                if self.value(fr, condition).b() {
                    self.value(fr, accept)
                } else {
                    self.value(fr, reject)
                }
            }
            Expression::As {
                expr,
                kind,
                convert: Some(_),
            } => match (self.value(fr, expr), kind) {
                (V::I(v), naga::ScalarKind::Float) => V::F((v as f32).to_bits()),
                (V::F(v), naga::ScalarKind::Sint) => V::I(f32::from_bits(v) as i32),
                (V::I(v), naga::ScalarKind::Sint) => V::I(v),
                (v, k) => panic!("{v:?} as {k:?}"),
            },
            Expression::CallResult(_) => fr.vals[h.index()]
                .clone()
                .expect("call result before its call"),
            ref other => panic!("interpreter: {other:?}"),
        }
    }

    fn block(&mut self, fr: &mut FrameState, b: &Block) -> Flow {
        for s in b.iter() {
            self.steps += 1;
            assert!(self.steps < 1_000_000, "runaway");
            match self.statement(fr, s) {
                Flow::Normal => {}
                other => return other,
            }
        }
        Flow::Normal
    }

    fn statement(&mut self, fr: &mut FrameState, s: &Statement) -> Flow {
        match *s {
            Statement::Emit(ref range) => {
                for h in range.clone() {
                    let v = self.eval(fr, h);
                    fr.vals[h.index()] = Some(v);
                }
                Flow::Normal
            }
            Statement::Block(ref b) => self.block(fr, b),
            Statement::If {
                condition,
                ref accept,
                ref reject,
            } => {
                if self.value(fr, condition).b() {
                    self.block(fr, accept)
                } else {
                    self.block(fr, reject)
                }
            }
            Statement::Switch {
                selector,
                ref cases,
            } => {
                let x = self.value(fr, selector).i();
                let start = cases
                    .iter()
                    .position(|c| match c.value {
                        naga::SwitchValue::I32(v) => v == x,
                        naga::SwitchValue::U32(v) => v as i32 == x,
                        naga::SwitchValue::Default => false,
                    })
                    .or_else(|| {
                        cases
                            .iter()
                            .position(|c| c.value == naga::SwitchValue::Default)
                    })
                    .expect("a default case");
                for c in &cases[start..] {
                    match self.block(fr, &c.body) {
                        Flow::Normal if c.fall_through => continue,
                        Flow::Normal | Flow::Break => return Flow::Normal,
                        other => return other,
                    }
                }
                Flow::Normal
            }
            Statement::Loop {
                ref body,
                ref continuing,
                break_if,
            } => loop {
                match self.block(fr, body) {
                    Flow::Break => return Flow::Normal,
                    Flow::Return(v) => return Flow::Return(v),
                    Flow::Normal | Flow::Continue => {}
                }
                match self.block(fr, continuing) {
                    Flow::Normal => {}
                    _ => panic!("control flow out of a continuing block"),
                }
                if let Some(c) = break_if {
                    if self.value(fr, c).b() {
                        return Flow::Normal;
                    }
                }
            },
            Statement::Break => Flow::Break,
            Statement::Continue => Flow::Continue,
            Statement::Return { value } => Flow::Return(value.map(|v| self.value(fr, v))),
            Statement::Store { pointer, value } => {
                let V::P(slot, path) = self.value(fr, pointer) else {
                    panic!("store through a non-pointer")
                };
                let v = self.value(fr, value);
                self.write(slot, &path, v);
                Flow::Normal
            }
            Statement::Call {
                function,
                ref arguments,
                result,
            } => {
                let args = arguments.iter().map(|&a| self.value(fr, a)).collect();
                let module = self.module;
                let r = self.call(&module.functions[function], args);
                if let Some(h) = result {
                    fr.vals[h.index()] = r;
                }
                Flow::Normal
            }
            ref other => panic!("interpreter: {other:?}"),
        }
    }
}

struct FrameState<'f> {
    f: &'f Function,
    args: Vec<V>,
    base: usize,
    vals: Vec<Option<V>>,
}

fn is_const(e: &Expression) -> bool {
    matches!(e, Expression::Compose { .. } | Expression::Splat { .. })
}

fn scalar_zero(s: naga::Scalar) -> V {
    match s.kind {
        naga::ScalarKind::Sint => V::I(0),
        naga::ScalarKind::Uint => V::U(0),
        naga::ScalarKind::Float => V::F(0),
        naga::ScalarKind::Bool => V::B(false),
        k => panic!("{k:?}"),
    }
}

fn index_into(base: V, i: usize) -> V {
    match base {
        V::P(slot, mut path) => {
            path.push(i);
            V::P(slot, path)
        }
        V::C(items) => items[i].clone(),
        v => panic!("index into {v:?}"),
    }
}

/// `run(n)` of `module` on the interpreter, for a `run` returning `i32`.
pub(super) fn run_i32(module: &Module, n: i32) -> i32 {
    match run(module, n) {
        Some(V::I(v)) => v,
        other => panic!("run({n}) gave {other:?}"),
    }
}

fn run(module: &Module, n: i32) -> Option<V> {
    let (_, f) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("run"))
        .expect("a function run");
    Machine {
        module,
        memory: Vec::new(),
        steps: 0,
    }
    .call(f, vec![V::I(n)])
}

fn calls_in(block: &Block, names: &mut Vec<String>, module: &Module) {
    for s in block.iter() {
        match s {
            Statement::Call { function, .. } => {
                names.push(module.functions[*function].name.clone().unwrap_or_default())
            }
            Statement::Block(b) => calls_in(b, names, module),
            Statement::If { accept, reject, .. } => {
                calls_in(accept, names, module);
                calls_in(reject, names, module);
            }
            Statement::Switch { cases, .. } => {
                cases.iter().for_each(|c| calls_in(&c.body, names, module))
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                calls_in(body, names, module);
                calls_in(continuing, names, module);
            }
            _ => {}
        }
    }
}

/// `body` (WGSL functions including `fn run(n: i32) -> i32`) as a module with a fragment
/// entry point that calls `run`.
pub(super) fn module_with(body: &str) -> Module {
    let source = format!(
        "{body}\n@fragment fn main(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {{\n    return vec4<f32>(f32(run(i32(p.x))));\n}}\n"
    );
    naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)))
}

/// `run(n)` of the original and of the module inlined with `keep` (plus `run`) agree for
/// every `n` in `range`; the calls left in the inlined `run` are named.
fn same(body: &str, keep: &[&str], range: std::ops::Range<i32>) -> Vec<String> {
    let module = module_with(body);
    let mut list = keep.to_vec();
    list.push("run");
    let (inlined, _, _) = inline_calls(&module, &list).unwrap_or_else(|e| panic!("{e:#}"));
    for n in range {
        assert_eq!(run(&inlined, n), run(&module, n), "run({n})");
    }
    let (_, f) = inlined
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("run"))
        .unwrap();
    let mut names = Vec::new();
    calls_in(&f.body, &mut names, &inlined);
    names
}

pub(super) const EARLY_RETURN_IN_LOOP: &str = "
fn firstSquareOver(n: i32) -> i32 {
    var i = 0;
    loop {
        if i >= 10 { break; }
        if i * i > n { return i; }
        i += 1;
    }
    return -1;
}
fn nested(n: i32) -> i32 {
    var acc = 0;
    for (var a = 0; a < 4; a++) {
        for (var b = 0; b < 4; b++) {
            switch (a + b) {
                case 3: { if n == a * b { return 100 + a * 10 + b; } }
                case 5: { acc += 1; }
                default: {}
            }
        }
        if acc > n { return -acc; }
    }
    return acc + n;
}
fn run(n: i32) -> i32 {
    return firstSquareOver(n) * 1000 + nested(n);
}";

#[test]
fn an_early_return_inside_loops_and_a_switch() {
    let left = same(EARLY_RETURN_IN_LOOP, &[], -3..120);
    assert!(left.is_empty(), "{left:?}");
}

pub(super) const POINTER_ARGUMENTS: &str = "
fn bump(p: ptr<function, i32>, by: i32) {
    *p += by;
    if by > 3 { return; }
    *p *= 2;
}
fn setAt(a: ptr<function, array<i32, 4>>, i: i32, v: i32) {
    (*a)[i] = v;
}
fn run(n: i32) -> i32 {
    var x = n;
    bump(&x, n % 7);
    var a = array<i32, 4>(1, 2, 3, 4);
    setAt(&a, n & 3, x);
    bump(&a[(n + 1) & 3], 2);
    return a[0] + a[1] * 10 + a[2] * 100 + a[3] * 1000;
}";

#[test]
fn a_pointer_argument_reaches_the_callers_variable() {
    let left = same(POINTER_ARGUMENTS, &[], -20..40);
    assert!(left.is_empty(), "{left:?}");
}

pub(super) const NESTED_CALLS_IN_A_LOOP: &str = "
fn counter(x: i32) -> i32 {
    var c = 5;
    var z: i32;
    c += x;
    z += c;
    return c * 3 + z;
}
fn twice(x: i32) -> i32 {
    if x < 0 { return counter(-x); }
    return counter(x) + counter(x + 1);
}
fn run(n: i32) -> i32 {
    var s = 0;
    for (var i = 0; i < 4; i++) {
        s += twice(n - i);
    }
    let f = f32(s) * 0.5;
    return s + i32(f);
}";

#[test]
fn nested_calls_in_a_loop_start_their_locals_over() {
    let left = same(NESTED_CALLS_IN_A_LOOP, &[], -10..10);
    assert!(left.is_empty(), "{left:?}");
}

pub(super) const KEPT_FUNCTION: &str = "
fn helper(x: i32) -> i32 {
    if x > 2 { return x - leaf(x); }
    return leaf(x) * 2;
}
fn leaf(x: i32) -> i32 { return x * x; }
fn mid(x: i32) -> i32 { return helper(x) + helper(x + 1) + leaf(x); }
fn run(n: i32) -> i32 { return mid(n) + helper(n * 2); }";

#[test]
fn a_kept_function_stays_a_call_and_the_rest_inline() {
    let left = same(KEPT_FUNCTION, &["helper"], -8..8);
    assert_eq!(left, ["helper", "helper", "helper"]);
    // helper is still a function, with leaf inlined into it; leaf and mid are gone.
    let (inlined, _, _) = inline_calls(&module_with(KEPT_FUNCTION), &["helper", "run"]).unwrap();
    let mut names: Vec<_> = inlined
        .functions
        .iter()
        .filter_map(|(_, f)| f.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["helper", "run"]);
    let (_, helper) = inlined
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("helper"))
        .unwrap();
    let mut inner = Vec::new();
    calls_in(&helper.body, &mut inner, &inlined);
    assert!(inner.is_empty(), "{inner:?}");
}

#[test]
fn a_module_without_calls_comes_back_valid_and_the_unused_functions_go() {
    let module = module_with(
        "fn unused(x: i32) -> i32 { return x; }\nfn run(n: i32) -> i32 { return n + 1; }",
    );
    let (inlined, _, report) = inline_calls(&module, &[]).unwrap();
    assert_eq!(inlined.functions.len(), 0);
    assert_eq!(report.inlined, 1); // run, into the entry point
}

#[test]
fn an_unsupported_statement_is_refused() {
    // (Atomics were refused until CORE-3070; a subgroup operation still is.)
    let source = "
fn sum(x: u32) -> u32 { return subgroupAdd(x); }
@compute @workgroup_size(1) fn main() { let x = sum(1u); }";
    let module = naga::front::wgsl::parse_str(source).unwrap();
    assert!(inline_calls(&module, &[]).is_err());
}

pub(super) const SPECIALISED: &str = "
@id(0) override A: bool = false;
@id(1) override B: bool = true;
fn pick(n: i32) -> i32 {
    if A { if n > 3 { return n * 2; } }
    if !B { return -n; }
    var s = 0;
    for (var i = 0; i < 4; i++) {
        if A && i == n { return 100 + i; }
        s += i;
    }
    return s + n;
}
fn run(n: i32) -> i32 { return pick(n) + pick(n + 1); }";

/// Every `if` left in `block` (nested ones too) has a condition that is not a literal.
fn no_constant_ifs(block: &Block, f: &Function) -> bool {
    block.iter().all(|s| match s {
        Statement::If { condition, accept, reject } => {
            !matches!(f.expressions[*condition], Expression::Literal(_) | Expression::Constant(_))
                && no_constant_ifs(accept, f)
                && no_constant_ifs(reject, f)
        }
        Statement::Block(b) => no_constant_ifs(b, f),
        Statement::Loop { body, continuing, .. } => no_constant_ifs(body, f) && no_constant_ifs(continuing, f),
        Statement::Switch { cases, .. } => cases.iter().all(|c| no_constant_ifs(&c.body, f)),
        _ => true,
    })
}

#[test]
fn a_specialised_module_takes_the_branches_its_constants_choose() {
    let pick = |n: i32, a: bool, b: bool| {
        if a && n > 3 {
            return n * 2;
        }
        if !b {
            return -n;
        }
        if a && (0..4).contains(&n) {
            return 100 + n;
        }
        6 + n
    };
    let module = module_with(SPECIALISED);
    for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
        let constants: naga::back::PipelineConstants =
            [("0".to_owned(), f64::from(u8::from(a))), ("1".to_owned(), f64::from(u8::from(b)))]
                .into_iter()
                .collect();
        let specialised = super::inline::specialize(&module, &constants).unwrap();
        assert!(specialised.overrides.is_empty());
        let (inlined, _, _) = inline_calls(&specialised, &["run"]).unwrap();
        for m in [&specialised, &inlined] {
            for (_, f) in m.functions.iter() {
                assert!(no_constant_ifs(&f.body, f), "A={a} B={b}: an if on a constant is left");
            }
            for n in -2..8 {
                assert_eq!(run_i32(m, n), pick(n, a, b) + pick(n + 1, a, b), "A={a} B={b} run({n})");
            }
        }
    }
}
