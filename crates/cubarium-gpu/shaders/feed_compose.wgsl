// RF-WORLD: the compose and the rolling scrub (render-feed plan §4.2, §4.3, §4.5, §5.3).
// `world_feed/compose.rs` is the host.
//
// Hosted volume texels use the terrain and mark lanes. Stamped tools also supply life bins,
// brick by brick (8³ cells, `brick_of` order). One workgroup of 256 takes one brick, each
// invocation two cells (`c` and `c + 256`, cell order `lx + 8·ly + 64·lz`).
//
// A frame: `gather_first` takes the dirty bricks a lane record touched (the second dirty
// set), `gather_rest` the other dirty bricks, together at most `budget`; the bricks taken
// leave the dirty sets and are listed in `work`. `args` writes the compose's indirect
// grid. `compose` writes the listed bricks. `scrub` recomposes `scrub_count` bricks from
// `scrub_first` against the volume and marks a brick that differs dirty.
//
// `work`: [0] bricks seen by the gathers, [1] composed, [2] deferred (still dirty),
// [3] scrub texels fixed, [4] scrub bricks fixed (both running totals), [8..] the list.

struct Params {
    w: u32,
    h: u32,
    d: u32,
    bw: u32,
    bh: u32,
    bd: u32,
    bricks: u32,
    // Words of one dirty set; the lane-first set follows the first in `dirty`.
    dirty_words: u32,
    budget: u32,
    // 1: the canopy plane is bound and lit.
    canopy_on: u32,
    scrub_first: u32,
    scrub_count: u32,
    terrain_only: u32,
    _p1: u32,
    _p2: u32,
    _p3: u32,
}

@group(0) @binding(0) var<uniform> P: Params;
// Per `Material` code: r | a << 8 | porous << 16, four a vector.
@group(0) @binding(1) var<uniform> materials: array<vec4<u32>, 64>;
@group(0) @binding(2) var<storage, read> terrain: array<u32>;
@group(0) @binding(3) var<storage, read> marks: array<u32>;
@group(0) @binding(4) var<storage, read_write> dirty: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read> bin_offsets: array<u32>;
@group(0) @binding(6) var<storage, read> bin_cells: array<vec4<u32>>;
@group(0) @binding(7) var<storage, read_write> work: array<atomic<u32>>;
@group(0) @binding(8) var canopy: texture_2d<u32>;

@group(1) @binding(0) var vol_out: texture_storage_3d<rgba8uint, write>;
@group(1) @binding(1) var vol_in: texture_3d<u32>;
@group(1) @binding(2) var<storage, read_write> args: array<u32>;

const GROUP: u32 = 256u;
const HEADER: u32 = 8u;
const NONE: u32 = 0xFFFFFFFFu;

const PRESENT: u32 = 1u << 24u;
const OVER_PLANTS: u32 = 1u << 25u;
const B_FROM_CANOPY: u32 = 1u << 26u;
// §5.3 priorities.
const PRI_LEAVING: u32 = 2u;

fn flat(gid: vec3<u32>, groups: vec3<u32>) -> u32 {
    return gid.y * groups.x * GROUP + gid.x;
}

// ---------------------------------------------------------------------------------------
// Gather

fn gather(word: u32, first: bool) {
    if (word >= P.dirty_words) {
        return;
    }
    var bits: u32;
    if (first) {
        bits = atomicLoad(&dirty[P.dirty_words + word]);
    } else {
        bits = atomicLoad(&dirty[word]) & ~atomicLoad(&dirty[P.dirty_words + word]);
    }
    // Bits past the last brick are never bricks.
    let past = P.bricks - min(P.bricks, word * 32u);
    if (past < 32u) {
        bits = bits & ((1u << past) - 1u);
    }
    if (bits == 0u) {
        return;
    }
    let n = countOneBits(bits);
    let base = atomicAdd(&work[0], n);
    if (base >= P.budget) {
        return;
    }
    let take = min(n, P.budget - base);
    var rest = bits;
    var taken = 0u;
    for (var k = 0u; k < take; k++) {
        let b = firstTrailingBit(rest);
        rest = rest & (rest - 1u);
        taken = taken | (1u << b);
        atomicStore(&work[HEADER + base + k], word * 32u + b);
    }
    atomicAnd(&dirty[word], ~taken);
    if (first) {
        atomicAnd(&dirty[P.dirty_words + word], ~taken);
    }
}

@compute @workgroup_size(256)
fn gather_first(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    gather(flat(gid, groups), true);
}

@compute @workgroup_size(256)
fn gather_rest(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    gather(flat(gid, groups), false);
}

// The compose's grid and the frame's counts.
@compute @workgroup_size(1)
fn grid() {
    let seen = atomicLoad(&work[0]);
    let n = min(seen, P.budget);
    args[0] = n;
    args[1] = 1u;
    args[2] = 1u;
    atomicStore(&work[1], n);
    atomicStore(&work[2], seen - n);
}

// ---------------------------------------------------------------------------------------
// The texels of one brick

