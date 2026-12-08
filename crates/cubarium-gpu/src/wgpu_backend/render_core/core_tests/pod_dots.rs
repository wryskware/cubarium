//! RS-DRAW: the rimling's swarms as dots, on the CPU (no device): a pod draws one dot a head up
//! to its cap and keeps its slots in place as heads are lost (one head lost, one dot gone); the
//! swarms' own budget goes to the nearest pods first; a pod out of view draws nothing; a settled
//! pod's dots stay within its spread. Every knob is the test's own.
#![forbid(unsafe_code)]

use super::*;
use crate::particles::{Class, Emitter, EmitterId, Kind, Packet, Pod, Schedule};
use crate::wgpu_backend::render_core::horizon::Bend;
use crate::wgpu_backend::render_core::particles::{Instance, ParticleBook, ParticleLook, evaluate, kind_index};
use crate::wgpu_backend::render_core::pod_dots::{DotShape, PodBook, PodLook, evaluate_pods, instance_id, quad_screen_half};

const RING: [f32; 3] = [256.0, 32.0, 256.0];
const SIZE: (u32, u32) = (320, 180);

/// Every dot drawn whatever its distance (thinning is `dots_for`'s own test).
fn look(budget: u32) -> PodLook {
    PodLook { on: true, dots_max: 30, budget, full_vox: 1.0e6, dot_vox: 0.1, flying_spread_vox: 2.0, settled_spread_vox: 3.0, rgb: [0.5; 3], shape: DotShape::Disc }
}

/// The game's 45-degree pitch, looking at the middle of the ring from 60 voxels.
fn view() -> CoreView {
    CoreCamera::perspective([128.0, 8.0, 128.0], 25.0, 45.0, 35.0, 60.0).view(SIZE)
}

fn dots(book: &PodBook, id: u64) -> Vec<Instance> {
    let mut out = Vec::new();
    evaluate_pods(book, &view(), RING, false, &mut out);
    let mut mine: Vec<Instance> = out.into_iter().filter(|i| i.id == instance_id(id)).collect();
    mine.sort_by_key(|i| i.slot);
    mine
}

fn book(look: PodLook, pods: &[Pod]) -> PodBook {
    let mut b = PodBook::default();
    b.set_look(look);
    b.take(pods);
    b
}

#[test]
fn one_head_lost_removes_one_dot_and_the_rest_stay_where_they_were() {
    let pod = |count| Pod { id: 17, at: [128.0, 8.0, 128.0], count, flying: true, crown: None };
    let ten = dots(&book(look(1000), &[pod(10)]), 17);
    let nine = dots(&book(look(1000), &[pod(9)]), 17);
    assert_eq!((ten.len(), nine.len()), (10, 9), "a dot a head");
    for (a, b) in nine.iter().zip(&ten) {
        assert_eq!((a.slot, a.p.pos), (b.slot, b.p.pos), "a surviving dot moved");
    }
    // Over the cap a pod draws the cap.
    assert_eq!(dots(&book(look(1000), &[pod(400)]), 17).len(), 30);
}

#[test]
fn the_swarms_budget_goes_to_the_nearest_pod_first() {
    // The camera looks at (128, 8, 128) from the side the yaw puts it; the near pod sits at the
    // focus, the far one well behind it along the view.
    let v = view();
    let back = [v.forward[0] * 40.0, v.forward[1] * 40.0, v.forward[2] * 40.0];
    let near = Pod { id: 2, at: [128.0, 8.0, 128.0], count: 20, flying: true, crown: None };
    let far = Pod { id: 1, at: [128.0 + back[0], 8.0 + back[1], 128.0 + back[2]], count: 20, flying: true, crown: None };
    let b = book(look(25), &[far, near]);
    let mut out = Vec::new();
    let counts = evaluate_pods(&b, &v, RING, false, &mut out);
    let of = |id| out.iter().filter(|i| i.id == instance_id(id)).count();
    assert_eq!((of(2), of(1)), (20, 5), "{counts:?}");
    assert_eq!((counts.submitted, counts.capped), (25, 15));
}

#[test]
fn a_pod_out_of_view_draws_nothing_and_a_settled_one_keeps_to_its_spread() {
    let v = view();
    let behind = [128.0 - v.forward[0] * 90.0, 8.0, 128.0 - v.forward[2] * 90.0];
    assert!(dots(&book(look(1000), &[Pod { id: 5, at: behind, count: 12, flying: true, crown: None }]), 5).is_empty());
    let at = [128.0, 8.0, 128.0];
    let settled = dots(&book(look(1000), &[Pod { id: 6, at, count: 30, flying: false, crown: None }]), 6);
    assert_eq!(settled.len(), 30);
    for d in &settled {
        let o = [d.p.pos[0] - at[0], d.p.pos[1] - at[1], d.p.pos[2] - at[2]];
        assert!((o[0] * o[0] + o[2] * o[2]).sqrt() <= 3.0 + 1e-3 && o[1].abs() <= 1.5 + 1e-3, "{o:?}");
    }
}

#[test]
fn off_draws_no_swarm() {
    let off = PodLook { on: false, ..look(1000) };
    assert!(dots(&book(off, &[Pod { id: 3, at: [128.0, 8.0, 128.0], count: 12, flying: true, crown: None }]), 3).is_empty());
}

