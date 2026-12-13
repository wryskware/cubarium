// AA-SETTINGS: the render scale under Off and Four samples. The scene's linear colour (the core's
// sky share in alpha), drawn smaller than the picture, brought to the picture's size by a plain
// bilinear read, where the temporal resolve sits under Smooth. No sharpen, no edge filter.
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var linear_read: sampler;
@group(0) @binding(2) var picture: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn upscale(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(picture);
    if (id.x < size.x && id.y < size.y) {
        let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / vec2<f32>(size);
        textureStore(picture, vec2<i32>(id.xy), textureSampleLevel(scene, linear_read, uv, 0.0));
    }
}
