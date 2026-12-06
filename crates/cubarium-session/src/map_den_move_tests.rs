//! BONDS-INT: **moving an occupied den** in the Map Editor (`life_den` with `pack`). A den is
//! each Veilhound's own memory (BONDS stage 1), so moving the den the editor shows moves the
//! den memory of every animal that holds it: the bodies stay, with their bonds, and only the
//! face they call home changes. A child of the checkpoint-3 independent tests, for their
//! editor fixtures ([`staged`], [`close_dens`], [`session`], [`edit`], [`wait`], [`snap`]).

use super::*;

/// The runtime ids of the living Veilhounds whose den is `face`, sorted.
fn holders(s: &Session, face: [u32; 3]) -> Vec<u64> {
    let w = snap(s);
    let site = Site { x: face[0], y: face[1], z: face[2] };
    let mut ids: Vec<u64> = w.fauna.animals().iter().filter(|a| a.founder == Some(Founder::Chorister) && w.fauna.den_of(a.id) == Some(site)).map(|a| a.id).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn moving_an_occupied_den_moves_its_holders_den_memory_and_keeps_the_bodies_and_bonds() {
    let vh = Founder::Chorister;
    let s = session();
    wait(&s, s.install_editor(staged(96, 24, close_dens()))).expect("staged ring installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");
    let view_of = snap(&s);
    let view = view_of.world.view();
    let mut placed = None;
    'faces: for z in [8u32, 16, 12] {
        for x in [56u32, 52, 60] {
            let y = view.surface_y(i64::from(x), z).expect("a column with ground");
            match edit(&s, json!({"op": "life_den", "code": vh.name(), "face": [x, y, z]})) {
                Ok(got) => {
                    placed = Some(([x, y, z], got));
                    break 'faces;
                }
                Err(e) if e.starts_with("map_den") => continue,
                Err(e) => panic!("life_den on ({x}, {y}, {z}): {e}"),
            }
        }
    }
    let (from, got) = placed.expect("fixture: a Veilhound den on a dry face mid-ring");
    let den = got["den"]["id"].as_u64().unwrap_or_else(|| panic!("life_den replies the den's id: {got}"));
    let held = holders(&s, from);
    assert!(!held.is_empty(), "fixture: the den founded a group that holds it");
    let bonds_before: Vec<_> = { let w = snap(&s); held.iter().map(|&id| w.fauna.bonds_of(id).into_iter().map(|b| (b.peer, b.kind)).collect::<Vec<_>>()).collect() };
    let count_before = snap(&s).fauna.animals().len();

    // A dry face a few columns along the ring that takes a den.
    let mut to = None;
    for dx in [4u32, 6, 8, 10] {
        let (x, z) = (from[0] + dx, from[2]);
        let y = view.surface_y(i64::from(x), z).expect("a column with ground");
        if edit(&s, json!({"op": "life_den", "pack": den, "face": [x, y, z]})).is_ok() {
            to = Some([x, y, z]);
            break;
        }
    }
    let to = to.expect("fixture: the den moves to a dry face beside it");
    assert_eq!(holders(&s, to), held, "every holder of the old den remembers the new face");
    assert!(holders(&s, from).is_empty(), "no one remembers the old face");
    let w = snap(&s);
    assert_eq!(w.fauna.animals().len(), count_before, "no body added or removed");
    for (k, &id) in held.iter().enumerate() {
        let bonds: Vec<_> = w.fauna.bonds_of(id).into_iter().map(|b| (b.peer, b.kind)).collect();
        assert_eq!(bonds, bonds_before[k], "#{id} keeps its bonds");
    }
    let intent = intent_of(&s);
    assert_eq!(intent.dens.iter().find(|d| d.id == den).map(|d| d.face), Some(to), "the intent's den is on the new face");
}
