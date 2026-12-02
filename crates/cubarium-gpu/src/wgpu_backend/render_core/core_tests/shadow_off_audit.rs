//! Frozen app frames with each supported sun and the experimental switches at their defaults.
//! To export the d852dce71 reference, run this fixture against that revision on the same
//! adapter and with the same features, setting CUBARIUM_SHADOW_OFF_BYTES to an output
//! directory with traced/ and map/ subdirectories.
use super::super::SunPath;
use super::*;

#[test]
fn app_default_picture_and_pick_bytes_on_a_shared_device() {
    #[cfg(feature = "rtx")]
    crate::wgpu_backend::allow_ray_queries(true);
    let mut rig = rig().expect("device required for frame comparison");
    #[cfg(feature = "rtx")]
    crate::wgpu_backend::allow_ray_queries(false);
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.set_presentation_seconds(Some(0.));
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    #[cfg(feature = "rtx")]
    {
        use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
        assert!(rig.gpu.ray_queries(), "off-switch comparison needs the app's traced sun");
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).unwrap();
        core.set_hardware_sun(&rig.gpu, pipes).unwrap();
    }
    let view = CoreCamera::framing([16., 3., 12.], 210., 60., 35., 22., PIC).view(PIC);
    for (arm, sun) in [("traced", SunPath::HardwarePlantMarch), ("map", SunPath::FILTERED_MAP)] {
        let look = CoreLook { sun, ..CoreLook::app() };
        assert_eq!(core.ready_look(look).sun, sun);
        let before = rig.shot(&mut core, &view, look);
        #[cfg(feature = "rtx")]
        assert_eq!(core.hardware_sun_drawn(), sun == SunPath::HardwarePlantMarch);
        if sun == SunPath::FILTERED_MAP {
            assert!(core.shadow_cache.is_some(), "the map arm must draw with the cache");
            assert!(!core.shadow_work_pending(), "the frozen fixture must have a complete map");
        }
        let strip = rig.target.read(&rig.gpu, &rig.r).unwrap();
        rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
        let again = rig.shot(&mut core, &view, look);
        assert!(strip == rig.target.read(&rig.gpu, &rig.r).unwrap());
        assert!(before.rgba == again.rgba && before.surface == again.surface, "{arm} repeat");
        assert!(before.rgba.chunks_exact(4).any(|p| p != &before.rgba[..4]));
        assert!(before.surface.iter().any(|s| face(*s) != 7));

        for (name, bytes) in [
            ("picture.rgba", before.rgba.as_slice()),
            ("pick.rgba32u", bytemuck::cast_slice(&before.surface)),
            ("strip.rgba", strip.as_slice()),
        ] {
            if let Some(dir) = std::env::var_os("CUBARIUM_TAA_OFF_REFERENCE") {
                let reference = std::fs::read(std::path::PathBuf::from(dir).join(arm).join(name)).unwrap();
                let different = bytes.iter().zip(&reference).filter(|(a, b)| a != b).count()
                    + bytes.len().abs_diff(reference.len());
                eprintln!("{arm}/{name}: {different} differing bytes of {}", reference.len());
                assert_eq!(different, 0, "{arm}/{name} differs from main");
            }
            if let Some(dir) = std::env::var_os("CUBARIUM_SHADOW_OFF_BYTES") {
                std::fs::write(std::path::PathBuf::from(dir).join(arm).join(name), bytes).unwrap();
            }
        }
    }
    rig.no_errors();
}
