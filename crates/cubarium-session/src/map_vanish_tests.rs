//! EDITOR-VANISH (the owner, 2026-11-30: "yes make them vanish"): the Map Editor's world does
//! not run, so a hand edit of its life (a plant or animal placed, removed, a removal undone,
//! ground cover painted or cleared) must reach whatever draws the world without the world
//! stepping. What draws it follows the session through its loop hook: a period whose `moved`
//! is set carries the changed layers ([`crate::LoopHook::period`]); a period without it tells
//! the renderer nothing changed. So each edit must be followed, within a few loop periods
//! (20 a second), by a `moved` period whose layers show the edit, at the same tick and paused.
//!
//! A child of the checkpoint-3 independent tests, for their editor fixtures ([`slab`],
//! [`session`], [`edit`], [`wait`]). The faces are `slab()`'s: the ground's top is y 7.

use std::sync::{Arc, Mutex};

use super::*;
use cubarium_voxel_fauna::Founder;

/// What one `moved` period showed the hook.
#[derive(Clone, Debug)]
struct Seen {
    tick: u64,
    paused: bool,
    /// The stands' sites.
    stands: Vec<[u32; 3]>,
    /// The animals' runtime ids and sites.
    animals: Vec<(u64, [u32; 3])>,
}

/// Records every period that says the layers moved (and the install's), nothing else.
struct Watch(Arc<Mutex<Vec<Seen>>>);

impl Watch {
    fn see(&self, world: &World, flora: &cubarium_voxel_flora::Flora, fauna: &cubarium_voxel_fauna::Fauna, paused: bool) {
        let fv = flora.view();
        let seen = Seen {
            tick: world.tick(),
            paused,
            stands: fv.stands.iter().map(|s| [s.site.x, s.site.y, s.site.z]).collect(),
            animals: fauna.view().animals.iter().map(|a| (a.id, [a.site.x, a.site.y, a.site.z])).collect(),
        };
        self.0.lock().unwrap().push(seen);
    }
}

impl crate::LoopHook for Watch {
    fn installed(&mut self, world: &World, flora: &cubarium_voxel_flora::Flora, fauna: &cubarium_voxel_fauna::Fauna, clock: crate::HookClock) {
        self.see(world, flora, fauna, clock.paused);
    }
    fn period(&mut self, world: &World, flora: &cubarium_voxel_flora::Flora, fauna: &cubarium_voxel_fauna::Fauna, moved: bool, clock: crate::HookClock) {
        if moved {
            self.see(world, flora, fauna, clock.paused);
        }
    }
}

struct Scene {
    s: Session,
    seen: Arc<Mutex<Vec<Seen>>>,
    tick: u64,
}

