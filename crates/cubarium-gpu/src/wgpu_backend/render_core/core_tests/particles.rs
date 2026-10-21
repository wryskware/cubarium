//! PARTICLE-TESTS: independent checks of PARTICLE-CORE (RENDER-FX-PLAN slice P1,
//! `design/render-particles-2026-10-21.md` §3.2, revised after Astra's review). Expectations are
//! the plan's laws worked by hand on tiny explicit fixtures: retirement by omission, a generation
//! clearing everything, the renderer's budget multiplier from 0 eased in sim seconds, trim order,
//! count-independent slot phase, lap copies from `bound_vox`, `max` over submitted instances, a
//! stable back-to-front order, the revision's idleness, and on the GPU (96 x 64) the water entry
//! depth in the visibility test and the slicer's cut flag. Every
//! knob here is the test's own (explicit [`ParticleLook`] values), never the shipped defaults.
//! A child of `core_tests`, sharing its rig; the GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::particles::{Class, Emitter, EmitterId, Kind, Packet, Schedule};
use crate::wgpu_backend::render_core::particles::{Instance, ParticleBook, ParticleLook, evaluate, kind_index};
use crate::wgpu_backend::render_core::camera::basis;
use crate::wgpu_backend::render_core::{MESH_4X, Primary};

// --- fixtures ---------------------------------------------------------------------------------

/// The CPU tests' ring: 64 voxels round, 32 tall, 32 deep.
const RING: [f32; 3] = [64.0, 32.0, 32.0];
const SMALL: (u32, u32) = (160, 90);

/// Probe drawn, everything else off; the test's own budget numbers.
fn look(max: u32, fade_s: f32) -> ParticleLook {
    let mut kinds = [false; 6];
    kinds[kind_index(Kind::Probe)] = true;
    ParticleLook { on: true, max, soft_share: 1.0, fade_s, kinds, ..ParticleLook::default() }
}

fn book(look: ParticleLook) -> ParticleBook {
    let mut b = ParticleBook::default();
    b.set_look(look);
    b
}

/// A Probe emitter: specks wandering 0.5 voxels round `anchor`.
fn probe(id: u64, class: Class, start_s: f64, schedule: Schedule, count: u16, anchor: [f32; 3]) -> Emitter {
    Emitter {
        id: EmitterId(id),
        kind: Kind::Probe,
        class,
        seed: 0x5EED_0000 ^ id as u32,
        schedule,
        start_s,
        stop_s: None,
        weight: 1.0,
        anchor,
        to: [0.5, 0.5, 0.5],
        path: None,
        count,
        size_vox: 0.4,
        bound_vox: 1.5,
        tone: 0,
    }
}

const REPEAT: Schedule = Schedule::Repeat { period_s: 1.0, life_s: 1.0 };

fn take(b: &mut ParticleBook, generation: u64, sim_s: f64, emitters: &[Emitter]) {
    b.take(&Packet { generation, sim_s, emitters, paths: &[] });
}

/// Straight down at `focus`, orthographic, `height` voxels tall at 160 x 90: x is the picture's
/// horizontal, spanning `focus.x ± height * 16 / 9 / 2`.
fn down(focus: Vec3, height: f32) -> CoreView {
    CoreCamera::orthographic(focus, 0.0, 90.0, height).view(SMALL)
}

/// A view seeing x 14..50 round the middle of the CPU ring (no seam in sight).
fn middle() -> CoreView {
    down([32.0, 10.0, 16.0], 20.0)
}

fn eval(b: &ParticleBook, view: &CoreView) -> Vec<Instance> {
    let mut out = Vec::new();
    evaluate(b, view, RING, &mut out);
    out
}

fn of(inst: &[Instance], id: u64) -> Vec<Instance> {
    inst.iter().filter(|i| i.id == EmitterId(id)).copied().collect()
}

fn budget(b: &ParticleBook, id: u64) -> Option<f32> {
    b.budgets().into_iter().find(|(e, _)| *e == EmitterId(id)).map(|(_, v)| v)
}

// --- retirement and generations ---------------------------------------------------------------

