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
//!
//! WATER-RQ (2026-11-03): the rewrite moved work out of two targets. The tip arm alone gets
//! the rewrite's new helpers verbatim (`TIP_HELPERS`: rcLights + RcLights, mwMirrorShaded,
//! mwFaceShade) and its changed struct (`TIP_TYPES`: MwMirror gained `shade` and `pr`; every
//! other types.wgsl struct is checked equal to the rewrite's). Where a target's work moved to
//! its caller, each arm's caller statements are transcribed (`MIRROR_STEP`, `FLOOR_SHADE`):
//! main's mwMirror shading a texel met anew against the rewrite's mwMirror, mwFaceShade and
//! mwMirrorShaded; main's msShade at RC_DEPTH against mwFaceShade for the extra pass's floor.
//! MwMirror's tip-only fields: `shade` must be false after the step (else an EVENTS bit), and
//! `pr` is the probe the face stubs record (cell, normal, voxel, frame, ray, depth, and the
//! STAMPED/PLANTS_PASSED/EDGE_MODE/RC_EMIT state) and is also serialized as hit, c and n.
//! The fixtures now model rcTopLight verbatim over an rcLit stub that shows every input and
//! the call order, since the rewrite takes the top light as rcLit of the up frame
//! (rcLights). The mirrors fixture holds rcReflectShade and rcShade verbatim (unchanged).
//! Changed but not targets here: rcCrease, rcGlyphFace, rcWaterTerms/rcLitTerms/
//! rcStreamTerms, mwShade, waterExtra's loops (no frozen main bodies in this oracle).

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