var<workgroup> best: array<atomic<u32>, 512>;
var<workgroup> pick: array<atomic<u32>, 512>;
var<workgroup> order: array<atomic<u32>, 512>;
// Bit 0: the cell is in the world and air. Bit 1: a leaving plant cell may take it.
var<workgroup> open: array<u32, 512>;
var<workgroup> differing: atomic<u32>;
var<workgroup> skip: u32;

struct Cell {
    xyz: vec3<u32>,
    inside: bool,
    terrain: u32,
    mark: u32,
}

fn cell_of(brick: u32, c: u32) -> Cell {
    let bx = brick % P.bw;
    let by = (brick / P.bw) % P.bh;
    let bz = brick / (P.bw * P.bh);
    let xyz = vec3(bx * 8u + (c & 7u), by * 8u + ((c >> 3u) & 7u), bz * 8u + (c >> 6u));
    var out: Cell;
    out.xyz = xyz;
    out.inside = xyz.x < P.w && xyz.y < P.h && xyz.z < P.d;
    out.terrain = 0u;
    out.mark = 0u;
    if (out.inside) {
        let i = (xyz.z * P.h + xyz.y) * P.w + xyz.x;
        let stride = arrayLength(&terrain) / 3u;
        let word = i >> 2u;
        let shift = (i & 3u) * 8u;
        let materialByte = (terrain[word] >> shift) & 255u;
        let waterByte = (terrain[stride + word] >> shift) & 255u;
        let poreByte = (terrain[2u * stride + word] >> shift) & 255u;
        out.terrain = materialByte | (waterByte << 8u) | (poreByte << 16u);
        out.mark = mark_at(xyz, vec2(P.w, P.h));
    }
    return out;
}

fn material(code: u32) -> u32 {
    return materials[code >> 2u][code & 3u];
}

// A present mark with no part is a latticevine cell (`with_vine`: glyph, b and a over air).
fn is_vine(mark: u32) -> bool {
    return (mark & PRESENT) != 0u && (mark & 7u) == 0u;
}

fn open_bits(k: Cell) -> u32 {
    if (!k.inside || (k.terrain & 0xFFu) != 0u) {
        return 0u;
    }
    let dry = ((k.terrain >> 8u) & 0xFFu) == 0u;
    if (dry && !is_vine(k.mark)) {
        return 3u;
    }
    return 1u;
}

// `canopyAt` (world.wgsl) for a cell in the world: what the column's foliage above `y`
// lets through, as the plane holds it.
fn canopy_at(x: u32, z: u32, y: u32) -> f32 {
    let a = textureLoad(canopy, vec2(x, 2u * z), 0);
    if (a.r <= y) { return 1.0; }
    if (a.b <= y) { return f32(a.g) / 255.0; }
    let b = textureLoad(canopy, vec2(x, 2u * z + 1u), 0);
    if (b.r <= y) { return f32(a.a) / 255.0; }
    if (b.b <= y) { return f32(b.g) / 255.0; }
    return f32(b.a) / 255.0;
}

// The plant byte of a cell no stand owns and no crown is (`Canopy::plant_byte`): the column's
// transmission above it in the low nibble.
fn canopy_byte(xyz: vec3<u32>) -> u32 {
    return u32(floor(clamp(canopy_at(xyz.x, xyz.z, xyz.y), 0.0, 1.0) * 15.0 + 0.5));
}

// A bin entry's rank on its voxel, lowest wins: its priority, then a trunk before a crown
// (`Stands::place`: a trunk through another stand's crown is a trunk). Of one rank the highest
// `w` wins (the stand placed later in the stamp's order), then the earliest entry:
// `life_expand.wgsl`'s `claim_voxels` draws the same winner (RF-CLAIM-ORDER).
fn binKey(e: vec4<u32>) -> u32 {
    let crown = select(1u, 0u, (e.y & 7u) == 1u);
    return (((e.x >> 9u) & 7u) << 1u) | crown;
}

// §4.2 step 3, for a cell whose bin winner (or NONE) is known.
fn texel(k: Cell, key: u32, entry: vec4<u32>) -> vec4<u32> {
    let code = k.terrain & 0xFFu;
    let mat = material(code);
    let r = mat & 0xFFu;
    let water = (k.terrain >> 8u) & 0xFFu;
    var pore = 0u;
    if (((mat >> 16u) & 1u) != 0u) {
        pore = (k.terrain >> 16u) & 0xFFu;
    }
    let plain = vec4(r, water, pore, (mat >> 8u) & 0xFFu);
    if (code != 0u) {
        return plain;
    }
    var bin_pri = 8u;
    if (key != NONE) {
        bin_pri = key >> 1u;
    }
    let present = (k.mark & PRESENT) != 0u;
    if (present) {
        var mark_pri = 3u;
        if ((k.mark & OVER_PLANTS) != 0u) {
            mark_pri = 0u;
        }
        // The lane's mark wins a tie with a bin entry.
        if (mark_pri <= bin_pri) {
            var b = (k.mark >> 8u) & 0xFFu;
            if ((k.mark & B_FROM_CANOPY) != 0u && P.canopy_on != 0u) {
                b = canopy_byte(k.xyz);
            }
            return vec4(r | ((k.mark & 0x3Fu) << 2u), water, b, (k.mark >> 16u) & 0xFFu);
        }
    }
    if (key != NONE) {
        // `a`: the role slot the plant bytes pass gave it (`life_colour.wgsl`'s `emissive`).
        return vec4(r | ((entry.y & 0x3Fu) << 2u), water, (entry.y >> 8u) & 0xFFu, (entry.y >> 16u) & 0xFFu);
    }
    return plain;
}

