//! SHREDDER-APP-TESTS (independent pass): the app's fine rig per species
//! (`[render.fine.rigs.<lineage>]`), checked against the requirements, not the code's output.
//!
//! - Old configs: the old `rig_dir` / `rig_per_world` load the very rig and chain an explicit
//!   frondgrazer entry loads; an empty `rig_dir` loads none; a new-form table round-trips.
//! - The walk clip's rate, measured off the posed rows of a "clock" clip whose bone moves one
//!   world voxel along x per clip second (so the rows read the clip time back).
//! - The offset: the CPU skinning reference (`fine_skin::face_corners`) of the loaded, shifted
//!   chain posed by the shifted rows against the unshifted chain posed by the plain rows.
//! - Eating: a real littershredder on litter, stepped by the sim with its own controller; the
//!   membership's eating flag and the driver's act across its bite cadence.
//! - Ids per driver as bodies of both species arrive, leave and return.
//! - GPU: the presenter (this harness's `Scene`) with two synthetic rigs of different bone
//!   counts and chains: each species reaches its own; a broken entry stays local; replacing
//!   the table matches starting with it; LIVE draws the frondgrazer's mesh alone.
//!
//! Rigs are written here (tiny synthetic ones), so nothing depends on the shipped rigs in
//! `assets/fine-rigs/` and nothing pins a tuned default.
use super::*;
use crate::sink::gpu::voxel::warm::Deadline;
use crate::sink::gpu::voxel::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use crate::voxel::{FineAnimalDraw, FineConfig, FineRig};
use cubarium_gpu::fine_pose::{Act, PoseClips, PoseDriver, PoseLook, Seen};
use cubarium_gpu::frig::{self, Clip, IDENTITY, Rig};
use cubarium_voxel_fauna::{Activity, BodySpec, Founder, Placed, Spot, StartingStores};
use std::collections::BTreeMap;

/// A scratch folder removed on drop (also when a test fails).
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("shredder-app-indep-{tag}-{}", std::process::id()));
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

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;

/// Rig A (stands in for the frondgrazer's): the two-bone bending cylinder, clips `walk`, `graze`.
fn rig_a() -> Rig {
    frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05)
}

/// Rig B (the littershredder's stand-in): another cylinder (fewer vertices), a third bone, its
/// eating clip named `cropping`. Its bone count (3) tells its rows from rig A's (2).
fn rig_b() -> Rig {
    let mut r = frig::bending_cylinder(0.05, 0.2, 0.05, 0.8, 10, 0.05);
    r.bones.push(frig::Bone { name: "extra".into(), parent: 1 });
    let id16: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    for c in &mut r.clips {
        c.matrices = c.matrices.chunks(2).flat_map(|m| [m[0], m[1], id16]).collect();
        if c.name == "graze" {
            c.name = "cropping".into();
        }
    }
    r
}

fn entry_a(dir: &std::path::Path) -> FineRig {
    FineRig { dir: dir.to_path_buf(), per_world: 4, levels: 3, ..FineRig::default() }
}

fn entry_b(dir: &std::path::Path) -> FineRig {
    FineRig {
        dir: dir.to_path_buf(),
        per_world: 8,
        levels: 2,
        offset: [-0.5, 0.016, 0.0],
        eat_clip: "cropping".into(),
        rest_clip: "cropping".into(),
        ..FineRig::default()
    }
}

// --- 1. old configs ---------------------------------------------------------------------------

