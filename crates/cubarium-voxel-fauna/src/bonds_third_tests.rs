//! **BONDS-THIRD: only the rival's pack is on the other side** (the parent's rule on Wrysk's
//! standing go, 2026-12-06: "two strange packs are not allies"; `/build/scratch/BONDS/
//! brief-third.md` point 2). A hound's reading of the other side in a meeting counts the rival
//! and the sensed hounds that are the rival's packmates by odour, nothing else.
//!
//! **How the expectations are worked.** Every knob a case relies on is set here: `resolve_ally`
//! 1 for each grown hound, no den, young, age, meat or rival memory term, `yield_ratio` 0.8; all
//! hounds grown, fed, at full stores (one length, so each weighs 1). B, on its own heuristic,
//! reads 1 on its side. Against the rival C alone it reads 1 against 0.8 x 1 = 0.8 (no yield);
//! against C and one more hound counted on C's side, 1 against 0.8 x 2 = 1.6 (it yields at
//! once). A (a third pack) stands 8 m west of B, in its sight and beyond `meet_m`; C 3 m east,
//! inside `meet_m` (the hound B meets); D, C's packmate, 4.5 m east (sensed, beyond `meet_m`).
//! A, C and D are held standing by a script. A child of `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, drive, introduce};
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::test_social::set_odour;
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const W: u32 = 160;
const D: u32 = 16;
const LANE_Z: f64 = 2.125;
const B_X: f64 = 16.0;
const ODOUR_A: u64 = 0x7E57_0000_3A01;
const ODOUR_B: u64 = 0x7E57_0000_3B02;
const ODOUR_C: u64 = 0x7E57_0000_3C03;

fn ticks(s: f64) -> u64 {
    (s / DT).round() as u64
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 7109,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.meet_m = 4.0;
    t.display_s = 2.0;
    t.yield_ratio = 0.8;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_meat = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.rival_factor = 0.0;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

impl Scene {
    fn new() -> Scene {
        let mut f = Fauna::new(config());
        f.set_births_enabled(false);
        Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()) }
    }

    /// A grown fed hound at `x` on the lane carrying pack odour `odour`; `held`: stood still by
    /// a script (forward 0, feed off), else on its own heuristic.
    fn hound(&mut self, x: f64, heading: f64, odour: u64, held: bool) -> u64 {
        let id = introduce(&mut self.f, &self.w, VH, StartingStores::FULL);
        let teachers = self.f.config.teachers;
        self.f.controllers.set(id, crate::heuristic(VH, teachers));
        self.f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
        set_odour(&mut self.f, id, odour);
        {
            let mut a = self.f.body_mut(id);
            a.pose = crate::Pose { x, z: LANE_Z, heading_rad: heading, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
            a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M).floor() as u32 };
        }
        let cap = {
            let a = animal(&self.f, id);
            crate::body::effective_config(&self.f.config, &a).reserve_of(a.body)
        };
        let k = self.f.config.founder(VH).gut.capacity(animal(&self.f, id).body);
        {
            let mut m = self.f.body_mut(id);
            m.stomach = crate::Stomach::default();
            m.stomach.pools[crate::Food::Carrion.index()].organic = k;
            m.eating = false;
            m.reserve = cap;
        }
        if held {
            drive(&mut self.f, id, 0.0, false);
        }
        id
    }

    fn meet(&self, id: u64) -> Meeting {
        self.f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
    }

    /// Step 1.5 s; whether B met C, and whether it yielded to it.
    fn watch(&mut self, b: u64, c: u64) -> (bool, bool) {
        let (mut met, mut yielded) = (false, false);
        for _ in 0..ticks(1.5) {
            self.f.step_with(&self.w, &mut self.flora, 1);
            let m = self.meet(b);
            if m.rival == Some(c) {
                met = true;
                yielded |= m.phase == MeetPhase::Yield;
            }
        }
        (met, yielded)
    }
}

/// B, A (8 m west, a third pack), C (3 m east, the rival). Returns (scene, b, c).
fn three_packs(with_a: bool, with_d: bool) -> (Scene, u64, u64) {
    let mut s = Scene::new();
    let b = s.hound(B_X, EAST, ODOUR_B, false);
    let c = s.hound(B_X + 3.0, WEST, ODOUR_C, true);
    if with_a {
        s.hound(B_X - 8.0, EAST, ODOUR_A, true);
    }
    if with_d {
        s.hound(B_X + 4.5, WEST, ODOUR_C, true);
    }
    (s, b, c)
}

/// A third pack's hound in sight is not on the rival's side: B reads 1 against 0.8 x 1 (C
/// alone), not 0.8 x 2, and does not yield. Catches the old sum over every sensed stranger.
#[test]
fn bonds_third_a_third_packs_hound_in_sight_is_not_on_the_rivals_side() {
    let (mut s, b, c) = three_packs(true, false);
    let (met, yielded) = s.watch(b, c);
    assert!(met, "fixture: B meets C (B {:?})", s.meet(b));
    assert!(!yielded, "B does not yield to C with only A (a third pack) beside it: {:?}", s.meet(b));
}

/// With a fourth hound that is C's packmate in sight, it counts on C's side: 1 against 0.8 x 2,
/// B yields. Catches a reading that counts the rival only.
#[test]
fn bonds_third_the_rivals_packmate_in_sight_is_on_the_rivals_side() {
    let (mut s, b, c) = three_packs(true, true);
    let (met, yielded) = s.watch(b, c);
    assert!(met, "fixture: B meets C (B {:?})", s.meet(b));
    assert!(yielded, "B yields to C and its packmate D, A (a third pack) aside: {:?}", s.meet(b));
}

/// The control, two packs only: B against C alone holds (1 against 0.8); against C and its
/// packmate D it yields (1 against 1.6), as before the rule.
#[test]
fn bonds_third_two_packs_read_as_before() {
    let (mut s, b, c) = three_packs(false, false);
    let (met, yielded) = s.watch(b, c);
    assert!(met && !yielded, "B holds against C alone (met {met}, yielded {yielded}): {:?}", s.meet(b));
    let (mut s, b, c) = three_packs(false, true);
    let (met, yielded) = s.watch(b, c);
    assert!(met && yielded, "B yields to C and its packmate D (met {met}, yielded {yielded}): {:?}", s.meet(b));
}
