//! Independent CPU contract tests. Compile the production crate root here so the tests
//! can call the real pub(crate) disk_key without changing production visibility or the
//! implementer's test files. Run the it target with the shader_inline:: filter.
#![deny(unsafe_code)]
// The crate root compiled as a module here cannot reach `crate::rtx_token` (the one approved
// `unsafe`, compiled only with `rtx`): these CPU tests build without that feature.
#![cfg(not(feature = "rtx"))]
#[path = "../../src/lib.rs"]
mod subject;
pub use subject::*;

#[path = "../shader_inline/oracle.rs"]
mod oracle;

use naga::{Block, Function, Handle, Module, Statement};
use std::collections::BTreeSet;
use wgpu_backend::{inline::inline_calls, shader};

// Compile the real suffix producer with a hypothetical next inliner version. This
// checks version sensitivity without patching production files during the final run.
mod inline {
    pub use crate::wgpu_backend::inline::inline_calls;
    pub const VERSION: u32 = crate::wgpu_backend::inline::VERSION + 1;
}
#[allow(dead_code)]
#[path = "../../src/wgpu_backend/shader.rs"]
mod next_version_shader;

fn parse(source: &str) -> Module {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    validate(&module);
    module
}
fn validate(module: &Module) {
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(module)
    .unwrap();
}
fn fixture(body: &str) -> Module {
    parse(&format!(
        "{body}\n@fragment fn main(@builtin(position) p: vec4<f32>) -> @location(0) i32 {{ return run(i32(p.x)); }}"
    ))
}
fn checked(body: &str, inputs: impl IntoIterator<Item = i32>, expected: impl Fn(i32) -> i32) {
    let source = fixture(body);
    let (flat, _, _) = inline_calls(&source, &["run"]).unwrap();
    validate(&flat);
    for n in inputs {
        let want = expected(n);
        assert_eq!(oracle::run(&source, n), want, "original run({n})");
        assert_eq!(oracle::run(&flat, n), want, "inlined run({n})");
    }
}

const REPEATED: &str = r#"
fn choose(n: i32) -> i32 {
    var x = 7;
    var z: i32;
    x += n;
    z += x;
    for (var i = 0; i < 2; i++) {
        switch i {
            case 0: { if n < 0 { return z; } }
            default: { if n == 0 { return z + 10; } }
        }
    }
    return z + 20;
}
fn run(n: i32) -> i32 {
    var sum = 0;
    for (var j = 0; j < 3; j++) {
        sum += choose(n - j) * 100 + choose(j - n);
    }
    return sum;
}"#;
fn choose(n: i32) -> i32 {
    7 + n
        + if n < 0 {
            0
        } else if n == 0 {
            10
        } else {
            20
        }
}

#[test]
fn shader_inline_repeated_returns_have_fresh_locals_and_flags() {
    // Each call starts x=7,z=0; negative returns at case 0, zero at case 1,
    // positive after the loop. The same two call sites cross paths on later iterations.
    checked(REPEATED, -8..=8, |n| {
        (0..3).map(|j| choose(n - j) * 100 + choose(j - n)).sum()
    });
}

#[test]
fn shader_inline_private_writes_keep_statement_order() {
    checked(
        r#"
var<private> state: i32;
fn append_digit(d: i32) -> i32 {
    state = state * 10 + d;
    if d == 2 { return state + 1; }
    return state;
}
fn run(n: i32) -> i32 {
    state = n;
    let a = append_digit(2);
    let b = append_digit(3);
    let c = append_digit(4);
    return a + 10*b + 100*c + state;
}"#,
        -10..=10,
        |n| {
            // state: n -> 10n+2 -> 100n+23 -> 1000n+234. a adds one only to its result.
            (10 * n + 3) + 10 * (100 * n + 23) + 101 * (1000 * n + 234)
        },
    );
}

