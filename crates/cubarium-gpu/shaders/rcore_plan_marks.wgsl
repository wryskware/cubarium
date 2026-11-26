// Coordinates and depth match the terrain and life passes. Each instance is one
// marked world cell. Its state only affects its emission, never the pick surface.
struct Camera {
    projection: mat4x4<f32>,
    eye: vec4<f32>,
    forwardTop: vec4<f32>,
    style: vec4<f32>,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var surface: texture_2d<u32>;
var<immediate> lap: vec2<f32>;

const CORNERS = array(vec2(0., 0.), vec2(1., 0.), vec2(0., 1.),
                      vec2(0., 1.), vec2(1., 0.), vec2(1., 1.));
struct Face {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) depth: f32,
    @location(2) @interpolate(flat) state: u32,
}

@vertex
fn vertex(@builtin(vertex_index) vertexId: u32, @location(0) cell: vec4<u32>) -> Face {
    let faceId = vertexId / 6u;
    let uv = CORNERS[vertexId % 6u];
    let side = f32(faceId % 2u);
    var local = vec3(side, uv.x, uv.y);
    if (faceId / 2u == 1u) { local = vec3(uv.y, side, uv.x); }
    if (faceId / 2u == 2u) { local = vec3(uv.x, uv.y, side); }
    let world = vec3<f32>(cell.xyz) + local + vec3(lap.x, 0., lap.y);
    var clip = camera.projection * vec4(world, 1.);
    let sliceCap = faceId == 3u && f32(cell.y + 1u) == camera.forwardTop.w;
    let hidden = ((cell.w >> (8u + faceId)) & 1u) != 0u && !sliceCap;
    if (hidden || f32(cell.y) >= camera.forwardTop.w) { clip = vec4(2., 2., 2., 1.); }
    return Face(clip, uv, dot(world - camera.eye.xyz, camera.forwardTop.xyz), cell.w & 255u);
}

@fragment
fn fragment(f: Face) -> @location(0) vec4<f32> {
    let sceneDepth = bitcast<f32>(textureLoad(surface, vec2<i32>(f.pos.xy), 0).z);
    let uvPixels = min(f.uv, 1. - f.uv) / max(fwidth(f.uv), vec2(0.00001));
    let edgePixels = min(uvPixels.x, uvPixels.y);
    if (f.depth > sceneDepth + 0.035) { discard; }
    let stroke = 1. - smoothstep(0., max(0.5, camera.style.y), edgePixels);
    // UI amber #FFB547, blocked #FF4F6E and highlighted white, in scene-linear light.
    var rgb = vec3(1., 0.46207700, 0.06301002);
    if (f.state == 1u) { rgb = vec3(1., 0.07818742, 0.15592647); }
    if (f.state == 2u) { rgb = vec3(1.); }
    let glow = exp2(-edgePixels / max(0.5, camera.style.y)) * camera.style.z;
    let a = clamp(mix(camera.style.x, 1., stroke) + 0.15 * glow, 0., 1.);
    return vec4(rgb * (1. + glow * 0.33) * a, a);
}
