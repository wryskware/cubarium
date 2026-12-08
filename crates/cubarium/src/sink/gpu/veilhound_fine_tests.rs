//! VEILHOUND-FINE: the app's side of the Veilhound's fine rig: what the sim's body says it does
//! (asleep, alert, the intent it holds, its age) reaching the fine animal, the pose driver's
//! clip and the old chain. Synthetic rigs and hand-set bodies; nothing here reads the main
//! checkout's ignored rig folders or pins a tuned default.
use super::{FineAnimal, FineRigged, age_share, fine_animals, pose_fine_animals};
use cubarium_gpu::fine_pose::{Act, PoseClips, PoseDriver, PoseLook};
use cubarium_gpu::frig::{self, Rig};
use cubarium_voxel_fauna::Founder;

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;

/// The bending cylinder with a `stand` clip (its walk's frames, turned further).
fn rig() -> Rig {
    let mut r = frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    let mut stand = r.clip("walk").unwrap().clone();
    stand.name = "stand".into();
    stand.speed_mps = None;
    for f in 0..stand.frames {
        stand.matrices[2 * f + 1] = frig::turn_about_z(0.7, [0.25, 0.06, 0.0]);
    }
    r.clips.push(stand);
    r
}

/// The share of a lifespan as 0..255: hand-worked ends and middles, and no lifespan is young.
#[test]
fn the_age_share_counts_the_drawn_lifespan_and_none_is_young() {
    assert_eq!(age_share(0, 1000), 0);
    assert_eq!(age_share(1000, 1000), 255);
    assert_eq!(age_share(5000, 1000), 255, "past its lifespan it stays at the end");
    assert_eq!(age_share(600, 1000), 153);
    assert_eq!(age_share(500, 0), 0, "no lifespan: young");
}

/// A rigged species whose entry reads `stalk` as alert, with an old chain (model 1) from 0.6
/// of the lifespan: a still body holding `stalk` stands upright, one holding `search` rests,
/// one flagged alert (a strike, a hit's wake) stands upright whatever it holds, an asleep one
/// plays no upright; bodies at 0.6 of their lifespan and over draw the old chain, younger ones
/// the young. The intent list is the entry's: the same body under an empty list rests.
#[test]
fn a_held_intent_on_the_entrys_list_stands_upright_and_old_bodies_draw_the_old_chain() {
    let clips = PoseClips { upright: "stand".into(), ..PoseClips::default() };
    let make = |intents: &[&str]| FineRigged {
        founder: Founder::Chorister,
        offset: [0.0; 3],
        driver: PoseDriver::with_clips(&rig(), UNIT, [None, None], &clips),
        tints: None,
        old: Some((1, 0.6)),
        upright_intents: intents.iter().map(|s| s.to_string()).collect(),
        perched: None,
    };
    let mut rigged = vec![make(&["stalk"])];
    let mut plain = vec![make(&[])];
    let species = [(Founder::Chorister, 0usize)];
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let hound = |id: u64, intent: &'static str, alert: bool, asleep: bool, age: u8| FineAnimal { intent, alert, asleep, age, ..FineAnimal::plain(id, Founder::Chorister, false) };
    // 0.6 of 255 is 153: 153 is old, 152 young.
    let animals = [
        hound(1, "stalk", false, false, 0),
        hound(2, "search", false, false, 152),
        hound(3, "search", true, false, 153),
        hound(4, "stalk", false, true, 255),
    ];
    let seen: Vec<_> = animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 4.0, 5.0])).collect();
    let mut rows = Vec::new();
    let mut list = Vec::new();
    for f in 0..30 {
        rows.clear();
        list = pose_fine_animals(&mut rigged, &species, &animals, &seen, f as f64 * FRAME, &look, &mut rows);
        pose_fine_animals(&mut plain, &species, &animals, &seen, f as f64 * FRAME, &look, &mut Vec::new());
    }
    let act = |r: &[FineRigged], id: u64| r[0].driver.act(id).unwrap().0;
    assert_eq!(act(&rigged, 1), Act::Upright, "holding stalk");
    assert_eq!(act(&rigged, 2), Act::Rest, "holding search");
    assert_eq!(act(&rigged, 3), Act::Upright, "flagged alert");
    assert_eq!(act(&rigged, 4), Act::Rest, "asleep: no upright (this rig has no sleep clip)");
    assert_eq!(act(&plain, 1), Act::Rest, "stalk is not on an empty list");
    assert_eq!(act(&plain, 3), Act::Upright, "the alert flag needs no list");
    let model: std::collections::HashMap<u64, usize> = list.iter().map(|&(id, m, _)| (id, m)).collect();
    assert_eq!((model[&1], model[&2], model[&3], model[&4]), (0, 0, 1, 1), "{list:?}");
    assert!(list.iter().all(|x| x.2.is_some()), "old or young, every body is posed by the one driver");
}

