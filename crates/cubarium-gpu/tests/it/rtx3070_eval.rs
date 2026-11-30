//! SHADER-3070-TESTS: a small CPU evaluator of naga IR, so that a WGSL function and its
//! rewrite can both be run on the same inputs. It covers what the rewritten functions use
//! (f32/i32/u32/bool scalars and vectors, structs, arrays, locals, storage and uniform
//! globals, if/switch/loop/break/continue/return, calls) and panics on anything else, so it
//! cannot silently skip a construct. Arithmetic follows WGSL: integer ops wrap, `mix` is
//! `a * (1 - t) + b * t`, a dynamic index past the end reads the last element (the robust
//! access the backends apply). It is shared with `cubarium-water-gpu/tests` by `#[path]`.

#![allow(dead_code)]

use naga::{
    ArraySize, BinaryOperator as B, Block, Expression as E, Function, Handle, Literal, MathFunction as M, Module,
    RelationalFunction as R, ScalarKind, Statement as S, SwitchValue, TypeInner, UnaryOperator as U,
};

/// A value: scalars, a composite (vector, struct, array, in member order) or a pointer.
#[derive(Clone, Debug)]
pub enum V {
    F(f32),
    I(i32),
    U(u32),
    Bool(bool),
    C(Vec<V>),
    P(Root, Vec<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Root {
    Local(usize),
    Global(usize),
}

impl V {
    pub fn f(&self) -> f32 {
        match self {
            V::F(x) => *x,
            _ => panic!("not f32: {self:?}"),
        }
    }
    pub fn u(&self) -> u32 {
        match self {
            V::U(x) => *x,
            _ => panic!("not u32: {self:?}"),
        }
    }
    pub fn i(&self) -> i32 {
        match self {
            V::I(x) => *x,
            _ => panic!("not i32: {self:?}"),
        }
    }
    pub fn b(&self) -> bool {
        match self {
            V::Bool(x) => *x,
            _ => panic!("not bool: {self:?}"),
        }
    }
    pub fn parts(&self) -> &[V] {
        match self {
            V::C(p) => p,
            _ => panic!("not a composite: {self:?}"),
        }
    }
    fn index(&self) -> usize {
        match self {
            V::U(x) => *x as usize,
            V::I(x) => usize::try_from(*x).unwrap_or(usize::MAX),
            _ => panic!("not an index: {self:?}"),
        }
    }
    /// Equal bit for bit (a NaN equals the same NaN).
    pub fn same(&self, o: &V) -> bool {
        match (self, o) {
            (V::F(a), V::F(b)) => a.to_bits() == b.to_bits(),
            (V::I(a), V::I(b)) => a == b,
            (V::U(a), V::U(b)) => a == b,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::C(a), V::C(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y)),
            _ => false,
        }
    }
}

pub fn vf(xs: &[f32]) -> V {
    V::C(xs.iter().map(|&x| V::F(x)).collect())
}
pub fn vi(xs: &[i32]) -> V {
    V::C(xs.iter().map(|&x| V::I(x)).collect())
}
pub fn vu(xs: &[u32]) -> V {
    V::C(xs.iter().map(|&x| V::U(x)).collect())
}

enum Flow {
    Next,
    Break,
    Continue,
    Return(Option<V>),
}

struct Frame<'m> {
    func: &'m Function,
    args: Vec<V>,
    locals: Vec<V>,
    cache: Vec<Option<V>>,
}

pub struct Eval<'m> {
    m: &'m Module,
    globals: Vec<V>,
    /// Single-channel textures by global: (width, texels row by row).
    images: Vec<Option<(usize, Vec<f32>)>>,
    /// Calls made (any function), for tests that check a path was taken.
    pub calls: usize,
}

fn zero(m: &Module, ty: Handle<naga::Type>) -> V {
    match &m.types[ty].inner {
        TypeInner::Scalar(s) | TypeInner::Atomic(s) => zero_scalar(s.kind),
        TypeInner::Vector { size, scalar } => V::C(vec![zero_scalar(scalar.kind); *size as usize]),
        TypeInner::Matrix { columns, rows, scalar } => V::C(vec![V::C(vec![zero_scalar(scalar.kind); *rows as usize]); *columns as usize]),
        TypeInner::Struct { members, .. } => V::C(members.iter().map(|mb| zero(m, mb.ty)).collect()),
        TypeInner::Array { base, size: ArraySize::Constant(n), .. } => V::C(vec![zero(m, *base); n.get() as usize]),
        _ => V::C(Vec::new()),
    }
}

