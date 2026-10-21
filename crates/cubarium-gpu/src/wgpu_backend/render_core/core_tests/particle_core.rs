//! PARTICLE-CORE: the particle pass's own checks (the independent PARTICLE-TESTS pass is
//! `particles.rs` beside this). Hand-built volumes and Probe emitters; never recorded pictures.
#![forbid(unsafe_code)]

use super::super::particles::{ParticleLook, kind_index};
use super::*;
use crate::voxel::PART_CROWN;
use crate::particles::{Class, Emitter, EmitterId, Kind, Packet, Schedule};

fn probe(id: u64, at: [f32; 3]) -> Emitter {
    Emitter {
        id: EmitterId(id),
        kind: Kind::Probe,
        class: Class::Event,
        seed: 3,
        schedule: Schedule::Once { life_s: 10.0 },
        start_s: 0.0,
        stop_s: None,
        weight: 1.0,
        anchor: at,
        to: [0.0; 3],
        path: None,
        count: 1,
        size_vox: 3.0,
        bound_vox: 3.0,
        // The dark opaque disc.
        tone: 2,
    }
}

fn look(probe: bool) -> ParticleLook {
    let mut l = ParticleLook { fade_s: 0.0, ..ParticleLook::default() };
    l.kinds[kind_index(Kind::Probe)] = probe;
    l
}

/// Send `emitters` at sim second 5 (age 0.5 of a 10 s life: fully in), twice: admitted at 0,
/// then at full budget. Each call is a new generation, so what an earlier call sent (which
/// would otherwise retire and finish its life) is gone.
fn send(rig: &mut Rig, emitters: &[Emitter]) {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let generation = GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for _ in 0..2 {
        rig.r.set_particles(&Packet { generation, sim_s: 5.0, emitters, paths: &[] });
    }
}

/// The core with the sky pass on (the particles draw over its picture), weather and bloom off.
fn sky_core(rig: &Rig) -> RenderCore {
    let mut core = rig.core();
    core.set_sky(SkyLook { on: true, weather: false, bloom: false, haze: HazeRule::WorldZ, ..SkyLook::default() });
    core
}

fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
    a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate().filter(|(_, (p, q))| p != q).map(|(i, _)| i).collect()
}

/// The floor and a wall across the strip at z 12, x 8..32, y 2..14.
fn walled() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 8..32 {
        for y in 2..14 {
            s.solid(x, y, 12, 2);
        }
    }
    s
}

fn front_view() -> CoreView {
    CoreCamera::orthographic([20.0, 8.0, 12.0], 0.0, 10.0, 24.0).view(PIC)
}

#[test]
fn particles_off_or_no_kind_drawn_change_nothing() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = sky_core(&rig);
    let views = [front_view(), CoreCamera::perspective([0.5, 4.0, 12.0], 37.0, 30.0, 40.0, 60.0).view(PIC)];
    for view in &views {
        let base = rig.shot(&mut core, view, plain()).rgba;
        let e = [probe(1, [20.0, 6.0, 6.0]), probe(2, [0.5, 4.0, 12.0])];
        rig.r.set_particle_look(look(false));
        send(&mut rig, &e);
        assert_eq!(rig.shot(&mut core, view, plain()).rgba, base, "Probe off");
        rig.r.set_particle_look(ParticleLook { on: false, ..look(true) });
        send(&mut rig, &e);
        assert_eq!(rig.shot(&mut core, view, plain()).rgba, base, "particles off");
        rig.r.set_particle_look(look(true));
        send(&mut rig, &e);
        assert_ne!(rig.shot(&mut core, view, plain()).rgba, base, "the control draws");
        send(&mut rig, &[]);
    }
    rig.no_errors();
}

#[test]
fn a_wall_hides_a_particle_behind_it_and_its_edge_errs_by_at_most_a_pixel() {
    let Some(mut rig) = rig() else { return };
    rig.load(&walled());
    let mut core = sky_core(&rig);
    let view = front_view();
    rig.r.set_particle_look(look(true));
    send(&mut rig, &[]);
    let base = rig.shot(&mut core, &view, plain());
    // In front of the wall: drawn.
    send(&mut rig, &[probe(1, [20.0, 6.0, 6.0])]);
    let front = rig.shot(&mut core, &view, plain()).rgba;
    assert!(changed(&base.rgba, &front).len() > 10, "a particle in front of the wall draws");
    // Behind the wall's middle: hidden, to the pixel.
    send(&mut rig, &[probe(2, [20.0, 6.0, 18.0])]);
    assert!(changed(&base.rgba, &rig.shot(&mut core, &view, plain()).rgba).is_empty(), "hidden behind the wall");
    // Behind the wall's top edge (y 14), half above it: what changes is off the wall, or within a
    // pixel of off it.
    send(&mut rig, &[probe(3, [20.0, 13.25, 18.0])]);
    let edge = rig.shot(&mut core, &view, plain()).rgba;
    let diff = changed(&base.rgba, &edge);
    assert!(!diff.is_empty(), "the part above the wall shows");
    let (w, h) = (PIC.0 as i64, PIC.1 as i64);
    let on_wall = |x: i64, y: i64| {
        let s = base.surface[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
        (s[0] >> 21) == 12 && s[2] != f32::to_bits(1e30)
    };
    for i in diff {
        let (x, y) = (i as i64 % w, i as i64 / w);
        let near_off = (-1..=1).any(|dy| (-1..=1).any(|dx| !on_wall(x + dx, y + dy)));
        assert!(near_off, "pixel ({x}, {y}) drew a particle behind the wall, more than a pixel inside it");
    }
    rig.no_errors();
}

#[test]
fn a_particle_by_the_seam_draws_its_copy_on_the_other_side() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut core = sky_core(&rig);
    // Centred on the seam (x = 0 = W), looking down the strip.
    let view = CoreCamera::orthographic([0.0, 4.0, 12.0], 0.0, 40.0, 24.0).view(PIC);
    rig.r.set_particle_look(look(true));
    send(&mut rig, &[]);
    let base = rig.shot(&mut core, &view, plain()).rgba;
    let side = |rig: &mut Rig, core: &mut RenderCore, x: f32| {
        send(rig, &[probe(1, [x, 4.0, 12.0])]);
        let d = changed(&base, &rig.shot(core, &view, plain()).rgba);
        let w = PIC.0 as usize;
        let mean = d.iter().map(|i| (i % w) as f32).sum::<f32>() / d.len().max(1) as f32;
        (d.len(), mean)
    };
    let (n_left, x_left) = side(&mut rig, &mut core, W as f32 - 2.0);
    let (n_right, x_right) = side(&mut rig, &mut core, 2.0);
    let mid = PIC.0 as f32 * 0.5;
    assert!(n_left > 10 && n_right > 10, "{n_left} {n_right}");
    assert!(x_left < mid && x_right > mid, "left copy at {x_left}, right at {x_right}");
    assert!((n_left as f32 / n_right as f32 - 1.0).abs() < 0.2, "same size either side: {n_left} {n_right}");
    rig.no_errors();
}

