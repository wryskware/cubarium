//! WATER-U32: **no water kernel uses a native 64-bit integer.** Two NVIDIA drivers miscompiled
//! the water's u64 maths within two days (the 5090's builtin u64 `min` and `/`, wardian's RTX
//! 3070's floored subtraction), so every 64-bit quantity is a `W64` of u32 halves and every
//! operation on one is written out in `int64.wgsl`. This walks the water's whole WGSL module as
//! naga reads it (every type in the arena, every expression's resolved type, every literal, in
//! every function and entry point, the helpers included) and names every `u64` / `i64` it finds,
//! so one written later fails here without a GPU. The module also validates with no
//! capabilities at all, which naga refuses for a 64-bit integer: the device needs no
//! `SHADER_INT64`.
//!
//! Replaces `floored_sub64_sites.rs` (WARDIAN-FLOOD), whose shapes were all u64 subtractions:
//! with no u64 there is none of them to find.

use naga::{Expression, Handle, Literal, Module, Scalar, ScalarKind, TypeInner};

fn wide(s: Scalar) -> bool {
    matches!(s.kind, ScalarKind::Uint | ScalarKind::Sint) && s.width == 8
}

/// Whether a type is, or points at, a 64-bit integer scalar, vector or atomic (arrays and
/// structs name their members' types in the arena, which is walked whole).
fn wide_type(inner: &TypeInner, module: &Module) -> bool {
    match *inner {
        TypeInner::Scalar(s) | TypeInner::Atomic(s) | TypeInner::ValuePointer { scalar: s, .. } => wide(s),
        TypeInner::Vector { scalar, .. } => wide(scalar),
        TypeInner::Pointer { base, .. } => wide_type(&module.types[base].inner, module),
        _ => false,
    }
}

fn wide_literal(l: &Literal) -> bool {
    matches!(l, Literal::U64(_) | Literal::I64(_))
}

fn line(src: &str, span: naga::Span) -> String {
    if !span.is_defined() {
        return "(no span)".into();
    }
    let l = span.location(src).line_number as usize;
    format!("`{}`", src.lines().nth(l.saturating_sub(1)).unwrap_or("").trim())
}

/// Every 64-bit integer in `src`'s module, as `where: what` lines.
fn sites(src: &str) -> Vec<String> {
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    // Validated with everything allowed, so a 64-bit integer reaches the walk rather than the
    // validator's refusal.
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    let mut out = Vec::new();
    for (h, ty) in module.types.iter() {
        if wide_type(&ty.inner, &module) {
            out.push(format!("type {}: {:?} at {}", ty.name.as_deref().unwrap_or("?"), ty.inner, line(src, module.types.get_span(h))));
        }
    }
    for (h, e) in module.global_expressions.iter() {
        if let Expression::Literal(l) = e {
            if wide_literal(l) {
                out.push(format!("global: {l:?} at {}", line(src, module.global_expressions.get_span(h))));
            }
        }
    }
    let mut fun = |name: &str, f: &naga::Function, fi: &naga::valid::FunctionInfo| {
        for (h, e) in f.expressions.iter() {
            let h: Handle<Expression> = h;
            let at = line(src, f.expressions.get_span(h));
            if let Expression::Literal(l) = e {
                if wide_literal(l) {
                    out.push(format!("{name}: literal {l:?} at {at}"));
                    continue;
                }
            }
            if wide_type(fi[h].ty.inner_with(&module.types), &module) {
                out.push(format!("{name}: a 64-bit expression at {at}"));
            }
        }
        for (_, v) in f.local_variables.iter() {
            if wide_type(&module.types[v.ty].inner, &module) {
                out.push(format!("{name}: local {} is 64-bit", v.name.as_deref().unwrap_or("?")));
            }
        }
    };
    for (h, f) in module.functions.iter() {
        fun(f.name.as_deref().unwrap_or("?"), f, &info[h]);
    }
    for (i, ep) in module.entry_points.iter().enumerate() {
        fun(&ep.name, &ep.function, info.get_entry_point(i));
    }
    out
}

/// The 64-bit forms a kernel could write, one a function (each on the helpers), and a `W64`
/// function that must not be flagged.
const WIDE: &str = r#"
fn wide_var(a: W64) -> u32 { var t = 0lu; t = u64(a.x); return u32(t); }
fn wide_cast(a: W64) -> u32 { return u32(u64(a.x) >> 3u); }
fn wide_signed(a: W64) -> f32 { return f32(i64(a.x) - i64(a.y)); }
fn wide_literal(a: W64) -> bool { return 7lu > u64(a.x); }
fn wide_arg(a: u64) -> u32 { return u32(a); }
fn halves(a: W64, b: W64) -> W64 { return sub_floor64(add64(a, b), rows64(3u)); }
"#;

#[test]
fn the_check_sees_each_64_bit_form_and_not_the_halves() {
    let src = format!("{}\n{WIDE}", cubarium_water_gpu::int64_source());
    let found = sites(&src);
    for f in ["wide_var", "wide_cast", "wide_signed", "wide_literal", "wide_arg"] {
        assert!(found.iter().any(|s| s.starts_with(&format!("{f}:"))), "the {f} form is not seen; found {found:#?}");
    }
    assert!(!found.iter().any(|s| s.starts_with("halves:")), "a W64 function is flagged: {found:#?}");
}

#[test]
fn no_water_kernel_uses_a_64_bit_integer() {
    let src = cubarium_water_gpu::shader_source();
    let found = sites(&src);
    assert!(found.is_empty(), "64-bit integers in the water's WGSL (write them as W64 halves, int64.wgsl):\n{}", found.join("\n"));
    let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("the water's WGSL needs a capability: {}", e.emit_to_string(&src)));
}
