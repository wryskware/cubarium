//! FILL-VERDICT-INDEP: independent tests that a hand-placed (authored) animal never makes
//! "Fill around" refuse, written from the Map Editor checkpoint 3 plan
//! (`design/map-editor-plan-2026-10-24.md`, check tiers: food and acceptance findings are
//! Expectations) and contract (`design/handoffs/map-editor-3-contract-2026-10-24.md` §4:
//! authored entries are kept, never dropped), not from the fix's code.
//!
//! Everything goes through the session's public map verbs (`install_editor`,
//! `map_add_water`, `map_edit` ops `life_place` / `life_den`, `map_populate`, `map_checks`,
//! `map_state`, `map_life_pick`). The acceptance verdict is the real one (`Session::accept`
//! stays `None`): the fixtures only use situations whose verdict follows from meaning, not
//! from a tuned number. The pack predator (Veilhound) eats only the bodies it hunts, so with
//! no prey anywhere on the map (every other animal count 0) its component holds no food;
//! a lineage asked for 0 founders and holding none has nothing to judge.
//! Every animal count is given explicitly, so no scaled default founder count decides a case.

use std::time::{Duration, Instant};

use super::*;
use crate::Reply;
use cubarium_voxel::{Landform, Recipe};
use cubarium_voxel_sim::found::intent::PopulationIntent;

// ---- harness ---------------------------------------------------------------------------

fn session() -> Session {
    let s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    assert!(s.accept.is_none(), "these tests judge with the real acceptance verdict");
    s
}

/// A ticket's reply, waited for at most 120 s.
fn wait(s: &Session, ticket: u64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Pending => {
                assert!(Instant::now() < deadline, "ticket {ticket}: no reply in 120 s");
                std::thread::sleep(Duration::from_millis(2));
            }
            other => panic!("ticket {ticket}: {other:?}"),
        }
    }
}

fn edit(s: &Session, cmd: Value) -> Result<Value, String> {
    wait(s, s.map_edit(&cmd))
}

fn intent_of(s: &Session) -> PopulationIntent {
    lock(&s.editor).life.intent.clone()
}

/// Every animal lineage asked for 0 founders, then `extra` on top (an explicit request,
/// never the map's scaled default counts).
fn counts(extra: &[(Founder, usize)]) -> Value {
    let mut c: serde_json::Map<String, Value> = Founder::ALL.iter().map(|f| (f.name().to_string(), json!(0))).collect();
    for (f, n) in extra {
        c.insert(f.name().to_string(), json!(n));
    }
    Value::Object(c)
}

/// The pack lineage's territory set to 3 m, an explicit test setting so a short ring has
/// room for a designated den.
fn small_territories() -> toml::Table {
    let mut pack = toml::Table::new();
    pack.insert("territory_radius_m".into(), toml::Value::Float(3.0));
    let mut lineage = toml::Table::new();
    lineage.insert("pack".into(), toml::Value::Table(pack));
    let mut founders = toml::Table::new();
    founders.insert(Founder::Chorister.name().into(), toml::Value::Table(lineage));
    let mut fauna = toml::Table::new();
    fauna.insert("founders".into(), toml::Value::Table(founders));
    fauna
}

/// The founding verdict asked to see food for 10⁹ founder-hours of upkeep per founder
/// (`fauna.founding.accept_founder_hours`), an explicit test setting no stock on a small
/// ring can cover: every component holding any founder of a lineage fails that lineage's
/// food check, wherever the founder stands, so no tuned food amount decides a case.
fn hungry() -> toml::Table {
    let mut founding = toml::Table::new();
    founding.insert("accept_founder_hours".into(), toml::Value::Float(1e9));
    let mut fauna = toml::Table::new();
    fauna.insert("founding".into(), toml::Value::Table(founding));
    fauna
}

/// A refused operation's error, whether it came back as an error or as a value holding one.
fn refusal(got: Result<Value, String>) -> String {
    match got {
        Err(e) => e,
        Ok(v) => v["error"].as_str().map(str::to_string).unwrap_or_else(|| panic!("expected a refusal, got {v}")),
    }
}

/// A flat staged ring, `w × 24 × d`, 0.25 m voxels, its water added through the verb.
fn watered(w: u32, d: u32, fauna: toml::Table) -> Session {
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
    let world = World::dry(cfg).unwrap();
    let config = world.config().clone();
    let exec = SimParams { world: config.clone(), fauna, threads: 1, ..SimParams::default() };
    let params = exec.resolve_sets(&[]).expect("the test's parameter set resolves");
    let (flora, fauna) = LayerConfig::new(&params, config.voxel_m).layers();
    let s = session();
    wait(&s, s.install_editor(Prepared { world, flora, fauna, label: "fill-verdict".into(), exec })).expect("ring installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water");
    s
}

