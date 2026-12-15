//! PACK-MARKS: a render picture patched from an earlier one is the picture a whole copy makes,
//! and its steps list every slot whose draw input moved, whatever pictures readers hold.

use std::sync::{Arc, Weak};

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use super::*;
use crate::{Flora, FloraConfig, Site};

const W: u32 = 16;
const D: u32 = 12;
const WALL: u32 = 8;

#[cfg(feature = "parallel")]
#[test]
fn patch_runs_keep_global_slots_and_cross_run_parent_rows() {
    let (_, mut flora) = scene();
    let live = &mut *flora.cover;
    // Three runs, the last just one slot. A child in the first run points to
    // a parent that will move from the second run to the last one.
    let last = PICTURE_CHUNK * 2;
    for i in live.faces.len()..=last {
        let face = Face::new(W + i as u32, 3, 2, FaceDir::PosX);
        live.faces.push(CoveredFace { face, ..live.faces[0] });
        live.rt.index.insert(face, i as u32);
        live.rt.extra.push(FaceExtra::new(1, None));
    }
    let first = PICTURE_CHUNK - 1;
    live.rt.extra[first].parent = Some(live.faces[PICTURE_CHUNK].face);
    let mut pic = Cover::whole_picture(live);
    live.faces.swap(PICTURE_CHUNK, last);
    for i in [PICTURE_CHUNK, last] {
        live.rt.index.insert(live.faces[i].face, i as u32);
    }
    live.rt.extra[PICTURE_CHUNK + 1].dist += 1;
    live.faces[last - 1].leafiness = 0.125;
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let listed = pool.install(|| pic.patch_picture(live));
    assert_eq!(listed, [first, PICTURE_CHUNK, PICTURE_CHUNK + 1, last - 1, last].map(|i| i as u32));
    let whole = Cover::whole_picture(live);
    assert_eq!(pic.faces, whole.faces);
    assert_eq!(pic.rt.render_paths, whole.rt.render_paths);
    assert_eq!(pic.rt.render_raw, whole.rt.render_raw);
    assert_eq!(pic.rt.lookup.get(), whole.rt.lookup.get());
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let mut set = |x: u32, y: u32, z: u32, material| w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=2 {
                set(x, y, z, Material::Soil);
            }
        }
    }
    for z in 2..=9 {
        for y in 3..=6 {
            set(WALL, y, z, Material::Rock);
        }
        for x in 5..WALL {
            set(x, 6, z, Material::Rock);
        }
    }
    w
}

/// Three vines flood-filled over the wall (both sides and the overhang's undersides).
fn scene() -> (World, Flora) {
    let world = world();
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, step_every: 1, ..FloraConfig::default() });
    let seeds = [
        (Site { x: WALL - 1, y: 2, z: 3 }, Face::new(WALL, 3, 3, FaceDir::NegX), 40),
        (Site { x: WALL + 1, y: 2, z: 5 }, Face::new(WALL, 3, 5, FaceDir::PosX), 30),
        (Site { x: WALL - 1, y: 2, z: 9 }, Face::new(WALL, 3, 9, FaceDir::NegX), 25),
    ];
    let ids: Vec<VineId> = seeds
        .iter()
        .map(|&(root, first, _)| flora.seed_vine(&world, VineSeed { root, first, reserve: 0.02, lineage: None }).unwrap())
        .collect();
    let mut faces = Vec::new();
    for z in 0..D {
        for y in 0..10 {
            for x in 0..W {
                faces.extend(FaceDir::ALL.map(|d| Face::new(x, y, z, d)));
            }
        }
    }
    let mut n = vec![1; ids.len()];
    loop {
        let mut grew = false;
        for (k, &id) in ids.iter().enumerate() {
            for &f in &faces {
                if n[k] < seeds[k].2 && flora.cover_face(&world, id, f, 0.3 + 0.7 * f64::from((f.x + f.y + f.z) % 3) / 2.0) {
                    n[k] += 1;
                    grew = true;
                    break;
                }
            }
        }
        if !grew {
            break;
        }
    }
    (world, flora)
}

