//! **TESTS-DISPLAY: the independent pass over VEILHOUND-DISPLAY's app side**: a fine animal
//! marked displaying ([`FineAnimal::displaying`]) and what the Veilhound's entry draws for it.
//!
//! The requirement (the package brief, and the pose driver's documented order in
//! `cubarium_gpu::fine_pose`): asleep, moving, eating, display, howl, upright, rest. A displaying
//! body that is also asleep, moving or eating shows that act; a displaying body that is also
//! alert or calling shows the display. A call made while the body displays is not howled later
//! (the driver's rule: a call is dropped when its signal ends before the body stood free of an
//! act above the howl). A displaying id that names no drawn fine animal is harmless. A hound whose
//! memory still says display while it sleeps draws asleep.
//!
//! HOWL-FIRST (2026-12-07) changed the call's place: a due howl now comes before the display,
//! and a call that comes as the display opens is howled first (the driver's module note).
//!
//! The implementer's pass (`veilhound_display_tests`) covers a still displaying body (display),
//! a moving one (walk or run) and an entry without a display clip; this pass takes the rest of
//! the order and the stale cases. Each run uses the real Veilhound rig
//! (`assets/fine-rigs/veilhound/young`) and a supplied frame clock; no shipped default is
//! asserted (the look's thresholds are set here).
use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use crate::voxel::FineRig;
use cubarium_gpu::fine_pose::{Act, PoseDriver, PoseLook};
use cubarium_voxel_fauna::{Displays, FaunaView, Founder};

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const VH: Founder = Founder::Chorister;
/// The Veilhound entry's call that it reads as calling its pack (its `howl_calls`).
const REGROUP: &str = "regroup_howl";

fn look() -> PoseLook {
    PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 }
}

/// The Veilhound's entry, its folders made absolute (no old chain).
fn entry() -> FineRig {
    let real = FineRig::veilhound();
    let dir = crate::manifest_dir().join("../..").join(&real.dir);
    let e = FineRig { dir, age_stages: Vec::new(), ..real };
    assert!(!e.display_clip.is_empty() && e.howl_calls.iter().any(|c| c == REGROUP), "fixture: the entry names a display clip and howls the regroup call");
    e
}

fn rigged(entry: &FineRig) -> Vec<FineRigged> {
    let l = crate::voxel::fine::load_rig("chorister", entry, f64::from(UNIT)).unwrap_or_else(|e| panic!("{e:#}"));
    vec![FineRigged {
        founder: l.founder,
        offset: l.offset,
        driver: PoseDriver::with_clips(&l.rig, UNIT, [None, None], &l.clips),
        tints: None,
        stages: Vec::new(),
        upright_intents: l.upright_intents.clone(),
        perched: None, body: None,
    }]
}

/// Bodies 40 voxels apart; `moving` ids walk 4 voxels a second along x.
fn seen(animals: &[FineAnimal], moving: &[u64], f: usize) -> Vec<(u64, Founder, [f32; 2])> {
    animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 40.0 + if moving.contains(&a.id) { 4.0 * (f as f64 * FRAME) as f32 } else { 0.0 }, 5.0])).collect()
}

/// Every body's act per frame: frame 0 shows them all quiet (so each is first seen at rest),
/// frames 1.. show `at(frame)`.
fn acts(rigged: &mut [FineRigged], frames: usize, moving: &[u64], at: impl Fn(usize) -> Vec<FineAnimal>) -> Vec<Vec<(u64, Act)>> {
    let species = [(VH, 0usize)];
    let quiet: Vec<FineAnimal> = at(1).iter().map(|a| FineAnimal::plain(a.id, a.founder, false)).collect();
    pose_fine_animals(rigged, &species, &quiet, &seen(&quiet, &[], 0), 0.0, &look(), &mut Vec::new());
    (1..frames).map(|f| {
        let animals = at(f);
        pose_fine_animals(rigged, &species, &animals, &seen(&animals, moving, f), f as f64 * FRAME, &look(), &mut Vec::new());
        animals.iter().map(|a| (a.id, rigged[0].driver.act(a.id).expect("posed").0)).collect()
    }).collect()
}

fn body(id: u64) -> FineAnimal {
    FineAnimal::plain(id, VH, false)
}

/// **The order around the display.** Two seconds of frames, every body still but one:
/// 1 displaying (the control: display); 2 displaying and asleep (asleep); 3 displaying and
/// eating (graze); 4 displaying and moving (walk or run); 5 displaying and alert (display above
/// upright); 6 displaying and calling its pack (the howl first, since 2026-12-07); 7 alert only (upright:
/// the entry does stand upright, so 5's display is the order's doing); 8 calling only (a howl:
/// the call is one the entry howls).
#[test]
fn a_displaying_veilhound_shows_asleep_moving_and_eating_over_the_display_and_the_display_over_upright_and_howl() {
    let mut r = rigged(&entry());
    let at = |_f: usize| vec![
        FineAnimal { displaying: true, ..body(1) },
        FineAnimal { displaying: true, asleep: true, ..body(2) },
        FineAnimal { displaying: true, eating: true, ..body(3) },
        FineAnimal { displaying: true, ..body(4) },
        FineAnimal { displaying: true, alert: true, ..body(5) },
        FineAnimal { displaying: true, call: REGROUP, ..body(6) },
        FineAnimal { alert: true, ..body(7) },
        FineAnimal { call: REGROUP, ..body(8) },
    ];
    let frames = acts(&mut r, 120, &[4], at);
    let last: std::collections::HashMap<u64, Act> = frames.last().unwrap().iter().copied().collect();
    assert_eq!(last[&1], Act::Display, "displaying and still: the display");
    assert_eq!(last[&2], Act::Asleep, "displaying and asleep: asleep");
    assert_eq!(last[&3], Act::Graze, "displaying and eating: grazing");
    assert!(matches!(last[&4], Act::Walk | Act::Run), "displaying and moving: walks or runs ({:?})", last[&4]);
    assert_eq!(last[&5], Act::Display, "displaying and alert: the display, above upright");
    assert_eq!(last[&7], Act::Upright, "control: alert alone stands upright");
    // The call: body 8 (calling only) howls at some frame; body 6 (calling and displaying) never.
    let ever = |id: u64, act: Act| frames.iter().any(|f| f.iter().any(|&(i, a)| i == id && a == act));
    assert!(ever(8, Act::Howl), "control: the regroup call alone is howled");
    // Wrysk, 2026-12-07 ("probably howl first"): the call that comes with the display is howled.
    assert!(ever(6, Act::Howl), "displaying and calling: the howl comes first");
}

