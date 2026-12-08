//! RS-DRAW: the rimling's swarms as dots, on the CPU (no device): a pod draws one dot a head up
//! to its cap and keeps its slots in place as heads are lost (one head lost, one dot gone); the
//! swarms' own budget goes to the nearest pods first; a pod out of view draws nothing; a settled
//! pod's dots stay within its spread. Every knob is the test's own.
#![forbid(unsafe_code)]

use super::*;
use crate::particles::Pod;
use crate::wgpu_backend::render_core::particles::Instance;
use crate::wgpu_backend::render_core::pod_dots::{PodBook, PodLook, evaluate_pods, instance_id};

const RING: [f32; 3] = [256.0, 32.0, 256.0];
const SIZE: (u32, u32) = (320, 180);

/// Every dot drawn whatever its distance (thinning is `dots_for`'s own test).
fn look(budget: u32) -> PodLook {
    PodLook { on: true, dots_max: 30, budget, full_vox: 1.0e6, dot_vox: 0.1, flying_spread_vox: 2.0, settled_spread_vox: 3.0, rgb: [0.5; 3] }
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
