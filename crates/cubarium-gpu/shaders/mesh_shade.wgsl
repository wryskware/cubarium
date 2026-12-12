// MESH-BAKEOFF shade passes, appended after `voxel.wgsl` and `rcore.wgsl`: the rasterised
// samples (`mesh_raster.wgsl`) shaded with the core's own functions (`rcFrame`,
// `rcSolidFace`: today's colours, face tones, sun march, AO, sky light, edge rules and grain).
// A pixel's final colour is the coverage-weighted mean of the distinct face texels its
// samples met, and the sky. `shade` shades every pixel's main texel (the one most samples
// met) and lists the pixels that met another; `extra` (indirect, the listed pixels alone, so
// a warp is not held up by its neighbours' edges) takes those texels from the neighbours
// whose main texel they are, or shades them. The main texel stands for the pixel's centre
// ray in the core's other outputs (centre colour, view depth,
// surface; motion from the view depth in a pass of its own, as a compute stage may write
// only four storage images), so the passes that attach to the core attach here unchanged.
//
// MESH-PRIMARY: as the render core's primary these write into the core's own targets. The
// alphas are the ray's: the centre's 1 where it met terrain, the final colour's the share of
// samples that did. (WATER-RASTER: the water layer sets the surface's wet flag where its
// raster met water; the brick walk that flagged it here is gone.)
//
// MESH-GLYPHS: a sample the raster marked stamped (its w's bit 4) is a stamped plant or
// animal cell's face texel, shaded as the ray primary shades one (`rcGlyphFace`, kind
// KIND_STAMPED in the surface); the surface's w carries the light an emitter texel sends the
// bloom (RC_EMIT) in its low bytes, as the ray primary's does (the water layer scales it by
// the water's transmission and sets the wet flag in the high byte).

@group(2) @binding(8) var visTex: texture_multisampled_2d<u32>;

struct MsHit {
    pick: vec3<i32>,
    vine: u32,
    c: vec3<i32>,    // the cell, x unwrapped (on its lap)
    n: vec3<i32>,
    p: vec3<f32>,    // the sample's point on the face
    kind: u32,       // KIND_TERRAIN or KIND_STAMPED
}

fn msNormalOf(k: i32) -> vec3<i32> {
    switch k {
        case 0: { return vec3(0, 0, -1); }
        case 1: { return vec3(0, 1, 0); }
        case 2: { return vec3(0, 0, 1); }
        case 3: { return vec3(-1, 0, 0); }
        case 4: { return vec3(1, 0, 0); }
        default: { return vec3(0, -1, 0); }
    }
}

fn msDecode(v: vec4<u32>) -> MsHit {
    let cell = v.x | (v.y << 16u);
    let lap = i32(v.w >> 8u) - 128;
    var h: MsHit;
    h.n = msNormalOf(i32((v.w >> 1u) & 7u));
    h.kind = select(KIND_TERRAIN, KIND_STAMPED, (v.w & 240u) != 0u);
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
    let fu = (f32(v.z & 0xFFu) + 0.5) / 256.0;
    let fv = (f32(v.z >> 8u) + 0.5) / 256.0;
    // A sample a rounding error past its quad's edge can name the open cell beside it: step
    // back onto the terrain. (The raster has done so for a stamped cell's.)
    if (h.kind == KIND_TERRAIN && !solidV(terrainAt(h.c.x, h.c.y, h.c.z))) {
        var e = vec3(0);
        e[ua] = 1;
        var f = vec3(0);
        f[va] = 1;
        if (fu < 0.05 && solidV(terrainAt(h.c.x - e.x, h.c.y - e.y, h.c.z - e.z))) { h.c -= e; }
        else if (fu > 0.95 && solidV(terrainAt(h.c.x + e.x, h.c.y + e.y, h.c.z + e.z))) { h.c += e; }
        else if (fv < 0.05 && solidV(terrainAt(h.c.x - f.x, h.c.y - f.y, h.c.z - f.z))) { h.c -= f; }
        else if (fv > 0.95 && solidV(terrainAt(h.c.x + f.x, h.c.y + f.y, h.c.z + f.z))) { h.c += f; }
    }
    var p = vec3<f32>(h.c);
    p[ua] += fu;
    p[va] += fv;
    p[a] += select(0.0, 1.0, h.n[a] > 0);
    h.pick = h.c;
    h.vine = (v.w >> 4u) & 15u;
    if (h.vine >= 2u) {
        let spill = (v.z & 32768u) != 0u;
        let delta = vec3<i32>(vec3<u32>(v.z, v.z >> 3u, v.z >> 6u) & vec3u(7u));
        h.pick += select(vec3(0), (delta ^ vec3(4)) - vec3(4), spill);
        let plane = select(v.z & 7u, (v.z >> 9u) & 7u, spill);
        p[a] = f32(h.c[a]) + f32(plane + select(0u,1u,h.n[a] > 0)) * 0.125;
        p[ua] = f32(h.c[ua]) + select((f32((v.z >> 3u) & 63u)+0.5)/64.0, (f32((v.z >> 12u)&3u)+0.5)/4.0, spill);
        p[va] = f32(h.c[va]) + select((f32((v.z >> 9u) & 63u)+0.5)/64.0, (f32((v.z >> 14u)&1u)+0.5)/2.0, spill);
    }
    h.p = p;
    return h;
}

fn msCell(c: vec3<i32>) -> u32 {
    return u32(wrapX(c.x)) | (u32(c.y) << 12u) | (u32(wrapZ(c.z)) << 21u);
}

// A sample's texel shaded as the ray primary shades what its probe met (`rcShade`).
fn msShade(h: MsHit, v: vec4<u32>, f: RcFace, d: vec3<f32>) -> Shade {
    var s: Shade;
    if (h.kind == KIND_TERRAIN) {
        // The settled plan consumes the terrain hit without lighting its texel.
        if (cam.dirY.w < 0.5) { s = rcSolidFace(h.c, h.n, v, f, d); }
    } else if (h.vine >= 2u) {
        // Same sRGB swatches as vine_fine::Look: tones 0..8 the foliage ramp (rim, leaf, tip
        // with three sRGB blends between each pair, VINE-VARY), then the five stem and accent
        // swatches. Lift the receiver out of the plain caster retained in the world's shadow
        // representation.
        let swatch = array<u32,8>(0x1e2798u,0x2b6ad0u,0x42c5f8u,0x2a0e4au,0x3a1a7au,0x510b6du,0xb99be6u,0xff2afcu);
        let tone = h.vine - 2u;
        var srgb: vec3<f32>;
        if (tone < 9u) {
            let t = f32(tone) * 0.25;
            let lo = select(swatch[1], swatch[0], t <= 1.0);
            let hi = select(swatch[2], swatch[1], t <= 1.0);
            let a = vec3<f32>(vec3<u32>(lo >> 16u, lo >> 8u, lo) & vec3u(255u));
            let b = vec3<f32>(vec3<u32>(hi >> 16u, hi >> 8u, hi) & vec3u(255u));
            srgb = round(mix(a, b, select(t - 1.0, t, t <= 1.0)));
        } else {
            let rgb = swatch[tone - 6u];
            srgb = vec3<f32>(vec3<u32>(rgb >> 16u, rgb >> 8u, rgb) & vec3u(255u));
        }
        let base = rcLinear(srgb / 255.0);
        var face = f;
        face.pc = h.p + vec3<f32>(h.n)*0.51;
        s.rgb = hazed(rcLit(base,h.c,h.n,face,canopyAt(h.c.x,h.c.z,h.c.y)),rcHaze(rcHazeZ(face,h.n)));
    } else {
        s.bands = 0u;
        var rgb = vec3(0.0);
        rcGlyphFace(h.c, h.n, v, f, &rgb);
        s.rgb = rgb;
    }
    return s;
}

const MS_MAX = 8;
const MS_COMPARE_VINE_DEPTH = false;
const MS_MASK_VINE_DEPTH = false;
const MS_COMPACT_VINES = false;
@group(2) @binding(42) var<uniform> msFigureTiles: array<vec4<u32>, 1024>;
fn msFigureTile(p: vec2<u32>) -> bool {
    let bit = rcFigureTileBit(p);
    return (msFigureTiles[bit.x / 4u][bit.x % 4u] & bit.y) != 0u;
}
// Reproject only the request footprint. The result always comes from the
// current pixel's current ray; motion, cuts and disocclusions can only miss.
fn msVineRequested(p: vec2<u32>, world: vec3<f32>) -> bool {
    var at = p;
    if (RC_VINE_FEEDBACK) {
        // HORIZON: drawn as last frame's bend drew it.
        let clip = cam.prevVP * vec4(world.x, world.y - rcBendDrop(cam.bendPrev, world), world.z, 1.0);
        if (clip.w > 0.0) {
            let uv = clip.xy / clip.w * vec2(0.5, -0.5) + 0.5;
            if (all(uv >= vec2(0.0)) && all(uv < vec2(1.0))) {
                at = min(vec2<u32>(uv * vec2<f32>(rcSize())), rcSize() - 1u);
            }
        }
    }
    return msFigureTile(at);
}
const MS_SKIP_VINE_DEPTH = false;
const MS_DEFER_VINE_DEPTH = false;
const MS_SKIP_FOOTPRINT = false;

