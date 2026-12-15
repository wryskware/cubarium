// CULL-SIZE: the counted frame's practical cull tests (`render_core/fine/census.rs`).
//
// Composed after `life_cull::cull_source()` (its `cp`, `tips`, `tileDepth`, `fineArena`,
// `fineCopies`, the box functions of `life_fine_cull.wgsl` and its `depth_tiles`), in a module of
// its own: only a counted frame with a census makes its pipelines or runs it. For each census
// row (a camera instance number), what each test would have done against the finished picture:
//
// - the tile test (`fineBoxHidden`'s rule: the box behind the farthest depth of every 8x8 tile
//   it touches, its guards, one instance's budget) with tiles from the terrain alone (today's)
//   and from everything drawn;
// - the box drawn against the finished depth (`census_box_*`): skipped when no pixel of it
//   passes;
// - today's terrain cull (`cull_fine_draws`), run for the count alone (`census_cull`).

// The bits a row gathers.
const CENSUS_BOXED = 1u;
const CENSUS_OUTSIDE = 2u;
const CENSUS_TILE_TERRAIN = 4u;
const CENSUS_TILE_ALL = 8u;
const CENSUS_BOX_SEEN = 16u;
const CENSUS_TODAY_CULLED = 32u;
const CENSUS_TODAY_KEPT = 64u;

// Each row's census sphere (centre, radius; world voxels) and what box it takes: 0 none (not an
// entry, or layer B), 1 a grown plant's (`finePlantBox`), 2 a cover brick's (`fineCoverBox`), 3 its
// sphere's box (any other layer-A entry).
@group(0) @binding(22) var<storage, read> censusSpheres: array<vec4<f32>>;
@group(0) @binding(23) var<storage, read> censusKinds: array<u32>;
@group(0) @binding(24) var<storage, read_write> censusBits: array<atomic<u32>>;
// Two words a row: the bent box's low corner (w 1 when it has one) and high corner.
@group(0) @binding(25) var<storage, read_write> censusBoxes: array<vec4<f32>>;
// x: the bit a tile pass sets; y: the rows it tests (1 grown plants, 2 layer A); z: 1 for the
// pass that also writes the boxes and the outside bit.
@group(0) @binding(26) var<uniform> censusPass: vec4<u32>;
// The finished depth (as the core's: x view depth, 0 for none; y nonzero at a vine) the grown
// plants are tested against (terrain and plants) and layer A is (terrain, plants and layer A).
@group(0) @binding(27) var censusPlantDepth: texture_2d<f32>;
@group(0) @binding(28) var censusAllDepth: texture_2d<f32>;
// Layer A's view depth by sample (bits of an f32; 0: no fragment), from the census's A pass.
@group(0) @binding(29) var censusALayer: texture_multisampled_2d<u32>;
// Today's terrain cull's records and what it kept of them.
@group(0) @binding(30) var<storage, read> censusCullSource: array<FineDraw>;
@group(0) @binding(31) var<storage, read> censusCullVisible: array<FineDraw>;
@group(0) @binding(32) var censusMerged: texture_storage_2d<rg32float, write>;
// Layer A's texel (0, 0) as a screen pixel (xy), and whether layer A was measured (z).
@group(0) @binding(33) var<uniform> censusOrigin: vec4<i32>;
@group(0) @binding(34) var<storage, read> censusBoxIn: array<vec4<f32>>;
// The records today's cull ran over.
@group(0) @binding(35) var<uniform> censusRecords: vec4<u32>;

fn censusRows() -> u32 {
    return arrayLength(&censusKinds);
}

// The box a row is tested with (none: never skipped) and whether it is tested as layer A. One
// exit (rtx3070_rules.rs, rule 1: a called function that returns a struct).
fn censusBox(row: u32) -> FineBox {
    let kind = censusKinds[row];
    var box = fineNoBox();
    if (kind == 1u) {
        box = finePlantBox(row);
    } else if (kind == 2u) {
        box = fineCoverBox(row);
    } else if (kind == 3u) {
        let s = censusSpheres[row];
        if (s.w > 0.0) { box = FineBox(s.xyz - s.w, s.xyz + s.w, true); }
    }
    return box;
}

// Every picture pixel's farthest finished depth with layer A in it: of each of layer A's samples
// the nearer of it and the terrain and plants, the farthest of those (y: the vine mark kept).
@compute @workgroup_size(8, 8)
fn census_merge(@builtin(global_invocation_id) g: vec3<u32>) {
    let size = textureDimensions(censusPlantDepth);
    if (any(g.xy >= size)) { return; }
    let occ = textureLoad(censusPlantDepth, vec2<i32>(g.xy), 0).rg;
    let under = select(1e30, occ.x, occ.x > 0.0);
    var far = under;
    if (censusOrigin.z != 0) {
        let t = vec2<i32>(g.xy) - censusOrigin.xy;
        let dims = vec2<i32>(textureDimensions(censusALayer));
        if (all(t >= vec2(0)) && all(t < dims)) {
            far = 0.0;
            for (var s = 0; s < i32(textureNumSamples(censusALayer)); s++) {
                let a = bitcast<f32>(textureLoad(censusALayer, t, s).x);
                far = max(far, select(under, min(under, a), a > 0.0));
            }
        }
    }
    textureStore(censusMerged, vec2<i32>(g.xy), vec4(select(far, 0.0, far >= 1e30), occ.y, 0.0, 0.0));
}

