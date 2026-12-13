// Same 16 rows as temporal.wgsl. Rays are centred, at output resolution.
struct Params {
    previous: mat4x4f, origin: vec4f, ox: vec4f, oy: vec4f, dir: vec4f,
    dx: vec4f, dy: vec4f, forward: vec4f, oldEye: vec4f, oldForward: vec4f,
    blend: vec4f, flags: vec4f, jitter: vec4f, // xy ray offsets (low pixels), z far
}
@group(0) @binding(0) var ids: texture_2d<u32>;
@group(0) @binding(1) var depth: texture_storage_2d<r32float, write>;
@group(0) @binding(2) var motion: texture_storage_2d<rg16float, write>;
@group(0) @binding(3) var reactive: texture_storage_2d<r32float, write>;
@group(0) @binding(4) var<uniform> u: Params;
@group(0) @binding(5) var result: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var colour: texture_2d<f32>;
@group(0) @binding(7) var upscaled: texture_2d<f32>;
@group(0) @binding(8) var samp: sampler;

@compute @workgroup_size(8,8)
fn prepare(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(ids);
    if (any(gid.xy >= size)) { return; }
    let p = vec2i(gid.xy);
    let s = textureLoad(ids, p, 0);
    let uv = (vec2f(p) + 0.5 + u.jitter.xy) / vec2f(size);
    let q = uv * vec2f(u.dx.w, u.dy.w);
    let o = u.origin.xyz + q.x * u.ox.xyz + q.y * u.oy.xyz;
    let d = u.dir.xyz + q.x * u.dx.xyz + q.y * u.dy.xyz;
    let sky = (s.y & 7u) == 7u;
    var old = u.previous * vec4f(d, 0.);
    var deviceZ = 1.;
    if (!sky) {
        let z = max(bitcast<f32>(s.z), u.dir.w);
        let world = o + d * (z / max(dot(d, u.forward.xyz), 1e-6));
        old = u.previous * vec4f(world, 1.);
        // FSR linearizes device Z with a perspective near/far pair. Encode
        // view depth that way even for a parallel source camera.
        deviceZ = clamp((1. - u.dir.w / z) / (1. - u.dir.w / u.jitter.z), 0., 1.);
    }
    var mv = vec2f(0.);
    if (u.flags.x == 0. && u.flags.z != 0. && old.w > 1e-6) {
        mv = old.xy / old.w * vec2f(0.5,-0.5) + 0.5 - uv;
    }
    let kind = (s.y >> 11u) & 3u;
    let reactiveSurface = u.flags.y != 0. && (kind == 2u || kind == 3u || (s.w >> 24u) != 0u);
    textureStore(depth, p, vec4f(deviceZ));
    textureStore(motion, p, vec4f(mv, 0., 0.));
    textureStore(reactive, p, vec4f(select(0., 0.9, reactiveSurface)));
}

@compute @workgroup_size(8,8)
fn coverage(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(result);
    if (any(gid.xy >= size)) { return; }
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(size) - u.jitter.xy / vec2f(textureDimensions(colour));
    let alpha = textureSampleLevel(colour, samp, uv, 0.).a;
    textureStore(result, gid.xy, vec4f(textureLoad(upscaled, gid.xy, 0).rgb, alpha));
}
