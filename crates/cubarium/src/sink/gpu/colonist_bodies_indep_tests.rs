//! BODY-DRAW-TESTS (independent pass): colonists drawn as the two base bodies (the man's and
//! the woman's, `assets/fine-rigs/colonist/<build>/`), checked against the package's
//! requirements, not against the code's output.
//!
//! The seams are the ones the presenter itself goes through, short of a graphics device: the
//! app config's reader (`VoxelConfig`), `load_rigs`, the fine list (`fine_animals`), the posing
//! (`pose_fine_animals`), the tint rows (`fine_tints`) and the fauna save codec. The presenter
//! turns each loaded rig into a `FineRigged` inside a method that needs a device; [`rigged_of`]
//! does the same few lines here (and asserts the colonist has nothing the copy leaves out).
//!
//! Oracles: which colonist gets which body or tone is never pinned (a stand-in rule); the tests
//! read the pick off the renderer's own output and check what must hold whatever it is. Skin
//! colours come from `skin.json` read here with serde, and the mesh colours from the same rig
//! loaded without its `skin.json`; a palette entry holds a mesh colour's 6-bit bin middle (the
//! fine palette's documented key), so a mesh colour is a skin key when it is one's bin.
//!
//! Scratch copies of the rigs live under the worktree's target (never /tmp), removed on drop.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use cubarium_gpu::fine::Colour;
use cubarium_gpu::fine_pose::{Act, PoseClips, PoseDriver, PoseLook, Seen, States};
use cubarium_gpu::fine_tint::Tints;
use cubarium_voxel_fauna::Founder;

use super::{FineAnimal, FineBody, FineRigged, fine_animals, fine_tints, pose_fine_animals};
use crate::voxel::fine::{LoadedRig, load_rig, load_rigs};
use crate::voxel::{FineConfig, FineRig, VoxelConfig};

/// The world voxel the rigs load at (the shipped worlds' 125 mm).
const VOXEL_M: f64 = 0.125;
const FRAME: f64 = 1.0 / 60.0;

fn root() -> PathBuf {
    crate::manifest_dir().join("../..")
}

/// A directory of the test's own under the target, removed on drop (also when a test fails).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = root().join("target/body-draw-indep").join(format!("{tag}-{}", std::process::id()));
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

/// Copy the files of rig folder `from` into a new folder `to`.
fn copy_rig(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

/// The app's `[render.fine]` as read from a file holding `extra` (the fine pass on).
fn app_config(extra: &str) -> FineConfig {
    let cfg: VoxelConfig = toml::from_str(&format!("[render.fine]\nenabled = true\n{extra}\n")).expect("the config reads");
    cfg.render.fine
}

/// `config` with only its colonist entry, its folders `man` and `woman` (relative to the
/// checkout's root unless absolute).
fn colonist_only(config: &FineConfig, man: &Path, woman: &Path) -> FineConfig {
    let mut c = config.clone();
    let mut e = c.rigs.get("colonist").cloned().expect("the defaults hold a colonist entry");
    e.dir = root().join(man);
    e.bodies = vec![root().join(woman)];
    c.rigs = BTreeMap::from([("colonist".to_string(), e)]);
    c
}

fn shipped_dirs() -> (PathBuf, PathBuf) {
    let e = FineRig::colonist();
    assert_eq!(e.bodies.len(), 1, "fixture: two bodies, the man's and the woman's");
    (e.dir.clone(), e.bodies[0].clone())
}

/// The colonist's bodies as `config` loads them: each loaded one (with its place in the load
/// order) and each that failed.
fn load_colonists(config: &FineConfig) -> (Vec<LoadedRig>, usize) {
    let mut ok = Vec::new();
    let mut failed = 0;
    for (name, l) in load_rigs(config, VOXEL_M) {
        assert_eq!(name, "colonist");
        match l {
            Ok(l) => ok.push(l),
            Err(_) => failed += 1,
        }
    }
    (ok, failed)
}

/// What the presenter makes of the loaded rigs (`VoxelGpuSink`'s fine setup): each rig's model
/// in load order, its driver, tints and body.
fn rigged_of(loaded: &[LoadedRig]) -> (Vec<FineRigged>, Vec<(Founder, usize)>) {
    loaded.iter().enumerate().map(|(model, l)| {
        assert!(l.stages.is_empty() && l.perched.is_none(), "fixture: the colonist has no age stages or perched chain");
        let driver = PoseDriver::with_clips(&l.rig, VOXEL_M as f32, [None, None], &l.clips);
        let body = l.body.map(|(index, count)| FineBody { index, count, model });
        let r = FineRigged { founder: l.founder, offset: l.offset, driver, tints: l.tints, stages: Vec::new(), upright_intents: l.upright_intents.clone(), perched: None, body };
        (r, (l.founder, model))
    }).unzip()
}

fn colonists(ids: impl IntoIterator<Item = u64>) -> Vec<FineAnimal> {
    ids.into_iter().map(|id| FineAnimal::plain(id, Founder::Colonist, false)).collect()
}

/// Each colonist's (model, posed) after one still frame.
fn drawn(rigged: &mut [FineRigged], species: &[(Founder, usize)], animals: &[FineAnimal], look: &PoseLook) -> BTreeMap<u64, (usize, bool)> {
    let seen: Vec<_> = animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 9.0, 5.0])).collect();
    let list = pose_fine_animals(rigged, species, animals, &seen, 0.0, look, &mut Vec::new());
    list.into_iter().map(|(id, m, pose)| (id, (m, pose.is_some()))).collect()
}

