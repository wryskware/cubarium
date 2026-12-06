//! VEILHOUND-FINE-TESTS (independent pass): the app's side of the Veilhound's fine rig against
//! the package's requirements, not the code's output.
//!
//! - The older entries (the frondgrazer's and littershredder's, their own clip and rate
//!   fields) on a rig that also carries clips named like the Veilhound's: every body asleep and
//!   alert, the poses are still the three-clip rule's (moving walks at the entry's rate, still
//!   and eating plays the eat clip, still holds the rest sample), worked by hand from the clips.
//! - Real Veilhounds placed by the sim, each given one alert sign by hand (a strike, alert
//!   ticks, the guard stance, an intent on the entry's list): each alone stands a still body
//!   upright through `fine_animals` and `pose_fine_animals`; an intent off the list does not;
//!   the list is the entry's (`load_rig` of two entries).
//! - Age: the old chain from the entry's share of the lifespan, a tick either side of it.
//! - The old chain and the individual tints (ignored: a finding).
//!
//! Rigs are tiny synthetic ones written to a scratch folder (`TMPDIR`), removed on drop.
use super::{FineAnimal, FineRigged, fine_animals, fine_tints, pose_fine_animals};
use crate::voxel::FineRig;
use cubarium_gpu::fine_pose::{Act, PoseDriver, PoseLook, States};
use cubarium_gpu::frig::{self, Clip, IDENTITY, Rig, Rows};
use cubarium_voxel_fauna::Founder;

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const TAU: f64 = std::f64::consts::TAU;

/// A scratch folder removed on drop (also when a test fails).
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("veilhound-fine-indep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id16(t: [f32; 3]) -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
}

/// A looping two-bone clip at 60 frames a second, bone 1 at `at(s)` (metres) at share `s`.
fn clip(name: &str, frames: usize, speed_mps: Option<f32>, at: &dyn Fn(f32) -> [f32; 3]) -> Clip {
    Clip {
        name: name.into(),
        fps: 60.0,
        frames,
        looped: true,
        speed_mps,
        matrices: (0..frames).flat_map(|f| [id16([0.0; 3]), id16(at(f as f32 / frames as f32))]).collect(),
    }
}

/// The bending cylinder's mesh and skeleton (0.5 m: 4 world voxels long) with hand-made clips:
/// `walk` a clock (bone 1 once round a circle of one voxel in x and y a second, carrying the body
/// 0.5 m a clip second), and held poses, bone 1 at z (world voxels): `graze` 2, `cropping` 3,
/// `rest` -4, `run` 5, `asleep` -2, `upright` 4.
fn rig() -> Rig {
    let mut r = frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    let held = |name: &str, z: f32| clip(name, 4, None, &move |_| [0.0, 0.0, z * UNIT]);
    let circle = |s: f32| {
        let a = std::f32::consts::TAU * s;
        [UNIT * a.sin(), UNIT * a.cos(), 0.0]
    };
    r.clips = vec![
        clip("walk", 60, Some(0.5), &circle),
        held("graze", 2.0),
        held("cropping", 3.0),
        held("rest", -4.0),
        held("run", 5.0),
        held("asleep", -2.0),
        held("upright", 4.0),
    ];
    r
}

fn t1(rows: &[Rows]) -> [f32; 3] {
    [rows[1][0][3], rows[1][1][3], rows[1][2][3]]
}

fn held_at(z: f32) -> Vec<Rows> {
    let mut b1 = IDENTITY;
    b1[2][3] = z;
    vec![IDENTITY, b1]
}

fn close(a: &[Rows], b: &[Rows]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (0..3).all(|r| (0..4).all(|c| (x[r][c] - y[r][c]).abs() < 1e-5)))
}