/// **An old `rig_dir` (with `rig_per_world`) loads exactly what an explicit frondgrazer entry
/// loads; an empty `rig_dir` loads no frondgrazer rig; a new-form table round-trips by name.**
/// Both configs go through the app's own file reader. Rejects an old form read into another
/// chain (levels not one a halving: 8 voxels a world voxel is 8, 4, 2, 1 = 4 levels), other
/// clips or an offset, and a rig left in force by an empty folder.
#[test]
fn an_old_rig_dir_loads_what_an_explicit_frondgrazer_entry_loads() {
    let s = Scratch::new("old-form");
    let rig_dir = s.0.join("rig");
    frig::write(&rig_dir, &rig_a()).unwrap();
    let read = |name: &str, text: String| -> FineConfig {
        let file = s.0.join(name);
        std::fs::write(&file, text).unwrap();
        let mut f = crate::voxel::load_config(&file).expect("the config reads").render.fine;
        f.enabled = true;
        f
    };
    let d = rig_dir.display();
    let old = read("old.toml", format!("[render.fine]\nrig_dir = \"{d}\"\nrig_per_world = 8\n"));
    let new = read("new.toml", format!("[render.fine.rigs.frondgrazer]\ndir = \"{d}\"\nper_world = 8\nlevels = 4\n"));
    assert_eq!(old.rig_entries()["frondgrazer"], new.rig_entries()["frondgrazer"], "the old form is the explicit entry");
    let frond = |cfg: &FineConfig| {
        let mut all = crate::voxel::fine::load_rigs(cfg, f64::from(UNIT));
        let k = all.iter().position(|(n, _)| n == "frondgrazer").expect("a frondgrazer rig in force");
        all.swap_remove(k).1.expect("the frondgrazer's rig loads")
    };
    let (o, n) = (frond(&old), frond(&new));
    assert_eq!(o.founder, Founder::Browser);
    assert_eq!((o.founder, &o.rig, &o.model, o.offset, &o.clips), (n.founder, &n.rig, &n.model, n.offset, &n.clips));
    assert_eq!(o.model.levels.len(), 4, "8 voxels a world voxel: 8, 4, 2, 1");

    let none = read("empty.toml", "[render.fine]\nrig_dir = \"\"\n".into());
    assert!(!none.rig_entries().contains_key("frondgrazer"));
    assert!(crate::voxel::fine::load_rigs(&none, f64::from(UNIT)).iter().all(|(n, _)| n != "frondgrazer"), "an empty rig_dir loads no frondgrazer rig");

    // The new form written out and read back: equal, every knob by its name, no old fields.
    let mut cfg = FineConfig { rigs: BTreeMap::from([("frondgrazer".into(), entry_a(&rig_dir)), ("littershredder".into(), entry_b(&rig_dir))]), ..FineConfig::default() };
    cfg.rigs.get_mut("littershredder").unwrap().walk_rate = 0.3;
    let text = toml::to_string(&cfg).unwrap();
    let back: FineConfig = toml::from_str(&text).unwrap();
    assert_eq!(back, cfg, "{text}");
    for key in ["[rigs.littershredder]", "eat_clip = \"cropping\"", "walk_rate = 0.3", "walk_rate_min", "walk_rate_max", "rest_at_s", "offset"] {
        assert!(text.contains(key), "{key} missing from\n{text}");
    }
    assert!(!text.contains("rig_dir") && !text.contains("rig_per_world"), "{text}");
}

// --- 2. clips -----------------------------------------------------------------------------------

/// Rig A with its walk replaced by a clock: a looped 1000 s clip at 1 frame a second whose
/// every bone is moved t world voxels along x at clip time t, its feet planting at one world
/// voxel a second (`speed_mps` = the world voxel).
fn clock_rig() -> Rig {
    let mut rig = rig_a();
    let bones = rig.bones.len();
    let frames = 1000;
    let walk = Clip {
        name: "walk".into(),
        fps: 1.0,
        frames,
        looped: true,
        speed_mps: Some(UNIT),
        matrices: (0..frames)
            .flat_map(|f| std::iter::repeat_n([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, f as f32 * UNIT, 0.0, 0.0, 1.0], bones))
            .collect(),
    };
    rig.clips.retain(|c| c.name != "walk");
    rig.clips.push(walk);
    rig
}

