// RC-LIFE: the render core's animal and plant passes (`render_core/life.rs`), rastered from
// the free camera over the core's picture. Shared by `rcore_figure.wgsl` and
// `rcore_plant.wgsl`, each composed after `voxel.wgsl` and `rcore.wgsl` (whose camera is moved
// to group 2 for them, its outputs to group 3).

struct LifeCam {
    viewProj: mat4x4<f32>,  // the core's view-projection (wgpu clip space)
    depthRow: vec4<f32>,    // the core's view depth of world point p: dot(xyz, p) + w (voxels)
    eye: vec4<f32>,         // the perspective eye (w 1), or the parallel rays' direction (w 0)
    k: vec4<f32>,           // the ring's width (voxels), the depth tests' bias (voxels), the
                            // picture's width and height (pixels)
    ndc: vec4<f32>,         // view depth from clip depth z: b / (z - a) where x is 1 (a, b in
                            // y, z), z times the reach (w) where x is 0
    lod: vec4<f32>,         // RC-LOD: x, plant cells whose texels span fewer pixels are shaded
                            // as one box (0 off)
    bend: vec4<f32>,        // HORIZON: the focus's x and z, k, the flat radius (`horizon::Bend::row`)
    // PLANT-MV (the plant shade's velocity, FSR with object motion only): last picture's
    // centred view-projection and bend, carried to this picture's lap (the temporal resolve's);
    prevViewProj: mat4x4<f32>,
    bendPrev: vec4<f32>,
    // x 1: write the velocity; y 1: the sway moved since last picture (last picture's tips
    // are the seventh slot plane), 0: it did not; z: last picture's plant clock; w 1: the camera
    // is bit-for-bit last picture's
    motion: vec4<f32>,
    shift: vec4<f32>,       // xy: this picture's jitter (scene pixels)
}
@group(2) @binding(3) var<uniform> life: LifeCam;

// The figure layers have no blending. Coverage comes from the composite, leaving
// colour alpha free for the high 11 bits of the slot (exact in binary16). Keep
// the low 7 bits plus one in R8Uint so zero alone means empty, even at slot 128.
struct FigOut {
    @location(0) colour: vec4<f32>,
    @location(1) fig: u32,
    @location(2) emit: vec4<f32>,
}

fn lifeFigSample(id: u32, colour: vec3f, emit: vec4f) -> FigOut {
    let slot = id - 1u;
    return FigOut(vec4(colour, f32(slot >> 7u)), (slot & 127u) + 1u, emit);
}

fn lifeFigId(low: u32, alpha: f32) -> u32 {
    return low + (u32(alpha) << 7u);
}

// The view depth (voxels) a clip depth stands for.
fn lifeLinear(z: f32) -> f32 {
    if (life.ndc.x > 0.5) { return life.ndc.z / (z - life.ndc.y); }
    return z * life.ndc.w;
}

// HORIZON: the camera's depth of the point as drawn (lowered by the bend, as `lifeCamClip`
// draws it); the sun's casters are never bent.
fn lifeDepth(p: vec3<f32>) -> f32 {
    var drop = 0.0;
    if (SUN_CASTER == 0u) {
        let e = max(length(p.xz - life.bend.xy) - life.bend.w, 0.0);
        drop = life.bend.z * e * e;
    }
    return dot(life.depthRow.xyz, p) + life.depthRow.w - drop * life.depthRow.y;
}

// HORIZON: world point `p`'s clip position from the camera, lowered by the bend as the
// terrain is (`mesh_raster.wgsl`'s `msBent`); the sun's casters are never bent.
fn lifeCamClip(p: vec3<f32>) -> vec4<f32> {
    let e = max(length(p.xz - life.bend.xy) - life.bend.w, 0.0);
    return life.viewProj * vec4(p, 1.0) - (life.bend.z * e * e) * life.viewProj[1];
}

override SUN_CASTER: u32 = 0u;
fn lifeProject(p: vec3<f32>) -> vec4<f32> {
    if (SUN_CASTER == 0u) { return lifeCamClip(p); }
    let xy = (p.xz - p.y * vec2(rxF(12), rxF(13)) - vec2(rxF(14), rxF(15)))
        * vec2(rxF(16), rxF(17)) / f32(rcExtra[1]);
    return vec4(xy * vec2(2., -2.) + vec2(-1., 1.), p.y / rxF(20), 1.);
}

