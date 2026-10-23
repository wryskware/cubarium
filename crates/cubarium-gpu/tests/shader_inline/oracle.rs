//! A deliberately small executor of the fixtures' IR. It does not use the inliner's
//! helpers or its author's interpreter. Expected answers are derived in the tests;
//! both source and transformed IR must independently meet those answers.
#![forbid(unsafe_code)]
use naga::{Block, Expression as E, Function, Handle, Module, Statement as S, TypeInner};

#[derive(Clone, Debug)]
enum Value {
    Int(i32),
    Bool(bool),
    Parts(Vec<Value>),
    Pointer(usize, Vec<usize>),
}
impl Value {
    fn int(&self) -> i32 {
        if let Self::Int(n) = self {
            *n
        } else {
            panic!("expected integer: {self:?}")
        }
    }
    fn boolean(&self) -> bool {
        if let Self::Bool(b) = self {
            *b
        } else {
            panic!("expected bool: {self:?}")
        }
    }
    fn pointer(self) -> (usize, Vec<usize>) {
        if let Self::Pointer(s, p) = self {
            (s, p)
        } else {
            panic!("expected pointer: {self:?}")
        }
    }
}
enum Exit {
    Next,
    Break,
    Continue,
    Return(Option<Value>),
    Kill,
}
struct Frame<'a> {
    f: &'a Function,
    args: Vec<Value>,
    base: usize,
    values: Vec<Option<Value>>,
}
struct Cpu<'a> {
    module: &'a Module,
    memory: Vec<Value>,
    fuel: usize,
}
impl Cpu<'_> {
    fn zero(&self, ty: Handle<naga::Type>) -> Value {
        match &self.module.types[ty].inner {
            TypeInner::Scalar(s) if s.kind == naga::ScalarKind::Bool => Value::Bool(false),
            TypeInner::Scalar(_) => Value::Int(0),
            TypeInner::Vector { size, .. } => Value::Parts(vec![Value::Int(0); *size as usize]),
            TypeInner::Struct { members, .. } => {
                Value::Parts(members.iter().map(|m| self.zero(m.ty)).collect())
            }
            other => panic!("unsupported fixture type: {other:?}"),
        }
    }
    fn call(&mut self, f: &Function, args: Vec<Value>) -> Exit {
        let base = self.memory.len();
        let mut fr = Frame {
            f,
            args,
            base,
            values: vec![None; f.expressions.len()],
        };
        for (_, l) in f.local_variables.iter() {
            let value = match l.init {
                Some(h) => self.expr(&mut fr, h),
                None => self.zero(l.ty),
            };
            self.memory.push(value);
        }
        let result = self.block(&mut fr, &f.body);
        self.memory.truncate(base);
        result
    }
    fn value(&mut self, fr: &mut Frame, h: Handle<E>) -> Value {
        if let Some(v) = &fr.values[h.index()] {
            return v.clone();
        }
        assert!(
            fr.f.expressions[h].needs_pre_emit(),
            "unemitted expression {:?}",
            fr.f.expressions[h]
        );
        self.expr(fr, h)
    }
    fn expr(&mut self, fr: &mut Frame, h: Handle<E>) -> Value {
        match &fr.f.expressions[h] {
            E::Literal(naga::Literal::I32(n)) => Value::Int(*n),
            E::Literal(naga::Literal::Bool(b)) => Value::Bool(*b),
            E::ZeroValue(ty) => self.zero(*ty),
            E::FunctionArgument(i) => fr.args[*i as usize].clone(),
            E::LocalVariable(h) => Value::Pointer(fr.base + h.index(), vec![]),
            E::GlobalVariable(h) => Value::Pointer(h.index(), vec![]),
            E::Load { pointer } => {
                let (slot, path) = self.value(fr, *pointer).pointer();
                let mut v = &self.memory[slot];
                for i in path {
                    let Value::Parts(parts) = v else {
                        panic!("scalar subobject")
                    };
                    v = &parts[i];
                }
                v.clone()
            }
            E::Compose { components, .. } => {
                Value::Parts(components.iter().map(|h| self.value(fr, *h)).collect())
            }
            E::AccessIndex { base, index } => Self::access(self.value(fr, *base), *index as usize),
            E::Access { base, index } => {
                let i = self.value(fr, *index).int();
                Self::access(self.value(fr, *base), i as usize)
            }
            E::Unary { op, expr } => {
                let v = self.value(fr, *expr);
                match op {
                    naga::UnaryOperator::Negate => Value::Int(-v.int()),
                    naga::UnaryOperator::LogicalNot => Value::Bool(!v.boolean()),
                    other => panic!("unhandled unary {other:?}"),
                }
            }
            E::Binary { op, left, right } => {
                use naga::BinaryOperator as B;
                let l = self.value(fr, *left);
                let r = self.value(fr, *right);
                match op {
                    B::Add => Value::Int(l.int().wrapping_add(r.int())),
                    B::Subtract => Value::Int(l.int().wrapping_sub(r.int())),
                    B::Multiply => Value::Int(l.int().wrapping_mul(r.int())),
                    B::Less => Value::Bool(l.int() < r.int()),
                    B::LessEqual => Value::Bool(l.int() <= r.int()),
                    B::Greater => Value::Bool(l.int() > r.int()),
                    B::GreaterEqual => Value::Bool(l.int() >= r.int()),
                    B::Equal => Value::Bool(l.int() == r.int()),
                    B::NotEqual => Value::Bool(l.int() != r.int()),
                    other => panic!("unhandled binary {other:?}"),
                }
            }
            E::CallResult(_) => fr.values[h.index()].clone().expect("call result"),
            other => panic!("unhandled expression {other:?}"),
        }
    }
    fn access(v: Value, i: usize) -> Value {
        match v {
            Value::Pointer(slot, mut path) => {
                path.push(i);
                Value::Pointer(slot, path)
            }
            Value::Parts(parts) => parts[i].clone(),
            other => panic!("invalid access {other:?}"),
        }
    }
    fn block(&mut self, fr: &mut Frame, b: &Block) -> Exit {
        for s in b.iter() {
            self.fuel = self.fuel.checked_sub(1).expect("fixture did not terminate");
            let exit = self.statement(fr, s);
            if !matches!(exit, Exit::Next) {
                return exit;
            }
        }
        Exit::Next
    }
    fn statement(&mut self, fr: &mut Frame, s: &S) -> Exit {
        match s {
            S::Emit(range) => {
                for h in range.clone() {
                    let v = self.expr(fr, h);
                    fr.values[h.index()] = Some(v);
                }
            }
            S::Store { pointer, value } => {
                let (slot, path) = self.value(fr, *pointer).pointer();
                let v = self.value(fr, *value);
                let mut target = &mut self.memory[slot];
                for i in path {
                    let Value::Parts(parts) = target else {
                        panic!("scalar subobject")
                    };
                    target = &mut parts[i];
                }
                *target = v;
            }
            S::Call {
                function,
                arguments,
                result,
            } => {
                let args = arguments.iter().map(|h| self.value(fr, *h)).collect();
                match self.call(&self.module.functions[*function], args) {
                    Exit::Return(v) => {
                        if let Some(h) = result {
                            fr.values[h.index()] = v;
                        }
                    }
                    Exit::Next => assert!(result.is_none()),
                    Exit::Kill => return Exit::Kill,
                    _ => panic!("invalid exit from call"),
                }
            }
            S::Return { value } => return Exit::Return(value.map(|h| self.value(fr, h))),
            S::Kill => return Exit::Kill,
            S::Break => return Exit::Break,
            S::Continue => return Exit::Continue,
            S::Block(b) => return self.block(fr, b),
            S::If {
                condition,
                accept,
                reject,
            } => {
                let b = if self.value(fr, *condition).boolean() {
                    accept
                } else {
                    reject
                };
                return self.block(fr, b);
            }
            S::Switch { selector, cases } => {
                let n = self.value(fr, *selector).int();
                let start = cases
                    .iter()
                    .position(|c| c.value == naga::SwitchValue::I32(n))
                    .or_else(|| {
                        cases
                            .iter()
                            .position(|c| c.value == naga::SwitchValue::Default)
                    })
                    .unwrap();
                for c in &cases[start..] {
                    match self.block(fr, &c.body) {
                        Exit::Next if c.fall_through => {}
                        Exit::Next | Exit::Break => break,
                        other => return other,
                    }
                }
            }
            S::Loop {
                body,
                continuing,
                break_if,
            } => loop {
                match self.block(fr, body) {
                    Exit::Break => break,
                    Exit::Next | Exit::Continue => {}
                    other => return other,
                }
                match self.block(fr, continuing) {
                    Exit::Next => {}
                    other => return other,
                }
                if break_if.is_some_and(|h| self.value(fr, h).boolean()) {
                    break;
                }
            },
            other => panic!("unsupported statement {other:?}"),
        }
        Exit::Next
    }
}
pub fn outcome(module: &Module, n: i32) -> Option<i32> {
    let mut cpu = Cpu {
        module,
        memory: vec![],
        fuel: 100_000,
    };
    for (_, g) in module.global_variables.iter() {
        assert_eq!(g.space, naga::AddressSpace::Private);
        assert!(
            g.init.is_none(),
            "fixtures initialize private state explicitly"
        );
        cpu.memory.push(cpu.zero(g.ty));
    }
    let f = &module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("run"))
        .unwrap()
        .1;
    match cpu.call(f, vec![Value::Int(n)]) {
        Exit::Return(Some(v)) => Some(v.int()),
        Exit::Kill => None,
        _ => panic!("run did not return a value"),
    }
}
pub fn run(module: &Module, n: i32) -> i32 {
    outcome(module, n).expect("unexpected discard")
}
