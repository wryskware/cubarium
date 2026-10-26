// Unchanged types and geometry helpers, verbatim from the same main as main.wgsl.
struct Cursor {
    c: vec3<i32>,   // the cell (x unwrapped)
    t: f32,         // where the ray enters it
    axis: i32,      // across which axis
}

struct Hit {
    c: vec3<i32>,
    axis: i32,
    t: f32,
    v: vec4<u32>,
    found: bool,
}

struct RcFace {
    U: vec3<i32>,   // across the face's texels (du), left to right seen from outside
    V: vec3<i32>,   // toward its dv = 0 edge: up on a side face, back (+z) on a top or bottom
    du: i32,
    dv: i32,
    k: i32,         // which face (the grain's salt and the surface output's k)
    pc: vec3<f32>,  // the texel's centre, on the face
}

struct Shade {
    rgb: vec3<f32>,
    bands: u32,
}

struct Probe {
    kind: u32,
    c: vec3<i32>,
    n: vec3<i32>,
    v: vec4<u32>,
    t: f32,          // along the unit ray; SKY_DEPTH for none
    o: vec3<f32>,
    d: vec3<f32>,
    f: RcFace,
}

struct RcWalk {
    t: f32,              // where it first met water, along it; -1 for none
    ec: vec3<i32>,       // that water's cell
    en: vec3<i32>,       // and the normal it came in through
    mode: u32,
    n: vec3<f32>,        // RC-STREAM B: the smooth field's normal at the entry
    fallA: f32,          // RC-STREAM C: the falling water's opacity along the ray
    trans: vec3<f32>,    // what is left of the light behind
    scatter: vec3<f32>,  // in-scatter, unlit and unhazed, weighted by transmission
    hazeW: f32,          // the haze share of that in-scatter
}

struct RcTerms {
    ratio: vec3<f32>,    // the ladder's light at the entry over open sunlit sky
    refl: vec3<f32>,     // what the surface mirrors
    f: f32,              // the mirror's share (0 off a surface)
    ring: f32,
    foam: f32,
    glint: f32,
    hz: f32,             // the surface's haze
    streak: f32,         // falling water: 1 on a streak
    // Where the mirror starts and its normal (`rcMirrorRay`: any ray's reflection off the
    // entry), whether its rays keep today's floor of 0.05 up, and the surface's view depth.
    mo: vec3<f32>,
    mn: vec3<f32>,
    mclamp: f32,
    mdepth: f32,
    film: f32,           // a lit top's film (`rcThin`; 0 elsewhere): the mirror's share's factor
}

struct MsHit {
    c: vec3<i32>,    // the cell, x unwrapped (on its lap)
    n: vec3<i32>,
    p: vec3<f32>,    // the sample's point on the face
    kind: u32,       // KIND_TERRAIN or KIND_STAMPED
}

struct MwMirror {
    rgb: vec3<f32>,
    hit: vec2<u32>,      // the texel it met (`rcKey`; the sky's for none), its cell (x on
    c: vec3<i32>,        // the ray's lap) and normal
    n: vec3<i32>,
    keys: vec4<u32>,
    c0: vec3<f32>,
    c1: vec3<f32>,
}

struct FogSpan {
    entry: f32,   // where the ray reaches the band (the segment's end if it never does)
    band: f32,    // its length in the band
    above: f32,   // the exponential tail's integral over the rest
}

fn rcRcp(d: vec3<f32>) -> vec3<f32> {
    return select(vec3(1e30), 1.0 / d, abs(d) > vec3(1e-7));
}

fn rcBounds(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, c: vec3<i32>) -> vec3<f32> {
    let b = vec3<f32>(c + select(vec3(0), vec3(1), st > vec3(0)));
    return select(vec3(1e30), (b - o) * rcp, abs(d) > vec3(1e-7));
}

fn rcSkip(o: vec3<f32>, d: vec3<f32>, rcp: vec3<f32>, st: vec3<i32>, c: vec3<i32>, B: i32) -> Cursor {
    let wx = wrapX(c.x);
    let bx = (wx / B) * B;
    var lo = vec3(c.x - (wx - bx), (c.y / B) * B, (c.z / B) * B);
    var hi = lo + vec3(min(B, W - bx), B, B);
    if (WRAP_Z) {
        let wz = wrapZ(c.z);
        let bz = (wz / B) * B;
        lo.z = c.z - (wz - bz);
        hi.z = lo.z + min(B, D - bz);
    }
    let bound = vec3<f32>(select(lo, hi, st > vec3(0)));
    let tb = select(vec3(1e30), (bound - o) * rcp, abs(d) > vec3(1e-7));
    var cur: Cursor;
    cur.axis = select(select(2, 1, tb.y < tb.z), 0, tb.x < tb.y && tb.x < tb.z);
    cur.t = min(tb.x, min(tb.y, tb.z));
    var n = clamp(vec3<i32>(floor(o + d * cur.t)), lo, hi - vec3(1));
    if (cur.axis == 0) { n.x = select(lo.x - 1, hi.x, st.x > 0); }
    else if (cur.axis == 1) { n.y = select(lo.y - 1, hi.y, st.y > 0); }
    else { n.z = select(lo.z - 1, hi.z, st.z > 0); }
    cur.c = n;
    return cur;
}

