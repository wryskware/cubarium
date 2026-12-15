//! FINISH-ASIDE on the GPU world's path: the free camera's frame finishes its upload, the
//! feed's first part and the core's first parts on helpers, and submits them all itself in
//! today's order (`feed_world.rs`: `FEED_CUT`; `free_cam.rs`). What must hold, from the
//! requirement: the pictures and the world the GPU holds are today's, byte for byte, as the
//! versions arrive; nothing reaches the device's handler. Oracle: the same walk with the switch
//! off, on a second sink of the same scripted world; RF-ENCODE's image for the lanes
//! ([`assert_lanes`]). A child of the feed world's tests for their rig.
#![forbid(unsafe_code)]

use super::*;
use super::super::super::hosted::free_cam::FreeFlight;
use cubarium_gpu::wgpu_backend::finish_aside::FinishMeter;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};

/// Frames until nothing of the world is withheld or owed; bounded.
fn settle(sink: &mut VoxelGpuSink<Offscreen>, what: &str) {
    let mut frames = 0;
    while sink.feed_withholds() || feed(sink).owed_compose() {
        sink.feed_frame(false).expect("a frame");
        frames += 1;
        assert!(frames < 256, "{what}: the feed never settled");
    }
}

/// Twelve frames through one flight, finishing aside or not: the camera turning and tilting;
/// two scripted versions staged (before frames 4 and 8), each carried by its frame's upload.
/// Each frame's picture and finishing.
fn walk(aside: bool) -> Option<(Vec<Vec<u8>>, Vec<FinishMeter>)> {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let mut sink = loaded(&mut r)?;
    settle(&mut sink, "loaded");
    let size = (96, 64);
    let look = CoreLook { stamped: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    let view = |i: usize| CoreCamera::orthographic([24., 3., 12.], 25.0 * i as f32, 85. - 4.0 * i as f32, 16.).view(size);
    sink.free_frame(&view(0), look, size, true).expect("the first free frame");
    let mut flight = FreeFlight::<usize>::default();
    flight.set_finish_aside(aside);
    let (mut pictures, mut meters) = (Vec::new(), Vec::new());
    for i in 0..12 {
        let carried = i == 4 || i == 8;
        if i == 4 {
            script(&mut r, 0);
            script(&mut r, 1);
        }
        if i == 8 {
            script(&mut r, 2);
        }
        if carried {
            sink.stage_lists(Box::new(r.next_checked("a version")));
            assert!(sink.stage_fed(&r.world.view()), "fixture: the renderer took the version's pack");
        }
        let sub = sink.free_submit(&mut flight, &view(i), look, size, carried, i).unwrap();
        assert!(sub.submitted && !sub.faulted, "frame {i} (aside {aside}): {sub:?}");
        assert_eq!(sub.uploaded, carried, "frame {i}: the version's upload");
        meters.push(sub.cpu.finish);
        let mut got = Vec::new();
        sink.free_poll(&mut flight, true, |m, rows, _, _| {
            let mut b = Vec::new();
            rows.copy_into(&mut b);
            got.push((m, b));
        })
        .unwrap();
        assert_eq!(got.len(), 1, "frame {i} handed over alone");
        pictures.push(got.remove(0).1);
        if carried {
            assert_lanes(&sink, r.image(), &format!("frame {i} (aside {aside}), its version carried"));
        }
    }
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler (aside {aside})");
    Some((pictures, meters))
}

/// **The GPU world's walk draws today's pictures with its finishes aside, and its upload and
/// feed really went aside.** The same twelve frames, versions and camera on two sinks of the
/// same scripted world, the switch off and on: every picture byte-equal, the lanes each
/// version's image in both. Off, nothing went to a helper; on, each frame's feed went in its
/// first part and the core in its two (three finishes aside at least), a carrying frame's
/// upload one more, and the feed's and the core's last parts were finished here. Rejects the
/// feed's parts or the upload submitted out of order or lost, a version applied twice or not
/// at all, and a queue write landing on the wrong side of a part.
#[test]
fn the_fed_walk_draws_todays_pictures_with_finishes_aside() {
    let Some((off, off_meters)) = walk(false) else { return };
    let (on, on_meters) = walk(true).expect("a device for the second walk");
    let distinct = (1..off.len()).filter(|&i| off[i] != off[i - 1]).count();
    assert!(distinct >= 8, "the fixture: the walk's pictures barely change ({distinct} of 11 differ)");
    for (i, (a, b)) in off.iter().zip(&on).enumerate() {
        let bad = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p != q).count();
        assert_eq!(bad, 0, "frame {i}: {bad} pixels differ with the finishes aside");
    }
    let mut fed_aside = 0;
    for (i, (m_off, m_on)) in off_meters.iter().zip(&on_meters).enumerate() {
        eprintln!("frame {i}: off {} aside {} here, on {} aside {} here (waited {} us, helper finishes {:?} us)",
            m_off.aside, m_off.here, m_on.aside, m_on.here, m_on.wait_us, m_on.aside_us());
        let carried = u32::from(i == 4 || i == 8);
        assert_eq!(m_off.aside, 0, "frame {i}: a finish went aside with the switch off");
        assert!(m_off.here > carried, "frame {i}: off, the core's encoder (and the upload) finished here");
        assert!(m_on.aside >= 2 + carried, "frame {i}: on, only {} finishes went aside", m_on.aside);
        assert!(m_on.here >= 1, "frame {i}: on, the core's last part finished here");
        // Today's finishes here are the feed's (when it ran), the core's, the upload's: on,
        // each but the upload left one last part here, the rest went aside.
        assert_eq!(m_on.here, m_off.here - carried, "frame {i}: on, the last parts here");
        fed_aside += usize::from(m_on.aside >= 3 + carried);
    }
    assert!(fed_aside >= 6, "the feed's first part went aside in only {fed_aside} of 12 frames");
}
