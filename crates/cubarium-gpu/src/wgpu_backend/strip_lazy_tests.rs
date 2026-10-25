//! The deferred renderer uploads normally, then materializes a fixed view on demand.
#![forbid(unsafe_code)]
use super::*;

#[test]
fn strip_lazy_uploads_then_draws_the_eager_picture() {
    let gpu = Gpu::open().expect("GPU test requires an adapter");
    let p = VoxelParams {
        lit: true,
        plants: Some(Default::default()),
        wrap_z: true,
        ..crate::voxel::tests::params()
    };
    let textures = VoxelTextures::empty(p.s, p.rise);
    let mut eager = VoxelRenderer::with_pipelines(&gpu, p, &textures, Pipelines::All).unwrap();
    let mut lazy = VoxelRenderer::with_deferred_strip(&gpu, p, &textures, Pipelines::All).unwrap();
    let cells = vec![VoxelTexel::pack(2, 0, 0., true, 0., 0); p.voxel_count()];
    for r in [&mut eager, &mut lazy] {
        assert!(r.stage([1; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(
                &cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried,
            );
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.fill(255);
            st.canopy.fill(0);
            st.glow.fill(0);
            let plants = st.plants.unwrap();
            plants.cells = vec![crate::plants::pack_cell(
                [8, 2, 2],
                1,
                1.,
                false,
                crate::plants::SETTLED,
                0,
            )];
            plants.plants = vec![
                Default::default(),
                crate::plants::PlantRec {
                    x: 8.,
                    amp: 0.5,
                    lag: 0.,
                },
            ];
        }));
    }
    let model = lazy.figures.models_buffer().clone();
    let volume = lazy.volume_view().clone();
    lazy.set_upload_only(true);
    let mut encoder = gpu.encoder("deferred world upload");
    lazy.record(&gpu, &mut encoder, None).unwrap();
    let submitted = gpu.queue.submit([encoder.finish()]);
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submitted),
            timeout: Some(std::time::Duration::from_secs(30)),
        })
        .unwrap();
    lazy.retire_frame();
    assert!(!lazy.strip_ready);
    assert_eq!(
        (lazy.raster.texture.width(), lazy.raster.texture.height()),
        (1, 1)
    );
    assert!(lazy.bloom.is_none());
    assert!(lazy.world_inputs().is_some());
    let (plant_cells, plant_tips) = lazy.plants.as_ref().unwrap().core_buffers().unwrap();
    let (plant_cells, plant_tips) = (plant_cells.clone(), plant_tips.clone());
    lazy.set_upload_only(false);
    let mut pictures = Vec::new();
    for r in [&mut eager, &mut lazy] {
        let mut ring = super::super::ReadbackRing::new(&gpu, r.raster_size(), 1).unwrap();
        assert!(ring.submit_source(&gpu, r, (), 0).unwrap());
        let mut rgba = Vec::new();
        ring.drain_source(&gpu, r, |_, b| rgba.extend_from_slice(b))
            .unwrap();
        pictures.push(rgba);
    }
    assert!(lazy.strip_ready);
    assert_eq!(
        pictures[0], pictures[1],
        "first lazy strip draw must match the eager renderer"
    );
    assert_eq!(
        &model,
        lazy.figures.models_buffer(),
        "shared model storage survives materialization"
    );
    assert_eq!(
        &volume,
        lazy.volume_view(),
        "uploaded volume survives materialization"
    );
    let (cells, tips) = lazy.plants.as_ref().unwrap().core_buffers().unwrap();
    // A later frame may select another ring slot; the staged plant still survives.
    assert_eq!(lazy.plants.as_ref().unwrap().drawn().0.cells.len(), 1);
    assert_eq!(plant_cells.size(), cells.size());
    assert_eq!(plant_tips.size(), tips.size());
    assert!(gpu.take_errors().is_empty());
    eager.destroy(&gpu);
    lazy.destroy(&gpu);
}
