//! WATER-U32: **the kernels' 64-bit arithmetic on u32 halves is Rust's u64.** No water kernel
//! uses a native u64 (`tests/it/no_native_u64.rs`): every 64-bit quantity is a `W64` (lo, hi) and
//! goes through `int64.wgsl`. This holds every helper the kernels use against Rust's u64 on the
//! device, exactly, over the rain's own operands (W5's reservation over its 262,144 sky cells,
//! the downpour fixture's 2^33 over 1,536, the brim world's 3,323 over 32, wardian's World 2's
//! reservation and its floored subtraction past 2^32), every ordered pair of boundary values
//! (0, 2^31, 2^32 - 1, 2^32, 2^63, u64::MAX, ...) and a spread of magnitudes from 1 bit to 64.
//! The f32 conversions are held to Rust's round-to-nearest `as f32` (Vulkan's integer to float
//! conversion is correctly rounded, which `f32_of64`'s sticky bit carries over to 64 bits).
//!
//! History: until WATER-U32 the kernels used native u64 with these helpers for min, max,
//! division and the floored subtraction, and this test also ran the builtins they replaced
//! (the 5090, NVIDIA 615.71, got u64 `min` and `/` wrong; wardian's RTX 3070, NVIDIA 615.78.08,
//! the floored subtraction). The water's device no longer has `SHADER_INT64`, so that half is
//! gone with the u64s.
//!
//! Needs a GPU: runs with `CUBARIUM_WATER_GPU_TESTS=1` (labd's 5090 lane), skips without it.

use std::time::Duration;
use wgpu::util::DeviceExt;

const ONE: u64 = 1 << 30;

/// What the kernel writes a case, in order (`a`, `b` u64; `bl` is `b`'s low half, `s` a shift).
const OPS: [&str; 17] = [
    "add64(a, b)",
    "add64_u32(a, bl)",
    "sub64(a, b)",
    "sub_floor64(a, b)",
    "min64(a, b)",
    "max64(a, b)",
    "div64(a, b)",
    "div64_u32(a, bl)",
    "mul32(al, bl)",
    "mul64_u32(a, bl)",
    "shl64(a, s)",
    "shr64(a, s)",
    "compares (lt le gt ge eq is_zero(a), a bit each)",
    "rows64(al)",
    "sat_u32(a)",
    "f32_of64(a) bits",
    "diff_f32(a, b) bits",
];

/// The shift a case uses: 0..=69, so past 64 is in the set.
fn shift(b: u64) -> u32 {
    (b as u32) % 70
}

fn expected(a: u64, b: u64) -> [u64; 17] {
    let (al, bl) = (u64::from(a as u32), b as u32);
    let s = shift(b);
    let cmp = [a < b, a <= b, a > b, a >= b, a == b, a == 0].iter().enumerate().fold(0u64, |m, (i, &t)| m | (u64::from(t) << i));
    let diff = if a >= b { (a - b) as f32 } else { -((b - a) as f32) };
    [
        a.wrapping_add(b),
        a.wrapping_add(u64::from(bl)),
        a.wrapping_sub(b),
        a.saturating_sub(b),
        a.min(b),
        a.max(b),
        a.checked_div(b).unwrap_or(0),
        a.checked_div(u64::from(bl)).unwrap_or(0),
        al * u64::from(bl),
        a.wrapping_mul(u64::from(bl)),
        if s >= 64 { 0 } else { a << s },
        if s >= 64 { 0 } else { a >> s },
        cmp,
        al * ONE,
        a.min(u64::from(u32::MAX)),
        u64::from((a as f32).to_bits()),
        u64::from(diff.to_bits()),
    ]
}

const PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> cases: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> out: array<vec2<u32>>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if k >= arrayLength(&cases) {
        return;
    }
    let e = cases[k];
    let a = W64(e.x, e.y);
    let b = W64(e.z, e.w);
    let s = e.z % 70u;
    let o = k * 17u;
    out[o] = add64(a, b);
    out[o + 1u] = add64_u32(a, b.x);
    out[o + 2u] = sub64(a, b);
    out[o + 3u] = sub_floor64(a, b);
    out[o + 4u] = min64(a, b);
    out[o + 5u] = max64(a, b);
    out[o + 6u] = div64(a, b);
    out[o + 7u] = div64_u32(a, b.x);
    out[o + 8u] = mul32(a.x, b.x);
    out[o + 9u] = mul64_u32(a, b.x);
    out[o + 10u] = shl64(a, s);
    out[o + 11u] = shr64(a, s);
    var m = 0u;
    m = m | select(0u, 1u, lt64(a, b));
    m = m | select(0u, 2u, le64(a, b));
    m = m | select(0u, 4u, gt64(a, b));
    m = m | select(0u, 8u, ge64(a, b));
    m = m | select(0u, 16u, eq64(a, b));
    m = m | select(0u, 32u, is_zero64(a));
    out[o + 12u] = w64(m);
    out[o + 13u] = rows64(a.x);
    out[o + 14u] = w64(sat_u32(a));
    out[o + 15u] = w64(bitcast<u32>(f32_of64(a)));
    out[o + 16u] = w64(bitcast<u32>(diff_f32(a, b)));
}
"#;

