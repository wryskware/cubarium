struct Params {
    previous: mat4x4f, origin: vec4f, ox: vec4f, oy: vec4f, dir: vec4f, dx: vec4f, dy: vec4f,
    forward: vec4f, oldEye: vec4f, oldForward: vec4f, blend: vec4f, flags: vec4f,
}
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var ids: texture_2d<u32>;
@group(0) @binding(2) var history: texture_2d<f32>;
@group(0) @binding(3) var out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<uniform> u: Params;

struct Counts { on: u32, pad0: u32, pad1: u32, pad2: u32, lanes: array<atomic<u32>,3> }
@group(0) @binding(5) var<storage,read_write> counts: Counts;

@compute @workgroup_size(8,8)
fn resolve(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(scene);
    if any(id.xy >= size) { return; }
    if counts.on != 0u { atomicAdd(&counts.lanes[0],1u); }
    let p = vec2i(id.xy);
    let q = vec2f(p) + 0.5;
    let c = textureLoad(scene, p, 0).rgb;
    let surface = textureLoad(ids, p, 0);
    let kind = (surface.y >> 11u) & 3u;
    let sky = (surface.y & 7u) == 7u;
    let moving = kind >= 2u || (surface.w >> 24u) != 0u;
    let z = select(bitcast<f32>(surface.z), 0., sky);
    // Negative depth prevents future frames sampling a moving surface after it leaves.
    let stored = select(z, -1., moving);
    var result = c;
    if !moving && u.flags.x != 0. {
        let o = u.origin.xyz + q.x * u.ox.xyz + q.y * u.oy.xyz;
        let d = normalize(u.dir.xyz + q.x * u.dx.xyz + q.y * u.dy.xyz);
        let world = o + d * (z / max(dot(d,u.forward.xyz), 1e-6));
        var clip = u.previous * vec4f(world, 1.);
        if sky {
            clip = u.previous * vec4f(d, 0.);
            // Parallel sky rays describe the same direction everywhere.
            if clip.w == 0. { clip = vec4f(q / vec2f(size) * vec2f(2.,-2.) + vec2f(-1.,1.), 0., 1.); }
        }
        let was = (clip.xy / max(clip.w, 1e-6) * vec2f(0.5,-0.5) + 0.5) * vec2f(size) - 0.5;
        if clip.w > 0. && all(was >= vec2f(-0.5)) && all(was < vec2f(size) - 0.5) {
            if counts.on != 0u { atomicAdd(&counts.lanes[1],4u); }
            let oldDepth = dot(world - u.oldEye.xyz, u.oldForward.xyz);
            var sum = vec3f(0.);
            var weight = 0.;
            let f = fract(was);
            for (var y = 0; y < 2; y++) {
                for (var x = 0; x < 2; x++) {
                    let at = clamp(vec2i(floor(was)) + vec2i(x,y), vec2i(0), vec2i(size)-1);
                    let h = textureLoad(history, at, 0);
                    let w = select(1.-f.x, f.x, x == 1) * select(1.-f.y, f.y, y == 1);
                    if (sky && h.a == 0.) || (!sky && h.a > 0. && abs(h.a-oldDepth) <= u.blend.w * max(oldDepth,1.)) {
                        sum += w * h.rgb;
                        weight += w;
                    }
                }
            }
            if weight > 0. {
                if counts.on != 0u { atomicAdd(&counts.lanes[2],8u); }
                var lo = c;
                var hi = c;
                for (var y = -1; y <= 1; y++) {
                    for (var x = -1; x <= 1; x++) {
                        if x != 0 || y != 0 {
                            let v = textureLoad(scene, clamp(p + vec2i(x,y),vec2i(0),vec2i(size)-1), 0).rgb;
                            lo = min(lo,v);
                            hi = max(hi,v);
                        }
                    }
                }
                let prior = sum / weight;
                let a = clamp(prior, mix(c,lo,u.blend.y), mix(c,hi,u.blend.y));
                let span = hi-lo;
                let contrast = clamp(max(span.r,max(span.g,span.b)), 0., 1.);
                let delta = abs(prior-c) / max(span,vec3f(1e-6));
                let rain = u.flags.y * clamp(max(delta.r,max(delta.g,delta.b)),0.,1.);
                result = mix(c, a, clamp(weight * u.blend.x * mix(u.blend.z,1.,contrast) * (1.-rain), 0., 1.));
            }
        }
    }
    textureStore(out,p,vec4f(result,stored));
}