// FAR-512: the extra pass split in three (`mesh_core::MeshCore::set_split_extra`): `extraPlan`
// lists, per listed pixel, the texels its loop below would shade within the cap (the same
// order, the same reuse), `extraJob` shades each of them on a thread of its own (a warp
// shades one texel a thread, as `shade` does, instead of waiting on its slowest pixel's
// loop), and `extra` takes their colours and classes where its loop would have shaded them.
// The colours are the same computation's; the picture does not change. A pixel whose jobs
// find no room (`msJobBase` 0) shades them itself, as before.
// The head is the job pass's indirect arguments and the count; a job is first its listed
// pixel's index << 3 | its texel's first sample (`x`), then its colour's bits and class.
// A listed pixel index fits in 28 bits (see msListedPixel), leaving the high bit free.
const MS_JOB_HOLE = 0xFFFFFFFFu;
struct MsJobHead {
    groups: atomic<u32>,
    y: atomic<u32>,
    z: u32,
    count: atomic<u32>,
}
struct MsJobs {
    head: MsJobHead,
    job: array<vec4<u32>>,
}
@group(2) @binding(15) var<storage, read_write> msJobs: MsJobs;
// Per listed pixel: its first job + 1, or 0 (no jobs, or no room: shaded in `extra`).
@group(2) @binding(18) var<storage, read_write> msJobBase: array<u32>;

// WATER-FAR: the floors under the water (`cam.opts2.w` bit 0, with the water on). Each listed
// pixel with a texel under water (a face whose open cell holds water) fills an entry of its
// samples' colours, each as `extra` took its texel (rgb's bits) and whether the water may take
// it (w 1; 2 a texel the cap borrowed a colour for, which the water shades itself unless told
// otherwise; 0 the sky); per
// pixel its entry + 1, 0 for none (no texel under water). WATER-FAR-2: a listed pixel's entry
// is its place in the extra pass's list (room for every pixel's samples, as the list has room
// for every pixel), so every lender has one whatever order the threads ran in; the head's
// count is only the counters' (the samples asked, with counting on). The water's floors are
// then these colours (`rcore_water_pass.wgsl`), the same as it shaded them before.
struct MsFloorHead {
    count: atomic<u32>,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}
struct MsFloors {
    head: MsFloorHead,
    col: array<vec4<u32>>,
}
@group(2) @binding(19) var<storage, read_write> msFloors: MsFloors;
@group(2) @binding(37) var<storage, read_write> msFloorAt: array<u32>;
const MS_FLOORS_ON = 3u;      // `cam.opts2.w`: either water pass takes them

// The pixels whose samples met more than one texel, for the `extra` pass (whose
// indirect arguments are the head, as `rcore_post.wgsl`'s list).
struct MsHead {
    groups: atomic<u32>,
    y: atomic<u32>,
    z: u32,
    count: atomic<u32>,
}
struct MsList {
    head: MsHead,
    px: array<u32>,
}
@group(2) @binding(10) var<storage, read_write> msList: MsList;

// MESH-EXTRA-2D: indirect lists use rows of 4096 workgroups. wgpu drops a
// dispatch with more than 65,535 groups in either dimension. Below one row,
// the dispatch and each thread's index are the same as the one-dimensional grid.
const MS_X_ROW = 4096u;
fn msListIndex(gid: vec3<u32>) -> u32 {
    return gid.y * (MS_X_ROW * 64u) + gid.x;
}

// Additions telescope even when reservations complete out of order. `before`
// and `after` count workgroups, including the last partially occupied one.
fn msDispatchGrow(before: u32, after: u32) -> vec2<u32> {
    return vec2(min(after, MS_X_ROW) - min(before, MS_X_ROW),
        (after + MS_X_ROW - 1u) / MS_X_ROW - (before + MS_X_ROW - 1u) / MS_X_ROW);
}
// FAR-512: the shade and extra passes' work counters (`mesh_core::MeshCore::work_counts`), a
// debug switch: added to only while `on` is set.
struct MsCount {
    on: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    n: array<atomic<u32>, 31>,
}
@group(2) @binding(14) var<storage, read_write> msCount: MsCount;
const MS_N_MAIN = 0u;           // shade: pixels whose main texel was shaded
const MS_N_LISTED = 1u;         // shade: pixels listed for extra
const MS_N_SHADE_SUNS = 2u;     // shade: sun queries
const MS_N_MAIN_STAMPED = 3u;   // shade: main texels that are stamped cells'
const MS_N_OTHER = 4u;          // extra: the listed pixels' other texels
const MS_N_REUSED = 5u;         // extra: taken from a neighbour's main texel
const MS_N_CAPPED_PX = 6u;      // extra: pixels under the cap
const MS_N_BORROWED = 7u;       // extra: past the cap, taken from a texel of its class
const MS_N_FALLBACK = 8u;       // extra: past the cap, no texel of its class: shaded
const MS_N_SHADED = 9u;         // extra: shaded in full (within the cap, or a fallback)
const MS_N_PROBES = 10u;        // extra: the cap's own sun queries (`msSun`)
const MS_N_PROBES_LOST = 11u;   // extra: a probe's ray its texel's full shade did not take
const MS_N_EXTRA_SUNS = 12u;    // extra: sun queries inside the full shades
const MS_N_OTHER_STAMPED = 13u; // extra: other texels that are stamped cells'
const MS_N_PROBES_REUSED = 14u; // extra: a full shade that took its probe's ray (FIX-R4)
const MS_N_JOBS = 15u;          // extra: full shades the split's job pass made (of `MS_N_SHADED`)

const MS_N_GROUP_READS = 16u;   // samples loaded to group by key
const MS_N_REP_READS = 17u;     // first samples loaded to recover listed texels
const MS_N_ONE_LIGHT = 19u;     // multi-texel pixels resolved without listing
const MS_N_LISTED_TEXELS = 18u; // distinct non-sky texels in the pixels shade actually lists
const MS_N_BLEND = 20u;         // blend pixels listed with a shared light beside them (`shadeOne`)
const MS_N_MIXED = 21u;         // ONE-LIGHT-4: pixels the shadow-edge exchange changed (`shadeMix`)

const MS_N_VINES = 22u;
const MS_N_VINE_STEPS = 23u;
const MS_N_WALK_READS = 24u;
const MS_N_MAP_READS = 25u;
const MS_N_SUN_STEPS = 26u;
const MS_N_VINE_WALKS = 27u;
const MS_N_VINE_LIST_LENGTH = 28u;
const MS_N_VINE_DISPATCHES = 29u;
const MS_N_FINE_VINE_PIXELS = 30u;

fn msTally(i: u32, k: u32) {
    if (msCount.on != 0u && k != 0u) { atomicAdd(&msCount.n[i], k); }
}

// Each pixel's main texel as the surface output keys it (cell; texel and kind, then its
// material and bands, and at bit 20 whether the sun reached it: its class, `msClass`), for
// `extra` (a buffer, as the stage's sampled images are all in use).
@group(2) @binding(11) var<storage, read_write> msKeys: array<vec2<u32>>;

// A pixel's samples grouped by the texel they met: each texel's key and first sample and how
// many samples met it, the sky's count, and the texel most samples met (-1: the sky).
struct MsGroups {
    keys: array<vec2<u32>, MS_MAX>,
    first: array<i32, MS_MAX>,
    vis: array<vec4<u32>, MS_MAX>, // visibility of each first sample
    count: array<i32, MS_MAX>,
    sampleOf: array<i32, MS_MAX>,   // WATER-FAR: each sample's texel (-1: the sky)
    known: i32,
    sky: i32,
    best: i32,
    n: i32,
}

fn msKey(v: vec4<u32>) -> vec2<u32> {
    let h = msDecode(v);
    let f = rcFrame(h.c, h.n, h.p);
    if (h.vine >= 2u) {
        return vec2(msCell(h.pick), u32(f.k) | ((h.vine-2u)<<3u) | (h.kind<<11u));
    }
    return vec2(msCell(h.c), u32(f.k) | (u32(f.du) << 3u) | (u32(f.dv) << 7u) | (h.kind << 11u));
}

fn msBest(g: ptr<function, MsGroups>) {
    (*g).best = -1;
    var most = (*g).sky;
    for (var i = 0; i < (*g).known; i++) {
        if ((*g).count[i] > most || ((*g).best < 0 && (*g).count[i] == most)) {
            (*g).best = i;
            most = (*g).count[i];
        }
    }
}

fn msGroups(p: vec2<i32>) -> MsGroups {
    var g: MsGroups;
    g.n = min(i32(textureNumSamples(visTex)), MS_MAX);
    g.known = 0;
    g.sky = 0;
    for (var s = 0; s < g.n; s++) {
        let v = textureLoad(visTex, p, s);
        g.sampleOf[s] = -1;
        if ((v.w & 1u) == 0u) {
            g.sky++;
            continue;
        }
        let key = msKey(v);
        var found = -1;
        for (var i = 0; i < g.known; i++) {
            if (all(g.keys[i] == key)) { found = i; }
        }
        if (found >= 0) {
            g.count[found] += 1;
            g.sampleOf[s] = found;
        } else {
            g.keys[g.known] = key;
            g.first[g.known] = s;
            g.vis[g.known] = v;
            g.count[g.known] = 1;
            g.sampleOf[s] = g.known;
            g.known++;
        }
    }
    msBest(&g);
    msTally(MS_N_GROUP_READS, u32(g.n));
    return g;
}

