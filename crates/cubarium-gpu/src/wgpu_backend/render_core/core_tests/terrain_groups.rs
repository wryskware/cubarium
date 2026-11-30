//! TERRAIN-GROUPS-TESTS: device checks that the sample groups `shade` keeps for the terrain's
//! extra passes are the groups (`mesh_shade.wgsl` msGroupWord / msListedGroups).
//!
//! Contract (TERRAIN-GROUPS' brief): the picture and the surface buffer are unchanged at 1, 4
//! and 8 samples, split and unsplit; the visibility reads to group a listed pixel's samples fall
//! from one grouping a pass to one in `shade` plus one representative read a texel in each later
//! pass, and no other counter moves. Oracle: the same frame drawn with the reference switch
//! (`MeshCore::regroup_samples`: both later passes group the samples by key again, as before the
//! change), byte for byte, on small hand-built worlds and views chosen to put many partition
//! shapes in their pixels: far zoom (a texel a quarter of a pixel or less: up to eight texels a
//! pixel at 8x), pillars and floating cells against the sky (sky samples beside terrain in every
//! position), straight down on flat tops (groups tied in depth), the ring's seam and chunk
//! seams, the slicer's cut tops, and leaf-cutout glyphs over the terrain. Under no cap, caps of
//! one and two texels, with and without classes. A child of `far_split`, sharing its frames,
//! counters and worlds. GPU tests skip without an adapter
//! (`cargo nextest run -p cubarium-gpu --features rtx terrain_groups`).
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::samples_supported;

