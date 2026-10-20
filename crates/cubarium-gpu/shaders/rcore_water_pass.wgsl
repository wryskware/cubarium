// WATER-RASTER's kernels (2026-10-20, `design/render-architecture-2026-10-20.md` §1.3),
// composed after `rcore.wgsl`, `rcore_water.wgsl`, the sky passes and `mesh_shade.wgsl` (whose
// terrain visibility decode, `visTex` and `msKeys` they share): RC-WATER's water drawn from its
// rastered surfaces (`mesh_water.wgsl`) instead of walked from the camera and refined 3x3.
//
// - `waterPrep`, `waterCount`, `waterAlloc`, `waterEmit` (for the chunks whose water changed):
//   the quads of every face of the water volume open to air, one a cell face, for the raster.
// - `waterShade` (every pixel, after the life passes): the samples the raster found water at,
//   grouped by the face texel they met (each group shaded once, as terrain texels are): the
//   volume walk from that entry to the sample's own terrain, the entry's surface terms (the
//   mirror traced once a pixel), each sample's water over its own floor colour, and the
//   pixel's coverage-weighted mean. The life layer (drawn just before) goes under the water
//   where it is behind the surface and over it where it is in front.

// --- the surface builder ---------------------------------------------------------------------
//
// WATER-SPEED (D3, R2): the quads live in chunks of MW_CHUNK x MW_CHUNK columns (full height),
// each a range of one pool with its own draw (`mwArgs`, drawn by one multi-draw), so an edit
// rebuilds only the chunks it touches and a chunk's faces are never cut short silently. A
// build over the listed chunks (`mwBuildList`, `mwAlloc.chunks` of them) runs four kernels:
// `waterPrep` (counts to 0), `waterCount` (each chunk's faces counted), `waterAlloc` (a chunk
// whose faces outgrow its range takes a new one, half as big again, from the pool's tail; the
// draw is what is stored) and `waterEmit` (the faces written). A pool too small adds what no
// range held to `mwAlloc.overflow`; the host reads that back and grows the pool.

const MW_CHUNK = 16;
struct MwChunk {
    offset: u32,             // its range of the pool
    cap: u32,
    count: atomic<u32>,      // counted faces (`waterCount`), then the write cursor (`waterEmit`)
    needed: u32,             // the faces the last build counted
}
struct MwAlloc {
    tail: atomic<u32>,       // the pool's first unused quad
    pool: u32,               // the pool's size, quads
    overflow: atomic<u32>,   // faces no range held since the pool was last laid out
    chunks: u32,             // chunks listed for this build
}
@group(2) @binding(29) var<storage, read_write> mwQuads: array<vec2<u32>>;
@group(2) @binding(32) var<storage, read_write> mwChunks: array<MwChunk>;
@group(2) @binding(33) var<storage, read_write> mwArgs: array<vec4<u32>>;
@group(2) @binding(34) var<storage, read_write> mwAlloc: MwAlloc;
@group(2) @binding(35) var<storage, read> mwBuildList: array<u32>;
var<private> MW_EMIT: bool;
var<private> MW_CH: u32;

// RC-STREAM B's field cells (`rcWaterWalk`'s smooth branch marches them): falling water, a pool
// cell under a fall above its water line, and dry open cells beside a fall.
fn mwField(x: i32, y: i32, z: i32, v: vec4<u32>) -> bool {
    if (v.g != 0u) {
        if (fallingAt(x, y, z)) { return true; }
        return fillPxQ(i32(v.g)) < S && rcFallsCell(x, y + 1, z);
    }
    return rcNearFalls(vec3(x, y, z));
}

// The rows of S the water box of cell (x, y, z) fills from its floor (0: none), as the walk
// draws it under falling-water look `look`: the fill's rows; a falling cell in free fall its
// whole cell under A and C; B's field cells their whole cell (the field lies inside them).
// Cells at or over the slicer's cut hold none.
fn mwBoxRows(x: i32, y: i32, z: i32, look: u32) -> i32 {
    if (y < 0 || y >= TOP || z < 0 || z >= D) { return 0; }
    let v = at(x, y, z);
    if (solidV(v)) { return 0; }
    if (look == SL_SMOOTH && mwField(x, y, z, v)) { return S; }
    if (v.g == 0u) { return 0; }
    if ((look == SL_NO_EDGES || look == SL_SHEET) && fallingAt(x, y, z)
        && (rcWetOpen(at(x, y + 1, z)) || freeQ(x, y - 1, z) == 0)) {
        return S;
    }
    return fillPxQ(i32(v.g));
}

fn mwEmit(c: vec3<i32>, k: u32, lo: i32, hi: i32) {
    let i = atomicAdd(&mwChunks[MW_CH].count, 1u);
    if (!MW_EMIT || i >= mwChunks[MW_CH].cap) { return; }
    let at = mwChunks[MW_CH].offset + i;
    if (at >= arrayLength(&mwQuads)) { return; }
    let cell = u32(wrapX(c.x)) | (u32(c.y) << 12u) | (u32(c.z) << 21u);
    mwQuads[at] = vec2(cell, k | (u32(lo) << 3u) | (u32(hi) << 8u));
}