// Label 0 is sky. Other labels number texels in order of first occurrence.
// At 4x the first three labels fit in two bits each, the fourth in three.
// At 8x rank the sequence in lexicographic order. With k labels already seen
// (including sky), each old label starts a block of F(r,k) possible suffixes;
// a new label follows those blocks. F(0,k)=1, F(r,k)=k*F(r-1,k)+F(r-1,k+1).
// F(8,1)=21147: even with sky, the rank fits in a 16-bit word.
const MS_SUFFIX = array<array<u32, 8>, 8>(
    array<u32, 8>(1, 1, 1, 1, 1, 1, 1, 1),
    array<u32, 8>(2, 3, 4, 5, 6, 7, 8, 0),
    array<u32, 8>(5, 10, 17, 26, 37, 50, 0, 0),
    array<u32, 8>(15, 37, 77, 141, 235, 0, 0, 0),
    array<u32, 8>(52, 151, 372, 799, 0, 0, 0, 0),
    array<u32, 8>(203, 674, 1915, 0, 0, 0, 0, 0),
    array<u32, 8>(877, 3263, 0, 0, 0, 0, 0, 0),
    array<u32, 8>(4140, 0, 0, 0, 0, 0, 0, 0),
);

fn msGroupWord(g: ptr<function, MsGroups>) -> u32 {
    var word = 0u;
    if ((*g).n == 4) {
        for (var s = 0; s < 4; s++) {
            word |= u32((*g).sampleOf[s] + 1) << u32(2 * s);
        }
    } else if ((*g).n == 8) {
        var k = 1u;
        for (var s = 0; s < 8; s++) {
            let label = u32((*g).sampleOf[s] + 1);
            word += label * MS_SUFFIX[7 - s][k - 1u];
            k = max(k, label + 1u);
        }
    }
    return word;
}

// 4x leaves the list's x/y intact. At 8x the high four rank bits travel with
// the linear pixel index. The existing job buffer (24 bytes/pixel, u32-sized
// storage binding) already limits a drawable target to fewer than 2^28 pixels.
fn msListedPixel(entry: u32, width: u32) -> vec2<i32> {
    if (i32(textureNumSamples(visTex)) == 8) {
        let pixel = entry & 0x0fffffffu;
        return vec2<i32>(vec2(pixel % width, pixel / width));
    }
    return vec2<i32>(vec2(entry & 0xffffu, entry >> 16u));
}

fn msListedGroups(p: vec2<i32>, entry: u32, main: u32) -> MsGroups {
    var g: MsGroups;
    if (MS_GROUP_ORACLE && (u32(msCap.cap.w) & MS_CAP_REGROUP) != 0u) {
        g = msGroups(p);
    } else {
        g.n = i32(textureNumSamples(visTex));
        var word = main >> 21u;
        if (g.n == 8) { word |= (entry >> 28u) << 11u; }
        for (var s = 0; s < g.n; s++) {
            var label = 0u;
            if (g.n == 8) {
                let block = MS_SUFFIX[7 - s][g.known];
                label = min(word / block, u32(g.known + 1));
                word -= label * block;
            } else {
                label = (word >> u32(2 * s)) & select(3u, 7u, s == 3);
            }
            let i = i32(label) - 1;
            g.sampleOf[s] = i;
            if (i < 0) { g.sky++; continue; }
            if (i == g.known) {
                let v = textureLoad(visTex, p, s);
                g.first[i] = s;
                g.vis[i] = v;
                g.keys[i] = msKey(v);
                g.known++;
            }
            g.count[i]++;
        }
        msBest(&g);
        msTally(MS_N_REP_READS, u32(g.known));
    }
    return g;
}

// The view depth of a point on a face: along the camera's axis from the eye, or from the ray
// plane (whose pixel origins need not lie square to the rays: today's oblique view).
fn msDepth(world: vec3<f32>) -> f32 {
    // HORIZON: the depth of the point as drawn (the raster's, the motion pass's and the
    // pick's), not of the cell's own place.
    let p = rcBent(world);
    let plane = cross(cam.originX.xyz, cam.originY.xyz);
    if (dot(plane, plane) > 1e-12) {
        let d0 = normalize(cam.dir.xyz);
        let t = dot(plane, p - cam.origin.xyz) / dot(plane, d0);
        return t * dot(d0, cam.fwd.xyz);
    }
    return dot(p - cam.origin.xyz, cam.fwd.xyz);
}

fn msPixelRay(p: vec2<i32>) -> vec3<f32> {
    let px = vec2<f32>(p) + 0.5;
    return normalize(cam.dir.xyz + px.x * cam.dirX.xyz + px.y * cam.dirY.xyz);
}

// Evaluate size at the centres of the covered world faces. Moving a sample across its
// texels cannot change its LOD. Parallel rays have zero slope. A zero band disables sharing.
fn msFootprint(g: ptr<function, MsGroups>) -> f32 {
    var w = 0.0;
    if (any(msCap.band.xy != vec2(0.0)) && ((*g).best >= 0 || (*g).known > 1) && cam.dirY.w < 0.5) {
        w = 2.0;
        for (var i = 0; i < (*g).known && w > 0.0; i++) {
            let v = (*g).vis[i];
            if ((v.w & 240u) != 0u) { w = 0.0; break; }
            let t = msDecode(v);
            // The closest covered face controls the blend at a depth discontinuity.
            let centre = vec3<f32>(t.c) + 0.5 + 0.5 * vec3<f32>(t.n);
            w = min(w, msCap.band.x * msDepth(centre) + msCap.band.y);
            if (msCap.band.z != 0.0) {
                let o = t.c + t.n;
                if (rcShown(o) && terrainAt(o.x, o.y, o.z).g != 0u) { w = 0.0; }
            }
        }
    }
    return w;
}

// `rcLit`'s terms for face `n` of cell `c` at texel frame `f` under `canopy`: the ambient
// product, the sun (cast only where the face is turned to it) and the emitters' light, in
// `rcLit`'s order, so `litBy` of them is `rcLit`'s colour bit for bit (the shade pass never
// hands a sun in: `RC_GIVEN` is the extra pass's).
// ONE-LIGHT-3: `shade`'s mark on a pixel `shadeOne` lights: kind 3 in its reuse key (a
// shared-light centre's, which is never a lender; `shadeOne` writes the key again). Such a
// pixel is under 0.8 px (`weight` 1: one light, finished in `shadeOne`), or in the 0.8-1 px
// blend: `shade` lights its main texel exactly, `shadeOne` makes its shared-light colour,
// lists it for the extra pass and leaves that colour beside its entry (`msStashAt`), and
// `extra` blends it with the pixel's texels lit exactly (one texel: the main's colour).
const MS_MARK = 3u << 11u;

// The list's entries, then two words an entry: the shared-light sum (`pack2x16float`: r, g;
// b, the blend's weight; 0 for an entry with no shared light). One list holds every pixel.
fn msStashAt(list: u32) -> u32 { return list / 3u; }

struct MsTerms {
    ambient: f32,
    sun: f32,
    local: vec3<f32>,
}

fn msTerms(c: vec3<i32>, n: vec3<i32>, f: RcFace, canopy: f32) -> MsTerms {
    var t: MsTerms;
    t.ambient = 1.0;
    t.sun = 0.0;
    t.local = vec3(0.0);
    if (LIT) {
        let o = c + n;
        let nf = vec3<f32>(n);
        let ndl = max(dot(nf, u.sunK.xyz), 0.0);
        if (ndl > 0.0 && u.sunK.y > 0.0) {
            t.sun = rcSun(f.pc, o);
            RC_SUNS += 1u;
        }
        if (RC_SUN < 0.0) { RC_SUN = t.sun; }
        t.local = glowAt(f.pc + nf * 0.5);
        var ao = 1.0;
        if (AO) { ao = rcCrease(o, f.U, f.V, f.du, f.dv); }
        t.ambient = rcSky(o) * ao * canopy;
    }
    return t;
}

// The texel whose light a relaxed pixel takes. Its face: sun-facing first, then the most
// samples, then world order (a 2:2 tie follows a world key even if a different MSAA sample
// was rasterized first); coverage counts the face, however its texels split it. On that face
// (ONE-LIGHT-4, `[light] one_light_anchor`, `msCap.cap.w` bit `MS_CAP_TEXEL_ANCHOR`): its
// central texel ("face": one light a face), or the texel under the pixel's centre ("texel":
// the centre ray met with the face's plane, held to the face; a world-fixed texel, so its
// light is steady, though which texel a pixel picks may change with sub-pixel motion).
struct MsAnchor {
    c: vec3<i32>,
    n: vec3<i32>,
    du: i32,
    dv: i32,
}

