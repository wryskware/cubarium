// A block of 32 claim entries from one retained 8³ plant page. A draw covers
// only pages projecting into the scissored tile, including overlapping laps.
struct ShadowPush {
    projection: vec4<f32>, // slopes, x0 and z0
    scale: vec4<f32>,      // NDC scales x/z, reciprocal world height, fade seconds
    flags: vec4<u32>,      // excluded species, slice top, coverage choice, clock bits
}
var<immediate> shadow: ShadowPush;
@group(1) @binding(0) var<storage, read> pages: array<vec2<u32>>;
@group(1) @binding(1) var<storage, read> claims: array<vec4<u32>>;
@group(1) @binding(2) var<storage, read> expanded: array<vec4<u32>>;
@group(1) @binding(3) var<storage, read> records: array<u32>;

@vertex
fn cachedPlant(@location(0) job: vec4<i32>, @builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    setWorld();
    let span = pages[job.x];
    let i = span.x + u32(job.y) + vertex / 6u;
    var out = vec4(2., 2., 0., 1.);
    if (i < span.y) {
        let e = claims[i];
        let slot = e.x >> 12u;
        let species = (records[slot * 32u + 6u] >> 8u) & 255u;
        let c = expanded[e.z];
        let atCell = vec3<i32>(i32(c.x & 4095u), i32((c.x >> 12u) & 1023u), i32(c.x >> 22u));
        let v = at(atCell.x, atCell.y, atCell.z);
        let part = i32(e.y & 7u);
        let crown = (part == CROWN || part == CROWN_HEART) && (c.w & (1u << 30u)) == 0u;
        let enabled = species >= 32u || (shadow.flags.x & (1u << (species & 31u))) == 0u;
        let toward = vec3(shadow.projection.x, 1., shadow.projection.y);
        let stepDir = vec3<i32>(sign(toward));
        let buried = solidAt(atCell.x, atCell.y + 1, atCell.z)
            && (stepDir.x == 0 || solidAt(atCell.x + stepDir.x, atCell.y, atCell.z))
            && (stepDir.z == 0 || solidAt(atCell.x, atCell.y, atCell.z + stepDir.z));
        if (enabled && (e.y & 64u) != 0u && !solidV(v) && !buried && atCell.y < i32(shadow.flags.y)
            && (part == TRUNK || (crown && !crownLets(v, atCell)))) {
            let age = bitcast<f32>(shadow.flags.w) - bitcast<f32>(c.z);
            let growth = smoothstep(0., max(shadow.scale.w, 0.000001), age);
            let fraction = select(growth, 1. - growth, (c.y & 0x80000u) != 0u);
            let coverage = select(1., fraction, shadow.flags.z != 0u);
            let hash = f32(cellHash(atCell.x, atCell.y, atCell.z, 33) & 65535u) / 65536.;
            if (hash < coverage) {
                let corner = array(vec2(-.5,-.5),vec2(.5,-.5),vec2(.5,.5),
                                   vec2(-.5,-.5),vec2(.5,.5),vec2(-.5,.5))[vertex % 6u];
                var face = vec3(corner.x, .5, corner.y);
                if (abs(toward.x) >= max(1., abs(toward.z))) { face = vec3(sign(toward.x)*.5, corner.x, corner.y); }
                else if (abs(toward.z) > 1.) { face = vec3(corner.x, corner.y, sign(toward.z)*.5); }
                let p = vec3<f32>(atCell) + .5 + face + vec3(f32(job.z * W), 0., f32(job.w * D));
                let q = p.xz - p.y * shadow.projection.xy - shadow.projection.zw;
                out = vec4(q * shadow.scale.xy + vec2(-1.,1.), p.y * shadow.scale.z, 1.);
            }
        }
    }
    return out;
}

@vertex
fn clearShadowTile(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(array(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.))[i], 0., 1.);
}
