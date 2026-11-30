//! WATER-U32, independent pass: **the hand-written 64-bit helpers hold at the edges a spread
//! of operands rarely reaches, the 64-bit counters carry exactly under contention, and nothing
//! the device is handed needs 64-bit integers.** Expectations are Rust's: `as f32`
//! (round to nearest, ties to even), `i64` subtraction then `as f32` for `diff_f32`,
//! `checked_shl` / `checked_shr` (0 past 63), `checked_div` (0 for /0), `wrapping_*`,
//! `saturating_sub`, and wrapping u64 sums for the counters.
//!
//! What `gpu_int64.rs` does not reach: every f32 exponent's tie, tie +- 1 and in-window
//! rounding bits (the sticky bit at each shift `f32_of64` takes); shift counts past 69 (a
//! helper masking the count to 6 bits); divisors with a high half next to the dividend and
//! remainders past 2^63 or 2^31 (the top-bit path of both long divisions); `diff_f32` on
//! operands past 2^63 whose difference is small; and `glob_add64` (common.wgsl) under 65,536
//! concurrent adders whose low halves overflow.
//!
//! The device halves need a GPU: they run with `CUBARIUM_WATER_GPU_TESTS=1`, skip without it.
//! The probe modules and the water's SPIR-V are checked on the CPU either way.

use std::time::Duration;
use wgpu::util::DeviceExt;

const COMMON: &str = include_str!("../../src/shaders/common.wgsl");

fn gpu_tests() -> bool {
    let on = std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() == Some("1");
    if !on {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
    }
    on
}

fn validate_empty(src: &str) -> (naga::Module, naga::valid::ModuleInfo) {
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("needs a capability: {}", e.emit_to_string(src)));
    (module, info)
}

// ------------------------------------------------------------------ helper edges

/// The ops the edge probe runs, by number (the probe's `switch`).
#[derive(Clone, Copy, Debug)]
enum Op {
    F32Of64 = 0,
    DiffF32 = 1,
    Shl = 2,
    Shr = 3,
    Div = 4,
    DivU32 = 5,
    Mul32 = 6,
    Mul64U32 = 7,
    Sub = 8,
    SubFloor = 9,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    op: Op,
    a: u64,
    b: u64,
    s: u32,
}

/// Rust's answer, as a 64-bit word (f32 results as their bits).
fn want(c: &Case) -> u64 {
    let (a, b, bl) = (c.a, c.b, c.b as u32);
    match c.op {
        Op::F32Of64 => u64::from((a as f32).to_bits()),
        Op::DiffF32 => u64::from((((a as i64).wrapping_sub(b as i64)) as f32).to_bits()),
        Op::Shl => a.checked_shl(c.s).unwrap_or(0),
        Op::Shr => a.checked_shr(c.s).unwrap_or(0),
        Op::Div => a.checked_div(b).unwrap_or(0),
        Op::DivU32 => a.checked_div(u64::from(bl)).unwrap_or(0),
        Op::Mul32 => u64::from(a as u32) * u64::from(bl),
        Op::Mul64U32 => a.wrapping_mul(u64::from(bl)),
        Op::Sub => a.wrapping_sub(b),
        Op::SubFloor => a.saturating_sub(b),
    }
}

/// `diff_f32`'s stated domain: the i64 difference does not overflow (true of every head the
/// kernels compare, `row * 2^30 + fill`). Past it see the report: the helper is sign and
/// magnitude, not the wrapped i64.
fn diff_in_domain(a: u64, b: u64) -> bool {
    if a >= b { a - b < 1 << 63 } else { b - a <= 1 << 63 }
}

fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    let mut push = |op, a, b, s| v.push(Case { op, a, b, s });

    // f32_of64 at every exponent 24..=63: a tie to even (down), a tie from an odd mantissa (up),
    // one under and one over the tie (the over by the lowest bit, which for exponents past 31
    // lies under the top 32 bits: only the sticky bit carries it), and the tie plus the lowest
    // bit inside the top-32 window.
    let mut floats = vec![u64::MAX, u64::MAX - 1, 1u64 << 63, (1u64 << 63) - 1, (1 << 24) + 1, (1 << 53) + 1];
    for e in 24..=63u32 {
        let m = 1u64 << e;
        let ulp = 1u64 << (e - 23);
        let half = ulp >> 1;
        floats.extend([m, m + half, m + ulp + half, m + half - 1, m + half + 1, m + ulp + half - 1, m + ulp + half + 1]);
        if e >= 31 {
            floats.push(m + half + (1 << (e - 31)));
        }
        // The top of the exponent's range: all mantissa bits set, then the tie up to 2^(e+1).
        let top = (m << 1).wrapping_sub(ulp);
        floats.extend([top, top + half, top + half - 1]);
    }
    for &a in &floats {
        push(Op::F32Of64, a, 0, 0);
        // diff_f32 is f32_of64 with a sign: both orders, while in its domain.
        for (x, y) in [(a, 0), (0, a)] {
            if diff_in_domain(x, y) {
                push(Op::DiffF32, x, y, 0);
            }
        }
    }
    // diff_f32: small differences of operands past 2^63 (an i64 view would see them negative),
    // the domain's ends, equal operands (+0, never -0), and a rounding tie away from zero.
    let h = 1u64 << 63;
    for (a, b) in [
        (h + 3, h - 2),
        (h - 2, h + 3),
        (u64::MAX, u64::MAX - 5),
        (u64::MAX - 5, u64::MAX),
        (u64::MAX, h),
        (h, u64::MAX),
        (h - 1, 0),
        (0, h),
        (1, h + 1),
        (h, 1),
        (77, 77),
        (u64::MAX, u64::MAX),
        (0, 0),
        ((1 << 50) + (1 << 26) + 9, 9),
        (9, (1 << 50) + (1 << 26) + 9),
        ((1 << 50) + (1 << 26) + 10, 9),
        (9, (1 << 50) + (1 << 26) + 10),
    ] {
        assert!(diff_in_domain(a, b), "{a:#x} - {b:#x} is past diff_f32's domain");
        push(Op::DiffF32, a, b, 0);
    }

    // Shifts at both halves' edges and counts far past 63 (0 for all of them).
    let shifts = [0u32, 1, 2, 30, 31, 32, 33, 34, 62, 63, 64, 65, 70, 95, 96, 127, 128, 129, 1 << 31, (1 << 31) | 32, u32::MAX];
    for &a in &[u64::MAX, 0x8000_0000_0000_0001, 0x0000_0001_8000_0001, 0xdead_beef_0123_4567, 1, 1 << 31, 1 << 32] {
        for &s in &shifts {
            push(Op::Shl, a, 0, s);
            push(Op::Shr, a, 0, s);
        }
    }

    // div64 by divisors with a high half: next to the dividend, and with the remainder past
    // 2^63 (the remainder's top bit is what keeps the long division from wrapping).
    let divisors = [
        1u64 << 32,
        (1 << 32) + 1,
        (1 << 33) - 1,
        0x0000_0001_ffff_ffff,
        0x1234_5678_9abc_def1,
        (1 << 62) + 1,
        (1 << 63) - 1,
        1 << 63,
        (1 << 63) + 1,
        0xc000_0000_0000_0001,
        0xffff_ffff_0000_0000,
        u64::MAX - 1,
        u64::MAX,
    ];
    for &b in &divisors {
        let q_max = u64::MAX / b;
        let mut dividends = vec![b - 1, b, b.wrapping_add(1), u64::MAX, u64::MAX - 1, q_max * b, q_max * b - 1, q_max * b + (b - 1).min(u64::MAX - q_max * b)];
        if let Some(two) = b.checked_mul(2) {
            dividends.extend([two - 1, two, two + 1]);
        }
        for a in dividends {
            push(Op::Div, a, b, 0);
        }
    }
    // div64 / div64_u32 by u32 divisors past 2^31: a high half equal to and one under the
    // divisor, the low half all ones (the largest remainders), and by 0.
    for &d in &[1u32, 3, (1 << 31) - 1, 1 << 31, (1 << 31) + 1, 0xffff_fffe, u32::MAX] {
        let d64 = u64::from(d);
        for a in [u64::MAX, (d64 << 32) | (d64 - 1), ((d64 - 1) << 32) | 0xffff_ffff, (d64 << 32) | 0xffff_ffff, d64 << 32, (d64 << 32) - 1] {
            push(Op::DivU32, a, d64, 0);
            push(Op::Div, a, d64, 0);
        }
    }
    for a in [0, 1, u64::MAX, 1 << 32] {
        push(Op::DivU32, a, 1 << 32, 0); // low half 0: /0 by the u32 divisor
        push(Op::Div, a, 0, 0);
    }

    // Products whose 16-bit partial sums carry.
    for (a, b) in [
        (0xffff_ffffu64, 0xffff_ffffu64),
        (0xffff_0001, 0xffff_0001),
        (0x0001_ffff, 0xffff_0001),
        (0xffff_ffff, 0x0001_0001),
        (0x8000_0000, 0x8000_0000),
        (0xffff_8000, 0x8000_ffff),
    ] {
        push(Op::Mul32, a, b, 0);
        push(Op::Mul64U32, a | 0xffff_ffff_0000_0000, b, 0);
        push(Op::Mul64U32, u64::MAX, b, 0);
    }

    // The wrapping subtraction against the floored one: a borrow from the high half, a wrap
    // to the top, equal operands.
    for (a, b) in [(1u64 << 32, 1u64), (1, 1 << 32), (0, 1), (0, u64::MAX), (u64::MAX, u64::MAX), ((5 << 32) + 1, (4 << 32) + 2), ((4 << 32) + 2, (5 << 32) + 1)] {
        push(Op::Sub, a, b, 0);
        push(Op::SubFloor, a, b, 0);
    }
    v
}