/// Left out of a packet, a repeating emitter stops its births at that packet's sim seconds and
/// its live particles finish their lives unmoved; at the end of the last life it is dropped.
/// With life = period = 1 s every slot always has a particle while emitting; retired at 10 s,
/// at 10.5 s exactly the slots born after 9.5 s survive (about half), each the same particle
/// the still-emitting emitter shows, and nothing is new; from 11 s nothing is held or drawn.
#[test]
fn a_retired_emitter_finishes_its_particles_then_is_dropped() {
    let e = probe(1, Class::Event, 0.0, REPEAT, 16, [32.0, 10.0, 16.0]);
    let (mut gone, mut kept) = (book(look(256, 1.0)), book(look(256, 1.0)));
    for t in [0.0, 1.0, 2.0, 9.0] {
        take(&mut gone, 1, t, &[e]);
        take(&mut kept, 1, t, &[e]);
    }
    take(&mut gone, 1, 10.0, &[]);
    take(&mut kept, 1, 10.0, &[e]);
    let view = middle();
    assert_eq!(eval(&gone, &view), eval(&kept, &view), "retiring changed the particles alive at the retiring packet");

    take(&mut gone, 1, 10.5, &[]);
    take(&mut kept, 1, 10.5, &[e]);
    let (g, k) = (eval(&gone, &view), eval(&kept, &view));
    assert_eq!(k.len(), 16, "life = period: every slot of an emitting emitter has a particle");
    assert!(!g.is_empty(), "a retired emitter's particles vanished mid-life");
    assert!(g.len() < k.len(), "a retired emitter kept giving births ({} of {} slots alive)", g.len(), k.len());
    for i in &g {
        assert!(k.contains(i), "retired slot {} is not the particle it was ({i:?})", i.slot);
    }
    assert_eq!(gone.len(), 1, "the retiring emitter was dropped while particles live");

    take(&mut gone, 1, 10.99, &[]);
    take(&mut gone, 1, 11.0, &[]);
    assert!(eval(&gone, &view).is_empty(), "a retired emitter lived past its last birth's life");
    assert_eq!(gone.len(), 0, "a retired emitter was held after its last particle died");
    take(&mut gone, 1, 50.0, &[]);
    assert_eq!(gone.len(), 0);
}

/// A one-shot cohort retired mid-life lives its whole life, then goes.
#[test]
fn a_retired_one_shot_cohort_lives_its_whole_life() {
    let e = probe(1, Class::Event, 0.0, Schedule::Once { life_s: 4.0 }, 6, [32.0, 10.0, 16.0]);
    let (mut gone, mut kept) = (book(look(256, 1.0)), book(look(256, 1.0)));
    for t in [0.0, 1.0] {
        take(&mut gone, 1, t, &[e]);
        take(&mut kept, 1, t, &[e]);
    }
    take(&mut gone, 1, 1.5, &[]);
    take(&mut kept, 1, 1.5, &[e]);
    let view = middle();
    for t in [2.0, 3.0, 3.9] {
        take(&mut gone, 1, t, &[]);
        take(&mut kept, 1, t, &[e]);
        let g = eval(&gone, &view);
        assert_eq!(g.len(), 6, "at {t} s a retired cohort lost particles before their life ended");
        assert_eq!(g, eval(&kept, &view), "at {t} s retiring moved the cohort");
    }
    take(&mut gone, 1, 4.01, &[]);
    assert!(eval(&gone, &view).is_empty() && gone.is_empty(), "a retired cohort outlived its life");
}