/// **The walk clip plays at speed x `walk_rate`, held within [`walk_rate_min`,
/// `walk_rate_max`] times its own rate; a still body rests.** Hand-picked knobs (not the
/// species' tuned ones): scale 0.5, bounds 0.75 and 2; the clip's own speed is 1 world voxel
/// a second, so bodies at 1, 3 and 6 voxels a second must play it at 0.75 (raised to the
/// floor), 1.5 and 2 (cut to the ceiling) clip seconds a second, read off the posed rows.
/// Rejects a rate unscaled, unclamped, clamped the wrong way or scaled by the body length.
#[test]
fn the_walk_clip_plays_at_the_scaled_clamped_rate_and_a_still_body_rests() {
    let rig = clock_rig();
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let clips = PoseClips { walk_rate: 0.5, walk_rate_min: 0.75, walk_rate_max: 2.0, ..PoseClips::default() };
    for (v, want) in [(1.0f64, 0.75), (3.0, 1.5), (6.0, 2.0)] {
        let mut d = PoseDriver::with_clips(&rig, UNIT, [None, None], &clips);
        let mut clock = Vec::new();
        for f in 0..180 {
            let t = f as f64 * FRAME;
            d.step(t, &[Seen { id: 7, pos: [(v * t) as f32, 4.0], eating: false }], &look);
            if f >= 120 {
                assert_eq!(d.act(7).map(|a| a.0), Some(Act::Walk), "{v} voxels a second walks");
                clock.push(f64::from(d.rows(7, &look).unwrap()[0][0][3]));
            }
        }
        let mut steps: Vec<f64> = clock.windows(2).map(|w| (w[1] - w[0]) / FRAME).collect();
        steps.sort_by(f64::total_cmp);
        let rate = steps[steps.len() / 2];
        assert!((rate - want).abs() < 0.02 * want, "at {v} voxels a second the walk clip plays at {rate} clip-s/s, want {want}");
    }
    // Zero speed: at rest, the rest pose (no rest clip named: every row the identity), held.
    let mut d = PoseDriver::with_clips(&rig, UNIT, [None, None], &clips);
    for f in 0..60 {
        d.step(f as f64 * FRAME, &[Seen { id: 7, pos: [3.0, 4.0], eating: false }], &look);
    }
    assert_eq!(d.act(7).map(|a| a.0), Some(Act::Rest));
    assert_eq!(d.rows(7, &look).unwrap(), vec![IDENTITY; rig.bones.len()], "a still body holds the rest pose");
    // An eating clip the rig lacks: eating draws the rest pose, it does not fail.
    let mut d = PoseDriver::with_clips(&rig, UNIT, [None, None], &PoseClips { eat: "no-such-clip".into(), ..clips.clone() });
    for f in 0..60 {
        d.step(f as f64 * FRAME, &[Seen { id: 7, pos: [3.0, 4.0], eating: true }], &look);
    }
    assert_eq!(d.rows(7, &look).unwrap(), vec![IDENTITY; rig.bones.len()], "a missing eat clip rests");
}

// --- 3. the offset ------------------------------------------------------------------------------

/// **A rig loaded with an offset, posed by its shifted rows, draws the unshifted chain's bent
/// pose moved by the offset.** The loaded (shifted) chain and the plain `fine_skin::model`
/// chain, each face skinned by the CPU reference at the walk's full bend (bone 1 turned one
/// radian about its joint). Rejects an offset added to the rows' translation alone (the bone
/// would then turn about the anchor), a chain not moved, or an offset in other units.
#[test]
fn an_offset_rig_posed_by_its_shifted_rows_is_the_plain_pose_moved() {
    let s = Scratch::new("offset");
    let rig = rig_a();
    frig::write(&s.0, &rig).unwrap();
    let offset = [-0.5f32, 0.25, 0.375];
    let entry = FineRig { dir: s.0.clone(), per_world: 8, levels: 2, offset, ..FineRig::default() };
    let loaded = crate::voxel::fine::load_rig("littershredder", &entry, f64::from(UNIT)).expect("the entry loads");
    let plain = cubarium_gpu::fine_skin::model("plain", &rig, UNIT, 8, 2).unwrap();
    let bent = rig.clip("walk").unwrap().rows_at(0.5, rig.bones.len(), UNIT);
    let mut shifted_rows = bent.clone();
    crate::voxel::fine::shift_rows(&mut shifted_rows, offset);
    assert_eq!(loaded.model.levels.len(), plain.levels.len());
    let mut moved = 0;
    for (l, (a, b)) in loaded.model.levels.iter().zip(&plain.levels).enumerate() {
        assert_eq!(a.faces, b.faces, "level {l}: the same voxels");
        for i in 0..b.faces.len() {
            let (got, _) = cubarium_gpu::fine_skin::face_corners(a, i, &shifted_rows);
            let (want, _) = cubarium_gpu::fine_skin::face_corners(b, i, &bent);
            let (rest, _) = cubarium_gpu::fine_skin::face_corners(b, i, &[]);
            for (g, w) in got.iter().zip(&want) {
                for k in 0..3 {
                    assert!((g[k] - (w[k] + offset[k])).abs() < 1e-4, "level {l} face {i}: {got:?} is not {want:?} moved by {offset:?}");
                }
            }
            moved += usize::from(rest.iter().zip(&want).any(|(r, w)| (0..3).any(|k| (r[k] - w[k]).abs() > 0.1)));
        }
    }
    assert!(moved > 10, "fixture: the bent pose moves faces ({moved})");
}

