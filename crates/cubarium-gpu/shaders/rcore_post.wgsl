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

// REAL-LIGHT: the display step (`cubarium_gpu::weather::real_light::tone`, the CPU's copy):
// x on (1, with the real light) or off (0: today's plain clip to the display's range), y the
// curve's start, z its desaturation.
@group(1) @binding(0) var<uniform> tone: vec4<f32>;

// The linear picture (the scene's light, already exposed) to the display's 0..1: colours whose
// brightest channel is under the start are shown as they are; above it the brightest channel
// bends smoothly toward 1 (never reaching it), the colour scaled with it, and leans toward
// white by the desaturation of what was taken off, so a bright top never clips to a flat
// colour (the Khronos PBR Neutral shoulder, without its toe). One function from the scene's
// colour to the display's: an HDR output replaces this curve.
fn toneMap(c: vec3<f32>) -> vec3<f32> {
    var out = c;
    if (tone.x > 0.5) {
        let x = max(c, vec3(0.0));
        let start = clamp(tone.y, 0.0, 0.999);
        let peak = max(x.r, max(x.g, x.b));
        out = x;
        if (peak > start) {
            let d = 1.0 - start;
            let newPeak = 1.0 - d * d / (peak + d - start);
            let g = 1.0 - 1.0 / (max(tone.z, 0.0) * (peak - newPeak) + 1.0);
            out = mix(x * (newPeak / peak), vec3(newPeak), g);
        }
    }
    return out;
}

@fragment
fn resolve(@builtin(position) fragCoord: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4(toneMap(textureLoad(colourIn, vec2<i32>(fragCoord.xy), 0).rgb), 1.0);
}