/// A new generation clears everything at once: no retiring fade for the old world's emitters,
/// and an emitter of the same id in the new world is admitted afresh (budget 0, nothing drawn).
#[test]
fn a_new_generation_clears_everything() {
    let e = probe(7, Class::Event, 0.0, REPEAT, 8, [32.0, 10.0, 16.0]);
    let mut b = book(look(256, 1.0));
    for t in [0.0, 1.0, 2.0] {
        take(&mut b, 1, t, &[e]);
    }
    assert!(!eval(&b, &middle()).is_empty());
    take(&mut b, 2, 2.1, &[]);
    assert!(b.is_empty() && eval(&b, &middle()).is_empty(), "the old generation's emitters survived a new generation");

    let mut b2 = book(look(256, 1.0));
    for t in [0.0, 1.0, 2.0] {
        take(&mut b2, 1, t, &[e]);
    }
    take(&mut b2, 2, 2.1, &[e]);
    assert_eq!(budget(&b2, 7), Some(0.0), "an emitter carried across a generation kept its budget");
    assert!(eval(&b2, &middle()).is_empty(), "a freshly admitted emitter drew at once");
}

/// An id that comes back after its retirement ended is a new admission: its budget starts at 0,
/// not where it left off.
#[test]
fn an_id_readmitted_after_retirement_restarts_its_budget_at_zero() {
    let e = probe(3, Class::Stream, 0.0, REPEAT, 8, [32.0, 10.0, 16.0]);
    let mut b = book(look(256, 2.0));
    for t in [0.0, 1.0, 2.0, 3.0] {
        take(&mut b, 1, t, &[e]);
    }
    assert_eq!(budget(&b, 3), Some(1.0));
    take(&mut b, 1, 3.5, &[]);
    take(&mut b, 1, 5.0, &[]);
    assert!(b.is_empty(), "the retired emitter outlived its particles");
    take(&mut b, 1, 6.0, &[e]);
    assert_eq!(budget(&b, 3), Some(0.0), "a re-admitted id restarted at its old budget");
    assert!(eval(&b, &middle()).is_empty(), "a re-admitted id drew before easing in");
    take(&mut b, 1, 7.0, &[e]);
    let v = budget(&b, 3).unwrap();
    assert!((v - 0.5).abs() < 1e-5, "1 s of a 2 s fade gave budget {v}");
}

// --- the budget -------------------------------------------------------------------------------

/// The budget multiplier eases on sim time: a paused clock (the same sim seconds, frame after
/// frame) holds it and the instances exactly; 1 s in one step or in ten gives the same value;
/// it reaches 1 at `fade_s` and stays (a finite end).
#[test]
fn the_budget_eases_in_sim_seconds_and_a_pause_holds_it() {
    let e = probe(1, Class::Event, 0.0, REPEAT, 8, [32.0, 10.0, 16.0]);
    let (mut a, mut c) = (book(look(256, 4.0)), book(look(256, 4.0)));
    take(&mut a, 1, 0.0, &[e]);
    take(&mut c, 1, 0.0, &[e]);
    assert_eq!(budget(&a, 1), Some(0.0), "a new emitter's budget does not start at 0");
    take(&mut a, 1, 1.0, &[e]);
    let held = eval(&a, &middle());
    assert!(!held.is_empty());
    let rev = a.revision();
    for _ in 0..30 {
        take(&mut a, 1, 1.0, &[e]);
    }
    assert_eq!(budget(&a, 1), Some(0.25), "frames at a paused clock moved the budget");
    assert_eq!(eval(&a, &middle()), held, "the same sim seconds gave different instances");
    assert_eq!(a.revision(), rev, "a repeated packet bumped the revision");

    for i in 1..=10 {
        take(&mut c, 1, f64::from(i) * 0.1, &[e]);
    }
    let v = budget(&c, 1).unwrap();
    assert!((v - 0.25).abs() < 1e-5, "1 s in ten frames gave {v}, not the 0.25 one frame gives");

    take(&mut a, 1, 4.0, &[e]);
    assert_eq!(budget(&a, 1), Some(1.0), "4 s of a 4 s fade is not 1");
    take(&mut a, 1, 100.0, &[e]);
    assert_eq!(budget(&a, 1), Some(1.0), "the budget did not stay at its end");
}