fn msAnchor(g: ptr<function, MsGroups>, p: vec2<i32>) -> MsAnchor {
    var best = 0;
    var most = 0;
    var bestFacing = false;
    for (var i = 0; i < (*g).known; i++) {
        let k = (*g).keys[i];
        let facing = dot(vec3<f32>(msNormalOf(i32(k.y & 7u))), u.sunK.xyz) > 0.0;
        var coverage = 0;
        for (var j = 0; j < (*g).known; j++) {
            let other = (*g).keys[j];
            if (other.x == k.x && ((k.y ^ other.y) & 7u) == 0u) {
                coverage += (*g).count[j];
            }
        }
        let b = (*g).keys[best];
        let first = k.x < b.x || (k.x == b.x && (k.y & 7u) < (b.y & 7u));
        if ((facing && !bestFacing) || (facing == bestFacing && (coverage > most || (coverage == most && first)))) {
            best = i;
            most = coverage;
            bestFacing = facing;
        }
        if (bestFacing && 2 * most > (*g).n) { break; }
    }
    let h = msDecode((*g).vis[best]);
    var a = MsAnchor(h.c, h.n, S / 2, S / 2);
    if ((u32(msCap.cap.w) & MS_CAP_TEXEL_ANCHOR) != 0u) {
        let q = vec2<f32>(p) + 0.5;
        let o = cam.origin.xyz + q.x * cam.originX.xyz + q.y * cam.originY.xyz;
        let d = cam.dir.xyz + q.x * cam.dirX.xyz + q.y * cam.dirY.xyz;
        let axis = select(select(2, 1, h.n.y != 0), 0, h.n.x != 0);
        // The sample lies on the face's plane; a ray along the plane keeps the sample's point.
        var on = h.p;
        if (abs(d[axis]) > 1e-6) { on = o + d * ((h.p[axis] - o[axis]) / d[axis]); }
        // A centre exactly on a texel edge (a camera on the texel grid: whole-voxel focus,
        // rational zoom) would be a rounding coin toss that a whole-pixel move can flip: a
        // fixed world nudge of under 1/100 texel decides it the same way everywhere.
        let f = rcFrame(h.c, h.n, on + vec3(0.0021, 0.0017, 0.0013));
        a.du = f.du;
        a.dv = f.dv;
    }
    return a;
}

// `rcFrame`'s face number (`msNormalOf`'s inverse).
fn msFaceOf(n: vec3<i32>) -> i32 {
    var k = select(4, 3, n.x < 0);
    if (n.y != 0) { k = select(5, 1, n.y > 0); }
    if (n.z != 0) { k = select(2, 0, n.z < 0); }
    return k;
}

struct MsOne {
    sum: vec3<f32>,
    centre: Shade,
    pigment: vec3<f32>,
    gain: vec3<f32>,
    cell: vec3<i32>,
    sun: f32,
}

// `shadeOne`'s lights, one per distinct anchor of the group: each lane's anchor (cell; face
// + 1 | du << 3 | dv << 8; 0 none), each lane's light, each light's anchor and terms.
var<workgroup> msAnchors: array<vec4<i32>, 64>;
var<workgroup> msLightOf: array<u32, 64>;
var<workgroup> msLights: array<vec4<i32>, 64>;
var<workgroup> msLightTerms: array<vec4<f32>, 64>;
var<workgroup> msLightBlue: array<f32, 64>;
var<workgroup> msLightCount: atomic<u32>;

// ONE-LIGHT-4: the shadow-edge exchange's inputs, eight words a pixel (`shadeOne` writes
// them, `shadeMix` reads every pixel's neighbours from them, so the exchange no longer stops
// at an 8 x 8 group's edge): 0 the sun class (0: no exchange; 1 shade, 2 sun) | the anchor's
// cell, each axis's low ten bits (x << 2, y << 12, z << 22); 1-2 the radiance sum (r, g; b,
// the exchange's amount); 3-5 the pigment sum and the mean gain; 6-7 the main sample's colour.
@group(2) @binding(16) var<storage, read_write> msMix: array<u32>;
const MS_MIX_WORDS = 8u;

// Whether two words 0 name anchors within two cells on every axis (ten bits an axis, so a
// cell 1024 away on all three at once also counts: never on screen together).
fn msMixNear(a: u32, b: u32) -> bool {
    var near = true;
    for (var k = 0u; k < 3u; k++) {
        let d = ((a >> (2u + 10u * k)) - (b >> (2u + 10u * k))) & 1023u;
        near = near && (d <= 2u || d >= 1022u);
    }
    return near;
}

// Every pixel: its samples' main texel shaded (the core's centre ray), the core's outputs
// written, and the pixel listed when another terrain texel shares it. A pixel under one
// light (at or under 0.8 px, or in the blend) is only marked (`MS_MARK`) and placed here: `shadeOne` lights it, in
// a pass of its own so that this one keeps its registers (ONE-LIGHT-3: with the shared
// light compiled in, this pass ran 41 % slower on pixels that never took it).
@compute @workgroup_size(8, 8)
fn shade(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let p = vec2<i32>(gid.xy);
    let d = msPixelRay(p);
    var g = msGroups(p);
    var rgb = vec3(0.0);
    var key = vec2(0u, 7u);
    var depth = SKY_DEPTH;
    var figureDepth = 0.0;
    var sum = vec3(0.0);
    var stamped = false;
    RC_EMIT = vec3(0.0);
    var footprint = 0.0;
    if (!MS_SKIP_FOOTPRINT) { footprint = msFootprint(&g); }
    let weight = smoothstep(0.0, 1.0, footprint);
    let relax = weight == 1.0;
    // ONE-LIGHT-4: a blend pixel whose samples met one texel is that texel's exact light,
    // shaded here as any other one-texel pixel is (never marked, never listed).
    let band = weight > 0.0 && !relax && g.known > 1;
    var fineVine = false;
    if (g.best >= 0) {
        let h = msDecode(g.vis[g.best]);
        depth = msDepth(h.p);
        RC_DEPTH = depth;
        RC_SUN = -1.0;
        let v = at(h.c.x, h.c.y, h.c.z);
        // A vine cell never hides a figure: what figures test against is the first blocker
        // beyond it, at relaxed (one-light) pixels too.
        if (h.kind == KIND_STAMPED && h.vine == 1u && rcVineMark(v)) {
            if (MS_COMPARE_VINE_DEPTH && cam.fwd.w == 2.0) {
                figureDepth = rcBehindVine(vec2<f32>(p) + 0.5);
            } else if (MS_DEFER_VINE_DEPTH || (MS_COMPARE_VINE_DEPTH && cam.fwd.w == 3.0)) {
                figureDepth = -SKY_DEPTH;
            } else if (MS_COMPACT_VINES) {
                if (msVineRequested(gid.xy, h.p)) {
                    // One sample has no extra texels. Its idle list has room for
                    // every pixel; save the ordinary depth bits with the request.
                    let i = msReservePixel();
                    msList.px[2u * i] = gid.y * size.x + gid.x;
                    msList.px[2u * i + 1u] = bitcast<u32>(depth);
                } else if (RC_VINE_FEEDBACK) {
                    figureDepth = -SKY_DEPTH;
                }
            } else if (!MS_SKIP_VINE_DEPTH && (!MS_MASK_VINE_DEPTH || msFigureTile(vec2<u32>(p)))) {
                figureDepth = rcBehindVine(vec2<f32>(p) + 0.5);
                msTally(MS_N_VINE_WALKS, 1u);
                if (RC_COUNT_SHADE_READS) { msTally(MS_N_VINE_STEPS, RC_STEPS); }
            }
            msTally(MS_N_VINES, 1u);
        }
        fineVine = h.vine >= 2u;
        if (fineVine) { msTally(MS_N_FINE_VINE_PIXELS, 1u); }
        stamped = h.kind != KIND_TERRAIN;
        key = g.keys[g.best];
        if (!relax) {
            let f = rcFrame(h.c, h.n, h.p);
            let sh = msShade(h, v, f, d);
            rgb = sh.rgb;
            sum = rgb * f32(g.count[g.best]);
            if (h.kind == KIND_TERRAIN) { key.y |= (u32(matOf(v)) << 13u) | (sh.bands << 15u); }
        }
    }
    if (g.sky > 0) {
        let sky = rcSkyDir(d);
        sum += sky * f32(g.sky);
        if (g.best < 0) { rgb = sky; }
    }
    let n = f32(max(g.n, 1));
    textureStore(outColour, p, vec4(rgb, select(0.0, 1.0, g.best >= 0)));
    textureStore(refineOut, p, vec4(sum / n, f32(g.n - g.sky) / n));
    textureStore(outDepth, p, vec4(depth, figureDepth, 0.0, 0.0));
    let emitted = pack4x8unorm(vec4(rcSrgb(RC_EMIT), 0.0));
    // In a diagnostic replay, flip one texel bit on vine surfaces. Later passes overwrite it
    // when they take the pick. Plant slot, cell, kind and depth stay valid.
    textureStore(outSurface, p, vec4(key.x, key.y | select(0u, 1u << 10u, fineVine && (u32(msCap.cap.w) & 16u) != 0u), bitcast<u32>(depth), emitted));
    let pixel = gid.y * size.x + gid.x;
    let listed = g.known > 1 && cam.dirY.w < 0.5 && weight < 1.0;
    var word = 0u;
    if (listed && !band) { word = msGroupWord(&g); }
    // A shared-light centre is not an exact lender. Only the private reuse key changes;
    // the public surface above keeps the true kind, texel, material and bands for picking.
    var lender = key.y;
    if (weight == 1.0) { lender |= 3u << 11u; }
    if (relax || band) { lender |= MS_MARK; }
    msKeys[pixel] = vec2(key.x, lender | (msSunBit(RC_SUN) << 20u) | (word << 21u));
    if (msCount.on != 0u) {
        msTally(MS_N_MAIN, select(0u, 1u, g.best >= 0));
        msTally(MS_N_MAIN_STAMPED, select(0u, 1u, stamped));
        msTally(MS_N_LISTED, select(0u, 1u, listed || band));
        msTally(MS_N_ONE_LIGHT, select(0u, 1u, g.known > 1 && weight == 1.0));
        msTally(MS_N_LISTED_TEXELS, select(0u, u32(g.known), listed || band));
        msTally(MS_N_SHADE_SUNS, RC_SUNS);
        msTally(MS_N_WALK_READS, RC_WALK_READS);
        msTally(MS_N_MAP_READS, RC_MAP_READS);
        msTally(MS_N_SUN_STEPS, RC_SUN_STEPS);
    }
    if (listed && !band) { msListPixel(p, pixel, g.n, word, vec4(0.0)); }
}

