//! SUN-MAP-EDGES: a sure answer of the world sun map is the ray's, on the device.
//!
//! `sun_map/model.rs` is the builder, the reader and the ray on the CPU, and its own tests hold
//! the rule on random worlds. These tie the device to it and to the march:
//! - the device builds the texels the model builds (depths and codes), so the model's rule
//!   is the shaders';
//! - the smallest world the four-texel reader was wrong on (a strip of light between two
//!   casters' shadows, narrower than a map texel) draws as the march draws it;
//! - a low sun draws as the march draws it;
//! - while the sun moves during a sweep that takes several frames, every texel is unsure or
//!   right for the sun the map was built for.
//!
//! Oracles: the march with the map off (the same world, view and sun), hand-worked shadow
//! edges, and the CPU model on the device's own window. GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::hw_sun::stoppers;
use super::mesh_glyphs::mesh_shot;
use super::sun_map_read::{Head, differing, mesh, on, settled};
use super::*;
use crate::wgpu_backend::render_core::SunPath;
use crate::wgpu_backend::render_core::sun_map::model;

/// The slit's sun: a shadow lands 1 in x and 0.32 in z away from the sun for each voxel of
/// height.
const SLIT_SUN: [f32; 3] = [1.0, 1.0, 0.32];
/// The save's low sun of the World 5 finding, 12 degrees up.
const LOW_SUN: [f32; 3] = [0.846103, 0.2079117, -0.49079776];
/// Where each slit stands, in x and z, from the first.
const SLITS: [(i32, i32); 4] = [(0, 0), (9, 7), (13, -6), (-9, 5)];

fn unit(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|x| x / len)
}

/// Point the renderer's sun along `sun` (the weather's other terms as they are).
fn set_sun(rig: &mut Rig, sun: [f32; 3]) {
    let mut l = rig.r.look();
    l.sun = unit(sun);
    rig.r.force_look_for_test(l);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
}

/// The floor (its top at y = 2) and, at each of [`SLITS`], two floating cubes: A at
/// (20, 4, 10), its bottom face 2 above the floor, and B at (23, 6, 12), its top face 5 above.
/// Under [`SLIT_SUN`] A's bottom face ends at z = 11 and lands at z = 11 - 2 * 0.32 = 10.36
/// over x = 18..19; B's top face begins at z = 12 and lands at z = 12 - 5 * 0.32 = 10.40 over
/// the same x: a strip of light 0.04 voxels wide between the two shadows. The floor's four
/// texel centres at z = 10.375, x = 18.125..18.875 lie in it; those at z = 10.125 are in A's
/// shadow and those at z = 10.625 in B's. (`model.rs` `slit()`, a voxel higher.)
fn slits() -> Scene {
    let mut s = Scene::empty().floor();
    for (ox, oz) in SLITS {
        s.solid((20 + ox) as u32, 4, (10 + oz) as u32, 2);
        s.solid((23 + ox) as u32, 6, (12 + oz) as u32, 2);
    }
    s
}

/// The strip's four texel centres of slit `i`, and the open cell above the floor each is in.
fn strip(i: usize) -> [([f32; 3], [i32; 3]); 4] {
    let (ox, oz) = SLITS[i];
    std::array::from_fn(|k| ([(18 + ox) as f32 + 0.125 + 0.25 * k as f32, 2.0, (10 + oz) as f32 + 0.375], [18 + ox, 2, 10 + oz]))
}

/// `scene`'s terrain as the model's world: a solid cell is a whole caster, all else open.
fn world_of(scene: &Scene, top: i32) -> model::World {
    let mut w = model::World::new(W as i32, H as i32, D as i32, false);
    w.top = top;
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                if scene.cells[idx(x, y, z)].material() != 0 {
                    w.set([x as i32, y as i32, z as i32], 1.0);
                }
            }
        }
    }
    w
}

