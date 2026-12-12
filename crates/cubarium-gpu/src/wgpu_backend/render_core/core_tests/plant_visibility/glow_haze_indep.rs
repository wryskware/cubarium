//! GLOW-HAZE-TESTS (independent pass over GLOW-HAZE): **a fine plant's glow strength in the
//! bloom.** Wrysk, 2026-12-08: "Near glowcaps get more glow haze, raised to the far model's; the
//! rim itself looks the same". A grown fine plant of strength `s` (`PlantMorph::haze`) sends the
//! bloom `s` times the light a strength-1 plant sends from the same pixels; its drawn colour,
//! the picture with the bloom off and every other pixel's surface word and bloom are today's;
//! the wet flag and the strength are independent.
//!
//! Oracle: the same frame drawn with the plant at strength 1 (today's encoding: high byte 0 dry,
//! 255 wet) and at strength `s`, nothing else changed. The bloom's source (the sky pass's
//! `outBloom`) at a strong pixel gains `(s - 1)` times the emitter light its surface word
//! carries (sRGB bytes, decoded here), so a pixel part sky keeps its sky share as it was; the
//! light is not cut at 1. Strengths 5 (whole sixteenths) and 2.5.
//!
//! A child of `plant_visibility` (its audit fixture, which draws a grown plant fine into the
//! plant layer); GPU only, skips without an adapter. Each test asserts first that the plant is
//! drawn fine and glows on enough pixels.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// The crown's glow (linear): red well past 1/5, so strength 5 lifts it past 1.
const CROWN_GLOW: [f32; 3] = [0.9, 0.55, 0.25];
const ROOT: [u32; 3] = [20, 4, 10];