/// The operands: the rain's own, every ordered pair of boundary values, then a spread (a fixed
/// LCG).
fn cases() -> Vec<(u64, u64)> {
    let mut v = vec![
        (7_881_299_347, 262_144),
        (1 << 33, 1536),
        (3323, 32),
        (0, 1 << 33),
        (0, 3323),
        (30_064, ONE),
        (ONE, 30_064),
        (5_592_405, ONE),
        (u64::MAX, 3),
        ((1 << 40) + 5, (1 << 33) + 7),
        // wardian's World 2: its rain's reservation, and the floored subtraction past 2^32.
        (923_589_767, 1),
        ((5 << 32) + 77, 923_589_767 | (1 << 33)),
        (923_589_767 | (1 << 33), (5 << 32) + 77),
        (7 * ONE, 7),
        // f32 rounding: a tie to even either way, and one just past a tie (the sticky bit).
        ((1 << 40) + (1 << 16), 0),
        ((1 << 40) + (3 << 16), 0),
        ((1 << 40) + (1 << 16) + 1, 0),
        ((1 << 63) + (1 << 39), 0),
        ((1 << 63) + (1 << 39) + 1, 0),
    ];
    let edges = [
        0u64,
        1,
        2,
        (1 << 31) - 1,
        1 << 31,
        u64::from(u32::MAX),
        1 << 32,
        (1 << 32) + 1,
        ONE,
        1 << 33,
        (1 << 62) + 12_345,
        (1 << 63) - 1,
        1 << 63,
        u64::MAX - 1,
        u64::MAX,
        923_589_767,
        (5 << 32) + 77,
    ];
    for &a in &edges {
        for &b in &edges {
            v.push((a, b));
        }
    }
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        s
    };
    for k in 0..2048u32 {
        let (ra, rb) = (next(), next());
        // Magnitudes from 1 bit to 64, a and b independently.
        v.push((ra >> (k % 64), rb >> ((k * 7 + 3) % 64)));
    }
    v
}

#[test]
fn the_kernels_64_bit_halves_are_the_cpus_u64() {
    // The probe module validates with no 64-bit integers, device or not.
    let src = format!("{}\n{PROBE}", cubarium_water_gpu::int64_source());
    let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return;
    }
    let gpu = cubarium_water_gpu::Gpu::open(false).expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let cases = cases();
    let words: Vec<u32> = cases.iter().flat_map(|&(a, b)| [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]).collect();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("int64 probe"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("int64 probe"),
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let inb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cases"),
        contents: bytemuck::cast_slice(&words),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let out_bytes = (cases.len() * OPS.len() * 8) as u64;
    let outb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("out"),
        size: out_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size: out_bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("int64 probe"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: inb.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: outb.as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("int64 probe") });
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("int64 probe"), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&outb, 0, &read, 0, out_bytes);
    let sub = queue.submit([enc.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait { submission_index: Some(sub), timeout: Some(Duration::from_secs(60)) })
        .expect("the probe finishes");
    gpu.check().expect("no device errors");
    let got: Vec<u64> = {
        let view = read.slice(..).get_mapped_range().expect("mapped");
        let w: &[u32] = bytemuck::cast_slice(&view);
        w.chunks_exact(2).map(|p| u64::from(p[0]) | (u64::from(p[1]) << 32)).collect()
    };

    let mut bad = Vec::new();
    for (k, &(a, b)) in cases.iter().enumerate() {
        let want = expected(a, b);
        for (j, op) in OPS.iter().enumerate() {
            let g = got[k * OPS.len() + j];
            if g != want[j] {
                bad.push(format!("{op} with a = {a:#x}, b = {b:#x}: device {g:#x}, CPU {:#x}", want[j]));
            }
        }
    }
    eprintln!("64-bit halves on {} ({}): {} cases x {} ops, {} differ", gpu.name, gpu.driver, cases.len(), OPS.len(), bad.len());
    bad.truncate(40);
    assert!(bad.is_empty(), "the helpers differ from Rust's u64:\n{}", bad.join("\n"));
}