fn msReservePixel() -> u32 {
    let i = atomicAdd(&msList.head.count, 1u);
    if (i % 64u == 0u) {
        let grow = msDispatchGrow(i / 64u, i / 64u + 1u);
        atomicAdd(&msList.head.groups, grow.x);
        atomicAdd(&msList.head.y, grow.y);
    }
    return i;
}

// List a pixel for the extra pass with its shared-light sum and blend weight (`msStash`).
fn msListPixel(p: vec2<i32>, pixel: u32, n: i32, word: u32, stash: vec4<f32>) {
    let i = msReservePixel();
    var entry = u32(p.x) | (u32(p.y) << 16u);
    if (n == 8) { entry = pixel | ((word >> 11u) << 28u); }
    msList.px[i] = entry;
    let at = msStashAt(arrayLength(&msList.px)) + 2u * i;
    msList.px[at] = pack2x16float(stash.xy);
    msList.px[at + 1u] = pack2x16float(stash.zw);
}

// ONE-LIGHT-3: the pixels `shade` marked (`MS_MARK`), each lit once (`msAnchor`'s texel)
// over every texel its samples met, each texel keeping its own material, normal, edge bands
// and coverage. Under 0.8 px that is the pixel's colour, written here with the pick's surface
// and the reuse key (`shade` wrote the depth); nearby such pixels then share a
// pigment-corrected exchange across shadow edges in `shadeMix`, from the inputs left in
// `msMix`. In the 0.8-1 px blend it is left beside the pixel's list entry for `extra` to
// blend with the pixel's texels lit exactly.
@compute @workgroup_size(8, 8)
fn shadeOne(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    rcSetup();
    let size = rcSize();
    let p = vec2<i32>(gid.xy);
    let inside = gid.x < size.x && gid.y < size.y;
    let pixel = gid.y * size.x + gid.x;
    var mark = 0u;
    if (inside) { mark = msKeys[pixel].y; }
    let live = (mark & MS_MARK) == MS_MARK;
    let d = msPixelRay(p);
    var g: MsGroups;
    var footprint = 0.0;
    var hb: MsHit;
    var anchor: MsAnchor;
    if (live) {
        g = msGroups(p);
        footprint = msFootprint(&g);
        hb = msDecode(g.vis[max(g.best, 0)]);
        anchor = msAnchor(&g, p);
    }
    // The same decision as `shade`'s, on the same samples.
    let weight = smoothstep(0.0, 1.0, footprint);
    let relax = live && weight == 1.0;
    let band = live && !relax;
    RC_DEPTH = msDepth(hb.p);
    RC_SUN = -1.0;
    var one: MsOne;
    // The light at the anchor texel, made once for every pixel of the group whose anchor it
    // is (a face, or a texel near a pixel's size, spans several pixels): the group's distinct
    // anchors are numbered, then lit a thread each, so a warp traces as many rays as there
    // are distinct anchors rather than one a pixel. The light depends on the anchor alone.
    var me = vec4(0);
    if (live) { me = vec4(anchor.c, (msFaceOf(anchor.n) + 1) | (anchor.du << 3u) | (anchor.dv << 8u)); }
    if (lane == 0u) { atomicStore(&msLightCount, 0u); }
    msAnchors[lane] = me;
    workgroupBarrier();
    var leader = lane;
    if (live) {
        for (var j = 0u; j < lane; j++) {
            if (all(msAnchors[j] == me)) { leader = j; break; }
        }
        if (leader == lane) {
            let slot = atomicAdd(&msLightCount, 1u);
            msLightOf[lane] = slot;
            msLights[slot] = me;
        }
    }
    workgroupBarrier();
    if (lane < atomicLoad(&msLightCount)) {
        let a = msLights[lane];
        let c = a.xyz;
        let n = msNormalOf((a.w & 7) - 1);
        // Anchor the ray in the world. Subpixel motion within this texel cannot move a
        // shadow query from one side of an occluder to the other.
        let o = c + n;
        let t = msTerms(c, n, rcFrameAt(c, n, (a.w >> 3u) & 31, a.w >> 8u), canopyAt(o.x, o.z, c.y));
        msLightTerms[lane] = vec4(t.ambient, t.sun, t.local.xy);
        msLightBlue[lane] = t.local.z;
    }
    workgroupBarrier();
    var oneT: MsTerms;
    if (live) {
        let slot = msLightOf[leader];
        let t = msLightTerms[slot];
        oneT = MsTerms(t.x, t.y, vec3(t.zw, msLightBlue[slot]));
    }
    one.cell = anchor.c;
    one.sun = oneT.sun;
    // One incident light, separated into its direct and ambient components. The
    // sample's normal chooses the Lambert tint and whether it faces the direct light.
    let ambientL = ladderLight(oneT.ambient, 0.0, oneT.local);
    let directL = ladderLight(oneT.ambient, oneT.sun, oneT.local);
    let up = vec3(0, 1, 0);
    for (var i = 0; i < select(0, g.known, live); i++) {
        let t = msDecode(g.vis[i]);
        let v = at(t.c.x, t.c.y, t.c.z);
        let f = rcFrame(t.c, t.n, t.p);
        let openUp = !rcSolid(t.c + up);
        let body = rcFaceMaterial(t.c, t.n, v, f, openUp);
        let front = t.c + t.n;
        let edged = t.n.y == 0 && EDGE_MODE != 0u && openUp;
        let riser = edged && rcInZ(front.z) && !rcSolid(front) && rcSolid(front - up);
        let ndl = max(dot(vec3<f32>(t.n), u.sunK.xyz), 0.0);
        var gain = vec3(0.0);
        var mat = body;
        var lit = body;
        if (LIT && realOn()) {
            // REAL-LIGHT: the light is affine in the sun's share (`realLight`), so the
            // sample's own N·L takes it from the anchor's unlit to its fully lit light.
            gain = mix(ambientL, directL, ndl);
            mat = body * gain;
            if (edged) { lit = body * mix(ambientL, directL, max(u.sunK.y, 0.0)); }
        } else if (LIT) {
            let tint = clamp(u.sunK.w * oneT.sun * ndl, 0.0, 1.0);
            gain = select(ambientL, directL, ndl > 0.0) * (1.0 - tint);
            mat = body * gain + u.sunLean.rgb * tint;
            if (edged) { lit = mix(body * directL, u.sunLean.rgb, clamp(u.sunK.w * oneT.sun * u.sunK.y, 0.0, 1.0)); }
        } else if (t.n.y > 0 || edged) {
            lit = blockLit(body, roofShade(roofGap(t.c.x, t.c.y, t.c.z)));
            if (t.n.y > 0) { mat = lit; }
        }
        let sh = rcFaceColour(t.c, t.n, f, d, body, mat, lit, riser, edged && !riser && f.dv == 0);
        let count = f32(g.count[i]);
        one.sum += sh.rgb * count;
        one.pigment += body * count;
        one.gain += gain * count;
        if (i == g.best) { one.centre = sh; }
    }
    one.gain /= f32(max(g.n, 1));
    // The exchange's inputs (`msMix`), for every pixel of the picture (class 0: none), so
    // nothing of an earlier frame is read.
    if (inside) {
        let valid = LIT && relax && g.sky == 0;
        var word = 0u;
        if (valid) {
            let c = bitcast<vec3<u32>>(one.cell) & vec3(1023u);
            word = select(1u, 2u, one.sun >= 0.5) | (c.x << 2u) | (c.y << 12u) | (c.z << 22u);
            let at = MS_MIX_WORDS * pixel;
            msMix[at + 1u] = pack2x16float(one.sum.xy);
            msMix[at + 2u] = pack2x16float(vec2(one.sum.z, smoothstep(1.0, 1.25, footprint)));
            msMix[at + 3u] = pack2x16float(one.pigment.xy);
            msMix[at + 4u] = pack2x16float(vec2(one.pigment.z, one.gain.x));
            msMix[at + 5u] = pack2x16float(one.gain.yz);
            msMix[at + 6u] = pack2x16float(one.centre.rgb.xy);
            msMix[at + 7u] = pack2x16float(vec2(one.centre.rgb.z, 0.0));
        }
        msMix[MS_MIX_WORDS * pixel] = word;
    }
    msTally(MS_N_SHADE_SUNS, RC_SUNS);
    if (band) {
        // The extra pass lights its texels exactly and blends this beside them.
        let m = msKeys[pixel];
        let word = msGroupWord(&g);
        let kind = select(0u, g.keys[max(g.best, 0)].y & MS_MARK, g.best >= 0);
        msKeys[pixel] = vec2(m.x, (m.y & ~MS_MARK) | kind | (word << 21u));
        msListPixel(p, pixel, g.n, word, vec4(one.sum, weight));
        msTally(MS_N_BLEND, 1u);
    }
    if (!relax) { return; }
    var key = vec2(0u, 7u);
    if (g.best >= 0) {
        let v = at(hb.c.x, hb.c.y, hb.c.z);
        key = g.keys[g.best];
        key.y |= (u32(matOf(v)) << 13u) | (one.centre.bands << 15u);
        // A terrain texel sends the bloom no light (`RC_EMIT` 0, as `shade` wrote).
        textureStore(outColour, p, vec4(one.centre.rgb, 1.0));
        textureStore(outSurface, p, vec4(key, bitcast<u32>(msDepth(hb.p)), pack4x8unorm(vec4(rcSrgb(vec3(0.0)), 0.0))));
    }
    // `shade`'s reuse key again: a shared-light centre is never a lender, and never listed.
    msKeys[pixel] = vec2(key.x, key.y | MS_MARK);
    var sum = one.sum;
    if (g.sky > 0) { sum += rcSkyDir(d) * f32(g.sky); }
    let n = f32(max(g.n, 1));
    textureStore(refineOut, p, vec4(sum / n, f32(g.n - g.sky) / n));
}

