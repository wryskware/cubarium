// RC-SKY: today's smooth bloom (`bloom_smooth.frag.wgsl`, the default `bloom_style`) for the
// render core, in compute: a soft halo around the emitters, from the sky pass's emission
// (`rcore_sky.wgsl`: the core's emitter texels and the bright stars).
//   0 down:  half the size, a dual-Kawase 5-tap, from the emission and then each level;
//   1 blurH, 2 blurV: a separable Gaussian at the last level, `sigma` texels;
//   3 up:    twice the size, a dual-Kawase 8-tap tent, back up the chain;
//   4 add:   every pixel adds the first level, bilinear, times `strength`, except an
//            emitting pixel, which stays as drawn (the emitter stays crisp). GLOW-EDGE: under a
//            temporal resolve (`k.z` 1) by the share the emission source's alpha gives (its
//            pixel's resolved share that is not an emitter, `rcore_sky.wgsl`), so the crisp
//            edge is anti-aliased and still as the picture is.
// Every read is black past every edge: a picture is not the ring (today's wraps in x).

struct Bloom {
    a: vec4<i32>,  // mode, source width, source height, taps (blur)
    b: vec4<i32>,  // target width, target height, -, -
    k: vec4<f32>,  // strength (add), sigma (blur), resolved (add: 1 under a temporal resolve), -
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var emitTex: texture_2d<f32>;
@group(0) @binding(3) var litTex: texture_2d<f32>;
@group(0) @binding(4) var<uniform> pc: Bloom;

fn texel(p: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(src, 0));
    if (any(p < vec2(0)) || any(p >= size)) { return vec3(0.0); }
    return textureLoad(src, p, 0).rgb;
}

fn tap(uv: vec2<f32>) -> vec3<f32> {
    let p = uv * vec2<f32>(vec2<i32>(textureDimensions(src, 0))) - 0.5;
    let lo = vec2<i32>(floor(p));
    let f = fract(p);
    return mix(mix(texel(lo), texel(lo + vec2(1, 0)), f.x),
               mix(texel(lo + vec2(0, 1)), texel(lo + vec2(1, 1)), f.x), f.y);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let mode = pc.a.x;
    let dstSize = vec2<f32>(pc.b.xy);
    let p = vec2<i32>(gid.xy);
    if (any(p >= pc.b.xy)) { return; }
    let srcSize = vec2<f32>(pc.a.yz);
    let uv = (vec2<f32>(p) + 0.5) / dstSize;
    let t = 1.0 / srcSize;
    var out = vec3(0.0);

    if (mode == 0) {
        var s = tap(uv) * 4.0;
        s += tap(uv - t);
        s += tap(uv + t);
        s += tap(uv + vec2(t.x, -t.y));
        s += tap(uv + vec2(-t.x, t.y));
        out = s / 8.0;
    } else if (mode == 1 || mode == 2) {
        let dir = select(vec2(0, 1), vec2(1, 0), mode == 1);
        let sigma = max(pc.k.y, 1e-3);
        let n = pc.a.w;
        var s = vec3(0.0);
        var wsum = 0.0;
        for (var i = -n; i <= n; i++) {
            let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
            wsum += w;
            s += texel(p + dir * i) * w;
        }
        out = s / wsum;
    } else if (mode == 3) {
        let h = 0.5 * t;
        var s = tap(uv + vec2(-2.0 * h.x, 0.0));
        s += tap(uv + vec2(-h.x, h.y)) * 2.0;
        s += tap(uv + vec2(0.0, 2.0 * h.y));
        s += tap(uv + vec2(h.x, h.y)) * 2.0;
        s += tap(uv + vec2(2.0 * h.x, 0.0));
        s += tap(uv + vec2(h.x, -h.y)) * 2.0;
        s += tap(uv + vec2(0.0, -2.0 * h.y));
        s += tap(uv + vec2(-h.x, -h.y)) * 2.0;
        out = s / 12.0;
    } else {
        out = textureLoad(litTex, p, 0).rgb;
        let e = textureLoad(emitTex, p, 0);
        if (pc.k.x > 0.0 && pc.k.z > 0.5) {
            out += tap(uv) * pc.k.x * clamp(e.a, 0.0, 1.0);
        } else if (pc.k.x > 0.0 && !any(e.rgb > vec3(0.0))) {
            out += tap(uv) * pc.k.x;
        }
    }
    textureStore(dst, p, vec4(out, 1.0));
}