// A workgroup a 4^3 brick of a listed chunk (x: the list's chunks, MW_CHUNK / 4 bricks each;
// y: the bricks up to the cut; z: the chunk's rows of bricks): one without water (for B,
// without water in it or a face neighbour) holds no box.
fn mwBuild(wid: vec3<u32>, lid: vec3<u32>) {
    rcSetup();
    let per = u32(MW_CHUNK / 4);
    let li = wid.x / per;
    if (li >= mwAlloc.chunks) { return; }
    let ch = mwBuildList[li];
    MW_CH = ch;
    let nx = (u32(W) + u32(MW_CHUNK) - 1u) / u32(MW_CHUNK);
    let b = vec3<i32>(i32((ch % nx) * per + wid.x % per), i32(wid.y), i32((ch / nx) * per + wid.z));
    if (b.x * 4 >= W || b.z * 4 >= D) { return; }
    let look = rcStreamLook();
    var wet = (textureLoad(brick1, b, 0).r & BIT_WATER) != 0u;
    if (!wet && look == SL_SMOOTH) {
        let dims = vec3<i32>(textureDimensions(brick1));
        for (var i = 0; i < 6; i++) {
            var e = vec3(0);
            e[i / 2] = select(-1, 1, i % 2 == 1);
            var q = b + e;
            q.x = (q.x + dims.x) % dims.x;
            if (q.y < 0 || q.y >= dims.y || q.z < 0 || q.z >= dims.z) { continue; }
            wet = wet || (textureLoad(brick1, q, 0).r & BIT_WATER) != 0u;
        }
    }
    if (!wet) { return; }
    let c = b * 4 + vec3<i32>(lid);
    if (c.x >= W || c.y >= TOP || c.z >= D) { return; }
    let rows = mwBoxRows(c.x, c.y, c.z, look);
    if (rows == 0) { return; }
    // The top: inside the cell, or the cell's top with no box over it (a cell over the cut has
    // none: the cut shows the water's surface) and no terrain on it.
    let above = c.y + 1 < TOP && solidAt(c.x, c.y + 1, c.z);
    if (rows < S || (mwBoxRows(c.x, c.y + 1, c.z, look) == 0 && !above)) {
        mwEmit(c, 1u, rows, rows);
    }
    // The floor, over open air or a box short of the cell above it.
    if (c.y > 0 && !solidAt(c.x, c.y - 1, c.z) && mwBoxRows(c.x, c.y - 1, c.z, look) < S) {
        mwEmit(c, 5u, 0, 0);
    }
    // The sides: above whatever water stands beside, the whole box at the world's edge in z,
    // none against terrain. k: 0 -z, 2 +z, 3 -x, 4 +x.
    var ks = array(0u, 2u, 3u, 4u);
    var es = array(vec2(0, -1), vec2(0, 1), vec2(-1, 0), vec2(1, 0));
    for (var i = 0; i < 4; i++) {
        let k = ks[i];
        let e = es[i];
        let nz = c.z + e.y;
        if (nz < 0 || nz >= D) {
            mwEmit(c, k, 0, rows);
            continue;
        }
        if (solidAt(c.x + e.x, c.y, nz)) { continue; }
        let rn = mwBoxRows(c.x + e.x, c.y, nz, look);
        if (rn < rows) { mwEmit(c, k, rn, rows); }
    }
}

@compute @workgroup_size(64)
fn waterPrep(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= mwAlloc.chunks) { return; }
    atomicStore(&mwChunks[mwBuildList[gid.x]].count, 0u);
}

@compute @workgroup_size(4, 4, 4)
fn waterCount(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    MW_EMIT = false;
    mwBuild(wid, lid);
}

@compute @workgroup_size(64)
fn waterAlloc(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= mwAlloc.chunks) { return; }
    let ch = mwBuildList[gid.x];
    let need = atomicLoad(&mwChunks[ch].count);
    var off = mwChunks[ch].offset;
    var cap = mwChunks[ch].cap;
    if (need > cap) {
        let want = (need + need / 2u + 63u) / 64u * 64u;
        let at = atomicAdd(&mwAlloc.tail, want);
        if (at + want <= mwAlloc.pool) {
            off = at;
            cap = want;
        } else {
            atomicAdd(&mwAlloc.overflow, need - cap);
        }
    }
    mwChunks[ch].offset = off;
    mwChunks[ch].cap = cap;
    mwChunks[ch].needed = need;
    atomicStore(&mwChunks[ch].count, 0u);
    // The draw: what the range holds.
    mwArgs[ch] = vec4(min(need, cap) * 6u, 1u, off * 6u, 0u);
}

@compute @workgroup_size(4, 4, 4)
fn waterEmit(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    MW_EMIT = true;
    mwBuild(wid, lid);
}

// --- the shade ---------------------------------------------------------------------------------

// The world's inputs leave a pass two images: the water's visibility and the mesh's
// (`visTex`). The core's images it reads come as copies in storage buffers, rows of
// `mwc.rows.x` texels (`rows.y` for the surface): the dry picture (antialiased), the centre
// colour, the life layer (premultiplied) and the surface after the life passes.
@group(2) @binding(20) var waterVis: texture_multisampled_2d<u32>;
@group(2) @binding(21) var<storage, read> mwFinal: array<vec2<u32>>;
@group(2) @binding(22) var<storage, read> mwLife: array<vec2<u32>>;
@group(2) @binding(23) var<storage, read> mwSurface: array<vec4<u32>>;
@group(2) @binding(30) var<storage, read> mwCentre: array<vec2<u32>>;
@group(2) @binding(24) var outFinal: texture_storage_2d<rgba16float, write>;
@group(2) @binding(25) var outCentre: texture_storage_2d<rgba16float, write>;
@group(2) @binding(26) var outWater: texture_storage_2d<r32float, write>;
@group(2) @binding(27) var outWetSurface: texture_storage_2d<rgba32uint, write>;
struct MwCam {
    vp: mat4x4<f32>,     // the core's view-projection: where a mirrored point lands
    k: vec4<f32>,        // x: the terrain's samples are the mesh's (`visTex`, `msKeys`; 0: the
                         // ray primary's picture); y: the sky passes draw (their sky in the
                         // mirror); z: the life layer was drawn
    rows: vec4<u32>,     // texels a row of the 8-byte copies, and of the surface's
}
@group(2) @binding(28) var<uniform> mwc: MwCam;

fn mwHalf4(v: vec2<u32>) -> vec4<f32> { return vec4(unpack2x16float(v.x), unpack2x16float(v.y)); }
fn mwAt8(q: vec2<i32>) -> u32 { return u32(q.y) * mwc.rows.x + u32(q.x); }
fn mwFinalAt(q: vec2<i32>) -> vec4<f32> { return mwHalf4(mwFinal[mwAt8(q)]); }
fn mwCentreAt(q: vec2<i32>) -> vec4<f32> { return mwHalf4(mwCentre[mwAt8(q)]); }
fn mwLifeAt(q: vec2<i32>) -> vec4<f32> {
    if (mwc.k.z < 0.5) { return vec4(0.0); }
    return mwHalf4(mwLife[mwAt8(q)]);
}
fn mwSurfaceAt(q: vec2<i32>) -> vec4<u32> { return mwSurface[u32(q.y) * mwc.rows.y + u32(q.x)]; }

const MW_MAX = 8;

struct MwHit {
    c: vec3<i32>,    // the water's cell, x on its lap
    n: vec3<i32>,
    p: vec3<f32>,    // the sample's point on the face
}