fn zero_scalar(k: ScalarKind) -> V {
    match k {
        ScalarKind::Float | ScalarKind::AbstractFloat => V::F(0.0),
        ScalarKind::Sint | ScalarKind::AbstractInt => V::I(0),
        ScalarKind::Uint => V::U(0),
        ScalarKind::Bool => V::Bool(false),
    }
}

fn literal(l: &Literal) -> V {
    match *l {
        Literal::F32(x) => V::F(x),
        Literal::U32(x) => V::U(x),
        Literal::I32(x) => V::I(x),
        Literal::Bool(x) => V::Bool(x),
        Literal::AbstractInt(x) => V::I(x as i32),
        Literal::AbstractFloat(x) => V::F(x as f32),
        ref other => panic!("unsupported literal {other:?}"),
    }
}

fn compose(m: &Module, ty: Handle<naga::Type>, parts: Vec<V>) -> V {
    if matches!(m.types[ty].inner, TypeInner::Vector { .. }) {
        let mut flat = Vec::new();
        for p in parts {
            match p {
                V::C(xs) => flat.extend(xs),
                s => flat.push(s),
            }
        }
        V::C(flat)
    } else {
        V::C(parts)
    }
}

/// Applies `f` componentwise, broadcasting scalar arguments over the vector ones.
fn zip(args: &[V], f: &dyn Fn(&[V]) -> V) -> V {
    let n = args.iter().find_map(|a| if let V::C(p) = a { Some(p.len()) } else { None });
    match n {
        None => f(args),
        Some(n) => V::C(
            (0..n)
                .map(|k| {
                    let at: Vec<V> = args.iter().map(|a| if let V::C(p) = a { p[k].clone() } else { a.clone() }).collect();
                    zip(&at, f)
                })
                .collect(),
        ),
    }
}

fn binary(op: B, a: &V, b: &V) -> V {
    use V::*;
    match (a, b) {
        (F(x), F(y)) => match op {
            B::Add => F(x + y),
            B::Subtract => F(x - y),
            B::Multiply => F(x * y),
            B::Divide => F(x / y),
            B::Modulo => F(x % y),
            B::Equal => Bool(x == y),
            B::NotEqual => Bool(x != y),
            B::Less => Bool(x < y),
            B::LessEqual => Bool(x <= y),
            B::Greater => Bool(x > y),
            B::GreaterEqual => Bool(x >= y),
            _ => panic!("{op:?} on f32"),
        },
        (I(x), I(y)) => match op {
            B::Add => I(x.wrapping_add(*y)),
            B::Subtract => I(x.wrapping_sub(*y)),
            B::Multiply => I(x.wrapping_mul(*y)),
            B::Divide => I(if *y == 0 { *x } else { x.wrapping_div(*y) }),
            B::Modulo => I(if *y == 0 { 0 } else { x.wrapping_rem(*y) }),
            B::And => I(x & y),
            B::InclusiveOr => I(x | y),
            B::ExclusiveOr => I(x ^ y),
            B::Equal => Bool(x == y),
            B::NotEqual => Bool(x != y),
            B::Less => Bool(x < y),
            B::LessEqual => Bool(x <= y),
            B::Greater => Bool(x > y),
            B::GreaterEqual => Bool(x >= y),
            _ => panic!("{op:?} on i32"),
        },
        (U(x), U(y)) => match op {
            B::Add => U(x.wrapping_add(*y)),
            B::Subtract => U(x.wrapping_sub(*y)),
            B::Multiply => U(x.wrapping_mul(*y)),
            B::Divide => U(if *y == 0 { *x } else { x / y }),
            B::Modulo => U(if *y == 0 { 0 } else { x % y }),
            B::And => U(x & y),
            B::InclusiveOr => U(x | y),
            B::ExclusiveOr => U(x ^ y),
            B::ShiftLeft => U(x.wrapping_shl(*y)),
            B::ShiftRight => U(x.wrapping_shr(*y)),
            B::Equal => Bool(x == y),
            B::NotEqual => Bool(x != y),
            B::Less => Bool(x < y),
            B::LessEqual => Bool(x <= y),
            B::Greater => Bool(x > y),
            B::GreaterEqual => Bool(x >= y),
            _ => panic!("{op:?} on u32"),
        },
        (I(x), U(y)) => match op {
            B::ShiftLeft => I(x.wrapping_shl(*y)),
            B::ShiftRight => I(x.wrapping_shr(*y)),
            _ => panic!("{op:?} on i32, u32"),
        },
        (Bool(x), Bool(y)) => match op {
            B::LogicalAnd | B::And => Bool(*x && *y),
            B::LogicalOr | B::InclusiveOr => Bool(*x || *y),
            B::Equal => Bool(x == y),
            B::NotEqual => Bool(x != y),
            _ => panic!("{op:?} on bool"),
        },
        _ => panic!("{op:?} on {a:?}, {b:?}"),
    }
}

