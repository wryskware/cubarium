//! Independent CORE-3070 oracle: main function bodies versus the rewrite on hand-built
//! inputs. No image/world goldens, no implementer test expectations, no GPU fallback.
//! Resource reads alone are replaced by deterministic fixtures in BOTH arms. Geometry
//! helpers and all target control-flow statements are verbatim. Every returned field
//! and private side effect is serialized explicitly (no struct padding comparison).
//!
//! Static gaps in the supplied captures: app_look uses Mesh4 + Hardware, without
//! a slicer; rcProbeAt/From belong to the ray primary/refine, rcSkyRay to the cut
//! fan, and mrPlantSun to MR_SUN=3 (Hardware uses 1). The fog/mesh shade/mirror
//! helpers can be shared by reached paths; do not claim they are wholly absent.
//! Their grids force particle-depth segments, extra shades and close/fallback
//! reflections independently of the saved world's contents.

use std::collections::HashSet;

const MAIN: &str = include_str!("../core_3070/main.wgsl");
const COMMON: &str = include_str!("../core_3070/common.wgsl");
const TYPES: &str = include_str!("../core_3070/types.wgsl");
const WORDS: usize = 128;
macro_rules! shader {
    ($file:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/shaders/",
            $file,
            ".wgsl"
        ))
    };
}
const TARGETS: &[(&str, &str)] = &[
    ("mrPlantSun", shader!("mesh_rtx")),
    ("mrRun", shader!("mesh_rtx")),
    ("msShade", shader!("mesh_shade")),
    ("rcFirst", shader!("rcore")),
    ("rcSun", shader!("rcore")),
    ("rcSkyRay", shader!("rcore")),
    ("rcSolidFace", shader!("rcore")),
    ("rcProbeFrom", shader!("rcore")),
    ("rcProbeAt", shader!("rcore")),
    ("skFogSpan", shader!("rcore_sky")),
    ("rcWaterWalk", shader!("rcore_water")),
    ("rcColumnSurface", shader!("rcore_water")),
    ("mwMirror", shader!("rcore_water_pass")),
    ("mwFloorCode", shader!("rcore_water_pass")),
    ("tbAsk", shader!("rcore_water_pass")),
    ("mwTermsOf", shader!("rcore_water_pass")),
    ("rcReflectHit", shader!("rcore_water_rtx")),
    ("surfaceNear", shader!("voxel")),
    ("cellEntry", shader!("world")),
];

struct Group {
    name: &'static str,
    names: &'static [&'static str],
    fixture: &'static str,
    cases: u32,
}
const GROUPS: &[Group] = &[
    Group {
        name: "walks",
        names: &[
            "rcFirst",
            "rcSun",
            "mrPlantSun",
            "mrRun",
            "rcSkyRay",
            "surfaceNear",
            "rcColumnSurface",
            "cellEntry",
        ],
        fixture: include_str!("../core_3070/walks.wgsl"),
        cases: 8192,
    },
    Group {
        name: "probes",
        names: &["rcProbeAt", "rcProbeFrom"],
        fixture: include_str!("../core_3070/probes.wgsl"),
        cases: 8192,
    },
    Group {
        name: "fog",
        names: &["skFogSpan"],
        fixture: include_str!("../core_3070/fog.wgsl"),
        cases: 1260,
    },
    Group {
        name: "shade",
        names: &["rcSolidFace", "msShade"],
        fixture: include_str!("../core_3070/shade.wgsl"),
        cases: 8192,
    },
    Group {
        name: "water",
        names: &["rcWaterWalk"],
        fixture: include_str!("../core_3070/water.wgsl"),
        cases: 8192,
    },
    Group {
        name: "mirrors",
        names: &["rcReflectHit", "mwMirror"],
        fixture: include_str!("../core_3070/mirrors.wgsl"),
        cases: 7200,
    },
    Group {
        name: "terms",
        names: &["mwTermsOf"],
        fixture: include_str!("../core_3070/terms.wgsl"),
        cases: 2048,
    },
    Group {
        name: "tables",
        names: &["tbAsk", "mwFloorCode"],
        fixture: include_str!("../core_3070/tables.wgsl"),
        cases: 11520,
    },
];

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source.find(&format!("fn {name}(")).expect(name);
    let body = start + source[start..].find('{').expect("function body");
    let bytes = source.as_bytes();
    let mut i = body + 1;
    let mut depth = 1;
    while depth != 0 {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while bytes[i] != b'\n' {
                i += 1;
            }
        } else {
            match bytes[i] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    &source[start..i]
}