/// The far-zoom caps: none; one texel and two, always holding, with and without classes (cap 2
/// with classes borrows on its face plane only, else shades).
fn caps() -> [(&'static str, ShadeCap); 5] {
    let cap = |texels, any_face, classes| ShadeCap { texels, under_px: 1.0e9, any_face, plants_under_px: 0.0, classes };
    [
        ("uncapped", ShadeCap::OFF),
        ("cap 1, classes", cap(1, true, true)),
        ("cap 1, no classes", cap(1, true, false)),
        ("cap 2, classes, own plane", cap(2, false, true)),
        ("cap 2, no classes", cap(2, true, false)),
    ]
}

fn set_regroup(core: &mut RenderCore, on: bool) {
    core.mesh.as_mut().expect("a mesh core after the first mesh frame").regroup_samples = on;
}

/// What a fixture's frames reached, so the equality is not idle.
#[derive(Default)]
struct Reached {
    listed: u32,
    texels: u32,
    capped: u32,
    borrowed: u32,
    jobs: u32,
    frames: u32,
}

/// The frame with saved groups against the regrouping reference, byte for byte, and the
/// counters: only the grouping reads differ, as `S x PX + passes x S x listed` against `S x PX`
/// plus one representative read a listed texel a pass.
fn saved_against_regrouped(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook, split: bool, at: &str) -> WorkCounts {
    let samples = match look.primary {
        Primary::Mesh { samples } => samples,
        _ => unreachable!("the mesh primary"),
    };
    let _ = frame(rig, core, scene, view, look);
    set_regroup(core, true);
    let (reference, old) = counted(rig, core, scene, view, look);
    set_regroup(core, false);
    let (saved, new) = counted(rig, core, scene, view, look);
    same_picture(&saved, &reference, at);
    let (a, b) = (pass_counters(&old), pass_counters(&new));
    // 24 and 25 are the grouping and representative reads; every other counter is the same.
    // Past the job room (FAR-512's 1.5 a pixel), `shaded`, `jobs` and `extra_suns` (10, 14, 15)
    // hang on the threads' order even between two reference frames (the job pass also shades
    // the slots a pixel that did not fit reserved: see this package's report), so there they
    // are left out.
    let room = (PX * 3).div_ceil(2) as u32;
    let overflow = split && (old.jobs >= room || new.jobs >= room);
    for i in (0..a.len()).filter(|&i| i != 24 && i != 25 && !(overflow && matches!(i, 10 | 14 | 15))) {
        assert_eq!(a[i], b[i], "{at}: counter {i} moved: regrouped {old:?}, saved {new:?}");
    }
    assert_eq!(old.water, new.water, "{at}: the water's counters moved");
    let passes = 1 + u32::from(split);
    let px = PIC.0 * PIC.1;
    assert_eq!(new.group_reads, samples * px, "{at}: shade groups every pixel's samples once");
    assert_eq!(old.group_reads, samples * px + passes * samples * new.listed, "{at}: the reference regroups in each later pass");
    assert_eq!(old.representative_reads, 0, "{at}");
    assert_eq!(new.representative_reads, passes * new.listed_texels, "{at}: one read a listed texel a pass");
    assert!(new.listed_texels >= 2 * new.listed && new.listed_texels <= samples * new.listed, "{at}: {} texels in {} listed pixels", new.listed_texels, new.listed);
    new
}

/// Every cap, split and unsplit, at 4 and 8 samples (where the adapter offers 8), for each view.
fn sweep(rig: &Rig, scene: &Scene, views: &[(&str, CoreView)], base: CoreLook) -> Reached {
    let mut core = rig.core();
    let mut r = Reached::default();
    for samples in [4, 8] {
        if let Err(e) = samples_supported(&rig.gpu, samples) {
            assert_ne!(samples, 4, "4x is the default look: {e}");
            eprintln!("skipped 8x: {e}");
            continue;
        }
        let look = CoreLook { primary: Primary::Mesh { samples }, ..base };
        for (what, view) in views {
            for (cap_name, cap) in caps() {
                core.set_shade_cap(cap);
                for split in [false, true] {
                    core.set_split_extra(split);
                    let at = format!("{what}, {samples}x, {cap_name}, split {split}");
                    let n = saved_against_regrouped(rig, &mut core, scene, view, look, split, &at);
                    assert!(n.listed > 0, "{at}: no listed pixels");
                    r.listed += n.listed;
                    r.texels += n.listed_texels;
                    r.capped += n.capped_px;
                    r.borrowed += n.borrowed;
                    r.jobs += n.jobs;
                    r.frames += 1;
                }
            }
            eprintln!("{what}, {samples}x: ok");
        }
    }
    assert!(r.capped > 0 && r.borrowed > 0, "no cap ever held or borrowed: the capped cases are idle");
    assert!(r.jobs > 0, "the split made no jobs: the split cases are idle");
    rig.no_errors();
    r
}

/// **Far pillars on a deep world draw the regrouped picture with saved groups: across the
/// ring's seam and chunk seams, straight down on flat tops (equal depths), and cut by the
/// slicer (its cut-top faces).** The far views of `far_split`'s pillar world (a texel at most
/// a quarter of a pixel's width: up to four texels a pixel at 4x, eight at 8x); the sliced
/// view meets the slicer's cut tops beside uncut floor. At 8x the mean listed pixel meets
/// more texels than at 4x could hold (more than four), so 8x's wider partitions are drawn.
/// Rejects a decode that loses or merges a group (a texel takes another's colour or none),
/// a representative that is not its group's sample (another texel's key, so a neighbour's
/// colour is reused for it), a sky sample counted as terrain, and an 8x entry read as x | y.
#[test]
fn saved_groups_draw_the_regrouped_far_pillars_across_seams_flat_tops_and_cut_tops() {
    let Some(mut rig) = big_rig() else { return };
    let world = big_world();
    rig.load(&world);
    let down = CoreCamera::orthographic([32.0, 2.0, 32.0], 0.0, 90.0, 56.0).view(PIC);
    let views = [
        ("far across the ring seam", CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 60.0, 44.0).view(PIC)),
        ("far straight down, flat tops", down),
        ("far straight down, cut at 5", sliced(&down, Some(5))),
    ];
    let r = sweep(&rig, &world, &views, mesh_look());
    eprintln!("{} frames, {} listed pixels, {} texels", r.frames, r.listed, r.texels);
}

