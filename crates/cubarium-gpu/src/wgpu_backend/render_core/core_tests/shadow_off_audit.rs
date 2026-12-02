//! Frozen app-default frame, also runnable against the pre-map source tree.
//! An optional output directory allows a byte comparison across revisions.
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
    let look = CoreLook::app();
    let before = rig.shot(&mut core, &view, look);
    #[cfg(feature = "rtx")]
    assert!(core.hardware_sun_drawn());
    let strip = rig.target.read(&rig.gpu, &rig.r).unwrap();
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    let again = rig.shot(&mut core, &view, look);
    assert!(strip == rig.target.read(&rig.gpu, &rig.r).unwrap());
    assert!(before.rgba == again.rgba && before.surface == again.surface);
    assert!(before.rgba.chunks_exact(4).any(|p| p != &before.rgba[..4]));
    assert!(before.surface.iter().any(|s| face(*s) != 7));
    // Set this to the three files exported by this fixture on main (72bc4c692)
    // on the same adapter and with the same features. Compare the full readbacks.
    if let Some(dir) = std::env::var_os("CUBARIUM_TAA_OFF_REFERENCE") {
        let dir = std::path::PathBuf::from(dir);
        for (name, bytes) in [
            ("picture.rgba", before.rgba.as_slice()),
            ("pick.rgba32u", bytemuck::cast_slice(&before.surface)),
            ("strip.rgba", strip.as_slice()),
        ] {
            let reference = std::fs::read(dir.join(name)).unwrap();
            let different = bytes.iter().zip(&reference).filter(|(a, b)| a != b).count()
                + bytes.len().abs_diff(reference.len());
            eprintln!("{name}: {different} differing bytes of {}", reference.len());
            assert_eq!(different, 0, "{name} differs from main");
        }
    }
    if let Some(dir) = std::env::var_os("CUBARIUM_SHADOW_OFF_BYTES") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("picture.rgba"), before.rgba).unwrap();
        std::fs::write(dir.join("pick.rgba32u"), bytemuck::cast_slice(&before.surface)).unwrap();
        std::fs::write(dir.join("strip.rgba"), strip).unwrap();
    }
    rig.no_errors();
}