// --- 4. eating across the bite cadence ------------------------------------------------------

/// **A littershredder feeding on litter counts as eating on and between its bite ticks, so its
/// pose holds the eating clip.** The sim's own littershredder (its lineage's controller, awake
/// by day as the app capture's fixture has it) on a soil floor strewn with litter, stepped
/// 120 ticks. Fixture: it crops on some ticks and not on others between them. Then the
/// membership (`fine_animals`, the pose samples' and the pack's) marks it eating on every tick
/// from its first bite to its last, and the littershredder's pose driver, fed those flags at
/// three frames a tick, holds `Graze` through that span. Rejects eating read off the bite's
/// tick alone (the pose flipped to rest and back every quarter second).
#[test]
fn a_littershredder_feeding_counts_as_eating_between_its_bites() {
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, State};
    use cubarium_voxel_flora::{Deposit, DepositKind, Site};
    let c = Config { width: 16, height: 8, depth: 12, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(c.clone());
    for x in 0..16 {
        for z in 0..12 {
            world.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut strewn = 0;
    for x in 0..16u32 {
        for z in 0..12u32 {
            let y = world.view().surface_y(i64::from(x), z).expect("soil");
            let organic = 0.5;
            strewn += usize::from(flora.deposit(Site { x, y, z }, Deposit { kind: DepositKind::Litter, organic, mineral: 0.05 * organic, energy: 2.0 * organic }));
        }
    }
    assert_eq!(strewn, 16 * 12, "fixture: litter on every face");
    let mut fc = FaunaConfig::default();
    fc.founders[Founder::Blind.index()].active = Activity::Always;
    let mut fauna = Fauna::new(fc);
    assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 8, z: 6, founder: Founder::Blind, stores: StartingStores { body: 1.0, reserve: 0.3 }, heading_rad: 0.0 }), "fixture: a littershredder");
    let id = fauna.view().animals.iter().find(|a| a.founder == Some(Founder::Blind)).expect("placed").id;
    // Its lineage's heuristic (the session registers it as the founder's recipe).
    let teachers = fauna.config().teachers.clone();
    assert!(fauna.set_controller(id, cubarium_voxel_fauna::heuristic(Founder::Blind, teachers)));
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut ticks = Vec::new();
    let mut out = Vec::new();
    for _ in 0..120 {
        fauna.step_with(&world, &mut flora, 1);
        fine_animals(fauna.view(), Some(&lib), &mut out);
        let a = fauna.view().animals.iter().find(|a| a.id == id).expect("alive").clone();
        let m = out.iter().find(|m| m.id == id).copied().expect("fixture: the adult littershredder is a fine animal");
        assert_eq!(m.founder, Founder::Blind, "its lineage");
        ticks.push((a.state, m.eating, [(a.pose.x / c.voxel_m) as f32, (a.pose.z / c.voxel_m) as f32]));
    }
    let crops: Vec<usize> = (0..ticks.len()).filter(|&k| ticks[k].0 == State::Cropping).collect();
    let states: Vec<_> = ticks.iter().map(|t| t.0).collect();
    assert!(crops.len() >= 3, "fixture: it bites ({states:?})");
    let (first, last) = (crops[0], *crops.last().unwrap());
    assert!((first..=last).any(|k| ticks[k].0 != State::Cropping), "fixture: ticks between bites ({states:?})");
    let eating: Vec<bool> = ticks.iter().map(|t| t.1).collect();
    assert!((first..=last).all(|k| ticks[k].1), "eating between bites: states {:?}, eating {:?}", &states[first..=last], &eating[first..=last]);

    // The littershredder's driver fed the membership's flags, three frames a tick.
    let rig = rig_b();
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.25 };
    let mut d = PoseDriver::with_clips(&rig, UNIT, [Some(16.0), None], &PoseClips { eat: "cropping".into(), ..PoseClips::default() });
    let mut acts = Vec::new();
    for (k, &(_, eating, pos)) in ticks.iter().enumerate() {
        for f in 0..3 {
            d.step((3 * k + f) as f64 * FRAME, &[Seen { id, pos, eating }], &look);
            acts.push((k, d.act(id).unwrap().0));
        }
    }
    let flips: Vec<_> = acts.iter().filter(|(k, a)| *k > first && *k <= last && *a != Act::Graze).collect();
    assert!(flips.is_empty(), "the pose left the eating clip between bites: {flips:?}");
}

