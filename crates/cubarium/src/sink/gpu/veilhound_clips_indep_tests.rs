//! TESTS-CLIPS (independent pass): the app's side of VEILHOUND-CLIPS against the package's
//! requirements, through the interfaces the app's own tests use (`fine_animals`,
//! `crate::voxel::fine::load_rig`, the registry's entries). Synthetic rigs and hand-set
//! bodies; the sim is not run.
use super::{FineAnimal, fine_animals};
use crate::voxel::FineRig;
use cubarium_gpu::fine_pose::LeadClips;
use cubarium_voxel::registry::FineLead;
use cubarium_voxel_fauna::Founder;

/// Requirement 7: the sim's call record counts only while its decision sample is current,
/// "less than one controller period old". Expectations from that sentence alone: with `n` the
/// largest whole number of ticks for which `n * DT` is under the Veilhound's controller period,
/// a call sampled `n` ticks ago still reads (the last tick inside the edge) and one sampled
/// `n + 1` ticks ago reads none (the first tick past it). A call index past the end of the
/// lineage's call list reads none (never a panic, never another call's name).
#[test]
fn the_call_reads_until_its_sample_is_one_controller_period_old() {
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
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 8 + 20 * k, z: 8, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: Veilhound {k}");
        ids.push(fauna.view().ledger.births - 1);
    }
    let kinds = cubarium_voxel_fauna::calls::kinds_of(Founder::Chorister);
    let howl = kinds.iter().position(|k| *k == "regroup_howl").expect("the Veilhound calls its pack") as u8 + 1;
    let period_s = FaunaConfig::default().manifest(Founder::Chorister).controller_period_s;
    assert!(period_s > 2.0 * cubarium_voxel::DT, "fixture: a controller period of several ticks ({period_s} s)");
    let mut inside = 0u64;
    while ((inside + 1) as f64) * cubarium_voxel::DT < period_s {
        inside += 1;
    }
    let now = 10_000u64;
    let view = cubarium_voxel_fauna::FaunaView { tick: now, ..fauna.view() };
    let mut bodies = view.animals.to_vec();
    let past_end = u8::try_from(kinds.len() + 1).expect("a small call list");
    for (k, (call, age)) in [(howl, inside), (howl, inside + 1), (past_end, 0)].into_iter().enumerate() {
        let b = bodies.iter_mut().find(|a| a.id == ids[k]).expect("placed");
        b.intent.executed.call = call;
        b.intent.sample_tick = now - age;
    }
    let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..view };
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(view, Some(&lib), &mut members);
    let call = |k: usize| members.iter().find(|m| m.id == ids[k]).unwrap_or_else(|| panic!("fixture: Veilhound {k} is a fine animal")).call;
    assert_eq!(call(0), "regroup_howl", "sampled {inside} ticks ago ({} s of a {period_s} s period): current", inside as f64 * cubarium_voxel::DT);
    assert_eq!(call(1), "", "sampled {} ticks ago: a period old, over", inside + 1);
    assert_eq!(call(2), "", "a call index past the list");
}

/// A scratch folder under the build's target (never /tmp), removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tests-clips-scratch").join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Requirement 10: the entry's doc (`FineLead`, `load_rig`) promises a refusal, not a fall
/// back: an entry whose lead names a clip the rig lacks, or a lead clip that loops, or a state
/// that is not one of its state clips, does not load, and the message names the offending clip
/// (and the `leads` key). `howl_loops` below one is refused too. A good lead loads and reaches
/// the driver's clips as written.
#[test]
fn a_lead_the_rig_cannot_play_is_refused_naming_the_clip() {
    let scratch = Scratch::new("leads");
    let mut rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    let one_shot = |name: &str, looped: bool| {
        let mut c = rig.clip("walk").unwrap().clone();
        c.name = name.into();
        c.looped = looped;
        c.speed_mps = None;
        c
    };
    let extra = [one_shot("settle-in", false), one_shot("doze", true), one_shot("spin-round", true)];
    rig.clips.extend(extra);
    cubarium_gpu::frig::write(&scratch.0, &rig).unwrap();
    let entry = |leads: Vec<FineLead>| FineRig { dir: scratch.0.clone(), per_world: 4, levels: 2, asleep_clip: "doze".into(), leads, ..FineRig::default() };
    let load = |e: &FineRig| crate::voxel::fine::load_rig("chorister", e, 0.125);
    let good = load(&entry(vec![FineLead::new("doze", "settle-in", "settle-in")])).unwrap_or_else(|e| panic!("a good lead loads: {e:#}"));
    assert_eq!(good.clips.leads, vec![LeadClips { state: "doze".into(), into: "settle-in".into(), out: "settle-in".into() }]);
    for (lead, names) in [
        (FineLead::new("doze", "no-such-lie-down", "settle-in"), "no-such-lie-down"),
        (FineLead::new("doze", "settle-in", "no-such-get-up"), "no-such-get-up"),
        (FineLead::new("doze", "spin-round", "settle-in"), "spin-round"),
        (FineLead::new("doze", "settle-in", "spin-round"), "spin-round"),
        (FineLead::new("not-a-state", "settle-in", "settle-in"), "not-a-state"),
    ] {
        let e = match load(&entry(vec![lead.clone()])) {
            Ok(_) => panic!("{lead:?} loaded"),
            Err(e) => format!("{e:#}"),
        };
        assert!(e.contains(names) && e.contains("leads"), "{lead:?}: {e}");
    }
    let e = load(&FineRig { howl_loops: 0, ..entry(Vec::new()) }).err().map(|e| format!("{e:#}")).unwrap_or_default();
    assert!(e.contains("howl_loops"), "howl_loops 0: {e:?}");
}

/// Requirement 9: the older species keep the three-clip rule because their entries name none
/// of VEILHOUND-CLIPS' fields (the driver's own tests show empty fields change nothing): no
/// lead, no display or howl clip, no call list (VEILHOUND-DISPLAY: the display has no list).
#[test]
fn the_older_entries_name_no_lead_display_or_howl() {
    for (name, e) in [("frondgrazer", FineRig::frondgrazer()), ("littershredder", FineRig::littershredder()), ("bellwing", FineRig::bellwing())] {
        assert!(e.leads.is_empty(), "{name}: {:?}", e.leads);
        assert!(e.display_clip.is_empty(), "{name}");
        assert!(e.howl_clip.is_empty() && e.howl_calls.is_empty(), "{name}");
    }
}