// ONE-LIGHT-4: the shadow-edge exchange, after `shadeOne` over the whole picture: a pixel
// under one light (no sky) whose neighbour (any of the eight on the picture) is also under
// one light, on the other side of a shadow edge (the other sun class) and anchored within
// two cells, takes a share of the difference of their light: the radiance difference less
// the pigment difference under the two pixels' mean gain (texture coverage on an evenly lit
// plane stays exact), weighted by the smaller of their amounts over 9 (shared alike, so the
// pair's total linear colour is kept). Only the pixels it changes are written again. A
// diffuse footprint filter; every neighbour is read whatever 8 x 8 group it fell in.
@compute @workgroup_size(8, 8)
fn shadeMix(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let pixel = gid.y * size.x + gid.x;
    let at = MS_MIX_WORDS * pixel;
    let me = msMix[at];
    let amount = unpack2x16float(msMix[at + 2u]).y;
    if ((me & 3u) == 0u || amount <= 0.0) { return; }
    let p = vec2<i32>(gid.xy);
    let centre = vec3(unpack2x16float(msMix[at + 1u]), unpack2x16float(msMix[at + 2u]).x);
    let pigment = vec3(unpack2x16float(msMix[at + 3u]), unpack2x16float(msMix[at + 4u]).x);
    let gain = vec3(unpack2x16float(msMix[at + 4u]).y, unpack2x16float(msMix[at + 5u]));
    var sum = centre;
    var changed = false;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = p + vec2(i, j);
            if ((i == 0 && j == 0) || any(q < vec2(0)) || any(q >= vec2<i32>(size))) { continue; }
            let qt = MS_MIX_WORDS * (u32(q.y) * size.x + u32(q.x));
            let other = msMix[qt];
            if ((other & 3u) == 0u || (other & 3u) == (me & 3u) || !msMixNear(other, me)) { continue; }
            let b = unpack2x16float(msMix[qt + 2u]);
            let radiance = vec3(unpack2x16float(msMix[qt + 1u]), b.x);
            let otherPigment = vec3(unpack2x16float(msMix[qt + 3u]), unpack2x16float(msMix[qt + 4u]).x);
            let otherGain = vec3(unpack2x16float(msMix[qt + 4u]).y, unpack2x16float(msMix[qt + 5u]));
            let w = min(amount, b.y) / 9.0;
            sum += w * (radiance - centre - (otherPigment - pigment) * (otherGain + gain) * 0.5);
            changed = true;
        }
    }
    if (!changed) { return; }
    msTally(MS_N_MIXED, 1u);
    let n = f32(max(i32(textureNumSamples(visTex)), 1));
    let main = vec3(unpack2x16float(msMix[at + 6u]), unpack2x16float(msMix[at + 7u]).x);
    textureStore(outColour, p, vec4(max(main + (sum - centre) / n, vec3(0.0)), 1.0));
    textureStore(refineOut, p, vec4(max(sum, vec3(0.0)) / n, 1.0));
}

// The neighbour (in `extra`'s order) whose main texel is `want`, or (-1, -1).
fn msNeighbour(p: vec2<i32>, size: vec2<i32>, want: vec2<u32>) -> vec2<i32> {
    // SHADER-3070: no return inside the loops (`rtx3070_rules.rs`): the first match ends both.
    var found = vec2(-1);
    for (var j = -1; j <= 1; j++) {
        for (var k = -1; k <= 1; k++) {
            let q = clamp(p + vec2(k, j), vec2(0), size - 1);
            let m = msKeys[q.y * size.x + q.x];
            if (m.x == want.x && (m.y & KEY_TEXEL) == want.y) { found = q; break; }
        }
        if (found.x >= 0) { break; }
    }
    return found;
}

// RC-LOD: the far-zoom cap on the extra pass (`mesh_core::ShadeCap`). `x`: the most distinct
// texels a pixel shades (its main texel among them; 0: no cap); `y`: the cap holds where a face
// texel spans fewer pixels than this at the main texel's depth. A capped pixel's other texels
// take the colour of the nearest texel shaded or reused on the same face plane; where none is,
// they are shaded (`z` 0) or take the nearest coloured texel of any face (`z` 1); `w` bit 0
// (LOD-EDGES): only a texel of their own class (`msClass`), else they are shaded.
struct MsCapParams { cap: vec4<f32>, band: vec4<f32> }
var<immediate> msCap: MsCapParams;
// `msCap.cap.w`'s bits (`ShadeCap::immediates`): borrow by class (LOD-EDGES); FIX-R4's debug
// switch, the full shade casting a probed texel's sun again (`MeshCore::set_recast_probes`).
const MS_CAP_CLASSES = 1u;
const MS_CAP_RECAST = 2u;
override MS_GROUP_ORACLE = false; // enabled only in the software-shade test pipeline
const MS_CAP_REGROUP = 4u; // test oracle: group by sample keys again in both consumers
// ONE-LIGHT-4: a relaxed pixel takes the light of the texel under its centre, not its face's
// central texel (`[light] one_light_anchor`, `msAnchor`).
const MS_CAP_TEXEL_ANCHOR = 8u;

// How many pixels a face texel spans at view depth `depth`: the texel's size over a pixel's
// footprint there (the ray step a pixel down, plus the fan a pixel down times the depth).
fn msTexelPx(depth: f32) -> f32 {
    let foot = length(cam.originY.xyz) + length(cam.dirY.xyz) * depth / max(abs(dot(cam.dir.xyz, cam.fwd.xyz)), 1e-6);
    return 1.0 / (f32(S) * max(foot, 1e-9));
}

// LOD-EDGES: a texel's class under the cap: material,
// today's edge bands (`Shade.bands`: 1 rim, 2 side bevel, 4 riser, 8 contour, 16 drop) and
// whether the sun reached it. A capped sample borrows only a texel of its own class, so far
// zoom neither thins nor smears an edge line or a shadow's edge.
const MS_SUN_CLASS = 2048u;

fn msSunBit(sun: f32) -> u32 { return select(0u, 1u, sun >= 0.5); }

fn msClass(m: i32, bands: u32, sun: u32) -> u32 { return u32(m) | (bands << 2u) | (sun << 11u); }

// MESH-GLYPHS: a stamped plant or animal texel is a class of its own (with the sun bit): its
// surface key holds no material, and `msShade` gives it no edge bands.
const MS_STAMPED_CLASS = 4096u;

fn msMainClass(key: u32) -> u32 {
    let stamped = ((key >> 11u) & 3u) == KIND_STAMPED;
    return ((key >> 13u) & 127u) | (((key >> 20u) & 1u) << 11u) | select(0u, MS_STAMPED_CLASS, stamped);
}

// A texel's class but its sun bit: `bands` its shade's (`Shade.bands`) or `msBands`'.
fn msClassOf(h: MsHit, v: vec4<u32>, bands: u32) -> u32 {
    if (h.kind != KIND_TERRAIN) { return MS_STAMPED_CLASS; }
    return msClass(matOf(v), bands, 0u);
}