// --- 5. ids per driver ------------------------------------------------------------------------

/// **Bodies of two species arriving, leaving and returning are each posed by their own species'
/// driver, never the other's.** Frames 0..30: a frondgrazer (1) and a littershredder (2);
/// 30..60: the frondgrazer gone; 60..90: it back and a second littershredder (3) arrived; a
/// lanternjaw (4, no fine model) throughout. Each frame: every drawn body's rows are its own
/// driver's (bone count and values, shifted by its own offset), the other driver has no track
/// of it, and the lanternjaw is not drawn fine.
#[test]
fn bodies_of_both_species_coming_and_going_stay_with_their_own_driver() {
    let (a, b) = (rig_a(), rig_b());
    let offset_b = [-0.5f32, 0.016, 0.0];
    let mut rigged = vec![
        FineRigged { founder: Founder::Browser, offset: [0.0; 3], driver: PoseDriver::with_clips(&a, UNIT, [None, None], &PoseClips::default()), tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: None, body: None },
        FineRigged { founder: Founder::Blind, offset: offset_b, driver: PoseDriver::with_clips(&b, UNIT, [None, None], &PoseClips { eat: "cropping".into(), ..PoseClips::default() }), tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: None, body: None },
    ];
    let species = [(Founder::Browser, 0usize), (Founder::Blind, 1)];
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let body = |id: u64, founder: Founder| FineAnimal::plain(id, founder, id == 2);
    let mut rows = Vec::new();
    for f in 0..90 {
        let t = f as f64 * FRAME;
        let mut animals = vec![body(2, Founder::Blind), body(4, Founder::Lanternjaw)];
        if !(30..60).contains(&f) {
            animals.push(body(1, Founder::Browser));
        }
        if f >= 60 {
            animals.push(body(3, Founder::Blind));
        }
        // Walking bodies (1 and 3) and an eating one (2): each driver has live tracks to mix up.
        let seen: Vec<_> = animals.iter().map(|x| (x.id, x.founder, [(x.id as f64 * 3.0 + if x.id == 2 { 0.0 } else { 2.0 * t }) as f32, 5.0])).collect();
        rows.clear();
        let list = pose_fine_animals(&mut rigged, &species, &animals, &seen, t, &look, &mut rows);
        assert!(list.iter().all(|x| x.0 != 4), "frame {f}: a species without a model is drawn fine: {list:?}");
        for &(id, model, pose) in &list {
            let (own, other) = if model == 0 { (0, 1) } else { (1, 0) };
            let founder = animals.iter().find(|x| x.id == id).unwrap().founder;
            assert_eq!(rigged[own].founder, founder, "frame {f}: body {id} drawn by another species' model");
            assert!(rigged[other].driver.act(id).is_none(), "frame {f}: body {id} tracked by the other species' driver");
            let (first, n) = pose.unwrap_or_else(|| panic!("frame {f}: body {id} not posed"));
            let mut want = rigged[own].driver.rows(id, &look).unwrap();
            crate::voxel::fine::shift_rows(&mut want, rigged[own].offset);
            assert_eq!(&rows[first as usize..(first + n) as usize], &want[..], "frame {f}: body {id}'s rows are not its own driver's");
        }
        let drawn: Vec<u64> = list.iter().map(|x| x.0).collect();
        let want: Vec<u64> = animals.iter().map(|x| x.id).filter(|&id| id != 4).collect();
        assert_eq!(drawn, want, "frame {f}");
        if (30..60).contains(&f) {
            assert!(rigged[0].driver.act(1).is_none(), "frame {f}: a body gone keeps its track");
        }
    }
}