fn mwDecode(v: vec4<u32>) -> MwHit {
    let cell = v.x | (v.y << 16u);
    let lap = i32(v.w >> 8u) - 128;
    var h: MwHit;
    h.n = msNormalOf(i32((v.w >> 1u) & 7u));
    h.c = vec3(i32(cell & 0xFFFu) + lap * W, i32((cell >> 12u) & 0x1FFu), i32(cell >> 21u));
    let a = select(select(2, 1, h.n.y != 0), 0, h.n.x != 0);
    let ua = (a + 1) % 3;
    let va = (a + 2) % 3;
    var p = vec3<f32>(h.c);
    p[ua] += (f32(v.z & 0xFFu) + 0.5) / 256.0;
    p[va] += (f32(v.z >> 8u) + 0.5) / 256.0;
    if (h.n.y > 0) {
        p.y += f32(((v.w >> 4u) & 15u) + 1u) / f32(S);
    } else if (h.n.y == 0) {
        p[a] += select(0.0, 1.0, h.n[a] > 0);
    }
    h.p = p;
    return h;
}

// Where sample `s` of `n` lies in its pixel: the standard sample positions (Vulkan's,
// Direct3D's and WebGPU's).
fn mwSampleAt(s: i32, n: i32) -> vec2<f32> {
    if (n == 4) {
        var p4 = array(vec2(0.375, 0.125), vec2(0.875, 0.375), vec2(0.125, 0.625), vec2(0.625, 0.875));
        return p4[s & 3];
    }
    if (n == 8) {
        var p8 = array(vec2(0.5625, 0.3125), vec2(0.4375, 0.6875), vec2(0.8125, 0.5625), vec2(0.3125, 0.1875),
                       vec2(0.1875, 0.8125), vec2(0.0625, 0.4375), vec2(0.6875, 0.9375), vec2(0.9375, 0.0625));
        return p8[s & 7];
    }
    return vec2(0.5);
}

// The camera's ray through sample `s` of pixel `p`, and how far along it the face of `h` is
// (its plane: the decoded point's own in the normal's axis).
struct MwRay {
    o: vec3<f32>,
    d: vec3<f32>,
    t: f32,
}

fn mwRay(p: vec2<i32>, s: i32, n: i32, hp: vec3<f32>, hn: vec3<i32>) -> MwRay {
    let q = vec2<f32>(p) + mwSampleAt(s, n);
    var r: MwRay;
    r.o = rcRayO(q);
    r.d = rcRayD(q);
    let a = select(select(2, 1, hn.y != 0), 0, hn.x != 0);
    if (abs(r.d[a]) > 1e-6) {
        r.t = (hp[a] - r.o[a]) / r.d[a];
    } else {
        r.t = dot(hp - r.o, r.d);
    }
    return r;
}

// What the mirror shows where it ran out into the sky, with the sky passes on: their sky at
// the picture point the mirrored point lands on (today's rule: the backdrop behind the
// mirrored point), the placeholder `fallback` behind the camera.
fn mwMirrorSky(pe: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let c = mwc.vp * vec4(pe, 1.0);
    if (c.w <= 1e-6) { return fallback; }
    let ndc = c.xy / c.w;
    let size = vec2<f32>(rcSize());
    let q = clamp(vec2((ndc.x * 0.5 + 0.5) * size.x, (0.5 - ndc.y * 0.5) * size.y), vec2(0.0), size);
    return skSky(q).rgb;
}

// One sample's mirror: what its own reflected ray (`rcMirrorRay` off the entry's terms
// `tr`) meets, the sky passes' sky where it runs out into the sky (with them on). A hit's
// shade depends on its texel alone, so the last two texels' shades are passed in and out
// (`keys`: xy the last, zw the one before; `cols` likewise) for the next sample to reuse.
struct MwMirror {
    rgb: vec3<f32>,
    hit: vec2<u32>,      // the texel it met (`rcKey`; the sky's for none), its cell (x on
    c: vec3<i32>,        // the ray's lap) and normal
    n: vec3<i32>,
    keys: vec4<u32>,
    c0: vec3<f32>,
    c1: vec3<f32>,
}

fn mwMirror(tr: RcTerms, d: vec3<f32>, keys: vec4<u32>, c0: vec3<f32>, c1: vec3<f32>) -> MwMirror {
    var m: MwMirror;
    m.keys = keys;
    m.c0 = c0;
    m.c1 = c1;
    let r = rcMirrorRay(tr, d);
    let pr = rcReflectHit(tr.mo, r);
    let key = rcKey(pr);
    m.hit = key;
    m.c = pr.c;
    m.n = pr.n;
    if (pr.kind == KIND_SKY) {
        m.rgb = rcSkyDir(r);
        if (mwc.k.y > 0.5) { m.rgb = mwMirrorSky(RC_MIRROR_END.xyz, m.rgb); }
        return m;
    }
    if (all(key == keys.xy)) {
        m.rgb = c0;
    } else if (all(key == keys.zw)) {
        m.rgb = c1;
    } else {
        m.rgb = rcReflectShade(pr, tr.mdepth);
        m.keys = vec4(key, keys.xy);
        m.c1 = c0;
        m.c0 = m.rgb;
    }
    return m;
}

// Whether mirror ray `r` from `o` meets face `n` of cell `c` at texel `key` (what a nearly
// parallel ray from the same point met unhindered: the texel's shade is the same).
fn mwSameTexel(o: vec3<f32>, r: vec3<f32>, c: vec3<i32>, n: vec3<i32>, key: vec2<u32>) -> bool {
    let a = select(select(2, 1, n.y != 0), 0, n.x != 0);
    if (abs(r[a]) < 1e-6) { return false; }
    let t = (f32(c[a]) + select(0.0, 1.0, n[a] > 0) - o[a]) / r[a];
    if (t <= 0.0) { return false; }
    let pt = o + r * t;
    let local = pt - vec3<f32>(c);
    if (any(local < vec3(-1e-4)) || any(local > vec3(1.0 + 1e-4))) { return false; }
    let f = rcFrame(c, n, pt);
    return (u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u)) == (key.y & 0x7FFu);
}

// The sky where mirror ray `r` from `o` runs out (the placeholder, or the sky passes' with
// them on).
fn mwMirrorSkyAlong(o: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let sky = rcSkyDir(r);
    if (mwc.k.y < 0.5) { return sky; }
    let tCap = u.waterL.w / (abs(r.x) + abs(r.y) + abs(r.z));
    let span = rcSpan(o, r, 0.0, tCap);
    return mwMirrorSky(o + r * select(tCap, span.y, span.x < span.y), sky);
}