// The bands `rcSolidFace` gives this texel, from the geometry alone, without shading it.
// Keep in step with `rcSolidFace`'s band rules.
fn msBands(c: vec3<i32>, n: vec3<i32>, f: RcFace, d: vec3<f32>) -> u32 {
    if (EDGE_MODE == 0u || n.y < 0) { return 0u; }
    let up = vec3(0, 1, 0);
    let openUp = !rcSolid(c + up);
    var b = 0u;
    if (n.y == 0) {
        var wSide = 0.0;
        if (f.du == 0 && !rcSolid(c - f.U)) { wSide = max(wSide, rcEdgeW(-f.U, d)); }
        if (f.du == S - 1 && !rcSolid(c + f.U)) { wSide = max(wSide, rcEdgeW(f.U, d)); }
        if (wSide > 0.0) { b |= 2u; }
        let o = c + n;
        if (openUp && rcInZ(o.z) && !rcSolid(o) && rcSolid(o - up)) { return b | 4u; }
        if (f.dv == 0 && openUp) { b |= 1u; }
        return b;
    }
    var kc = 0.0;
    var kd = 0.0;
    for (var e = 0; e < 4; e++) {
        var t = vec3(0, 0, 0);
        var inBand = false;
        if (e == 0) { t = -f.U; inBand = f.du == 0; }
        else if (e == 1) { t = f.U; inBand = f.du == S - 1; }
        else if (e == 2) { t = f.V; inBand = f.dv == 0; }
        else { t = -f.V; inBand = f.dv == S - 1; }
        if (!inBand) { continue; }
        let nb = c + t;
        if (rcSolid(nb) && !rcSolid(nb + up)) { continue; }
        if (RISE > 2) { kc = max(kc, rcHiddenW(t, d)); }
        if (!rcSolid(nb) && !rcSolid(nb - up)) { kd = max(kd, rcEdgeW(t, d)); }
    }
    if (kc > 0.0) { b |= 8u; }
    if (kd > 0.0) { b |= 16u; }
    return b;
}

// Whether `rcLit` casts a sun ray for this texel's own face (lit, and turned to a sun above
// the horizon).
fn msSunCast(h: MsHit) -> bool {
    return LIT && max(dot(vec3<f32>(h.n), u.sunK.xyz), 0.0) > 0.0 && u.sunK.y > 0.0;
}

// The sun `rcLit` gives this texel (its own march; -1 unlit, as `RC_SUN` is left).
fn msSun(h: MsHit, f: RcFace) -> f32 {
    var sun = select(-1.0, 0.0, LIT);
    if (msSunCast(h)) { sun = rcSun(f.pc, h.c + h.n); }
    return sun;
}

// The listed pixels: their other texels, each taken from a neighbour whose main texel it is
// (as the core's refine pass reuses its neighbours' centre rays) or else shaded, and the
// final colour their coverage-weighted mean. Under the cap (RC-LOD), texels are shaded in
// order of coverage until the pixel has shaded `msCap.cap.x`, and the rest take the nearest
// coloured texel of their class (LOD-EDGES: material, edge bands, sun) on their face plane,
// or are shaded where none is.
@compute @workgroup_size(64)
fn extra(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let li = msListIndex(gid);
    if (li >= refineList.args.w) { return; }
    if (MS_COMPACT_VINES) {
        if (RC_COUNT_SHADE_READS && li == 0u) {
            msTally(MS_N_VINE_LIST_LENGTH, refineList.args.w);
            msTally(MS_N_VINE_DISPATCHES, 1u);
        }
        let pixel = refineList.px[2u * li];
        let width = rcSize().x;
        let p = vec2<i32>(vec2(pixel % width, pixel / width));
        let depth = bitcast<f32>(refineList.px[2u * li + 1u]);
        let blocker = rcBehindVine(vec2<f32>(p) + 0.5);
        textureStore(outDepth, p, vec4(depth, blocker, 0.0, 0.0));
        msTally(MS_N_VINE_WALKS, 1u);
        if (RC_COUNT_SHADE_READS) {
            msTally(MS_N_VINE_STEPS, RC_STEPS);
            msTally(MS_N_WALK_READS, RC_WALK_READS);
        }
        return;
    }
    let packed = refineList.px[li];
    let p = msListedPixel(packed, rcSize().x);
    let size = vec2<i32>(rcSize());
    let d = msPixelRay(p);
    let main = msKeys[p.y * size.x + p.x].y;
    var g = msListedGroups(p, packed, main);
    var col: array<vec3<f32>, MS_MAX>;
    var have: array<bool, MS_MAX>;
    var cls: array<u32, MS_MAX>;
    var lent = 0u;             // WATER-FAR: the texels the cap borrowed a colour for
    // FAR-512's counters (`msTally`).
    var nReused = 0u;
    var nBorrowed = 0u;
    var nFallback = 0u;
    var nShaded = 0u;
    var nProbes = 0u;
    var nLost = 0u;
    for (var i = 0; i < g.known; i++) {
        have[i] = i == g.best;
        if (have[i]) {
            col[i] = textureLoad(centreColour, p, 0).rgb;
            cls[i] = msMainClass(main);
        } else {
            let q = msNeighbour(p, size, g.keys[i]);
            if (q.x >= 0) {
                col[i] = textureLoad(centreColour, q, 0).rgb;
                cls[i] = msMainClass(msKeys[q.y * size.x + q.x].y);
                have[i] = true;
                nReused += 1u;
            }
        }
    }
    // FAR-512: the colours `extraJob` shaded for this pixel's texels within the cap.
    var jobs = 0u;
    if (msCap.band.w != 0.0) { jobs = msJobBase[li]; }
    var nextJob = 0u;
    let cap = i32(msCap.cap.x);
    var capped = false;
    if (cap > 0 && g.best >= 0) {
        capped = msTexelPx(msDepth(msDecode(g.vis[g.best]).p)) < msCap.cap.y;
    }
    var shaded = select(0, 1, g.best >= 0);
    for (var r = 0; r < g.known; r++) {
        // The uncoloured texel with the most samples.
        var j = -1;
        for (var i = 0; i < g.known; i++) {
            if (!have[i] && (j < 0 || g.count[i] > g.count[j])) { j = i; }
        }
        if (j < 0) { break; }
        let past = capped && shaded >= cap;
        var probeRay = false;
        if (!past && jobs != 0u) {
            let o = msJobs.job[jobs - 1u + nextJob];
            nextJob += 1u;
            col[j] = bitcast<vec3<f32>>(o.xyz);
            cls[j] = o.w;
            have[j] = true;
            shaded++;
            continue;
        }
        let h = msDecode(g.vis[j]);
        let f = rcFrame(h.c, h.n, h.p);
        let v = at(h.c.x, h.c.y, h.c.z);
        if (past) {
            // The nearest coloured texel of the same class on the same face plane (LOD-EDGES:
            // the sun's march only once a texel of its material and bands is there).
            let a = select(select(2, 1, h.n.y != 0), 0, h.n.x != 0);
            let classes = (u32(msCap.cap.w) & MS_CAP_CLASSES) != 0u;
            var want = 0u;
            if (classes) {
                var bands = 0u;
                if (h.kind == KIND_TERRAIN) { bands = msBands(h.c, h.n, f, d); }
                want = msClassOf(h, v, bands);
            }
            var sunKnown = false;
            var probed = -1.0;
            var near = -1;
            var best = 3.0e38;
            for (var i = 0; i < g.known; i++) {
                if (!have[i]) { continue; }
                if (classes && ((cls[i] ^ want) & ~MS_SUN_CLASS) != 0u) { continue; }
                if (classes && !sunKnown) {
                    probed = msSun(h, f);
                    want |= msSunBit(probed) << 11u;
                    sunKnown = true;
                    nProbes += 1u;
                }
                if (classes && cls[i] != want) { continue; }
                let o = msDecode(g.vis[i]);
                let other = any(o.n != h.n) || abs(o.p[a] - h.p[a]) > 1e-3;
                if (other && msCap.cap.z == 0.0) { continue; }
                let e = o.p - h.p;
                // Another face's texel only where none on this face is (`z` set): far behind.
                let dd = dot(e, e) + select(0.0, 1e30, other);
                if (dd < best) { best = dd; near = i; }
            }
            if (near >= 0) {
                col[j] = col[near];
                cls[j] = cls[near];
                have[j] = true;
                lent |= 1u << u32(j);
                nBorrowed += 1u;
                continue;
            }
            nFallback += 1u;
            // FIX-R4: the full shade takes the ray the probe cast (`rcGiveSun`; the same
            // point and cell `rcLit` asks for this texel's own face), unless the debug switch
            // casts it again (`MeshCore::set_recast_probes`).
            probeRay = sunKnown && msSunCast(h);
            if (probeRay && (u32(msCap.cap.w) & MS_CAP_RECAST) == 0u) { rcGiveSun(f.pc, h.c + h.n, probed); }
        }
        nShaded += 1u;
        RC_DEPTH = msDepth(h.p);
        RC_SUN = -1.0;
        let taken = RC_SUNS_TAKEN;
        let sh = msShade(h, v, f, d);
        // A probe's ray the full shade did not take is lost (cast again, or not asked).
        nLost += select(0u, 1u, probeRay && RC_SUNS_TAKEN == taken);
        RC_GIVEN = false;
        col[j] = sh.rgb;
        cls[j] = msClassOf(h, v, sh.bands) | (msSunBit(RC_SUN) << 11u);
        have[j] = true;
        shaded++;
    }
    var sum = vec3(0.0);
    for (var i = 0; i < g.known; i++) {
        sum += col[i] * f32(g.count[i]);
    }
    // ONE-LIGHT-3: a blend pixel's shared-light colour, made in `shadeOne`.
    let at = msStashAt(arrayLength(&refineList.px)) + 2u * li;
    let stash = vec4(unpack2x16float(refineList.px[at]), unpack2x16float(refineList.px[at + 1u]));
    if (stash.w > 0.0) { sum = mix(sum, stash.xyz, stash.w); }
    if (g.sky > 0) {
        sum += rcSkyDir(d) * f32(g.sky);
    }
    let n = f32(max(g.n, 1));
    textureStore(refineOut, p, vec4(sum / n, f32(g.n - g.sky) / n));
    if (cam.opts2.x != 0u && (cam.opts2.w & MS_FLOORS_ON) != 0u) { msLendFloors(li, p, size, g, col, lent); }
    if (msCount.on != 0u) {
        var stampedOther = 0u;
        for (var i = 0; i < g.known; i++) {
            if (i != g.best && ((g.keys[i].y >> 11u) & 3u) == KIND_STAMPED) { stampedOther += 1u; }
        }
        msTally(MS_N_OTHER, u32(g.known - select(0, 1, g.best >= 0)));
        msTally(MS_N_OTHER_STAMPED, stampedOther);
        msTally(MS_N_REUSED, nReused);
        msTally(MS_N_CAPPED_PX, select(0u, 1u, capped));
        msTally(MS_N_BORROWED, nBorrowed);
        msTally(MS_N_FALLBACK, nFallback);
        msTally(MS_N_SHADED, nShaded);
        msTally(MS_N_PROBES, nProbes);
        msTally(MS_N_PROBES_LOST, nLost);
        msTally(MS_N_PROBES_REUSED, RC_SUNS_TAKEN);
        msTally(MS_N_EXTRA_SUNS, RC_SUNS);
    }
}

