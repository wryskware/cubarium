// Same 16 rows as temporal.wgsl. Rays are centred, at output resolution.
struct Params {
    previous: mat4x4f, origin: vec4f, ox: vec4f, oy: vec4f, dir: vec4f,
    dx: vec4f, dy: vec4f, forward: vec4f, oldEye: vec4f, oldForward: vec4f,
    blend: vec4f, flags: vec4f, jitter: vec4f, // xy ray offsets (low pixels), z far
    // PLANT-MV (read by prepareObjects alone): this picture's bend and last picture's, carried
    // to its lap (`horizon::Bend::row`: the focus's x and z, k, the flat radius).
    bend: vec4f, bendPrev: vec4f,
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
// PLANT-MV: the plant pass's velocity (`fsr_game.rs`'s `NO_VELOCITY` where nobody wrote; else
// previous minus current UV as two f16, `rcore_plant.wgsl`'s `plantVelocity`).
@group(0) @binding(9) var velocity: texture_2d<u32>;
const NO_VELOCITY = 0xFFFFFFFFu;
// SENSOR: the drone sensor view's record (a placeholder while it is off), whose marks say
// which pixels its patch covers (`rcore_sensor_mark.wgsl`'s `sensorMarked`, composed first):
// drawn over the plants' depth, they take the reactive mask while the camera or the life
// clock moves.
@group(0) @binding(10) var<storage, read> sensorMark: array<u32>;

fn sensed(p: vec2i) -> bool {
    return (u.flags.x == 0. || u.flags.y != 0.) && sensorMarked(p);
}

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
    textureStore(reactive, p, vec4f(select(0., u.blend.x, reactiveSurface || sensed(p))));
}

// `rcore.wgsl`'s `rcBendDrop`: how far the bend `b` draws point `w` lower.
fn bendDrop(b: vec4f, w: vec3f) -> f32 {
    let e = max(length(w.xz - b.xy) - b.w, 0.);
    return b.z * e * e;
}

// PLANT-MV: `prepare` with object motion. A plant pixel the plant pass wrote a velocity for
// (and that is still a plant in the final surface) takes it, and no reactive mask; every other
// pixel the camera's motion from depth, now with the horizon's bend as last picture drew the
// point (`mesh_shade.wgsl`'s `motion`), and the mask as before.
@compute @workgroup_size(8,8)
fn prepareObjects(@builtin(global_invocation_id) gid: vec3u) {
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
        var world = o + d * (z / max(dot(d, u.forward.xyz), 1e-6));
        deviceZ = clamp((1. - u.dir.w / z) / (1. - u.dir.w / u.jitter.z), 0., 1.);
        world.y += bendDrop(u.bend, world) - bendDrop(u.bendPrev, world);
        old = u.previous * vec4f(world, 1.);
    }
    var mv = vec2f(0.);
    if (u.flags.x == 0. && u.flags.z != 0. && old.w > 1e-6) {
        mv = old.xy / old.w * vec2f(0.5,-0.5) + 0.5 - uv;
    }
    let kind = (s.y >> 11u) & 3u;
    let v = textureLoad(velocity, p, 0).x;
    let plantMoves = kind == 2u && v != NO_VELOCITY;
    if (plantMoves) { mv = unpack2x16float(v); }
    let reactiveSurface = u.flags.y != 0. && !plantMoves && (kind == 2u || kind == 3u || (s.w >> 24u) != 0u);
    textureStore(depth, p, vec4f(deviceZ));
    textureStore(motion, p, vec4f(mv, 0., 0.));
    textureStore(reactive, p, vec4f(select(0., u.blend.x, reactiveSurface || sensed(p))));
}

@compute @workgroup_size(8,8)
fn coverage(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(result);
    if (any(gid.xy >= size)) { return; }
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(size) - u.jitter.xy / vec2f(textureDimensions(colour));
    let alpha = textureSampleLevel(colour, samp, uv, 0.).a;
    textureStore(result, gid.xy, vec4f(textureLoad(upscaled, gid.xy, 0).rgb, alpha));
}
