//! MAP-3-INDEP: independent tests for Map Editor checkpoint 3, written from
//! `design/map-editor-plan-2026-10-24.md` §4, §7 and §11 checkpoint 3, and the contract
//! `design/handoffs/map-editor-3-contract-2026-10-24.md` §1, §2.2, §3, §4.2–4.3 and §7, not
//! from the code (written while MAP-SCULPT, MAP-HAND and MAP-UI-3 were still building).
//!
//! Everything goes through the session's map verbs (`map_edit` ops `sculpt`, `undo`, `redo`,
//! `life_place`, `life_den`; `map_populate`, `map_state`, `map_checks`, `map_save`,
//! `map_load`). The editor world is read with the snapshot the verbs themselves use, and the
//! intent and refusals through `Editor.life`, as checkpoint 2's independent tests do.
//! Populate's acceptance verdict is overridden (`Session::accept`, test-only) so no tuned
//! ecology number decides whether it founds.
//!
//! **No tuned default is pinned.** Every brush step passes its own `radius`, `strength`,
//! `falloff` and `dt_s`. The amounts are whole and exact in binary: a flat step of
//! `strength · dt_s = 32 cells/s · 0.0625 s = 2` cells, or `16 · 0.0625 = 1` cell. One
//! assumption: `map_sculpt.max_dt_s` is at least 0.0625 s (a little over the loop's 50 ms
//! period; a cap below that would throttle every normal step). The session's `SculptConfig`
//! is not reachable from the seam base's types, so the test cannot set it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::Reply;
use cubarium_voxel::{CellEdit, Landform, Material, Recipe, Topology};
use cubarium_voxel_flora::Site;
use cubarium_voxel_sim::found::intent::Entry;

// ---- fixtures -------------------------------------------------------------------------

struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map3-indep-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn session() -> Session {
    Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() })
}

/// A ticket's reply, waited for at most 90 s.
fn wait(s: &Session, ticket: u64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Pending => {
                assert!(Instant::now() < deadline, "ticket {ticket}: no reply in 90 s");
                std::thread::sleep(Duration::from_millis(2));
            }
            other => panic!("ticket {ticket}: {other:?}"),
        }
    }
}

fn edit(s: &Session, cmd: Value) -> Result<Value, String> {
    wait(s, s.map_edit(&cmd))
}

/// Waits (at most 60 s) until `done` holds.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 60 s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn snap(s: &Session) -> EditorSnapshot {
    take_snapshot(&s.to_sim).expect("an editor snapshot")
}

fn materials(w: &World) -> Vec<Material> {
    w.view().material.to_vec()
}

fn revisions(s: &Session) -> Value {
    s.map_state()["revisions"].clone()
}

fn rev(s: &Session, key: &str) -> u64 {
    revisions(s)[key].as_u64().unwrap_or_else(|| panic!("map_state().revisions.{key}: {}", revisions(s)))
}

