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
}
@group(2) @binding(3) var<uniform> life: LifeCam;

// The view depth (voxels) a clip depth stands for.
fn lifeLinear(z: f32) -> f32 {
    if (life.ndc.x > 0.5) { return life.ndc.z / (z - life.ndc.y); }
    return z * life.ndc.w;
}

fn lifeDepth(p: vec3<f32>) -> f32 { return dot(life.depthRow.xyz, p) + life.depthRow.w; }

override SUN_CASTER: u32 = 0u;
fn lifeProject(p: vec3<f32>) -> vec4<f32> {
    if (SUN_CASTER == 0u) { return life.viewProj * vec4(p, 1.0); }
    let xy = (p.xz - p.y * vec2(rxF(12), rxF(13)) - vec2(rxF(14), rxF(15)))
        * vec2(rxF(16), rxF(17)) / f32(rcExtra[1]);
    return vec4(xy * vec2(2., -2.) + vec2(-1., 1.), p.y / rxF(20), 1.);
}

// The primary depth carries an optional figure-only depth behind a vine. The plant
// pass folds plants into that depth and supplies it in R32Float (green reads as zero).
fn lifeOccluder(depth: vec4<f32>) -> f32 {
    return select(depth.r, depth.g, depth.g != 0.0);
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