var<workgroup> censusKeep: atomic<u32>;

// One group a row (x + 65535 y), 32 lanes sharing its tiles as `cull_fine_draws` does.
@compute @workgroup_size(32)
fn census_tiles(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let row = wg.x + 65535u * wg.y;
    if (lane == 0u) { atomicStore(&censusKeep, 0u); }
    workgroupBarrier();
    var tested = false;
    var bits = 0u;
    if (row < censusRows()) {
        let kind = censusKinds[row];
        let layer = select(2u, 1u, kind == 1u);
        let cover = kind != 1u;
        let b = censusBox(row);
        if (kind != 0u && b.ok && (censusPass.y & layer) != 0u) {
            let bent = fineBentBox(b.lo, b.hi, cover);
            if (bent.ok) {
                let r = fineBoxRect(bent.lo, bent.hi);
                if (censusPass.z != 0u) {
                    bits |= CENSUS_BOXED;
                    if (r.valid && (any(r.last < vec2(0.0)) || any(r.first >= cp.depth.xy))) { bits |= CENSUS_OUTSIDE; }
                    if (lane == 0u) {
                        censusBoxes[2u * row] = vec4(bent.lo, 1.0);
                        censusBoxes[2u * row + 1u] = vec4(bent.hi, 0.0);
                    }
                }
                tested = r.valid;
                if (tested && !fineRectHidden(r, lane, 4096u, cover)) { atomicOr(&censusKeep, 1u); }
            }
        }
    }
    workgroupBarrier();
    if (lane == 0u && row < censusRows()) {
        if (tested && atomicLoad(&censusKeep) == 0u) { bits |= censusPass.x; }
        if (bits != 0u) { atomicOr(&censusBits[row], bits); }
    }
}

// Today's cull, by row: a row of a record it emptied is culled, of one it kept is kept.
@compute @workgroup_size(64)
fn census_cull(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.x;
    if (i >= censusRecords.x) { return; }
    let source = censusCullSource[i];
    let bit = select(CENSUS_TODAY_KEPT, CENSUS_TODAY_CULLED, censusCullVisible[i].instances == 0u);
    for (var k = 0u; k < source.instances; k++) {
        let row = source.firstInstance + k;
        if (row < censusRows()) { atomicOr(&censusBits[row], bit); }
    }
}

// HIDDEN-CULL: the cull of every entry by itself (`cull_fine_entries`), by row: a row it
// tested is culled where it was not kept, kept where it was (`censusRecords.x`: the rows tested).
@compute @workgroup_size(64)
fn census_entry_cull(@builtin(global_invocation_id) g: vec3<u32>) {
    let row = g.x;
    if (row < censusRecords.x && row < censusRows() && fineMarks[row] != 0u) {
        let kept = fineKept[row + 1u] > fineKept[row];
        atomicOr(&censusBits[row], select(CENSUS_TODAY_CULLED, CENSUS_TODAY_KEPT, kept));
    }
}

struct CensusBoxV {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) row: u32,
}

// The twelve triangles of a box, as corner numbers (bit 0 x, bit 1 y, bit 2 z: high).
const CENSUS_CUBE = array<u32, 36>(
    0u, 2u, 1u, 1u, 2u, 3u, 4u, 5u, 6u, 5u, 7u, 6u,
    0u, 1u, 4u, 1u, 5u, 4u, 2u, 6u, 3u, 3u, 6u, 7u,
    0u, 4u, 2u, 2u, 4u, 6u, 1u, 3u, 5u, 3u, 7u, 5u,
);

// Each row's bent box (an instance a row), none where it has none.
@vertex
fn census_box_vert(@builtin(vertex_index) v: u32, @builtin(instance_index) row: u32) -> CensusBoxV {
    let lo = censusBoxIn[2u * row];
    let hi = censusBoxIn[2u * row + 1u];
    if (lo.w != 1.0) { return CensusBoxV(vec4(2.0, 2.0, 2.0, 1.0), vec3(0.0), row); }
    let c = CENSUS_CUBE[v];
    let p = select(lo.xyz, hi.xyz, (vec3(c) & vec3(1u, 2u, 4u)) != vec3(0u));
    return CensusBoxV(cp.viewProj * vec4(p, 1.0), p, row);
}

// A pixel of the box not behind the finished depth there (its depth as the tile test's, the same
// guard) marks the row seen; a vine pixel is seen by a layer-A box (as a vine tile keeps it).
@fragment
fn census_box_frag(f: CensusBoxV) -> @location(0) vec4<f32> {
    let clip = cp.viewProj * vec4(f.world, 1.0);
    let d = select(clip.w, clip.z * cp.depth.z, cp.depth.z > 0.0);
    let plant = censusKinds[f.row] == 1u;
    let px = vec2<i32>(f.position.xy);
    let z = select(textureLoad(censusAllDepth, px, 0).rg, textureLoad(censusPlantDepth, px, 0).rg, plant);
    let far = select(1e30, z.x, z.x > 0.0);
    let guard = 0.125 + 0.000004 * d * d;
    let behind = d > far + cp.depth.w + guard && (plant || z.y == 0.0);
    if (!behind) { atomicOr(&censusBits[f.row], CENSUS_BOX_SEEN); }
    return vec4(0.0);
}
