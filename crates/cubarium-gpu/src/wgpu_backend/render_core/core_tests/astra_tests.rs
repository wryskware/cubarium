//! ASTRA-RENDER-TESTS-1: independent checks of ASTRA-RENDER-FIX-1's D1 and D2
//! (`design/7_Research/astra-renderer-review-2026-10-20.md`).
//!
//! D1: the sample count asked of the mesh primary is checked against what the adapter
//! offers, on the real record path, and nothing else is required (run once more with
//! `CUBARIUM_GPU=<name>` on another adapter to exercise its offer). D2: a pass that sat out
//! while what it binds was replaced draws as a fresh core does. Here the water layer, which
//! binds the mesh's own visibility and depth attachments, sits out while the mesh primary
//! switches 4x -> 1x -> 4x (a look switch, the core's targets never replaced), and while the
//! core resizes to a new size C (not back to A). Oracle: a fresh core drawing the last view.
//! Pictures at most 96 x 64.
#![forbid(unsafe_code)]

use super::super::Primary;
use super::*;

const A: (u32, u32) = (96, 64);
const C: (u32, u32) = (80, 56);

/// [`sparse`]'s pillars standing in a shallow pool (free water in the open cells of y 2 over
/// x 6..34, z 4..20): the water layer has surfaces in every view below.
fn wet_sparse() -> Scene {
    let mut s = sparse();
    for z in 4..20 {
        for x in 6..34 {
            if s.sky[idx(x, 2, z)] == 255 {
                s.cells[idx(x, 2, z)] = VoxelTexel([0, 255, 0, 0]);
            }
        }
    }
    s
}

fn look(primary: Primary, water: bool) -> CoreLook {
    CoreLook { primary, aa: Antialias::None, haze: false, life: false, water, ..CoreLook::default() }
}

fn first_view(size: (u32, u32)) -> CoreView {
    CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 40.0, 40.0, 60.0).view(size)
}

/// A different eye and turn from [`first_view`], so stale bindings show.
fn last_view(size: (u32, u32)) -> CoreView {
    CoreCamera::perspective([18.0, 4.0, 11.0], 143.0, 55.0, 36.0, 60.0).view(size)
}