const EDGE_PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> cases: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> out: array<vec2<u32>>;

@compute @workgroup_size(64)
fn edges(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if 2u * k + 1u >= arrayLength(&cases) {
        return;
    }
    let e = cases[2u * k];
    let op = cases[2u * k + 1u].x;
    let s = cases[2u * k + 1u].y;
    let a = W64(e.x, e.y);
    let b = W64(e.z, e.w);
    var r = W64(0xa5a5a5a5u, 0x5a5a5a5au);
    switch op {
        case 0u: { r = w64(bitcast<u32>(f32_of64(a))); }
        case 1u: { r = w64(bitcast<u32>(diff_f32(a, b))); }
        case 2u: { r = shl64(a, s); }
        case 3u: { r = shr64(a, s); }
        case 4u: { r = div64(a, b); }
        case 5u: { r = div64_u32(a, b.x); }
        case 6u: { r = mul32(a.x, b.x); }
        case 7u: { r = mul64_u32(a, b.x); }
        case 8u: { r = sub64(a, b); }
        case 9u: { r = sub_floor64(a, b); }
        default: {}
    }
    out[k] = r;
}
"#;

fn edge_source() -> String {
    format!("{}\n{EDGE_PROBE}", cubarium_water_gpu::int64_source())
}

// ------------------------------------------------------------------ counters

/// One function of common.wgsl, as written there (from `fn name(` to its closing brace).
fn common_fn(name: &str) -> &'static str {
    let start = COMMON.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("common.wgsl has no fn {name}"));
    let len = COMMON[start..].find("\n}\n").unwrap_or_else(|| panic!("fn {name} does not close")) + 3;
    &COMMON[start..start + len]
}

const ADDERS: usize = 65_536;
/// glob's words: counters at (0, 1), (2, 3), (4, 5), (6, 7); 8.. must stay as set.
const GLOB_WORDS: usize = 64;
const SENTINEL: u32 = 0xa5a5_a5a5;

const ADD_PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> n_in: array<u32>;
@group(0) @binding(1) var<storage, read_write> glob: array<atomic<u32>, 64>;

@compute @workgroup_size(64)
fn adders(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if k >= n_in[0] {
        return;
    }
    let h = k * 2654435761u;
    // Low halves near the top: nearly every add carries into the high word.
    glob_add64(0u, 1u, W64(0xf0000000u | (h >> 8u), k % 3u));
    // u32-only values: the high word grows by carries alone.
    glob_add64(2u, 3u, w64(0xffffffffu - (k & 1u)));
    // A high half of all ones: the total wraps past 2^64 (a carry onto it adds 0).
    glob_add64(4u, 5u, W64(h, 0xffffffffu));
    // Every other value zero (skipped), the rest 2^31.
    glob_add64(6u, 7u, W64(select(0u, 0x80000000u, (k & 1u) == 1u), 0u));
}
"#;

fn add_source() -> String {
    format!("{}\n{ADD_PROBE}\n{}\n", cubarium_water_gpu::int64_source(), common_fn("glob_add64"))
}