/// Tries `op` (a `life_place` or `life_den` built for a face) on a few mid-ring dry faces;
/// the face and reply of the first one the editor accepts.
fn on_some_face(s: &Session, what: &str, op: impl Fn([u32; 3]) -> Value) -> ([u32; 3], Value) {
    let snap = take_snapshot(&s.to_sim).expect("an editor snapshot");
    let view = snap.world.view();
    let (w, d) = (snap.world.config().width, snap.world.config().depth);
    let mut last = String::new();
    for z in [d / 2, d / 3, 2 * d / 3] {
        for x in [w / 2, w / 2 - 4, w / 2 + 4, w / 4, 3 * w / 4] {
            let Some(y) = view.surface_y(i64::from(x), z) else { continue };
            match edit(s, op([x, y, z])) {
                Ok(got) => return ([x, y, z], got),
                Err(e) => last = e,
            }
        }
    }
    panic!("fixture: no face took the {what} (last refusal: {last})");
}

/// Hand-places one adult `founder` animal; its editor id.
fn place_animal(s: &Session, founder: Founder) -> u64 {
    let (_, got) = on_some_face(s, founder.name(), |face| {
        json!({"op": "life_place", "kind": "animal", "code": founder.name(), "at": {"face": face}, "stage": "adult"})
    });
    got["id"].as_u64().unwrap_or_else(|| panic!("life_place replies the editor id: {got}"))
}

fn rows(s: &Session) -> Vec<Value> {
    s.map_checks()["rows"].as_array().cloned().unwrap_or_default()
}

/// A row's (check, subject editor id), how a finding is told apart from the others.
fn key(r: &Value) -> (String, Option<u64>) {
    (r["check"].as_str().unwrap_or_default().to_string(), r["subject"]["editor_id"].as_u64())
}

/// The rows about any of `ids` that were not there in `before` (the findings the operation
/// between them added; route rows from the placement itself are not among them).
fn new_rows_about(s: &Session, before: &[Value], ids: &[u64]) -> Vec<Value> {
    let had: Vec<_> = before.iter().map(key).collect();
    rows(s)
        .into_iter()
        .filter(|r| r["subject"]["editor_id"].as_u64().is_some_and(|id| ids.contains(&id)))
        .filter(|r| !had.contains(&key(r)))
        .collect()
}

fn errors(s: &Session) -> Vec<Value> {
    rows(s).into_iter().filter(|r| r["group"] == "errors").collect()
}

fn entries(s: &Session) -> u64 {
    let e = &s.map_state()["life"]["entries"];
    ["animals", "plants", "cover", "dens", "extras"].iter().map(|k| e[*k].as_u64().unwrap_or(0)).sum()
}