fn look_of(c: &FineConfig) -> PoseLook {
    PoseLook { fade_s: c.clip_fade_s, walk_min_bl_s: c.walk_min_bl_s, speed_smooth_s: c.speed_smooth_s }
}

/// The skin keys and each tone's colours as `skin.json` lists them (read here, independently).
fn skin_doc(dir: &Path) -> (Vec<[u8; 3]>, Vec<Vec<[u8; 3]>>) {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("skin.json")).unwrap()).unwrap();
    let hex = |c: &serde_json::Value| {
        let n = u32::from_str_radix(c.as_str().unwrap(), 16).unwrap();
        [(n >> 16) as u8, (n >> 8) as u8, n as u8]
    };
    let drawn = v["drawn"].as_array().unwrap().iter().map(hex).collect();
    let tones = v["tones"].as_array().unwrap().iter().map(|t| t["colours"].as_array().unwrap().iter().map(hex).collect()).collect();
    (drawn, tones)
}

fn lin(c: [u8; 3]) -> [f32; 3] {
    cubarium_gpu::palette::srgb_linear(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
}

/// What a fine palette holds for mesh colour `c`: its 6-bit bin's middle, in linear.
fn binned(c: [u8; 3]) -> [f32; 3] {
    lin(c.map(|v| (v & !3) + 2))
}

fn bits(c: [f32; 3]) -> [u32; 3] {
    c.map(f32::to_bits)
}

// ------------------------------------------------------------------------------- the switch

/// The switch: `colonist_bodies = false` in `[render.fine]` loads nothing of the colonist (its
/// figure stays); on, which a config file that does not name it is (Wrysk 12-08), loads both
/// bodies, each a colonist rig with its own walk and rest. The key is a registered row the dev
/// panel's row writes.
#[test]
fn the_switch_off_loads_no_colonist_body_and_on_loads_both() {
    let (man, woman) = shipped_dirs();
    assert!(app_config("").colonist_bodies, "on unless the file says otherwise");
    let off = app_config("colonist_bodies = false");
    assert!(!off.colonist_bodies, "off when the file says so");
    assert!(load_rigs(&colonist_only(&off, &man, &woman), VOXEL_M).is_empty(), "off: no colonist rig is loaded");
    assert!(
        off.rig_entries().values().all(|e| !e.dir.starts_with("assets/fine-rigs/colonist") && e.bodies.is_empty()),
        "off: no rig entry names a colonist body"
    );

    let on = app_config("colonist_bodies = true");
    cubarium_voxel::registry::fine_render().check(&BTreeMap::from([("fine", on.clone())])).expect("the registry takes the switch on");
    let (loaded, failed) = load_colonists(&colonist_only(&on, &man, &woman));
    assert_eq!((loaded.len(), failed), (2, 0), "on: both bodies load");
    let bodies: BTreeSet<_> = loaded.iter().map(|l| l.body).collect();
    assert_eq!(bodies, BTreeSet::from([Some((0, 2)), Some((1, 2))]), "on: one rig a body, of two");
    for l in &loaded {
        assert_eq!(l.founder, Founder::Colonist);
        assert!(l.rig.clip(&l.clips.walk).is_some(), "its walk clip is in its own rig");
        let rest = l.clips.rest.as_ref().expect("it rests in a clip");
        assert!(l.rig.clip(&rest.0).is_some(), "its rest clip is in its own rig");
    }

    let key = "render.fine.colonist_bodies";
    assert!(cubarium_voxel::registry::fine_render().row_for(key).is_some(), "{key} is a registered row");
    let panel = std::fs::read_to_string(root().join("game/ui/dev/dev_panel.gd")).unwrap();
    assert!(panel.contains(&format!("\"{key}\", \"toggle\"")), "the dev panel's row toggles {key}");
}

// ------------------------------------------------------------------- posing: rest and walk

/// Each colonist is posed by its own body's rig and no other, and its drawn rows are exactly
/// what that rig alone makes of it; standing it rests, moving it walks, and the walk clip runs
/// at the ground speed over the clip's own, so its feet stay planted (two speeds, two bodies).
#[test]
fn each_colonist_rests_or_walks_on_its_own_bodys_rig_with_its_feet_planted() {
    let (man, woman) = shipped_dirs();
    let config = colonist_only(&app_config("colonist_bodies = true"), &man, &woman);
    let look = look_of(&config);
    let (loaded, failed) = load_colonists(&config);
    assert_eq!((loaded.len(), failed), (2, 0), "fixture: both bodies load");
    let (mut rigged, species) = rigged_of(&loaded);

    // Which build each id draws (not pinned): read off the renderer, then pick a walker and a
    // stander of each build.
    let all = colonists(1..=40);
    let builds = drawn(&mut rigged, &species, &all, &look);
    let of = |m: usize| builds.iter().filter(|(_, v)| v.0 == m).map(|(&id, _)| id).collect::<Vec<_>>();
    let (men, women) = (of(0), of(1));
    assert!(men.len() >= 2 && women.len() >= 2, "fixture: two of each build among 40 ids ({} men, {} women)", men.len(), women.len());
    // (id, model, metres a second).
    let cast = [(men[0], 0usize, 0.5f32), (men[1], 0, 0.0), (women[0], 1, 1.25), (women[1], 1, 0.0)];

    // Afresh, as a new world starts its drivers.
    let (mut rigged, species) = rigged_of(&loaded);
    let animals = colonists(cast.iter().map(|c| c.0));
    let start = |id: u64| [10.0 + 20.0 * id as f32, 6.0];
    let place = |id: u64, v: f32, t: f64| {
        let s = start(id);
        [s[0] + (f64::from(v) / VOXEL_M * t) as f32, s[1]]
    };
    // The same body alone on a bare driver of each rig, fed the same places.
    let mut alone: Vec<PoseDriver> = loaded.iter().map(|l| PoseDriver::with_clips(&l.rig, VOXEL_M as f32, [None, None], &l.clips)).collect();
    let mut clip_time = vec![0.0f64; cast.len()];
    let mut last_at: Vec<Option<f64>> = vec![None; cast.len()];
    let (measure_from, frames) = (120, 180);
    for f in 0..=frames {
        let t = f as f64 * FRAME;
        let seen: Vec<_> = cast.iter().map(|&(id, _, v)| (id, Founder::Colonist, place(id, v, t))).collect();
        let mut rows = Vec::new();
        let list = pose_fine_animals(&mut rigged, &species, &animals, &seen, t, &look, &mut rows);
        let bare: Vec<Seen> = cast.iter().map(|&(id, _, v)| Seen { id, pos: place(id, v, t), eating: false }).collect();
        for (k, d) in alone.iter_mut().enumerate() {
            let mine: Vec<Seen> = bare.iter().copied().filter(|s| cast.iter().any(|c| c.0 == s.id && c.1 == k)).collect();
            d.step_states(t, &mine, &States::default(), &look);
        }
        for (i, &(id, model, v)) in cast.iter().enumerate() {
            let &(_, m, pose) = list.iter().find(|l| l.0 == id).unwrap_or_else(|| panic!("colonist {id} is drawn fine"));
            assert_eq!(m, model, "colonist {id}: its own body's model");
            let own = rigged.iter().find(|r| r.body.is_some_and(|b| b.model == model)).unwrap();
            let other = rigged.iter().find(|r| r.body.is_some_and(|b| b.model != model)).unwrap();
            assert!(other.driver.rows(id, &look).is_none(), "colonist {id}: never posed by the other body's rig");
            let (at, n) = pose.unwrap_or_else(|| panic!("colonist {id}: posed"));
            let want = alone[model].rows(id, &look).unwrap();
            assert_eq!(n as usize, want.len(), "colonist {id}: its rig's bones");
            assert!(rows[at as usize..(at + n) as usize] == want[..], "colonist {id}, frame {f}: its rows are its own rig's alone");
            if f < measure_from {
                continue;
            }
            let s = own.driver.showing(id).unwrap();
            if v == 0.0 {
                assert_eq!(s.act, Act::Rest, "colonist {id} standing: rests");
                continue;
            }
            assert_eq!((s.act, s.clip), (Act::Walk, Some(loaded[model].clips.walk.as_str())), "colonist {id} moving at {v} m/s: walks");
            let cycle = loaded[model].rig.clip(&loaded[model].clips.walk).unwrap().seconds();
            if let Some(prev) = last_at[i] {
                clip_time[i] += (s.at_s - prev).rem_euclid(cycle);
            }
            last_at[i] = Some(s.at_s);
        }
    }
    // A body the other rig poses alone draws other rows (else the rows check proves nothing).
    let mut swapped = PoseDriver::with_clips(&loaded[1].rig, VOXEL_M as f32, [None, None], &loaded[1].clips);
    swapped.step_states(0.0, &[Seen { id: cast[1].0, pos: start(cast[1].0), eating: false }], &States::default(), &look);
    assert!(swapped.rows(cast[1].0, &look).unwrap() != alone[0].rows(cast[1].0, &look).unwrap(), "fixture: the man's and the woman's rest rows differ");

    let secs = (frames - measure_from) as f64 * FRAME;
    for (i, &(id, model, v)) in cast.iter().enumerate().filter(|c| c.1.2 > 0.0) {
        let clip_mps = f64::from(loaded[model].rig.clip(&loaded[model].clips.walk).unwrap().speed_mps.expect("the walk clip's own ground speed"));
        let planted = clip_time[i] / secs * clip_mps;
        assert!((planted - f64::from(v)).abs() <= 0.03 * f64::from(v), "colonist {id}: the walk covers {planted:.3} m/s of ground at {v} m/s (feet sliding)");
    }
}

// ---------------------------------------------------------------------------- the skin tone

/// The drawn skin is data: every colonist's palette row holds, in each skin-key slot, its
/// tone's colour for that key from `skin.json` (one tone a colonist, all five over enough ids),
/// and in every other slot the mesh's own colour (the undergarments never follow the tone). An
/// edit of one tone's colour in `skin.json` changes exactly that key's slots in that tone's
/// row, and nothing else any colonist is drawn in.
#[test]
fn the_skin_follows_skin_json_by_tone_and_nothing_else_does() {
    let (man, woman) = shipped_dirs();
    let scratch = Scratch::new("skin");
    let config = colonist_only(&app_config("colonist_bodies = true"), &man, &woman);
    let look = look_of(&config);
    let (loaded, failed) = load_colonists(&config);
    assert_eq!((loaded.len(), failed), (2, 0), "fixture: both bodies load");
    let (mut rigged, species) = rigged_of(&loaded);

    // The man's mesh colours: his rig without its skin.json.
    let bare_dir = scratch.0.join("bare-man");
    copy_rig(&root().join(&man), &bare_dir);
    std::fs::remove_file(bare_dir.join("skin.json")).unwrap();
    let entry = config.rigs["colonist"].clone();
    let bare = load_rig("colonist", &FineRig { dir: bare_dir, bodies: Vec::new(), ..entry.clone() }, VOXEL_M).expect("the man's rig loads without skin.json");
    assert!(bare.tints.is_none(), "fixture: no skin.json, no tone rows");
    let mesh: &[Colour] = &bare.model.palette;
    let stride = mesh.len();
    let (keys, tones) = skin_doc(&root().join(&man));
    assert_eq!(tones.len(), 5, "fixture: the five tones");
    let key_of: HashMap<[u32; 3], usize> = keys.iter().enumerate().map(|(j, &k)| (bits(binned(k)), j)).collect();
    let slot_key: Vec<Option<usize>> = mesh.iter().map(|c| key_of.get(&bits(c.base)).copied()).collect();
    let skin_slots = slot_key.iter().filter(|k| k.is_some()).count();
    assert!(skin_slots > 0 && skin_slots < stride, "fixture: the man's mesh has skin ({skin_slots}) and other colours ({})", stride - skin_slots);

    // Every man's row, through the renderer.
    let animals = colonists(1..=200);
    let builds = drawn(&mut rigged, &species, &animals, &look);
    let rows = fine_tints(&rigged, &animals, None);
    let palette = &loaded[0].model.palette;
    assert_eq!(loaded[0].body, Some((0, 2)), "fixture: model 0 is the man's");
    let mut tone_row: BTreeMap<usize, u32> = BTreeMap::new();
    for (&id, &(m, _)) in builds.iter().filter(|(_, v)| v.0 == 0) {
        let off = *rows.get(&id).unwrap_or_else(|| panic!("colonist {id}: a tone row")) as usize;
        assert!(off % stride == 0 && off + stride <= palette.len(), "colonist {id}: a whole row of the man's palette (model {m})");
        let row = &palette[off..off + stride];
        let (i0, j0) = slot_key.iter().enumerate().find_map(|(i, k)| Some((i, (*k)?))).unwrap();
        let tone = (0..tones.len()).find(|&t| bits(row[i0].base) == bits(lin(tones[t][j0])))
            .unwrap_or_else(|| panic!("colonist {id}: its skin is none of skin.json's tones"));
        for (i, (c, k)) in row.iter().zip(&slot_key).enumerate() {
            match k {
                Some(j) => assert_eq!(bits(c.base), bits(lin(tones[tone][*j])), "colonist {id}, slot {i}: key {j} in tone {tone}"),
                None => assert_eq!(c, &mesh[i], "colonist {id}, slot {i}: not skin, so the mesh's own colour"),
            }
        }
        if let Some(&was) = tone_row.get(&tone) {
            assert_eq!(was as usize, off, "tone {tone}: one row");
        }
        tone_row.insert(tone, off as u32);
    }
    assert_eq!(tone_row.len(), 5, "every tone is drawn among 200 ids' men: {:?}", tone_row.keys());

    // One colour of one tone edited in the file: that key's slots in that tone's row alone.
    let (tone, key, paint) = (2usize, 0usize, [0x0A, 0x64, 0xC8]);
    let edited_dir = scratch.0.join("edited-man");
    copy_rig(&root().join(&man), &edited_dir);
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(edited_dir.join("skin.json")).unwrap()).unwrap();
    doc["tones"][tone]["colours"][key] = serde_json::Value::String("0a64c8".into());
    std::fs::write(edited_dir.join("skin.json"), serde_json::to_string(&doc).unwrap()).unwrap();
    let edited = load_rig("colonist", &FineRig { dir: edited_dir, bodies: Vec::new(), ..entry }, VOXEL_M).expect("the edited rig loads");
    assert_eq!(edited.model.palette.len(), palette.len());
    // Only the rows a colonist is drawn in count: the palette may hold rows nobody draws.
    let drawn_rows: BTreeSet<usize> = tone_row.values().map(|&o| o as usize).collect();
    let changed: Vec<usize> = (0..palette.len())
        .filter(|&k| drawn_rows.contains(&(k / stride * stride)))
        .filter(|&k| edited.model.palette[k] != palette[k])
        .collect();
    let row = tone_row[&tone] as usize;
    let want: Vec<usize> = (0..stride).filter(|&i| slot_key[i] == Some(key)).map(|i| row + i).collect();
    assert!(!want.is_empty(), "fixture: key {key} is in the man's mesh");
    assert_eq!(changed, want, "the edit reaches exactly key {key}'s slots in tone {tone}'s row");
    for k in changed {
        assert_eq!(bits(edited.model.palette[k].base), bits(lin(paint)), "slot {k}: the new colour");
    }
}