/// WATER-RQ: helpers only the rewrite has, added verbatim to the tip arm when its assembled
/// module calls them, with the struct each returns where that struct is new.
/// MODELS-SHADOW (2026-11-27): rcFirst and rcSun (rcore and mesh_rtx) ask rcHidden and
/// rcFineSun, which read the `rcExtra` storage buffer (common.wgsl's fixture, as the textures
/// are) and the private RC_FINE_SHIFT (`TIP_GLOBALS`).
const TIP_HELPERS: &[(&str, &str, Option<&str>)] = &[
    ("rcLights", shader!("rcore"), Some("RcLights")),
    ("mwMirrorShaded", shader!("rcore_water_pass"), None),
    ("mwFaceShade", shader!("rcore_water_pass"), None),
    ("rcHidden", shader!("rcore"), None),
    ("rcFineSun", shader!("rcore"), None),
    ("rcPlantSize", shader!("rcore"), None),
    ("rcPlantBits", shader!("rcore"), None),
    ("lightPage", shader!("world"), None),
    ("terrainAt", shader!("world"), None),
    ("lightWord", shader!("world"), None),
    ("rxF", shader!("rcore"), None),
    ("rxHeight", shader!("rcore"), None),
    // SHADOW-MAP (2026-12-01): rcSun reads the cached sun map in its map modes.
    ("rcRasterSun", shader!("rcore"), None),
    // SHADOW-MAP (2026-12-01): rcRasterSun finds the receiver's face normal.
    ("rxFaceNormal", shader!("rcore"), None),
    // SHADOW-MAP (2026-12-01): rcRasterSun biases each tap for the receiver's face.
    ("rxLift", shader!("rcore"), None),
    // SHADOW-MAP (2026-12-01): rcRasterSun wraps taps at the map's texel dimensions.
    ("wrapMod", shader!("world"), None),
    // VINE-CELLS (2026-12-01): rcFirst checks whether a cell carries a plain vine mark.
    ("rcVineMark", shader!("rcore"), None),
    // VINE-CELLS (2026-12-01): rcVineMark gets the role from the cell's style row.
    ("stylePigment", shader!("voxel"), None),
    // ONE-LIGHT (2026-12-01): rcSolidFace's material and its edge-rule colour, split out so the
    // mesh path's shared light composes each texel with them.
    ("rcFaceMaterial", shader!("rcore"), None),
    ("rcFaceColour", shader!("rcore"), None),
    // FINE-VINES (2026-12-02): msShade's fine vine branch decodes its sRGB swatch (pure; no
    // existing case reaches it, the fixture's MsHit has vine 0).
    ("rcLinear", shader!("rcore"), None),
    // GRASS (fad0da974): rcFaceMaterial paints a meadow support's top from the scene words,
    // lit by the gust field's wind and sheen (pure functions of rcExtra and the position).
    ("rcMeadowGround", shader!("rcore"), None),
    ("rcMeadowWind", shader!("rcore"), None),
    ("rcMeadowField", shader!("rcore"), None),
    ("rcMeadowNoise", shader!("rcore"), None),
    ("rcMeadowHash", shader!("rcore"), None),
    ("rcMeadowSheen", shader!("rcore"), None),
    ("rcMeadowSheenColour", shader!("rcore"), None),
    // ROCK-LOOK (7fe2e5f61), MAT-BUILT: rcFaceMaterial draws bare rock through rcRockLook
    // unless the texel is a built wall (pure functions of rcExtra, the cell and the position).
    ("builtOf", shader!("world"), None),
    ("rcRockLook", shader!("rcore"), None),
    ("rcRockBeds", shader!("rcore"), None),
    ("rcUnit", shader!("rcore"), None),
    ("rcBedNoise", shader!("rcore"), None),
    ("rcBedFloor", shader!("rcore"), None),
    ("cellHash", shader!("cell_hash"), None),
];
/// Private globals only the rewrite's helpers use, declared verbatim from their shader in the
/// tip arm when its assembled module names them.
const TIP_GLOBALS: &[(&str, &str)] = &[
    ("RC_FINE_SHIFT", shader!("rcore")),
    ("RC_MAP_READS", shader!("rcore")),
    ("RC_WALK_READS", shader!("rcore")),
    ("RC_SUN_STEPS", shader!("rcore")),
    // SHADOW-MAP (2026-12-01): rcRasterSun takes the plant's rest centre for sway.
    ("RC_PLANT_CENTRE", shader!("rcore")),
    // SHADOW-MAP (2026-12-01): rcRasterSun takes the drawn plant's centre and scale.
    ("RC_PLANT_BOX", shader!("rcore")),
    // VINE-CELLS (2026-12-01): rcFirst can skip plain vine cells for figure depth.
    ("RC_IGNORE_VINES", shader!("rcore")),
    // VINE-CELLS (2026-12-01): stylePigment also names the plant pass's live style row.
    ("LIFE_ROW", shader!("voxel")),
];
/// Single-line declarations copied verbatim, including any attributes.
const TIP_CONSTANTS: &[(&str, &str, &str)] = &[
    // VINE-CELLS (2026-12-01): rcVineMark distinguishes feed instances from stamped cells.
    ("FEED_LIFE", "override FEED_LIFE:", shader!("world")),
    ("RC_COUNT_SHADE_READS", "const RC_COUNT_SHADE_READS ", shader!("rcore")),
    ("RC_FIXED_FILTER_BIAS", "const RC_FIXED_FILTER_BIAS ", shader!("rcore")),
    // VINE-CELLS (2026-12-01): stylePigment uses the render core's pass selector.
    ("PLANT_PASS", "const PLANT_PASS ", shader!("rcore")),
    // GRASS (fad0da974): the meadow gust field's clock period.
    ("MEADOW_CLOCK_S", "const MEADOW_CLOCK_S ", shader!("rcore")),
];
/// WATER-RQ: structs the rewrite changed. types.wgsl holds main's; the tip arm swaps in the
/// rewrite's verbatim. Every other types.wgsl struct must equal the rewrite's (checked).
/// FINE-VINES (2026-12-02): MsHit gained `pick` (the cell a fine vine texel picks; its own
/// cell otherwise) and `vine` (the raster's v.w nibble: 0 terrain, 1 a stamped cell, 2..9 a
/// fine vine quad with swatch vine-2). Only `vine >= 2` takes a new msShade branch. The shade
/// fixture builds MsHit with `var` (zero-initialized), so the tip's `vine` is 0 and its
/// `pick` unused on every existing case: they take main's terrain and glyph branches.
const TIP_TYPES: &[(&str, &str)] = &[
    ("MwMirror", shader!("rcore_water_pass")),
    ("MsHit", shader!("mesh_shade")),
];

