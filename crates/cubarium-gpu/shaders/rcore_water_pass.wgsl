// WATER-RASTER's kernels (2026-10-20, `design/render-architecture-2026-10-20.md` §1.3),
// composed after `rcore.wgsl`, `rcore_water.wgsl`, the sky passes and `mesh_shade.wgsl` (whose
// terrain visibility decode, `visTex` and `msKeys` they share): RC-WATER's water drawn from its
// rastered surfaces (`mesh_water.wgsl`) instead of walked from the camera and refined 3x3.
//
// - `waterPrep`, `waterCount`, `waterAlloc`, `waterEmit` (for the chunks whose water changed):
//   the quads of every face of the water volume open to air, one a cell face, for the raster.
// - `waterTiles` copies dry tiles and lists tiles with water; `waterShade` (one workgroup
//   per listed tile, after the life passes): the samples the raster found water at,
//   grouped by the face texel they met (each group shaded once, as terrain texels are): the
//   volume walk from that entry to the sample's own terrain, the entry's surface terms (the
//   mirror traced along each sample's reflected ray, with matching hits reused), each
//   sample's water over its own floor colour, and the pixel's coverage-weighted mean. Cases
//   the shared caches cannot handle go to `waterExtra` (indirect). The life layer (drawn just before) goes under the water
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
// range held to `mwAlloc.overflow`; the host reads that back and grows the pool. Until it has,
// a chunk whose faces found no room keeps its range, its draw and the quads in it (the last
// build that fit) whole (`mwAlloc.hold`; WATER-SPEED-FIX: water never pops), unless the host
// says no growth can come (the device's limit) or the pool was just laid out afresh (nothing
// to keep): then its draw is what its range holds.