// --------------------------------------------------------------------- a missing body's rig

/// A body whose rig is missing or broken leaves its colonists on their figure (out of the fine
/// list) and the other body's colonists drawn as before: the woman's skeleton not the man's
/// (refused), the man's folder missing (the woman's still drawn), and neither.
#[test]
fn a_missing_or_broken_body_leaves_its_colonists_on_their_figure() {
    let (man, woman) = shipped_dirs();
    let scratch = Scratch::new("broken");
    let on = app_config("colonist_bodies = true");
    let look = look_of(&on);
    let animals = colonists(1..=40);
    let (loaded, failed) = load_colonists(&colonist_only(&on, &man, &woman));
    assert_eq!((loaded.len(), failed), (2, 0), "fixture: both bodies load");
    let (mut rigged, species) = rigged_of(&loaded);
    let full = drawn(&mut rigged, &species, &animals, &look);
    assert_eq!(full.len(), 40, "both loaded: every colonist drawn fine");
    let of = |m: usize| full.iter().filter(|(_, v)| v.0 == m).map(|(&id, _)| id).collect::<BTreeSet<u64>>();
    let (men, women) = (of(0), of(1));
    assert!(!men.is_empty() && !women.is_empty(), "fixture: both builds among 40 ids");

    // The woman's skeleton renamed: hers is refused, the men are drawn as before.
    let odd = scratch.0.join("odd-woman");
    copy_rig(&root().join(&woman), &odd);
    let text = std::fs::read_to_string(odd.join("rig.json")).unwrap();
    assert!(text.contains("\"pelvis\""), "fixture: a bone to rename");
    std::fs::write(odd.join("rig.json"), text.replacen("\"pelvis\"", "\"hips\"", 1)).unwrap();
    let (loaded, failed) = load_colonists(&colonist_only(&on, &man, &odd));
    assert_eq!((loaded.len(), failed), (1, 1), "a body of other bones is refused");
    let (mut rigged, species) = rigged_of(&loaded);
    let list = drawn(&mut rigged, &species, &animals, &look);
    assert_eq!(list.keys().copied().collect::<BTreeSet<_>>(), men, "only the men are drawn fine");
    assert!(list.values().all(|&(m, posed)| m == 0 && posed), "each as before: the man's model, posed");

    // The man's folder missing: the women are drawn on their own body, the men keep their figure.
    let (loaded, failed) = load_colonists(&colonist_only(&on, &scratch.0.join("no-man"), &woman));
    assert_eq!((loaded.len(), failed), (1, 1), "the missing body fails alone");
    let (mut rigged, species) = rigged_of(&loaded);
    let list = drawn(&mut rigged, &species, &animals, &look);
    assert_eq!(list.keys().copied().collect::<BTreeSet<_>>(), women, "only the women are drawn fine");
    assert!(list.values().all(|&(m, posed)| m == 0 && posed), "each on the one loaded model, posed");
    assert!(rigged[0].body.is_some_and(|b| b.index == 1), "fixture: the loaded rig is the woman's");

    // Neither: no colonist is drawn fine.
    let (loaded, _) = load_colonists(&colonist_only(&on, &scratch.0.join("no-man"), &scratch.0.join("no-woman")));
    assert!(loaded.is_empty());
    let (mut rigged, species) = rigged_of(&loaded);
    assert!(drawn(&mut rigged, &species, &animals, &look).is_empty(), "no body loaded: every colonist keeps its figure");
}