fn glob_init() -> Vec<u32> {
    let mut g = vec![SENTINEL; GLOB_WORDS];
    // Counter 0 starts one add short of a carry; the others at 0, 0, and just under 2^64.
    g[..8].copy_from_slice(&[0xffff_fff0, 5, 0, 0, 0xffff_ffff, 0xffff_ffff, 0, 0]);
    g
}

/// The four counters' Rust totals (wrapping u64 sums from glob_init's starts).
fn add_want() -> [u64; 4] {
    let g = glob_init();
    let mut t: [u64; 4] = std::array::from_fn(|i| u64::from(g[2 * i]) | (u64::from(g[2 * i + 1]) << 32));
    for k in 0..ADDERS as u32 {
        let h = k.wrapping_mul(2_654_435_761);
        let vals = [
            u64::from(0xf000_0000 | (h >> 8)) | (u64::from(k % 3) << 32),
            u64::from(0xffff_ffff - (k & 1)),
            u64::from(h) | (0xffff_ffffu64 << 32),
            if k & 1 == 1 { 1 << 31 } else { 0 },
        ];
        for (ti, v) in t.iter_mut().zip(vals) {
            *ti = ti.wrapping_add(v);
        }
    }
    t
}

// ------------------------------------------------------------------ device

/// Runs `entry` over `invocations` (workgroups of 64) with binding 0 = `input` (read) and
/// binding 1 = `out` (read-write, starting as given), and returns binding 1 afterwards.
fn run(gpu: &cubarium_water_gpu::Gpu, src: String, entry: &str, input: &[u32], out: &[u32], invocations: usize) -> Vec<u32> {
    let (device, queue) = (&gpu.device, &gpu.queue);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(entry), source: wgpu::ShaderSource::Wgsl(src.into()) });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: None,
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    });
    let inb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("in"), contents: bytemuck::cast_slice(input), usage: wgpu::BufferUsages::STORAGE });
    let outb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("out"),
        contents: bytemuck::cast_slice(out),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let bytes = (out.len() * 4) as u64;
    let read = device.create_buffer(&wgpu::BufferDescriptor { label: Some("read"), size: bytes, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(entry),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: inb.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: outb.as_entire_binding() }],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(entry) });
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(entry), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((invocations as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&outb, 0, &read, 0, bytes);
    let sub = queue.submit([enc.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait { submission_index: Some(sub), timeout: Some(Duration::from_secs(60)) })
        .unwrap_or_else(|e| panic!("{entry} did not finish within 60 s: {e:?}"));
    gpu.check().expect("no device errors");
    let view = read.slice(..).get_mapped_range().expect("mapped");
    bytemuck::cast_slice::<u8, u32>(&view).to_vec()
}

fn open() -> cubarium_water_gpu::Gpu {
    cubarium_water_gpu::Gpu::open(false).expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device")
}

// ------------------------------------------------------------------ tests

#[test]
fn the_probes_validate_with_no_capabilities() {
    validate_empty(&edge_source());
    validate_empty(&add_source());
    // The counter probe runs common.wgsl's own glob_add64, not a copy.
    assert!(common_fn("glob_add64").contains("atomicAdd(&glob[lo]"), "{}", common_fn("glob_add64"));
}

/// The 64-bit integer capabilities and types in a SPIR-V module, and how many integer types it
/// declares at all.
fn spirv_wide(words: &[u32]) -> (Vec<String>, usize) {
    const OP_CAPABILITY: u32 = 17;
    const OP_TYPE_INT: u32 = 21;
    const CAP_INT64: u32 = 11;
    const CAP_INT64_ATOMICS: u32 = 12;
    assert_eq!(words[0], 0x0723_0203, "SPIR-V magic");
    let (mut i, mut bad, mut ints) = (5usize, Vec::new(), 0usize);
    while i < words.len() {
        let (count, op) = ((words[i] >> 16) as usize, words[i] & 0xffff);
        assert!(count > 0 && i + count <= words.len(), "malformed instruction at word {i}");
        if op == OP_CAPABILITY && matches!(words[i + 1], CAP_INT64 | CAP_INT64_ATOMICS) {
            bad.push(format!("OpCapability {}", words[i + 1]));
        }
        if op == OP_TYPE_INT {
            ints += 1;
            if words[i + 2] != 32 {
                bad.push(format!("OpTypeInt width {} signed {}", words[i + 2], words[i + 3]));
            }
        }
        i += count;
    }
    (bad, ints)
}

fn spirv(module: &naga::Module, info: &naga::valid::ModuleInfo) -> Vec<u32> {
    naga::back::spv::write_vec(module, info, &naga::back::spv::Options::default(), None).expect("SPIR-V")
}

/// What a driver is handed: naga's SPIR-V for the whole water module declares no `Int64`
/// capability and no 64-bit integer type (a backend lowering one in would need the feature).
#[test]
fn the_waters_spirv_has_no_64_bit_integers() {
    // The walk sees a u64 when there is one.
    let wide = "@group(0) @binding(0) var<storage, read_write> o: array<u32>;\n@compute @workgroup_size(1) fn m() { o[0] = u32(u64(o[1]) >> 3u); }";
    let module = naga::front::wgsl::parse_str(wide).expect("parses");
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("validates");
    let (bad, _) = spirv_wide(&spirv(&module, &info));
    assert!(bad.iter().any(|b| b == "OpCapability 11") && bad.iter().any(|b| b.starts_with("OpTypeInt width 64")), "the walk misses a u64: {bad:?}");

    let src = cubarium_water_gpu::shader_source();
    let (module, info) = validate_empty(&src);
    let (bad, ints) = spirv_wide(&spirv(&module, &info));
    assert!(ints > 0, "the walk found no integer types at all (the parse is wrong)");
    assert!(bad.is_empty(), "the water's SPIR-V needs 64-bit integers: {bad:?}");
}

#[test]
fn the_waters_device_asks_for_no_shader_int64() {
    if !gpu_tests() {
        return;
    }
    let gpu = open();
    assert!(!gpu.device.features().contains(wgpu::Features::SHADER_INT64), "Gpu::open requested SHADER_INT64 on {}", gpu.name);
    assert!(!gpu.device.features().contains(wgpu::Features::SHADER_INT64_ATOMIC_ALL_OPS), "Gpu::open requested 64-bit atomics on {}", gpu.name);
}

#[test]
fn the_helpers_edges_are_rusts_u64_on_the_device() {
    let src = edge_source();
    validate_empty(&src);
    let cases = cases();
    if !gpu_tests() {
        return;
    }
    let gpu = open();
    let words: Vec<u32> = cases.iter().flat_map(|c| [c.a as u32, (c.a >> 32) as u32, c.b as u32, (c.b >> 32) as u32, c.op as u32, c.s, 0, 0]).collect();
    let got = run(&gpu, src, "edges", &words, &vec![0u32; cases.len() * 2], cases.len());
    let mut bad = Vec::new();
    for (k, c) in cases.iter().enumerate() {
        let g = u64::from(got[2 * k]) | (u64::from(got[2 * k + 1]) << 32);
        let w = want(c);
        if g != w {
            let note = match c.op {
                Op::F32Of64 | Op::DiffF32 => format!(" ({} vs {})", f32::from_bits(g as u32), f32::from_bits(w as u32)),
                _ => String::new(),
            };
            bad.push(format!("{:?} a = {:#x}, b = {:#x}, s = {}: device {g:#x}, Rust {w:#x}{note}", c.op, c.a, c.b, c.s));
        }
    }
    eprintln!("helper edges on {} ({}): {} cases, {} differ", gpu.name, gpu.driver, cases.len(), bad.len());
    bad.truncate(40);
    assert!(bad.is_empty(), "the helpers differ from Rust at the edges:\n{}", bad.join("\n"));
}

#[test]
fn glob_add64_totals_are_exact_under_concurrent_adders() {
    let src = add_source();
    validate_empty(&src);
    let want = add_want();
    if !gpu_tests() {
        return;
    }
    let gpu = open();
    let got = run(&gpu, src, "adders", &[ADDERS as u32], &glob_init(), ADDERS);
    for (i, &w) in want.iter().enumerate() {
        let g = u64::from(got[2 * i]) | (u64::from(got[2 * i + 1]) << 32);
        assert_eq!(g, w, "counter {i} after {ADDERS} concurrent adds: device {g:#x}, Rust {w:#x}");
    }
    let touched: Vec<usize> = (8..GLOB_WORDS).filter(|&i| got[i] != SENTINEL).collect();
    assert!(touched.is_empty(), "glob words outside the counters changed: {touched:?}");
}