/// The device's window as the model's frame.
fn frame_of(head: &Head) -> model::Frame {
    let f = |i: usize| -> [f32; 3] { std::array::from_fn(|a| f32::from_bits(head.words[i + a])) };
    model::Frame { sun: f(4), u: f(7), v: f(10), origin: f(13), pitch: f32::from_bits(head.words[16]), depth_unit: f32::from_bits(head.words[17]), side: [head.words[1], head.words[2]] }
}

/// Texel `i` of the device's map as it was read back: its depth and its code's two bits.
fn texel_of(head: &Head, all: &[u32], i: u32) -> model::Texel {
    let bit = |at: u32| (all[(at + i / 32) as usize] >> (i % 32)) & 1;
    model::Texel::of_code((all[(head.words[3] + i / 2) as usize] >> ((i % 2) * 16)) & 65535, bit(head.words[18]) | (bit(head.words[21]) << 1))
}

/// The share of the frame's sun asks the map answered: (asks, answered).
fn answered(core: &RenderCore, rig: &Rig) -> (u32, u32) {
    let r = core.work_counts(&rig.gpu).unwrap().sun_map_read;
    // SUN-MAP-SHARE: every ask the map was unsure of is counted once, under one reason.
    for (pass, asks, mapped, why) in [("shade", r.shade_asks, r.shade_mapped, r.shade_why), ("extra", r.extra_asks, r.extra_mapped, r.extra_why), ("plants", r.plant_asks, r.plant_mapped, r.plant_why)] {
        assert_eq!(why.iter().sum::<u32>(), asks - mapped, "{pass}: the reasons {why:?} do not add up to the {asks} asks less the {mapped} answered");
    }
    (r.shade_asks + r.extra_asks + r.plant_asks, r.shade_mapped + r.extra_mapped + r.plant_mapped)
}

/// **The device builds the texels the model builds.** Terrain-only worlds (the slits; the
/// sparse cells and pillars on brick corners and across the seam) under three suns (the rig's
/// noon, the slit's, the finding's low sun): every third texel each way of the device's map
/// against `model::line` on the device's own window. The model's own allowance between its
/// two walks holds here too: a depth within one unit (or the deeper of two not called clear:
/// a caster the line clips by less than `f32` tells), and a code that calls clear no more
/// than the model does at a reach 2 % shorter and, where the model calls anything clear at a
/// reach 2 % longer, calls something clear too (all of it where the model does). Rejects a
/// build shader that drifts from the model the property test runs on (a code that calls
/// clear a square a caster stands in is a wrong lit answer waiting), and one that never
/// finds an inner corner (codes 1 and 2: the pillars stand on the floor).
#[test]
fn the_device_builds_the_texels_the_model_builds() {
    let Some(mut rig) = rig() else { return };
    let view = CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 16.0).view(PIC);
    let look = mesh(SunPath::March);
    let mut corners = 0;
    for (what, scene) in [("slits", slits()), ("sparse", sparse())] {
        rig.load(&scene);
        let noon = rig.r.look().sun;
        for sun in [noon, SLIT_SUN, LOW_SUN] {
            set_sun(&mut rig, sun);
            let mut core = rig.core();
            settled(&rig, &mut core, &|rig, core| mesh_shot(rig, core, &scene, &view, on(look)));
            let (head, all) = Head::read(&rig, &core);
            assert_eq!(head.words[0], 1, "{what}, sun {sun:?}: fixture: no map");
            let frame = frame_of(&head);
            let world = world_of(&scene, head.words[20] as i32);
            let rw = model::reach(&frame);
            let d = frame.sun.map(|x| -x);
            let (mut seen, mut hits, mut nears, mut unlike) = (0, 0, 0, Vec::new());
            for y in (0..frame.side[1]).step_by(3) {
                for x in (0..frame.side[0]).step_by(3) {
                    let (a, b) = ((x as f32 + 0.5) / frame.pitch, (y as f32 + 0.5) / frame.pitch);
                    let o: [f32; 3] = std::array::from_fn(|i| frame.origin[i] + a * frame.u[i] + b * frame.v[i]);
                    let dev = texel_of(&head, &all, y * frame.side[0] + x);
                    let less = model::line(&world, o, d, frame.depth_unit, &rw.scaled(0.98), false);
                    let more = model::line(&world, o, d, frame.depth_unit, &rw.scaled(1.02), false);
                    seen += 1;
                    hits += u32::from(dev.depth != model::MISS);
                    nears += u32::from(dev.near);
                    corners += u32::from(dev.code() == 1 || dev.code() == 2);
                    if model::tests::unlike_coded(&dev, &less, &more, frame.lands_on([x, y], less.depth)) {
                        unlike.push(((x, y), dev, less, more));
                    }
                }
            }
            eprintln!("{what}, sun {sun:?}: {seen} texels compared, {hits} lines meet a caster, {nears} near bits, {} unlike the model; pitch {}, depth unit {}", unlike.len(), frame.pitch, frame.depth_unit);
            assert!(hits > 0 && nears > 0 && nears < seen, "{what}, sun {sun:?}: fixture: {hits} hits and {nears} near bits of {seen}");
            assert!(unlike.is_empty(), "{what}, sun {sun:?}: {} of {seen} device texels unlike the model's, the first (texel, device, model at 0.98 and 1.02 of the reach): {:?}", unlike.len(), &unlike[..unlike.len().min(4)]);
        }
        rig.no_errors();
    }
    assert!(corners > 0, "fixture: no texel of any map carries an inner corner's code");
}