/// What the fine-vine source reads of slot `i`: the drawn record, the owner's dormancy and
/// root, the parent face and path length.
fn inputs(pic: &Cover) -> Vec<String> {
    pic.runner_draws_in(0..pic.face_count())
        .map(|(_, d, path)| format!("{d:?} {:?} {path:?}", pic.vine(d.owner).map(|v| v.root)))
        .collect()
}

/// A patched picture holds what a whole copy of the layer holds, every published part.
fn same_as_whole(pic: &Cover, live: &Cover, what: &str) {
    let whole = Cover::whole_picture(live);
    let dbg = |x: &dyn std::fmt::Debug| format!("{x:?}");
    assert_eq!(dbg(&pic.vines), dbg(&whole.vines), "{what}: vines");
    assert_eq!(dbg(&pic.faces), dbg(&whole.faces), "{what}: faces");
    assert_eq!(pic.rt.render_paths, whole.rt.render_paths, "{what}: parent rows");
    assert_eq!(pic.rt.render_raw, whole.rt.render_raw, "{what}: raw paths");
    assert_eq!(pic.rt.lookup.get(), whole.rt.lookup.get(), "{what}: face lookup");
    assert_eq!(pic.rt.flower_slots.get(), whole.rt.flower_slots.get(), "{what}: flower slots");
    // The indexes a reader builds on first read answer as on the whole copy (they are built
    // here on every picture, so a picture patched later from this one would show them stale).
    let flowers = |c: &Cover| dbg(&c.flower_phase_in_slots().collect::<Vec<_>>());
    assert_eq!(flowers(pic), flowers(&whole), "{what}: flower phase");
    let columns = |c: &Cover| dbg(&c.wall_covered_in_columns(|x| x % 2 == 0).collect::<Vec<_>>());
    assert_eq!(columns(pic), columns(&whole), "{what}: wall columns");
    for cx in 0..W.div_ceil(WALL_CELL) {
        for cz in 0..D.div_ceil(WALL_CELL) {
            let cell = |c: &Cover| dbg(&c.wall_covered_in_cell(cx, cz).collect::<Vec<_>>());
            assert_eq!(cell(pic), cell(&whole), "{what}: wall cell {cx}, {cz}");
        }
    }
}