// The two texels invocation `li` owns in `brick`, with their cells. Called by every
// invocation of the group in uniform control flow.
fn brick_texels(brick: u32, li: u32, k0: ptr<function, Cell>, k1: ptr<function, Cell>) -> array<vec4<u32>, 2> {
    *k0 = cell_of(brick, li);
    *k1 = cell_of(brick, li + 256u);
    // The hosted feed owns an independent light atlas. Only the compact-bin
    // tools below request a stamped volume; its old result is also our oracle.
    if (P.terrain_only != 0u) {
        return array(texel(*k0, NONE, vec4(0u)), texel(*k1, NONE, vec4(0u)));
    }
    atomicStore(&best[li], NONE);
    atomicStore(&best[li + 256u], NONE);
    atomicStore(&pick[li], NONE);
    atomicStore(&pick[li + 256u], NONE);
    atomicStore(&order[li], 0u);
    atomicStore(&order[li + 256u], 0u);
    open[li] = open_bits(*k0);
    open[li + 256u] = open_bits(*k1);
    workgroupBarrier();
    let o0 = bin_offsets[brick];
    let o1 = bin_offsets[brick + 1u];
    // The lowest rank per cell, among the entries the cell admits.
    for (var i = o0 + li; i < o1; i += GROUP) {
        let e = bin_cells[i];
        let c = e.x & 511u;
        let pri = (e.x >> 9u) & 7u;
        let o = open[c];
        if ((o & 1u) == 0u || (pri == PRI_LEAVING && (o & 2u) == 0u)) {
            continue;
        }
        atomicMin(&best[c], binKey(e));
    }
    workgroupBarrier();
    // Then the stand placed last among them (`binKey`)...
    for (var i = o0 + li; i < o1; i += GROUP) {
        let e = bin_cells[i];
        let c = e.x & 511u;
        if (binKey(e) == atomicLoad(&best[c])) {
            atomicMax(&order[c], e.w);
        }
    }
    workgroupBarrier();
    // ...and the earliest entry of it.
    for (var i = o0 + li; i < o1; i += GROUP) {
        let e = bin_cells[i];
        let c = e.x & 511u;
        if (binKey(e) == atomicLoad(&best[c]) && e.w == atomicLoad(&order[c])) {
            atomicMin(&pick[c], i - o0);
        }
    }
    workgroupBarrier();
    var out: array<vec4<u32>, 2>;
    for (var j = 0u; j < 2u; j++) {
        let c = li + 256u * j;
        let key = atomicLoad(&best[c]);
        var entry = vec4(0u);
        if (key != NONE) {
            entry = bin_cells[o0 + atomicLoad(&pick[c])];
        }
        if (j == 0u) {
            out[0] = texel(*k0, key, entry);
        } else {
            out[1] = texel(*k1, key, entry);
        }
    }
    return out;
}

@compute @workgroup_size(256)
fn compose(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let brick = atomicLoad(&work[HEADER + wid.x]);
    var k0: Cell;
    var k1: Cell;
    let t = brick_texels(brick, li, &k0, &k1);
    if (k0.inside) {
        textureStore(vol_out, k0.xyz, t[0]);
    }
    if (k1.inside) {
        textureStore(vol_out, k1.xyz, t[1]);
    }
}

@compute @workgroup_size(256)
fn scrub(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let g = wid.y * groups.x + wid.x;
    if (g >= P.scrub_count) {
        return;
    }
    let brick = (P.scrub_first + g) % P.bricks;
    if (li == 0u) {
        // A brick already dirty is composed anyway: nothing to count.
        skip = (atomicLoad(&dirty[brick >> 5u]) >> (brick & 31u)) & 1u;
        atomicStore(&differing, 0u);
    }
    if (workgroupUniformLoad(&skip) != 0u) {
        return;
    }
    var k0: Cell;
    var k1: Cell;
    let t = brick_texels(brick, li, &k0, &k1);
    var n = 0u;
    if (k0.inside && any(textureLoad(vol_in, k0.xyz, 0) != t[0])) {
        n += 1u;
    }
    if (k1.inside && any(textureLoad(vol_in, k1.xyz, 0) != t[1])) {
        n += 1u;
    }
    if (n != 0u) {
        atomicAdd(&differing, n);
    }
    workgroupBarrier();
    if (li == 0u) {
        let fixed = atomicLoad(&differing);
        if (fixed != 0u) {
            atomicOr(&dirty[brick >> 5u], 1u << (brick & 31u));
            atomicAdd(&work[3], fixed);
            atomicAdd(&work[4], 1u);
        }
    }
}