/// The first body loads, but a late switch to folded wings rules it out. Its skeleton
/// must not reject the second body, which has its own landing clip and keeps slot 1.
#[test]
fn a_late_perch_failure_leaves_the_other_body_in_its_own_slot() {
    use crate::voxel::{BellwingPerch, fine};
    let s = Scratch::new("late-perch");
    let (a, b) = (s.0.join("a"), s.0.join("b"));
    frig::write(&a, &rig_a()).unwrap();
    let mut second = rig_a();
    second.bones[1].name = "wing".into();
    second.clips.push(Clip { name: "perch".into(), ..second.clips[1].clone() });
    frig::write(&b, &second).unwrap();
    let mut cfg = FineConfig {
        enabled: true,
        bellwing_perch: BellwingPerch::Hover,
        rigs: BTreeMap::from([("bellwing".into(), FineRig { bodies: vec![b], ..entry_a(&a) })]),
        ..Default::default()
    };
    let prepared = fine::read_rigs(&cfg, f64::from(UNIT));
    cfg.bellwing_perch = BellwingPerch::Folded;
    cfg.bellwing_perch_fold_s = 0.75;
    let loaded = fine::finish_rigs(prepared, &cfg);
    assert_eq!(loaded.len(), 2);
    let error = loaded[0].1.as_ref().err().expect("first body lacks a landing clip");
    assert!(format!("{error:#}").contains("\"perch\" clip"), "{error:#}");
    let body = loaded[1].1.as_ref().expect("second body can fold");
    assert_eq!(body.body, Some((1, 2)));
    assert_eq!(body.clips.perch.as_ref().unwrap().land_s, 0.75);
}

// --- 6. GPU: the presenter ----------------------------------------------------------------------

/// The scene's sink, locked.
fn with_sink<T>(scene: &Scene, f: impl FnOnce(&mut VoxelGpuSink<Offscreen>) -> T) -> T {
    let mut state = scene.host.shared.sink.lock().unwrap();
    f(&mut state.as_mut().unwrap().sink)
}

/// What the fine pass drew: (instances, bone rows, LIVE instances), and each rigged species'
/// chain length (levels) in the scene's models.
fn drawn(scene: &Scene) -> ((u32, u32, u32), Vec<(Founder, usize)>) {
    with_sink(scene, |sink| {
        let s = sink.fine_stats().expect("the fine pass is on");
        let models = sink.core.as_ref().and_then(|(core, _)| core.fine_models().map(<[_]>::to_vec)).unwrap_or_default();
        let chains = sink.fine_species.iter().map(|&(f, i)| (f, models[i].levels.len())).collect();
        ((s.instances, s.bones, s.live), chains)
    })
}

/// One frame as [`Scene::picture`] draws it; whether one was delivered.
fn try_picture(scene: &Scene) -> bool {
    let shared = &scene.host.shared;
    shared.controls.lock().unwrap().free.as_mut().unwrap().last = Some(Instant::now() - Duration::from_secs(1));
    let mut state = shared.sink.lock().unwrap();
    let state = state.as_mut().unwrap();
    // As `present` does at a frame boundary: the newest prepared world, the pose samples.
    shared.apply_particles(&mut state.sink);
    shared.adopt_ready(state);
    shared.apply_poses(state);
    state.free_drawn = None;
    let mut frames = Vec::new();
    shared.present_free(state, &mut frames).expect("present frame");
    let errors = state.sink.gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    !frames.is_empty()
}

/// Frames until the fades settle (the frame clock moved on by the scene).
fn frames(scene: &Scene, n: usize) {
    for _ in 0..n {
        assert!(try_picture(scene), "a frame delivered");
        scene.wait(0.25);
    }
    assert!(try_picture(scene), "a frame delivered");
}

