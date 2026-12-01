//! EDITOR-VANISH-TESTS (independent): the Map Editor's other hand edits reach the renderer
//! while its world is paused, and telling the renderer changes nothing in the world.
//!
//! The requirement (the owner, 2026-11-30, "yes make them vanish"): in a world that is not
//! running an edit shows at once, with no world time passing, and no simulation result, tick
//! or saved byte may change because something was drawn. What draws the world follows the
//! session through its loop hook: only a period whose `moved` is set carries changed layers.
//! So every hand edit (here `life_move` and `life_den`, which the package's own tests leave
//! out) must be followed within a few periods by a `moved` period, paused, at the same tick,
//! whose layers show the edit; and the layers a hook was shown must save to the same bytes
//! as those of a session with no hook at all. A child of the package's vanish tests, for
//! their watch hook and scene.

use super::*;

/// The three layers as a save writes them (`cubarium_voxel_sim::saved::save`).
fn saved_bytes(s: &Session) -> (u64, Vec<u8>, Vec<u8>, Vec<u8>) {
    let w = snap(s);
    (w.world.tick(), w.world.save(), cubarium_voxel_flora::snapshot::encode(&w.flora), w.fauna.save())
}

/// **`life_move` while paused: the moved thing is at its new face at once, and only there.**
/// An animal and a plant are placed, then each moved by the editor's `life_move` to another
/// face. Within the bound a `moved` period at the scene's tick, paused, shows it at the new
/// face, none at the old one, and the same number of animals or stands as before the move
/// (never two, never none). Rejects a move that reaches the renderer only when time runs.
#[test]
fn vanish_indep_life_move_while_paused_shows_the_thing_at_its_new_face_at_once_and_only_there() {
    let sc = scene();
    let id = place_animal(&sc.s, ANIMAL_FACE);
    let before = sc.shown("the placed animal", |v| v.animals.iter().any(|(_, at)| *at == ANIMAL_FACE));
    let to = [2u32, 7, 3];
    sc.clear();
    edit(&sc.s, json!({"op": "life_move", "id": id, "at": {"face": to}})).expect("the animal moved");
    let v = sc.shown("the animal at its new face", |v| v.animals.iter().any(|(_, at)| *at == to));
    assert!(!v.animals.iter().any(|(_, at)| *at == ANIMAL_FACE), "the moved animal is still shown at its old face: {v:?}");
    assert_eq!(v.animals.len(), before.animals.len(), "one animal, moved: {v:?}");

    let plant = place_plant(&sc.s, PLANT_FACE);
    let before = sc.shown("the placed plant", |v| v.stands.contains(&PLANT_FACE));
    let to = [6u32, 7, 1];
    sc.clear();
    edit(&sc.s, json!({"op": "life_move", "id": plant, "at": {"face": to}})).expect("the plant moved");
    let v = sc.shown("the plant at its new face", |v| v.stands.contains(&to));
    assert!(!v.stands.contains(&PLANT_FACE), "the moved plant is still shown at its old face: {v:?}");
    assert_eq!(v.stands.len(), before.stands.len(), "one plant, moved: {v:?}");
    assert_eq!(snap(&sc.s).world.tick(), sc.tick, "no edit stepped the world");
}

/// **A den designated and then removed while paused: its pack shows at once and goes at
/// once.** A Veilhound den (`life_den`) on a staged ring founds its pack; a `moved` period at
/// the install's tick, paused, shows its members; removing the den (`life_remove`) takes the
/// members, shown the same way.
#[test]
fn vanish_indep_a_den_designated_and_removed_while_paused_shows_and_takes_its_pack_at_once() {
    let s = session();
    wait(&s, s.install_editor(staged(96, 24, small_territories()))).expect("staged ring installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.set_hook(Some(Box::new(Watch(seen.clone()))));
    let tick = snap(&s).world.tick();
    let sc = Scene { s, seen, tick };
    let animals = |sc: &Scene| snap(&sc.s).fauna.view().animals.iter().map(|a| a.id).collect::<Vec<_>>();
    let start = animals(&sc);

    let view_of = snap(&sc.s);
    let view = view_of.world.view();
    let mut got = None;
    'faces: for z in [8u32, 16, 12] {
        for x in [56u32, 52, 60] {
            let y = view.surface_y(i64::from(x), z).expect("a column with ground");
            sc.clear();
            match edit(&sc.s, json!({"op": "life_den", "code": Founder::Chorister.name(), "face": [x, y, z]})) {
                Ok(g) => {
                    got = Some(g);
                    break 'faces;
                }
                Err(e) if e.starts_with("map_den") => continue,
                Err(e) => panic!("life_den on ({x}, {y}, {z}): {e}"),
            }
        }
    }
    let got = got.expect("fixture: a Veilhound den on a dry face mid-ring");
    let den = got["den"]["id"].as_u64().unwrap_or_else(|| panic!("life_den replies the den's id: {got}"));
    let now = animals(&sc);
    let members: Vec<u64> = now.iter().copied().filter(|a| !start.contains(a)).collect();
    assert!(!members.is_empty(), "fixture: the den founded its pack: {got}");
    sc.shown("the den's pack", |v| members.iter().all(|m| v.animals.iter().any(|(id, _)| id == m)));

    sc.clear();
    edit(&sc.s, json!({"op": "life_remove", "id": den})).expect("the den removed");
    sc.shown("the den's pack gone", |v| !v.animals.iter().any(|(id, _)| members.contains(id)));
    assert_eq!(snap(&sc.s).world.tick(), tick, "no edit stepped the world");
}

/// **Drawing changes nothing in the world.** The same hand edits (a plant and an animal
/// placed, the plant removed, the animal moved) in two editor sessions, one with a hook that
/// is shown every changed period and one with none; then both sit for half a second of loop
/// periods. The tick never moves, the hooked session's layers save to the same bytes before
/// and after sitting, and to the same bytes as the session with no hook.
#[test]
fn vanish_indep_paused_edits_shown_to_a_hook_save_the_same_bytes_as_with_no_hook() {
    let run = |hooked: bool| {
        let s = session();
        wait(&s, s.install_editor(slab())).expect("slab installed");
        wait(&s, s.map_add_water(&json!({}))).expect("Add water");
        let seen = Arc::new(Mutex::new(Vec::new()));
        if hooked {
            s.set_hook(Some(Box::new(Watch(seen.clone()))));
        }
        let tick = snap(&s).world.tick();
        let plant = place_plant(&s, PLANT_FACE);
        let animal = place_animal(&s, ANIMAL_FACE);
        edit(&s, json!({"op": "life_remove", "id": plant})).expect("the plant removed");
        edit(&s, json!({"op": "life_move", "id": animal, "at": {"face": [2, 7, 3]}})).expect("the animal moved");
        let right_after = saved_bytes(&s);
        let periods = seen.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(500));
        let sat = saved_bytes(&s);
        if hooked {
            assert!(seen.lock().unwrap().len() >= periods.max(1), "fixture: the hook was shown the edits");
        }
        assert_eq!(right_after.0, tick, "hooked {hooked}: the edits stepped the world");
        assert_eq!(sat.0, tick, "hooked {hooked}: the world stepped while paused");
        assert!(right_after == sat, "hooked {hooked}: the layers' saved bytes changed while the paused world sat");
        sat
    };
    let with = run(true);
    let without = run(false);
    assert!(with.1 == without.1, "the world saves differently with a hook shown the edits");
    assert!(with.2 == without.2, "the flora saves differently with a hook shown the edits");
    assert!(with.3 == without.3, "the fauna saves differently with a hook shown the edits");
}