fn source(group: &Group, main: bool) -> String {
    let mut s = format!("{TYPES}\n{COMMON}\n{}\n", group.fixture);
    for name in group.names {
        let tip = TARGETS.iter().find(|(n, _)| n == name).expect(name).1;
        s.push_str(function(if main { MAIN } else { tip }, name));
        s.push('\n');
    }
    // Read substitution only. These statements are the sole difference from the
    // source functions; neither arm's predicates, arithmetic, or exits are edited.
    for (from, to) in [
        ("textureLoad(brick2, rcB2(c), 0)", "brick(2, rcB2(c))"),
        ("textureLoad(brick1, rcB1(c), 0)", "brick(1, rcB1(c))"),
        ("textureLoad(brick1, b1, 0)", "brick(1, b1)"),
        ("textureLoad(visTex, p, s)", "testVis(p, s)"),
    ] {
        s = s.replace(from, to);
    }
    assert!(
        !s.contains("textureLoad("),
        "unmodelled resource in {}",
        group.name
    );
    s.push_str(&format!(
        r#"
@compute @workgroup_size(1)
fn independent(@builtin(global_invocation_id) id: vec3<u32>) {{
    if (id.x >= {}u) {{ return; }}
    init(id.x); exercise();
    row[127] = pos;
    results[id.x] = row;
}}
"#,
        group.cases
    ));
    s
}

#[test]
fn core_3070_fixture_validation_and_single_exit() {
    let covered: HashSet<_> = GROUPS
        .iter()
        .flat_map(|g| g.names.iter().copied())
        .collect();
    assert_eq!(covered, TARGETS.iter().map(|(name, _)| *name).collect());
    for group in GROUPS {
        for main in [true, false] {
            let s = source(group, main);
            let module = naga::front::wgsl::parse_str(&s)
                .unwrap_or_else(|e| panic!("{} main={main}: {}", group.name, e.emit_to_string(&s)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{} main={main}: {e:?}", group.name));
        }
    }
    for (name, text) in TARGETS {
        let f = function(text, name);
        let header = f.split('{').next().unwrap();
        if [
            "Hit", "Probe", "Shade", "FogSpan", "RcWalk", "MwMirror", "RcTerms",
        ]
        .iter()
        .any(|ty| header.contains(&format!("-> {ty}")))
        {
            let returns = f
                .lines()
                .map(|line| line.split("//").next().unwrap())
                .collect::<Vec<_>>()
                .join("\n")
                .split_whitespace()
                .filter(|t| *t == "return")
                .count();
            assert_eq!(returns, 1, "{name}: struct callee must have one return");
        }
    }
    println!(
        "PASS core-3070: 19 functions, 16 validated WGSL modules; struct callees have one return"
    );
}

fn dispatch(device: &wgpu::Device, queue: &wgpu::Queue, group: &Group, main: bool) -> Vec<u32> {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(group.name),
        source: wgpu::ShaderSource::Wgsl(source(group, main).into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(group.name),
        layout: None,
        module: &shader,
        entry_point: Some("independent"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bytes = u64::from(group.cases) * WORDS as u64 * 4;
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("independent outputs"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("independent readback"),
        size: bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(group.name),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: out.as_entire_binding(),
        }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(group.cases, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &readback, 0, bytes);
    let submission = queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("mapping must succeed"));
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(60)),
        })
        .expect("GPU completion");
    let words = {
        let bytes = slice.get_mapped_range().expect("mapped readback");
        bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect()
    };
    readback.unmap();
    words
}

#[test]
#[ignore = "study: explicit labd 5090 differential, no local GPU runs"]
fn core_3070_gpu_differential() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN))
        .into_iter()
        .find(|a| a.get_info().name.contains("5090"))
        .expect("required lab 5090, never fall back or skip");
    let info = adapter.get_info();
    assert_eq!(
        info.device_type,
        wgpu::DeviceType::DiscreteGpu,
        "lab test requires the selected discrete GPU: {info:?}"
    );
    println!("CORE-3070 adapter: {}", info.name);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("GPU device");
    let mut failures = Vec::new();
    for group in GROUPS {
        let old = dispatch(&device, &queue, group, true);
        let new = dispatch(&device, &queue, group, false);
        let unique: HashSet<_> = old.chunks_exact(WORDS).collect();
        assert!(unique.len() > 1, "{}: vacuous fixture", group.name);
        assert!(
            old.chunks_exact(WORDS).all(|r| r[127] > 0 && r[127] < 127),
            "output row bounds"
        );
        let bad: Vec<_> = old
            .iter()
            .zip(&new)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .collect();
        if bad.is_empty() {
            println!(
                "PASS core-3070 {}: {} cases, {} distinct outputs, bit-exact values and effects",
                group.name,
                group.cases,
                unique.len()
            );
        } else {
            for (i, (a, b)) in bad.iter().take(8) {
                eprintln!(
                    "FAIL core-3070 {} case {} word {} main=0x{a:08x} tip=0x{b:08x}",
                    group.name,
                    i / WORDS,
                    i % WORDS
                );
            }
            failures.push(format!("{}: {} unequal words", group.name, bad.len()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("; "));
}