/// WATER-RQ: where the rewrite moved work from a target into its caller, each arm's caller
/// statements, transcribed (main, tip). mwMirror no longer shades a texel met anew: it
/// returns `shade` and its probe `pr`, and waterExtra shades it (mwFaceShade) and stores it
/// (mwMirrorShaded) where main's mwMirror did both. The extra pass's floor is shaded by
/// mwFaceShade where main called msShade at RC_DEPTH (both rcore_water_pass.wgsl waterExtra).
const MIRROR_STEP: (&str, &str) = (
    r#"
fn mirrorStep(tr: RcTerms, d: vec3<f32>, keys: vec4<u32>, c0: vec3<f32>, c1: vec3<f32>) -> MwMirror {
    return mwMirror(tr, d, keys, c0, c1);
}
"#,
    r#"
fn mirrorStep(tr: RcTerms, d: vec3<f32>, keys: vec4<u32>, c0: vec3<f32>, c1: vec3<f32>) -> MwMirror {
    var m = mwMirror(tr, d, keys, c0, c1);
    if (m.shade) { m = mwMirrorShaded(m, mwFaceShade(m.pr, m.pr.d, tr.mdepth, true)); }
    // Main has no pending shade after the step; one left pending shows as an effect.
    if (m.shade) { EVENTS |= 1u << 31u; }
    return m;
}
"#,
);
const FLOOR_SHADE: (&str, &str) = (
    r#"
fn floorShade(th: MsHit, v: vec4<u32>, f: RcFace, d: vec3<f32>, depth: f32) -> vec3<f32> {
    RC_DEPTH = depth;
    return msShade(th, v, f, d).rgb;
}
"#,
    r#"
fn floorShade(th: MsHit, v: vec4<u32>, f: RcFace, d: vec3<f32>, depth: f32) -> vec3<f32> {
    var hp: Probe;
    hp.kind = th.kind;
    hp.c = th.c;
    hp.n = th.n;
    hp.v = v;
    hp.f = f;
    return mwFaceShade(hp, d, depth, false);
}
"#,
);

struct Group {
    name: &'static str,
    names: &'static [&'static str],
    fixture: &'static str,
    cases: u32,
    caller: Option<(&'static str, &'static str)>,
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
        caller: None,
    },
    Group {
        name: "probes",
        names: &["rcProbeAt", "rcProbeFrom"],
        fixture: include_str!("../core_3070/probes.wgsl"),
        cases: 8192,
        caller: None,
    },
    Group {
        name: "fog",
        names: &["skFogSpan"],
        fixture: include_str!("../core_3070/fog.wgsl"),
        cases: 1260,
        caller: None,
    },
    Group {
        name: "shade",
        names: &["rcSolidFace", "msShade"],
        fixture: include_str!("../core_3070/shade.wgsl"),
        cases: 8192,
        caller: Some(FLOOR_SHADE),
    },
    Group {
        name: "water",
        names: &["rcWaterWalk"],
        fixture: include_str!("../core_3070/water.wgsl"),
        cases: 8192,
        caller: None,
    },
    Group {
        name: "mirrors",
        names: &["rcReflectHit", "mwMirror"],
        fixture: include_str!("../core_3070/mirrors.wgsl"),
        cases: 7200,
        caller: Some(MIRROR_STEP),
    },
    Group {
        name: "terms",
        names: &["mwTermsOf"],
        fixture: include_str!("../core_3070/terms.wgsl"),
        cases: 2048,
        caller: None,
    },
    Group {
        name: "tables",
        names: &["tbAsk", "mwFloorCode"],
        fixture: include_str!("../core_3070/tables.wgsl"),
        cases: 11520,
        caller: None,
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

/// A top-level `struct Name { ... }` item, verbatim.
fn item<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source
        .find(&format!("\nstruct {name} {{"))
        .unwrap_or_else(|| panic!("struct {name}"))
        + 1;
    let end = start + source[start..].find("\n}\n").expect("struct end") + 3;
    &source[start..end]
}

