//! Independent POLLINATION-3 requirements, with explicit targets and hand-built cover.
//! Touching includes edges/corners as specified by bloom.rs; the x seam is a cell boundary.
//! For integer T, we interpret "~T/2 to 2T" as ceil(T/2)..=2T-1: round the
//! lower count up, and exclude 2T because that count must split. This is checked
//! per piece, not as an average that could hide slivers. Exact cut locations are
//! deliberately unspecified. Snapshot reload is only a fresh-index oracle;
//! patch membership, counts, isolation and least-face names have separate assertions.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{
    Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineId, VineSeed, snapshot,
};

fn world(width: u32, depth: u32, south_wall: bool) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 24,
        depth,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock {
            start_hour: 12.0,
            ..DayClock::default()
        },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let water = m.pore_capacity(Material::Soil)
        * w.config().voxel_volume()
        * m.field_capacity(Material::Soil);
    for x in 0..i64::from(width) {
        for z in 0..depth {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
                w.apply(WorldCommand::AddWater {
                    x,
                    y,
                    z,
                    volume_m3: water,
                });
            }
            if if south_wall { z == 6 } else { x == 6 } {
                for y in 1..=20 {
                    w.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Rock,
                    });
                }
            }
        }
    }
    w
}

fn config(target: u32, root: u32) -> FloraConfig {
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.faces_per_bloom = f64::from(target);
    v.bloom_span_m = f64::from(root) * 0.25;
    // FRUIT-BUNCH: every face a bunch of its own (a square of one face), as before bunches:
    // this file is about the spur clock and the blooms, not where bunches hang
    // (`vine_bunch.rs` is).
    v.bunch_square = 1;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_share = 0.0;
    c
}