/// Over the budget, emitters are kept by class (Event, then Stream, then Ambient) and, within a
/// class, the newest; the rest are not admitted. Admitted slots never pass `max`.
#[test]
fn the_budget_keeps_by_class_then_newest() {
    let at = [32.0, 10.0, 16.0];
    let mut b = book(look(8, 1.0));
    let es = [
        probe(1, Class::Ambient, 0.0, REPEAT, 4, at),
        probe(2, Class::Stream, 0.0, REPEAT, 4, at),
        probe(3, Class::Event, 0.0, REPEAT, 4, at),
    ];
    take(&mut b, 1, 0.0, &es);
    let ids: Vec<u64> = b.budgets().iter().map(|(e, _)| e.0).collect();
    assert_eq!(ids, vec![2, 3], "kept {ids:?}, not the event and the stream");

    let mut b = book(look(8, 1.0));
    let es = [
        probe(1, Class::Stream, 0.0, REPEAT, 4, at),
        probe(2, Class::Stream, 0.5, REPEAT, 4, at),
        probe(3, Class::Stream, 1.0, REPEAT, 4, at),
    ];
    take(&mut b, 1, 1.0, &es);
    let ids: Vec<u64> = b.budgets().iter().map(|(e, _)| e.0).collect();
    assert_eq!(ids, vec![2, 3], "kept {ids:?}, not the two newest");
}

/// Trimming fades: an admitted ambient emitter pushed over the budget by a new event eases down
/// in sim time (half way after half its fade), keeps its count and every surviving slot's place,
/// and holds its slots until it is out, so the newcomer is admitted only then, at 0. The kept
/// event's particles are exactly what they are alone.
#[test]
fn trimming_fades_and_never_moves_a_survivor() {
    let at = [32.0, 10.0, 16.0];
    let e1 = probe(1, Class::Event, 0.0, REPEAT, 4, at);
    let amb = probe(2, Class::Ambient, 0.0, REPEAT, 4, [30.0, 10.0, 18.0]);
    let e2 = probe(3, Class::Event, 2.0, REPEAT, 4, [34.0, 10.0, 14.0]);
    let mut b = book(look(8, 2.0));
    let (mut alone_a, mut alone_e) = (book(look(8, 2.0)), book(look(8, 2.0)));
    for t in [0.0, 2.0] {
        take(&mut b, 1, t, &[e1, amb]);
        take(&mut alone_a, 1, t, &[amb]);
        take(&mut alone_e, 1, t, &[e1]);
    }
    assert_eq!((budget(&b, 1), budget(&b, 2)), (Some(1.0), Some(1.0)));
    take(&mut b, 1, 2.0, &[e1, amb, e2]);
    assert_eq!(budget(&b, 2), Some(1.0), "the trimmed emitter was cut without sim time passing");
    assert_eq!(budget(&b, 3), None, "the newcomer was admitted over max");

    take(&mut b, 1, 3.0, &[e1, amb, e2]);
    take(&mut alone_a, 1, 3.0, &[amb]);
    take(&mut alone_e, 1, 3.0, &[e1]);
    let v = budget(&b, 2).expect("the trimmed emitter was dropped before fading out");
    assert!((v - 0.5).abs() < 1e-5, "1 s into a 2 s fade the trimmed budget is {v}");
    assert_eq!(budget(&b, 3), None, "the newcomer took slots the fading emitter still holds");
    let view = middle();
    let (got, ref_a, ref_e) = (eval(&b, &view), eval(&alone_a, &view), eval(&alone_e, &view));
    let got_a = of(&got, 2);
    assert_eq!(got_a.len(), ref_a.len(), "trimming changed how many of its slots draw");
    for (g, r) in got_a.iter().zip(&ref_a) {
        assert_eq!((g.slot, g.lap, g.p.pos), (r.slot, r.lap, r.p.pos), "trimming moved a slot");
        assert!((g.p.alpha - 0.5 * r.p.alpha).abs() < 1e-6, "slot {}: alpha {} is not half of {}", g.slot, g.p.alpha, r.p.alpha);
    }
    assert_eq!(of(&got, 1), ref_e, "the kept event is not what it is alone");

    let mut first = None;
    for t in [4.0, 5.0, 6.0, 7.0] {
        take(&mut b, 1, t, &[e1, amb, e2]);
        let held: u32 = b.budgets().iter().map(|(id, _)| [e1, amb, e2].iter().find(|e| e.id == *id).unwrap().count as u32).sum();
        assert!(held <= 8, "at {t} s {held} slots are admitted over max 8");
        if first.is_none() {
            first = budget(&b, 3).map(|v| (t, v));
        }
    }
    let (t, v) = first.expect("the newcomer was never admitted once the trimmed emitter faded out");
    assert_eq!(v, 0.0, "the newcomer was admitted at {t} s with budget {v}, not 0");
}