const MW_CHUNK = 16;
// A held chunk's write cursor (`waterAlloc`): past every range, with room for any count.
const MW_HELD = 0x80000000u;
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
    hold: u32,               // 1: a chunk without room keeps its last whole build
}
@group(2) @binding(29) var<storage, read_write> mwQuads: array<vec2<u32>>;
@group(2) @binding(32) var<storage, read_write> mwChunks: array<MwChunk>;
@group(2) @binding(33) var<storage, read_write> mwArgs: array<vec4<u32>>;
@group(2) @binding(34) var<storage, read_write> mwAlloc: MwAlloc;
@group(2) @binding(35) var<storage, read> mwBuildList: array<u32>;
var<private> MW_EMIT: bool;
// WATER-FAR: the mirror texels `mwMirror` shaded (the extra pass's counters).
var<private> RC_XHITS: u32;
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
    if (y < 0 || y >= TOP || offZ(z)) { return 0; }
    let v = terrainAt(x, y, z);
    if (solidV(v)) { return 0; }
    if (look == SL_SMOOTH && mwField(x, y, z, v)) { return S; }
    if (v.g == 0u) { return 0; }
    if ((look == SL_NO_EDGES || look == SL_SHEET) && fallingAt(x, y, z)
        && (rcWetOpen(terrainAt(x, y + 1, z)) || freeQ(x, y - 1, z) == 0)) {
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
            if (WRAP_Z) { q.z = (q.z + dims.z) % dims.z; }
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
    // The sides: above whatever water stands beside, the whole box at the world's edge in z
    // (a ring's; a torus has none), none against terrain. k: 0 -z, 2 +z, 3 -x, 4 +x.
    var ks = array(0u, 2u, 3u, 4u);
    var es = array(vec2(0, -1), vec2(0, 1), vec2(-1, 0), vec2(1, 0));
    for (var i = 0; i < 4; i++) {
        let k = ks[i];
        let e = es[i];
        let nz = c.z + e.y;
        if (offZ(nz)) {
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
            if (mwAlloc.hold != 0u) {
                // Its last build stays drawn: the cursor starts past any range, so
                // `waterEmit` writes none of its quads, and its draw is left as it was.
                mwChunks[ch].needed = need;
                atomicStore(&mwChunks[ch].count, MW_HELD);
                return;
            }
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
// colour, the life layer (premultiplied) and the surface after the life passes. (WATER-SPEED:
// a device with the images to spare reads them directly instead, `water.rs`'s DIRECT in place
// of the lines between the markers.)
@group(2) @binding(20) var waterVis: texture_multisampled_2d<u32>;
@group(2) @binding(24) var outFinal: texture_storage_2d<rgba16float, write>;
@group(2) @binding(25) var outCentre: texture_storage_2d<rgba16float, write>;
@group(2) @binding(26) var outWater: texture_storage_2d<r32float, write>;
@group(2) @binding(27) var outWetSurface: texture_storage_2d<rgba32uint, write>;
struct MwCam {
    vp: mat4x4<f32>,     // the core's view-projection: where a mirrored point lands
    k: vec4<f32>,        // x: the terrain's samples are the mesh's (`visTex`, `msKeys`; 0: the
                         // ray primary's picture); y: the sky passes draw (their sky in the
                         // mirror); z: the life layer was drawn. w: this frame's MR_SUN
    rows: vec4<u32>,     // x,y: row strides. z: shade all tiles. w: write the diagnostic centre.
    // WATER-V2: the screen water's numbers (`rcore_water_screen.wgsl`, `render_core/screen_water.rs`'s
    // `ROWS`); unread by today's shade.
    ws: array<vec4<f32>, 23>,
}
@group(2) @binding(28) var<uniform> mwc: MwCam;

// <water copies>
@group(2) @binding(21) var<storage, read> mwFinal: array<vec2<u32>>;
@group(2) @binding(22) var<storage, read> mwLife: array<vec2<u32>>;
@group(2) @binding(23) var<storage, read> mwSurface: array<vec4<u32>>;
@group(2) @binding(30) var<storage, read> mwCentre: array<vec2<u32>>;
fn mwHalf4(v: vec2<u32>) -> vec4<f32> { return vec4(unpack2x16float(v.x), unpack2x16float(v.y)); }
fn mwAt8(q: vec2<i32>) -> u32 { return u32(q.y) * mwc.rows.x + u32(q.x); }
fn mwFinalAt(q: vec2<i32>) -> vec4<f32> { return mwHalf4(mwFinal[mwAt8(q)]); }
fn mwCentreAt(q: vec2<i32>) -> vec4<f32> { return mwHalf4(mwCentre[mwAt8(q)]); }
fn mwLifeAt(q: vec2<i32>) -> vec4<f32> {
    if (mwc.k.z < 0.5) { return vec4(0.0); }
    return mwHalf4(mwLife[mwAt8(q)]);
}
fn mwSurfaceAt(q: vec2<i32>) -> vec4<u32> { return mwSurface[u32(q.y) * mwc.rows.y + u32(q.x)]; }
// </water copies>

const MW_MAX = 8;

// WATER-FAR: the water shade and extra passes' work counters (`WaterLayer::work_counts`), a
// debug switch: added to only while `on` is set. The shade sums a workgroup's in `wgCount`
// and adds them once.
struct MwCount {
    on: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    n: array<atomic<u32>, 48>,
}
@group(2) @binding(36) var<storage, read_write> mwCount: MwCount;
const MW_N_PX = 0u;            // shade: pixels with water samples
const MW_N_SHADED = 1u;        // shade: pixels it wrote with their water
const MW_N_NONE = 2u;          // shade: pixels whose walk found no water past the face
const MW_N_L_KEYS = 3u;        // listed: more than four entry texels, or two planes
const MW_N_L_FLOOR = 4u;       // listed: a floor texel no mesh pass shaded nearby
const MW_N_L_LIFE = 5u;        // listed: life under the surface
const MW_N_L_TERMS = 6u;       // listed: a third or fourth texel without a slot
const MW_N_L_HITS = 7u;        // listed: a fifth mirror texel
const MW_N_ASKS = 8u;          // shade: entry texels asked for in the table
const MW_N_TERMS_SLOT = 9u;    // shade: terms worked in a slot
const MW_N_TERMS_OWN = 10u;    // shade: terms a thread worked for itself
const MW_N_MIRRORS = 11u;      // shade: samples with a mirror share
const MW_N_SAME = 12u;         // shade: took a face texel's shade (`mwSameTexel`)
const MW_N_SKY_SKIP = 13u;     // shade: took the sky after two sky traces
const MW_N_TRACES = 14u;       // shade: mirror rays traced
const MW_N_TRACE_SKY = 15u;    // shade: of them, met the sky
const MW_N_HITS = 16u;         // shade: distinct mirror texels a pixel met (summed)
const MW_N_HIT_SLOT = 17u;     // shade: mirror texels shaded in a slot
const MW_N_HIT_OWN = 18u;      // shade: mirror texels a thread shaded for itself
const MW_N_UNITS = 19u;        // shade: work units (terms, traces, hit shades), summed
const MW_N_WG_MAX = 20u;       // shade: each workgroup's most units in a thread, x 128
const MW_N_WALK_STEPS = 21u;   // shade: the walks' cell steps
const MW_N_MARCH_STEPS = 22u;  // shade: `rcFirst`'s cell steps (the mirrors' marches)
const MW_N_SUNS = 23u;         // shade: sun queries (terms and mirror shades)
const MW_N_TLAS = 24u;         // shade: mirror rays the hardware traced
const MW_N_TLAS_MARCH = 25u;   // shade: of them, fell back to the march
const MW_N_WG_WET = 26u;       // shade: workgroups with any water
const MW_N_X_PX = 27u;         // extra: pixels
const MW_N_X_WALKS = 28u;      // extra: walks (a group's, and its life's)
const MW_N_X_TRACES = 29u;     // extra: mirror rays traced
const MW_N_X_HIT_SHADES = 30u; // extra: mirror texels shaded
const MW_N_X_FLOORS = 31u;     // extra: floor texels shaded here
const MW_N_X_WALK_STEPS = 32u; // extra: the walks' cell steps
const MW_N_X_MARCH_STEPS = 33u;// extra: `rcFirst`'s cell steps
const MW_N_X_SUNS = 34u;       // extra: sun queries
const MW_N_X_TLAS = 35u;       // extra: mirror rays the hardware traced (and fell back)
const MW_N_X_TLAS_MARCH = 36u;
const MW_N_UNITS_MAX = 37u;    // shade: the most units any thread took
const MW_N_FLOOR_WANT = 38u;   // the samples the mesh's listed pixels under water wanted lent
const MW_N_FLOOR_ROOM = 39u;   // and the room for them
const MW_N_SLOTS = 40u;        // the shade's (its workgroup's `wgCount`)
// WATER-EXTRA (2026-10-25): the extra pass's per-thread cell steps (walks' and marches'):
// the most any thread took, and how many threads took < 32, < 128, < 512 and more.
const MW_N_X_STEPS_MAX = 40u;
const MW_N_X_STEPS_H0 = 41u;
var<workgroup> wgCount: array<atomic<u32>, 40>;

fn mwTally(i: u32, k: u32) {
    if (mwCount.on != 0u && k != 0u) { atomicAdd(&mwCount.n[i], k); }
}
fn mwWgTally(i: u32, k: u32) {
    if (mwCount.on != 0u && k != 0u) { atomicAdd(&wgCount[i], k); }
}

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
    if (WRAP_Z) {
        // A torus (TORUS-VIS): 12-bit slot in v.w[8..15] | cell[28..31] << 8, cell in 10+8+10 bits.
        let slot = i32((v.w >> 8u) | ((cell >> 28u) << 8u));
        let laps = rcLapsOf(slot);
        h.c = vec3(i32(cell & 0x3FFu) + laps.x * W, i32((cell >> 10u) & 0xFFu), i32((cell >> 18u) & 0x3FFu) + laps.y * D);
    }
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
    // HORIZON: the face as drawn: a level face lowered by the bend's drop at it (an upright
    // face's plane is x or z, which the bend never moves).
    var plane = hp[a];
    if (a == 1) { plane -= rcBendDrop(cam.bend, hp); }
    if (abs(r.d[a]) > 1e-6) {
        r.t = (plane - r.o[a]) / r.d[a];
    } else {
        r.t = dot(hp - r.o, r.d);
    }
    // The ray's start rises by the drop where it meets the face, so `o + d t` is the world
    // point drawn there (the walks, the sun, the glow and the ripples read the world) while
    // `t` stays the drawn ray's (its depth is the drawn depth).
    r.o.y += rcBendDrop(cam.bend, r.o + r.d * r.t);
    return r;
}

// What the mirror shows where it ran out into the sky, with the sky passes on: their sky at
// the picture point the mirrored point lands on (today's rule: the backdrop behind the
// mirrored point), the placeholder `fallback` behind the camera.
fn mwMirrorSky(pe: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let c = mwc.vp * vec4(rcBent(pe), 1.0);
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
// WATER-RQ: a texel met anew comes back unshaded (`shade`, its probe `pr` as
// `rcReflectShade` takes it): the extra pass shades it from the one place it shades its
// floors (`mwFaceShade`), then `mwMirrorShaded`.
struct MwMirror {
    rgb: vec3<f32>,
    hit: vec2<u32>,      // the texel it met (`rcKey`; the sky's for none), its cell (x on
    c: vec3<i32>,        // the ray's lap) and normal
    n: vec3<i32>,
    keys: vec4<u32>,
    c0: vec3<f32>,
    c1: vec3<f32>,
    shade: bool,
    pr: Probe,
}

fn mwMirror(tr: RcTerms, d: vec3<f32>, keys: vec4<u32>, c0: vec3<f32>, c1: vec3<f32>) -> MwMirror {
    var m: MwMirror;
    m.keys = keys;
    m.c0 = c0;
    m.c1 = c1;
    m.shade = false;
    let r = rcMirrorRay(tr, d);
    let pr = rcReflectHit(tr.mo, r);
    let key = rcKey(pr);
    m.hit = key;
    m.c = pr.c;
    m.n = pr.n;
    m.pr = pr;
    if (pr.kind == KIND_SKY) {
        m.rgb = rcSkyDir(r);
        if (mwc.k.y > 0.5) { m.rgb = mwMirrorSky(RC_MIRROR_END.xyz, m.rgb); }
    } else if (all(key == keys.xy)) {
        m.rgb = c0;
    } else if (all(key == keys.zw)) {
        m.rgb = c1;
    } else {
        m.shade = true;
    }
    return m;
}

// `mwMirror`'s texel met anew, shaded `rgb`: the texel's colour, kept for the next samples.
fn mwMirrorShaded(m: MwMirror, rgb: vec3<f32>) -> MwMirror {
    var o = m;
    RC_XHITS += 1u;
    o.rgb = rgb;
    o.keys = vec4(m.hit, m.keys.xy);
    o.c1 = m.c0;
    o.c0 = rgb;
    o.shade = false;
    return o;
}

// WATER-RQ: the extra pass's face shade, a floor's (`msShade`, with the view depth `depth`)
// or a mirror's (`rcReflectShade` of probe `pr` from view depth `depth`, `mirror`), from one
// place: a module copies a call's whole shade (its lights, suns and sky fans) into every
// place it is called from, and the RTX 3070's compiler takes minutes over two copies in the
// pass's sample loop.
fn mwFaceShade(pr: Probe, d: vec3<f32>, depth: f32, mirror: bool) -> vec3<f32> {
    var q = pr;
    let stamped = STAMPED;
    let passed = PLANTS_PASSED;
    let edges = EDGE_MODE;
    if (mirror) {
        // `rcReflectShade`, then `rcShade` (a texel, not the sky).
        let k = dot(q.d, cam.fwd.xyz);
        q.t = (depth + q.t) / select(k, select(-1e-3, 1e-3, k >= 0.0), abs(k) < 1e-3);
        STAMPED = true;
        PLANTS_PASSED = false;
        EDGE_MODE = 0u;
        RC_EMIT = vec3(0.0);
        RC_DEPTH = q.t * dot(q.d, cam.fwd.xyz);
    } else {
        RC_DEPTH = depth;
    }
    var rgb = vec3(0.0);
    if (q.kind == KIND_TERRAIN) {
        rgb = rcSolidFace(q.c, q.n, q.v, q.f, d).rgb;
    } else {
        rcGlyphFace(q.c, q.n, q.v, q.f, &rgb);
    }
    EDGE_MODE = edges;
    STAMPED = stamped;
    PLANTS_PASSED = passed;
    return rgb;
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

// FREE-WATER (W-TILES): the shade's 16 x 8 tiles, listed by `waterTiles` (each holding a
// water sample; every tile when `mwc.rows.z` is 1) for `waterShade`, which runs one workgroup
// a listed tile: its head is the shade's indirect arguments (copied out first), rows of
// MW_TILE_ROW workgroups, `y` of them, one more each MW_TILE_ROW tiles listed. A tile's
// pixels are the same 16 x 8 pixels in either case, so what a workgroup shares is too.
const MW_TILE_ROW = 256u;
struct MwTiles {
    x: u32,
    y: atomic<u32>,
    z: u32,
    count: atomic<u32>,
    tile: array<u32>,
}
@group(2) @binding(38) var<storage, read_write> mwTiles: MwTiles;
var<workgroup> wgTileWet: atomic<u32>;
var<workgroup> wgTileAt: u32;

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
    ws.w = rcSetWet(ws.w);
    return ws;
}

fn mwDry(p: vec2<i32>, dry: vec4<f32>, life: vec4<f32>, surf: vec4<u32>) {
    textureStore(outFinal, p, vec4(life.rgb + (1.0 - life.a) * dry.rgb, life.a + (1.0 - life.a) * dry.a));
    if (mwc.rows.w != 0u) { textureStore(outCentre, p, mwCentreAt(p)); }
    textureStore(outWater, p, vec4(SKY_DEPTH, 0.0, 0.0, 0.0));
    textureStore(outWetSurface, p, surf);
}

// Whether a pixel's `msKeys` word `m` is texel `want` (cell; texel and kind): its bits above
// the texel and kind are LOD-EDGES' class (material, bands, sun; MESH-GLYPHS' stamped bit).
fn mwKeyIs(m: vec2<u32>, want: vec2<u32>) -> bool {
    return m.x == want.x && (m.y & KEY_TEXEL) == want.y;
}

// The floor under a water sample of a mesh pixel, as a code (4 bits): which of the 3 x 3
// pixels' main texel it is, found as the mesh's own passes find a texel's (4 the pixel's own),
// 9 the sky, 10 the pixel's centre colour (its samples' most common texel: the extra pass's
// rule), 15 none of them (the pixel is listed).
const MW_FLOOR_SKY = 9u;
const MW_FLOOR_CENTRE = 10u;
const MW_FLOOR_MESH = 11u;   // WATER-FAR: the mesh's colour for the sample (`msFloors`)
const MW_FLOOR_NONE = 15u;
// WATER-FAR (`cam.opts2.w`): bit 0 the mesh lends its listed pixels' floors under water
// (`mesh_shade.wgsl`'s `msLendFloors`) and the extra pass takes them in place of shading them
// again (the same colours); bit 1 the every-pixel shade takes them too, so a pixel whose
// floor no mesh pass shaded nearby is no longer listed for that alone.
const MW_FLOORS_EXTRA = 1u;
const MW_FLOORS_SHADE = 2u;
// WATER-FAR (`cam.opts2.w` bit 2): a third or fourth entry texel without a slot has its terms
// worked by the pixel's own thread (as the first two), so the pixel is no longer listed for
// that alone (far zoom: a pixel's four samples on four texels, too many for the slots).
const MW_OWN_TERMS = 4u;
// WATER-FAR study (`cam.opts2.w` bit 3, off by default): the shade's floors take the colour
// the mesh's far-zoom cap borrowed for a texel (as the dry terrain beside shows it) rather
// than listing the pixel for the extra pass, which shades that texel in full.
const MW_BORROWED_FLOORS = 8u;
// WATER-EXTRA (2026-10-25), timing probes only (`RenderCore::set_water_extra_probe`, off by
// default; on, the picture is wrong where they act): the extra pass returns at once (bit 4),
// skips its mirror rays (bit 5) or its floor texels' full shades (bit 6), so a timing apportions
// its time.
const MW_X_EMPTY = 16u;
const MW_X_NO_MIRROR = 32u;
const MW_X_NO_FLOOR = 64u;

// The mesh's floor entry of pixel `p` (+1; 0 none), which the mesh wrote this frame where it
// listed the pixel (`listed`: its samples met more than one texel).
fn mwFloorEntry(p: vec2<i32>, isize: vec2<i32>, bit: u32) -> u32 {
    if ((cam.opts2.w & bit) == 0u) { return 0u; }
    let px = p.y * isize.x + p.x;
    if (((msKeys[px].y >> 11u) & 3u) == 3u) { return 0u; }
    return msFloorAt[px];
}

fn mwFloorKey(v: vec4<u32>) -> vec2<u32> {
    let h = msDecode(v);
    let f = rcFrame(h.c, h.n, h.p);
    return vec2(msCell(h.c), u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u) | (h.kind << 11u));
}

fn mwFloorCode(p: vec2<i32>, isize: vec2<i32>, s: i32) -> u32 {
    let v = textureLoad(visTex, p, s);
    if ((v.w & 1u) == 0u) { return MW_FLOOR_SKY; }
    let want = mwFloorKey(v);
    if (mwKeyIs(msKeys[p.y * isize.x + p.x], want)) { return 4u; }
    var res = MW_FLOOR_NONE;
    for (var i = 0; i < 9; i++) {
        if (i == 4) { continue; }
        let q = clamp(p + vec2(i % 3 - 1, i / 3 - 1), vec2(0), isize - 1);
        if (mwKeyIs(msKeys[q.y * isize.x + q.x], want)) { res = u32(i); break; }
    }
    return res;
}

// The most common terrain texel among pixel `p`'s `n` samples, as the extra pass picks the one
// it takes the centre colour for (the sky counted as one more; none when the sky is most).
fn mwFloorBest(p: vec2<i32>, n: i32) -> vec3<u32> {
    var keys: array<vec2<u32>, MW_MAX>;
    var counts: array<i32, MW_MAX>;
    var kn = 0;
    var sky = 0;
    for (var s = 0; s < n; s++) {
        let v = textureLoad(visTex, p, s);
        if ((v.w & 1u) == 0u) {
            sky++;
            continue;
        }
        let k = mwFloorKey(v);
        var found = -1;
        for (var i = 0; i < kn; i++) {
            if (all(keys[i] == k)) { found = i; }
        }
        if (found < 0) {
            found = kn;
            keys[kn] = k;
            counts[kn] = 0;
            kn++;
        }
        counts[found] += 1;
    }
    var best = -1;
    var most = sky;
    for (var i = 0; i < kn; i++) {
        if (counts[i] > most || (best < 0 && counts[i] == most)) {
            best = i;
            most = counts[i];
        }
    }
    if (best < 0) { return vec3(0u); }
    return vec3(keys[best], 1u);
}

fn mwFloorOf(code: u32, p: vec2<i32>, isize: vec2<i32>, centre: vec3<f32>, dPix: vec3<f32>, fe: u32, s: i32) -> vec4<f32> {
    if (code == MW_FLOOR_SKY) { return vec4(rcSkyDir(dPix), 0.0); }
    if (code == MW_FLOOR_CENTRE) { return vec4(centre, 1.0); }
    if (code == MW_FLOOR_MESH) { return vec4(bitcast<vec3<f32>>(msFloors.col[fe - 1u + u32(s)].xyz), 1.0); }
    let i = i32(code);
    let q = clamp(p + vec2(i % 3 - 1, i / 3 - 1), vec2(0), isize - 1);
    return vec4(mwCentreAt(q).rgb, 1.0);
}

fn mwListPixel(p: vec2<i32>) {
    let i = atomicAdd(&mwList.head.count, 1u);
    if (i % 64u == 0u) { atomicAdd(&mwList.head.groups, 1u); }
    mwList.px[i] = u32(p.x) | (u32(p.y) << 16u);
}

// What a workgroup shares: each distinct entry texel's slot (taken by its first asker): where
// its ray met it, and its terms, worked by the slots' own threads, one a slot (a GPU runs a
// warp's threads in step, so terms worked by any one thread of a warp would cost them all);
// likewise each distinct face texel the mirrors met, shaded by a thread of its own. The
// askers of a texel find each other in a table of the workgroup's own (WATER-SPEED: a hash
// table in place of WATER-RASTER's scan over every earlier thread's asks): each ask claims
// the entry of its key's hash; the entry keeps its lowest asker (the slot's owner: the first
// asker, as before) and the range of the keys that claimed it, so two keys of one hash are
// seen and work their own.
const MW_GROUP = 128u;
const MW_KEYS = 4u;
const MW_SLOTS = 32u;
const MW_HITS = 24u;
const MW_TABLE = 512u;     // every ask a workgroup can make (MW_GROUP * MW_KEYS): never full
struct MwSlot {
    o: vec3<f32>,
    t: f32,
    d: vec3<f32>,
    mode: u32,
    ec: vec3<i32>,
    en: vec3<i32>,
}
var<workgroup> wgSlots: array<MwSlot, MW_SLOTS>;
var<workgroup> wgTerms: array<RcTerms, MW_SLOTS>;
// Each thread's texels' own Fresnel and depth (the terms of a ray of its own).
var<workgroup> wgTF: array<vec4<f32>, MW_GROUP>;
var<workgroup> wgTD: array<vec4<f32>, MW_GROUP>;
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
var<workgroup> wgHits: array<MwHitSlot, MW_HITS>;
var<workgroup> wgHitCol: array<vec3<f32>, MW_HITS>;
// The tables (the terms' at 0, the hits' at MW_TABLE), zeroed with the workgroup: the hash
// (0 empty), the complement of the lowest asker, the complement of the lowest second hash of
// the keys that claimed it and the highest (one key alone where they are equal), and the slot
// its owner took. The owners' bits (each table's 512 asks): a slot is its owner's rank among
// them, so which texels find a slot does not hang on the order the threads ran in.
var<workgroup> tbTag: array<atomic<u32>, 1024>;
var<workgroup> tbOwner: array<atomic<u32>, 1024>;
var<workgroup> tbLo: array<atomic<u32>, 1024>;
var<workgroup> tbHi: array<atomic<u32>, 1024>;
var<workgroup> tbSlot: array<u32, 1024>;
var<workgroup> tbOwners: array<atomic<u32>, 32>;

// Sample `s`'s texel among a pixel's (`bits`: 4 bits a sample), -1 for none.
fn mwSampleKey(bits: u32, s: i32) -> i32 {
    let g = (bits >> (4u * u32(s))) & 15u;
    return select(i32(g), -1, g == 15u);
}
fn mwSetKey(bits: u32, s: i32, g: i32) -> u32 {
    let at = 4u * u32(s);
    return (bits & ~(15u << at)) | (u32(g) << at);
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

// Ask `who` for `key` in table `base`: its entry (MW_TABLE when it found none, which an
// exchange failing without cause over and over alone can leave).
fn tbAsk(base: u32, key: vec2<u32>, who: u32) -> u32 {
    let h = max(tbHash(key, 0x632BE5ABu), 1u);
    let h2 = tbHash(key, 0x165667B1u);
    var i = h % MW_TABLE;
    var tries = 0u;
    var full = false;
    loop {
        if (tries >= 2u * MW_TABLE) { full = true; break; }
        tries++;
        let r = atomicCompareExchangeWeak(&tbTag[base + i], 0u, h);
        if (r.exchanged || r.old_value == h) { break; }
        // A weak exchange may fail with the entry still empty: try it again.
        if (r.old_value != 0u) { i = (i + 1u) % MW_TABLE; }
    }
    var res = MW_TABLE;
    if (!full) {
        let e = base + i;
        atomicMax(&tbOwner[e], ~who);
        atomicMax(&tbLo[e], ~h2);
        atomicMax(&tbHi[e], h2);
        res = i;
    }
    return res;
}

// After the asks: whether entry `i` of table `base` holds one key alone, and its owner.
fn tbOne(base: u32, i: u32) -> bool {
    return ~atomicLoad(&tbLo[base + i]) == atomicLoad(&tbHi[base + i]);
}
fn tbOwnerOf(base: u32, i: u32) -> u32 {
    return ~atomicLoad(&tbOwner[base + i]);
}

// The owners of table `t` (0 terms, 1 hits): mark one; then its rank among them, and their
// number.
fn tbMark(t: u32, who: u32) {
    atomicOr(&tbOwners[16u * t + who / 32u], 1u << (who % 32u));
}
fn tbRank(t: u32, who: u32) -> u32 {
    var r = countOneBits(atomicLoad(&tbOwners[16u * t + who / 32u]) & ((1u << (who % 32u)) - 1u));
    for (var i = 0u; i < who / 32u; i++) { r += countOneBits(atomicLoad(&tbOwners[16u * t + i])); }
    return r;
}
fn tbOwnersOf(t: u32) -> u32 {
    var r = 0u;
    for (var i = 0u; i < 16u; i++) { r += countOneBits(atomicLoad(&tbOwners[16u * t + i])); }
    return r;
}

// A mirror hit's normal as the core numbers faces (`msNormalOf`), and back from a record.
fn mwNormalCode(n: vec3<i32>) -> u32 {
    if (n.z < 0) { return 0u; }
    if (n.y > 0) { return 1u; }
    if (n.z > 0) { return 2u; }
    if (n.x < 0) { return 3u; }
    if (n.x > 0) { return 4u; }
    return 5u;
}
fn mwRecCell(rec: vec4<u32>) -> vec3<i32> {
    return vec3(bitcast<i32>(rec.x), i32(rec.y & 0x1FFu), i32((rec.y >> 9u) & 0x7FFu));
}
fn mwRecNormal(rec: vec4<u32>) -> vec3<i32> {
    return msNormalOf(i32(rec.y >> 20u));
}

// A hit's probe made again from its record: the ray of the sample that met it, off its
// texel's terms.
// The terms of a pixel's entry texel `g`: the first two its own (`tr0`, `tr1`: worked here or
// read from their slots), the others' slots with their own Fresnel and depth, or (WATER-FAR)
// worked here (`own` bit g: `tr2`, `tr3`).
fn mwTermsOf(g: i32, tr0: RcTerms, tr1: RcTerms, tr2: RcTerms, tr3: RcTerms, own: u32, tSlots: u32, li: u32) -> RcTerms {
    // One `return` (CORE-3070: see rcProbeFrom).
    var tr: RcTerms;
    if (g == 0) {
        tr = tr0;
    } else if (g == 1) {
        tr = tr1;
    } else if ((own & (1u << u32(g))) != 0u && g == 2) {
        tr = tr2;
    } else if ((own & (1u << u32(g))) != 0u) {
        tr = tr3;
    } else {
        tr = wgTerms[(tSlots >> (8u * u32(g))) & 0xFFu];
        tr.f = wgTF[li][g];
        tr.mdepth = wgTD[li][g];
    }
    return tr;
}

fn mwHitOf(rec: vec4<u32>, p: vec2<i32>, n: i32, skBits: u32, tr0: RcTerms, tr1: RcTerms, tr2: RcTerms, tr3: RcTerms, own: u32, tSlots: u32, li: u32) -> MwHitSlot {
    let s = i32(rec.w);
    let g = mwSampleKey(skBits, s);
    let tr = mwTermsOf(g, tr0, tr1, tr2, tr3, own, tSlots, li);
    var hs: MwHitSlot;
    hs.c = mwRecCell(rec);
    hs.n = mwRecNormal(rec);
    hs.v = at(hs.c.x, hs.c.y, hs.c.z);
    hs.kind = select(KIND_STAMPED, KIND_TERRAIN, solidV(hs.v));
    hs.t = bitcast<f32>(rec.z);
    hs.o = tr.mo;
    hs.d = rcMirrorRay(tr, mwSampleDir(p, s, n));
    hs.depth0 = tr.mdepth;
    return hs;
}

// Every pixel. The common one, with no life under its water, whose water samples met at most
// MW_KEYS face texels on one face plane, each sample's floor a texel the mesh shaded here or
// beside (any, on the ray primary): one walk from the first entry, each texel's terms (a lit
// texel's worked once a workgroup: they depend on the texel alone, but for the mirror's share,
// which each ray takes for itself), each sample's own mirror and its water over its own floor
// colour. Any other is listed for `waterExtra`, which writes it. (WATER-SPEED: up to four
// texels where WATER-RASTER took two, so a pixel at a corner of texels on one plane, most of
// the listed ones, stays here; the third and fourth texels' terms are read from their slots
// where they are used, and a third or fourth texel with no slot lists the pixel.)
// W-TILES: a tile without a water sample in the picture writes the dry picture here, as the
// shade would (`mwDry`, its every pixel); one with any (or every tile, `mwc.rows.z` 1) is
// listed for the shade.
@compute @workgroup_size(16, 8)
fn waterTiles(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let size = rcSize();
    let inside = gid.x < size.x && gid.y < size.y;
    let p = vec2<i32>(min(gid.xy, size - 1u));
    // WATER-FAR's floor counters, once a frame: here, since every tile runs this pass (the
    // shade's first pixel lies in a dry tile wherever the picture's corner holds no water).
    if (all(gid.xy == vec2(0u)) && mwCount.on != 0u && mwc.k.x > 0.5) {
        atomicMax(&mwCount.n[MW_N_FLOOR_WANT], atomicLoad(&msFloors.head.count));
        atomicMax(&mwCount.n[MW_N_FLOOR_ROOM], arrayLength(&msFloors.col));
    }
    if (li == 0u) { atomicStore(&wgTileWet, mwc.rows.z); }
    workgroupBarrier();
    var wet = false;
    if (inside && mwc.rows.z == 0u) {
        let n = min(i32(textureNumSamples(waterVis)), MW_MAX);
        for (var s = 0; s < n; s++) {
            wet = wet || (textureLoad(waterVis, p, s).w & 1u) != 0u;
        }
    }
    if (wet) { atomicOr(&wgTileWet, 1u); }
    workgroupBarrier();
    if (atomicLoad(&wgTileWet) != 0u) {
        if (li == 0u) {
            let i = atomicAdd(&mwTiles.count, 1u);
            if (i % MW_TILE_ROW == 0u) { atomicAdd(&mwTiles.y, 1u); }
            mwTiles.tile[i] = wid.x | (wid.y << 16u);
        }
        return;
    }
    if (inside) { mwDry(p, mwFinalAt(p), mwLifeAt(p), mwSurfaceAt(p)); }
}

// The shade, a workgroup a listed tile (`waterTiles`).
@compute @workgroup_size(16, 8)
fn waterShade(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li == 0u) {
        let i = wid.y * MW_TILE_ROW + wid.x;
        wgTileAt = select(0xFFFFFFFFu, mwTiles.tile[min(i, arrayLength(&mwTiles.tile) - 1u)], i < atomicLoad(&mwTiles.count));
    }
    let t = workgroupUniformLoad(&wgTileAt);
    if (t == 0xFFFFFFFFu) { return; }
    mwShade(vec3((t & 0xFFFFu) * 16u + lid.x, (t >> 16u) * 8u + lid.y, 0u), li);
}

// The shade of pixel `gid` (`li` its index in its tile's workgroup).
fn mwShade(gid: vec3<u32>, li: u32) {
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
    // The water samples' texels (on the first's plane), each sample's among them.
    var keys: array<vec3<u32>, MW_KEYS>;
    var fk = array(-1, -1, -1, -1);
    var skBits = 0xFFFFFFFFu;   // each sample's texel among them, 4 bits a sample (15: none)
    var floorBits = 0xFFFFFFFFu; // each water sample's floor (`mwFloorCode`), 4 bits a sample
    var nk = 0;
    var f0 = -1;
    var lw = -1;
    var nw = 0;
    var simple = true;
    var fe = 0xFFFFFFFFu;      // WATER-FAR: the mesh's floor entry (unread)
    for (var s = 0; s < n; s++) {
        let v = textureLoad(waterVis, p, s);
        if ((v.w & 1u) == 0u) { continue; }
        let k = mwKey(v);
        nw++;
        lw = s;
        if (f0 < 0) { f0 = s; }
        var g = -1;
        for (var i = 0; i < nk; i++) {
            if (all(keys[i] == k)) { g = i; }
        }
        if (g < 0) {
            if (nk < i32(MW_KEYS)) {
                keys[nk] = k;
                fk[nk] = s;
                g = nk;
                nk++;
            } else {
                simple = false;
            }
        }
        if (g >= 0) { skBits = mwSetKey(skBits, s, g); }
    }
    // What this thread does: 0 nothing (outside the picture), 1 the dry picture, 2 list the
    // pixel, 3 the water.
    var state = select(0u, 1u, inside);
    var why = MW_N_L_KEYS;     // WATER-FAR: why the pixel is listed (the counters')
    var h0: MwHit;
    var r: MwRay;
    var w: RcWalk;
    let mesh = mwc.k.x > 0.5;
    let dPix = msPixelRay(p);
    if (inside && nw > 0) {
        h0 = mwDecode(textureLoad(waterVis, p, f0));
        let a = select(select(2, 1, h0.n.y != 0), 0, h0.n.x != 0);
        for (var g = 1; g < nk && simple; g++) {
            let hg = mwDecode(textureLoad(waterVis, p, fk[g]));
            simple = all(hg.n == h0.n) && abs(hg.p[a] - h0.p[a]) < 1e-4;
        }
        if (simple && mesh) {
            var best = vec3(0u, 0u, 2u);
            for (var s = 0; s < n && simple; s++) {
                if (mwSampleKey(skBits, s) < 0) { continue; }
                var code = mwFloorCode(p, isize, s);
                if (code == MW_FLOOR_NONE) {
                    // The extra pass's rule: the samples' most common texel takes the centre.
                    if (best.z == 2u) { best = mwFloorBest(p, n); }
                    if (best.z == 1u && all(mwFloorKey(textureLoad(visTex, p, s)) == best.xy)) { code = MW_FLOOR_CENTRE; }
                }
                if (code == MW_FLOOR_NONE && fe == 0xFFFFFFFFu) {
                    // WATER-FAR: a sample on a texel no mesh pass shaded nearby is one of a
                    // listed pixel's (the pixel's main texel is not the sky's: it met two
                    // texels), whose floors the mesh lent.
                    fe = 0u;
                    if ((msKeys[p.y * isize.x + p.x].y & 7u) != 7u) { fe = mwFloorEntry(p, isize, MW_FLOORS_SHADE); }
                }
                if (code == MW_FLOOR_NONE && fe != 0xFFFFFFFFu && fe > 0u) {
                    let lend = msFloors.col[fe - 1u + u32(s)].w;
                    if (lend == 1u || (lend == 2u && (cam.opts2.w & MW_BORROWED_FLOORS) != 0u)) { code = MW_FLOOR_MESH; }
                }
                floorBits = mwSetKey(floorBits, s, i32(code));
                simple = code != MW_FLOOR_NONE;
                if (!simple) { why = MW_N_L_FLOOR; }
            }
        }
        state = select(2u, 3u, simple);
    }
    var canShare = false;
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
            why = MW_N_L_LIFE;
        } else if (w.t < 0.0) {
            // No water past the face after all.
            state = 1u;
            mwWgTally(MW_N_NONE, 1u);
        } else if (w.mode == WM_LIT && cam.opts2.y == 0u) {
            canShare = true;
        } else if (nk > 2 && (cam.opts2.w & MW_OWN_TERMS) == 0u) {
            // Terms a thread works for itself: two at most (but with WATER-FAR's own terms).
            state = 2u;
            why = MW_N_L_TERMS;
        }
    }
    // The asks: the first texel's entered by the walk, the others at the samples that met
    // them; each ask's entry in the table (MW_TABLE: none).
    var entries = vec4(MW_TABLE);
    if (state == 3u && canShare) {
        for (var g = 0; g < nk; g++) {
            var key: vec2<u32>;
            if (g == 0) {
                key = rcWaterKey(r.o, r.d, w);
            } else {
                let hg = mwDecode(textureLoad(waterVis, p, fk[g]));
                let fr = rcFrame(hg.c, hg.n, hg.p);
                key = vec2(u32(wrapX(hg.c.x)) | (u32(hg.c.y) << 12u) | (u32(wrapZ(hg.c.z)) << 21u), u32(fr.k) | (u32(fr.du) << 3u) | (u32(fr.dv) << 7u));
            }
            entries[g] = tbAsk(0u, key, li * MW_KEYS + u32(g));
        }
        mwWgTally(MW_N_ASKS, u32(nk));
    }
    workgroupBarrier();
    // The owners of the texels of one key mark themselves; each takes the slot of its rank
    // and leaves its ray there.
    var owns = 0u;
    if (state == 3u && canShare) {
        for (var g = 0; g < nk; g++) {
            let e = entries[g];
            if (e >= MW_TABLE || !tbOne(0u, e) || tbOwnerOf(0u, e) != li * MW_KEYS + u32(g)) { continue; }
            owns |= 1u << u32(g);
            tbMark(0u, li * MW_KEYS + u32(g));
        }
    }
    workgroupBarrier();
    if (owns != 0u) {
        for (var g = 0; g < nk; g++) {
            if ((owns & (1u << u32(g))) == 0u) { continue; }
            let e = entries[g];
            let slot = tbRank(0u, li * MW_KEYS + u32(g));
            tbSlot[e] = slot;
            if (slot < MW_SLOTS) {
                var sl: MwSlot;
                if (g == 0) {
                    sl.o = r.o;
                    sl.d = r.d;
                    sl.t = w.t;
                    sl.ec = w.ec;
                    sl.en = w.en;
                } else {
                    let hg = mwDecode(textureLoad(waterVis, p, fk[g]));
                    let rg = mwRay(p, fk[g], n, hg.p, hg.n);
                    sl.o = rg.o;
                    sl.d = rg.d;
                    sl.t = rg.t;
                    sl.ec = hg.c;
                    sl.en = hg.n;
                }
                sl.mode = w.mode;
                wgSlots[slot] = sl;
            }
        }
    }
    workgroupBarrier();
    // The slots' terms, a thread a slot.
    let slots = min(tbOwnersOf(0u), MW_SLOTS);
    var units = 0u;            // WATER-FAR: this thread's work units (the counters')
    if (li < slots) {
        units += 1u;
        mwWgTally(MW_N_TERMS_SLOT, 1u);
        let sl = wgSlots[li];
        var ws: RcWalk;
        ws.t = sl.t;
        ws.ec = sl.ec;
        ws.en = sl.en;
        ws.mode = sl.mode;
        wgTerms[li] = rcWaterTerms(sl.o, sl.d, ws);
    }
    workgroupBarrier();
    // Each texel's terms: the first two here (from their slots, or worked here where there was
    // no slot or the texel's are not shared), the others' slots and their own Fresnel and
    // depth, read where they are used; a third or fourth texel without a slot lists the pixel.
    var tr0: RcTerms;
    var tr1: RcTerms;
    var tr2: RcTerms;
    var tr3: RcTerms;
    var tSlots = 0xFFFFFFFFu;    // the slots of the texels, 8 bits each
    var ownT = 0u;               // the texels whose terms this thread works (bit g)
    if (state == 3u) {
        ownT = select(1u, 3u, nk > 1);
        for (var g = 0; g < nk; g++) {
            var slot = MW_SLOTS;
            let e = entries[g];
            if (canShare && e < MW_TABLE && tbOne(0u, e)) { slot = tbSlot[e]; }
            if (slot < MW_SLOTS) {
                var d = r.d;
                var t = w.t;
                if (g > 0) {
                    let hg = mwDecode(textureLoad(waterVis, p, fk[g]));
                    let rg = mwRay(p, fk[g], n, hg.p, hg.n);
                    d = rg.d;
                    t = rg.t;
                }
                tSlots = (tSlots & ~(0xFFu << (8u * u32(g)))) | (slot << (8u * u32(g)));
                wgTF[li][g] = rcWaterFresnel(wgTerms[slot], d);
                wgTD[li][g] = t * dot(d, cam.fwd.xyz);
                ownT &= ~(1u << u32(g));
            } else if (g >= 2) {
                if ((cam.opts2.w & MW_OWN_TERMS) != 0u) {
                    ownT |= 1u << u32(g);
                } else {
                    state = 2u;
                    why = MW_N_L_TERMS;
                }
            }
        }
        if ((ownT & 1u) == 0u) {
            tr0 = wgTerms[tSlots & 0xFFu];
            tr0.f = wgTF[li].x;
            tr0.mdepth = wgTD[li].x;
        }
        if (nk > 1 && (ownT & 2u) == 0u) {
            tr1 = wgTerms[(tSlots >> 8u) & 0xFFu];
            tr1.f = wgTF[li].y;
            tr1.mdepth = wgTD[li].y;
        }
    }
    // WATER-FAR-2: a pixel only the levers keep here (a floor the mesh lent, or a third or
    // fourth texel's terms worked here) walks each entry texel's water from its own sample,
    // as the extra pass that drew it before does: its samples may sit on a side face (the
    // path's length then hangs on the entry's height) or by a shore, pillar, hole or the cut
    // face at the world's edge, where the first entry's walk is not theirs. The pixels the
    // shade kept without them keep the one walk. An entry whose walk meets no water lists the
    // pixel (the extra pass draws its samples dry).
    var ownWalks = false;
    var wgTrans: array<vec3<f32>, MW_KEYS>;
    var wgScatter: array<vec3<f32>, MW_KEYS>;
    var wgHaze: array<f32, MW_KEYS>;
    var wgNearest = SKY_DEPTH;
    var walkT = 0u;            // WATER-FAR-3: the entries whose terms were worked off their own walk
    if (state == 3u && nk > 1) {
        var lentFloor = false;
        for (var s = 0; s < n; s++) { lentFloor = lentFloor || ((floorBits >> (4u * u32(s))) & 15u) == MW_FLOOR_MESH; }
        ownWalks = lentFloor || (ownT & 12u) != 0u;
    }
    // Then the terms this thread works for itself that those walks did not: the first entry's
    // off its walk, and (no per-entry walks) the others' off the first walk at their own entry.
    // WATER-RQ: both from one call (`rcWaterTerms`; a module copies a call's whole terms, their
    // sun and sky, into every place it is called from): the walked entries first (`it` < `nk`),
    // then the rest, in that order.
    for (var it = 0; it < 2 * nk; it++) {
        let walked = it < nk;
        let g = select(it - nk, it, walked);
        var rg = r;
        var wg = w;
        if (walked) {
            if (!ownWalks || g == 0) { continue; }
            let hg = mwDecode(textureLoad(waterVis, p, fk[g]));
            rg = mwRay(p, fk[g], n, hg.p, hg.n);
            var tE = cam.originY.w;
            let tv = textureLoad(visTex, p, fk[g]);
            if (mesh && (tv.w & 1u) != 0u) {
                let th = msDecode(tv);
                tE = mwRay(p, fk[g], n, th.p, th.n).t + 0.05;
            }
            RC_SEEN = BIT_WATER;
            wg = rcWaterWalk(rg.o, rg.d, max(rg.t - 0.02, 0.0), tE);
            if (wg.t < 0.0) {
                state = 2u;
                why = MW_N_L_FLOOR;
                break;
            }
            wgTrans[g] = wg.trans;
            wgScatter[g] = wg.scatter;
            wgHaze[g] = wg.hazeW;
            wgNearest = min(wgNearest, wg.t * dot(rg.d, cam.fwd.xyz));
            // WATER-FAR-3: the entry's terms off its own walk, as the extra pass takes them: its
            // mode (falling water over air or the void, the cut face, a smooth stream), cell
            // and normal are the walk's, not the first entry's, nor a slot's (a slot's are a
            // lit entry's at the raster's face, which the walk may enter elsewhere).
            ownT |= 1u << u32(g);
            walkT |= 1u << u32(g);
        } else {
            if (state != 3u || (ownT & ~walkT & (1u << u32(g))) == 0u) { continue; }
            if (g >= 1) {
                let hg = mwDecode(textureLoad(waterVis, p, fk[g]));
                rg = mwRay(p, fk[g], n, hg.p, hg.n);
                wg.t = rg.t;
                wg.ec = hg.c;
                wg.en = hg.n;
            }
        }
        let trg = rcWaterTerms(rg.o, rg.d, wg);
        units += 1u;
        mwWgTally(MW_N_TERMS_OWN, 1u);
        if (g == 0) { tr0 = trg; } else if (g == 1) { tr1 = trg; } else if (g == 2) { tr2 = trg; } else { tr3 = trg; }
    }
    // Each sample's own mirror, traced (`msrc`: -1 none; 0..3 the distinct face texels the
    // pixel's mirrors met, shaded below; 4 the colour in `mcol`). The samples taken first and
    // last go first, so a texel's first trace decides for the rest: a later sample whose ray
    // meets the face texel it met takes its shade; after two traces that met the sky, the rest
    // take the sky. A fifth distinct face texel lists the pixel. A hit is kept small (`lhRec`:
    // its cell's x; y | z << 9 | normal << 20; t; the sample that met it), its probe made again
    // where it is shaded.
    var msrc: array<i32, MW_MAX>;
    var mcol: array<vec3<f32>, MW_MAX>;
    var nh = 0u;
    var lhKey: array<vec2<u32>, MW_KEYS>;
    var lhRec: array<vec4<u32>, MW_KEYS>;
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
            if (s != f0 && s != lw && mwSampleKey(skBits, s) >= 0) {
                order[no] = s;
                no++;
            }
        }
        var traced = vec4(0);
        var skyOnly = vec4(true);
        var gHit = vec4(-1);
        for (var j = 0; j < no; j++) {
            let s = order[j];
            let g = mwSampleKey(skBits, s);
            let tr = mwTermsOf(g, tr0, tr1, tr2, tr3, ownT, tSlots, li);
            if (tr.f <= 0.0) { continue; }
            mwWgTally(MW_N_MIRRORS, 1u);
            let rs = rcMirrorRay(tr, mwSampleDir(p, s, n));
            if (gHit[g] >= 0) {
                let rec = lhRec[gHit[g]];
                if (mwSameTexel(tr.mo, rs, mwRecCell(rec), mwRecNormal(rec), lhKey[gHit[g]])) {
                    msrc[s] = gHit[g];
                    mwWgTally(MW_N_SAME, 1u);
                    continue;
                }
            }
            if (traced[g] >= 2 && skyOnly[g]) {
                msrc[s] = 4;
                mcol[s] = mwMirrorSkyAlong(tr.mo, rs);
                mwWgTally(MW_N_SKY_SKIP, 1u);
                continue;
            }
            let pr = rcReflectHit(tr.mo, rs);
            traced[g] += 1;
            units += 1u;
            mwWgTally(MW_N_TRACES, 1u);
            if (pr.kind == KIND_SKY) {
                mwWgTally(MW_N_TRACE_SKY, 1u);
                msrc[s] = 4;
                mcol[s] = rcSkyDir(rs);
                if (mwc.k.y > 0.5) { mcol[s] = mwMirrorSky(RC_MIRROR_END.xyz, mcol[s]); }
                continue;
            }
            skyOnly[g] = false;
            let key = rcKey(pr);
            var at = -1;
            for (var i = 0u; i < nh; i++) {
                if (all(lhKey[i] == key)) { at = i32(i); }
            }
            if (at < 0) {
                if (nh >= MW_KEYS) {
                    state = 2u;
                    why = MW_N_L_HITS;
                    break;
                }
                at = i32(nh);
                lhKey[nh] = key;
                lhRec[nh] = vec4(bitcast<u32>(pr.c.x), u32(pr.c.y) | (u32(pr.c.z) << 9u) | (mwNormalCode(pr.n) << 20u), bitcast<u32>(pr.t), u32(s));
                nh++;
            }
            msrc[s] = at;
            if (gHit[g] < 0) { gHit[g] = at; }
        }
    }
    // The hits' askers in the second table.
    if (state != 3u) { nh = 0u; }
    var hEntry = vec4(MW_TABLE);  // each hit's entry
    for (var g = 0u; g < nh; g++) {
        hEntry[g] = tbAsk(MW_TABLE, lhKey[g], MW_KEYS * li + g);
    }
    workgroupBarrier();
    // Each hit's owner marks itself, takes the slot of its rank and leaves the hit there.
    var hShared = 0u;
    var hOwns = 0u;
    for (var g = 0u; g < nh; g++) {
        let e = hEntry[g];
        if (e >= MW_TABLE || !tbOne(MW_TABLE, e)) { continue; }
        hShared |= 1u << g;
        if (tbOwnerOf(MW_TABLE, e) != MW_KEYS * li + g) { continue; }
        hOwns |= 1u << g;
        tbMark(1u, MW_KEYS * li + g);
    }
    workgroupBarrier();
    for (var g = 0u; g < nh; g++) {
        if ((hOwns & (1u << g)) == 0u) { continue; }
        let slot = tbRank(1u, MW_KEYS * li + g);
        tbSlot[MW_TABLE + hEntry[g]] = slot;
        if (slot < MW_HITS) { wgHits[slot] = mwHitOf(lhRec[g], p, n, skBits, tr0, tr1, tr2, tr3, ownT, tSlots, li); }
    }
    workgroupBarrier();
    // The hits' shades: a thread a hit, and a thread's own where none was shared or the slots
    // ran out.
    let hits = min(tbOwnersOf(1u), MW_HITS);
    var hSlots = 0xFFFFFFFFu;    // each hit's slot, 8 bits each
    for (var g = 0u; g < nh; g++) {
        if ((hShared & (1u << g)) != 0u) {
            let slot = tbSlot[MW_TABLE + hEntry[g]];
            hSlots = (hSlots & ~(0xFFu << (8u * g))) | (min(slot, 0xFFu) << (8u * g));
        }
    }
    var hitRgb: array<vec3<f32>, MW_KEYS>;
    for (var task = 0u; task <= MW_KEYS; task++) {
        var hs: MwHitSlot;
        if (task == 0u) {
            if (li >= hits) { continue; }
            hs = wgHits[li];
        } else {
            let g = task - 1u;
            if (g >= nh || ((hSlots >> (8u * g)) & 0xFFu) < MW_HITS) { continue; }
            hs = mwHitOf(lhRec[g], p, n, skBits, tr0, tr1, tr2, tr3, ownT, tSlots, li);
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
        units += 1u;
        mwWgTally(select(MW_N_HIT_OWN, MW_N_HIT_SLOT, task == 0u), 1u);
        if (task == 0u) { wgHitCol[li] = c; } else { hitRgb[task - 1u] = c; }
    }
    if (mwCount.on != 0u) {
        if (state >= 2u) { mwWgTally(MW_N_PX, 1u); }
        if (state == 2u) { mwWgTally(why, 1u); }
        if (state == 3u) { mwWgTally(MW_N_SHADED, 1u); }
        mwWgTally(MW_N_HITS, nh);
        mwWgTally(MW_N_UNITS, units);
        mwWgTally(MW_N_WALK_STEPS, RC_WSTEPS);
        mwWgTally(MW_N_MARCH_STEPS, RC_STEPS);
        mwWgTally(MW_N_SUNS, RC_WSUNS + RC_SUNS);
        mwWgTally(MW_N_TLAS, RC_TLAS);
        mwWgTally(MW_N_TLAS_MARCH, RC_TLAS_MARCH);
        atomicMax(&wgCount[MW_N_WG_MAX], units);
        if (state >= 2u) { atomicMax(&wgCount[MW_N_WG_WET], 1u); }
    }
    workgroupBarrier();
    if (li < MW_N_SLOTS && mwCount.on != 0u) {
        let k = atomicLoad(&wgCount[li]);
        if (li == MW_N_WG_MAX) {
            mwTally(li, k * MW_GROUP);
            if (k > 0u) { atomicMax(&mwCount.n[MW_N_UNITS_MAX], k); }
        } else if (li != MW_N_UNITS_MAX) {
            mwTally(li, k);
        }
    }
    if (state == 0u) { return; }
    if (state == 1u) {
        mwDry(p, dry, life, surf);
        return;
    }
    for (var g = 0u; g < nh; g++) {
        let slot = (hSlots >> (8u * g)) & 0xFFu;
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
        let g = mwSampleKey(skBits, s);
        if (g < 0) { continue; }
        var tr = mwTermsOf(g, tr0, tr1, tr2, tr3, ownT, tSlots, li);
        let src = msrc[s];
        if (src >= 4) {
            tr.refl = mcol[s];
        } else if (src >= 0) {
            tr.refl = hitRgb[src];
        }
        var b = vec4(dry.rgb, dry.a);
        if (mesh) { b = mwFloorOf((floorBits >> (4u * u32(s))) & 15u, p, isize, centreDry.rgb, dPix, fe, s); }
        var wc = w;
        if (g > 0 && ownWalks) {
            wc.trans = wgTrans[g];
            wc.scatter = wgScatter[g];
            wc.hazeW = wgHaze[g];
        }
        let x = rcWaterCompose(wc, tr, b.rgb);
        delta += x - b.rgb;
        aDelta += 1.0 - b.a;
        trans += wc.trans;
        if (s == f0) { xFirst = rcWaterCompose(w, tr, centreDry.rgb); }
    }
    let nf = f32(n);
    let k = f32(nw);
    textureStore(outFinal, p, vec4(life.rgb + (1.0 - life.a) * (dry.rgb + delta / nf), life.a + (1.0 - life.a) * (dry.a + aDelta / nf)));
    if (mwc.rows.w != 0u) { textureStore(outCentre, p, select(centreDry, vec4(xFirst, 1.0), 2 * nw >= n)); }
    let nearest = min(w.t * dot(r.d, cam.fwd.xyz), wgNearest);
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
    if ((cam.opts2.w & MW_X_EMPTY) != 0u) { return; }
    var xWalks = 0u;           // WATER-FAR: the counters' tallies
    var xTraces = 0u;
    var xFloors = 0u;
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
    // WATER-FAR: the floors the mesh lent (it listed the pixel: two texels or more).
    var fe = 0u;
    if (mesh && tn > 1) { fe = mwFloorEntry(p, isize, MW_FLOORS_EXTRA); }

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
        xWalks += 1u;
        if (w.t < 0.0) { continue; }
        var tr = rcWaterTerms(r.o, r.d, w);
        let eView = w.t * dot(r.d, cam.fwd.xyz);
        nearest = min(nearest, eView);
        // The life layer behind this water (an animal or plant under the surface).
        let lifeBehind = lifeOn && zL > eView + 1e-3;
        var wl = w;
        if (lifeBehind) {
            RC_SEEN = BIT_WATER;
            wl = rcWaterWalk(r.o, r.d, tFrom, zL / max(dot(r.d, cam.fwd.xyz), 1e-6) + 0.05);
            xWalks += 1u;
        }
        // WATER-RQ: each sample twice, its floor (`it` even), then its mirror and its water:
        // the floor's and the mirror's face shades from one place (`mwFaceShade`), in the same
        // order as each sample took them.
        for (var it = 0; it < 2 * n; it++) {
            let s = it >> 1;
            if (sg[s] != g) { continue; }
            let mirrorStep = (it & 1) != 0;
            var shade = false;
            var hp: Probe;
            var hd = dPix;
            var hDepth = 0.0;
            var floorI = -1;
            var m: MwMirror;
            var mirrored = false;
            if (!mirrorStep) {
                if (mesh) {
                    let i = tOf[s];
                    if (i >= 0 && (tDone & (1u << u32(i))) == 0u) {
                        tDone |= 1u << u32(i);
                        var c = centreDry.rgb;
                        var found = i == tBest;
                        if (!found && fe > 0u) {
                            let fm = msFloors.col[fe - 1u + u32(tFirst[i])];
                            if (fm.w == 1u) {
                                c = bitcast<vec3<f32>>(fm.xyz);
                                found = true;
                            }
                        }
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
                        tCol[i] = c;
                        if (!found && (cam.opts2.w & MW_X_NO_FLOOR) == 0u) {
                            xFloors += 1u;
                            let th = msDecode(textureLoad(visTex, p, tFirst[i]));
                            hp.kind = th.kind;
                            hp.c = th.c;
                            hp.n = th.n;
                            hp.v = at(th.c.x, th.c.y, th.c.z);
                            hp.f = rcFrame(th.c, th.n, th.p);
                            hDepth = msDepth(th.p);
                            floorI = i;
                            shade = true;
                        }
                    }
                }
            } else if (tr.f > 0.0 && (cam.opts2.w & MW_X_NO_MIRROR) == 0u) {
                xTraces += 1u;
                m = mwMirror(tr, mwSampleDir(p, s, n), keys, c0, c1);
                mirrored = true;
                if (m.shade) {
                    hp = m.pr;
                    hd = m.pr.d;
                    hDepth = tr.mdepth;
                    shade = true;
                }
            }
            if (shade) {
                let rgb = mwFaceShade(hp, hd, hDepth, mirrorStep);
                if (mirrorStep) { m = mwMirrorShaded(m, rgb); } else { tCol[floorI] = rgb; }
            }
            if (!mirrorStep) { continue; }
            var b = dry.rgb;
            var a = dry.a;
            if (mesh) {
                let i = tOf[s];
                if (i < 0) {
                    b = rcSkyDir(dPix);
                    a = 0.0;
                } else {
                    b = tCol[i];
                    a = 1.0;
                }
            }
            if (mirrored) {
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
    if (mwCount.on != 0u) {
        mwTally(MW_N_X_PX, 1u);
        mwTally(MW_N_X_WALKS, xWalks);
        mwTally(MW_N_X_TRACES, xTraces);
        mwTally(MW_N_X_HIT_SHADES, RC_XHITS);
        mwTally(MW_N_X_FLOORS, xFloors);
        mwTally(MW_N_X_WALK_STEPS, RC_WSTEPS);
        mwTally(MW_N_X_MARCH_STEPS, RC_STEPS);
        mwTally(MW_N_X_SUNS, RC_WSUNS + RC_SUNS);
        mwTally(MW_N_X_TLAS, RC_TLAS);
        mwTally(MW_N_X_TLAS_MARCH, RC_TLAS_MARCH);
        let steps = RC_WSTEPS + RC_STEPS;
        atomicMax(&mwCount.n[MW_N_X_STEPS_MAX], steps);
        mwTally(MW_N_X_STEPS_H0 + select(select(select(3u, 2u, steps < 512u), 1u, steps < 128u), 0u, steps < 32u), 1u);
    }
    let nf = f32(n);
    let nDry = f32(n - nWet);
    lifeSum += nDry * life.rgb;
    transSum += vec3(nDry);
    let x = dry.rgb + delta / nf;
    let aT = dry.a + aDelta / nf;
    textureStore(outFinal, p, vec4(lifeSum / nf + (1.0 - life.a) * x, life.a + (1.0 - life.a) * aT));
    if (mwc.rows.w != 0u) { textureStore(outCentre, p, select(centreDry, vec4(bestX, 1.0), 2 * bestCount >= n)); }
    textureStore(outWater, p, vec4(nearest, 0.0, 0.0, 0.0));
    if (nWet > 0) {
        textureStore(outWetSurface, p, mwWetSurface(surf, nearest, transSum / nf));
    } else {
        textureStore(outWetSurface, p, surf);
    }
}