/// Requirement 3: the frondgrazer's and littershredder's entries (their own clip names and walk
/// rates, the folder and levels swapped for the synthetic rig's) on a rig that also has `run`,
/// `asleep` and `upright` clips, every body flagged asleep and alert throughout, play the
/// three-clip rule:
/// - still: the rest sample (the frondgrazer names none: every row the identity; the
///   littershredder holds `cropping` at 0 s: bone 1 at z 3);
/// - still and eating: the eat clip (`graze`, z 2; `cropping`, z 3);
/// - moving, eating or not: the walk clock, at the entry's rate: the scale times the ground
///   speed over the clip's 4 voxels a second, held within its bounds (frondgrazer 1, unbounded:
///   3 cycles a second at 12 voxels a second, 0.5 at 2; littershredder 0.28 held to 0.75 .. 2:
///   0.84 at 12, 0.75 at 2).
#[test]
fn the_older_entries_play_the_three_clip_rule_whatever_the_new_states_say() {
    let scratch = Scratch::new("older");
    frig::write(&scratch.0, &rig()).unwrap();
    let l = PoseLook { fade_s: 0.25, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };
    for (name, entry, rest_rows, eat_z, fast_rate, slow_rate) in [
        ("frondgrazer", FineRig::frondgrazer(), vec![IDENTITY; 2], 2.0f32, 3.0f64, 0.5f64),
        ("littershredder", FineRig::littershredder(), held_at(3.0), 3.0, 0.84, 0.75),
    ] {
        let entry = FineRig { dir: scratch.0.clone(), per_world: 4, levels: 2, ..entry };
        let loaded = crate::voxel::fine::load_rig(name, &entry, f64::from(UNIT)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let mut d = PoseDriver::with_clips(&loaded.rig, UNIT, [None, None], &loaded.clips);
        let states = States { asleep: [7].into(), alert: [7].into(), ..States::default() };
        let (mut now, mut x) = (0.0f64, 20.0f32);
        let mut step = |d: &mut PoseDriver, v: f32, eating: bool| {
            now += FRAME;
            x += v * FRAME as f32;
            d.step_states(now, &[cubarium_gpu::fine_pose::Seen { id: 7, pos: [x, 3.0], eating }], &states, &l);
            let act = d.act(7).unwrap().0;
            assert!(matches!(act, Act::Rest | Act::Walk | Act::Graze), "{name}: {act:?}: a clip the entry does not name");
            d.rows(7, &l).unwrap()
        };
        for (what, v, eating) in [("still", 0.0f32, false), ("still and eating", 0.0, true), ("fast and eating", 12.0, true), ("slow", 2.0, false), ("still again", 0.0, false)] {
            let mut phases = Vec::new();
            let mut rows = Vec::new();
            for _ in 0..90 {
                rows = step(&mut d, v, eating);
                let t = t1(&rows);
                phases.push((f64::from(t[0]).atan2(f64::from(t[1])) / TAU).rem_euclid(1.0));
            }
            if v == 0.0 {
                let want = if eating { held_at(eat_z) } else { rest_rows.clone() };
                assert!(close(&rows, &want), "{name} {what}: {rows:?}, want {want:?}");
                continue;
            }
            let t = t1(&rows);
            assert!(rows[0] == IDENTITY && t[2].abs() < 1e-5 && ((t[0] * t[0] + t[1] * t[1]).sqrt() - 1.0).abs() < 0.01, "{name} {what}: not the walk clip: {rows:?}");
            // The last 30 frames (the speed settled): cycles a second, each frame's share summed.
            let cycles: f64 = phases[60..].windows(2).map(|w| (w[1] - w[0]).rem_euclid(1.0)).sum::<f64>() / (29.0 * FRAME);
            let want = if v > 4.0 { fast_rate } else { slow_rate };
            assert!((cycles - want).abs() < 0.03 * want, "{name} {what}: {cycles:.3} walk cycles a second, want {want}");
        }
    }
}

/// Real Veilhounds placed by the sim on a small soil floor (the sim is not stepped), their
/// `Animal`s copied for the view: `n` of them.
fn hounds(n: usize) -> (cubarium_voxel_fauna::Fauna, Vec<u64>, crate::voxel::model::ModelLibrary) {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, StartingStores};
    let c = Config { width: 96, height: 24, depth: 16, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(c.clone());
    for x in 0..96 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for k in 0..n {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 6 + 12 * k as i64, z: 8, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: Veilhound {k}");
        ids.push(fauna.view().ledger.births - 1);
    }
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    (fauna, ids, lib)
}

/// Requirement 5: still, awake Veilhounds, each with one alert sign alone (a strike in
/// progress; alert ticks; the guard stance; holding `stalk`), stand upright; one holding
/// `search` and a plain one rest, with the entry's list `["stalk"]`. With the list
/// `["search"]` the `stalk` holder rests and the `search` holder stands: the list is read from
/// the entry. Every body holds `rest` (off both lists) unless it is the intent's case.
#[test]
fn each_alert_sign_alone_stands_a_still_veilhound_upright_and_the_intent_list_is_the_entrys() {
    use cubarium_voxel_fauna::{State, Strike, StrikePhase};
    let (fauna, ids, lib) = hounds(6);
    let view = fauna.view();
    let mut bodies = view.animals.to_vec();
    let menu = cubarium_voxel_fauna::intent::menu_of(Founder::Chorister);
    let idx = |n: &str| menu.index(n).unwrap_or_else(|| panic!("the Veilhound's menu has {n}")) as u8;
    for (k, &id) in ids.iter().enumerate() {
        let b = bodies.iter_mut().find(|a| a.id == id).expect("placed");
        b.state = State::Resting;
        b.strike = None;
        b.alert_ticks = 0;
        b.stance = cubarium_voxel_fauna::perception::stance::NONE;
        b.intent.held = idx("rest");
        match k {
            0 => b.strike = Some(Strike { phase: StrikePhase::Windup, ticks_left: 3, prey: 999, from_x: 0.0, from_z: 0.0, lure: false }),
            1 => b.alert_ticks = 40,
            2 => b.stance = cubarium_voxel_fauna::perception::stance::GUARD,
            3 => b.intent.held = idx("stalk"),
            4 => b.intent.held = idx("search"),
            _ => {}
        }
    }
    let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..view };
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(view, Some(&lib), &mut members);
    for &id in &ids {
        assert!(members.iter().any(|m| m.id == id), "fixture: Veilhound {id} is a fine animal");
    }
    let scratch = Scratch::new("alert");
    frig::write(&scratch.0, &rig()).unwrap();
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let seen: Vec<_> = members.iter().map(|m| (m.id, m.founder, [m.id as f32 * 7.0, 5.0])).collect();
    let run = |list: &[&str]| -> Vec<Act> {
        let entry = FineRig { dir: scratch.0.clone(), per_world: 4, levels: 2, upright_clip: "upright".into(), upright_intents: list.iter().map(|s| s.to_string()).collect(), ..FineRig::default() };
        let l = crate::voxel::fine::load_rig("chorister", &entry, f64::from(UNIT)).unwrap_or_else(|e| panic!("{e:#}"));
        let mut rigged = vec![FineRigged {
            founder: l.founder,
            offset: l.offset,
            driver: PoseDriver::with_clips(&l.rig, UNIT, [None, None], &l.clips),
            tints: None,
            old: None,
            upright_intents: l.upright_intents.clone(),
        }];
        for f in 0..40 {
            pose_fine_animals(&mut rigged, &[(Founder::Chorister, 0)], &members, &seen, f as f64 * FRAME, &look, &mut Vec::new());
        }
        ids.iter().map(|&id| rigged[0].driver.act(id).expect("posed").0).collect()
    };
    use Act::{Rest, Upright};
    assert_eq!(run(&["stalk"]), [Upright, Upright, Upright, Upright, Rest, Rest], "strike, alert ticks, guard, stalk, search, plain; the list [stalk]");
    assert_eq!(run(&["search"]), [Upright, Upright, Upright, Rest, Upright, Rest], "the same bodies; the list [search]");
}