// --- slots ------------------------------------------------------------------------------------

/// A slot's particle depends on (seed, slot) and the clock only: raising or lowering `count`
/// leaves the slots that stay exactly where they were, and two emitters differing only in id
/// draw the same particles.
#[test]
fn count_and_id_never_move_a_slot() {
    let at = [32.0, 10.0, 16.0];
    let few = probe(1, Class::Stream, 0.0, REPEAT, 4, at);
    let many = Emitter { count: 12, ..few };
    let mut b = book(look(256, 1.0));
    for t in [0.0, 1.0, 5.3] {
        take(&mut b, 1, t, &[few]);
    }
    let before = eval(&b, &middle());
    assert_eq!(before.len(), 4);
    take(&mut b, 1, 5.3, &[many]);
    let after = eval(&b, &middle());
    assert_eq!(after.len(), 12);
    for i in &before {
        assert!(after.contains(i), "raising count moved slot {}", i.slot);
    }
    take(&mut b, 1, 5.3, &[Emitter { count: 2, ..few }]);
    let fewer = eval(&b, &middle());
    assert_eq!(fewer.len(), 2);
    for i in &fewer {
        assert!(before.contains(i), "lowering count moved slot {}", i.slot);
    }

    let twin = Emitter { id: EmitterId(99), ..few };
    let mut b = book(look(256, 1.0));
    for t in [0.0, 1.0, 5.3] {
        take(&mut b, 1, t, &[few, twin]);
    }
    let all = eval(&b, &middle());
    let pos = |id| -> Vec<(u32, [f32; 3])> { of(&all, id).iter().map(|i| (i.slot, i.p.pos)).collect() };
    let (mut a, mut c) = (pos(1), pos(99));
    a.sort_by_key(|p| p.0);
    c.sort_by_key(|p| p.0);
    assert_eq!(a, c, "the id changed the particles (it is identity, not look)");
}

// --- laps and the cap -------------------------------------------------------------------------

/// The x of each submitted copy of a one-slot, still emitter at `anchor_x` seen by `view`.
fn copies(view: &CoreView, anchor_x: f32) -> Vec<(i32, f32)> {
    let mut e = probe(1, Class::Event, 0.0, Schedule::Once { life_s: 100.0 }, 1, [anchor_x, 10.0, 16.0]);
    e.to = [0.0; 3];
    e.bound_vox = 0.5;
    let mut b = book(look(256, 1.0));
    take(&mut b, 1, 0.0, &[e]);
    take(&mut b, 1, 50.0, &[e]);
    let mut v: Vec<(i32, f32)> = eval(&b, view).iter().map(|i| (i.lap, i.p.pos[0])).collect();
    v.sort_by_key(|c| c.0);
    v
}