/// **Stepped, cleared, painted, cropped, dormant: every picture is the whole copy, and its
/// steps from each of the last pictures list every slot whose draw input moved,** whether
/// readers hold no picture, the last one, or the last three (spares patched, or a copy of
/// the last).
#[test]
fn patched_pictures_equal_whole_copies_and_list_every_moved_slot() {
    let (mut world, mut flora) = scene();
    let mut publication = RenderCover::default();
    let mut seen: Vec<(Weak<Cover>, Vec<String>)> = Vec::new();
    let mut held: Vec<Arc<Cover>> = Vec::new();
    let (mut listed_steps, mut cleared) = (0, None);
    for tick in 0..80u32 {
        match tick {
            12 => {
                let root = flora.view().cover.vines()[0].root;
                assert!(flora.clear_vines_at(root) > 0, "the editor clears a vine (slots swap-removed)");
                cleared = Some(root);
            }
            20 => {
                flora.paint_vine(&world, cleared.unwrap(), 1.0).expect("the editor paints a vine");
            }
            26 | 27 => {
                // A dormancy flip and back: every face of the vine draws bare and then leafy.
                let v = &mut flora.cover.vines[tick as usize % 2];
                v.dormant = !v.dormant;
            }
            30 | 50 => {
                // A face on a runner's path goes (as under a dig) before its vine is walked
                // again: its children keep their parent face, no longer published.
                let cover = &mut *flora.cover;
                let last = cover.faces.len() - 1;
                let parents: Vec<Face> = cover.rt.extra[..last].iter().filter_map(|e| e.parent).collect();
                let s = (0..last).find(|&s| parents.contains(&cover.faces[s].face)).expect("fixture: a face with a child");
                cover.remove_slot(s);
            }
            _ => {}
        }
        let pic = publication.read(&flora);
        let live = flora.view().cover;
        same_as_whole(&pic, live, &format!("tick {tick}"));
        let now = inputs(&pic);
        for (back, (base, was)) in seen.iter().rev().enumerate() {
            let Some(listed) = pic.drawn_since(base) else { continue };
            if back == 0 {
                listed_steps += 1;
            }
            let moved: Vec<u32> = (0..now.len()).filter(|&i| was.get(i) != Some(&now[i])).map(|i| i as u32).collect();
            let missed: Vec<u32> = moved.iter().copied().filter(|s| listed.binary_search(s).is_err()).collect();
            assert!(missed.is_empty(), "tick {tick}, {} back: slots {missed:?} moved and were not listed", back + 1);
        }
        seen.push((Arc::downgrade(&pic), now));
        if seen.len() > 4 {
            seen.remove(0);
        }
        held.push(pic);
        let keep = [0, 1, 3][tick as usize % 3];
        while held.len() > keep {
            held.remove(0);
        }
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    assert!(listed_steps > 60, "the steps were known for most pictures ({listed_steps})");
}

/// Rotating spare pictures must not make the last change appear new forever.
/// A reader that skipped the edit still needs it, even after its picture was reused.
#[test]
fn a_recycled_spare_reports_only_the_new_draw_changes() {
    let (_world, mut flora) = scene();
    let mut publication = RenderCover::default();
    let first = publication.read(&flora);
    let before = Arc::downgrade(&first);
    let n = first.face_count();
    assert!(n >= 2);
    for f in &mut flora.cover.faces {
        f.leafiness *= 0.5;
    }
    let edited = publication.read(&flora);
    let changed = edited.drawn_since(&before).unwrap();
    assert!(!changed.is_empty());
    drop(first);

    // A visit updates the published data but leaves the draw unchanged.
    flora.cover.faces[0].visits += 1;
    let quiet = publication.read(&flora);
    assert_eq!(quiet.faces[0].visits, edited.faces[0].visits + 1);
    assert_eq!(quiet.drawn_since(&before), Some(changed));
    assert_eq!(quiet.drawn_since(&Arc::downgrade(&edited)).unwrap().len(), 0);

    // A later update reuses the second picture, while the third is still held.
    drop(edited);
    flora.cover.faces[1].rooted = !flora.cover.faces[1].rooted;
    let last = publication.read(&flora);
    assert_eq!(last.drawn_since(&Arc::downgrade(&quiet)), Some(vec![1]));
    same_as_whole(&last, flora.view().cover, "after reuse");
}

/// **A version costs what moved:** a crop of one face's leaf lists that slot alone.
#[test]
fn one_cropped_face_lists_its_slot_alone() {
    let (_world, mut flora) = scene();
    let mut publication = RenderCover::default();
    let first = publication.read(&flora);
    let _ = publication.read(&flora);
    let (slot, leafy) = flora.view().cover.iter().enumerate().find(|(_, c)| c.leafiness > 0.5).map(|(s, c)| (s, c.face)).unwrap();
    assert!(flora.crop(leafy, 1e-3).is_some());
    let second = publication.read(&flora);
    same_as_whole(&second, flora.view().cover, "after a crop");
    assert_eq!(second.drawn_since(&Arc::downgrade(&first)), Some(vec![slot as u32]));
    // Another picture's steps say nothing of this one.
    assert_eq!(first.drawn_since(&Arc::downgrade(&second)), None);
}

/// **A parent face gone before its vine is walked again** (a dig): its children keep their
/// parent face, no longer published; the next picture lists them though their own records
/// and paths did not move.
#[test]
fn a_parent_gone_lists_its_children() {
    let (world, mut flora) = scene();
    flora.step_clocked(&mut world.clone(), 1);
    let mut publication = RenderCover::default();
    let first = publication.read(&flora);
    let _ = publication.read(&flora);
    let was = inputs(&first);
    let cover = &mut *flora.cover;
    let last = cover.faces.len() - 1;
    let parents: Vec<Face> = cover.rt.extra[..last].iter().filter_map(|e| e.parent).collect();
    let s = (0..last).find(|&s| parents.contains(&cover.faces[s].face)).expect("fixture: a face with a child");
    cover.remove_slot(s);
    let second = publication.read(&flora);
    same_as_whole(&second, flora.view().cover, "after a dig");
    let now = inputs(&second);
    let moved: Vec<u32> = (0..now.len()).filter(|&i| was.get(i) != Some(&now[i])).map(|i| i as u32).collect();
    assert!(moved.len() >= 2, "fixture: the swapped slot and a child moved ({moved:?})");
    let listed = second.drawn_since(&Arc::downgrade(&first)).expect("the step from the first picture");
    let missed: Vec<u32> = moved.iter().copied().filter(|s| listed.binary_search(s).is_err()).collect();
    assert!(missed.is_empty(), "slots {missed:?} moved and were not listed ({listed:?})");
    assert!(listed.len() * 4 < now.len(), "a dig lists its neighbourhood, not the cover ({} of {})", listed.len(), now.len());
}

/// Slots 0..3 form one runner. An unrelated vine occupies the last slot.
fn two_runners() -> (World, Flora, [Face; 4]) {
    let world = world();
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let faces = [5, 6, 7, 4].map(|z| Face::new(WALL, 3, z, FaceDir::PosX));
    let seed = |first: Face| VineSeed {
        root: Site { x: WALL + 1, y: 2, z: first.z }, first, reserve: 0.02, lineage: None,
    };
    let vine = flora.seed_vine(&world, seed(faces[0])).unwrap();
    for face in [faces[1], faces[2]] {
        assert!(flora.cover_face(&world, vine, face, 1.0));
    }
    flora.seed_vine(&world, seed(faces[3])).unwrap();
    (world, flora, faces)
}

/// The spare predates both edits. A reader who saw dormancy needs the wake-up,
/// while a reader who skipped it still needs the other vine's crop.
#[test]
fn undoing_dormancy_redraws_the_owner_even_when_the_spare_is_already_awake() {
    let (_, mut flora, [_, _, _, other]) = two_runners();
    let mut publication = RenderCover::default();
    let first = publication.read(&flora);
    let before = Arc::downgrade(&first);
    flora.cover.vines[0].dormant = true;
    assert!(flora.crop(other, 1e-3).is_some());
    let asleep = publication.read(&flora);
    drop(first);
    flora.cover.vines[0].dormant = false;
    let awake = publication.read(&flora);

    let dormancy = |pic: &Cover| pic.face_draws().map(|d| d.dormant).collect::<Vec<_>>();
    assert_eq!(dormancy(&asleep), [true, true, true, false]);
    assert_eq!(dormancy(&awake), [false; 4]);
    assert_eq!(awake.drawn_since(&Arc::downgrade(&asleep)), Some(vec![0, 1, 2]));
    assert!(awake.drawn_since(&before).unwrap().contains(&3));
    assert!(awake.in_slot(3).unwrap().leafiness < 1.0);
}

/// The child stays in slot 2. Digging out its parent moves the other vine into
/// slot 1, then the parent grows back at the end of the records.
#[test]
fn a_regrown_parent_reconnects_its_unmoved_child_for_each_reader() {
    let (world, mut flora, [_, parent, child, other]) = two_runners();
    let mut publication = RenderCover::default();
    let initial = publication.read(&flora);
    let before = Arc::downgrade(&initial);
    let vine = flora.cover.remove_slot(1).owner;
    let dug = publication.read(&flora);
    drop(initial);
    assert!(flora.cover_face(&world, vine, parent, 1.0));
    let regrown = publication.read(&flora);

    let child_parent = |pic: &Cover| {
        let (draw, path) = pic.runner_draws().nth(2).unwrap();
        assert_eq!(draw.face, child);
        path.unwrap().0
    };
    assert_eq!(dug.slot(parent), None);
    assert_eq!(child_parent(&dug), None);
    assert_eq!(dug.drawn_since(&before), Some(vec![1, 2]));
    assert_eq!(regrown.slot(parent), Some(3));
    assert_eq!(regrown.slot(other), Some(1));
    assert_eq!(child_parent(&regrown), Some(parent));
    let changed = regrown.drawn_since(&Arc::downgrade(&dug)).unwrap();
    assert!(changed.contains(&2) && changed.contains(&3), "{changed:?}");
    let skipped = regrown.drawn_since(&before).unwrap();
    assert!(skipped.contains(&1) && skipped.contains(&3), "{skipped:?}");
}