fn west(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

fn rectangle(y: u32, z: u32, rows: u32, cols: u32) -> Vec<Face> {
    (y..y + rows)
        .flat_map(|y| (z..z + cols).map(move |z| west(y, z)))
        .collect()
}

fn seed(flora: &mut Flora, w: &World, first: Face) -> VineId {
    let (x, z) = match first.dir {
        FaceDir::NegX => (i64::from(first.x) - 1, first.z),
        FaceDir::PosX => (i64::from(first.x) + 1, first.z),
        FaceDir::NegZ => (i64::from(first.x), first.z - 1),
        _ => unreachable!("fixture uses these three side directions"),
    };
    flora
        .seed_vine(
            w,
            VineSeed {
                root: Site {
                    x: x.rem_euclid(i64::from(w.config().width)) as u32,
                    y: first.y - 1,
                    z,
                },
                first,
                reserve: 1e4,
                lineage: None,
            },
        )
        .expect("fixture: vine roots")
}

fn grow(flora: &mut Flora, w: &World, faces: &[Face]) -> VineId {
    let id = seed(flora, w, faces[0]);
    for &f in &faces[1..] {
        assert!(flora.cover_face(w, id, f, 1.0), "fixture: cover {f:?}");
    }
    id
}

fn names(flora: &Flora, faces: &[Face]) -> BTreeMap<Face, Face> {
    faces
        .iter()
        .map(|&f| (f, flora.view().cover.bloom_of(f)))
        .collect()
}

/// Cross-check both public queries: exact, disjoint coverage and the least covered face.
fn partition(flora: &Flora, faces: &[Face]) -> BTreeMap<Face, BTreeSet<Face>> {
    let cover = flora.view().cover;
    let mut out: BTreeMap<Face, BTreeSet<Face>> = BTreeMap::new();
    for &f in faces {
        assert!(cover.face(f).is_some(), "covered input {f:?}");
        assert!(
            out.entry(cover.bloom_of(f)).or_default().insert(f),
            "duplicate fixture face"
        );
    }
    assert_eq!(
        cover.face_count(),
        faces.len(),
        "exact cover, no unexpected faces"
    );
    let mut seen = BTreeSet::new();
    let mut seen_slots = BTreeSet::new();
    for (&name, members) in &out {
        assert_eq!(
            Some(&name),
            members.first(),
            "a bloom is named by its least face"
        );
        let slots: BTreeSet<_> = cover.bloom_slots(name).into_iter().collect();
        assert_eq!(slots.len(), members.len(), "one slot per member");
        for &f in members {
            let actual = cover.bloom_slots(f);
            assert_eq!(actual.len(), slots.len(), "no duplicate slots");
            assert_eq!(
                actual.into_iter().collect::<BTreeSet<_>>(),
                slots,
                "same membership for {f:?}"
            );
        }
        for slot in slots {
            assert!(slot < cover.face_count(), "valid storage slot");
            assert!(seen_slots.insert(slot), "blooms have disjoint slots");
        }
        for &f in members {
            assert!(seen.insert(f), "a face belongs to exactly one bloom");
        }
    }
    assert_eq!(seen, faces.iter().copied().collect());
    out
}

fn assert_fresh(flora: &Flora, faces: &[Face]) {
    let mut fresh = snapshot::decode(&snapshot::encode(flora)).expect("fixture: reload");
    assert!(
        !fresh.visit_face(faces[0]),
        "fixture: flowering disabled; rebuild books no visit"
    );
    assert_eq!(
        names(flora, faces),
        names(&fresh, faces),
        "upkeep equals a fresh grouping"
    );
}

fn shuffle(faces: &mut [Face], state: &mut u64) {
    for i in (1..faces.len()).rev() {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        faces.swap(i, (*state % (i as u64 + 1)) as usize);
    }
}

#[test]
fn disconnected_patches_never_share_a_bloom() {
    let w = world(12, 16, false);
    for (a, b) in [
        (rectangle(3, 2, 3, 1), rectangle(3, 4, 3, 1)),
        (vec![west(3, 0)], rectangle(3, 2, 8, 5)),
    ] {
        let mut flora = Flora::new(config(10, 16));
        grow(&mut flora, &w, &a);
        grow(&mut flora, &w, &b);
        let all: Vec<_> = a.iter().chain(&b).copied().collect();
        let groups = partition(&flora, &all);
        let left: BTreeSet<_> = names(&flora, &a).into_values().collect();
        let right: BTreeSet<_> = names(&flora, &b).into_values().collect();
        assert!(
            left.is_disjoint(&right),
            "disconnected patches share a bloom"
        );
        assert_eq!(left.len(), 1, "the tiny patch remains whole");
        assert_eq!(
            groups[&a[0]].len(),
            a.len(),
            "no faces borrowed from the block"
        );
    }
}

#[test]
fn threshold_and_piece_sizes_follow_the_explicit_target() {
    let w = world(12, 16, false);
    // These patches cross fixed spatial grid lines while remaining below 2T.
    for t in [4, 8, 13] {
        for n in [1, t, 2 * t - 1] {
            let faces: Vec<_> = (0..n).map(|i| west(3 + i / 8, 5 + i % 8)).collect();
            let mut flora = Flora::new(config(t, 16));
            grow(&mut flora, &w, &faces);
            assert_eq!(
                partition(&flora, &faces).len(),
                1,
                "n={n} < 2T={}, T={t}",
                2 * t
            );
        }
    }
    // Exact 2T boundary, then larger regular patches. Counts, never cut positions, are the oracle.
    for (t, faces) in [4, 6, 8]
        .into_iter()
        .map(|t| (t, rectangle(3, 0, 1, 2 * t)))
        .chain([4, 8, 12].into_iter().map(|t| (t, rectangle(3, 0, 8, 8))))
    {
        let mut flora = Flora::new(config(t, 16));
        grow(&mut flora, &w, &faces);
        let groups = partition(&flora, &faces);
        assert!(
            groups.len() > 1,
            "n={} >= 2T must split, T={t}",
            faces.len()
        );
        for members in groups.values() {
            assert!(
                (t.div_ceil(2) as usize..(2 * t) as usize).contains(&members.len()),
                "T={t}, piece={}",
                members.len()
            );
        }
    }
}

#[test]
fn a_forced_split_keeps_every_piece_at_least_half_target() {
    let w = world(12, 16, false);
    let t: u32 = 10;
    // One connected 20-face patch: a single tip at z=7 touches the 19-face body at z>=8.
    let mut faces = vec![west(3, 7)];
    faces.extend(rectangle(3, 8, 3, 6));
    faces.push(west(3, 14));
    let mut flora = Flora::new(config(t, 16));
    grow(&mut flora, &w, &faces);
    let sizes: Vec<_> = partition(&flora, &faces)
        .values()
        .map(BTreeSet::len)
        .collect();
    assert!(sizes.len() > 1, "20 = 2T must split");
    assert!(
        sizes
            .iter()
            .all(|&n| n >= t.div_ceil(2) as usize && n < (2 * t) as usize),
        "T={t}: expected each piece in 5..20, got {sizes:?}"
    );
}

#[test]
fn local_cover_and_clear_leave_untouched_patches_unchanged() {
    let mut w = world(12, 16, false);
    let mut flora = Flora::new(config(6, 16));
    let left = rectangle(3, 0, 3, 1);
    let right = rectangle(3, 2, 3, 1);
    let id = grow(&mut flora, &w, &left);
    grow(&mut flora, &w, &right);
    let local = [left.clone(), right.clone()].concat();
    assert_eq!(
        names(&flora, &local)
            .into_values()
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
    let remote = rectangle(3, 10, 6, 6);
    grow(&mut flora, &w, &remote);
    let unchanged = names(&flora, &remote);
    let edit = west(3, 1);
    assert!(flora.cover_face(&w, id, edit, 1.0));
    assert_eq!(
        names(&flora, &local)
            .into_values()
            .collect::<BTreeSet<_>>()
            .len(),
        1,
        "the bridge joins the two small patches"
    );
    assert_eq!(
        names(&flora, &remote),
        unchanged,
        "cover changed an untouched patch in the same cell"
    );
    w.apply(WorldCommand::SetMaterial {
        x: 6,
        y: edit.y,
        z: edit.z,
        material: Material::Air,
    });
    flora.step(&mut w);
    assert!(
        flora.view().cover.face(edit).is_none(),
        "fixture: exactly the edited face cleared"
    );
    assert_eq!(
        names(&flora, &local)
            .into_values()
            .collect::<BTreeSet<_>>()
            .len(),
        2,
        "clearing the bridge parts the patches again"
    );
    let all: Vec<_> = local.iter().chain(&remote).copied().collect();
    partition(&flora, &all);
    assert_eq!(
        names(&flora, &remote),
        unchanged,
        "clear changed an untouched patch in the same cell"
    );
    assert_fresh(&flora, &all);
}

#[test]
fn growth_orders_and_single_face_removals_equal_fresh_grouping() {
    let w = world(12, 24, false);
    let faces = rectangle(3, 0, 8, 8);
    let mut expected = None;
    let mut state = 0x31a9_b4e2_701c_65d8;
    for _ in 0..3 {
        let mut flora = Flora::new(config(8, 16));
        let id = seed(&mut flora, &w, faces[0]);
        let mut covered = vec![faces[0]];
        let mut pending = faces[1..].to_vec();
        shuffle(&mut pending, &mut state);
        while !pending.is_empty() {
            let before = pending.len();
            pending.retain(|&f| {
                if !flora.cover_face(&w, id, f, 1.0) {
                    return true;
                }
                covered.push(f);
                assert_fresh(&flora, &covered);
                false
            });
            assert!(
                pending.len() < before,
                "fixture: reachable cover makes progress"
            );
        }
        if let Some(want) = &expected {
            assert_eq!(
                &names(&flora, &faces),
                want,
                "growth order changed the final blooms"
            );
        } else {
            expected = Some(names(&flora, &faces));
        }
        // Append another cell last, so removal swaps a foreign cell's slot into this one.
        let other = rectangle(3, 18, 2, 2);
        grow(&mut flora, &w, &other);
        covered.extend(other);
        let mut cleared_world = w.clone();
        for f in [west(5, 3), west(6, 3), west(7, 3), west(4, 1)] {
            cleared_world.apply(WorldCommand::SetMaterial {
                x: 6,
                y: f.y,
                z: f.z,
                material: Material::Air,
            });
            flora.step(&mut cleared_world);
            assert!(
                flora.view().cover.face(f).is_none(),
                "fixture: cleared {f:?}"
            );
            covered.retain(|&g| g != f);
            partition(&flora, &covered);
            assert_fresh(&flora, &covered);
        }
    }
}

#[test]
fn opposite_directions_never_share_or_reshape_blooms() {
    let w = world(12, 16, false);
    let mut flora = Flora::new(config(6, 16));
    let west_faces = rectangle(3, 2, 4, 4);
    let east_faces: Vec<_> = west_faces
        .iter()
        .map(|f| Face::new(f.x, f.y, f.z, FaceDir::PosX))
        .collect();
    grow(&mut flora, &w, &west_faces);
    let before = names(&flora, &west_faces);
    grow(&mut flora, &w, &east_faces);
    assert_eq!(
        names(&flora, &west_faces),
        before,
        "opposite direction reshaped the first"
    );
    let a: BTreeSet<_> = before.into_values().collect();
    let b: BTreeSet<_> = names(&flora, &east_faces).into_values().collect();
    assert!(a.is_disjoint(&b), "opposite directions share a bloom");
    partition(&flora, &[west_faces, east_faces].concat());
}

#[test]
fn root_boundaries_and_the_x_seam_keep_patches_apart() {
    let w = world(12, 12, true);
    let mut flora = Flora::new(config(20, 8));
    let xs = [6, 7, 8, 9, 10, 11, 0, 1];
    let faces: Vec<_> = (3..=5)
        .flat_map(|y| xs.map(|x| Face::new(x, y, 6, FaceDir::NegZ)))
        .collect();
    grow(&mut flora, &w, &faces); // One vine actually crosses both x=8 and the wrap 11 -> 0.
    let groups = partition(&flora, &faces);
    let expected = [
        faces
            .iter()
            .copied()
            .filter(|f| f.x <= 1)
            .collect::<BTreeSet<_>>(),
        faces
            .iter()
            .copied()
            .filter(|f| (6..=7).contains(&f.x))
            .collect(),
        faces.iter().copied().filter(|f| f.x >= 8).collect(),
    ];
    assert_eq!(
        groups.len(),
        3,
        "three sub-2T patches, separated by a root side and the seam"
    );
    for patch in expected {
        let name = *patch.first().unwrap();
        assert_eq!(
            groups.get(&name),
            Some(&patch),
            "each side stays whole and isolated"
        );
    }
    assert_fresh(&flora, &faces);

    // The other two cube axes: one sheet crosses y=8 and z=8, making four patches.
    let w = world(12, 16, false);
    let mut flora = Flora::new(config(20, 8));
    let sheet = rectangle(3, 6, 8, 4);
    grow(&mut flora, &w, &sheet);
    let groups = partition(&flora, &sheet);
    assert_eq!(groups.len(), 4, "both y and z root sides separate patches");
    for ys in [3..8, 8..11] {
        for zs in [6..8, 8..10] {
            let expected: BTreeSet<_> = sheet
                .iter()
                .copied()
                .filter(|f| ys.contains(&f.y) && zs.contains(&f.z))
                .collect();
            assert_eq!(
                groups.get(expected.first().unwrap()),
                Some(&expected),
                "one whole patch per y/z cube quadrant"
            );
        }
    }
    assert_fresh(&flora, &sheet);
}

#[test]
fn zero_target_makes_every_face_its_own_bloom() {
    let w = world(12, 16, false);
    let mut flora = Flora::new(config(0, 16));
    let faces = rectangle(3, 3, 4, 5);
    grow(&mut flora, &w, &faces);
    assert_eq!(partition(&flora, &faces).len(), faces.len());
    for &f in &faces {
        assert_eq!(
            flora.view().cover.bloom_of(f),
            f,
            "zero target: own face name"
        );
    }
    assert_fresh(&flora, &faces);
}

#[test]
fn a_patch_cut_bloom_opens_together_and_one_visit_is_booked_once() {
    let mut w = world(12, 16, false);
    let mut c = config(8, 16);
    let v = &mut c.latticevine;
    v.spur_share = 0.9;
    v.bud_s = DT;
    v.flower_s = 40.0 * DT;
    v.fruit_s = DT;
    v.spent_s = DT;
    v.spur_reserve_min = 0.0;
    let mut flora = Flora::new(c);
    let faces = rectangle(3, 0, 8, 8);
    grow(&mut flora, &w, &faces);
    let groups = partition(&flora, &faces);
    assert!(
        groups.len() > 1 && groups.values().all(|m| m.len() > 1),
        "fixture: a large patch cut into multi-face blooms"
    );
    for _ in 0..200 {
        flora.step(&mut w);
        assert_eq!(
            flora.view().cover.face_count(),
            faces.len(),
            "fixture: fixed cover"
        );
        let mut opened = None;
        for (&name, members) in &groups {
            let phase = flora.view().cover.face(name).unwrap().spur;
            for &f in members {
                assert_eq!(
                    flora.view().cover.face(f).unwrap().spur,
                    phase,
                    "{name:?}: all faces start and open together"
                );
            }
            if phase == SpurPhase::Flower {
                opened = Some(members);
            }
        }
        let Some(members) = opened else { continue };
        let target = *members.last().unwrap(); // Visit a non-name member through the public interface.
        assert_ne!(Some(&target), members.first());
        let visits0 = flora.view().ledger.flower_visits[1];
        assert!(flora.visit_face(target));
        assert_eq!(
            flora.view().ledger.flower_visits[1],
            visits0 + 1,
            "one flower visit booked, regardless of its face count"
        );
        for &f in &faces {
            assert_eq!(
                u32::from(flora.view().cover.face(f).unwrap().visits),
                u32::from(members.contains(&f)),
                "exactly the visited bloom pollinated: {f:?}"
            );
        }
        return;
    }
    panic!("no bloom opened within the explicit short flowering clock");
}