#[test]
fn shader_inline_subobject_pointer_preserves_alias_and_siblings() {
    checked(
        r#"
struct Pair { untouched: i32, value: i32 }
fn write(p: ptr<function, i32>, n: i32) { *p = *p * 2 + n; }
// WGSL forbids &v.y, so pass the vector and address its component in the callee.
fn write_vector(p: ptr<function, vec3<i32>>, n: i32) { (*p).y = (*p).y * 2 + n; }
fn run(n: i32) -> i32 {
    var s = Pair(3, 5);
    var v = vec3<i32>(7, 11, 13);
    write(&s.value, n);
    write_vector(&v, s.value);
    write(&s.value, v.y);
    return s.untouched + 10*s.value + 100*v.x + 1000*v.y + 10000*v.z;
}"#,
        -20..=20,
        |n| {
            // s.value=10+n, v.y=32+n, s.value=52+3n; all siblings stay put.
            3 + 10 * (52 + 3 * n) + 700 + 1000 * (32 + n) + 130000
        },
    );
}

#[test]
fn shader_inline_four_levels_and_second_pass_obey_early_exits() {
    let body = r#"
fn a(n: i32) -> i32 { if n < 0 { return 1; } return n+2; }
fn b(n: i32) -> i32 { let x=a(n); if x==1 { return 10; } return x+3; }
fn c(n: i32) -> i32 { let x=b(n); if x==10 { return 100; } return x+4; }
fn d(n: i32) -> i32 { let x=c(n); if x==100 { return 1000; } return x+5; }
fn run(n: i32) -> i32 { return d(n); }
"#;
    let source = fixture(body);
    let (once, _, _) = inline_calls(&source, &["run"]).unwrap();
    let (twice, _, report) = inline_calls(&once, &["run"]).unwrap();
    validate(&twice);
    assert_eq!(report.inlined, 0);
    for n in -16..=16 {
        // n=5 also hits b's sentinel 10, which propagates through c and d.
        let want = if n < 0 || n == 5 { 1000 } else { n + 14 };
        for m in [&source, &once, &twice] {
            assert_eq!(oracle::run(m, n), want, "n={n}");
        }
    }
    let (flat, _, _) = inline_calls(&source, &[]).unwrap();
    let (again, _, report) = inline_calls(&flat, &[]).unwrap();
    validate(&again);
    assert_eq!(report.inlined, 0);
    assert!(again.functions.is_empty());
}

#[test]
fn shader_inline_early_callee_in_continuing_does_not_exit_callers_loop() {
    checked(
        r#"
fn step(n: i32) -> i32 { if n < 2 { return 1; } return 2; }
fn run(n: i32) -> i32 {
    var i = 0;
    var s = n;
    loop {
        s += i;
        continuing {
            i += step(i);
            break if i >= 5;
        }
    }
    return s;
}"#,
        -10..=10,
        |n| n + 0 + 1 + 2 + 4,
    );
}

#[test]
fn shader_inline_barriers_are_copied_not_dropped() {
    // CORE-3070 round 2 (bc9f4f6e) copies control and memory barriers, which the mesh shade
    // and water kernels use, instead of refusing them. None may be lost or duplicated.
    let source = parse(
        "fn helper() { workgroupBarrier(); storageBarrier(); } @compute @workgroup_size(1) fn main() { helper(); }",
    );
    let barriers = |m: &Module| {
        let mut n = 0;
        let mut count = |s: &Statement| {
            if matches!(s, Statement::ControlBarrier(_) | Statement::MemoryBarrier(_)) {
                n += 1
            }
        };
        for (_, f) in m.functions.iter() {
            walk(&f.body, &mut count);
        }
        for e in &m.entry_points {
            walk(&e.function.body, &mut count);
        }
        n
    };
    let want = barriers(&source);
    assert!(want >= 2, "the source holds both barriers");
    for keep in [&[][..], &["helper"][..]] {
        let (out, _, _) = inline_calls(&source, keep)
            .unwrap_or_else(|e| panic!("barrier with keep={keep:?} refused: {e:?}"));
        validate(&out);
        assert_eq!(barriers(&out), want, "barriers with keep={keep:?}");
    }
}