/// A watered 96 × 24 ring with one Veilhound den designated by hand (its pack founded at
/// once): the session, the den's face, its id and its members' ids.
fn with_designated_den() -> (Session, [u32; 3], u64, Vec<u64>) {
    let s = watered(96, 24, small_territories());
    let (face, got) = on_some_face(&s, "Veilhound den", |face| json!({"op": "life_den", "code": Founder::Chorister.name(), "face": face}));
    let den = got["den"]["id"].as_u64().unwrap_or_else(|| panic!("life_den replies the den's id: {got}"));
    let members: Vec<u64> = got["members"].as_array().map(|m| m.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    assert!(!members.is_empty(), "designating a den founds its pack: {got}");
    (s, face, den, members)
}

// ---- requirement 1: authored-only failures are expectations ----------------------------

/// Requirement 1, the reported bug in small: a designated Veilhound den (its pack founded by
/// hand) on a map with no prey at all (every animal count 0), so the pack's component holds
/// no food and only authored bodies stand in it. Fill around succeeds: the den keeps its id
/// and face and its members their ids and pack, automatic life is added around them, the
/// food failure is reported in Expectations rows about those entries using the lineage's
/// display name, no row anywhere uses its old code identifier, and no Errors row is left.
///
/// No pointless retry: with 3 tries allowed, the committed placement seed is the one a
/// single-try Fill on an identical map commits, so the first try was kept (retrying cannot
/// move an authored body; a retry would commit a later seed or refuse).
#[test]
fn fill_around_a_foodless_designated_den_fills_and_reports_expectations() {
    let vh = Founder::Chorister;
    let (s, face, den, members) = with_designated_den();
    let authored: Vec<u64> = std::iter::once(den).chain(members.iter().copied()).collect();
    let (before_rows, before) = (rows(&s), entries(&s));

    let got = wait(&s, s.map_populate(&json!({"fill": true, "counts": counts(&[]), "tries": 3})))
        .unwrap_or_else(|e| panic!("a foodless designated pack must not refuse Fill around: {e}"));
    assert_eq!(got["ok"], true, "{got}");

    let intent = intent_of(&s);
    assert!(intent.dens.iter().any(|d| d.id == den && d.face == face), "the den keeps its id and face: {:?}", intent.dens);
    for m in &members {
        assert!(intent.animals.iter().any(|a| a.id == *m && a.pack == Some(den)), "member {m} is kept in its pack");
    }
    let world = take_snapshot(&s.to_sim).expect("an editor snapshot");
    let bodies: Vec<u64> = world.fauna.view().animals.iter().filter(|a| a.founder == Some(vh)).map(|a| a.id).collect();
    for m in &members {
        assert!(
            bodies.iter().any(|b| s.map_life_pick(&json!({"animal": b}))["id"].as_u64() == Some(*m)),
            "member {m} has its body in the world: {bodies:?}"
        );
    }
    assert!(entries(&s) > before, "Fill around added automatic life around the hand entries ({before} -> {}): {got}", entries(&s));

    let found = new_rows_about(&s, &before_rows, &authored);
    assert!(!found.is_empty(), "the pack's food failure is reported about its entries {authored:?}: {:?}", rows(&s));
    for r in &found {
        assert_eq!(r["group"], "expectations", "a hand entry's food finding is an expectation: {r}");
        assert!(r["message"].as_str().unwrap_or_default().contains("Veilhound"), "the row uses the display name: {r}");
    }
    for r in rows(&s) {
        assert!(!r["message"].as_str().unwrap_or_default().to_lowercase().contains(vh.name()), "no row uses the old code identifier: {r}");
    }
    assert!(errors(&s).is_empty(), "no error row after a successful Fill around: {:?}", errors(&s));

    let seed3 = intent.source.as_ref().map(|src| src.placement_seed);
    let (s1, ..) = with_designated_den();
    wait(&s1, s1.map_populate(&json!({"fill": true, "counts": counts(&[]), "tries": 1})))
        .unwrap_or_else(|e| panic!("a single try suffices for a foodless designated pack: {e}"));
    let seed1 = intent_of(&s1).source.as_ref().map(|src| src.placement_seed);
    assert!(seed1.is_some(), "Populate records its placement seed");
    assert_eq!(seed3, seed1, "with 3 tries allowed, Fill around commits its first try's placement (no retry)");
}

// ---- requirement 2: automatic failures still refuse ------------------------------------

/// Requirement 2, shortage beside an authored failure: the designated den plus one more
/// pack asked for (2 in all) on the prey-less ring. The asked-for automatic pack cannot be
/// founded, which is the fill's own failure even though the lineage also has an authored
/// expectation: the fill is refused after every try (one Errors row per try), and the
/// map's own entries are untouched (the den and its members keep their ids).
#[test]
fn fill_around_is_refused_when_an_asked_for_pack_cannot_be_founded_beside_a_designated_one() {
    let (s, _, den, members) = with_designated_den();
    let before = intent_of(&s);
    let err = refusal(wait(&s, s.map_populate(&json!({"fill": true, "counts": counts(&[(Founder::Chorister, 2)]), "tries": 2}))));
    assert!(err.starts_with("map_populate_refused"), "refused by the verdict, not for another reason: {err}");
    let errs = errors(&s);
    assert_eq!(errs.len(), 2, "each of the 2 tries was tried and refused: {errs:?}");
    let after = intent_of(&s);
    assert!(after.dens.iter().any(|d| d.id == den), "a refused fill keeps the den {den}");
    assert!(members.iter().all(|m| after.animals.iter().any(|a| a.id == *m)), "a refused fill keeps the members");
    assert_eq!((after.dens.len(), after.animals.len()), (before.dens.len(), before.animals.len()), "a refused fill commits nothing");
}

// ---- requirement 2 (alone) and 3: no authored entries judge everything -----------------

/// Requirements 2 and 3 with no authored entries: one automatic Veilhound pack alone on a
/// prey-less ring is refused after every try both by plain Populate and by Fill around.
#[test]
fn populate_without_authored_entries_still_refuses_a_foodless_automatic_pack() {
    for fill in [false, true] {
        let s = watered(96, 24, small_territories());
        let err = refusal(wait(&s, s.map_populate(&json!({"fill": fill, "counts": counts(&[(Founder::Chorister, 1)]), "tries": 2}))));
        eprintln!("fill {fill} refusal: {err}");
        assert!(err.starts_with("map_populate_refused"), "fill {fill}: {err}");
        // The refusal text reaches the editor's status line: the pack predator by its display name.
        assert!(!err.contains(Founder::Chorister.name()) && err.contains("Veilhound"), "fill {fill}: {err}");
        assert_eq!(errors(&s).len(), 2, "fill {fill}: both tries refused: {:?}", errors(&s));
        assert!(!intent_of(&s).has_entries(), "fill {fill}: nothing is committed");
    }
}

/// Under the [`hungry`] verdict, a lone hand-placed `founder` with every animal count 0 is an
/// expectation: Fill around succeeds, keeps the entry, adds automatic life, and the new row
/// about that entry is in Expectations and names the lineage.
fn alone_is_an_expectation(founder: Founder) {
    let s = watered(48, 12, hungry());
    let id = place_animal(&s, founder);
    let (before_rows, before) = (rows(&s), entries(&s));
    let got = wait(&s, s.map_populate(&json!({"fill": true, "counts": counts(&[]), "tries": 2})))
        .unwrap_or_else(|e| panic!("{founder:?}: a lone hand-placed animal must not refuse Fill around: {e}"));
    assert_eq!(got["ok"], true, "{founder:?}: a lone hand-placed animal must not refuse Fill around: {got}");
    assert!(intent_of(&s).animals.iter().any(|a| a.id == id), "{founder:?}: the hand entry {id} is kept");
    assert!(entries(&s) > before, "{founder:?}: Fill around added automatic life ({before} -> {}): {got}", entries(&s));
    let found = new_rows_about(&s, &before_rows, &[id]);
    assert!(!found.is_empty(), "{founder:?}: the food failure is reported about entry {id}: {:?}", rows(&s));
    for r in &found {
        assert_eq!(r["group"], "expectations", "{founder:?}: {r}");
        assert!(r["message"].as_str().unwrap_or_default().to_lowercase().contains(founder.name()), "{founder:?}: names the lineage: {r}");
    }
    assert!(errors(&s).is_empty(), "{founder:?}: {:?}", errors(&s));
}

/// Requirement 1 for the reported bug's own lineage (a hand-placed lanternjaw whose component
/// fails its food check), and for the browser, the lineage the mixed case below uses.
#[test]
fn a_lone_hand_placed_animal_failing_its_food_check_is_an_expectation() {
    alone_is_an_expectation(Founder::Lanternjaw);
    alone_is_an_expectation(Founder::Browser);
}

/// Requirement 2 beside an authored failure in the same lineage, under the [`hungry`]
/// verdict: a hand-placed browser plus automatic browsers asked for (3 in all). The automatic
/// ones cannot be founded where no food covers them, which is the fill's own failure even
/// though the lineage's authored body would only be an expectation: Fill around is refused
/// (after its tries, by the verdict or as a refused terrain), keeping the hand entry and
/// committing nothing. The same map with the browser alone fills (previous test), so the
/// refusal comes from the automatic request, not the hand entry.
///
/// Not the shared-failing-component case: under any setting that makes a component fail
/// for every founder, the seeder places no automatic founder there either, so a session
/// fixture cannot put automatic and authored bodies on one failing component without a
/// tuned food amount.
#[test]
fn fill_around_is_refused_when_asked_for_founders_of_a_hand_placed_lineage_cannot_be_founded() {
    let b = Founder::Browser;
    let s = watered(48, 12, hungry());
    let id = place_animal(&s, b);
    let before = intent_of(&s);
    let err = refusal(wait(&s, s.map_populate(&json!({"fill": true, "counts": counts(&[(b, 3)]), "tries": 2}))));
    assert!(
        err.starts_with("map_populate_refused") || err.starts_with("map_populate_rejected"),
        "refused by the verdict, not for another reason: {err}"
    );
    assert!(!errors(&s).is_empty(), "the refusal is an Errors row: {:?}", rows(&s));
    let after = intent_of(&s);
    assert!(after.animals.iter().any(|a| a.id == id), "a refused fill keeps the hand entry {id}");
    assert_eq!(after.animals.len(), before.animals.len(), "a refused fill commits nothing");
}