/// Every lap copy the view sees is submitted once, at anchor + lap * W, across x = 0 and x = W
/// and at far zoom; none it cannot see. Worked by hand from the straight-down views' x spans
/// (anchors at least 5 voxels from any edge of the picture).
#[test]
fn lap_copies_appear_once_per_visible_lap_across_the_seam() {
    // x -17.8 .. 17.8 round the seam at 0.
    let seam0 = down([0.0, 10.0, 16.0], 20.0);
    // x 46.2 .. 81.8 round the seam at W.
    let seam_w = down([64.0, 10.0, 16.0], 20.0);
    // x -64 .. 64.
    let wide = down([0.0, 10.0, 16.0], 72.0);
    // x -266.7 .. 266.7: nine laps.
    let far = down([0.0, 10.0, 16.0], 300.0);
    let cases: [(&str, &CoreView, f32, Vec<i32>); 9] = [
        ("seam 0, just past it", &seam0, 1.0, vec![0]),
        ("seam 0, just before it", &seam0, 63.0, vec![-1]),
        ("seam 0, out of sight", &seam0, 32.0, vec![]),
        ("seam W, just past it", &seam_w, 1.0, vec![1]),
        ("seam W, just before it", &seam_w, 63.0, vec![0]),
        ("wide, x 10", &wide, 10.0, vec![-1, 0]),
        ("wide, x 40", &wide, 40.0, vec![-1, 0]),
        ("far, x 5", &far, 5.0, (-4..=4).collect()),
        ("far, x 59", &far, 59.0, (-5..=3).collect()),
    ];
    for (name, view, x, laps) in cases {
        let got = copies(view, x);
        let want: Vec<(i32, f32)> = laps.iter().map(|&l| (l, x + l as f32 * RING[0])).collect();
        assert_eq!(got.len(), want.len(), "{name}: copies {got:?}, wanted {want:?}");
        for (g, w) in got.iter().zip(&want) {
            assert!(g.0 == w.0 && (g.1 - w.1).abs() < 1e-3, "{name}: copies {got:?}, wanted {want:?}");
        }
    }
}

/// `max` caps the submitted (emitter, slot, lap) instances after lap expansion, and what it
/// drops is the lowest class's: an event's copies all stay while an ambient's are cut.
#[test]
fn max_caps_submitted_instances_after_lap_copies() {
    let far = down([0.0, 10.0, 16.0], 300.0);
    let mk = |id, class| {
        let mut e = probe(id, class, 0.0, Schedule::Once { life_s: 100.0 }, 5, [5.0, 10.0, 16.0]);
        e.to = [0.3, 0.0, 0.3];
        e.bound_vox = 1.0;
        e
    };
    let (ev, amb) = (mk(1, Class::Event), mk(2, Class::Ambient));
    // 2 x 5 slots admitted under max 60; each slot has 9 copies in view: 90 > 60.
    let mut b = book(look(60, 1.0));
    take(&mut b, 1, 0.0, &[ev, amb]);
    take(&mut b, 1, 50.0, &[ev, amb]);
    assert_eq!(b.budgets().len(), 2);
    let mut out = Vec::new();
    let counts = evaluate(&b, &far, RING, &mut out);
    assert_eq!(out.len(), 60, "submitted {} instances under max 60", out.len());
    assert_eq!(counts.submitted, 60);
    assert_eq!(counts.submitted + counts.capped, 90, "{counts:?}: 10 slots x 9 laps is 90 copies");
    assert_eq!(of(&out, 1).len(), 45, "the cap dropped an event's copies before the ambient's");
    let mut keys: Vec<(u64, u32, i32)> = out.iter().map(|i| (i.id.0, i.slot, i.lap)).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 60, "an (emitter, slot, lap) instance was submitted twice");
}

// --- order ------------------------------------------------------------------------------------