/// **The strip of light between two shadows draws as the march draws it.** The slits under
/// their sun, each seen straight down at eight pixels a voxel (a face texel is two pixels, the
/// map eight texels a voxel: the strip is a third of a map texel wide). Hand-worked, and held
/// by the model's ray on the same cells: the strip's texels are lit, the texels either side
/// shadowed. On the device's own window the four-texel reader (the one this replaced, kept in
/// the model) calls some of the strip's texels shadowed, so this is a picture it drew wrong;
/// the model's reader calls none shadowed. Then the device: each strip shows in the picture,
/// the map answers asks, and the map's picture is the march's at every pixel.
#[test]
fn a_strip_of_light_between_two_shadows_draws_as_the_march_draws_it() {
    let Some(mut rig) = rig() else { return };
    let scene = slits();
    rig.load(&scene);
    set_sun(&mut rig, SLIT_SUN);
    let look = mesh(SunPath::March);
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let (mut old_dark, mut drawn) = (0, 0);
    for i in 0..SLITS.len() {
        let texels = strip(i);
        let focus = [texels[1].0[0] + 0.125, 2.0, texels[0].0[2]];
        let view = CoreCamera::orthographic(focus, 0.0, 90.0, 8.0).view(PIC);
        let off = mesh_shot(&rig, &mut core, &scene, &view, look);
        let on_pic = settled(&rig, &mut core, &|rig, core| mesh_shot(rig, core, &scene, &view, on(look)));
        let (asks, mapped) = answered(&core, &rig);
        let (head, all) = Head::read(&rig, &core);
        let frame = frame_of(&head);
        assert_eq!(frame.pitch, 8.0, "slit {i}: fixture: the map's texels a voxel");
        let world = world_of(&scene, head.words[20] as i32);
        let texels_of_map = (0..frame.side[0] * frame.side[1]).map(|t| texel_of(&head, &all, t)).collect();
        let map = model::Map { frame, texels: texels_of_map, rules: model::Rules::NOW };
        for (p, cell) in texels {
            assert_eq!(world.ray(p, cell, frame.sun), 1.0, "slit {i}: fixture: the strip's texel at {p:?} is not lit");
            for z in [p[2] - 0.25, p[2] + 0.25] {
                let q = [p[0], p[1], z];
                assert_eq!(world.ray(q, cell, frame.sun), 0.0, "slit {i}: fixture: beside the strip at {q:?} is not shadowed");
                assert_ne!(map.read(&world, q, cell), 1, "slit {i}: the model's reader on the device's map calls the shadowed {q:?} lit");
            }
            old_dark += u32::from(map.read_four(p, [0.0, 1.0, 0.0]) == 0);
            assert_ne!(map.read(&world, p, cell), 0, "slit {i}: the model's reader on the device's map calls the lit {p:?} shadowed");
            // The strip's texel is in the picture: some pixel shows the floor cell's top there.
            let shown = on_pic.surface.iter().filter(|k| k[0] == super::cell(cell[0] as u32, 1, cell[2] as u32) && face(**k) == 1 && texel_centre(**k).iter().zip(p).all(|(a, b)| (a - f64::from(b)).abs() < 1e-4)).count();
            drawn += u32::from(shown > 0);
        }
        let d = differing(&on_pic, &off);
        eprintln!("slit {i}: {d} pixels differ; the map answered {mapped} of {asks} asks");
        assert!(asks > 0 && mapped > 0, "slit {i}: the map answered {mapped} of {asks} asks");
        assert_eq!(d, 0, "slit {i}: the map's picture differs from the march's at {d} pixels");
    }
    assert_eq!(drawn, 4 * SLITS.len() as u32, "fixture: only {drawn} of the strips' texels show in a picture");
    assert!(old_dark > 0, "fixture: the four-texel reader is right on every strip texel of the device's map");
    eprintln!("the strips' {drawn} lit texels: the four-texel reader called {old_dark} shadowed on the device's map");
    rig.no_errors();
}

