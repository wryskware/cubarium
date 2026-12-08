//! DIRS-TESTS (independent pass over FINE-DIRS, no device): **sorting a level by direction
//! keeps every per-face record with its own face, and a swaying plant keeps the directions its
//! sway can turn toward the eye, whichever quarter it is turned by.**
//!
//! Expectations are worked by hand from the fixtures (each face's voxel names the bone it must
//! carry; the plant's sway is measured as `rcore_fine.wgsl`'s `fineCorner` states it: along the
//! world's +x by the tip times `(h / top)^exponent`). Nothing here pins a tuned value.
#![forbid(unsafe_code)]

use super::{EntryGpu, Toward, entry_dirs};
use crate::fine::{self, by_direction, word_face, word_voxel};
use crate::fine_skin::{MeshVoxel, SkinRecord, model_from_voxels_in};

/// The bone a voxel `p` (finest voxels) of the skin fixture carries: one per 2 x 2 x 2 block,
/// so a coarser level's voxel (one block) carries it too.
fn block_bone(p: [i32; 3]) -> u8 {
    let b = p.map(|v| v.div_euclid(2));
    (b[0] + 2 * b[1] + 6 * b[2]) as u8
}

/// **A skinned model's builder leaves each face with its own voxel's skin record.** A 4 x 6 x 4
/// block of voxels, each bound wholly to the bone of its 2 x 2 x 2 block (12 bones), built two
/// levels deep: the builder makes faces voxel by voxel and then sorts them by direction. At
/// every level, every face's record must name the bone of the voxel that face belongs to (its
/// heaviest joint). Rejects a sort that moves the faces but leaves the records where they were
/// (a record then names the voxel whose face used to be at that index), and a sort that drops
/// the records.
#[test]
fn dirs_indep_a_skinned_models_records_stay_with_their_faces() {
    let voxels: Vec<MeshVoxel> = (0..4)
        .flat_map(|x| (0..6).flat_map(move |y| (0..4).map(move |z| [x, y, z])))
        .map(|p| MeshVoxel { p, srgb: [200, 120, 40], inf: [(block_bone(p), 1.0), (0, 0.0), (0, 0.0), (0, 0.0)] })
        .collect();
    let m = model_from_voxels_in("dirs-indep skin", &voxels, 1.0, 2, None).expect("the fixture builds");
    assert_eq!(m.levels.len(), 2);
    for (k, level) in m.levels.iter().enumerate() {
        assert!(!level.faces.is_empty(), "level {k} has faces");
        assert_eq!(level.skin.len(), level.faces.len(), "level {k}: a record a face");
        assert!(by_direction(&level.faces), "level {k}: the builder keeps its faces by direction");
        // Whole finest voxels a voxel of this level spans, and its box's first voxel.
        let span = 1i32 << k;
        let min = level.origin.map(|o| (o / level.size).round() as i32);
        let mut bones_seen = std::collections::BTreeSet::new();
        let mut directions_seen = 0u8;
        for (i, (face, rec)) in level.faces.iter().zip(&level.skin).enumerate() {
            let c = word_voxel(face[0]);
            // The voxel in finest voxels (its first finest voxel): its block's bone.
            let p: [i32; 3] = std::array::from_fn(|a| (min[a] + c[a] as i32) * span);
            let want = block_bone(p);
            let r = SkinRecord::unpack(*rec);
            let heaviest = (0..4).max_by_key(|&j| r.weights[j]).unwrap();
            assert!(r.weights[heaviest] > 0, "level {k} face {i}: an empty record {r:?}");
            assert_eq!(
                r.joints[heaviest], want,
                "level {k} face {i} (voxel {c:?}, direction {}): its record names bone {} (weights {:?}), its voxel's is {want}",
                word_face(face[0]), r.joints[heaviest], r.weights
            );
            bones_seen.insert(want);
            directions_seen |= 1 << word_face(face[0]);
        }
        assert!(bones_seen.len() >= 4, "level {k}: the fixture's faces carry several bones ({bones_seen:?})");
        assert_eq!(directions_seen, fine::ALL_DIRS, "level {k}: the fixture has faces of every direction");
    }
}