/// Instances are back to front by view depth, ties by (id, slot, lap), and the list does not
/// depend on the packet's emitter order: shuffled packets give the identical list, the cap
/// biting included. Twins (same seed and place, different ids) and lap copies seen straight
/// down tie exactly in depth.
#[test]
fn order_is_back_to_front_with_stable_ties_whatever_the_packet_order() {
    let cam = CoreCamera::perspective([32.0, 6.0, 16.0], 30.0, 40.0, 50.0, 40.0);
    let tilted = cam.view(SMALL);
    let wide = down([0.0, 10.0, 16.0], 72.0);
    let mut es = Vec::new();
    for i in 0..6u64 {
        let class = [Class::Event, Class::Stream, Class::Ambient][i as usize % 3];
        es.push(probe(10 + i, class, 0.1 * i as f64, REPEAT, 6, [26.0 + 2.0 * i as f32, 6.0, 14.0 + i as f32]));
    }
    let twin = Emitter { id: EmitterId(40), ..es[0] };
    es.push(twin);
    for (name, view, max) in [("tilted", &tilted, 256), ("wide, capped", &wide, 40)] {
        let mut lists = Vec::new();
        let mut order: Vec<usize> = (0..es.len()).collect();
        let mut seed = 0x9E37_79B9u32;
        for round in 0..5 {
            if round > 0 {
                for i in (1..order.len()).rev() {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    order.swap(i, (seed >> 8) as usize % (i + 1));
                }
            }
            let packet: Vec<Emitter> = order.iter().map(|&i| es[i]).collect();
            let mut b = book(look(max, 1.0));
            for t in [0.0, 1.0, 2.0, 3.7] {
                take(&mut b, 1, t, &packet);
            }
            lists.push(eval(&b, view));
        }
        assert!(lists[0].len() > 10, "{name}: too few instances to check an order");
        for (r, l) in lists.iter().enumerate().skip(1) {
            assert_eq!(l, &lists[0], "{name}: shuffle {r} changed the instance list");
        }
        let (f, _, _) = if name == "tilted" { cam.basis() } else { basis(0.0, 90.0) };
        let depth = |i: &Instance| dot(i.p.pos, f);
        let mut ties = 0;
        for pair in lists[0].windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let (da, db) = (depth(a), depth(b));
            assert!(da >= db - 1e-3, "{name}: {a:?} is drawn before the farther {b:?}");
            if da == db {
                ties += 1;
                assert!((a.id, a.slot, a.lap) < (b.id, b.slot, b.lap), "{name}: tie out of (id, slot, lap) order: {a:?} {b:?}");
            }
        }
        assert!(ties > 0, "{name}: the fixture has no depth ties to check");
    }
}

// --- the revision -----------------------------------------------------------------------------

/// The revision is idle while nothing is live (an empty scene, or emitters whose kind is off),
/// bumps on every packet that moves a live particle, not on a repeat of the same sim seconds,
/// bumps once more when the last particle goes (so that frame is drawn), then is idle.
#[test]
fn the_revision_is_idle_without_live_particles_and_bumps_while_they_move() {
    let e = probe(1, Class::Event, 0.0, REPEAT, 4, [32.0, 10.0, 16.0]);

    let mut empty = book(look(256, 1.0));
    let r0 = empty.revision();
    for t in 0..20 {
        take(&mut empty, 1, f64::from(t) * 0.25, &[]);
    }
    assert_eq!(empty.revision(), r0, "an empty scene bumped the revision");

    let mut off = book(ParticleLook { kinds: [false; 6], ..look(256, 1.0) });
    let r0 = off.revision();
    for t in 0..20 {
        take(&mut off, 1, f64::from(t) * 0.25, &[e]);
    }
    assert_eq!(off.revision(), r0, "emitters of a kind that is off bumped the revision");

    let mut b = book(look(256, 1.0));
    take(&mut b, 1, 0.0, &[e]);
    let mut last = b.revision();
    for t in [0.5, 1.0, 1.25] {
        take(&mut b, 1, t, &[e]);
        assert_ne!(b.revision(), last, "at {t} s a live particle moved without a bump");
        last = b.revision();
        take(&mut b, 1, t, &[e]);
        assert_eq!(b.revision(), last, "a repeat of {t} s bumped the revision");
    }
    for t in [1.5, 2.0] {
        take(&mut b, 1, t, &[]);
        assert_ne!(b.revision(), last, "at {t} s a retiring particle moved without a bump");
        last = b.revision();
    }
    take(&mut b, 1, 2.6, &[]);
    assert!(b.is_empty());
    assert_ne!(b.revision(), last, "the last particle went without a bump: its last picture stays");
    let idle = b.revision();
    for t in [3.0, 4.0, 10.0] {
        take(&mut b, 1, t, &[]);
    }
    assert_eq!(b.revision(), idle, "the revision bumped with nothing live");
}

// --- the GPU pass -----------------------------------------------------------------------------

/// One Probe speck (tone 0: pale, coverage 0.8), still, `size_vox` across, at `at`.
fn speck(id: u64, at: [f32; 3]) -> Emitter {
    let mut e = probe(id, Class::Event, 0.0, Schedule::Once { life_s: 100.0 }, 1, at);
    e.to = [0.0; 3];
    e.size_vox = 1.5;
    e.bound_vox = 2.0;
    e
}