// ------------------------------------------------------------- the stand-in: load and spread

/// Two cheap stand-in bodies (synthetic rigs; the pick reads only the rig count and tone
/// count), five tones.
fn two_bodies() -> (Vec<FineRigged>, Vec<(Founder, usize)>) {
    let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    let tints = Tints { stride: 3, steps: 4 };
    let make = |index: u32, model: usize| FineRigged {
        founder: Founder::Colonist, offset: [0.0; 3], driver: PoseDriver::with_clips(&rig, VOXEL_M as f32, [None, None], &PoseClips::default()),
        tints: Some(tints), stages: Vec::new(), upright_intents: Vec::new(), perched: None,
        body: Some(FineBody { index, count: 2, model }),
    };
    (vec![make(0, 4), make(1, 9)], vec![(Founder::Colonist, 4), (Founder::Colonist, 9)])
}

/// Each colonist's drawn (model, tone row) in `fauna`, keyed by where it stands (mm), so a
/// load that renumbered the colonists would show.
fn looks_by_place(fauna: &cubarium_voxel_fauna::Fauna) -> BTreeMap<(i64, i64), (usize, u32)> {
    let lib = crate::voxel::model::ModelLibrary::default();
    let mut list = Vec::new();
    fine_animals(fauna.view(), Some(&lib), &mut list);
    let list: Vec<FineAnimal> = list.into_iter().filter(|a| a.founder == Founder::Colonist).collect();
    let (mut rigged, species) = two_bodies();
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let models = drawn(&mut rigged, &species, &list, &look);
    let rows = fine_tints(&rigged, &list, None);
    let view = fauna.view();
    view.animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).map(|a| {
        let place = ((a.pose.x * 1000.0).round() as i64, (a.pose.z * 1000.0).round() as i64);
        let model = models.get(&a.id).unwrap_or_else(|| panic!("colonist {} is drawn fine", a.id)).0;
        (place, (model, *rows.get(&a.id).unwrap_or_else(|| panic!("colonist {}: a tone row", a.id))))
    }).collect()
}