/// **The meeting's opening as the app sees it** (HOWL-FIRST, Wrysk 2026-12-07: "probably howl
/// first i guess"): the sim calls the regroup howl the tick a display begins (tactics' display
/// step), so the fine animal arrives displaying and calling together; the call lasts one
/// decision sample (here 0.5 s), the display 3 s, then the body stands at rest, still. The
/// opening call is howled first, from the first frame, once (one unbroken howl, never again),
/// and then the display plays until its signal ends. The control, the same opening with the
/// display half a second later (the call alone first), howls the same howl: the display's
/// opening neither drops nor shortens it.
#[test]
fn the_howl_called_as_a_display_opens_is_howled_first_then_the_display_plays() {
    let run = |display_from: usize| {
        let mut r = rigged(&entry());
        acts(&mut r, 300, &[], |f| {
            let calling = f <= 30;
            let displaying = f >= display_from && f <= 180;
            vec![FineAnimal { displaying, call: if calling { REGROUP } else { "" }, ..body(1) }]
        })
        .into_iter()
        .map(|f| f[0].1)
        .collect::<Vec<Act>>()
    };
    let howled = |acts: &[Act]| acts.iter().filter(|&&a| a == Act::Howl).count();
    let together = run(1);
    assert_eq!(together[0], Act::Howl, "the first frame of the meeting shows the howl");
    let n = howled(&together);
    assert!(together[..n].iter().all(|&a| a == Act::Howl), "one unbroken howl from the first frame");
    let shown = &together[n..179];
    assert!(!shown.is_empty() && shown.iter().all(|&a| a == Act::Display), "then the display while its signal lasts: {:?}", &together[n..]);
    let howl_first = run(31);
    assert_eq!(howled(&howl_first), n, "control: the call alone first is howled for as long");
}

/// **Requirement 6 and the harmless id, through the real views.** Three Veilhounds placed by the
/// sim (not run). A view carrying displaying ids that name the first hound (whose state is set
/// asleep, as a memory left at display would be for a hound fallen asleep) and an id no body
/// holds: the fine animals are the three hounds (no entry for the absent id), the first reads
/// displaying and asleep and draws asleep; the absent id changes nothing for the others (they
/// read not displaying and rest). A displaying fine animal that is not among the bodies seen
/// this frame is posed for nothing and breaks nothing.
#[test]
fn a_displaying_hound_that_sleeps_draws_asleep_and_a_displaying_id_with_no_body_is_harmless() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, StartingStores};
    let c = Config { width: 64, height: 24, depth: 16, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(c.clone());
    for x in 0..64 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for k in 0..3 {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 6 + 20 * k, z: 8, founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: Veilhound {k}");
        ids.push(fauna.view().ledger.births - 1);
    }
    fauna.body_mut(ids[0]).state = cubarium_voxel_fauna::State::Asleep;
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let absent = ids.iter().max().unwrap() + 1000;
    let mut shown = vec![ids[0], absent];
    shown.sort_unstable();
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(FaunaView { displays: Displays::Ids(&shown), ..fauna.view() }, Some(&lib), &mut members);
    let mut got: Vec<u64> = members.iter().map(|m| m.id).collect();
    got.sort_unstable();
    assert_eq!(got, ids, "the fine animals are the three hounds, nothing for the absent id");
    let first = members.iter().find(|m| m.id == ids[0]).unwrap();
    assert!(first.displaying && first.asleep, "fixture: the first reads displaying and asleep");
    assert!(members.iter().filter(|m| m.id != ids[0]).all(|m| !m.displaying), "the others read not displaying");

    let mut r = rigged(&entry());
    let members_at = members.clone();
    let frames = acts(&mut r, 90, &[], |_| members_at.clone());
    let last: std::collections::HashMap<u64, Act> = frames.last().unwrap().iter().copied().collect();
    assert_eq!(last[&ids[0]], Act::Asleep, "memory at display, body asleep: it draws asleep");
    assert!(ids[1..].iter().all(|id| last[id] == Act::Rest), "the others rest ({last:?})");

    // A displaying fine animal with no body seen this frame: no pose, no panic, the others as before.
    let mut ghost = members.clone();
    ghost.push(FineAnimal { displaying: true, ..body(absent) });
    let seen_bodies = seen(&members, &[], 91);
    let out = pose_fine_animals(&mut r, &[(VH, 0usize)], &ghost, &seen_bodies, 91.0 * FRAME, &look(), &mut Vec::new());
    assert!(r[0].driver.act(absent).is_none(), "the unseen displaying id is not posed");
    assert!(out.iter().find(|o| o.0 == absent).is_none_or(|o| o.2.is_none()), "no pose rows for it");
    assert_eq!(r[0].driver.act(ids[0]).map(|a| a.0), Some(Act::Asleep), "the sleeper as before");
}