fn rcB1(c: vec3<i32>) -> vec3<i32> { return vec3(wrapX(c.x) >> 2u, c.y >> 2u, wrapZ(c.z) >> 2u); }

fn rcB2(c: vec3<i32>) -> vec3<i32> { return vec3(wrapX(c.x) >> 4u, c.y >> 4u, wrapZ(c.z) >> 4u); }

fn rcNormal(axis: i32, st: vec3<i32>) -> vec3<i32> {
    if (axis == 0) { return vec3(-st.x, 0, 0); }
    if (axis == 1) { return vec3(0, -st.y, 0); }
    return vec3(0, 0, -st.z);
}

fn rcAlong(local: vec3<f32>, a: vec3<i32>) -> f32 {
    let af = vec3<f32>(a);
    return dot(local, max(af, vec3(0.0))) + dot(vec3(1.0) - local, max(-af, vec3(0.0)));
}

fn rcFrame(c: vec3<i32>, n: vec3<i32>, p: vec3<f32>) -> RcFace {
    var f: RcFace;
    if (n.y != 0) {
        f.U = vec3(1, 0, 0);
        f.V = vec3(0, 0, 1);
        f.k = select(5, 1, n.y > 0);
    } else if (n.z != 0) {
        f.U = vec3(-n.z, 0, 0);
        f.V = vec3(0, 1, 0);
        f.k = select(2, 0, n.z < 0);
    } else {
        f.U = vec3(0, 0, n.x);
        f.V = vec3(0, 1, 0);
        f.k = select(4, 3, n.x < 0);
    }
    let local = clamp(p - vec3<f32>(c), vec3(0.0), vec3(1.0));
    f.du = clamp(i32(floor(rcAlong(local, f.U) * f32(S))), 0, S - 1);
    f.dv = clamp(i32(floor((1.0 - rcAlong(local, f.V)) * f32(S))), 0, S - 1);
    rcTexelCentre(&f, c, n);
    return f;
}

fn rcTexelCentre(f: ptr<function, RcFace>, c: vec3<i32>, n: vec3<i32>) {
    let au = (f32((*f).du) + 0.5) / f32(S);
    let av = 1.0 - (f32((*f).dv) + 0.5) / f32(S);
    let Uf = vec3<f32>((*f).U);
    let Vf = vec3<f32>((*f).V);
    let loc = max(vec3<f32>(n), vec3(0.0))
        + max(Uf, vec3(0.0)) * au + max(-Uf, vec3(0.0)) * (1.0 - au)
        + max(Vf, vec3(0.0)) * av + max(-Vf, vec3(0.0)) * (1.0 - av);
    (*f).pc = vec3<f32>(c) + loc;
}

fn rcSpan(o: vec3<f32>, d: vec3<f32>, tStart: f32, reach: f32) -> vec3<f32> {
    var t0 = tStart;
    var t1 = reach;
    var axis = 1.0;
    if (abs(d.y) < 1e-7) {
        if (o.y < 0.0 || o.y > f32(TOP)) { return vec3(1.0, 0.0, 0.0); }
    } else {
        let a = (0.0 - o.y) / d.y;
        let b = (f32(TOP) - o.y) / d.y;
        if (min(a, b) > t0) { t0 = min(a, b); axis = 1.0; }
        t1 = min(t1, max(a, b));
    }
    if (!WRAP_Z) {
        if (abs(d.z) < 1e-7) {
            if (o.z < 0.0 || o.z > f32(D)) { return vec3(1.0, 0.0, 0.0); }
        } else {
            let a = (0.0 - o.z) / d.z;
            let b = (f32(D) - o.z) / d.z;
            if (min(a, b) > t0) { t0 = min(a, b); axis = 2.0; }
            t1 = min(t1, max(a, b));
        }
    }
    return vec3(t0, t1, axis);
}

fn mrStopClass(v: vec4<u32>) -> bool {
    if (solidV(v)) { return false; }
    let part = partOf(v);
    return part == LOG || part == TRUNK || part == ANIMAL_INTERIM || part == CROWN || part == CROWN_HEART;
}

fn mrStops(v: vec4<u32>, c: vec3<i32>) -> bool {
    let part = partOf(v);
    if (part == LOG || part == TRUNK) { return true; }
    if (part == ANIMAL_INTERIM) { return !softMark(v); }
    if (part == CROWN || part == CROWN_HEART) { return !crownLets(v, c) && !cordCell(v); }
    return false;
}

fn mrLets(v: vec4<u32>, c: vec3<i32>) -> f32 {
    let part = partOf(v);
    if (part == LOG || part == ANIMAL_INTERIM) { return 0.0; }
    return 1.0 - plantSize(c.x, c.y, c.z);
}

fn tbHash(key: vec2<u32>, seed: u32) -> u32 {
    var h = (key.x ^ seed) * 0x9E3779B1u ^ (key.y * 0x85EBCA77u + seed);
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    h *= 0x297A2D39u;
    h ^= h >> 15u;
    return h;
}