/// **A low sun draws as the march draws it, and the map still answers.** The finding's low
/// sun (12 degrees up) on the slits and on the stoppers: long shadows across the floor, the
/// map's depth unit at its coarsest. The map's picture is the march's (within the pixels the
/// hardware-sun tests allow a sun path, 10), and the map answers some of the asks: one that
/// is unsure everywhere at a low sun saves nothing there.
#[test]
fn a_low_sun_draws_as_the_march_draws_it_and_the_map_answers() {
    let Some(mut rig) = rig() else { return };
    let look = mesh(SunPath::March);
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 45.0, 40.0, 22.0).view(PIC);
    for (what, scene) in [("slits", slits()), ("stoppers", stoppers())] {
        rig.load(&scene);
        set_sun(&mut rig, LOW_SUN);
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        let off = mesh_shot(&rig, &mut core, &scene, &view, look);
        let on_pic = settled(&rig, &mut core, &|rig, core| mesh_shot(rig, core, &scene, &view, on(look)));
        let (asks, mapped) = answered(&core, &rig);
        let d = differing(&on_pic, &off);
        eprintln!("{what}, low sun: {d} pixels differ; the map answered {mapped} of {asks} asks");
        assert!(d <= 10, "{what}: at a low sun the map's picture differs from the march's at {d} pixels");
        assert!(asks > 0 && mapped > 0, "{what}: at a low sun the map answered {mapped} of {asks} asks");
        rig.no_errors();
    }
}