/// A viewer enabled fine models before opening the world. The config's old override gives
/// the grazer two levels. Replacing the table before any picture must give it three at once.
#[test]
fn the_first_picture_uses_the_replacement_rig_table() {
    let s = Scratch::new("first-picture");
    let dir = s.0.join("grazer");
    frig::write(&dir, &rig_a()).unwrap();
    let rigs = BTreeMap::from([("frondgrazer".to_string(), entry_a(&dir))]);
    let before = |host: &mut Hosted| {
        let cfg = &mut Arc::get_mut(&mut host.shared).unwrap().cfg;
        cfg.render.buildings.enabled = false;
        cfg.figures.animals = crate::voxel::figure::AnimalDraw::Models;
        cfg.models_dir = crate::manifest_dir().join("../../assets/voxel-models");
        cfg.render.fine = FineConfig {
            enabled: false, rigs: rigs.clone(), rig_per_world: Some(2),
            drone_dir: s.0.join("no-drone"), plants: vec![], ..Default::default()
        };
        host.set_fine_enabled(true);
    };
    let cam = CoreCamera::orthographic([8.0, 2.0, 6.0], 0.0, 90.0, 11.0);
    let Some(mut scene) = Scene::with(s.0.join("no-buildings"), |_| {}, cam, before, false) else { return };
    let spot = Spot::Face(cubarium_voxel_flora::Site { x: 5, y: 0, z: 6 });
    let placed = scene.fauna.place_body(&scene.world, &scene.flora, Founder::Browser, spot, BodySpec::default());
    assert!(matches!(placed, Ok(Placed::Body { .. })), "grazer on the floor: {placed:?}");
    let clock = HookClock { tick: scene.world.tick(), stepped: 0, speed: 1.0, paused: true };
    scene.hook.installed(&scene.world, &scene.flora, &scene.fauna, clock);
    scene.hook.period(&scene.world, &scene.flora, &scene.fauna, false, clock);
    scene.host.shared.controls.lock().unwrap().free.as_mut().unwrap().rig = Some(FreeRig::new(cam));
    with_sink(&scene, |sink| {
        assert!(sink.fine_assets.is_some(), "the viewer's switch starts the live read");
        sink.set_fine_rigs(rigs).unwrap();
    });
    let mut deadline = Deadline::after(Duration::from_secs(120));
    while !try_picture(&scene) {
        assert!(!deadline.passed(), "no first picture of the installed world");
    }
    let ((instances, bones, _), chains) = drawn(&scene);
    assert_eq!((instances, bones, chains), (1, 2, vec![(Founder::Browser, 3)]));
}

