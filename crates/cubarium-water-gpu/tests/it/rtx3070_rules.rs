//! SHADER-3070: the GPU water's module keeps the RTX 3070's shader rules, with the same check
//! as the renderer's modules (`cubarium-gpu/src/wgpu_backend/rtx3070_rules.rs`, shared by
//! path; CPU only, naga). Its own device asks for [`cubarium_water_gpu::STORAGE_BUFFERS`]
//! storage buffers a stage, fewer than the renderer's 13, so each kernel is held to that too.

#[allow(dead_code)]
#[path = "../../../cubarium-gpu/src/wgpu_backend/rtx3070_rules.rs"]
mod rtx3070_rules;

/// The water's loops that return from inside: all of them were in the module (fb07cb04,
/// 2026-11-02) that wardian's RTX 3070 compiled and ran (WARDIAN-FLOOD, 92ff0e11, 11-03: a
/// miscompiled subtraction, not a crash), so the loop rule, a precaution from the render
/// core's crash hunt (CORE-3070 round 6), is not pressed on them.
const LOOP_EXCEPTIONS: &[(&str, &[&str])] =
    &[("water", &["top_wet_from", "first_not_full", "first_room", "has_local_face", "lr_edges"])];

#[test]
fn the_water_module_keeps_the_3070_rules() {
    let source = cubarium_water_gpu::shader_source();
    let (lines, entries) = rtx3070_rules::report(&[("water".to_owned(), source.clone())], LOOP_EXCEPTIONS);
    assert!(entries > 0);
    assert!(lines.is_empty(), "the RTX 3070's shader rules are broken:\n{}", lines.join("\n"));
    let module = rtx3070_rules::parse("water", &source);
    let limit = cubarium_water_gpu::STORAGE_BUFFERS as usize;
    for (entry, n) in rtx3070_rules::storage_buffers(&module) {
        assert!(n <= limit, "{entry}: {n} storage buffers, the water's device allows {limit}");
    }
}
