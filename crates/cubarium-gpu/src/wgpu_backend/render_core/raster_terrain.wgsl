// One lap of the camera mesh projected along the sun onto y=0.
struct TerrainSun {
    slope_origin: vec4<f32>,
    scale_lap: vec4<f32>,
    depth: vec4<f32>,
}
var<immediate> terrainSun: TerrainSun;

@vertex
fn terrainSunVertex(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    let u = terrainSun;
    let plane = p.xz + u.scale_lap.zw - p.y * u.slope_origin.xy - u.slope_origin.zw;
    // Clip at the shown cut using the far plane, while keeping world height in depth.
    // VIEW-DISTANCE: a corner outside the capped map's height band (`depth.y` its centre,
    // `depth.z` its half span) goes past the far plane, so the caster is clipped there.
    let outside = abs(p.y - u.depth.y) > u.depth.z;
    return vec4(plane * u.scale_lap.xy + vec2(-1., 1.), select(p.y * u.depth.x, 2.0, outside), 1.);
}