fn cast(v: &V, kind: ScalarKind, convert: bool) -> V {
    use V::*;
    match (v, kind, convert) {
        (F(x), ScalarKind::Sint, true) => I(*x as i32),
        (F(x), ScalarKind::Uint, true) => U(*x as u32),
        (F(x), ScalarKind::Float, _) => F(*x),
        (I(x), ScalarKind::Float, true) => F(*x as f32),
        (U(x), ScalarKind::Float, true) => F(*x as f32),
        (I(x), ScalarKind::Uint, _) => U(*x as u32),
        (U(x), ScalarKind::Sint, _) => I(*x as i32),
        (I(x), ScalarKind::Sint, _) => I(*x),
        (U(x), ScalarKind::Uint, _) => U(*x),
        (Bool(x), ScalarKind::Uint, true) => U(u32::from(*x)),
        (Bool(x), ScalarKind::Sint, true) => I(i32::from(*x)),
        (Bool(x), ScalarKind::Float, true) => F(f32::from(u8::from(*x))),
        (U(x), ScalarKind::Bool, true) => Bool(*x != 0),
        (I(x), ScalarKind::Bool, true) => Bool(*x != 0),
        (F(x), ScalarKind::Uint, false) => U(x.to_bits()),
        (F(x), ScalarKind::Sint, false) => I(x.to_bits() as i32),
        (U(x), ScalarKind::Float, false) => F(f32::from_bits(*x)),
        (I(x), ScalarKind::Float, false) => F(f32::from_bits(*x as u32)),
        _ => panic!("unsupported cast of {v:?} to {kind:?} (convert {convert})"),
    }
}

fn math(fun: M, a: &[V]) -> V {
    use V::*;
    match fun {
        M::Abs => zip(a, &|x| match &x[0] {
            F(v) => F(v.abs()),
            I(v) => I(v.wrapping_abs()),
            U(v) => U(*v),
            o => panic!("abs {o:?}"),
        }),
        M::Min => zip(a, &|x| match (&x[0], &x[1]) {
            (F(p), F(q)) => F(p.min(*q)),
            (I(p), I(q)) => I(*p.min(q)),
            (U(p), U(q)) => U(*p.min(q)),
            o => panic!("min {o:?}"),
        }),
        M::Max => zip(a, &|x| match (&x[0], &x[1]) {
            (F(p), F(q)) => F(p.max(*q)),
            (I(p), I(q)) => I(*p.max(q)),
            (U(p), U(q)) => U(*p.max(q)),
            o => panic!("max {o:?}"),
        }),
        M::Clamp => {
            let lo = math(M::Max, &[a[0].clone(), a[1].clone()]);
            math(M::Min, &[lo, a[2].clone()])
        }
        M::Mix => zip(a, &|x| F(x[0].f() * (1.0 - x[2].f()) + x[1].f() * x[2].f())),
        M::Floor => zip(a, &|x| F(x[0].f().floor())),
        M::Dot => {
            let (p, q) = (a[0].parts(), a[1].parts());
            let mut s = p[0].f() * q[0].f();
            for k in 1..p.len() {
                s += p[k].f() * q[k].f();
            }
            F(s)
        }
        M::Cross => {
            let (p, q) = (a[0].parts(), a[1].parts());
            let g = |k: usize, v: &[V]| v[k].f();
            vf(&[
                g(1, p) * g(2, q) - g(2, p) * g(1, q),
                g(2, p) * g(0, q) - g(0, p) * g(2, q),
                g(0, p) * g(1, q) - g(1, p) * g(0, q),
            ])
        }
        M::FirstLeadingBit => zip(a, &|x| U(if x[0].u() == 0 { u32::MAX } else { 31 - x[0].u().leading_zeros() })),
        other => panic!("unsupported math {other:?}"),
    }
}