#[test]
fn shader_inline_return_in_continuing_is_refused() {
    // WGSL forbids this source. Construct malformed IR at the API boundary to ensure
    // it fails closed, even when return rewriting could make the output validate.
    let mut m = fixture(
        "fn bad(n:i32)->i32 { loop { break; } return n; } fn run(n:i32)->i32 { return bad(n); }",
    );
    let h = m
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("bad"))
        .unwrap()
        .0;
    let f = &mut m.functions[h];
    let arg = f
        .expressions
        .iter()
        .find(|(_, e)| matches!(e, naga::Expression::FunctionArgument(0)))
        .unwrap()
        .0;
    let mut found = false;
    for s in f.body.iter_mut() {
        if let Statement::Loop { continuing, .. } = s {
            continuing.push(
                Statement::Return { value: Some(arg) },
                naga::Span::UNDEFINED,
            );
            found = true;
        }
    }
    assert!(found);
    assert!(
        inline_calls(&m, &[]).is_err(),
        "return inside continuing must be refused"
    );
}

#[test]
fn shader_inline_discard_is_reachable_only_on_original_branch() {
    let source = fixture(
        r#"
fn cut(n:i32)->i32 { if n < 0 { discard; } return n+1; }
fn run(n:i32)->i32 { return cut(n)*2; }
"#,
    );
    let (out, _, _) = inline_calls(&source, &["run"]).unwrap();
    validate(&out);
    // Execute the control-flow graph without a rasterizer: Kill must be reached on
    // the negative branch, and never on the other branch. Also count the actual IR Kill.
    let mut kills = 0;
    for (_, f) in out.functions.iter() {
        walk(&f.body, &mut |s| {
            if matches!(s, Statement::Kill) {
                kills += 1
            }
        });
    }
    assert_eq!(kills, 1);
    let run = out
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("run"))
        .unwrap()
        .1;
    let mut original_guard = false;
    walk(&run.body, &mut |s| {
        if let Statement::If {
            condition,
            accept,
            reject,
        } = s
        {
            if let naga::Expression::Binary {
                op: naga::BinaryOperator::Less,
                left,
                right,
            } = run.expressions[*condition]
            {
                if matches!(run.expressions[left], naga::Expression::FunctionArgument(0))
                    && matches!(
                        run.expressions[right],
                        naga::Expression::Literal(naga::Literal::I32(0))
                    )
                {
                    let mut accepted_kills = 0;
                    walk(accept, &mut |s| {
                        if matches!(s, Statement::Kill) {
                            accepted_kills += 1
                        }
                    });
                    let mut rejected_kills = 0;
                    walk(reject, &mut |s| {
                        if matches!(s, Statement::Kill) {
                            rejected_kills += 1
                        }
                    });
                    assert_eq!((accepted_kills, rejected_kills), (1, 0));
                    original_guard = true;
                }
            }
        }
    });
    assert!(
        original_guard,
        "Kill must remain on the accepted n < 0 path"
    );
    for n in [-3, -1, 0, 1, 9] {
        let want = if n < 0 { None } else { Some((n + 1) * 2) };
        assert_eq!(oracle::outcome(&source, n), want, "original n={n}");
        assert_eq!(oracle::outcome(&out, n), want, "inlined n={n}");
    }
}