/// A species with no old chain draws every body, however old, from its one model.
#[test]
fn without_an_old_chain_every_age_draws_the_one_model() {
    let mut rigged = vec![FineRigged {
        founder: Founder::Blind,
        offset: [0.0; 3],
        driver: PoseDriver::with_clips(&rig(), UNIT, [None, None], &PoseClips::default()),
        tints: None,
        old: None,
        upright_intents: Vec::new(),
        perched: None,
    }];
    let animals = [FineAnimal { age: 255, ..FineAnimal::plain(1, Founder::Blind, false) }, FineAnimal::plain(2, Founder::Blind, false)];
    let seen: Vec<_> = animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 4.0, 5.0])).collect();
    let list = pose_fine_animals(&mut rigged, &[(Founder::Blind, 3)], &animals, &seen, 0.0, &PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 }, &mut Vec::new());
    assert_eq!(list.iter().map(|x| x.1).collect::<Vec<_>>(), [3, 3]);
}

/// Real Veilhounds placed by the sim, each then given one state by hand (the sim is not run):
/// the fine animal reads asleep from `Asleep`; alert from a strike in progress or a hit's wake
/// (`alert_ticks`), not from a plain still body; the held intent by its menu name; its age as
/// the share of its lifespan.
#[test]
fn the_fine_animal_reads_a_veilhounds_sleep_alertness_intent_and_age() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, State, StartingStores, Strike, StrikePhase};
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
    for k in 0..5 {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 6 + 12 * k, z: 8, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: Veilhound {k}");
        ids.push(fauna.view().ledger.births - 1);
    }
    let view = fauna.view();
    let mut bodies = view.animals.to_vec();
    let stalk = cubarium_voxel_fauna::intent::menu_of(Founder::Chorister).index("stalk").expect("the Veilhound's menu has stalk");
    {
        let at = |k: usize| bodies.iter().position(|a| a.id == ids[k]).expect("placed");
        let slots: Vec<usize> = (0..5).map(at).collect();
        let b = &mut bodies[slots[0]];
        b.state = State::Asleep;
        b.strike = None;
        b.alert_ticks = 0;
        let b = &mut bodies[slots[1]];
        b.state = State::Resting;
        b.strike = Some(Strike { phase: StrikePhase::Windup, ticks_left: 3, prey: 999, from_x: 0.0, from_z: 0.0, lure: false });
        let b = &mut bodies[slots[2]];
        b.state = State::Resting;
        b.strike = None;
        b.alert_ticks = 40;
        let b = &mut bodies[slots[3]];
        b.state = State::Resting;
        b.strike = None;
        b.alert_ticks = 0;
        b.intent.held = stalk as u8;
        b.age_ticks = 700;
        b.lifespan_ticks = 1000;
        let b = &mut bodies[slots[4]];
        b.state = State::Resting;
        b.strike = None;
        b.alert_ticks = 0;
        b.age_ticks = 300;
        b.lifespan_ticks = 1000;
    }
    let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..view };
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(view, Some(&lib), &mut members);
    let m = |k: usize| *members.iter().find(|m| m.id == ids[k]).unwrap_or_else(|| panic!("fixture: Veilhound {k} is a fine animal (an adult)"));
    assert!(m(0).asleep && !m(0).alert, "{:?}", m(0));
    assert!(m(1).alert && !m(1).asleep, "a strike in progress: {:?}", m(1));
    assert!(m(2).alert, "a hit's wake: {:?}", m(2));
    assert!(!m(3).alert && !m(3).asleep && m(3).intent == "stalk", "{:?}", m(3));
    assert!(!m(4).alert && !m(4).asleep, "a plain resting body: {:?}", m(4));
    assert_eq!((m(3).age, m(4).age), (age_share(700, 1000), age_share(300, 1000)));
    assert!(m(3).age > m(4).age);
}