/// The swaying plant the GPU check draws (`plant_visibility::fine_dirs_plants_indep`): its
/// level's voxel 0.25, box from (-0.75, 0, -0.75), 6 x 12 x 6 voxels, rooted at `root` (a
/// cell's low corner), turned `quarter` quarter turns as `FinePass::prepare` places a plant
/// (`turn`: the model's x and z in the world). Its tip lives on the device; the entry carries
/// that it sways, its exponent (1) and its top (3 voxels).
fn plant(root: [f32; 3], quarter: u8, sway: bool) -> EntryGpu {
    let (ax, az) = match quarter & 3 {
        0 => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        1 => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        2 => ([-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        _ => ([0.0, 0.0, 1.0], [-1.0, 0.0, 0.0]),
    };
    let v = |a: [f32; 3]| [a[0], a[1], a[2], 0.0];
    EntryGpu {
        pos: [root[0] + 0.5, root[1], root[2] + 0.5, 0.25],
        ax: v(ax),
        ay: [0.0, 1.0, 0.0, 0.0],
        az: v(az),
        origin: [-0.75, 0.0, -0.75, 3.0],
        sway: if sway { [0.0, 1.0, 1.0, 3.0] } else { [0.0; 4] },
        k: [-1, 0, 0, 0],
        ..EntryGpu::default()
    }
}

/// The face number whose normal, turned by `e`'s axes, is the world's `n` (a unit axis).
fn face_toward(e: &EntryGpu, n: [f32; 3]) -> u32 {
    let axes = [e.ax, e.ay, e.az];
    for (i, a) in axes.iter().enumerate() {
        let d = a[0] * n[0] + a[1] * n[1] + a[2] * n[2];
        if d > 0.5 {
            return 2 * i as u32 + 1;
        }
        if d < -0.5 {
            return 2 * i as u32;
        }
    }
    unreachable!("an axis-aligned fixture")
}

/// **A swaying plant keeps the side its sway turns toward the eye, about whichever of its
/// axes lies along the world's x.** The plant's box spans the world's x from 18.75 to 20.25.
/// An eye at x 20.5 is past its high side, so a plant standing still shows it no face turned
/// to -x; but a tip of 3 voxels (the plant pass's tips reach a few voxels) carries the crown's
/// top voxel (its middle 2.375 over the root, so 2.375 / 3 of the tip) 2.375 along +x, and its
/// -x face to x 21.125, past the eye: turned to it. So with sway, every quarter turn must keep
/// the face direction that points to the world's -x, which is the model's -x, -z, +x and +z in
/// turn (the same with the eye at x 18.5, a tip of -3 and the world's +x). Rejects a cull that
/// frees only the model's own x axis (a sway taken to move along the model's x, so the quarter
/// turned plants lose their crown's side), and one that ignores the sway.
#[test]
fn dirs_indep_a_swaying_plant_keeps_the_side_its_sway_can_show_at_every_quarter() {
    let root = [19.0, 4.0, 10.0];
    let dims = [6u32, 12, 6];
    for (eye_x, tip, n) in [(20.5f32, 3.0f32, [-1.0f32, 0.0, 0.0]), (18.5, -3.0, [1.0, 0.0, 0.0])] {
        let eye = [eye_x, 6.5, 6.0];
        // The worked face: the crown's top voxel on the side turned to the eye, moved by the tip.
        let c_y = 11.0f32;
        let h = (c_y + 0.5) * 0.25 - 0.5;
        let shift = tip * (h / 3.0);
        let side = if n[0] < 0.0 { 18.75 } else { 20.25 };
        let mid_x = side + shift;
        assert!(n[0] * (eye[0] - mid_x) > 0.0, "fixture: the swayed face at x {mid_x} turns to the eye at x {eye_x}");
        assert!(n[0] * (eye[0] - side) <= 0.0, "fixture: unswayed, that side turns from the eye");
        for quarter in 0..4u8 {
            let still = plant(root, quarter, false);
            let f = face_toward(&still, n);
            let without = entry_dirs(&still, dims, Toward::Eye(eye));
            assert_eq!(without >> f & 1, 0, "fixture, quarter {quarter}: standing still, face {f} (world {n:?}) is left out ({without:06b})");
            let swaying = plant(root, quarter, true);
            let with = entry_dirs(&swaying, dims, Toward::Eye(eye));
            assert_eq!(with >> f & 1, 1, "quarter {quarter}, tip {tip}: face {f} (world {n:?}) can face the eye at x {eye_x} once swayed, but is left out ({with:06b})");
        }
    }
}