/// `slab()` with water added (life may be placed) and the watch hook set; the editor's water
/// is not running, so the world is paused and its tick stands still.
fn scene() -> Scene {
    let s = session();
    wait(&s, s.install_editor(slab())).expect("slab installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.set_hook(Some(Box::new(Watch(seen.clone()))));
    let tick = snap(&s).world.tick();
    Scene { s, seen, tick }
}

impl Scene {
    /// Forget what the hook saw so far.
    fn clear(&self) {
        self.seen.lock().unwrap().clear();
    }

    /// Within 40 loop periods (2 s) of the edit, a `moved` period at the scene's tick, paused,
    /// whose layers satisfy `ok`. On main a hand edit marked nothing moved, so none came.
    fn shown(&self, what: &str, ok: impl Fn(&Seen) -> bool) -> Seen {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let got = self.seen.lock().unwrap().iter().rev().find(|v| ok(v)).cloned();
            if let Some(v) = got {
                assert_eq!(v.tick, self.tick, "{what}: drawn at another tick (the world stepped): {v:?}");
                assert!(v.paused, "{what}: the editor world ran: {v:?}");
                return v;
            }
            if Instant::now() >= deadline {
                let seen = self.seen.lock().unwrap().clone();
                panic!("{what}: no period within 2 s said the layers moved and showed it; moved periods seen: {seen:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

const PLANT_FACE: [u32; 3] = [1, 7, 2];
const ANIMAL_FACE: [u32; 3] = [6, 7, 3];

fn place_plant(s: &Session, face: [u32; 3]) -> u64 {
    let got = edit(s, json!({"op": "life_place", "kind": "plant", "code": "velvetpad", "at": {"face": face}, "stage": "mature"}))
        .unwrap_or_else(|e| panic!("fixture: a velvetpad on {face:?}: {e}"));
    got["id"].as_u64().unwrap_or_else(|| panic!("life_place replies the editor id: {got}"))
}

fn place_animal(s: &Session, face: [u32; 3]) -> u64 {
    let got = edit(s, json!({"op": "life_place", "kind": "animal", "code": Founder::Browser.name(), "at": {"face": face}}))
        .unwrap_or_else(|e| panic!("fixture: a browser on {face:?}: {e}"));
    got["id"].as_u64().unwrap_or_else(|| panic!("life_place replies the editor id: {got}"))
}

/// A plant placed, removed, and the removal undone and redone, in the paused editor world:
/// each reaches the hook as a `moved` period at the same tick, the stand there, gone, back,
/// gone. Then a removal followed at once by a placement on the same face (both sent before
/// any period is looked at): the last moved period shows the new plant standing there.
#[test]
fn a_plant_placed_removed_and_undone_while_paused_reaches_the_renderer_at_once() {
    let sc = scene();
    let on = |v: &Seen| v.stands.contains(&PLANT_FACE);
    sc.clear();
    let id = place_plant(&sc.s, PLANT_FACE);
    sc.shown("the placed plant", on);

    sc.clear();
    edit(&sc.s, json!({"op": "life_remove", "id": id})).expect("the plant removed");
    sc.shown("the removed plant gone", |v| !on(v));

    sc.clear();
    edit(&sc.s, json!({"op": "undo"})).expect("undo the removal");
    sc.shown("the plant back on undo", on);

    sc.clear();
    edit(&sc.s, json!({"op": "redo"})).expect("redo the removal");
    sc.shown("the plant gone again on redo", |v| !on(v));

    // Undo once more (it stands), then remove and place again at once.
    edit(&sc.s, json!({"op": "undo"})).expect("undo the removal again");
    sc.shown("the plant back", on);
    sc.clear();
    let ticket_remove = sc.s.map_edit(&json!({"op": "life_remove", "id": id}));
    let ticket_place = sc.s.map_edit(&json!({"op": "life_place", "kind": "plant", "code": "velvetpad", "at": {"face": PLANT_FACE}, "stage": "mature"}));
    wait(&sc.s, ticket_remove).expect("the removal");
    let placed = wait(&sc.s, ticket_place).expect("the placement on the same face");
    let again = placed["id"].as_u64().expect("the new editor id");
    assert_ne!(again, id, "a new entry");
    sc.shown("the plant placed on the face just cleared", on);
    let last = sc.seen.lock().unwrap().last().cloned().expect("a moved period");
    assert_eq!(last.stands.iter().filter(|s| **s == PLANT_FACE).count(), 1, "one stand on the face at the end: {last:?}");
    assert_eq!(snap(&sc.s).world.tick(), sc.tick, "no edit stepped the world");
}

/// The same for an animal: placed, removed, the removal undone, and a removal followed at
/// once by a placement on the same face.
#[test]
fn an_animal_placed_removed_and_undone_while_paused_reaches_the_renderer_at_once() {
    let sc = scene();
    let on = |v: &Seen| v.animals.iter().any(|(_, at)| *at == ANIMAL_FACE);
    sc.clear();
    let id = place_animal(&sc.s, ANIMAL_FACE);
    let placed = sc.shown("the placed animal", on);
    assert_eq!(placed.animals.len(), 1, "fixture: one animal: {placed:?}");

    sc.clear();
    edit(&sc.s, json!({"op": "life_remove", "id": id})).expect("the animal removed");
    sc.shown("the removed animal gone", |v| v.animals.is_empty());

    sc.clear();
    edit(&sc.s, json!({"op": "undo"})).expect("undo the removal");
    sc.shown("the animal back on undo", on);

    sc.clear();
    let ticket_remove = sc.s.map_edit(&json!({"op": "life_remove", "id": id}));
    let ticket_place = sc.s.map_edit(&json!({"op": "life_place", "kind": "animal", "code": Founder::Browser.name(), "at": {"face": ANIMAL_FACE}}));
    wait(&sc.s, ticket_remove).expect("the removal");
    wait(&sc.s, ticket_place).expect("the placement on the same face");
    sc.shown("one animal on the face just cleared", |v| on(v) && v.animals.len() == 1);
    assert_eq!(snap(&sc.s).world.tick(), sc.tick, "no edit stepped the world");
}

/// Many removals in one edit: a cover stroke paints springturf stands on the faces of a
/// radius-2 brush and a clearing stroke over the same footprint takes every one off in one
/// edit, each shown at once. And a sculpt raise under two plants takes both in one step (that
/// path marked the world moved before this package: kept so).
#[test]
fn ground_cover_painted_and_cleared_and_a_brush_taking_several_plants_reach_the_renderer_at_once() {
    let sc = scene();
    let base = sc.seen.lock().unwrap().last().map(|v| v.stands.len()).expect("the install seen");
    let cover = |stroke: i64, clear: bool| {
        json!({"op": "life_cover", "code": "springturf", "amount": 1.0, "stroke": stroke, "radius": 2,
               "samples": [[2, 7, 2]], "clear": clear, "end": true})
    };
    sc.clear();
    let painted = edit(&sc.s, cover(1, false)).expect("a cover stroke");
    let v = sc.shown("the painted cover", |v| v.stands.len() > base + 1);
    eprintln!("cover painted {} stands ({painted})", v.stands.len() - base);
    sc.clear();
    edit(&sc.s, cover(2, true)).expect("the clearing stroke");
    sc.shown("the cover cleared, every stand in one edit", |v| v.stands.len() == base);

    place_plant(&sc.s, [3, 7, 1]);
    place_plant(&sc.s, [3, 7, 3]);
    sc.shown("both plants placed", |v| v.stands.contains(&[3, 7, 1]) && v.stands.contains(&[3, 7, 3]));
    sc.clear();
    edit(&sc.s, sculpt("raise", 9, json!([[3, 7, 2]]), 1, 1.0)).expect("a raise under both plants");
    sc.shown("both plants gone in one step", |v| !v.stands.contains(&[3, 7, 1]) && !v.stands.contains(&[3, 7, 3]));
    assert_eq!(snap(&sc.s).world.tick(), sc.tick, "no edit stepped the world");
}

// EDITOR-VANISH-TESTS: life_move, life_den and the saved bytes (independent pass).
#[path = "map_vanish_indep_tests.rs"]
mod indep;