#[test]
fn shader_inline_unknown_and_all_names_keep_exactly_live_functions() {
    let source = fixture(
        "fn unused(n:i32)->i32{return n*99;} fn leaf(n:i32)->i32{return n+3;} fn run(n:i32)->i32{return leaf(n)*2;}",
    );
    for keep in [vec!["run", "missing"], vec!["unused", "leaf", "run"]] {
        let (out, _, report) = inline_calls(&source, &keep).unwrap();
        validate(&out);
        let names: BTreeSet<_> = out
            .functions
            .iter()
            .map(|(_, f)| f.name.as_deref().unwrap())
            .collect();
        let want = if keep.contains(&"leaf") {
            BTreeSet::from(["leaf", "run"])
        } else {
            BTreeSet::from(["run"])
        };
        assert_eq!(names, want);
        assert_eq!(report.functions, names.len());
        assert_eq!(report.inlined, usize::from(!keep.contains(&"leaf")));
        let mut calls = Vec::new();
        for f in out
            .functions
            .iter()
            .map(|(_, f)| f)
            .chain(out.entry_points.iter().map(|e| &e.function))
        {
            walk(&f.body, &mut |s| {
                if let Statement::Call { function, .. } = s {
                    calls.push(out.functions[*function].name.as_deref().unwrap());
                }
            });
        }
        assert!(calls.iter().all(|name| keep.contains(name)));
        assert_eq!(report.kept_calls, calls.len());
        for n in [-7, 0, 4] {
            for m in [&source, &out] {
                assert_eq!(oracle::run(m, n), (n + 3) * 2);
            }
        }
    }
    let (out, _, report) = inline_calls(&source, &["missing"]).unwrap();
    assert!(out.functions.is_empty());
    assert_eq!(report.kept_calls, 0);
}