// The life counter reserves 0–35 for the base plant passes, 36–38 for figures, and
// 44–71 for plant census and far draws. Counted draws write the counters.
// Ordinary one-sample draws use the tail to request next frame’s vine tiles.
struct FigCount {
    on: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    n: array<atomic<u32>, 72>,
    vineTiles: array<atomic<u32>>,
}
@group(2) @binding(5) var<storage, read_write> figCount: FigCount;
// Slots 39..42 count the fragment walks and tile requests across all animal models.
const FIG_N_VINE_WALKS = 39u;
const FIG_N_VINE_STEPS = 40u;
const FIG_N_VINE_READS = 41u;
const FIG_N_VINE_REQUESTS = 42u;

// Fold a visible plant into the figure limit. For a deferred vine, r keeps the
// original zero-hit fallback, g carries the negative plant limit (initially -sky).
// A plant at or before the near plane already bounds every nonnegative ray hit.
fn lifePlantLimit(depth: vec2<f32>, plant: f32) -> vec2<f32> {
    if (RC_FIGURE_WALK && depth.y < 0.0 && plant > 0.0) { return vec2(min(depth.x, plant), -min(-depth.y, plant)); }
    let limit = select(depth.x, depth.y, depth.y > 0.0);
    let closest = min(limit, plant);
    // Preserve a resolved vine's marker when folding in the plant limit.
    return vec2(closest, select(0.0, closest, RC_VINE_FEEDBACK && depth.y > 0.0 && closest > 0.0));
}

fn lifeFigureHidden(depth: vec2<f32>, px: vec2<i32>, z: f32) -> bool {
    var limit = select(depth.x, depth.y, depth.y > 0.0);
    if (RC_VINE_FEEDBACK && depth.y != 0.0 && cam.fwd.w == 1.0) {
        let bit = rcFigureTileBit(vec2<u32>(px));
        atomicOr(&figCount.vineTiles[bit.x], bit.y);
        if (RC_COUNT_SHADE_READS && figCount.on != 0u) {
            atomicAdd(&figCount.n[FIG_N_VINE_REQUESTS], 1u);
        }
    }
    if (RC_FIGURE_WALK && depth.y < 0.0) {
        let plant = -depth.y;
        if (z > plant + life.k.y) { return true; }
        let behind = rcBehindVine(vec2<f32>(px) + 0.5);
        if (RC_COUNT_SHADE_READS && figCount.on != 0u) {
            atomicAdd(&figCount.n[FIG_N_VINE_WALKS], 1u);
            atomicAdd(&figCount.n[FIG_N_VINE_STEPS], RC_STEPS);
            atomicAdd(&figCount.n[FIG_N_VINE_READS], RC_WALK_READS);
        }
        if (behind != 0.0) { limit = min(plant, behind); }
    }
    return z > limit + life.k.y;
}

// Whether a face with normal `n` through `centre` faces the camera.
fn lifeFacing(n: vec3<f32>, centre: vec3<f32>) -> bool {
    if (SUN_CASTER != 0u) { return dot(n, u.sunK.xyz) > 0.0; }
    let toEye = select(-life.eye.xyz, life.eye.xyz - centre, life.eye.w > 0.5);
    return dot(n, toEye) > 0.0;
}

// The core's face numbering (`rcore.wgsl`'s surface output): 0 -z, 1 +y, 2 +z, 3 -x, 4 +x,
// 5 -y.
fn lifeFaceN(k: i32) -> vec3<i32> {
    switch (k) {
        case 0: { return vec3(0, 0, -1); }
        case 1: { return vec3(0, 1, 0); }
        case 2: { return vec3(0, 0, 1); }
        case 3: { return vec3(-1, 0, 0); }
        case 4: { return vec3(1, 0, 0); }
        default: { return vec3(0, -1, 0); }
    }
}

// The cell `rcore.wgsl`'s surface output names: x on the ring's first lap, y, z.
fn lifeCellKey(c: vec3<i32>) -> u32 {
    return u32(wrapX(c.x)) | (u32(c.y) << 12u) | (u32(wrapZ(c.z)) << 21u);
}