// A sample's ray direction.
fn mwSampleDir(p: vec2<i32>, s: i32, n: i32) -> vec3<f32> {
    return rcRayD(vec2<f32>(p) + mwSampleAt(s, n));
}

// The pixels `waterShade` leaves to `waterExtra` (its indirect arguments are the head; the
// extra pass reads the list as `rcore.wgsl`'s `refineList`).
struct MwListHead {
    groups: atomic<u32>,
    y: u32,
    z: u32,
    count: atomic<u32>,
}
struct MwList {
    head: MwListHead,
    px: array<u32>,
}
@group(2) @binding(31) var<storage, read_write> mwList: MwList;

// A visibility sample's texel: its cell, face, lap and plane, and its texel on the face
// (in the raster's own axes).
fn mwKey(v: vec4<u32>) -> vec3<u32> {
    let texel = (((v.z & 0xFFu) * u32(S)) >> 8u) | ((((v.z >> 8u) * u32(S)) >> 8u) << 8u);
    return vec3(v.x | (v.y << 16u), v.w, texel);
}

// The life layer's view depth at pixel `p` (it drew there): the surface the life passes wrote
// here or, on a silhouette too thin for them to write it, the nearest beside; 0 (in front of
// everything) if none says.
fn mwLifeDepth(p: vec2<i32>, size: vec2<i32>) -> f32 {
    let own = mwSurfaceAt(p);
    if (((own.y >> 11u) & 3u) >= 2u) { return bitcast<f32>(own.z); }
    var z = SKY_DEPTH;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = clamp(p + vec2(i, j), vec2(0), size - 1);
            let s = mwSurfaceAt(q);
            if (((s.y >> 11u) & 3u) >= 2u && mwLifeAt(q).a > 0.0) {
                z = min(z, bitcast<f32>(s.z));
            }
        }
    }
    return select(0.0, z, z < SKY_DEPTH);
}

// The emitter light the bloom takes from surface `surf`, seen through water `trans` (the
// pixel's mean transmission) whose nearest entry is at view depth `nearest`; the wet flag.
fn mwWetSurface(surf: vec4<u32>, nearest: f32, trans: vec3<f32>) -> vec4<u32> {
    var ws = surf;
    if (bitcast<f32>(surf.z) >= nearest - 1e-3) {
        let e = rcLinear(unpack4x8unorm(surf.w).rgb) * trans;
        ws.w = (pack4x8unorm(vec4(rcSrgb(e), 0.0)) & 0xFFFFFFu) | (surf.w & 0xFF000000u);
    }
    ws.w |= 0xFF000000u;
    return ws;
}

fn mwDry(p: vec2<i32>, dry: vec4<f32>, life: vec4<f32>, centre: vec4<f32>, surf: vec4<u32>) {
    textureStore(outFinal, p, vec4(life.rgb + (1.0 - life.a) * dry.rgb, life.a + (1.0 - life.a) * dry.a));
    textureStore(outCentre, p, centre);
    textureStore(outWater, p, vec4(SKY_DEPTH, 0.0, 0.0, 0.0));
    textureStore(outWetSurface, p, surf);
}

// Whether a pixel's `msKeys` word `m` is texel `want` (cell; texel and kind): its bits above
// the texel and kind are LOD-EDGES' class (material, bands, sun; MESH-GLYPHS' stamped bit).
fn mwKeyIs(m: vec2<u32>, want: vec2<u32>) -> bool {
    return m.x == want.x && (m.y & KEY_TEXEL) == want.y;
}

// The floor colour under sample `s` of mesh pixel `p` (alpha 1; the sky's placeholder with
// alpha 0), found as the mesh's own passes find a texel's: the pixel's main texel's or a
// neighbour's; alpha -1 if neither is it.
fn mwFloor(p: vec2<i32>, isize: vec2<i32>, s: i32, dPix: vec3<f32>) -> vec4<f32> {
    let v = textureLoad(visTex, p, s);
    if ((v.w & 1u) == 0u) { return vec4(rcSkyDir(dPix), 0.0); }
    let h = msDecode(v);
    let f = rcFrame(h.c, h.n, h.p);
    let want = vec2(msCell(h.c), u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u) | (h.kind << 11u));
    // The pixel itself first, then its eight neighbours.
    if (mwKeyIs(msKeys[p.y * isize.x + p.x], want)) { return vec4(mwCentreAt(p).rgb, 1.0); }
    for (var i = 0; i < 9; i++) {
        if (i == 4) { continue; }
        let q = clamp(p + vec2(i % 3 - 1, i / 3 - 1), vec2(0), isize - 1);
        if (mwKeyIs(msKeys[q.y * isize.x + q.x], want)) { return vec4(mwCentreAt(q).rgb, 1.0); }
    }
    return vec4(0.0, 0.0, 0.0, -1.0);
}

fn mwListPixel(p: vec2<i32>) {
    let i = atomicAdd(&mwList.head.count, 1u);
    if (i % 64u == 0u) { atomicAdd(&mwList.head.groups, 1u); }
    mwList.px[i] = u32(p.x) | (u32(p.y) << 16u);
}

// What a workgroup shares: each thread's two entry texels (xy its key; w 1 where its terms
// can be shared), and each distinct texel's slot (taken by its first asker): where its ray
// met it, and its terms, worked by the slots' own threads, one a slot (a GPU runs a warp's
// threads in step, so terms worked by any one thread of a warp would cost them all).
const MW_GROUP = 128u;
const MW_SLOTS = 32u;
const MW_HITS = 24u;
struct MwSlot {
    o: vec3<f32>,
    t: f32,
    d: vec3<f32>,
    mode: u32,
    ec: vec3<i32>,
    en: vec3<i32>,
}
var<workgroup> wgKey: array<vec4<u32>, MW_GROUP>;
var<workgroup> wgKey1: array<vec4<u32>, MW_GROUP>;
var<workgroup> wgSlot: array<vec2<u32>, MW_GROUP>;
var<workgroup> wgCount: atomic<u32>;
var<workgroup> wgSlots: array<MwSlot, MW_SLOTS>;
var<workgroup> wgTerms: array<RcTerms, MW_SLOTS>;
// The mirrors' hits likewise (the asks reuse `wgKey`, `wgKey1`): each distinct face texel a
// sample's mirror met, shaded by a thread of its own.
struct MwHitSlot {
    kind: u32,
    c: vec3<i32>,
    n: vec3<i32>,
    v: vec4<u32>,
    t: f32,
    o: vec3<f32>,
    d: vec3<f32>,
    depth0: f32,
}
var<workgroup> wgHitSlot: array<vec2<u32>, MW_GROUP>;
var<workgroup> wgHitCount: atomic<u32>;
var<workgroup> wgHits: array<MwHitSlot, MW_HITS>;
var<workgroup> wgHitCol: array<vec3<f32>, MW_HITS>;