#[test]
fn pod_instances_carry_the_chosen_shape_while_particles_stay_discs() {
    assert_eq!(PodLook::default().shape, DotShape::Disc);
    let pod = Pod { id: 9, at: [128.0, 8.0, 128.0], count: 8, flying: true, crown: None };

    let mut p_book = ParticleBook::default();
    let mut p_look = ParticleLook { fade_s: 0.0, max: 64, ..ParticleLook::default() };
    p_look.kinds[kind_index(Kind::Probe)] = true;
    p_book.set_look(p_look);
    let emitter = Emitter {
        id: EmitterId(1),
        kind: Kind::Probe,
        class: Class::Event,
        seed: 7,
        schedule: Schedule::Once { life_s: 10.0 },
        start_s: 0.0,
        stop_s: None,
        weight: 1.0,
        anchor: [128.0, 8.0, 128.0],
        to: [1.0, 1.0, 1.0],
        path: None,
        count: 6,
        size_vox: 0.5,
        bound_vox: 3.0,
        tone: 0,
    };
    p_book.take(&Packet { generation: 1, sim_s: 1.0, emitters: &[emitter], paths: &[] });
    p_book.take(&Packet { generation: 1, sim_s: 2.0, emitters: &[emitter], paths: &[] });

    let base_dots = dots(&book(look(1000), &[pod]), 9);
    assert_eq!(base_dots.len(), 8);

    for (shape, code) in [(DotShape::Disc, 0), (DotShape::Square, 1), (DotShape::Cube, 2)] {
        let mut out = Vec::new();
        evaluate(&p_book, &view(), RING, &mut out);
        let n_part = out.len();
        assert!(n_part > 0, "fixture: live particles");
        assert!(out.iter().all(|i| i.shape == DotShape::Disc && i.shape.code() == 0));

        let pod_look = PodLook { shape, ..look(1000) };
        evaluate_pods(&book(pod_look, &[pod]), &view(), RING, false, &mut out);
        assert_eq!(out.len(), n_part + 8);
        assert!(out[..n_part].iter().all(|i| i.shape == DotShape::Disc));

        let mut mine: Vec<&Instance> = out[n_part..].iter().collect();
        mine.sort_by_key(|i| i.slot);
        for (got, want) in mine.iter().zip(&base_dots) {
            assert_eq!(got.shape, shape);
            assert_eq!(got.shape.code(), code);
            assert_eq!((got.slot, got.p.pos, got.p.radius, got.p.rgb, got.p.alpha), (want.slot, want.p.pos, want.p.radius, want.p.rgb, want.p.alpha));
        }
    }
}

#[test]
fn cube_billboard_quad_covers_its_projection_and_clamps_subpixel_to_one_pixel() {
    let screen = (1920, 1080);
    let views = [
        CoreCamera::perspective([128.0, 8.0, 128.0], 25.0, 45.0, 35.0, 20.0).view(screen),
        CoreCamera::perspective([128.0, 8.0, 128.0], 70.0, 75.0, 60.0, 6.0).view(screen),
        CoreCamera::perspective([128.0, 8.0, 128.0], 140.0, 12.0, 45.0, 14.0).view(screen),
        CoreCamera::perspective([128.0, 8.0, 128.0], 25.0, 35.0, 40.0, 30.0)
            .view(screen)
            .with_bend(Bend { at: [128.0, 128.0], k: 1.0e-3, flat: 4.0 }),
        CoreCamera::orthographic([128.0, 8.0, 128.0], 35.0, 45.0, 24.0).view(screen),
        CoreView::oblique(4, 2, 320, 0.0, 0.0, 1.0, screen),
    ];
    let pods = [
        Pod { id: 1, at: [128.0, 8.0, 128.0], count: 16, flying: true, crown: None },
        Pod { id: 2, at: [122.0, 11.0, 124.0], count: 16, flying: true, crown: None },
        Pod { id: 3, at: [134.0, 6.0, 133.0], count: 16, flying: false, crown: Some([3.0, 2.0]) },
    ];
    let cube_look = PodLook { dot_vox: 0.25, flying_spread_vox: 3.0, shape: DotShape::Cube, ..look(1000) };
    let b = book(cube_look, &pods);

    for (vi, v) in views.iter().enumerate() {
        let mut out = Vec::new();
        evaluate_pods(&b, v, RING, false, &mut out);
        assert!(!out.is_empty(), "view {vi} saw no cube dots");
        for inst in &out {
            let (centre_px, half) = quad_screen_half(inst, v, screen, 64.0).expect("submitted dot in front of camera");
            let bc = v.bend.bent(inst.p.pos);
            let h = inst.p.radius;
            for sx in [-1.0f32, 1.0] {
                for sy in [-1.0f32, 1.0] {
                    for sz in [-1.0f32, 1.0] {
                        let corner = [bc[0] + sx * h, bc[1] + sy * h, bc[2] + sz * h];
                        let q = v.project(corner, screen).expect("cube corner in front of camera");
                        let dx = (q[0] - centre_px[0]).abs();
                        let dy = (q[1] - centre_px[1]).abs();
                        assert!(
                            dx <= half - 0.45 && dy <= half - 0.45,
                            "view {vi}: cube corner {corner:?} projected to ({:.2}, {:.2}), outside half {half:.2} round {centre_px:?}",
                            q[0],
                            q[1]
                        );
                    }
                }
            }
        }
    }

    // Sub-pixel far cube and square both clamp to a 1x1 full-pixel quad (`half == 0.5`).
    let far_view = CoreCamera::perspective([128.0, 8.0, 128.0], 25.0, 45.0, 45.0, 2000.0).view(SIZE);
    for shape in [DotShape::Square, DotShape::Cube] {
        let far_book = book(PodLook { dot_vox: 0.25, shape, ..look(100) }, &[pods[0]]);
        let mut far_out = Vec::new();
        evaluate_pods(&far_book, &far_view, RING, false, &mut far_out);
        assert!(!far_out.is_empty());
        let (_, half) = quad_screen_half(&far_out[0], &far_view, SIZE, 64.0).unwrap();
        assert!((half - 0.5).abs() < 1e-6, "{shape:?} sub-pixel quad half {half} != 0.5");
    }
}