/// **Floating cells and pillars against the sky, and leaf-cutout glyphs over the terrain, draw
/// the regrouped picture with saved groups.** The sparse world (single cells in the air, either
/// side of brick and ring seams, pillars) seen low over the horizon, so sky samples sit beside
/// terrain in any sample position, sample 0 included; and the stamped world on leaf cutouts
/// (a hole at every other texel, so a glyph texel's samples share the pixel with what lies
/// behind it, stamped and terrain mixed), near and far. Rejects the sky decoded as a group (or
/// a group as sky), a group whose first sample is not where the label sequence starts it, and
/// a stamped texel's group given a terrain key.
#[test]
fn saved_groups_draw_the_regrouped_sky_edges_and_stamped_glyphs() {
    let Some(rig) = rig() else { return };
    let mut rig = mesh_glyphs::leafy_rig(rig.gpu);
    let sky = sparse();
    rig.load(&sky);
    let low = [
        ("sparse cells against the sky, low", CoreCamera::orthographic([20.0, 8.0, 12.0], 30.0, 6.0, 30.0).view(PIC)),
        ("sparse cells against the sky, perspective", CoreCamera::perspective([20.0, 8.0, 0.0], 0.0, 4.0, 60.0, 40.0).view(PIC)),
    ];
    let r = sweep(&rig, &sky, &low, mesh_look());
    eprintln!("sky: {} frames, {} listed pixels", r.frames, r.listed);

    let glyphs = mesh_glyphs::stamped_scene();
    mesh_glyphs::load_leafy(&mut rig, &glyphs);
    let views = [
        ("leaf glyphs, tree near", mesh_glyphs::near_views()[0].1),
        ("leaf glyphs, the seam", mesh_glyphs::near_views()[2].1),
        ("leaf glyphs, far", CoreCamera::orthographic([20.0, 5.0, 12.0], 30.0, 45.0, 30.0).view(PIC)),
    ];
    let look = CoreLook { stamped: true, haze: false, ..mesh_look() };
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &glyphs.cells).expect("sync meshes");
    let (_, n) = counted(&rig, &mut core, &glyphs, &views[2].1, look);
    assert!(n.main_stamped > 0 && n.other_stamped > 0, "the far glyph view lists no stamped texel: {n:?}");
    let r = sweep(&rig, &glyphs, &views, look);
    eprintln!("glyphs: {} frames, {} listed pixels", r.frames, r.listed);
}

/// **At one sample nothing is listed, no group word is written and the picture is the
/// reference's.** The far pillars at 1x, uncapped and under cap 1 with classes, split and
/// unsplit: no listed pixel or listed texel, no representative read, one grouping read a pixel,
/// and the same picture with the reference switch on. (A listed pixel is the only one whose
/// word is not zero: `shade` writes the word only for it.)
#[test]
fn at_one_sample_nothing_is_listed_and_the_picture_is_the_reference() {
    let Some(mut rig) = big_rig() else { return };
    let world = big_world();
    rig.load(&world);
    let view = CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 60.0, 44.0).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, ..mesh_look() };
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &world.cells).expect("sync meshes");
    let _ = frame(&rig, &mut core, &world, &view, look);
    for (cap_name, cap) in [caps()[0], caps()[1]] {
        core.set_shade_cap(cap);
        for split in [false, true] {
            core.set_split_extra(split);
            let at = format!("1x, {cap_name}, split {split}");
            set_regroup(&mut core, true);
            let (reference, old) = counted(&rig, &mut core, &world, &view, look);
            set_regroup(&mut core, false);
            let (saved, new) = counted(&rig, &mut core, &world, &view, look);
            same_picture(&saved, &reference, &at);
            assert_eq!(pass_counters(&old), pass_counters(&new), "{at}: a counter moved at 1x");
            assert!(new.main > 0, "{at}: nothing drawn");
            assert_eq!((new.listed, new.listed_texels, new.representative_reads), (0, 0, 0), "{at}: {new:?}");
            assert_eq!(new.group_reads, PIC.0 * PIC.1, "{at}: one grouping read a pixel");
        }
    }
    rig.no_errors();
}