impl<'m> Eval<'m> {
    pub fn new(m: &'m Module) -> Self {
        let globals = m.global_variables.iter().map(|(_, g)| zero(m, g.ty)).collect();
        Self { m, globals, images: vec![None; m.global_variables.len()], calls: 0 }
    }

    fn global_at(&self, name: &str) -> usize {
        self.m.global_variables.iter().position(|(_, g)| g.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("no global {name}"))
    }

    /// Replaces global `name`'s contents.
    pub fn set(&mut self, name: &str, v: V) {
        let i = self.global_at(name);
        self.globals[i] = v;
    }

    /// Global `name`'s contents, to edit in place (a uniform struct's fields).
    pub fn global(&mut self, name: &str) -> &mut V {
        let i = self.global_at(name);
        &mut self.globals[i]
    }

    /// Gives texture global `name` (a single-channel one: `textureLoad` returns a scalar)
    /// `width`-wide texels, row by row.
    pub fn set_image(&mut self, name: &str, width: usize, texels: Vec<f32>) {
        let i = self.global_at(name);
        self.images[i] = Some((width, texels));
    }

    /// Sets field `field` of the struct global `name` (a uniform's parameter).
    pub fn set_field(&mut self, name: &str, field: &str, v: V) {
        let i = self.global_at(name);
        let ty = self.m.global_variables.iter().nth(i).unwrap().1.ty;
        let TypeInner::Struct { members, .. } = &self.m.types[ty].inner else { panic!("{name} is not a struct") };
        let k = members.iter().position(|mb| mb.name.as_deref() == Some(field)).unwrap_or_else(|| panic!("no field {name}.{field}"));
        match &mut self.globals[i] {
            V::C(p) => p[k] = v,
            other => panic!("{name} holds {other:?}"),
        }
    }

    /// Runs function `name` on `args`; its return value.
    pub fn call(&mut self, name: &str, args: Vec<V>) -> V {
        let h = self.m.functions.iter().find(|(_, f)| f.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("no fn {name}")).0;
        self.run(h, args).unwrap_or_else(|| panic!("{name} returned nothing"))
    }

    fn run(&mut self, h: Handle<Function>, args: Vec<V>) -> Option<V> {
        self.calls += 1;
        let m = self.m;
        let func = &m.functions[h];
        let mut fr = Frame { func, args, locals: Vec::new(), cache: vec![None; func.expressions.len()] };
        for (_, l) in func.local_variables.iter() {
            let v = match l.init {
                Some(e) => self.eval(&mut fr, e),
                None => zero(m, l.ty),
            };
            fr.locals.push(v);
        }
        match self.block(&mut fr, &func.body) {
            Flow::Return(v) => v,
            Flow::Next => None,
            _ => panic!("break or continue out of a function"),
        }
    }

    fn global_expr(&self, h: Handle<naga::Expression>) -> V {
        match &self.m.global_expressions[h] {
            E::Literal(l) => literal(l),
            E::Constant(c) => self.global_expr(self.m.constants[*c].init),
            E::ZeroValue(t) => zero(self.m, *t),
            E::Compose { ty, components } => compose(self.m, *ty, components.iter().map(|&c| self.global_expr(c)).collect()),
            E::Splat { size, value } => V::C(vec![self.global_expr(*value); *size as usize]),
            other => panic!("unsupported constant expression {other:?}"),
        }
    }

    fn eval(&mut self, fr: &mut Frame<'m>, h: Handle<naga::Expression>) -> V {
        if let Some(v) = &fr.cache[h.index()] {
            return v.clone();
        }
        self.compute(fr, h)
    }