// The first asker (thread, its ask 0 or 1) of texel `key` before ask `g` of thread `li`
// (which is its own first if none).
fn mwOwner(key: vec2<u32>, li: u32, g: u32) -> vec2<u32> {
    if (g == 1u) {
        let a = wgKey[li];
        if (a.w == 1u && all(a.xy == key)) { return vec2(li, 0u); }
    }
    for (var i = 0u; i < li; i++) {
        let a = wgKey[i];
        if (a.w == 1u && all(a.xy == key)) { return vec2(i, 0u); }
        let b = wgKey1[i];
        if (b.w == 1u && all(b.xy == key)) { return vec2(i, 1u); }
    }
    return vec2(li, g);
}

// Every pixel. The common one, with no life under its water, whose water samples met at most two face
// texels on one face plane, each sample's floor a texel the mesh shaded here or beside (any,
// on the ray primary): one walk from the first entry, each texel's terms (a lit texel's
// worked once a workgroup: they depend on the texel alone, but for the mirror's share, which
// each ray takes for itself), each sample's own mirror and its water over its own floor
// colour. Any other is listed for `waterExtra`, which writes it.
@compute @workgroup_size(16, 8)
fn waterShade(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    rcSetup();
    let size = rcSize();
    let inside = gid.x < size.x && gid.y < size.y;
    let p = vec2<i32>(min(gid.xy, size - 1u));
    let isize = vec2<i32>(size);
    let dry = mwFinalAt(p);
    let life = mwLifeAt(p);
    let surf = mwSurfaceAt(p);
    let centreDry = mwCentreAt(p);
    let n = min(i32(textureNumSamples(waterVis)), MW_MAX);
    // The water samples' texels: the first's and (on its plane) one more.
    var f0 = -1;
    var f1 = -1;
    var lw = -1;
    var key0 = vec3(0u);
    var key1 = vec3(0u);
    var nw = 0;
    var simple = true;
    for (var s = 0; s < n; s++) {
        let v = textureLoad(waterVis, p, s);
        if ((v.w & 1u) == 0u) { continue; }
        let k = mwKey(v);
        nw++;
        lw = s;
        if (f0 < 0) {
            f0 = s;
            key0 = k;
        } else if (all(k == key0)) {
        } else if (f1 < 0) {
            f1 = s;
            key1 = k;
        } else if (any(k != key1)) {
            simple = false;
        }
    }
    // What this thread does: 0 nothing (outside the picture), 1 the dry picture, 2 list the
    // pixel, 3 the water.
    var state = select(0u, 1u, inside);
    var h0: MwHit;
    var h1: MwHit;
    var r: MwRay;
    var w: RcWalk;
    let mesh = mwc.k.x > 0.5;
    let dPix = msPixelRay(p);
    if (inside && nw > 0) {
        h0 = mwDecode(textureLoad(waterVis, p, f0));
        h1 = h0;
        if (f1 >= 0) {
            h1 = mwDecode(textureLoad(waterVis, p, f1));
            let a = select(select(2, 1, h0.n.y != 0), 0, h0.n.x != 0);
            simple = simple && all(h1.n == h0.n) && abs(h1.p[a] - h0.p[a]) < 1e-4;
        }
        if (simple && mesh) {
            for (var s = 0; s < n && simple; s++) {
                if ((textureLoad(waterVis, p, s).w & 1u) == 0u) { continue; }
                simple = mwFloor(p, isize, s, dPix).a >= 0.0;
            }
        }
        state = select(2u, 3u, simple);
    }
    var share = vec4(0u);
    if (state == 3u) {
        r = mwRay(p, f0, n, h0.p, h0.n);
        var tEnd = cam.originY.w;
        if (mesh) {
            let tv = textureLoad(visTex, p, f0);
            if ((tv.w & 1u) != 0u) {
                let th = msDecode(tv);
                tEnd = mwRay(p, f0, n, th.p, th.n).t + 0.05;
            }
        } else if (n == 1 && (surf.y & 7u) != 7u) {
            // One ray a pixel: its sample is the centre ray, whose hit is the surface's.
            tEnd = rcTOf(bitcast<f32>(surf.z), r.d) + 0.05;
        }
        RC_SEEN = BIT_WATER;
        w = rcWaterWalk(r.o, r.d, max(r.t - 0.02, 0.0), tEnd);
        // The life layer in front of the water goes over it; behind its surface, the pixel is
        // listed.
        if (w.t >= 0.0 && life.a > 0.0 && mwLifeDepth(p, isize) > w.t * dot(r.d, cam.fwd.xyz) + 1e-3) {
            state = 2u;
        } else if (w.t < 0.0) {
            // No water past the face after all.
            state = 1u;
        } else if (w.mode == WM_LIT && cam.opts2.y == 0u) {
            share = vec4(rcWaterKey(r.o, r.d, w), 0u, 1u);
        }
    }
    // The second texel's: the same walk, entered at that texel along its own ray.
    var share1 = vec4(0u);
    var r1: MwRay;
    if (state == 3u && f1 >= 0) {
        r1 = mwRay(p, f1, n, h1.p, h1.n);
        if (share.w == 1u) {
            let fr = rcFrame(h1.c, h1.n, h1.p);
            let cell = u32(wrapX(h1.c.x)) | (u32(h1.c.y) << 12u) | (u32(h1.c.z) << 21u);
            share1 = vec4(cell, u32(fr.k) | (u32(fr.du) << 3u) | (u32(fr.dv) << 7u), 0u, 1u);
        }
    }
    wgKey[li] = share;
    wgKey1[li] = share1;
    workgroupBarrier();
    // The first asker of each distinct texel takes a slot and leaves its ray there.
    var owner = vec2(li, 0u);
    var owner1 = vec2(li, 1u);
    if (share.w == 1u || share1.w == 1u) {
        if (share.w == 1u) { owner = mwOwner(share.xy, li, 0u); }
        if (share1.w == 1u) { owner1 = mwOwner(share1.xy, li, 1u); }
    var mine = vec2(MW_SLOTS);
        for (var g = 0u; g < 2u; g++) {
            let ask = select(share1, share, g == 0u);
            let own = select(owner1, owner, g == 0u);
            if (ask.w != 1u || any(own != vec2(li, g))) { continue; }
            let slot = atomicAdd(&wgCount, 1u);
            mine[g] = slot;
            if (slot < MW_SLOTS) {
                var sl: MwSlot;
                if (g == 0u) {
                    sl.o = r.o;
                    sl.d = r.d;
                    sl.t = w.t;
                    sl.ec = w.ec;
                    sl.en = w.en;
                } else {
                    sl.o = r1.o;
                    sl.d = r1.d;
                    sl.t = r1.t;
                    sl.ec = h1.c;
                    sl.en = h1.n;
                }
                sl.mode = w.mode;
                wgSlots[slot] = sl;
            }
        }
        wgSlot[li] = mine;
    }
    workgroupBarrier();
    // The slots' terms, a thread a slot.
    let slots = min(atomicLoad(&wgCount), MW_SLOTS);
    if (li < slots) {
        let sl = wgSlots[li];
        var ws: RcWalk;
        ws.t = sl.t;
        ws.ec = sl.ec;
        ws.en = sl.en;
        ws.mode = sl.mode;
        wgTerms[li] = rcWaterTerms(sl.o, sl.d, ws, false);
    }
    workgroupBarrier();
    // Each texel's terms from its slot, or (no slot, or not a lit texel) worked here.
    var tr0: RcTerms;
    var tr1: RcTerms;
    if (state == 3u) {
        var own = vec2(true, f1 >= 0);
        for (var g = 0u; g < 2u; g++) {
            let ask = select(share1, share, g == 0u);
            let o = select(owner1, owner, g == 0u);
            if (ask.w != 1u) { continue; }
            let slot = wgSlot[o.x][o.y];
            if (slot >= MW_SLOTS) { continue; }
            var t = wgTerms[slot];
            let d = select(r1.d, r.d, g == 0u);
            t.f = rcWaterFresnel(t, d);
            t.mdepth = select(r1.t, w.t, g == 0u) * dot(d, cam.fwd.xyz);
            if (g == 0u) { tr0 = t; } else { tr1 = t; }
            own[g] = false;
        }
        for (var g = 0; g < 2; g++) {
            if (!own[g]) { continue; }
            var rg = r;
            var wg = w;
            if (g == 1) {
                rg = r1;
                wg.t = rg.t;
                wg.ec = h1.c;
                wg.en = h1.n;
            }
            let trg = rcWaterTerms(rg.o, rg.d, wg, false);
            if (g == 0) { tr0 = trg; } else { tr1 = trg; }
        }
    }
    // Each sample's own mirror, traced (`msrc`: -1 none; 0, 1 the thread's first or second
    // distinct face texel met, shaded below; 2 the colour in `mcol`). The samples taken first
    // and last go first, so a texel's first trace decides for the rest: a later sample whose
    // ray meets the face texel it met takes its shade; after two traces that met the sky, the
    // rest take the sky. A third distinct face texel lists the pixel.
    var msrc: array<i32, MW_MAX>;
    var mcol: array<vec3<f32>, MW_MAX>;
    var lhOn = vec2(false);
    var lhKey: array<vec2<u32>, 2>;
    var lhHit: array<MwHitSlot, 2>;
    if (state == 3u) {
        var order: array<i32, MW_MAX>;
        var no = 1;
        order[0] = f0;
        if (lw != f0) {
            order[1] = lw;
            no = 2;
        }
        for (var s = 0; s < n; s++) {
            msrc[s] = -1;
            if (s != f0 && s != lw && (textureLoad(waterVis, p, s).w & 1u) != 0u) {
                order[no] = s;
                no++;
            }
        }
        var traced = vec2(0);
        var skyOnly = vec2(true);
        var gHit = vec2(-1);
        for (var j = 0; j < no; j++) {
            let s = order[j];
            var g = 0;
            if (f1 >= 0 && all(mwKey(textureLoad(waterVis, p, s)) == key1)) { g = 1; }
            var tr = tr0;
            if (g == 1) { tr = tr1; }
            if (tr.f <= 0.0) { continue; }
            let rs = rcMirrorRay(tr, mwSampleDir(p, s, n));
            if (gHit[g] >= 0 && mwSameTexel(tr.mo, rs, lhHit[gHit[g]].c, lhHit[gHit[g]].n, lhKey[gHit[g]])) {
                msrc[s] = gHit[g];
                continue;
            }
            if (traced[g] >= 2 && skyOnly[g]) {
                msrc[s] = 2;
                mcol[s] = mwMirrorSkyAlong(tr.mo, rs);
                continue;
            }
            let pr = rcReflectHit(tr.mo, rs);
            traced[g] += 1;
            if (pr.kind == KIND_SKY) {
                msrc[s] = 2;
                mcol[s] = rcSkyDir(rs);
                if (mwc.k.y > 0.5) { mcol[s] = mwMirrorSky(RC_MIRROR_END.xyz, mcol[s]); }
                continue;
            }
            skyOnly[g] = false;
            let key = rcKey(pr);
            var at = -1;
            for (var i = 0; i < 2; i++) {
                if (lhOn[i] && all(lhKey[i] == key)) { at = i; }
            }
            if (at < 0) {
                at = select(1, 0, !lhOn[0]);
                if (lhOn[at]) {
                    state = 2u;
                    break;
                }
                lhOn[at] = true;
                lhKey[at] = key;
                var hs: MwHitSlot;
                hs.kind = pr.kind;
                hs.c = pr.c;
                hs.n = pr.n;
                hs.v = pr.v;
                hs.t = pr.t;
                hs.o = pr.o;
                hs.d = pr.d;
                hs.depth0 = tr.mdepth;
                lhHit[at] = hs;
            }
            msrc[s] = at;
            if (gHit[g] < 0) { gHit[g] = at; }
        }
    }
    let hit0 = state == 3u && lhOn[0];
    let hit1 = state == 3u && lhOn[1];
    wgKey[li] = select(vec4(0u), vec4(lhKey[0], 0u, 1u), hit0);
    wgKey1[li] = select(vec4(0u), vec4(lhKey[1], 0u, 1u), hit1);
    workgroupBarrier();
    var hOwner = vec2(li, 0u);
    var hOwner1 = vec2(li, 1u);
    if (hit0) { hOwner = mwOwner(lhKey[0], li, 0u); }
    if (hit1) { hOwner1 = mwOwner(lhKey[1], li, 1u); }
    var hMine = vec2(MW_HITS);
    for (var g = 0u; g < 2u; g++) {
        let ask = select(hit1, hit0, g == 0u);
        let own = select(hOwner1, hOwner, g == 0u);
        if (!ask || any(own != vec2(li, g))) { continue; }
        let slot = atomicAdd(&wgHitCount, 1u);
        hMine[g] = slot;
        if (slot < MW_HITS) { wgHits[slot] = lhHit[g]; }
    }
    wgHitSlot[li] = hMine;
    workgroupBarrier();
    // The hits' shades: a thread a hit, and a thread's own where the slots ran out.
    let hits = min(atomicLoad(&wgHitCount), MW_HITS);
    var hitRgb: array<vec3<f32>, 2>;
    for (var task = 0u; task < 3u; task++) {
        var hs: MwHitSlot;
        if (task == 0u) {
            if (li >= hits) { continue; }
            hs = wgHits[li];
        } else {
            let g = task - 1u;
            let ask = select(hit1, hit0, g == 0u);
            let o = select(hOwner1, hOwner, g == 0u);
            if (!ask || wgHitSlot[o.x][o.y] < MW_HITS) { continue; }
            hs = lhHit[g];
        }
        var pr: Probe;
        pr.kind = hs.kind;
        pr.c = hs.c;
        pr.n = hs.n;
        pr.v = hs.v;
        pr.t = hs.t;
        pr.o = hs.o;
        pr.d = hs.d;
        pr.f = rcFrame(hs.c, hs.n, hs.o + hs.d * hs.t);
        let c = rcReflectShade(pr, hs.depth0);
        if (task == 0u) { wgHitCol[li] = c; } else { hitRgb[task - 1u] = c; }
    }
    workgroupBarrier();
    if (state == 0u) { return; }
    if (state == 1u) {
        mwDry(p, dry, life, centreDry, surf);
        return;
    }
    for (var g = 0u; g < 2u; g++) {
        let ask = select(hit1, hit0, g == 0u);
        if (!ask) { continue; }
        let o = select(hOwner1, hOwner, g == 0u);
        let slot = wgHitSlot[o.x][o.y];
        if (slot < MW_HITS) { hitRgb[g] = wgHitCol[slot]; }
    }
    if (state == 2u) {
        mwListPixel(p);
        return;
    }
    var delta = vec3(0.0);
    var aDelta = 0.0;
    var xFirst = vec3(0.0);
    var trans = vec3(0.0);
    for (var s = 0; s < n; s++) {
        let v = textureLoad(waterVis, p, s);
        if ((v.w & 1u) == 0u) { continue; }
        var tr = tr0;
        if (f1 >= 0 && all(mwKey(v) == key1)) { tr = tr1; }
        let src = msrc[s];
        if (src >= 2) {
            tr.refl = mcol[s];
        } else if (src >= 0) {
            tr.refl = hitRgb[src];
        }
        var b = vec4(dry.rgb, dry.a);
        if (mesh) { b = mwFloor(p, isize, s, dPix); }
        let x = rcWaterCompose(w, tr, b.rgb);
        delta += x - b.rgb;
        aDelta += 1.0 - b.a;
        trans += w.trans;
        if (s == f0) { xFirst = rcWaterCompose(w, tr, centreDry.rgb); }
    }
    let nf = f32(n);
    let k = f32(nw);
    textureStore(outFinal, p, vec4(life.rgb + (1.0 - life.a) * (dry.rgb + delta / nf), life.a + (1.0 - life.a) * (dry.a + aDelta / nf)));
    textureStore(outCentre, p, select(centreDry, vec4(xFirst, 1.0), 2 * nw >= n));
    let nearest = w.t * dot(r.d, cam.fwd.xyz);
    textureStore(outWater, p, vec4(nearest, 0.0, 0.0, 0.0));
    textureStore(outWetSurface, p, mwWetSurface(surf, nearest, (trans + vec3(nf - k)) / nf));
}