/// A tree at quarter voxels on its root's grid: a trunk 0.5 x 2 x 0.5 world voxels (not
/// glowing) and a crown 1.5 x 1 x 1.5 over it that glows `CROWN_GLOW`; every voxel in state 0.
fn tree() -> Model {
    let mut cells = Vec::new();
    for y in 0..8 {
        for x in 2..4 {
            for z in 2..4 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in 8..12 {
        for x in 0..6 {
            for z in 0..6 {
                cells.push(([x, y, z], 1u16, 0u8));
            }
        }
    }
    let mut m = Model::build(
        &ModelSpec { name: "glow-haze tree".into(), finest: 0.25, anchor: [-0.75, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: [0.6, 0.4, 0.2], emit: Some(CROWN_GLOW) }],
    )
    .unwrap();
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

fn grown(haze: f32) -> FineInstance {
    let root = ROOT.map(|c| c as f32);
    FineInstance {
        key: 0x6A2E,
        model: 0,
        place: FinePlace::Grown { root, quarter: 0, plant: Some(0), exponent: 1.0, top: 3.0, morph: PlantMorph { handover: 1.0, haze, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

/// The world under the plant: a floor at y 3, and with `water` free water filling y 4..=7
/// round the root (the crown, y 6..7, under it).
fn stage(audit: &mut Audit, water: bool) {
    let mut s = Scene::empty();
    for z in 0..D {
        for x in 0..W {
            s.solid(x, 3, z, 1);
        }
    }
    for z in 4..17 {
        for x in 14..27 {
            for y in 4..if water { 8 } else { 4 } {
                s.cells[idx(x, y, z)] = VoxelTexel([0, 255, 0, 0]);
                s.sky[idx(x, y, z)] = 255;
            }
        }
    }
    let rig = &mut audit.rig;
    let p = rig.r.params();
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&s.cells, W, H, D, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.sky.copy_from_slice(&s.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        // The audit's crown glyphs, as it staged them (its coarse stand's look).
        st.glyphs.fill(0);
        for glyph in 0..8 {
            let tile = usize::from(PART_CROWN) * 8 + glyph;
            let stride = (p.s * (p.s + p.rise)) as usize;
            for row in st.glyphs[tile * stride..(tile + 1) * stride].chunks_exact_mut(p.s as usize) {
                row[2..6].fill(0xfc);
            }
        }
    }));
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("fixture upload");
    audit.core.rebuild_bricks(&audit.rig.gpu).expect("bricks");
}

/// The audit with the bloom at strength 1 (on only where a test's sky look asks for it), the
/// world staged and the coarse stand under the fine plant published. The water clear enough
/// that the crown's light reaches the eye through it.
fn audit(water: bool) -> Option<Audit> {
    let mut audit = Audit::new()?;
    let mut p = audit.rig.r.params();
    p.bloom = 1.0;
    p.water_alpha = 0.2;
    p.water_top_alpha = 0.2;
    p.water_absorb = 0.05;
    audit.rig.r.set_params(p).expect("params");
    stage(&mut audit, water);
    audit.publish(&[stand(wood(ROOT), 0.0)]);
    Some(audit)
}

struct Drawn {
    rgba: Vec<u8>,
    surface: Vec<[u32; 4]>,
    /// The bloom's source, linear rgb a pixel.
    bloom: Vec<[f32; 3]>,
}

fn half(bits: u16) -> f32 {
    let (exp, man) = (i32::from((bits >> 10) & 0x1F), f32::from(bits & 0x3FF));
    let v = match exp {
        0 => man * 2f32.powi(-24),
        31 => if man == 0.0 { f32::INFINITY } else { f32::NAN },
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    };
    if bits & 0x8000 != 0 { -v } else { v }
}

/// An sRGB byte's linear light (the IEC curve).
fn linear(b: u32) -> f32 {
    let c = b as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// The emitter light a surface word carries, linear rgb.
fn light(w: u32) -> [f32; 3] {
    [0, 1, 2].map(|c| linear((w >> (8 * c)) & 0xFF))
}

/// The plant at strength `haze`, drawn from `view` with the sky pass on (no weather, no
/// haze) and the bloom's blur `bloom` on or off.
fn draw(audit: &mut Audit, haze: f32, view: &CoreView, water: bool, bloom: bool) -> Drawn {
    let gpu = &audit.rig.gpu;
    audit.core.set_fine(gpu, &audit.rig.r, Some(FineScene { models: vec![tree()], instances: vec![grown(haze)], level: Some(0), ..Default::default() })).unwrap();
    audit.core.set_sky(SkyLook { on: true, weather: false, bloom, haze: HazeRule::WorldZ, ..SkyLook::default() });
    audit.core.reset_history();
    let look = CoreLook { life: true, water, haze: false, ..plain() };
    let shot = audit.rig.shot(&mut audit.core, view, look);
    let st = audit.core.fine_stats().expect("a fine pass");
    assert_eq!(st.plants_drawn, 1, "fixture: the plant is drawn fine ({st:?})");
    let src = &audit.core.sky.targets.as_ref().expect("the sky pass's targets").bloom_src.texture;
    assert_eq!((src.width(), src.height()), PIC, "the bloom's source is the picture's size");
    let bloom = read_raw(gpu, src, 8).chunks_exact(8).map(|t| [0, 1, 2].map(|c| half(u16::from_le_bytes([t[2 * c], t[2 * c + 1]])))).collect();
    Drawn { rgba: shot.rgba, surface: shot.surface, bloom }
}

/// A pixel the fine plant's glow shows on: the plant picks it and its word carries light.
fn glowing_plant(s: [u32; 4]) -> bool {
    plant_pick_slot(s) == Some(0) && s[3] & 0xFF_FFFF != 0
}

/// Strength `s` against strength 1 (`one`), the same frame otherwise: the picture, every
/// surface word's first three words and its light (low three bytes) the same; every pixel
/// the strong plant does not glow on keeps its whole word and its bloom to the bit; each it
/// glows on gains `(s - 1)` times its light in the bloom. Returns how many strong pixels were
/// checked and how many send the bloom past 1.
fn compare(what: &str, one: &Drawn, strong: &Drawn, s: f32) -> (usize, usize) {
    assert_eq!(one.surface.len(), strong.surface.len());
    let changed = one.rgba.chunks_exact(4).zip(strong.rgba.chunks_exact(4)).filter(|(a, b)| a != b).count();
    assert_eq!(changed, 0, "{what}: {changed} pixels of the picture differ at strength {s} (bloom off)");
    let (mut checked, mut past_one, mut wrong) = (0, 0, Vec::new());
    for (p, (a, b)) in one.surface.iter().zip(&strong.surface).enumerate() {
        if a[..3] != b[..3] || a[3] & 0xFF_FFFF != b[3] & 0xFF_FFFF {
            wrong.push((p, "surface or light differs", *a, *b));
            continue;
        }
        if !glowing_plant(*b) {
            if a[3] != b[3] {
                wrong.push((p, "high byte of a pixel the strong plant does not glow on", *a, *b));
            }
            if one.bloom[p] != strong.bloom[p] {
                wrong.push((p, "bloom of a pixel the strong plant does not glow on", *a, *b));
            }
            continue;
        }
        checked += 1;
        let l = light(b[3]);
        for c in 0..3 {
            let want = one.bloom[p][c] + (s - 1.0) * l[c];
            // The strength in whole sixteenths (half a step off at most) and the rgba16f's
            // half a step at the bloom's size (2^-11 relative); a little over both.
            let tol = l[c] / 32.0 + want.abs() / 1024.0 + 1e-3;
            if (strong.bloom[p][c] - want).abs() > tol {
                wrong.push((p, "bloom is not (s - 1) times the light over strength 1's", *a, *b));
                eprintln!("{what}: pixel {p} channel {c}: light {}, bloom {} at 1, {} at {s}, want {want}", l[c], one.bloom[p][c], strong.bloom[p][c]);
                break;
            }
        }
        past_one += usize::from(strong.bloom[p].iter().any(|&v| v > 1.25));
    }
    assert!(wrong.is_empty(), "{what}: {} pixels wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(4)]);
    (checked, past_one)
}

/// **A strong fine plant sends the bloom `s` times its light, past 1, and draws the same.** Dry,
/// from the side and above. At strength 1 every pixel's high byte is 0 (dry, today's). At 5 and
/// at 2.5: the picture with the bloom off, every surface word's position words and light the
/// same; every pixel the plant does not glow on (the floor, the trunk, the sky) keeps
/// its word and its bloom to the bit; each it glows on carries no wet flag and gains
/// `(s - 1)` times its light, so its red (0.9 lit) passes 1. With the blur on, strength 5
/// lights the ground round the crown more than strength 1. Rejects the bloom still cut at 1,
/// the strength lost or spilt onto other pixels, a colour changed with it, and a dry strong
/// pixel's byte read as wet.
#[test]
fn glow_haze_indep_a_strong_fine_plant_blooms_its_light_times_its_strength_and_draws_the_same() {
    let Some(mut audit) = audit(false) else { return };
    let views = [("side", perspective([20.5, 6.5, 10.5], 25.0, 30.0, 6.0)), ("above", perspective([20.5, 6.0, 10.5], -40.0, 60.0, 7.0))];
    for (name, view) in &views {
        let one = draw(&mut audit, 1.0, view, false, false);
        let plant = one.surface.iter().filter(|s| glowing_plant(**s)).count();
        let ground = one.surface.iter().filter(|s| plant_pick_slot(**s).is_none() && s[0] != 0).count();
        assert!(plant >= 100 && ground >= 100, "fixture, {name}: the crown glows on {plant} pixels and the floor shows on {ground}");
        let high: Vec<_> = one.surface.iter().enumerate().filter(|(_, s)| s[3] >> 24 != 0).map(|(p, s)| (p, s[3])).collect();
        assert!(high.is_empty(), "{name}, strength 1: {} dry pixels carry a high byte, e.g. {:?}", high.len(), &high[..high.len().min(4)]);
        for s in [5.0f32, 2.5] {
            let what = format!("{name}, strength {s}");
            let strong = draw(&mut audit, s, view, false, false);
            let wet: Vec<_> = strong.surface.iter().enumerate().filter(|(_, w)| w[3] >> 31 != 0).map(|(p, _)| p).collect();
            assert!(wet.is_empty(), "{what}: {} dry pixels carry the wet flag (bit 31), e.g. {:?}", wet.len(), &wet[..wet.len().min(4)]);
            let (checked, past_one) = compare(&what, &one, &strong, s);
            assert!(checked >= 100, "{what}: only {checked} strong pixels checked");
            assert!(past_one >= 20, "{what}: only {past_one} pixels send the bloom past 1");
            eprintln!("{what}: {checked} strong pixels, {past_one} past 1");
        }
        // The blur on: the ground round the crown takes more light from the strong plant.
        let soft = draw(&mut audit, 1.0, view, false, true);
        let hard = draw(&mut audit, 5.0, view, false, true);
        let around = (0..soft.surface.len()).filter(|&p| !glowing_plant(soft.surface[p]));
        let lit = around.filter(|&p| (0..3).any(|c| hard.rgba[4 * p + c] >= soft.rgba[4 * p + c].saturating_add(3))).count();
        assert!(lit >= 50, "{name}: with the blur on, strength 5 brightens only {lit} pixels round the crown past strength 1's");
    }
    audit.finish();
}

/// **Water over a strong plant marks it wet and keeps its strength.** The plant under a
/// pool, seen from above through its surface. At strength 1 and at 5, every pixel the crown
/// glows on carries the wet flag (bit 31); at 1 the high byte is 255, today's. At 5 the picture
/// (bloom off), every word's position words and light (the light the water lets through) are
/// strength 1's; every pixel the plant does not glow on keeps its word and bloom; each it glows
/// on gains 4 times its light through the water in the bloom. Rejects the flag dropped or
/// overwritten by the strength, the strength lost when wet (bloom as strength 1's), and wet
/// pixels' strength misread.
#[test]
fn glow_haze_indep_water_over_a_strong_plant_marks_it_wet_and_keeps_its_strength() {
    let Some(mut audit) = audit(true) else { return };
    let view = perspective([20.5, 6.0, 10.5], 20.0, 65.0, 8.0);
    let one = draw(&mut audit, 1.0, &view, true, false);
    let strong = draw(&mut audit, 5.0, &view, true, false);
    for (s, d) in [(1.0, &one), (5.0, &strong)] {
        let plant: Vec<_> = (0..d.surface.len()).filter(|&p| glowing_plant(d.surface[p])).collect();
        assert!(plant.len() >= 100, "fixture, strength {s}: the crown glows through the water on {} pixels", plant.len());
        let dry: Vec<_> = plant.iter().filter(|&&p| d.surface[p][3] >> 31 == 0).collect();
        assert!(dry.is_empty(), "strength {s}: {} of {} crown pixels under the water lack the wet flag, e.g. {:?}", dry.len(), plant.len(), &dry[..dry.len().min(4)]);
    }
    let not_255 = one.surface.iter().filter(|w| glowing_plant(**w) && w[3] >> 24 != 255).count();
    assert_eq!(not_255, 0, "strength 1: {not_255} wet crown pixels' high byte is not 255");
    let (checked, _) = compare("under water, strength 5", &one, &strong, 5.0);
    let gained = (0..one.surface.len()).filter(|&p| glowing_plant(strong.surface[p]) && (0..3).any(|c| strong.bloom[p][c] - one.bloom[p][c] > 0.04)).count();
    assert!(checked >= 100 && gained >= 50, "under water: {checked} strong pixels checked, {gained} gain a visible bloom");
    eprintln!("under water: {checked} strong pixels, {gained} gain");
    audit.finish();
}

/// Five crowns span two groups of four. Their feed slots, draw order and brightness
/// are independent. Keep one fine pass alive across the turn and the subsequent fade.
#[test]
fn fine_crowns_keep_their_own_light_when_the_view_turns_and_they_dim() {
    let Some(mut audit) = Audit::new() else { return };
    let xs = [14, 17, 20, 23, 26];
    stage(&mut audit, false);
    audit.publish(&xs.map(|x| stand(wood([x, 4, 10]), 0.0)));
    let scene = FineScene { models: vec![tree()], level: Some(0), ..Default::default() };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();

    let initial = [1.0, 0.25, 0.75, 0.0, 0.5];
    let turned = [4, 2, 3, 0, 1];
    for (frame, yaw, order, glow) in [
        ("start", -10.0, [1, 3, 0, 4, 2], initial),
        ("turn", 10.0, turned, initial),
        ("fade", 10.0, turned, [0.0, 0.25, 0.5, 1.0, 0.75]),
    ] {
        let instances = order.map(|slot: usize| FineInstance {
            key: 100 + slot as u64,
            model: 0,
            place: FinePlace::Grown {
                root: [xs[slot] as f32, 4.0, 10.0],
                quarter: 0,
                plant: Some(slot as u32),
                exponent: 1.0,
                top: 3.0,
                morph: PlantMorph { glow: glow[slot], ..PlantMorph::standing(0, [0; 4]) },
            },
        });
        audit.core.set_fine_instances(instances.into(), Default::default(), Some(0));
        let view = perspective([20.5, 6.5, 10.5], yaw, 15.0, 10.5);
        let look = CoreLook { life: true, haze: false, water: false, ..plain() };
        let shot = audit.rig.shot(&mut audit.core, &view, look);
        assert_eq!(audit.core.fine_stats().unwrap().plants_drawn, 5, "{frame}");

        // At each crown's centre all samples see its emitting palette row. Even a
        // dark crown must still be present and pick the right plant.
        for (slot, x) in xs.into_iter().enumerate() {
            let [u, v, _] = view.project([x as f32 + 0.5, 6.5, 10.5], PIC).unwrap();
            let pixel = shot.surface[(v as u32 * PIC.0 + u as u32) as usize];
            assert_eq!(plant_pick_slot(pixel), Some(slot as u32), "{frame}, crown x={x}");
            let got = light(pixel[3]);
            let want = CROWN_GLOW.map(|c| c * glow[slot]);
            // Half an sRGB byte at white (< 0.0045 linear), plus the shared
            // exponent's rounding (< 0.001) and 16-bit dimming.
            for c in 0..3 {
                assert!((got[c] - want[c]).abs() < 0.006, "{frame}, crown x={x}: got {got:?}, want {want:?}");
            }
        }
    }
    audit.finish();
}

/// The front coarse cell is solid and dark. The fine crown behind it fills
/// the same central square. At every handover the two together must fill
/// every sample, and only the fine share of the square can emit light.
#[test]
fn a_reused_crown_keeps_its_light_and_coverage_through_both_handover_directions() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[
        Plant { cells: vec![wood(ROOT), wood([20, 6, 9])], tip: 0.0 },
        stand(wood([23, 4, 10]), 0.0),
    ]);
    let mut scene = FineScene { models: vec![tree()], level: Some(0), ..Default::default() };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene.clone())).unwrap();
    let mut control = grown(1.0);
    control.key += 1;
    let FinePlace::Grown { root, plant, morph, .. } = &mut control.place else { unreachable!() };
    root[0] = 23.0;
    *plant = Some(1);
    morph.glow = 0.5;

    for (handover, glow, yaw, reverse) in [
        (1.0, 0.25, -8.0, false),
        (0.25, 1.0, 8.0, true),
        (0.0, 1.0, 8.0, true),
        (1.0, 1.0, 8.0, true),
        (0.75, 0.75, -8.0, false),
    ] {
        let mut target = grown(1.0);
        let FinePlace::Grown { morph, .. } = &mut target.place else { unreachable!() };
        morph.handover = handover;
        morph.glow = glow;
        scene.instances = vec![target, control.clone()];
        if reverse {
            scene.instances.reverse();
        }
        audit.core.set_fine_instances(scene.instances.clone(), scene.look, scene.level);
        let view = perspective([20.5, 6.5, 10.5], yaw, 0.0, 5.5);
        let frame = audit.frame(&view);

        // Four by four pixels span whole dither periods. All 64 samples
        // are inside both silhouettes, even at the two oblique angles.
        let mut fine = 0;
        for y in PIC.1 - 4..PIC.1 + 4 {
            for x in PIC.0 - 4..PIC.0 + 4 {
                let i = 8 * (y * 2 * PIC.0 + x) as usize;
                let sample = &frame.samples[i..i + 8];
                assert_ne!(sample, &[0; 8], "hole at sample {x},{y}, handover {handover}");
                fine += usize::from(sample[0] & 7 >= 6);
            }
        }
        assert_eq!(fine, (64.0 * handover) as usize, "handover {handover}");
        let mut mean = [0.0; 3];
        for y in PIC.1 / 2 - 2..PIC.1 / 2 + 2 {
            for x in PIC.0 / 2 - 2..PIC.0 / 2 + 2 {
                assert_eq!(frame.pick_at(x, y), Some(0), "handover {handover} at {x},{y}");
                let rgb = light(frame.image.surface[(y * PIC.0 + x) as usize][3]);
                for c in 0..3 {
                    mean[c] += rgb[c] / 16.0;
                }
            }
        }
        let [u, v, _] = view.project([23.5, 6.5, 10.5], PIC).unwrap();
        let other = frame.image.surface[(v as u32 * PIC.0 + u as u32) as usize];
        assert_eq!(plant_pick_slot(other), Some(1));
        for (slot, got, scale) in [(0, mean, handover * glow), (1, light(other[3]), 0.5)] {
            let want = CROWN_GLOW.map(|c| c * scale);
            // The same sRGB and shared-exponent rounding as for a full crown.
            for c in 0..3 {
                assert!((got[c] - want[c]).abs() < 0.006, "slot {slot}, handover {handover}: got {got:?}, want {want:?}");
            }
        }
        if handover == 0.75 {
            audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene.clone())).unwrap();
            let fresh = audit.frame(&view);
            assert!(frame.image.rgba == fresh.image.rgba, "the returning crown differs from a fresh draw");
        }
    }
    audit.finish();
}