fn intent_of(s: &Session) -> PopulationIntent {
    lock(&s.editor).life.intent.clone()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The run parameters and layers for `config`, with an optional `fauna` table over the
/// defaults (an explicit test setting, never a tuned value).
fn prepared(world: World, label: &str, fauna: toml::Table) -> Prepared {
    let config = world.config().clone();
    let exec = SimParams { world: config.clone(), fauna, threads: 1, ..SimParams::default() };
    let params = exec.resolve_sets(&[]).expect("the test's parameter set resolves");
    let (flora, fauna) = LayerConfig::new(&params, config.voxel_m).layers();
    Prepared { world, flora, fauna, label: label.into(), exec }
}

/// A flat staged world (as the founding stages build terrain), `w × 24 × d`, 0.25 m voxels.
fn staged(w: u32, d: u32, fauna: toml::Table) -> Prepared {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut cfg = cubarium_voxel::Config {
        width: w,
        height: 24,
        depth: d,
        voxel_m: 0.25,
        seed: 6,
        landform: Landform::Staged(recipe),
        ..cubarium_voxel::Config::default()
    };
    cfg.climate.opening_min_s = 1.0;
    prepared(World::dry(cfg).unwrap(), "staged", fauna)
}

/// A brush step: one `sculpt` message, its stroke ended on this step.
fn sculpt(kind: &str, stroke: i64, samples: Value, radius: u32, cells: f64) -> Value {
    const DT_S: f64 = 0.0625;
    json!({"op": "sculpt", "kind": kind, "stroke": stroke, "samples": samples, "radius": radius,
           "strength": cells / DT_S, "falloff": "flat", "dt_s": DT_S, "end": true})
}

// ---- 1. a brush across both torus seams and the corner --------------------------------

const TW: u32 = 12;
const TD: u32 = 10;

/// A 12 × 16 × 10 torus, 0.2 m voxels, flat ground: Bedrock y 0, Rock y 1–2, Soil y 3 (top).
/// Width and depth differ, so a wrap that swaps the two axes is caught.
fn torus() -> Prepared {
    let config = cubarium_voxel::Config {
        width: TW,
        height: 16,
        depth: TD,
        voxel_m: 0.2,
        topology: Topology::Torus,
        initial_aquifer_head_m: 0.5,
        closed_water_budget: true,
        ..Default::default()
    };
    prepared(map::flat_blank(config, Some(0.8)).unwrap(), "torus", toml::Table::new())
}

/// The squared wrapped distance from column (0, 0) on the torus, worked by hand: the shorter
/// way round each axis.
fn d2_from_corner(x: u32, z: u32) -> u32 {
    let dx = x.min(TW - x);
    let dz = z.min(TD - z);
    dx * dx + dz * dz
}

/// Plan §11 / contract §1.1–1.2: a raise centred on the torus's corner column (0, 0) with
/// radius 3 crosses both seams and the corner. Its footprint is the wrapped closed disc
/// `dx² + dz² ≤ 9` (flat falloff: `w = 1` for `d ≤ r`), each column once: every footprint
/// column rises by exactly the step's whole amount (2 cells, `32 · 0.0625`), soil copied from
/// the soil top, and nothing outside moves. A second stroke whose three samples are the same
/// column written three ways (`[0, 0]`, `[12, −10]`, `[−12, 10]`) folds to that one column and
/// raises the same disc by 2 again, not 6. Undo and redo of that stroke land exactly on the
/// grids before and after it.
#[test]
fn a_brush_across_both_torus_seams_and_the_corner_raises_each_column_once() {
    const R: u32 = 3;
    let s = session();
    wait(&s, s.install_editor(torus())).expect("torus installed");
    let before = materials(&snap(&s).world);
    let cfg = snap(&s).world.config().clone();
    let at = |x: u32, y: u32, z: u32| cfg.index(i64::from(x), y, z);
    let footprint: Vec<(u32, u32)> =
        (0..TD).flat_map(|z| (0..TW).map(move |x| (x, z))).filter(|&(x, z)| d2_from_corner(x, z) <= R * R).collect();
    assert_eq!(footprint.len(), 29, "fixture: the closed radius-3 disc has 29 integer points");
    // The disc reaches both seams: columns 9..=11 and 0..=3 in x, 7..=9 and 0..=3 in z.
    assert!(footprint.contains(&(TW - 3, 0)) && footprint.contains(&(0, TD - 3)) && footprint.contains(&(TW - 2, TD - 2)));

    // The whole grid we expect when every footprint column's top is `top`: Soil from y 4 up.
    let raised_to = |top: u32| {
        let mut want = before.clone();
        for &(x, z) in &footprint {
            for y in 4..=top {
                want[at(x, y, z)] = Material::Soil;
            }
        }
        want
    };
    let check = |got: &[Material], want: &[Material], what: &str| {
        let wrong: Vec<String> = (0..TD)
            .flat_map(|z| (0..TW).map(move |x| (x, z)))
            .filter(|&(x, z)| (0..16).any(|y| got[at(x, y, z)] != want[at(x, y, z)]))
            .map(|(x, z)| {
                let top = (0..16).rev().find(|&y| got[at(x, y, z)] != Material::Air);
                format!("({x},{z}) d²={} top {top:?}", d2_from_corner(x, z))
            })
            .collect();
        assert!(wrong.is_empty(), "{what}: these columns differ from the hand-worked grid: {wrong:?}");
    };

    let t0 = rev(&s, "t");
    let got = edit(&s, sculpt("raise", 1, json!([[0, 3, 0]]), R, 2.0)).expect("a raise on the corner");
    let after1 = materials(&snap(&s).world);
    check(&after1, &raised_to(5), "one sample on the corner");
    assert_eq!(got["changed"]["columns"].as_u64(), Some(29), "the reply counts each column once: {got}");
    assert_eq!(got["changed"]["cells"].as_u64(), Some(58), "2 cells in each of 29 columns: {got}");
    assert_eq!(rev(&s, "t"), t0 + 1, "one step that changed cells moves t by one");

    // The same column three times over: one footprint, each column once.
    let got = edit(&s, sculpt("raise", 2, json!([[0, 5, 0], [TW, 5, -(TD as i64)], [-(TW as i64), 5, TD]]), R, 2.0))
        .expect("a raise whose samples all fold to the corner");
    let after2 = materials(&snap(&s).world);
    check(&after2, &raised_to(7), "three samples of one column");
    assert_eq!(got["changed"]["columns"].as_u64(), Some(29), "{got}");
    assert_eq!(got["changed"]["cells"].as_u64(), Some(58), "{got}");

    edit(&s, json!({"op": "undo"})).expect("undo the second stroke");
    check(&materials(&snap(&s).world), &after1, "undo of the second stroke");
    edit(&s, json!({"op": "redo"})).expect("redo it");
    check(&materials(&snap(&s).world), &after2, "redo of the second stroke");
}

// ---- 2 and 3. life on brushed cells, and undo -----------------------------------------

/// An 8 × 20 × 5 ring, 0.2 m voxels: Bedrock y 0, Rock y 1–6, Soil y 7 (the ground's top),
/// and a two-cell soil slab floating over column (4, 2) at y 10–11, so that column's top is
/// y 11 and under it is a low open cave whose floor is the ground at y 7.
fn slab() -> Prepared {
    let config = cubarium_voxel::Config {
        width: 8,
        height: 20,
        depth: 5,
        voxel_m: 0.2,
        initial_aquifer_head_m: 0.5,
        closed_water_budget: true,
        ..Default::default()
    };
    let mut world = map::flat_blank(config, Some(1.6)).unwrap();
    world.apply_batch(&[
        CellEdit { x: 4, y: 10, z: 2, material: Material::Soil },
        CellEdit { x: 4, y: 11, z: 2, material: Material::Soil },
    ]);
    prepared(world, "slab", toml::Table::new())
}

/// Plant faces in `slab()`: on the slab (the brushed column's top), on the cave floor under
/// the slab (same column), on the ground beside it, and far off.
const ON_SLAB: [u32; 3] = [4, 11, 2];
const IN_CAVE: [u32; 3] = [4, 7, 2];
const BESIDE: [u32; 3] = [5, 7, 2];
const FAR: [u32; 3] = [1, 7, 2];

struct Placed4 {
    s: Session,
    /// Editor IDs, in the order of the faces above.
    ids: [u64; 4],
}

/// `slab()` with water added and four velvetpad seedlings placed by hand (`life_place`).
fn slab_with_plants() -> Placed4 {
    let s = session();
    wait(&s, s.install_editor(slab())).expect("slab installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");
    let mut ids = [0; 4];
    for (k, face) in [ON_SLAB, IN_CAVE, BESIDE, FAR].into_iter().enumerate() {
        let got = edit(
            &s,
            json!({"op": "life_place", "kind": "plant", "code": "velvetpad", "at": {"face": face}, "stage": "seedling"}),
        )
        .unwrap_or_else(|e| panic!("fixture: a velvetpad seedling on {face:?} (the plant check accepts this face): {e}"));
        ids[k] = got["id"].as_u64().unwrap_or_else(|| panic!("life_place replies the editor id: {got}"));
    }
    Placed4 { s, ids }
}

/// The stands standing on `face`, as `(id, species, stage, wood)`.
fn stands_on(w: &EditorSnapshot, [x, y, z]: [u32; 3]) -> Vec<String> {
    let site = Site { x, y, z };
    w.flora.view().stands.iter().filter(|st| st.site == site).map(|st| format!("{} {:?} {:?} {}", st.id, st.species, st.stage, st.wood)).collect()
}

/// Plan §4 (Wrysk's call 4) / contract §2.3: a one-cell raise of column (4, 2) changes only
/// cell (4, 12, 2), inside the slab plant's `y ..= y + 1`. That plant is removed from the
/// world and the intent, and listed in the reply and as a `removed_by_edit` row, and `p` moves.
/// The plant in the cave under the slab (same column, cells unchanged), the one beside it and
/// the far one keep their stands and entries exactly.
#[test]
fn a_terrain_edit_removes_the_life_on_its_cells_and_lists_it_and_spares_the_cave_under_it() {
    let Placed4 { s, ids } = slab_with_plants();
    let [on_slab, in_cave, beside, far] = ids;
    let before = snap(&s);
    let kept_before: Vec<Vec<String>> = [IN_CAVE, BESIDE, FAR].iter().map(|f| stands_on(&before, *f)).collect();
    assert!(kept_before.iter().all(|v| v.len() == 1) && stands_on(&before, ON_SLAB).len() == 1, "fixture: one stand on each face");
    let intent_before = intent_of(&s);
    let p0 = rev(&s, "p");

    let got = edit(&s, sculpt("raise", 1, json!([[4, 11, 2]]), 0, 1.0)).expect("a one-cell raise of the slab column");
    let after = snap(&s);
    assert_eq!(after.world.view().surface_y(4, 2), Some(12), "fixture: the column rose by one cell");
    assert_eq!(after.world.view().material_at(4, 7, 2), Material::Soil, "fixture: the cave floor is unchanged");
    assert_eq!(after.world.view().material_at(4, 8, 2), Material::Air, "fixture: the cave is still open");

    let removed = got["removed"].as_array().unwrap_or_else(|| panic!("the reply lists what it removed: {got}"));
    let removed_ids: Vec<u64> = removed.iter().filter_map(|r| r["id"].as_u64()).collect();
    assert_eq!(removed_ids, vec![on_slab], "exactly the slab plant is removed, by its editor id: {got}");
    assert_eq!(removed[0]["kind"], "plant", "{got}");
    assert_eq!(removed[0]["code"], "velvetpad", "{got}");
    assert!(stands_on(&after, ON_SLAB).is_empty(), "no stand is left on the buried face");

    let intent = intent_of(&s);
    assert!(intent.get(on_slab).is_none(), "the removed plant's entry left the intent");
    for (id, face, was) in [(in_cave, IN_CAVE, &kept_before[0]), (beside, BESIDE, &kept_before[1]), (far, FAR, &kept_before[2])] {
        assert_eq!(intent.get(id), intent_before.get(id), "entry {id} on {face:?} is unchanged");
        assert_eq!(&stands_on(&after, face), was, "the stand on {face:?} is untouched");
    }
    assert!(rev(&s, "p") > p0, "life removed by a step moves p");

    let checks = s.map_checks();
    let rows = checks["rows"].as_array().expect("map_checks rows");
    assert!(
        rows.iter().any(|r| r["check"] == "removed_by_edit" && r["current"] == true),
        "a current removed_by_edit row lists the removal: {checks}"
    );
}

/// Plan §7 / contract §3.4 and §3.6: undo of a raise that removed a plant puts every cell's
/// material back exactly and the population intent back exactly (its content digest, which
/// ignores entry order, and the entry itself); redo gives the after state again, both grids
/// cell by cell and both intents by digest.
#[test]
fn undo_restores_the_materials_and_the_intent_exactly_and_redo_gives_the_after_state() {
    let Placed4 { s, ids } = slab_with_plants();
    let on_slab = ids[0];
    let m0 = materials(&snap(&s).world);
    let i0 = intent_of(&s);
    let entry0 = i0.get(on_slab).expect("fixture: the slab plant is an entry");

    edit(&s, sculpt("raise", 1, json!([[4, 11, 2]]), 0, 1.0)).expect("the raise");
    let m1 = materials(&snap(&s).world);
    let i1 = intent_of(&s);
    assert_ne!(m1, m0, "fixture: the raise changed the terrain");
    assert_ne!(intent::digest(&i1), intent::digest(&i0), "fixture: the raise changed the intent (it removed the slab plant)");

    let got = edit(&s, json!({"op": "undo"})).expect("undo");
    let diff = |a: &[Material], b: &[Material]| a.iter().zip(b).filter(|(x, y)| x != y).count();
    assert_eq!(diff(&materials(&snap(&s).world), &m0), 0, "undo puts every cell's material back: {got}");
    let iu = intent_of(&s);
    assert_eq!(iu.get(on_slab), Some(entry0.clone()), "the removed entry is back, field for field");
    assert_eq!(intent::digest(&iu), intent::digest(&i0), "the whole intent is back exactly: {got}");
    assert!(
        got["restored"].as_array().is_some_and(|r| r.iter().any(|id| id.as_u64() == Some(on_slab))),
        "the reply names the restored entry: {got}"
    );
    assert_eq!(stands_on(&snap(&s), ON_SLAB).len(), 1, "and it stands on its face again");

    edit(&s, json!({"op": "redo"})).expect("redo");
    assert_eq!(diff(&materials(&snap(&s).world), &m1), 0, "redo gives the raised terrain again");
    assert_eq!(intent::digest(&intent_of(&s)), intent::digest(&i1), "and the intent after the raise");
}

// ---- 4. Fill around a designated Veilhound den ----------------------------------------

/// The lineage's founding den spacing set to 6 m, an
/// explicit test setting so a 24 m ring has room for more than one den.
fn close_dens() -> toml::Table {
    let mut pack = toml::Table::new();
    pack.insert("found_den_spacing_m".into(), toml::Value::Float(6.0));
    let mut lineage = toml::Table::new();
    lineage.insert("social".into(), toml::Value::Table(pack));
    let mut founders = toml::Table::new();
    founders.insert(Founder::Chorister.name().into(), toml::Value::Table(lineage));
    let mut fauna = toml::Table::new();
    fauna.insert("founders".into(), toml::Value::Table(founders));
    fauna
}

struct Filled {
    den_id: u64,
    face: [u32; 3],
    members: Vec<u64>,
    intent: PopulationIntent,
    /// The world's packs of the Veilhound lineage, by den.
    packs: Vec<Site>,
}

/// A 96 × 24 × 24 staged ring with water, one Veilhound den designated by hand, then
/// Populate with Fill around asking for `want` packs of that lineage.
fn fill_around_den(want: usize) -> Filled {
    let vh = Founder::Chorister;
    let mut s = session();
    s.accept = Some(|_| true);
    wait(&s, s.install_editor(staged(96, 24, close_dens()))).expect("staged ring installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");

    // The first dry candidate face mid-ring, at least 6 m (24 columns) from where the
    // automatic founding puts its own dens on this map (x 20 and 91).
    let view_of = snap(&s);
    let view = view_of.world.view();
    let mut designated = None;
    'faces: for z in [8u32, 16, 12] {
        for x in [56u32, 52, 60] {
            let y = view.surface_y(i64::from(x), z).expect("a column with ground");
            match edit(&s, json!({"op": "life_den", "code": vh.name(), "face": [x, y, z]})) {
                Ok(got) => {
                    designated = Some(([x, y, z], got));
                    break 'faces;
                }
                Err(e) if e.starts_with("map_den") => continue,
                Err(e) => panic!("life_den on ({x}, {y}, {z}): {e}"),
            }
        }
    }
    let (face, got) = designated.expect("fixture: a Veilhound den can be designated on a dry face mid-ring");
    let den_id = got["den"]["id"].as_u64().unwrap_or_else(|| panic!("life_den replies the den's id: {got}"));
    assert_eq!(got["den"]["face"], json!(face), "the den is on the face asked for: {got}");
    let members: Vec<u64> = got["members"].as_array().map(|m| m.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    assert!(!members.is_empty(), "designating a den founds its pack at once (contract §10 default 4): {got}");

    let got = wait(&s, s.map_populate(&json!({"fill": true, "counts": {vh.name(): want}}))).expect("Populate, Fill around");
    assert_eq!(got["ok"], true, "{got}");
    let w = snap(&s);
    let packs = cubarium_voxel_fauna::social::groups(&w.fauna).groups.iter().filter_map(|g| w.fauna.den_of(g.label)).collect();
    Filled { den_id, face, members, intent: intent_of(&s), packs }
}

/// Plan §4 / §11, contract §4.1–4.2: Populate with Fill around keeps a designated Veilhound
/// den where it was, with its editor ID and its members, and founds only the packs still
/// wanted. Two arms on the same map: asking for 2 packs gives the designated one plus one
/// automatic one (so the map has room for an automatic den beside it), and asking for 1 gives
/// the designated one alone, not one more.
#[test]
fn fill_around_a_designated_den_keeps_its_place_and_adds_no_extra_pack() {
    let vh = Founder::Chorister;
    let site = |[x, y, z]: [u32; 3]| Site { x, y, z };
    for want in [2usize, 1] {
        let f = fill_around_den(want);
        let dens: Vec<_> = f.intent.dens.iter().filter(|d| d.lineage == vh.name()).collect();
        assert_eq!(dens.len(), want, "want {want}: the Veilhound has {want} dens in the intent: {dens:?}");
        let kept = dens.iter().find(|d| d.id == f.den_id).unwrap_or_else(|| panic!("want {want}: the designated den keeps its editor id {}: {dens:?}", f.den_id));
        assert_eq!(kept.face, f.face, "want {want}: the designated den keeps its place");
        for m in &f.members {
            assert!(
                f.intent.animals.iter().any(|a| a.id == *m && a.pack == Some(f.den_id)),
                "want {want}: member {m} keeps its editor id and its pack"
            );
        }
        assert_eq!(f.packs.len(), want, "want {want}: the world has {want} Veilhound packs: {:?}", f.packs);
        assert!(f.packs.contains(&site(f.face)), "want {want}: a pack's den is on the designated face: {:?}", f.packs);
        assert_eq!(f.intent.mode, Mode::Authored, "a Populate commit leaves the mode authored");
    }
}

// ---- 5. a refused authored entry survives save and load --------------------------------

/// Loads `dir` and waits for the automatic re-apply; the reason the re-apply gave `id`.
fn refused_after_load(s: &Session, dir: &Path, id: u64) -> String {
    wait(s, s.map_load(dir)).expect("the map loads");
    until("the intent is re-applied", || {
        let st = s.map_state();
        st["life"]["applied"] == true && st["state"] != "working"
    });
    let e = lock(&s.editor);
    assert!(e.life.intent.get(id).is_some(), "the refused entry {id} is in the intent after load");
    let r = e.life.refused.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("entry {id} is refused again: {:?}", e.life.refused));
    assert_eq!(r.kind, "animal");
    r.reason.clone()
}