fn walk(block: &Block, visit: &mut impl FnMut(&Statement)) {
    for s in block.iter() {
        visit(s);
        match s {
            Statement::Block(b) => walk(b, visit),
            Statement::If { accept, reject, .. } => {
                walk(accept, visit);
                walk(reject, visit);
            }
            Statement::Switch { cases, .. } => {
                for c in cases {
                    walk(&c.body, visit);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                walk(body, visit);
                walk(continuing, visit);
            }
            _ => {}
        }
    }
}
fn edges(f: &Function) -> Vec<Handle<Function>> {
    let mut calls = Vec::new();
    walk(&f.body, &mut |s| {
        if let Statement::Call { function, .. } = s {
            calls.push(*function)
        }
    });
    calls
}
fn expected_report(m: &Module, keep: &[&str]) -> (usize, usize, usize) {
    // Independent DAG algebra: sum costs per body, duplicate non-kept callees per
    // call site, and visit each reached kept function's body exactly once.
    let mut costs = Vec::<(usize, usize)>::new();
    let mut dependencies = Vec::<BTreeSet<usize>>::new();
    for (_, f) in m.functions.iter() {
        let mut cost = (0, 0);
        let mut live = BTreeSet::new();
        for h in edges(f) {
            live.insert(h.index());
            live.extend(dependencies[h.index()].iter().copied());
            if keep.contains(&m.functions[h].name.as_deref().unwrap()) {
                cost.1 += 1;
            } else {
                let c = costs[h.index()];
                cost.0 += 1 + c.0;
                cost.1 += c.1;
            }
        }
        costs.push(cost);
        dependencies.push(live);
    }
    let mut total = (0, 0);
    let mut live = BTreeSet::new();
    for e in &m.entry_points {
        for h in edges(&e.function) {
            live.insert(h.index());
            live.extend(dependencies[h.index()].iter().copied());
            if keep.contains(&m.functions[h].name.as_deref().unwrap()) {
                total.1 += 1;
            } else {
                let c = costs[h.index()];
                total.0 += 1 + c.0;
                total.1 += c.1;
            }
        }
    }
    let mut functions = 0;
    for i in live {
        let (h, f) = m.functions.iter().nth(i).unwrap();
        if keep.contains(&f.name.as_deref().unwrap()) {
            functions += 1;
            let c = costs[h.index()];
            total.0 += c.0;
            total.1 += c.1;
        }
    }
    (total.0, total.1, functions)
}

#[test]
fn shader_inline_every_fragment_validates_and_reports_independent_call_counts() {
    let group = |name| {
        shader::INLINE_GROUPS
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap()
            .1
    };
    let both: Vec<_> = group("glyph")
        .iter()
        .chain(group("shade"))
        .copied()
        .collect();
    for s in shader::ALL
        .into_iter()
        .filter(|s| s.stage() == naga::ShaderStage::Fragment)
    {
        let m = parse(s.runtime_source());
        for keep in [&[][..], group("glyph"), group("shade"), &both] {
            let want = expected_report(&m, keep);
            let (out, _, r) =
                inline_calls(&m, keep).unwrap_or_else(|e| panic!("{} {keep:?}: {e:#}", s.name()));
            validate(&out);
            assert_eq!(
                (r.inlined, r.kept_calls, r.functions),
                want,
                "{} {keep:?}",
                s.name()
            );
            let mut kept = 0;
            for f in out
                .functions
                .iter()
                .map(|(_, f)| f)
                .chain(out.entry_points.iter().map(|e| &e.function))
            {
                walk(&f.body, &mut |st| {
                    if let Statement::Call { function, .. } = st {
                        assert!(keep.contains(&out.functions[*function].name.as_deref().unwrap()));
                        kept += 1;
                    }
                });
            }
            assert_eq!(kept, r.kept_calls, "{} {keep:?}", s.name());
            assert_eq!(out.functions.len(), r.functions);
            assert!(
                out.functions
                    .iter()
                    .all(|(_, f)| keep.contains(&f.name.as_deref().unwrap()))
            );
        }
    }
}

#[test]
fn shader_inline_cache_probe_child() {
    if std::env::var_os("SHADER_INLINE_PROBE").is_none() {
        return;
    }
    // An invented adapter descriptor is enough; never request a device or adapter.
    let info = wgpu::AdapterInfo {
        backend: wgpu::Backend::Vulkan,
        name: "CPU contract fixture".into(),
        vendor: 0,
        device: 0,
        device_type: wgpu::DeviceType::Cpu,
        device_pci_bus_id: String::new(),
        driver: "fixture".into(),
        driver_info: String::new(),
        subgroup_min_size: 4,
        subgroup_max_size: 4,
        transient_saves_memory: None,
        limit_bucket: None,
    };
    let base = wgpu::util::pipeline_cache_key(&info).expect("Vulkan supports cache keys");
    let actual = pipeline_cache::disk_key(&info).unwrap();
    let keep = shader::inline_keep();
    let suffix = match keep {
        None => String::new(),
        Some(names) => format!(
            "-inline{}-{}",
            wgpu_backend::inline::VERSION,
            if names.is_empty() {
                "all".into()
            } else {
                names.join("+")
            }
        ),
    };
    assert_eq!(actual, format!("{base}{suffix}"));
    assert_eq!(
        shader::Shader::Voxel.inlined_key(),
        format!("{}{suffix}", shader::Shader::Voxel.name())
    );
    let next_key = format!("{base}{}", next_version_shader::inline_cache_suffix());
    if keep.is_some() {
        assert_ne!(actual, next_key, "VERSION must partition enabled caches");
    } else {
        assert_eq!(actual, next_key, "VERSION must not change disabled caches");
    }
    println!("CACHE_KEY={actual}");
}
fn cache_key(setting: &str) -> String {
    let output = std::process::Command::new("timeout")
        .args(["270"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "shader_inline::shader_inline_cache_probe_child", "--nocapture"])
        .env("SHADER_INLINE_PROBE", "1")
        .env("CUBARIUM_SHADER_INLINE", setting)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("CACHE_KEY="))
        .unwrap()
        .to_owned()
}
#[test]
fn shader_inline_cache_keys_partition_settings_as_sets_and_include_version() {
    let off = cache_key("off");
    let all = cache_key("all");
    let glyph = cache_key("glyph");
    let shade = cache_key("shade");
    assert_ne!(off, all);
    assert_ne!(all, glyph);
    assert_ne!(glyph, shade);
    // Keep is a set: reordering, duplication, and spelling a group as explicit
    // function names must reuse the cache, since they request identical IR.
    assert_eq!(cache_key("glyph,shade"), cache_key("shade+glyph+shade"));
    let names = shader::parse_inline("glyph,shade").unwrap().join(",");
    assert_eq!(cache_key(&names), cache_key("shade,glyph"));
    assert_eq!(off, cache_key("false"));
    assert!(all.ends_with(&format!("-inline{}-all", wgpu_backend::inline::VERSION)));
    assert_eq!(
        all,
        format!("{off}-inline{}-all", wgpu_backend::inline::VERSION)
    );
}