#[test]
fn an_active_cut_drops_particles_above_it_and_keeps_those_below() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut core = sky_core(&rig);
    let uncut = CoreCamera::orthographic([20.0, 6.0, 12.0], 0.0, 40.0, 24.0).view(PIC);
    let cut = sliced(&uncut, Some(7));
    rig.r.set_particle_look(look(true));
    send(&mut rig, &[]);
    let (base_uncut, base_cut) = (rig.shot(&mut core, &uncut, plain()).rgba, rig.shot(&mut core, &cut, plain()).rgba);
    let high = [probe(1, [20.0, 14.0, 12.0])];
    send(&mut rig, &high);
    assert!(!changed(&base_uncut, &rig.shot(&mut core, &uncut, plain()).rgba).is_empty(), "drawn uncut");
    assert!(changed(&base_cut, &rig.shot(&mut core, &cut, plain()).rgba).is_empty(), "dropped above the cut");
    send(&mut rig, &[probe(2, [20.0, 3.0, 12.0])]);
    assert!(!changed(&base_cut, &rig.shot(&mut core, &cut, plain()).rgba).is_empty(), "drawn below the cut");
    rig.no_errors();
}

/// How much a particle changes the picture: the sum over pixels of the largest channel's change.
fn coverage(a: &[u8], b: &[u8]) -> f64 {
    a.chunks_exact(4).zip(b.chunks_exact(4)).map(|(p, q)| (0..3).map(|i| p[i].abs_diff(q[i])).max().unwrap() as f64).sum()
}

#[test]
fn panning_past_edges_never_flashes_a_particle_behind_them() {
    let Some(mut rig) = rig() else { return };
    // A diagonal wall (z = x / 2 + 4), a pool, and a one-cell line of crown (foliage) on posts.
    let mut s = Scene::empty().floor();
    for x in 4..20u32 {
        for y in 2..10 {
            s.solid(x, y, x / 2 + 4, 2);
        }
    }
    for x in 24..34 {
        for z in 8..16 {
            water(&mut s, x, 2, z, 1.0);
        }
    }
    for x in 22..36 {
        s.part(x, 7, 18, PART_CROWN as u8);
    }
    rig.load(&s);
    let mut core = sky_core(&rig);
    rig.r.set_particle_look(look(true));
    // Each half hidden: behind the wall's top edge and the foliage line seen low, at the pool's
    // corner seen from above.
    let cases = [("diagonal wall's edge", [12.0, 9.0, 16.0], 10.0), ("water's edge", [24.0, 2.0, 12.0], 30.0), ("foliage line", [29.0, 6.5, 22.0], 10.0)];
    for (what, at, pitch) in cases {
        let mut cover = Vec::new();
        for step in 0..12 {
            let fx = at[0] + 0.3 * step as f32 * (24.0 / PIC.1 as f32);
            let view = CoreCamera::orthographic([fx, 5.0, 12.0], 0.0, pitch, 24.0).view(PIC);
            send(&mut rig, &[]);
            let base = rig.shot(&mut core, &view, plain()).rgba;
            send(&mut rig, &[probe(1, at)]);
            cover.push(coverage(&base, &rig.shot(&mut core, &view, plain()).rgba));
        }
        let mean = cover.iter().sum::<f64>() / cover.len() as f64;
        let worst = cover.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        eprintln!("{what}: coverage {cover:?}, worst step {:.0} of mean {mean:.0}", worst);
        assert!(mean > 0.0, "{what}: the particle shows somewhere");
        let open = {
            let view = CoreCamera::orthographic([at[0], 5.0, 12.0], 0.0, pitch, 24.0).view(PIC);
            send(&mut rig, &[]);
            rig.load(&Scene::empty().floor());
            let base = rig.shot(&mut core, &view, plain()).rgba;
            send(&mut rig, &[probe(1, at)]);
            let c = coverage(&base, &rig.shot(&mut core, &view, plain()).rgba);
            rig.load(&s);
            c
        };
        assert!(mean < 0.9 * open, "{what}: not hidden in part ({mean:.0} of {open:.0} unhidden)");
        assert!(worst <= 0.5 * mean, "{what}: a 0.3 px pan changed the particle's coverage by {worst:.0} (mean {mean:.0})");
    }
    rig.no_errors();
}