// The pixels `waterShade` listed: water samples on more than one face texel, terrain under
// them on more than one texel or the sky, or the life layer over the pixel. Each distinct
// entry texel walked once from where the raster met it, its terms once; each sample's own
// mirror and floor colour (a texel's found as the mesh's own passes find it: the pixel's main
// texel, a neighbour's, or shaded here); the life layer under the water where it is behind
// the surface, over it where it is in front.
@compute @workgroup_size(64)
fn waterExtra(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    if (gid.x >= refineList.args.w) { return; }
    let packed = refineList.px[gid.x];
    let p = vec2<i32>(vec2(packed & 0xFFFFu, packed >> 16u));
    let isize = vec2<i32>(rcSize());
    let dry = mwFinalAt(p);
    let life = mwLifeAt(p);
    let surf = mwSurfaceAt(p);
    let centreDry = mwCentreAt(p);
    let n = min(i32(textureNumSamples(waterVis)), MW_MAX);

    // The water samples grouped by the face texel they met.
    var sg: array<i32, MW_MAX>;
    var gKey: array<vec3<u32>, MW_MAX>;
    var gFirst: array<i32, MW_MAX>;
    var gCount: array<i32, MW_MAX>;
    var gn = 0;
    for (var s = 0; s < n; s++) {
        sg[s] = -1;
        let v = textureLoad(waterVis, p, s);
        if ((v.w & 1u) == 0u) { continue; }
        let key = mwKey(v);
        var found = -1;
        for (var g = 0; g < gn; g++) {
            if (all(gKey[g] == key)) { found = g; }
        }
        if (found < 0) {
            found = gn;
            gKey[gn] = key;
            gFirst[gn] = s;
            gCount[gn] = 0;
            gn++;
        }
        gCount[found] += 1;
        sg[s] = found;
    }

    // The terrain under each sample (the mesh primary's): its texel's group, and that texel's
    // colour once a sample needs it.
    let mesh = mwc.k.x > 0.5;
    let dPix = msPixelRay(p);
    var tKey: array<vec2<u32>, MW_MAX>;
    var tFirst: array<i32, MW_MAX>;
    var tCount: array<i32, MW_MAX>;
    var tCol: array<vec3<f32>, MW_MAX>;
    var tOf: array<i32, MW_MAX>;
    var tn = 0;
    var tSky = 0;
    var tBest = -1;
    var tDone = 0u;
    if (mesh) {
        for (var s = 0; s < n; s++) {
            let v = textureLoad(visTex, p, s);
            if ((v.w & 1u) == 0u) {
                tOf[s] = -1;
                tSky++;
                continue;
            }
            let h = msDecode(v);
            let f = rcFrame(h.c, h.n, h.p);
            let key = vec2(msCell(h.c), u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u) | (h.kind << 11u));
            var found = -1;
            for (var i = 0; i < tn; i++) {
                if (all(tKey[i] == key)) { found = i; }
            }
            if (found < 0) {
                found = tn;
                tKey[tn] = key;
                tFirst[tn] = s;
                tCount[tn] = 0;
                tn++;
            }
            tCount[found] += 1;
            tOf[s] = found;
        }
        var most = tSky;
        for (var i = 0; i < tn; i++) {
            if (tCount[i] > most || (tBest < 0 && tCount[i] == most)) {
                tBest = i;
                most = tCount[i];
            }
        }
    }

    let lifeOn = life.a > 0.0;
    var zL = 0.0;
    if (lifeOn) { zL = mwLifeDepth(p, isize); }
    let lifeC = life.rgb / max(life.a, 1e-4);

    var delta = vec3(0.0);       // what the water changes, summed over its samples
    var aDelta = 0.0;            // and the sky samples it covers
    var lifeSum = vec3(0.0);     // the life layer's share of each sample
    var transSum = vec3(0.0);    // each sample's transmission (the bloom's emitters)
    var nWet = 0;
    var nearest = SKY_DEPTH;
    var bestCount = 0;
    var bestX = vec3(0.0);
    var keys = vec4(0xFFFFFFFFu);
    var c0 = vec3(0.0);
    var c1 = vec3(0.0);
    for (var g = 0; g < gn; g++) {
        let h = mwDecode(textureLoad(waterVis, p, gFirst[g]));
        let r = mwRay(p, gFirst[g], n, h.p, h.n);
        let tFrom = max(r.t - 0.02, 0.0);
        // To the group's own terrain (the walk also stops at the first terrain cell).
        var tEnd = cam.originY.w;
        if (mesh) {
            let tv = textureLoad(visTex, p, gFirst[g]);
            if ((tv.w & 1u) != 0u) {
                let th = msDecode(tv);
                tEnd = mwRay(p, gFirst[g], n, th.p, th.n).t + 0.05;
            }
        } else if (n == 1 && (surf.y & 7u) != 7u && !(lifeOn && ((surf.y >> 11u) & 3u) >= 2u)) {
            tEnd = rcTOf(bitcast<f32>(surf.z), r.d) + 0.05;
        }
        RC_SEEN = BIT_WATER;
        let w = rcWaterWalk(r.o, r.d, tFrom, tEnd);
        if (w.t < 0.0) { continue; }
        var tr = rcWaterTerms(r.o, r.d, w, false);
        let eView = w.t * dot(r.d, cam.fwd.xyz);
        nearest = min(nearest, eView);
        // The life layer behind this water (an animal or plant under the surface).
        let lifeBehind = lifeOn && zL > eView + 1e-3;
        var wl = w;
        if (lifeBehind) {
            RC_SEEN = BIT_WATER;
            wl = rcWaterWalk(r.o, r.d, tFrom, zL / max(dot(r.d, cam.fwd.xyz), 1e-6) + 0.05);
        }
        for (var s = 0; s < n; s++) {
            if (sg[s] != g) { continue; }
            var b = dry.rgb;
            var a = dry.a;
            if (mesh) {
                let i = tOf[s];
                if (i < 0) {
                    b = rcSkyDir(dPix);
                    a = 0.0;
                } else {
                    if ((tDone & (1u << u32(i))) == 0u) {
                        tDone |= 1u << u32(i);
                        var c = centreDry.rgb;
                        var found = i == tBest;
                        if (!found) {
                            let want = tKey[i];
                            for (var j = -1; j <= 1 && !found; j++) {
                                for (var k = -1; k <= 1 && !found; k++) {
                                    let q = clamp(p + vec2(k, j), vec2(0), isize - 1);
                                    if (mwKeyIs(msKeys[q.y * isize.x + q.x], want)) {
                                        c = mwCentreAt(q).rgb;
                                        found = true;
                                    }
                                }
                            }
                        }
                        if (!found) {
                            let th = msDecode(textureLoad(visTex, p, tFirst[i]));
                            let f = rcFrame(th.c, th.n, th.p);
                            RC_DEPTH = msDepth(th.p);
                            c = msShade(th, at(th.c.x, th.c.y, th.c.z), f, dPix).rgb;
                        }
                        tCol[i] = c;
                    }
                    b = tCol[i];
                    a = 1.0;
                }
            }
            if (tr.f > 0.0) {
                let m = mwMirror(tr, mwSampleDir(p, s, n), keys, c0, c1);
                tr.refl = m.rgb;
                keys = m.keys;
                c0 = m.c0;
                c1 = m.c1;
            }
            let x = rcWaterCompose(w, tr, b);
            delta += x - b;
            aDelta += 1.0 - a;
            transSum += w.trans;
            nWet++;
            if (lifeBehind && wl.t >= 0.0) {
                lifeSum += life.a * rcWaterCompose(wl, tr, lifeC);
            } else {
                lifeSum += life.rgb;
            }
            if (gCount[g] > bestCount && s == gFirst[g]) {
                bestCount = gCount[g];
                bestX = rcWaterCompose(w, tr, centreDry.rgb);
            }
        }
    }
    let nf = f32(n);
    let nDry = f32(n - nWet);
    lifeSum += nDry * life.rgb;
    transSum += vec3(nDry);
    let x = dry.rgb + delta / nf;
    let aT = dry.a + aDelta / nf;
    textureStore(outFinal, p, vec4(lifeSum / nf + (1.0 - life.a) * x, life.a + (1.0 - life.a) * aT));
    textureStore(outCentre, p, select(centreDry, vec4(bestX, 1.0), 2 * bestCount >= n));
    textureStore(outWater, p, vec4(nearest, 0.0, 0.0, 0.0));
    if (nWet > 0) {
        textureStore(outWetSurface, p, mwWetSurface(surf, nearest, transSum / nf));
    } else {
        textureStore(outWetSurface, p, surf);
    }
}