/// **Through the presenter, each species is drawn by its own rig; a broken entry stays local;
/// replacing the table matches starting with it; LIVE is the frondgrazer's alone.** A
/// frondgrazer and a littershredder on the scene's floor, delivered by the live hook. Rig A
/// (2 bones, 3 levels) is the frondgrazer's, rig B (3 bones, 2 levels, an offset) the
/// littershredder's; the static fine models are absent, so only rigs draw fine.
/// - Started with the littershredder's folder missing: the frames draw without error, the
///   frondgrazer fine (1 instance, its 2 bone rows), the littershredder not fine (it keeps
///   its coarse figure).
/// - `set_fine_rigs` with both good: 2 instances, 2 + 3 bone rows (each posed by its own
///   rig), the frondgrazer's chain 3 levels and the littershredder's 2.
/// - LIVE asked: one instance LIVE, re-voxelising rig A's mesh (its vertex count a job), though
///   rig B is unshifted too (LIVE goes by species, not by offset alone).
/// - `set_fine_rigs` back to the broken table: as at the start.
#[test]
fn each_species_draws_by_its_own_rig_and_a_broken_entry_stays_local() {
    let s = Scratch::new("presenter");
    let (dir_a, dir_b) = (s.0.join("a"), s.0.join("b"));
    let (a, b) = (rig_a(), rig_b());
    frig::write(&dir_a, &a).unwrap();
    frig::write(&dir_b, &b).unwrap();
    // Rig B unshifted here, as rig A is: LIVE must still pass it by for being a littershredder.
    let good = BTreeMap::from([("frondgrazer".to_string(), entry_a(&dir_a)), ("littershredder".to_string(), FineRig { offset: [0.0; 3], ..entry_b(&dir_b) })]);
    let mut broken = good.clone();
    broken.get_mut("littershredder").unwrap().dir = s.0.join("missing");
    let start = broken.clone();
    let models_dir = s.0.join("no-static-models");
    let before = move |host: &mut Hosted| {
        let shared = Arc::get_mut(&mut host.shared).unwrap();
        shared.cfg.render.buildings.enabled = false;
        // The model pass (the app's default): its library is what membership reads.
        shared.cfg.figures.animals = crate::voxel::figure::AnimalDraw::Models;
        shared.cfg.models_dir = crate::manifest_dir().join("../../assets/voxel-models");
        shared.cfg.render.fine = FineConfig { enabled: true, models_dir, rigs: start, rig_dir: None, rig_per_world: None, ..FineConfig::default() };
    };
    let Some(mut scene) = Scene::with(s.0.join("no-buildings"), |_| {}, CoreCamera::orthographic([8.0, 2.0, 6.0], 0.0, 90.0, 11.0), before, false) else { return };
    let mut place = |founder: Founder, x: u32| -> u64 {
        let spec = BodySpec { heading_rad: std::f64::consts::FRAC_PI_2, ..Default::default() };
        match scene.fauna.place_body(&scene.world, &scene.flora, founder, Spot::Face(cubarium_voxel_flora::Site { x, y: 0, z: 6 }), spec) {
            Ok(Placed::Body { id, .. }) => id,
            other => panic!("fixture: a {founder:?} at x {x}: {other:?}"),
        }
    };
    let grazer = place(Founder::Browser, 5);
    let shredder = place(Founder::Blind, 11);
    // Installed as the app installs a world (the render feed's path: pose samples, the
    // prepared feed), then its first period.
    let clock = HookClock { tick: scene.world.tick(), stepped: 0, speed: 1.0, paused: true };
    scene.hook.installed(&scene.world, &scene.flora, &scene.fauna, clock);
    scene.hook.period(&scene.world, &scene.flora, &scene.fauna, false, clock);
    assert!(with_sink(&scene, |sink| sink.feeds()), "fixture: the world on the render feed's path");
    with_sink(&scene, |sink| sink.set_presenter_clock(Some(scene.clock.get())));
    {
        let mut controls = scene.host.shared.controls.lock().unwrap();
        let free = controls.free.as_mut().unwrap();
        free.rig = Some(FreeRig::new(scene.cam));
        free.collide = Collide::Off;
    }
    // The installed world's pipelines build off the frame path: frames until one is delivered.
    let mut deadline = Deadline::after(Duration::from_secs(120));
    while !try_picture(&scene) {
        assert!(!deadline.passed(), "no frame of the installed world within 120 s (the core's compile not counted)");
    }
    frames(&scene, 8);
    let members: Vec<FineAnimal> = with_sink(&scene, |sink| sink.packer.fine_animals.clone());
    for (id, founder) in [(grazer, Founder::Browser), (shredder, Founder::Blind)] {
        assert!(members.iter().any(|m| m.id == id && m.founder == founder), "fixture: {founder:?} {id} a fine animal of its lineage: {members:?}");
    }
    let figures = scene.host.shared.figures.lock().unwrap().clone().expect("figures drawn");
    assert!(figures.figures.iter().any(|p| p.id == shredder), "the littershredder keeps its figure");
    let broken_start = drawn(&scene);
    assert_eq!(broken_start, ((1, 2, 0), vec![(Founder::Browser, 3)]), "a missing littershredder rig: the frondgrazer alone fine");

    with_sink(&scene, |sink| sink.set_fine_rigs(good.clone())).unwrap();
    frames(&scene, 8);
    let ((instances, bones, _), mut chains) = drawn(&scene);
    chains.sort_by_key(|c| c.0.index());
    let mut want = vec![(Founder::Browser, 3), (Founder::Blind, 2)];
    want.sort_by_key(|c| c.0.index());
    assert_eq!((instances, bones, chains), (2, (a.bones.len() + b.bones.len()) as u32, want), "each species by its own rig");

    scene.host.set_fine_animal_draw(FineAnimalDraw::Live);
    let mut deadline = Deadline::after(Duration::from_secs(90));
    let live = loop {
        frames(&scene, 1);
        if let Some(l) = with_sink(&scene, |sink| sink.fine_live_stats()).filter(|l| l.jobs > 0) {
            break l;
        }
        assert!(!deadline.passed(), "LIVE never drew within 90 s (LIVE's compile not counted)");
    };
    frames(&scene, 8);
    let live = with_sink(&scene, |sink| sink.fine_live_stats()).unwrap_or(live);
    let ((instances, _, live_n), _) = drawn(&scene);
    assert_eq!((instances, live_n), (2, 1), "LIVE draws one of the two (the frondgrazer), the other SKIN");
    let (va, vb) = (a.meshes[0].positions.len() as u64, b.meshes[0].positions.len() as u64);
    assert_eq!(live.vertices, u64::from(live.jobs) * va, "LIVE re-voxelises rig A's mesh ({va} vertices; rig B's has {vb})");
    scene.host.set_fine_animal_draw(FineAnimalDraw::Skin);

    with_sink(&scene, |sink| sink.set_fine_rigs(broken.clone())).unwrap();
    frames(&scene, 8);
    assert_eq!(drawn(&scene), broken_start, "replacing the table with the broken one draws as starting with it");
}