fn source(group: &Group, main: bool) -> String {
    let mut types = TYPES.to_string();
    if !main {
        for (name, text) in TIP_TYPES {
            types = types.replace(item(TYPES, name), item(text, name));
        }
    }
    let mut s = format!("{types}\n{COMMON}\n{}\n", group.fixture);
    for name in group.names {
        let tip = TARGETS.iter().find(|(n, _)| n == name).expect(name).1;
        s.push_str(function(if main { MAIN } else { tip }, name));
        s.push('\n');
    }
    if let Some((old, new)) = group.caller {
        s.push_str(if main { old } else { new });
    }
    // WATER-RQ: the rewrite's own helpers, verbatim, for the tip arm only (until none is
    // missing: a helper may call another).
    let mut added = true;
    while !main && added {
        added = false;
        for (helper, text, ty) in TIP_HELPERS {
            if s.contains(&format!("{helper}(")) && !s.contains(&format!("fn {helper}(")) {
                if let Some(ty) = ty {
                    s.push_str(item(text, ty));
                }
                s.push_str(function(text, helper));
                s.push('\n');
                added = true;
            }
        }
    }
    for (name, text) in TIP_GLOBALS {
        let decl = format!("var<private> {name}:");
        if !main && s.contains(name) && !s.contains(&decl) {
            let start = text.find(&decl).unwrap_or_else(|| panic!("global {name}"));
            let end = start + text[start..].find('\n').expect("declaration end");
            s.push_str(&text[start..end]);
            s.push('\n');
        }
    }
    // VINE-CELLS (2026-12-01): supply the tip's style switches with their shader defaults.
    for (name, decl, text) in TIP_CONSTANTS {
        if !main && s.contains(name) && !s.contains(decl) {
            let line = text.lines().find(|line| line.contains(decl)).expect(name);
            s.push_str(line);
            s.push('\n');
        }
    }
    // VINE-CELLS (2026-12-01): the existing fixture cells have no vine style.
    if !main && s.contains("textureLoad(styleTex, vec2(col, i32(v.a)), 0)") {
        s.push_str("fn testStyle(_p: vec2<i32>) -> vec4<f32> { return vec4(0.0); }\n");
    }
    // Read substitution only. These statements are the sole difference from the
    // source functions; neither arm's predicates, arithmetic, or exits are edited.
    for (from, to) in [
        ("textureLoad(voxels, vec3(wrapX(x), y, wrapZ(z)), 0)", "at(x, y, z)"),
        ("textureDimensions(plantLight)", "vec2(1u)"),
        ("textureLoad(plantLight, vec2(i % w, i / w), 0)", "vec4(0u)"),
        ("textureLoad(plantLight, vec2(i & (w - 1u), i >> firstTrailingBit(w)), 0)", "vec4(0u)"),
        ("textureLoad(brick2, rcB2(c), 0)", "brick(2, rcB2(c))"),
        ("textureLoad(brick1, rcB1(c), 0)", "brick(1, rcB1(c))"),
        ("textureLoad(brick1, b1, 0)", "brick(1, b1)"),
        ("textureLoad(visTex, p, s)", "testVis(p, s)"),
        // VINE-CELLS (2026-12-01): use the fixture's neutral style row for the missing texture.
        ("textureLoad(styleTex, vec2(col, i32(v.a)), 0)", "testStyle(vec2(col, i32(v.a)))"),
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
    // WATER-RQ: main's types.wgsl structs are the rewrite's, verbatim, except those the tip
    // arm swaps (a rewrite changing another one is a fixture gap to model, not to miss).
    let shaders = TARGETS.iter().chain(TIP_TYPES).map(|(_, text)| *text);
    for name in TYPES
        .lines()
        .filter_map(|l| l.strip_prefix("struct ")?.strip_suffix(" {"))
    {
        let swapped = TIP_TYPES.iter().any(|(n, _)| *n == name);
        let ours = item(TYPES, name);
        if let Some(theirs) = shaders
            .clone()
            .find(|t| t.contains(&format!("\nstruct {name} {{")))
            .map(|t| item(t, name))
        {
            assert_eq!(ours != theirs, swapped, "struct {name}: changed by the rewrite iff swapped");
        }
    }
    let helpers = TIP_HELPERS.iter().map(|(name, text, _)| (*name, *text));
    for (name, text) in TARGETS.iter().copied().chain(helpers) {
        let f = function(text, name);
        let header = f.split('{').next().unwrap();
        if [
            "Hit", "Probe", "Shade", "FogSpan", "RcWalk", "MwMirror", "RcTerms", "RcLights",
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
        // CORE-3070 round 6 (a4b1ae17): no function the core's entries reach returns from
        // inside a loop.
        assert_eq!(returns_in_loop(f), 0, "{name}: returns from inside a loop");
    }
    println!(
        "PASS core-3070: {} functions + {} rewrite helpers, {} validated WGSL modules; struct callees have one return; none returns inside a loop",
        TARGETS.len(),
        TIP_HELPERS.len(),
        2 * GROUPS.len()
    );
}

/// The `return`s inside a `for`, `while` or `loop` body of WGSL function `f` (comments
/// ignored; a loop's body is the block opened after its keyword).
fn returns_in_loop(f: &str) -> usize {
    let code: String = f
        .lines()
        .map(|line| line.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let mut stack: Vec<bool> = Vec::new();
    let mut pending = false;
    let mut count = 0;
    let mut word = String::new();
    for ch in code.chars().chain([' ']) {
        if ch.is_alphanumeric() || ch == '_' {
            word.push(ch);
            continue;
        }
        match word.as_str() {
            "for" | "while" | "loop" => pending = true,
            "return" if stack.iter().any(|&l| l) => count += 1,
            _ => {}
        }
        word.clear();
        match ch {
            '{' => {
                stack.push(pending);
                pending = false;
            }
            '}' => {
                stack.pop();
            }
            _ => {}
        }
    }
    count
}

#[test]
fn core_3070_loop_return_scan() {
    // Hand-built: the scan finds a return in a loop body, nested or not, and ignores returns
    // before or after the loop and in comments.
    let none = "fn a() -> bool {\n if (x) { return false; }\n for (var i = 0; i < 4; i++) {\n  // return\n  if (y) { found = true; break; }\n }\n return found;\n}";
    let one = "fn b() -> bool {\n for (var i = 0; i < 4; i++) {\n  if (y) { if (z) { return true; } }\n }\n return false;\n}";
    let two = "fn c() -> f32 {\n loop { if (p) { return 1.0; } continuing { i++; } }\n while (q) { return 2.0; }\n return 0.0;\n}";
    assert_eq!(returns_in_loop(none), 0);
    assert_eq!(returns_in_loop(one), 1);
    assert_eq!(returns_in_loop(two), 2);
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
    gpu_differential("5090");
}

#[test]
#[ignore = "study: explicit RTX 5080 device lane"]
fn core_3070_rtx5080_differential() {
    gpu_differential("5080");
}

fn gpu_differential(card: &str) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN))
        .into_iter()
        .find(|a| a.get_info().name.contains(card))
        .unwrap_or_else(|| panic!("required lab {card}, never fall back or skip"));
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
        // WATER-RQ (2026-11-03): the rewrite merges call sites (rcLights, mwFaceShade), so the
        // compiler may order or fuse a few float operations differently. A word counts as float
        // rounding only if both arms are normal f32 (exponent field neither 0 nor all ones, so
        // small integers, flags and counters never qualify), with the same sign, within
        // FLOAT_ULPS units in the last place. Everything else must still be bit-exact.
        const FLOAT_ULPS: u32 = 4;
        let normal = |w: u32| {
            let e = (w >> 23) & 0xff;
            e != 0 && e != 0xff
        };
        // Near zero, a difference of nearly equal terms magnifies rounding in ulps (mirrors case 5501:
        // -0.003, 16 ulp, 5e-9 apart), so a FLOAT_ABS absolute gap also counts there.
        const FLOAT_ABS: f32 = 1e-6;
        let rounding = |a: u32, b: u32| {
            normal(a)
                && normal(b)
                && (a ^ b) >> 31 == 0
                && (a.abs_diff(b) <= FLOAT_ULPS
                    || (f32::from_bits(a) - f32::from_bits(b)).abs() <= FLOAT_ABS)
        };
        let unequal: Vec<_> = old
            .iter()
            .zip(&new)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .collect();
        let rounded = unequal.iter().filter(|(_, (a, b))| rounding(**a, **b)).count();
        let worst = unequal
            .iter()
            .filter(|(_, (a, b))| rounding(**a, **b))
            .map(|(_, (a, b))| a.abs_diff(**b))
            .max()
            .unwrap_or(0);
        let bad: Vec<_> = unequal.into_iter().filter(|(_, (a, b))| !rounding(**a, **b)).collect();
        if bad.is_empty() {
            println!(
                "PASS core-3070 {}: {} cases, {} distinct outputs, values and effects equal ({} float words within {} ulp or {FLOAT_ABS:e}, worst {} ulp)",
                group.name,
                group.cases,
                unique.len(),
                rounded,
                FLOAT_ULPS,
                worst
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
