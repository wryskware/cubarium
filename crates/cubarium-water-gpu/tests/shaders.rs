//! The water's WGSL parses, validates with 64-bit integers (the only capability it asks a
//! device for beyond the defaults), and compiles to SPIR-V — no device needed.

#[test]
fn the_water_shaders_validate_and_compile_to_spirv() {
    let src = cubarium_water_gpu::shader_source();
    let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::SHADER_INT64)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    let entries: Vec<&str> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
    for k in cubarium_water_gpu::GpuWater::kernel_names() {
        assert!(entries.contains(&k), "no entry point {k}");
    }
    let spv = naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None)
        .unwrap_or_else(|e| panic!("SPIR-V: {e}"));
    assert!(!spv.is_empty());
}