    fn compute(&mut self, fr: &mut Frame<'m>, h: Handle<naga::Expression>) -> V {
        let m = self.m;
        let func = fr.func;
        match &func.expressions[h] {
            E::Literal(l) => literal(l),
            E::Constant(c) => self.global_expr(m.constants[*c].init),
            E::ZeroValue(t) => zero(m, *t),
            E::Compose { ty, components } => {
                let parts = components.iter().map(|&c| self.eval(fr, c)).collect();
                compose(m, *ty, parts)
            }
            E::Splat { size, value } => V::C(vec![self.eval(fr, *value); *size as usize]),
            E::Swizzle { size, vector, pattern } => {
                let v = self.eval(fr, *vector);
                V::C(pattern[..*size as usize].iter().map(|c| v.parts()[*c as usize].clone()).collect())
            }
            E::Access { base, index } => {
                let b = self.eval(fr, *base);
                let i = self.eval(fr, *index).index();
                access(b, i)
            }
            E::AccessIndex { base, index } => {
                let b = self.eval(fr, *base);
                access(b, *index as usize)
            }
            E::FunctionArgument(i) => fr.args[*i as usize].clone(),
            E::GlobalVariable(g) => V::P(Root::Global(g.index()), Vec::new()),
            E::LocalVariable(l) => V::P(Root::Local(l.index()), Vec::new()),
            E::Load { pointer } => match self.eval(fr, *pointer) {
                V::P(root, path) => self.read(fr, root, &path),
                other => panic!("load of a non-pointer {other:?}"),
            },
            E::Unary { op, expr } => {
                let v = self.eval(fr, *expr);
                let op = *op;
                zip(&[v], &|x| match (op, &x[0]) {
                    (U::Negate, V::F(a)) => V::F(-a),
                    (U::Negate, V::I(a)) => V::I(a.wrapping_neg()),
                    (U::LogicalNot, V::Bool(a)) => V::Bool(!a),
                    (U::BitwiseNot, V::U(a)) => V::U(!a),
                    (U::BitwiseNot, V::I(a)) => V::I(!a),
                    (op, a) => panic!("{op:?} on {a:?}"),
                })
            }
            E::Binary { op, left, right } => {
                let (a, b) = (self.eval(fr, *left), self.eval(fr, *right));
                let op = *op;
                zip(&[a, b], &|x| binary(op, &x[0], &x[1]))
            }
            E::Select { condition, accept, reject } => {
                let (c, a, r) = (self.eval(fr, *condition), self.eval(fr, *accept), self.eval(fr, *reject));
                match c {
                    V::Bool(c) => {
                        if c {
                            a
                        } else {
                            r
                        }
                    }
                    V::C(_) => zip(&[c, a, r], &|x| if x[0].b() { x[1].clone() } else { x[2].clone() }),
                    other => panic!("select on {other:?}"),
                }
            }
            E::Relational { fun, argument } => {
                let v = self.eval(fr, *argument);
                match fun {
                    R::Any => V::Bool(v.parts().iter().any(V::b)),
                    R::All => V::Bool(v.parts().iter().all(V::b)),
                    R::IsNan => zip(&[v], &|x| V::Bool(x[0].f().is_nan())),
                    R::IsInf => zip(&[v], &|x| V::Bool(x[0].f().is_infinite())),
                }
            }
            E::Math { fun, arg, arg1, arg2, arg3 } => {
                let mut args = vec![self.eval(fr, *arg)];
                for a in [arg1, arg2, arg3].into_iter().flatten() {
                    args.push(self.eval(fr, *a));
                }
                math(*fun, &args)
            }
            E::As { expr, kind, convert } => {
                let v = self.eval(fr, *expr);
                let (kind, convert) = (*kind, convert.is_some());
                zip(&[v], &|x| cast(&x[0], kind, convert))
            }
            E::ImageLoad { image, coordinate, .. } => {
                let V::P(Root::Global(g), _) = self.eval(fr, *image) else { panic!("an image that is not a global") };
                let c = self.eval(fr, *coordinate);
                let (x, y) = (c.parts()[0].index(), c.parts()[1].index());
                let (w, texels) = self.images[g].as_ref().expect("textureLoad of an image the test did not set");
                assert!(x < *w && y * w + x < texels.len(), "textureLoad at ({x}, {y}) outside the image");
                V::F(texels[y * w + x])
            }
            E::CallResult(_) => panic!("a call's result read before the call"),
            other => panic!("unsupported expression {other:?}"),
        }
    }

    fn read(&self, fr: &Frame<'m>, root: Root, path: &[usize]) -> V {
        let mut v = match root {
            Root::Local(i) => &fr.locals[i],
            Root::Global(i) => &self.globals[i],
        };
        for &k in path {
            let p = v.parts();
            assert!(!p.is_empty(), "read from an empty array");
            v = &p[k.min(p.len() - 1)];
        }
        v.clone()
    }