fn sky_core(rig: &Rig) -> RenderCore {
    let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    core.set_sky(SkyLook::default());
    core
}

/// Hand the renderer `emitters` (admitted at 0 s, at full budget by 50 s) under `pl`, in a new
/// generation so nothing from the last frame carries over.
fn particles(rig: &mut Rig, pl: ParticleLook, emitters: &[Emitter]) {
    rig.key += 1;
    rig.r.set_particle_look(pl);
    for t in [0.0, 50.0] {
        rig.r.set_particles(&Packet { generation: 1000 + rig.key, sim_s: t, emitters, paths: &[] });
    }
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p != q).count()
}

fn picture(rig: &Rig, core: &mut RenderCore, view: &CoreView, primary: Primary) -> Vec<u8> {
    let look = CoreLook { primary, aa: Antialias::None, ..CoreLook::default() };
    core.render(&rig.gpu, &rig.r, view, look, PIC).expect("core frame").0
}

/// A particle under water, above the floor, is hidden: the front depth is the nearer of the
/// scene's surface and the water's entry. Controls: the same particle in the dry world shows
/// (the floor is behind it), and one above the water shows. On the ray and mesh primaries.
#[test]
fn a_particle_under_water_above_the_floor_is_hidden() {
    let Some(mut rig) = rig() else { return };
    let mut pool = Scene::empty().floor();
    for z in 6..18 {
        for x in 12..28 {
            for y in 2..7 {
                water(&mut pool, x, y, z, 1.0);
            }
        }
    }
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 0.0, 50.0, 40.0, 25.0).view(PIC);
    let under = [speck(1, [20.0, 4.0, 12.0])];
    let over = [speck(2, [20.0, 9.0, 12.0])];
    for primary in [Primary::Ray, MESH_4X] {
        for (name, scene, es, hidden) in [
            ("dry, at y 4", Scene::empty().floor(), &under, false),
            ("wet, under the water at y 4", pool.clone(), &under, true),
            ("wet, above the water at y 9", pool.clone(), &over, false),
        ] {
            rig.load(&scene);
            let mut core = sky_core(&rig);
            particles(&mut rig, look(256, 1.0), &[]);
            let base = picture(&rig, &mut core, &view, primary);
            particles(&mut rig, look(256, 1.0), es);
            let n = differing(&picture(&rig, &mut core, &view, primary), &base);
            if hidden {
                assert_eq!(n, 0, "{primary:?} {name}: {n} pixels drawn behind the water");
            } else {
                assert!(n > 4, "{primary:?} {name}: the speck did not draw ({n} px)");
            }
        }
    }
    rig.no_errors();
}

/// The slicer clips only when it cuts: a particle above the world's top (24) draws with no
/// slice and with a slice above the world (the top passed is the world's, the flag says no
/// cut); a cut at level 9 hides it. (Below a cut, drawn: `particle_core`'s cut test.)
#[test]
fn the_slicer_clips_only_an_active_cut() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut core = sky_core(&rig);
    let at_high = [20.0, 27.0, 12.0];
    let high = [speck(1, at_high)];
    for (name, slice, es, at, drawn) in [
        ("no slice, above the world", None, &high, at_high, true),
        ("slice over the world, above it", Some(40), &high, at_high, true),
        ("cut at 9, above the world", Some(9), &high, at_high, false),
    ] {
        let mut c = CoreCamera::perspective(at, 0.0, 20.0, 40.0, 20.0);
        c.set_slice(slice);
        let view = c.view(PIC);
        particles(&mut rig, look(256, 1.0), &[]);
        let base = picture(&rig, &mut core, &view, Primary::Ray);
        particles(&mut rig, look(256, 1.0), es);
        let n = differing(&picture(&rig, &mut core, &view, Primary::Ray), &base);
        if drawn {
            assert!(n > 4, "{name}: the speck did not draw ({n} px)");
        } else {
            assert_eq!(n, 0, "{name}: {n} pixels drawn above the cut");
        }
    }
    rig.no_errors();
}
