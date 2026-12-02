// FAR-COVER-2: the rule that hands a 2x2x2 block of plant cells on the world grid to the far
// level. Both the cell cull (`life_cull.wgsl`) and the far cull (`plant_far.wgsl`) include this
// text, so a block is drawn by exactly one of them; the cell cull asks with `FAR_KEEP` less, so a
// rounding difference between the two modules can only draw a block both ways, never neither.
//
// A block on a lap goes far when one voxel at its centre spans fewer render pixels (vertically,
// as `censusBin` measures a cell) than the handover, each block's handover moved by up to half
// the band either way by a hash of its place: the change from cells to blocks is spread over a
// band of distance, block by block, instead of a line.

const FAR_KEEP: f32 = 0.9999;

fn farHash(b: vec3<i32>) -> f32 {
    var h = (u32(b.x) * 73856093u) ^ (u32(b.y) * 19349663u) ^ (u32(b.z) * 83492791u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

// The render pixels one voxel spans at world point `p` (lap offset included), vertically.
fn farVoxelPx(m: mat4x4<f32>, height: f32, p: vec3<f32>) -> f32 {
    let w = m[0].w * p.x + m[1].w * p.y + m[2].w * p.z + m[3].w;
    let up = length(vec3(m[0].y, m[1].y, m[2].y));
    // NDC spans `height` pixels over 2 units: a voxel's 1 world unit is up / w units.
    return select(3.0e38, 0.5 * height * up / max(w, 1.0e-6), w > 0.0);
}

// Whether the block whose least voxel is `corner` (even coordinates, first lap) goes far on the
// lap offset by `off`: `px` the handover in render pixels of a voxel's edge (0: never), `band`
// the handover's spread as a fraction of it, `scale` 1 for the far cull and `FAR_KEEP` for the
// cell cull.
fn farBlockGoes(m: mat4x4<f32>, height: f32, px: f32, band: f32, corner: vec3<i32>, off: vec3<f32>, scale: f32) -> bool {
    let centre = vec3<f32>(corner) + 1.0 + off;
    let limit = px * (1.0 + band * (farHash(corner) - 0.5)) * scale;
    return px > 0.0 && farVoxelPx(m, height, centre) < limit;
}
