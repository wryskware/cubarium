// RENDER-CORE's flag and resolve passes (`rcore.wgsl` traces).
//
// flag: copies the primary colour to the final colour, and lists every pixel whose colour
// differs from one of its eight neighbours by more than `post.x` (in 8-bit sRGB steps over
// 255, the largest channel): silhouettes, face and voxel boundaries, the edge rules' bands,
// AO creases and shadow edges, but not the grain between two texels of one face. The
// refine pass traces the listed pixels' other eight samples. The list's head is the refine
// dispatch's indirect arguments: a workgroup of 64 is added as the 1st, 65th, ... pixel is.
//
// resolve: the final colour, linear, into an sRGB target (for readback and captures).

struct Head {
    groups: atomic<u32>,
    y: u32,
    z: u32,
    count: atomic<u32>,
}
struct List {
    head: Head,
    px: array<u32>,
}

@group(0) @binding(0) var colourIn: texture_2d<f32>;
@group(0) @binding(1) var colourOut: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<storage, read_write> list: List;
@group(0) @binding(3) var<uniform> post: vec4<f32>;   // threshold; adaptive (1) or not (0);
                                                      // z: the final colour is the mesh's (1)
// The view depth where the centre ray met water (RC-WATER; 1e30 for none): on the mesh
// primary (MESH-PRIMARY) the final colour is copied only there, the mesh's antialiased colour
// kept everywhere else.
@group(0) @binding(4) var waterIn: texture_2d<f32>;

// REAL-LIGHT + HDR-OUTPUT: display resolve parameters (`RenderCore`'s group 1).
// tone: x = real light on (1) or lean (0: plain clip to display range in SDR, HDR rolloff above 1),
//       y = tone_start, z = tone_desaturate, w = 0.
// hdr:  x = paper_white_nits, y = peak_nits, z = peak_linear (peak / paper_white >= 1), w = enabled.
struct ResolveTone {
    tone: vec4<f32>,
    hdr: vec4<f32>,
}
@group(1) @binding(0) var<uniform> resolveTone: ResolveTone;

fn toSrgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3(0.0), vec3(1.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}

@compute @workgroup_size(8, 8)
fn flag(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(colourIn));
    let p = vec2<i32>(gid.xy);
    if (p.x >= size.x || p.y >= size.y) { return; }
    let c = textureLoad(colourIn, p, 0);
    if (post.z < 0.5 || textureLoad(waterIn, p, 0).r < 1e29) {
        textureStore(colourOut, p, c);
    }
    if (post.y < 0.5) { return; }
    let mine = toSrgb(c.rgb);
    var m = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(p + vec2(dx, dy), vec2(0), size - 1);
            let e = abs(toSrgb(textureLoad(colourIn, q, 0).rgb) - mine);
            m = max(m, max(e.x, max(e.y, e.z)));
        }
    }
    if (m > post.x) {
        let i = atomicAdd(&list.head.count, 1u);
        if (i % 64u == 0u) { atomicAdd(&list.head.groups, 1u); }
        list.px[i] = u32(p.x) | (u32(p.y) << 16u);
    }
}

// Khronos PBR Neutral shoulder (without toe) mapping linear Rec.709 scene colour to display-referred
// linear Rec.709 bounded by `ceiling` (`1.0` for SDR, `peak_linear` for HDR where `1.0` = paper white).
// Below `start`, colours pass through unchanged; above `start`, the brightest channel bends smoothly
// toward `ceiling` and leans toward neutral by `desaturate` of what was compressed off.
// Mirrors `cubarium_gpu::weather::real_light::tone` (when `ceiling == 1.0`) and
// `cubarium_gpu::wgpu_backend::render_core::hdr::tone_shoulder_rgb`.
fn toneShoulder(c: vec3<f32>, start: f32, desaturate: f32, ceiling: f32) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    let peak = max(x.r, max(x.g, x.b));
    var out = x;
    if (peak > start) {
        let d = max(ceiling - start, 0.0);
        let newPeak = select(ceiling, ceiling - d * d / max(peak + d - start, 1e-6), d > 1e-5);
        let g = 1.0 - 1.0 / (max(desaturate, 0.0) * (peak - newPeak) + 1.0);
        out = mix(x * (newPeak / peak), vec3(newPeak), g);
    }
    return out;
}

// SDR resolve tone step (`cubarium_gpu::weather::real_light::tone`): exact main behaviour.
fn toneMap(c: vec3<f32>) -> vec3<f32> {
    var out = c;
    if (resolveTone.tone.x > 0.5) {
        let start = clamp(resolveTone.tone.y, 0.0, 0.999);
        out = toneShoulder(c, start, resolveTone.tone.z, 1.0);
    }
    return out;
}

// HDR resolve tone step (`render_core::hdr::tone_hdr_rgb`):
// - Real light: keeps the linear part below `tone_start` identical to SDR (1.0 = paper white) and
//   replaces the SDR shoulder with the same shoulder shape mapped toward `peak_linear` with `tone_desaturate`.
// - Lean light: keeps values up to paper white (1.0) identical to SDR and rolls highlights above 1.0
//   toward `peak_linear` without desaturation.
fn toneHdr(c: vec3<f32>) -> vec3<f32> {
    let ceiling = max(resolveTone.hdr.z, 1.0);
    let realOn = resolveTone.tone.x > 0.5;
    let start = select(1.0, clamp(resolveTone.tone.y, 0.0, 0.999), realOn);
    let desat = select(0.0, resolveTone.tone.z, realOn);
    return toneShoulder(c, start, desat, ceiling);
}

@fragment
fn resolve(@builtin(position) fragCoord: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4(toneMap(textureLoad(colourIn, vec2<i32>(fragCoord.xy), 0).rgb), 1.0);
}

// HDR-OUTPUT: linear Rec.709 HDR resolve into an Rgba16Float target (1.0 = paper white).
@fragment
fn resolve_hdr(@builtin(position) fragCoord: vec4<f32>) -> @location(0) vec4<f32> {
    let scene = textureLoad(colourIn, vec2<i32>(fragCoord.xy), 0).rgb;
    return vec4(toneHdr(scene), 1.0);
}