/// Plan §4 / §11, contract §7.1–7.2: an authored animal entry the placement checks refuse
/// stays in the intent through a checkpoint 3 edit (a brush step elsewhere, which moves `t`
/// but installs nothing), is written back on save, and on each load is refused again with the
/// same reason and an error row naming it. Checkpoint 2's independent test covers a plant
/// through Populate alone; this one an animal, past a brush.
#[test]
fn a_refused_authored_entry_survives_edits_save_and_load_and_is_refused_again_with_its_reason() {
    let mut s = session();
    s.accept = Some(|_| true);
    wait(&s, s.install_editor(staged(32, 4, toml::Table::new()))).expect("ring installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");
    wait(&s, s.map_populate(&json!({}))).expect("Populate");
    let scratch = Scratch::new("refused");
    let first = scratch.0.join("first");
    wait(&s, s.map_save(&first, "first", b"")).expect("save");

    // Author one more animal in the map document: a copy of a lone animal standing on a
    // face, moved to the world's top row (open air over open air: nothing to stand on).
    let height = 24u32;
    let path = first.join("map.json");
    let mut doc = read_json(&path);
    let pop = &mut doc["population_intent"];
    let id = pop["next_id"].as_u64().unwrap();
    let mut animal = pop["animals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["pack"].is_null() && a["at"]["face"].is_array())
        .cloned()
        .expect("fixture: Populate placed a lone animal on a face");
    let face = animal["at"]["face"].clone();
    let (x, z) = (face[0].as_u64().unwrap() as u32, face[2].as_u64().unwrap() as u32);
    animal["id"] = json!(id);
    animal["at"] = json!({"face": [x, height - 1, z]});
    pop["animals"].as_array_mut().unwrap().push(animal.clone());
    pop["next_id"] = json!(id + 1);
    let typed = intent::parse(pop).expect("the edited intent parses");
    doc["population_digest"] = json!(intent::digest(&typed));
    std::fs::write(&path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

    let reason = refused_after_load(&s, &first, id);
    let row_names_it = |s: &Session| {
        let c = s.map_checks();
        c["rows"].as_array().unwrap().iter().any(|r| r["subject"]["editor_id"].as_u64() == Some(id) && r["group"] == "errors")
    };
    assert!(row_names_it(&s), "an error row names the refused entry: {}", s.map_checks());

    // A brush step half the ring away: t moves, nothing is installed.
    let bx = (x + 16) % 32;
    let by = snap(&s).world.view().surface_y(i64::from(bx), 1).unwrap();
    edit(&s, sculpt("raise", 1, json!([[bx, by, 1]]), 0, 1.0)).expect("a brush step elsewhere");
    assert!(intent_of(&s).get(id).is_some(), "a brush step does not drop a refused entry");

    let second = scratch.0.join("second");
    wait(&s, s.map_save(&second, "second", b"")).expect("save after the edit");
    let saved = read_json(&second.join("map.json"));
    let back = saved["population_intent"]["animals"].as_array().unwrap().iter().find(|a| a["id"] == id).cloned();
    assert_eq!(back, Some(animal), "the refused entry is written back as authored");

    let again = refused_after_load(&s, &second, id);
    assert_eq!(again, reason, "refused again with the same reason");
    assert!(row_names_it(&s), "and the error row is back: {}", s.map_checks());
    // The entry is the same typed entry the edit made.
    assert!(matches!(intent_of(&s).get(id), Some(Entry::Animal(_))));
}

// ---- Integration (parent, at the SCULPT + HAND merge) ----------------------------------

/// Contract §4.4: removed life keeps one `removed_by_edit` row per transaction, a brush
/// stroke's and a hand removal's alike; undoing a transaction drops its row only, and redo
/// brings it back.
#[test]
fn removed_rows_are_one_per_transaction_and_follow_undo_and_redo() {
    let Placed4 { s, ids } = slab_with_plants();
    let far = ids[3];
    let removed_rows = |s: &Session| -> usize {
        s.map_checks()["rows"].as_array().expect("map_checks rows").iter().filter(|r| r["check"] == "removed_by_edit").count()
    };
    assert_eq!(removed_rows(&s), 0, "fixture: nothing removed yet");
    edit(&s, sculpt("raise", 1, json!([[4, 11, 2]]), 0, 1.0)).expect("the raise removes the slab plant");
    assert_eq!(removed_rows(&s), 1, "the stroke's removal has its row");
    edit(&s, json!({"op": "life_remove", "id": far})).expect("a hand removal");
    assert_eq!(removed_rows(&s), 2, "a second transaction adds a row; it doesn't replace the stroke's");
    edit(&s, json!({"op": "undo"})).expect("undo the hand removal");
    assert_eq!(removed_rows(&s), 1, "undo drops the undone transaction's row only");
    edit(&s, json!({"op": "undo"})).expect("undo the stroke");
    assert_eq!(removed_rows(&s), 0, "and the stroke's row with the stroke");
    edit(&s, json!({"op": "redo"})).expect("redo the stroke");
    assert_eq!(removed_rows(&s), 1, "redo brings the stroke's row back");
}

// EDITOR-VANISH: hand life edits reach the renderer while the editor world is paused.
#[cfg(test)]
#[path = "map_vanish_tests.rs"]
mod vanish;

// BONDS-INT: moving an occupied Veilhound den in the editor.
#[cfg(test)]
#[path = "map_den_move_tests.rs"]
mod den_move;