/// The pick is the colonist's own across a save and load: every colonist of a world saved
/// through the fauna codec and read back draws the same body in the same tone, and keeps its id.
#[test]
fn a_colonist_keeps_its_body_and_tone_across_a_save_and_load() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Placed, Spot};
    use cubarium_voxel_flora::{Flora, FloraConfig, Site};
    let mut world = World::empty(Config { width: 24, height: 8, depth: 24, voxel_m: VOXEL_M, ..Config::default() });
    for x in 0..24 {
        for z in 0..24 {
            world.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for k in 0..16u32 {
        let site = Site { x: 2 + (k % 4) * 5, y: 1, z: 2 + (k / 4) * 5 };
        match fauna.place_body(&world, &flora, Founder::Colonist, Spot::Face(site), BodySpec::default()).unwrap() {
            Placed::Body { id, .. } => ids.push(id),
            other => panic!("fixture: a colonist at {site:?}, not {other:?}"),
        }
    }
    let before = looks_by_place(&fauna);
    assert_eq!(before.len(), 16, "fixture: sixteen colonists at sixteen places");
    assert!(before.values().map(|l| l.0).collect::<BTreeSet<_>>().len() == 2, "fixture: both bodies among them");
    assert!(before.values().map(|l| l.1).collect::<BTreeSet<_>>().len() >= 2, "fixture: more than one tone among them");

    let loaded = Fauna::load_in_world(&fauna.save(), &world).expect("the fauna layer reads back");
    let after = looks_by_place(&loaded);
    assert_eq!(after, before, "each colonist draws the same body and tone after the load");
    let kept: BTreeSet<u64> = loaded.view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).map(|a| a.id).collect();
    assert_eq!(kept, ids.into_iter().collect(), "the colonists keep their ids");
}

/// The pick spreads: over 500 ids both bodies are drawn, neither far more than the other, and
/// each body is drawn in all five tones (and in no more rows than five).
#[test]
fn the_stand_in_spreads_ids_over_both_bodies_and_all_five_tones() {
    let (mut rigged, species) = two_bodies();
    let animals = colonists(1..=500);
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let models = drawn(&mut rigged, &species, &animals, &look);
    let rows = fine_tints(&rigged, &animals, None);
    assert_eq!(models.len(), 500, "every colonist drawn fine");
    for model in [4usize, 9] {
        let mine: Vec<u64> = models.iter().filter(|(_, v)| v.0 == model).map(|(&id, _)| id).collect();
        assert!((175..=325).contains(&mine.len()), "model {model}: {} of 500 (a fair split is 250)", mine.len());
        let tones: BTreeSet<u32> = mine.iter().map(|id| rows[id]).collect();
        assert_eq!(tones.len(), 5, "model {model}: drawn in every tone, no other row: {tones:?}");
    }
}
