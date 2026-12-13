//! FINE-BOOKS: a frame whose device writes are recorded and installed whole
//! ([`super::super::fine::FinePass::install`]) draws what a frame written as the books go
//! draws, and leaves the arena, the copies and the bones holding the same bytes: through moves,
//! a birth, a camera move and a model put that grows the arena.

use super::*;
use super::cover_put_indep::block;
use crate::fine::LodLook;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

fn look() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

fn view_at(x: f32) -> CoreView {
    CoreCamera::framing([x, 5.0, 6.0], 20.0, 25.0, 35.0, 20.0, PIC).view(PIC)
}

fn free(key: u64, model: usize, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Free { pos: [x, 5.0, z], heading: 0.0 } }
}

/// The arena, the copies and the bones, read back whole.
fn device_bytes(rig: &Rig, core: &RenderCore) -> Vec<Vec<u8>> {
    core.fine.as_ref().unwrap().written_buffers().iter().map(|b| {
        let staging = rig.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fine books readback"),
            size: b.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = rig.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_buffer_to_buffer(b, 0, &staging, 0, b.size());
        map_read(&rig.gpu, encoder, &staging, |bytes| bytes.to_vec())
    }).collect()
}

/// Both passes shown `instances` from `view`: the same picture, and with `compare` the same
/// bytes in the buffers read back. The written pass's picture.
fn step(rig: &mut Rig, cores: &mut [RenderCore], what: &str, instances: &[FineInstance], view: &CoreView, compare: bool) -> Vec<u8> {
    let pics: Vec<Vec<u8>> = cores.iter_mut().map(|core| {
        core.set_fine_instances(instances.to_vec(), look(), None);
        rig.shot(core, view, CoreLook::default()).rgba
    }).collect();
    assert!(pics[0] == pics[1], "{what}: the recorded frame draws the written one");
    if compare {
        let [a, b] = [&cores[0], &cores[1]].map(|core| device_bytes(rig, core));
        assert_eq!(a.len(), b.len());
        for (i, (a, b)) in a.iter().zip(&b).enumerate() {
            assert!(a == b, "{what}: buffer {i} holds the same bytes ({} and {})", a.len(), b.len());
        }
    }
    pics.into_iter().next().unwrap()
}

#[test]
fn a_recorded_and_installed_frame_is_the_frame_written_as_it_goes() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let models = vec![block(&[[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]], 4), block(&[[0.0, 0.0, 1.0]], 3)];
    // A posed instance's rows go up as bones.
    let posed = FineInstance { key: 4, model: 1, place: FinePlace::Posed { pos: [11.0, 5.0, 2.0], heading: 0.5, first: 0, count: 2 } };
    let mut instances = vec![free(1, 0, 8.0, 5.0), free(2, 1, 13.0, 8.0), free(3, 0, 16.0, 4.0), posed];
    let mut view = view_at(12.0);
    // One pass writing as it goes, one recording: the same models, packed with no room, so a
    // larger model put later grows the arena.
    let mut cores: Vec<RenderCore> = [false, true].into_iter().map(|record| {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
        core.fine.as_mut().unwrap().record = record;
        core.set_fine_poses(vec![[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]; 2]);
        core
    }).collect();
    let first = step(&mut rig, &mut cores, "first", &instances, &view, true);
    assert!(cores[0].fine_stats().unwrap().bones >= 2, "fixture: the posed instance's rows go up");
    assert!(first.chunks_exact(4).any(|p| p[0] > 200 && p[2] < 50), "fixture: a red block shows");
    instances[0] = free(1, 0, 9.0, 5.0);
    step(&mut rig, &mut cores, "moved", &instances, &view, false);
    instances.push(free(9, 1, 15.0, 3.0));
    step(&mut rig, &mut cores, "born", &instances, &view, false);
    view = view_at(11.0);
    step(&mut rig, &mut cores, "camera moved", &instances, &view, false);
    // A model put in place of model 0, too large for its slots and the free ones.
    let put = block(&[[1.0, 1.0, 1.0]], 9);
    for core in &mut cores {
        assert!(core.put_fine_model(&rig.gpu, 0, put.clone()).unwrap());
        assert!(core.fine.as_ref().unwrap().books.arena_grows > 0, "fixture: the put grows the arena");
    }
    step(&mut rig, &mut cores, "put", &instances, &view, true);
    instances.remove(1);
    step(&mut rig, &mut cores, "died", &instances, &view, true);
    rig.no_errors();
}