/// Requirement 4's age rule at its edge: old from 0.6 of the lifespan (the doc comments say
/// "past which" on the entry and "from which" on the loaded rig; the implementer's own test
/// takes 0.6 itself as old, and so does this one). Lifespan 1000 ticks: 599 ticks is before
/// the share (young), 600 at it, 601 and 999 past it (old); no lifespan (0) is young.
#[test]
#[ignore = "FINDING (VEILHOUND-FINE): age_share rounds the lifespan share to 1/255 before pose_fine_animals compares it with old_at, so a body up to half a step (0.2 % of its lifespan) before old_at draws old: 599 of 1000 ticks rounds to 153 = 0.6 x 255"]
fn a_veilhound_draws_the_old_chain_from_its_share_of_lifespan_and_a_tick_before_draws_young() {
    let cases: [(u64, u64, usize); 5] = [(599, 1000, 0), (600, 1000, 1), (601, 1000, 1), (999, 1000, 1), (5000, 0, 0)];
    let (fauna, ids, lib) = hounds(cases.len());
    let view = fauna.view();
    let mut bodies = view.animals.to_vec();
    for (&id, &(age, life, _)) in ids.iter().zip(&cases) {
        let b = bodies.iter_mut().find(|a| a.id == id).expect("placed");
        b.age_ticks = age;
        b.lifespan_ticks = life;
    }
    let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..view };
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(view, Some(&lib), &mut members);
    let mut rigged = vec![FineRigged {
        founder: Founder::Chorister,
        offset: [0.0; 3],
        driver: PoseDriver::with_clips(&rig(), UNIT, [None, None], &Default::default()),
        tints: None,
        old: Some((1, 0.6)),
        upright_intents: Vec::new(),
    }];
    let seen: Vec<_> = members.iter().map(|m| (m.id, m.founder, [m.id as f32 * 7.0, 5.0])).collect();
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let list = pose_fine_animals(&mut rigged, &[(Founder::Chorister, 0)], &members, &seen, 0.0, &look, &mut Vec::new());
    let wrong: Vec<String> = ids
        .iter()
        .zip(&cases)
        .filter_map(|(&id, &(age, life, want))| {
            let got = list.iter().find(|x| x.0 == id).map(|x| x.1);
            (got != Some(want)).then(|| format!("age {age} of {life} ticks: model {got:?}, want {want} ({})", if want == 1 { "old" } else { "young" }))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Requirement 4, the tint and the old chain: a species whose young and old rig folders both
/// carry the same `tints.json` (red turned magenta, amber or both by pigment, as the
/// bellwing's): an old body with the magenta pigment draws its listed colour in magenta from the
/// old chain, as the same body young does from the young chain. Its palette offset is the one
/// `fine_tints` gives it, the only one the app sends with its instance.
#[test]
#[ignore = "FINDING (VEILHOUND-FINE): the old chain is built without tints (fine.rs load_old never reads tints.json), so an old body's palette offset falls past the old palette, the pass draws row 0 and the body loses its individual's tint"]
fn an_old_body_keeps_its_individuals_tint() {
    let scratch = Scratch::new("tint");
    let young = frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    // The old one: the same skeleton, clips and colours, a fatter body.
    let old = Rig { meshes: frig::bending_cylinder(0.09, 0.25, 0.06, 1.0, 12, 0.05).meshes, ..young.clone() };
    let (red, amber, magenta, mix) = ([220u8, 40, 40], [255u8, 179, 65], [255u8, 25, 206], [255u8, 128, 153]);
    let hex = |c: [u8; 3]| format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
    // Rows (magenta, amber): (0, 0), (0, 1), (1, 0), (1, 1).
    let doc = format!(
        r#"{{"format":"TINT1","pigments":["magenta","amber"],"steps":1,"colours":{{"{}":[{}]}}}}"#,
        hex(red),
        [red, amber, magenta, mix].iter().map(|c| format!("\"{}\"", hex(*c))).collect::<Vec<_>>().join(",")
    );
    for (dir, rig) in [("young", &young), ("old", &old)] {
        frig::write(&scratch.0.join(dir), rig).unwrap();
        std::fs::write(scratch.0.join(dir).join(cubarium_gpu::fine_tint::FILE), &doc).unwrap();
    }
    let entry = FineRig { dir: scratch.0.join("young"), old_dir: scratch.0.join("old"), old_at: 0.6, per_world: 4, levels: 2, ..FineRig::default() };
    let l = crate::voxel::fine::load_rig("chorister", &entry, f64::from(UNIT)).unwrap_or_else(|e| panic!("{e:#}"));
    let (old_model, _) = l.old.as_ref().expect("the old chain loads");
    let tints = l.tints.expect("the young rig's tints are read");
    let rigged = vec![FineRigged {
        founder: Founder::Chorister,
        offset: l.offset,
        driver: PoseDriver::with_clips(&l.rig, UNIT, [None, None], &l.clips),
        tints: Some(tints),
        old: Some((1, 0.6)),
        upright_intents: Vec::new(),
    }];
    let hound = |id: u64, age: u8| FineAnimal { pigment: [255, 0], age, ..FineAnimal::plain(id, Founder::Chorister, false) };
    let animals = [hound(1, 0), hound(2, 255)];
    let offsets = fine_tints(&rigged, &animals, None);
    let lin = |c: [u8; 3]| cubarium_gpu::palette::srgb_linear(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]));
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 0.02);
    // Where the listed red sits in each chain's own colours (its first row).
    let red_in = |m: &cubarium_gpu::fine::Model| (0..m.palette.len()).find(|&i| near(m.palette[i].base, lin(red))).expect("the red in the model's colours");
    let drawn = |m: &cubarium_gpu::fine::Model, id: u64| -> Option<[f32; 3]> { m.palette.get(offsets[&id] as usize + red_in(m)).map(|c| c.base) };
    assert_eq!(drawn(&l.model, 1), Some(lin(magenta)), "the young body draws its pigment's row");
    let old_drawn = drawn(old_model, 2);
    assert!(
        old_drawn.is_some_and(|c| near(c, lin(magenta))),
        "the old body's offset {} into an old palette of {} colours (the young one has {}): {old_drawn:?}, want the magenta",
        offsets[&2],
        old_model.palette.len(),
        l.model.palette.len()
    );
}
