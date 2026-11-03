//! GPU-WATER-RAIN: **the kernels' u64 arithmetic is the CPU's.** Every u64 min, max, division and
//! subtraction floored at zero in the water's kernels goes through `int64.wgsl` (`min64`,
//! `max64`, `div64`, `sub_floor64`); this holds them
//! against Rust's u64 on the device, exactly, over hand-picked operands (the rain's own: W5's
//! reservation over its 262,144 sky cells, the downpour fixture's 2^33 over 1,536, the brim
//! world's 3,323 over 32, a zero against a reservation past 2^32, wardian's World 2's
//! reservation) and a spread of magnitudes
//! from 1 to 2^64 - 1.
//!
//! It also runs the WGSL builtins the helpers replace (`min`, `max`, `/` on u64, and the rain's
//! old `min(a / b, u64(ONE))`, and the floored subtraction in the forms the kernels used to
//! write it) on the same operands and prints every one that differs from the CPU, as
//! `builtin ... differs` lines and one `builtins:` summary. Those lines are the evidence for why
//! the helpers exist (the rain's share came out a whole cell on the 5090; on wardian's RTX 3070,
//! NVIDIA 615.78.08, `a - min64(a, b)` lost its high half and flooded a world); the test asserts
//! only the helpers, since what a driver does with a builtin is not this crate's law.
//!
//! Needs a GPU: runs with `CUBARIUM_WATER_GPU_TESTS=1` (labd's 5090 lane), skips without it.

use std::time::Duration;
use wgpu::util::DeviceExt;

const ONE: u64 = 1 << 30;

/// What the kernel writes a case, in order.
const OPS: [&str; 11] = [
    "min64(a, b)",
    "max64(a, b)",
    "div64(a, b)",
    "min64(div64(a, b), ONE)",
    "sub_floor64(a, b)",
    "builtin min(a, b)",
    "builtin max(a, b)",
    "builtin a / b",
    "builtin min(a / b, u64(ONE))",
    "builtin a - min64(a, b)",
    "builtin if b >= a { 0 } else { a - b }",
];

/// The ops before this are the helpers (asserted); the rest are builtins (reported).
const HELPERS: usize = 5;

fn expected(a: u64, b: u64) -> [u64; 11] {
    let q = a / b;
    let d = a.saturating_sub(b);
    [a.min(b), a.max(b), q, q.min(ONE), d, a.min(b), a.max(b), q, q.min(ONE), d, d]
}

const PROBE: &str = r#"
const ONE: u32 = 1073741824u;
@group(0) @binding(0) var<storage, read> cases: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> out: array<vec2<u32>>;

fn split(v: u64) -> vec2<u32> {
    return vec2<u32>(u32(v & 0xfffffffflu), u32(v >> 32u));
}

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if k >= arrayLength(&cases) {
        return;
    }
    let e = cases[k];
    let a = u64(e.x) | (u64(e.y) << 32u);
    let b = u64(e.z) | (u64(e.w) << 32u);
    let o = k * 11u;
    out[o] = split(min64(a, b));
    out[o + 1u] = split(max64(a, b));
    out[o + 2u] = split(div64(a, b));
    out[o + 3u] = split(min64(div64(a, b), u64(ONE)));
    out[o + 4u] = split(sub_floor64(a, b));
    out[o + 5u] = split(min(a, b));
    out[o + 6u] = split(max(a, b));
    out[o + 7u] = split(a / b);
    out[o + 8u] = split(min(a / b, u64(ONE)));
    out[o + 9u] = split(a - min64(a, b));
    var d = 0lu;
    if b < a {
        d = a - b;
    }
    out[o + 10u] = split(d);
}
"#;

/// The operands: the rain's own, edges, then a spread (a fixed LCG; every b > 0).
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
        (ONE, ONE),
        (u64::MAX, 3),
        (u64::MAX, u64::MAX),
        ((1 << 40) + 5, (1 << 33) + 7),
        (1 << 63, 1),
        (1, 1),
        // wardian's World 2: its rain's reservation, and the floored subtraction past 2^32.
        (923_589_767, 1),
        ((5 << 32) + 77, 923_589_767 | (1 << 33)),
        (923_589_767 | (1 << 33), (5 << 32) + 77),
        (7 * ONE, 7),
        (u64::from(u32::MAX), u64::from(u32::MAX) + 1),
    ];
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        s
    };
    for k in 0..240u32 {
        let (ra, rb) = (next(), next());
        // Magnitudes from 1 bit to 64, a and b independently.
        let a = ra >> (k % 64);
        let b = (rb >> ((k * 7 + 3) % 64)).max(1);
        v.push((a, b));
    }
    v
}

#[test]
fn the_kernels_u64_min_max_and_division_are_the_cpus() {
    // The probe module validates with 64-bit integers, device or not.
    let src = format!("{}\n{PROBE}", cubarium_water_gpu::int64_source());
    let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::SHADER_INT64)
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

    let mut helper_bad = Vec::new();
    let mut builtin_bad = [0usize; OPS.len() - HELPERS];
    for (k, &(a, b)) in cases.iter().enumerate() {
        let want = expected(a, b);
        for (j, op) in OPS.iter().enumerate() {
            let g = got[k * OPS.len() + j];
            if g == want[j] {
                continue;
            }
            if j < HELPERS {
                helper_bad.push(format!("{op} with a = {a}, b = {b}: device {g}, CPU {}", want[j]));
            } else {
                builtin_bad[j - HELPERS] += 1;
                if builtin_bad[j - HELPERS] <= 8 {
                    eprintln!("builtin {op} differs with a = {a}, b = {b}: device {g}, CPU {}", want[j]);
                }
            }
        }
    }
    eprintln!(
        "builtins on {} ({}), {} cases: {}",
        gpu.name,
        gpu.driver,
        cases.len(),
        OPS[HELPERS..].iter().zip(builtin_bad).map(|(op, n)| format!("{op} {n} differ")).collect::<Vec<_>>().join("; ")
    );
    assert!(helper_bad.is_empty(), "the helpers differ from the CPU:\n{}", helper_bad.join("\n"));
}