fn draw(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Shot {
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    Shot { rgba, surface }
}

/// `steps` on one core, then `last` at `size` through [`last_view`]; the pixels and surface
/// words that differ from a fresh core's single `last` frame.
fn against_fresh(rig: &Rig, scene: &Scene, steps: &[(CoreLook, (u32, u32))], last: CoreLook, size: (u32, u32)) -> (usize, usize) {
    let mut core = rig.core();
    for &(l, s) in steps {
        draw(rig, &mut core, scene, &first_view(s), l, s);
    }
    let reused = draw(rig, &mut core, scene, &last_view(size), last, size);
    let mut fresh_core = rig.core();
    let fresh = draw(rig, &mut fresh_core, scene, &last_view(size), last, size);
    let px = (0..fresh.surface.len()).filter(|&p| reused.rgba[4 * p..4 * p + 3] != fresh.rgba[4 * p..4 * p + 3]).count();
    let words = reused.surface.iter().zip(&fresh.surface).filter(|(a, b)| a != b).count();
    (px, words)
}

/// **The water drawn over the mesh after the mesh switched 4x -> 1x -> 4x with the water off
/// is a fresh core's water.** The mesh makes its visibility and depth attachments anew at
/// each switch while the core's own targets stay (no resize); the water layer reads the mesh's
/// attachments, so a water layer keyed only on (size, samples, core generation) comes back to
/// the key it had and binds the first 4x attachments, abandoned two frames ago (they still
/// hold the first view's samples).
///
/// DEFECT (ASTRA-RENDER-TESTS-1, D2 family; ignored until fixed): fails on 351a1052 with 1223
/// pixels and 45 surface words differing at 96 x 64. Controls run once by hand on the same
/// fixture: the water left on through the 1x frame, or the middle frame dry at 4x (no
/// re-attach), both match the fresh core (0 px), so the stale input is the mesh attachment
/// the water sat out. Cause: `WaterLayer::ensure_targets` keys its groups on
/// `(size, samples, mesh.is_some(), core generation)` (`mesh_core/water.rs` ~444), but
/// `MeshCore::record_into` re-attaches (new `vis`/`depth`/`keys`) whenever its own samples
/// change, without anything the water key sees.
#[test]
fn defect_the_water_over_the_mesh_after_it_sat_out_a_sample_switch_draws_as_a_fresh_core() {
    let Some(mut rig) = rig() else { return };
    let scene = wet_sparse();
    rig.load(&scene);
    let (m4, m1) = (super::super::MESH_4X, Primary::Mesh { samples: 1 });
    let (px, words) = against_fresh(&rig, &scene, &[(look(m4, true), A), (look(m1, false), A)], look(m4, true), A);
    assert_eq!((px, words), (0, 0), "water after Mesh 4x (wet) -> Mesh 1x (dry) -> Mesh 4x (wet), all at A: pixels and surface words differ from a fresh core");
    rig.no_errors();
}

/// **The water drawn after the core resized to a new size C (not back to A) while the water
/// was off is a fresh core's water at C**, over the mesh and over the ray primary.
#[test]
fn the_water_after_it_sat_out_a_resize_to_a_new_size_draws_as_a_fresh_core() {
    let Some(mut rig) = rig() else { return };
    let scene = wet_sparse();
    rig.load(&scene);
    let m4 = super::super::MESH_4X;
    let mut wrong = Vec::new();
    let (px, words) = against_fresh(&rig, &scene, &[(look(m4, true), A), (look(m4, false), C)], look(m4, true), C);
    if px + words > 0 {
        wrong.push(format!("water after Mesh 4x wet at A -> dry at C -> wet at C: {px} pixels, {words} surface words differ"));
    }
    let (px, words) = against_fresh(&rig, &scene, &[(look(Primary::Ray, true), A), (look(Primary::Ray, false), C)], look(Primary::Ray, true), C);
    if px + words > 0 {
        wrong.push(format!("water after Ray wet at A -> dry at C -> wet at C: {px} pixels, {words} surface words differ"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    rig.no_errors();
}

/// **The mesh primary's sample count is checked on the record path against what this adapter
/// offers, and only that count.** 1x always draws; 4x and 8x draw exactly when the adapter
/// offers that count for both the visibility (rgba16uint) and depth (depth32float) formats
/// (asked of the adapter here, the device's own report), and otherwise refuse with an error
/// naming the count; 2x, 3x and 16x always refuse naming the count. A refusal raises no GPU
/// validation error (it is refused before any GPU work), and the same core then draws Mesh{4}
/// (or 1x) as a fresh core does: a refused count leaves no half-made attachment behind.
/// Rejects a fix that still requires 8x for Mesh{4}, checks the count only in the pure helper
/// (a validation error, or a panic, at the attachment instead), or a refusal that poisons the
/// core.
#[test]
fn the_record_path_draws_the_counts_the_adapter_offers_and_refuses_the_rest_by_name() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let offered = |n: u32| {
        [wgpu::TextureFormat::Rgba16Uint, wgpu::TextureFormat::Depth32Float]
            .iter()
            .all(|&f| rig.gpu.adapter.get_texture_format_features(f).flags.sample_count_supported(n))
    };
    eprintln!("adapter {:?}: offers 4x {} 8x {}", rig.gpu.adapter.get_info().name, offered(4), offered(8));
    let view = first_view(A);
    let mut core = rig.core();
    for n in [1u32, 2, 3, 4, 8, 16] {
        let draws = n == 1 || (matches!(n, 4 | 8) && offered(n));
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
        let got = core.render(&rig.gpu, &rig.r, &view, look(Primary::Mesh { samples: n }, false), A);
        match (draws, got) {
            (true, Ok(_)) => {}
            (true, Err(e)) => panic!("Mesh{{{n}}} is offered here but refused: {e:#}"),
            (false, Ok(_)) => panic!("Mesh{{{n}}} is not offered here but drew"),
            (false, Err(e)) => {
                let msg = format!("{e:#}");
                assert!(msg.contains(&format!("{n}x")) || msg.contains(&format!("not {n}")), "the refusal of Mesh{{{n}}} does not name the count: {msg}");
            }
        }
        rig.no_errors();
    }
    // After every refusal above, the core still draws the app's default as a fresh one does.
    let after = if offered(4) { super::super::MESH_4X } else { Primary::Mesh { samples: 1 } };
    let reused = draw(&rig, &mut core, &scene, &last_view(A), look(after, false), A);
    let mut fresh_core = rig.core();
    let fresh = draw(&rig, &mut fresh_core, &scene, &last_view(A), look(after, false), A);
    assert!(reused.rgba == fresh.rgba && reused.surface == fresh.surface, "after refused counts the core draws {after:?} unlike a fresh core");
    rig.no_errors();
}

/// **On an adapter offering 1x and 4x but not 8x, Mesh{4} (the app's default) draws through
/// the real record path, with water, as on an adapter offering all three; Mesh{8} is refused
/// by name before any GPU work.** The offer is narrowed through the record path's seam
/// (`RenderCore::set_sample_offer`), since both local GPUs offer 8x (ASTRA D1). Oracle: the
/// same frames on a core asking the adapter itself. Skipped where this adapter lacks 4x.
#[test]
fn mesh_4x_draws_through_the_record_path_where_8x_is_not_offered() {
    let Some(mut rig) = rig() else { return };
    let offered4 = [wgpu::TextureFormat::Rgba16Uint, wgpu::TextureFormat::Depth32Float]
        .iter()
        .all(|&f| rig.gpu.adapter.get_texture_format_features(f).flags.sample_count_supported(4));
    if !offered4 {
        eprintln!("skipped: this adapter offers no 4x");
        return;
    }
    let scene = wet_sparse();
    rig.load(&scene);
    let m4 = super::super::MESH_4X;
    let mut narrow = rig.core();
    narrow.set_sample_offer(Some(&[1, 4]));
    let mut full = rig.core();
    for (i, wet) in [false, true].into_iter().enumerate() {
        let view = if i == 0 { first_view(A) } else { last_view(A) };
        let got = draw(&rig, &mut narrow, &scene, &view, look(m4, wet), A);
        let want = draw(&rig, &mut full, &scene, &view, look(m4, wet), A);
        assert!(got.rgba == want.rgba && got.surface == want.surface, "Mesh{{4}} (water {wet}) with 8x not offered draws unlike the adapter's own offer");
        rig.no_errors();
    }
    narrow.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    let e = narrow.render(&rig.gpu, &rig.r, &first_view(A), look(Primary::Mesh { samples: 8 }, false), A).expect_err("Mesh{8} drew though 8x is not offered");
    assert!(format!("{e:#}").contains("8x"), "the refusal does not name 8x: {e:#}");
    rig.no_errors();
    // The refusal leaves the core whole: Mesh{4} again draws as before.
    let got = draw(&rig, &mut narrow, &scene, &last_view(A), look(m4, true), A);
    let want = draw(&rig, &mut full, &scene, &last_view(A), look(m4, true), A);
    assert!(got.rgba == want.rgba && got.surface == want.surface, "Mesh{{4}} after a refused Mesh{{8}} draws unlike before");
    rig.no_errors();
}
