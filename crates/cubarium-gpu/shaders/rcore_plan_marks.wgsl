// Each instance is a rectangle of exposed cell faces in one horizontal tile.
struct Camera {
    projection: mat4x4<f32>,
    eye: vec4<f32>,
    forwardTop: vec4<f32>,
    style: vec4<f32>,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var surface: texture_2d<u32>;
@group(1) @binding(0) var<uniform> selection: array<vec4<u32>, 8>;
var<immediate> origin: vec4<f32>;

const CORNERS = array(vec2(0., 0.), vec2(1., 0.), vec2(0., 1.),
                      vec2(0., 1.), vec2(1., 0.), vec2(1., 1.));
struct Face {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) depth: f32,
    @location(2) @interpolate(flat) quad: u32,
}

@vertex
fn vertex(@builtin(vertex_index) vertexId: u32, @location(0) quad: u32) -> Face {
    let x = f32(quad & 31u);
    let z = f32((quad >> 5u) & 31u);
    let width = f32(((quad >> 10u) & 31u) + 1u);
    let depth = f32(((quad >> 15u) & 31u) + 1u);
    let face = (quad >> 20u) & 7u;
    let side = f32(face % 2u);
    let corner = CORNERS[vertexId];
    var uv = corner * vec2(1., depth);
    var local = vec3(side, uv.x, uv.y);
    if (face / 2u == 1u) {
        uv = corner * vec2(depth, width);
        local = vec3(uv.y, side, uv.x);
    }
    if (face / 2u == 2u) {
        uv = corner * vec2(width, 1.);
        local = vec3(uv.x, uv.y, side);
    }
    let world = origin.xyz + vec3(x, 0., z) + local;
    return Face(camera.projection * vec4(world, 1.), uv, dot(world - camera.eye.xyz, camera.forwardTop.xyz), quad);
}

@fragment
fn fragment(f: Face) -> @location(0) vec4<f32> {
    let sceneDepth = bitcast<f32>(textureLoad(surface, vec2<i32>(f.pos.xy), 0).z);
    let uv = fract(f.uv);
    let uvPixels = min(uv, 1. - uv) / max(fwidth(f.uv), vec2(0.00001));
    let edgePixels = min(uvPixels.x, uvPixels.y);
    if (f.depth > sceneDepth + 0.035) { discard; }
    let stroke = 1. - smoothstep(0., max(0.5, camera.style.y), edgePixels);
    // UI amber #FFB547, blocked #FF4F6E and highlighted white, in scene-linear light.
    var rgb = vec3(1., 0.46207700, 0.06301002);
    let axis = ((f.quad >> 20u) & 7u) / 2u;
    let cell = vec2<u32>(max(f.uv, vec2(0.)));
    let dx = select(select(cell.y, cell.x, axis == 2u), 0u, axis == 0u);
    let dz = select(select(cell.x, cell.y, axis == 0u), 0u, axis == 2u);
    let x = (f.quad & 31u) + min(dx, (f.quad >> 10u) & 31u);
    let z = ((f.quad >> 5u) & 31u) + min(dz, (f.quad >> 15u) & 31u);
    let white = (selection[z / 4u][z % 4u] & (1u << x)) != 0u;
    let state = f.quad >> 23u;
    if (state == 1u) { rgb = vec3(1., 0.07818742, 0.15592647); }
    if (white || state == 2u) { rgb = vec3(1.); }
    let glow = exp2(-edgePixels / max(0.5, camera.style.y)) * camera.style.z;
    let a = clamp(mix(camera.style.x, 1., stroke) + 0.15 * glow, 0., 1.);
    return vec4(rgb * (1. + glow * 0.33) * a, a);
}