// WATER-FAR: the listed pixel's samples' colours for the water's floors (`msFloors`), where
// any of its texels lies under water; its entry is its place `li` in the list (WATER-FAR-2).
// WATER-FAR-3: the counters' ask is every such pixel's samples, room or not; where the list's
// pixels' samples would not all fit (a device whose storage binding is smaller than the
// room `floor_bytes` wants), no pixel lends this frame, so which pixels lend never follows
// the list's order (the threads' atomicAdd order: a still view would shimmer).
fn msLendFloors(li: u32, p: vec2<i32>, size: vec2<i32>, g: MsGroups, col: array<vec3<f32>, MS_MAX>, lent: u32) {
    // Screen water has a one-entry placeholder and never borrows these colours.
    if (arrayLength(&msFloorAt) < u32(size.x) * u32(size.y)) { return; }
    let px = u32(p.y) * u32(size.x) + u32(p.x);
    var wet = false;
    for (var i = 0; i < g.known; i++) {
        let h = msDecode(g.vis[i]);
        let o = h.c + h.n;
        wet = wet || (rcShown(o) && terrainAt(o.x, o.y, o.z).g != 0u);
    }
    var e = 0u;
    let n = u32(g.n);
    let b = li * n;
    if (wet && msCount.on != 0u) { atomicAdd(&msFloors.head.count, n); }
    if (wet && refineList.args.w * n <= arrayLength(&msFloors.col)) {
        for (var s = 0; s < g.n; s++) {
            let i = g.sampleOf[s];
            var w = vec4(0u);
            if (i >= 0) {
                w = vec4(bitcast<vec3<u32>>(col[i]), select(1u, 2u, (lent & (1u << u32(i))) != 0u));
            }
            msFloors.col[b + u32(s)] = w;
        }
        e = b + 1u;
    }
    msFloorAt[px] = e;
}

// FAR-512: `extra`'s loop up to the cap, its shades listed as jobs instead of made.
@compute @workgroup_size(64)
fn extraPlan(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let li = msListIndex(gid);
    if (li >= refineList.args.w) { return; }
    let packed = refineList.px[li];
    let p = msListedPixel(packed, rcSize().x);
    let size = vec2<i32>(rcSize());
    let main = msKeys[p.y * size.x + p.x].y;
    let g = msListedGroups(p, packed, main);
    var have: array<bool, MS_MAX>;
    for (var i = 0; i < g.known; i++) {
        have[i] = i == g.best || msNeighbour(p, size, g.keys[i]).x >= 0;
    }
    let cap = i32(msCap.cap.x);
    var capped = false;
    if (cap > 0 && g.best >= 0) {
        capped = msTexelPx(msDepth(msDecode(g.vis[g.best]).p)) < msCap.cap.y;
    }
    var shaded = select(0, 1, g.best >= 0);
    var firsts: array<u32, MS_MAX>;
    var k = 0u;
    for (var r = 0; r < g.known; r++) {
        var j = -1;
        for (var i = 0; i < g.known; i++) {
            if (!have[i] && (j < 0 || g.count[i] > g.count[j])) { j = i; }
        }
        if (j < 0 || (capped && shaded >= cap)) { break; }
        firsts[k] = u32(g.first[j]);
        k++;
        have[j] = true;
        shaded++;
    }
    var base = 0u;
    if (k > 0u) {
        let b = atomicAdd(&msJobs.head.count, k);
        let room = arrayLength(&msJobs.job);
        let grow = msDispatchGrow((min(b, room) + 63u) / 64u, (min(b + k, room) + 63u) / 64u);
        if (grow.x > 0u) { atomicAdd(&msJobs.head.groups, grow.x); }
        if (grow.y > 0u) { atomicAdd(&msJobs.head.y, grow.y); }
        if (b + k <= room) {
            for (var q = 0u; q < k; q++) {
                msJobs.job[b + q].x = (li << 3u) | firsts[q];
            }
            base = b + 1u;
        } else {
            // Leave no stale jobs for the last, partially reserved pixel.
            for (var i = b; i < room; i++) { msJobs.job[i].x = MS_JOB_HOLE; }
        }
    }
    msJobBase[li] = base;
}

// FAR-512: one listed texel shaded, as `extra`'s loop shades it.
@compute @workgroup_size(64)
fn extraJob(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let li = msListIndex(gid);
    if (li >= min(atomicLoad(&msJobs.head.count), arrayLength(&msJobs.job))) { return; }
    let job = msJobs.job[li].x;
    if (job == MS_JOB_HOLE) { return; }
    let packed = refineList.px[job >> 3u];
    let p = msListedPixel(packed, rcSize().x);
    let d = msPixelRay(p);
    let h = msDecode(textureLoad(visTex, p, i32(job & 7u)));
    let f = rcFrame(h.c, h.n, h.p);
    let v = at(h.c.x, h.c.y, h.c.z);
    RC_DEPTH = msDepth(h.p);
    RC_SUN = -1.0;
    let sh = msShade(h, v, f, d);
    msJobs.job[li] = vec4(bitcast<vec3<u32>>(sh.rgb), msClassOf(h, v, sh.bands) | (msSunBit(RC_SUN) << 11u));
    if (msCount.on != 0u) {
        msTally(MS_N_JOBS, 1u);
        msTally(MS_N_SHADED, 1u);
        msTally(MS_N_EXTRA_SUNS, RC_SUNS);
    }
}

// The motion output: where the centre texel was last frame, from the view depth along the
// pixel's centre ray (within a sample's offset of the texel's own point).
@group(2) @binding(9) var depthIn: texture_2d<f32>;

@compute @workgroup_size(8, 8)
fn motion(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = rcSize();
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let p = vec2<i32>(gid.xy);
    let px = vec2<f32>(gid.xy) + 0.5;
    let o = cam.origin.xyz + px.x * cam.originX.xyz + px.y * cam.originY.xyz;
    let d = normalize(cam.dir.xyz + px.x * cam.dirX.xyz + px.y * cam.dirY.xyz);
    let depth = textureLoad(depthIn, p, 0).r;
    var prev: vec4<f32>;
    if (depth < SKY_DEPTH * 0.5) {
        // HORIZON: the point drawn here, as last frame's bend drew it.
        var w = o + d * (depth / max(dot(d, cam.fwd.xyz), 1e-6));
        w.y += rcBendDrop(cam.bend, w) - rcBendDrop(cam.bendPrev, w);
        prev = cam.prevVP * vec4(w, 1.0);
    } else {
        prev = cam.prevVP * vec4(d, 0.0);
    }
    var m = vec2(0.0);
    if (abs(prev.w) > 1e-6) {
        let ndc = prev.xy / prev.w;
        let was = vec2((ndc.x * 0.5 + 0.5) * f32(size.x), (0.5 - ndc.y * 0.5) * f32(size.y));
        m = was - px;
    }
    textureStore(outMotion, p, vec4(m, 0.0, 0.0));
}
