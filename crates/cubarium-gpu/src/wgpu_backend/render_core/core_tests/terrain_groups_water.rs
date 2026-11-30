//! TERRAIN-GROUPS-TESTS: the floors the mesh lends the water (`msLendFloors`, which writes each
//! sample's colour by the group `sampleOf` names) drawn with the saved sample groups against
//! the regrouping reference (`MeshCore::regroup_samples`), byte for byte. A child of
//! `water_far`, sharing its lake, views and counters
//! (`cargo nextest run -p cubarium-gpu --features rtx terrain_groups`).
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::samples_supported;
use crate::wgpu_backend::render_core::Primary;

fn set_regroup(core: &mut RenderCore, on: bool) {
    core.mesh.as_mut().expect("a mesh core after the first mesh frame").regroup_samples = on;
}

/// **Lent floors draw the regrouped picture with saved groups, at 4 and 8 samples, split and
/// unsplit, uncapped and under caps of two texels with and without classes.** The lake at
/// WATER-FAR's far views with every water lever at its default (floors lent to the extra pass
/// and the shade): the picture, the water's depth and the surface equal the reference's, every
/// water counter and every mesh counter but the grouping reads is the same, and some frame
/// lends floors (so the per-sample lending is drawn). Rejects a sample's floor written for
/// another sample's group (a wrong `sampleOf`), a sky sample lent as a floor, and a pixel read
/// from the wrong list entry at 8x.
#[test]
fn lent_floors_draw_the_regrouped_picture_with_saved_groups() {
    let Some((rig, mut core, _)) = lake_rig(false, ShadeCap::OFF) else { return };
    let classes = ShadeCap { classes: true, ..BORROW_ANY };
    let (mut lent, mut frames) = (0u32, 0u32);
    for samples in [4, 8] {
        if let Err(e) = samples_supported(&rig.gpu, samples) {
            assert_ne!(samples, 4, "4x is the default look: {e}");
            eprintln!("skipped 8x: {e}");
            continue;
        }
        let look = CoreLook { primary: Primary::Mesh { samples }, ..far_look() };
        for (what, view) in far_views() {
            for (cap_name, cap) in [("uncapped", ShadeCap::OFF), ("cap 2, any class", BORROW_ANY), ("cap 2, classes", classes)] {
                core.set_shade_cap(cap);
                for split in [false, true] {
                    core.set_split_extra(split);
                    let at = format!("{what}, {samples}x, {cap_name}, split {split}");
                    let _ = frame(&rig, &mut core, &view, look, PIC);
                    set_regroup(&mut core, true);
                    let (reference, old) = counted(&rig, &mut core, &view, look);
                    set_regroup(&mut core, false);
                    let (saved, new) = counted(&rig, &mut core, &view, look);
                    same_water(&saved, &reference, &at);
                    assert!(saved.surface == reference.surface, "{at}: the surfaces differ");
                    assert_eq!(old.water, new.water, "{at}: a water counter moved");
                    assert_eq!((old.listed, old.other, old.reused, old.borrowed, old.capped_px), (new.listed, new.other, new.reused, new.borrowed, new.capped_px), "{at}");
                    // Past the job room `shaded` hangs on the threads' order even between two
                    // reference frames (the job pass shades the slots a pixel that did not fit
                    // reserved): compared only within it.
                    let room = (PIC.0 * PIC.1 * 3).div_ceil(2);
                    if !(split && (old.jobs >= room || new.jobs >= room)) {
                        assert_eq!((old.shaded, old.jobs), (new.shaded, new.jobs), "{at}");
                    }
                    assert_eq!(new.representative_reads, (1 + u32::from(split)) * new.listed_texels, "{at}");
                    assert!(new.listed > 0, "{at}: nothing listed");
                    lent += new.water.floor_want;
                    frames += 1;
                }
            }
        }
        eprintln!("{samples}x: ok");
    }
    assert!(lent > 0, "no frame lent a floor in {frames} frames: the lending is idle");
    rig.no_errors();
}
