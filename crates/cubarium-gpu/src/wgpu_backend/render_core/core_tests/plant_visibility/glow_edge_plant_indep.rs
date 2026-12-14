//! GLOW-EDGE-TESTS (independent pass, 2026-12-13): **a grown fine plant's glowing face is its
//! lit face plus its glow** (`rcore_plant_fine.wgsl` `plantFineShade`; Wrysk: "dark outlines
//! around the glowing section", the glowcaps' rims). The rest of the pass is in
//! `core_tests/glow_edge_indep.rs`.
//!
//! Oracle: the same frame with the crown's palette colour not emitting (emission off), `Lean`
//! light (no exposure or tone step) and no haze, so the light the glow adds can be read off
//! the picture in linear light; the light the surface word sends the bloom, decoded on the CPU.
//!
//! A child of `plant_visibility` (its audit fixture draws a grown plant fine into the plant
//! layer); GPU only, skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::weather::LightModel;
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

const ROOT: [u32; 3] = [20, 4, 10];
const PIGMENT: [f32; 3] = [0.6, 0.4, 0.2];
const GLOW: [f32; 3] = [0.15, 0.3, 0.35];

fn srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

fn linear(b: u8) -> f32 {
    let s = f32::from(b) / 255.0;
    if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn light(w: u32) -> [f32; 3] {
    [0, 1, 2].map(|c| linear(((w >> (8 * c)) & 0xFF) as u8))
}

/// A tree at quarter voxels: a trunk 0.5 x 2 x 0.5 world voxels (not glowing) and a crown
/// 1.5 x 1 x 1.5 over it in `PIGMENT`, glowing `emit` if given.
fn tree(emit: Option<[f32; 3]>) -> Model {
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
        &ModelSpec { name: "glow-edge tree".into(), finest: 0.25, anchor: [-0.75, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: PIGMENT, emit }],
    )
    .unwrap();
    // As GLOW-HAZE's fixture marks its faces.
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

fn grown() -> FineInstance {
    FineInstance {
        key: 0x6E06,
        model: 0,
        place: FinePlace::Grown {
            root: ROOT.map(|c| c as f32),
            quarter: 0,
            plant: Some(0),
            exponent: 1.0,
            top: 3.0,
            morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) },
        },
    }
}

/// A floor at y 3 and the coarse stand under the fine plant, as GLOW-HAZE stages it (dry).
fn stage(audit: &mut Audit) {
    let mut s = Scene::empty();
    for z in 0..D {
        for x in 0..W {
            s.solid(x, 3, z, 1);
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

fn draw(audit: &mut Audit, emit: Option<[f32; 3]>, view: &CoreView) -> Shot {
    let gpu = &audit.rig.gpu;
    audit.core.set_fine(gpu, &audit.rig.r, Some(FineScene { models: vec![tree(emit)], instances: vec![grown()], level: Some(0), ..Default::default() })).unwrap();
    audit.core.set_sky(SkyLook { on: true, weather: false, bloom: false, haze: HazeRule::WorldZ, ..SkyLook::default() });
    audit.core.reset_history();
    let look = CoreLook { life: true, water: false, haze: false, ..plain() };
    let shot = audit.rig.shot(&mut audit.core, view, look);
    assert_eq!(audit.core.fine_stats().expect("a fine pass").plants_drawn, 1, "fixture: the plant is drawn fine");
    shot
}

/// **A grown fine plant's glowing face is its lit face plus its glow.** The crown drawn not
/// emitting and emitting, from the side and from above, the sun at noon. Every pixel the
/// glowing crown picks is the same pick with the glow off; none is darker in any channel than
/// with the glow off; inside the crown each is `srgb(lit + light)`, where `light` is what its
/// surface word sends the bloom (within 2 levels: the lit byte's and the word's 8-bit
/// rounding carried through), so the drawn glow and the bloom's glow are one light and the
/// bloom's is the glow alone. Rejects the old rule (the glow plus the lit face times `1 -
/// on`: the glow alone once fully on, darker than the sunlit pigment), lit + glow sent to the
/// bloom, and a glow lost from the drawn face.
#[test]
fn glow_edge_indep_a_grown_fine_plants_glowing_face_is_its_lit_face_plus_its_glow() {
    let Some(mut audit) = Audit::new() else { return };
    let mut p = audit.rig.r.params();
    p.real.model = LightModel::Lean;
    p.effects.glow = false;
    audit.rig.r.set_params(p).expect("params");
    stage(&mut audit);
    audit.publish(&[stand(wood(ROOT), 0.0)]);
    let views = [("side", perspective([20.5, 6.5, 10.5], 25.0, 30.0, 6.0)), ("above", perspective([20.5, 6.0, 10.5], -40.0, 60.0, 7.0))];
    for (name, view) in &views {
        let off = draw(&mut audit, None, view);
        let on = draw(&mut audit, Some(GLOW), view);
        let glowing = |q: usize| plant_pick_slot(on.surface[q]) == Some(0) && on.surface[q][3] & 0xFF_FFFF != 0;
        let (mut n, mut checked, mut wrong) = (0, 0, Vec::new());
        let w = PIC.0 as i64;
        for q in 0..on.surface.len() {
            if !glowing(q) {
                continue;
            }
            n += 1;
            if on.surface[q][..3] != off.surface[q][..3] {
                wrong.push(format!("pixel {q}: the glow changed its pick"));
                continue;
            }
            let a = [on.rgba[4 * q], on.rgba[4 * q + 1], on.rgba[4 * q + 2]];
            let b = [off.rgba[4 * q], off.rgba[4 * q + 1], off.rgba[4 * q + 2]];
            if (0..3).any(|c| u16::from(a[c]) + 1 < u16::from(b[c])) {
                wrong.push(format!("pixel {q}: glowing {a:?} is darker than not glowing {b:?}"));
                continue;
            }
            let (x, y) = (q as i64 % w, q as i64 / w);
            let all = (-1..=1).all(|j| (-1..=1).all(|i| {
                let (u, v) = (x + i, y + j);
                u >= 0 && v >= 0 && u < w && v < PIC.1 as i64 && glowing((v * w + u) as usize)
            }));
            if all {
                checked += 1;
                let l = light(on.surface[q][3]);
                let want: [u8; 3] = std::array::from_fn(|c| srgb8(linear(b[c]) + l[c]));
                if (0..3).any(|c| a[c].abs_diff(want[c]) > 2) {
                    wrong.push(format!("pixel {q}: drawn {a:?}, lit {b:?} plus its glow {l:?} is {want:?}"));
                }
            }
        }
        eprintln!("{name}: {n} glowing crown pixels, {checked} checked exactly");
        // The emission-off control carries no emitter light (the glowing shot's does: `glowing`).
        let off_sending = off.surface.iter().filter(|w| w[3] & 0xFF_FFFF != 0).count();
        assert_eq!(off_sending, 0, "control, {name}: the crown not glowing sends the bloom light on {off_sending} pixels");
        assert!(n >= 100, "fixture, {name}: the crown glows on {n} pixels");
        // Before the count of inner pixels: a darker pixel is not counted as checked.
        assert!(wrong.is_empty(), "{name}: {} of {n} crown pixels wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        assert!(checked >= 30, "fixture, {name}: only {checked} inner crown pixels");
    }
    audit.finish();
}