/// **While the sun moves during a sweep of several frames, every texel is unsure or right
/// for the map's sun.** The stoppers; the map's budget cut so that a sweep takes eight
/// frames; the sun turned 0.004 rad round the vertical before each of fourteen frames, then
/// left. Each frame's picture with the map on is held against two of the march's: A, under
/// the renderer's sun of that frame, and B, under the sun the map published that frame (its
/// header's). The map's answers and its unsure rays all run along the map's sun and the
/// light's own angle is the renderer's, so a pixel either is A's exactly (the same shadow
/// under both suns), or, where the two suns' shadows differ, is nearer B's than A's. A pixel
/// that is neither was answered wrongly, or along a third sun (a half-swept bank read). At
/// most the 10 pixels a sun path is allowed. The lag shows in some frame (else nothing was
/// tried), sweeps span frames while the sun moves, and once the sun rests and the map is
/// whole the picture is A's.
#[test]
fn a_sun_moving_during_a_sweep_leaves_every_answer_unsure_or_right() {
    let Some(mut rig) = rig() else { return };
    let scene = stoppers();
    rig.load(&scene);
    let mut with = rig.core();
    let mut without = rig.core();
    with.set_counting(&rig.gpu, true);
    let look = mesh(SunPath::March);
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 45.0, 40.0, 22.0).view(PIC);
    settled(&rig, &mut with, &|rig, core| mesh_shot(rig, core, &scene, &view, on(look)));
    let (head, _) = Head::read(&rig, &with);
    let tiles = (head.words[1] / 32) * (head.words[2] / 32);
    with.sun_map.as_mut().expect("the map").set_budget_for_test((tiles / 8).max(1) as usize);
    let mut sun = rig.r.look().sun;
    let (mut lagged, mut sweeping, mut worst, mut rows) = (0, 0, 0, Vec::new());
    let mut rested = false;
    for frame in 0..60 {
        let moving = frame < 14;
        if moving {
            let (c, s) = (0.004f32.cos(), 0.004f32.sin());
            sun = [sun[0] * c - sun[2] * s, sun[1], sun[0] * s + sun[2] * c];
        }
        set_sun(&mut rig, sun);
        let on_pic = mesh_shot(&rig, &mut with, &scene, &view, on(look));
        let c = with.work_counts(&rig.gpu).unwrap();
        let (asks, mapped) = answered(&with, &rig);
        let a = mesh_shot(&rig, &mut without, &scene, &view, look);
        let (head, _) = Head::read(&rig, &with);
        assert_eq!(head.words[0], 1, "frame {frame}: the map went off");
        let map_sun: [f32; 3] = std::array::from_fn(|i| f32::from_bits(head.words[4 + i]));
        set_sun(&mut rig, map_sun);
        let b = mesh_shot(&rig, &mut without, &scene, &view, look);
        let (mut unlike_a, mut wrong) = (0, 0);
        for p in 0..on_pic.surface.len() {
            let (da, db) = (step(&on_pic.rgba, &a.rgba, p), step(&on_pic.rgba, &b.rgba, p));
            unlike_a += usize::from(da > 0);
            wrong += usize::from(da > 0 && db >= da);
        }
        let whole = with.sun_map_settled() == Some(true);
        rows.push((frame, unlike_a, wrong, c.sun_map.sun.tiles, mapped, asks));
        lagged += unlike_a;
        sweeping += u32::from(moving && c.sun_map.sun.tiles > 0);
        worst = worst.max(wrong);
        assert!(wrong <= 10, "frame {frame}: {wrong} pixels are neither the march's under the renderer's sun nor nearer the march's under the map's (rows (frame, unlike A, wrong, sun tiles rebuilt, answered, asks): {rows:?})");
        if !moving && whole && c.sun_map == Default::default() {
            assert!(unlike_a <= 10, "frame {frame}: the sun at rest and the map whole, {unlike_a} pixels differ from the march's");
            assert!(asks > 0 && mapped * 2 >= asks, "frame {frame}: at rest the map answered {mapped} of {asks}");
            rested = true;
            break;
        }
    }
    eprintln!("(frame, unlike A, wrong, sun tiles rebuilt, answered, asks): {rows:?}");
    assert!(rested, "the map did not come to rest in 60 frames: {rows:?}");
    assert!(sweeping >= 6, "fixture: the sun moved during only {sweeping} frames of a sweep: {rows:?}");
    assert!(lagged > 0, "fixture: the map's sun never showed behind the renderer's: {rows:?}");
    eprintln!("worst frame: {worst} pixels neither A's nor nearer B's");
    rig.no_errors();
}