    fn write(&mut self, fr: &mut Frame<'m>, root: Root, path: &[usize], value: V) {
        let mut v = match root {
            Root::Local(i) => &mut fr.locals[i],
            Root::Global(i) => &mut self.globals[i],
        };
        for &k in path {
            match v {
                V::C(p) => {
                    assert!(!p.is_empty(), "write to an empty array");
                    let at = k.min(p.len() - 1);
                    v = &mut p[at];
                }
                other => panic!("write through a non-composite {other:?}"),
            }
        }
        *v = value;
    }

    fn block(&mut self, fr: &mut Frame<'m>, b: &'m Block) -> Flow {
        for s in b.iter() {
            match self.stmt(fr, s) {
                Flow::Next => {}
                other => return other,
            }
        }
        Flow::Next
    }

    fn stmt(&mut self, fr: &mut Frame<'m>, s: &'m S) -> Flow {
        match s {
            S::Emit(range) => {
                for h in range.clone() {
                    let v = self.compute(fr, h);
                    fr.cache[h.index()] = Some(v);
                }
                Flow::Next
            }
            S::Block(b) => self.block(fr, b),
            S::If { condition, accept, reject } => {
                if self.eval(fr, *condition).b() {
                    self.block(fr, accept)
                } else {
                    self.block(fr, reject)
                }
            }
            S::Switch { selector, cases } => {
                let v = self.eval(fr, *selector);
                let hit = cases.iter().position(|c| match c.value {
                    SwitchValue::I32(x) => matches!(v, V::I(y) if y == x),
                    SwitchValue::U32(x) => matches!(v, V::U(y) if y == x),
                    SwitchValue::Default => false,
                });
                let start = hit.or_else(|| cases.iter().position(|c| matches!(c.value, SwitchValue::Default)));
                if let Some(mut k) = start {
                    loop {
                        match self.block(fr, &cases[k].body) {
                            Flow::Next if cases[k].fall_through && k + 1 < cases.len() => k += 1,
                            Flow::Next | Flow::Break => break,
                            other => return other,
                        }
                    }
                }
                Flow::Next
            }
            S::Loop { body, continuing, break_if } => {
                loop {
                    match self.block(fr, body) {
                        Flow::Next | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Flow::Return(v),
                    }
                    match self.block(fr, continuing) {
                        Flow::Next => {}
                        _ => panic!("control flow out of a continuing block"),
                    }
                    if let Some(c) = break_if
                        && self.eval(fr, *c).b()
                    {
                        break;
                    }
                }
                Flow::Next
            }
            S::Break => Flow::Break,
            S::Continue => Flow::Continue,
            S::Return { value } => Flow::Return(value.map(|v| self.eval(fr, v))),
            S::Store { pointer, value } => {
                let p = self.eval(fr, *pointer);
                let v = self.eval(fr, *value);
                match p {
                    V::P(root, path) => self.write(fr, root, &path, v),
                    other => panic!("store through a non-pointer {other:?}"),
                }
                Flow::Next
            }
            S::Call { function, arguments, result } => {
                let args = arguments.iter().map(|&a| self.eval(fr, a)).collect();
                let r = self.run(*function, args);
                if let Some(h) = result {
                    fr.cache[h.index()] = Some(r.expect("a call with a result returned nothing"));
                }
                Flow::Next
            }
            other => panic!("unsupported statement {other:?}"),
        }
    }
}

fn access(b: V, i: usize) -> V {
    match b {
        V::P(root, mut path) => {
            path.push(i);
            V::P(root, path)
        }
        V::C(p) => {
            assert!(!p.is_empty(), "index into an empty composite");
            p[i.min(p.len() - 1)].clone()
        }
        other => panic!("index into {other:?}"),
    }
}

/// The text of function `name` in `source`, from `fn name(` to its closing brace.
pub fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let at = source.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("no fn {name}"));
    let open = at + source[at..].find('{').unwrap();
    let mut depth = 0;
    for (k, c) in source[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[at..open + k + 1];
                }
            }
            _ => {}
        }
    }
    panic!("fn {name} does not close")
}

/// `source` with each of `names`' functions replaced by its text in `originals`: the module
/// as it was before a rewrite of those functions alone.
pub fn with_originals(source: &str, originals: &str, names: &[&str]) -> String {
    let mut out = source.to_owned();
    for name in names {
        let now = function(&out, name).to_owned();
        let was = function(originals, name);
        assert_ne!(now, was, "fn {name}: the original is the rewrite");
        out = out.replacen(&now, was, 1);
    }
    out
}

/// A small deterministic generator (SplitMix64), so that the grids are the same every run.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// In `0..n`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}
