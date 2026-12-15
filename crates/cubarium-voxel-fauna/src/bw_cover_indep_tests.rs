//! **BW-COVER, independent checks** (Wrysk 2026-11-04, design/archive/direction-2026-12-08.md,
//! "Bellwings and
//! snails": "cover in thick foliage: larvae deep in a dense crown are harder for predators to
//! find, and larvae on a thin or stripped crown are easy to find").
//!
//! Written from the requirement, not from the implementer's checks:
//! - one mechanism at the find/take step: every larva eater (seedporter, tree-guard colony,
//!   browser) finds only `1 − cover` of a crown's larvae, cover = `cover_full · fullness^shape`
//!   (the knob rows' stated meaning), so a fuller crown loses fewer, all else equal;
//! - no cover at fullness 0 or `cover_full` 0; cover never makes an eater take more;
//! - every larva an eater removes is booked (taken + remaining = before);
//! - background loss is not a search: the same with cover on or off; vines carry no cover;
//! - a save keeps the crown read, and a save made before the field existed loads with none.
//!
//! Every cover knob is set here explicitly (`HIDE`, `SHAPE`); no default is pinned. The
//! crowns are real flora stands cropped by the insect take; a host the field has not yet
//! stepped reads fullness 0, which is the no-cover arm.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, VineSeed};

use crate::colony::{self, ColonyStart};
use crate::larva::{Cohort, LarvaHost};
use crate::{Fauna, FaunaConfig, Founder};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
/// Test cover on a full crown and its curve exponent: explicit, not the defaults.
const HIDE: f64 = 0.6;
const SHAPE: f64 = 1.5;
const WALL_X: i64 = 6;
const HOME_X: i64 = 16;
const HOST_X: i64 = 24;
const HATCHED: f64 = 40.0;
const EGGS: f64 = 30.0;

/// Cover as the knob rows define it, computed here by hand.
fn cover_by_hand(cover_full: f64, shape: f64, fullness: f64) -> f64 {
    cover_full * fullness.powf(shape)
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 40,
        height: 64,
        depth: 16,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            w.apply(WorldCommand::SetMaterial { x: WALL_X, y, z, material: Material::Rock });
        }
    }
    w
}

fn flora() -> Flora {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    for sp in Plant::ALL {
        c.species_mut(sp).defence_per_bite = 0.0;
    }
    Flora::new(c)
}

fn tree(flora: &mut Flora, world: &World, x: i64) -> (Site, u64) {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z: 8, species: Plant::Vaulttree, wood }), "fixture: seed");
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == 8).expect("the stand");
    assert!(crate::larva::stand_hosts(&fv, s), "fixture: a crowned vaulttree hosts larvae");
    (s.site, s.id)
}

/// Larvae that neither die, crowd, starve nor emerge, with the cover knobs given; a colony
/// whose only flow is its kill, at no handling time (`linear`) or the table's own.
fn config(cover_full: f64, shape: f64, linear: bool) -> FaunaConfig {
    let mut c = crate::larva::insect_config();
    let f = &mut c.founders[BW.index()];
    let mut t = crate::larva::insect_life(f);
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    t.period_s = 1.0e9;
    t.starve_s = 1.0e9;
    t.visible_count = 1.0;
    t.cover_full = cover_full;
    t.cover_shape = shape;
    f.larva = Some(t);
    let k = &mut c.colony;
    k.worker_death_per_s = 0.0;
    k.sap_workers_per_m2 = 0.0;
    k.swarm_per_h = 0.0;
    k.deter = 0.0;
    k.forage_m = 6.0;
    k.vine_efficiency = 0.8;
    if linear {
        k.handling_s = 0.0;
    }
    c
}

fn cohort(fauna: &Fauna, n: f64, hatched: bool) -> Cohort {
    let sc = fauna.config().founder(BW).core;
    let organic = n * if hatched { 2.0 } else { 1.0 } * sc.reproduction.egg_organic;
    Cohort {
        count: n,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: if hatched { sc.reproduction.incubation_s + 100.0 } else { 0.0 },
        unfed_s: 0.0,
        mother: None,
        dose: 0.0,
    }
}

/// One larva-field step, alone, at its next due tick.
fn field_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    let t = fauna.config().founder(BW).larva.expect("table");
    let stride = cubarium_voxel::ticks_at_least_one(t.step_s);
    fauna.tick = (fauna.tick / stride + 1) * stride;
    let mut born = Vec::new();
    fauna.lane(|cx| crate::larva::step_field(cx, &world.view(), flora, &mut born));
    assert!(born.is_empty(), "fixture: nothing emerges");
}

fn colony_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    let s = colony::stride_ticks(fauna.config()).max(1);
    fauna.tick = (fauna.tick / s + 1) * s;
    let mut born = Vec::new();
    fauna.lane(|cx| colony::step(cx, &world.view(), flora, &mut born));
    assert!(born.is_empty(), "fixture: no daughter colony");
}

/// How the larva crown is left before the eater comes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Crown {
    /// Never stepped: the field has read no crown (fullness 0, no cover).
    Unread,
    /// Stepped on its fresh full foliage.
    Full,
    /// Stepped after insects took half its foliage.
    Half,
    /// Stepped after insects took all they can.
    Stripped,
}

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    host: LarvaHost,
    host_id: u64,
    home: LarvaHost,
}

/// A colony's home tree and, 2 m away, the larva tree with `HATCHED` larvae and `EGGS` eggs,
/// its crown left as `crown`.
fn scene(cfg: FaunaConfig, crown: Crown) -> Scene {
    let world = world();
    let mut flora = flora();
    let home = tree(&mut flora, &world, HOME_X);
    let (site, id) = tree(&mut flora, &world, HOST_X);
    let mut fauna = Fauna::new(cfg);
    let host = LarvaHost::Stand(id);
    let c = cohort(&fauna, HATCHED, true);
    fauna.introduce_larvae(BW, host, site, None, c);
    let c = cohort(&fauna, EGGS, false);
    fauna.introduce_larvae(BW, host, site, None, c);
    let foliage = flora.view().stand_at(site).expect("tree").foliage;
    match crown {
        Crown::Unread | Crown::Full => {}
        Crown::Half => {
            let _ = flora.take_foliage_by_insects(site, 0.5 * foliage);
        }
        Crown::Stripped => {
            let _ = flora.take_foliage_by_insects(site, 1.0e9);
        }
    }
    if crown != Crown::Unread {
        field_step(&mut fauna, &world, &mut flora);
    }
    Scene { world, flora, fauna, host, host_id: id, home: LarvaHost::Stand(home.1) }
}

fn count(f: &Fauna, host: LarvaHost) -> f64 {
    f.view().larvae.host(host).map_or(0.0, |h| h.count())
}

fn organic(f: &Fauna, host: LarvaHost) -> f64 {
    f.view().larvae.host(host).map_or(0.0, |h| h.organic())
}

fn fullness(f: &Fauna, host: LarvaHost) -> f64 {
    f.view().larvae.host(host).expect("the host").crown_fullness
}

fn close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs().max(1e-9), "{what}: got {got}, want {want}");
}

/// The share of the host's larvae (eggs included) one eater removes, and the scene's
/// fullness; panics unless the ledger closes for that eater.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Eater {
    Colony,
    Seedporter,
    Browser,
}

fn eat(cfg: FaunaConfig, crown: Crown, eater: Eater) -> (f64, f64) {
    let mut s = scene(cfg, crown);
    let f = if crown == Crown::Unread { 0.0 } else { fullness(&s.fauna, s.host) };
    let (n0, o0) = (count(&s.fauna, s.host), organic(&s.fauna, s.host));
    let l0 = s.fauna.view().ledger.larva;
    let k0 = s.fauna.view().ledger.colony.kills;
    match eater {
        Eater::Colony => {
            s.fauna
                .introduce_colony(&s.world, &s.flora, s.home, ColonyStart { workers: 120.0, pool_workers: 0.0 })
                .expect("fixture: a colony on its home tree");
            colony_step(&mut s.fauna, &s.world, &mut s.flora);
        }
        Eater::Seedporter => {
            let _ = s.fauna.lane(|cx| crate::larva::take_larvae(cx, s.host, 1.0e9));
        }
        Eater::Browser => {
            let id = s.host_id;
            let _ = s.fauna.lane(|cx| crate::larva::browse_larvae(cx, id, 0.5));
        }
    }
    let (n1, o1) = (count(&s.fauna, s.host), organic(&s.fauna, s.host));
    let l1 = s.fauna.view().ledger.larva;
    let (dn, dorg) = match eater {
        Eater::Colony => (l1.eaten_colony - l0.eaten_colony, l1.eaten_colony_out.organic - l0.eaten_colony_out.organic),
        Eater::Seedporter => {
            (l1.eaten_seedporter - l0.eaten_seedporter, l1.eaten_seedporter_out.organic - l0.eaten_seedporter_out.organic)
        }
        Eater::Browser => (l1.eaten_browser - l0.eaten_browser, l1.eaten_browser_out.organic - l0.eaten_browser_out.organic),
    };
    // The ledger: every larva gone from the host is booked to this eater, and no more.
    close(n1 + dn, n0, 1e-9, &format!("{eater:?} at {crown:?}: remaining + booked count = before"));
    close(o1 + dorg, o0, 1e-9, &format!("{eater:?} at {crown:?}: remaining + booked organic = before"));
    if eater == Eater::Colony {
        close(s.fauna.view().ledger.colony.kills - k0, dn, 1e-9, "the colony's kills are the larvae it took");
    }
    close(l1.eaten_crown - l0.eaten_crown, dn, 1e-9, "a take on a crown is booked as eaten on a crown");
    (dn / n0, f)
}

/// **A fuller crown loses fewer larvae to every eater, and by exactly the share it hides.**
/// Per eater, the share of the host's larvae removed at each crown over the share removed on
/// the unread crown (no cover) is `1 − cover` at that crown's fullness: the colony at no
/// handling time (its per-larva hazard then does not depend on how many it finds, so the
/// found share alone scales the take), the seedporter's all-it-can-find bite (hatched larvae
/// only: `HATCHED` of the host's count), and a browser taking half the crown's leaves.
#[test]
fn every_eater_takes_the_found_share_and_fewer_on_a_fuller_crown() {
    for eater in [Eater::Colony, Eater::Seedporter, Eater::Browser] {
        let (base, _) = eat(config(HIDE, SHAPE, true), Crown::Unread, eater);
        assert!(base > 0.0, "fixture: {eater:?} takes larvae with no cover");
        if eater == Eater::Seedporter {
            close(base, HATCHED / (HATCHED + EGGS), 1e-9, "fixture: the seedporter's whole bite is the hatched larvae");
        }
        let mut last = (f64::INFINITY, -1.0);
        for crown in [Crown::Stripped, Crown::Half, Crown::Full] {
            let (share, f) = eat(config(HIDE, SHAPE, true), crown, eater);
            let want = base * (1.0 - cover_by_hand(HIDE, SHAPE, f));
            close(share, want, 1e-9, &format!("{eater:?} at {crown:?} (fullness {f})"));
            assert!(f > last.1, "fixture: {crown:?} reads fuller than the crown before it ({f} vs {})", last.1);
            assert!(share < last.0, "{eater:?}: a fuller crown loses fewer ({crown:?}: {share} vs {})", last.0);
            last = (share, f);
        }
        assert!(last.1 > 0.5, "fixture: a fresh, full-grown crown reads as dense: {}", last.1);
    }
}

/// **No cover at fullness 0 or at `cover_full` 0, and cover never makes an eater take more.**
/// Here the colony keeps its table's own handling time, so its hazard depends on the larvae
/// it finds: still, with cover on it never takes more than with cover off on the same crown,
/// and strictly less on a crown that has foliage. An unread crown (fullness 0) with cover on
/// loses exactly what it loses with cover off; so does every crown with `cover_full` 0.
#[test]
fn no_cover_at_zero_fullness_or_zero_cover_full_and_cover_never_adds_to_a_take() {
    for eater in [Eater::Colony, Eater::Seedporter, Eater::Browser] {
        for crown in [Crown::Unread, Crown::Stripped, Crown::Half, Crown::Full] {
            let (on, f) = eat(config(HIDE, SHAPE, false), crown, eater);
            let (off, f_off) = eat(config(0.0, SHAPE, false), crown, eater);
            close(f, f_off, 1e-12, "fixture: the arms read the same crown");
            if crown == Crown::Unread {
                close(on, off, 1e-12, &format!("{eater:?}: fullness 0 hides nothing"));
            } else {
                assert!(on < off, "{eater:?} at {crown:?} (fullness {f}): cover hides some ({on} vs {off})");
            }
            assert!(on <= off * (1.0 + 1e-12), "{eater:?} at {crown:?}: cover never adds to a take");
            // cover_full 0 on this crown is the same as no crown read at all.
            let (unread, _) = eat(config(0.0, SHAPE, false), Crown::Unread, eater);
            close(off, unread, 1e-9, &format!("{eater:?} at {crown:?}: cover_full 0 is no cover"));
        }
    }
}

/// **Background loss is not a search: the same with cover on and off.** A full crown's larvae
/// under a background death rate and no eater: over three field steps the larvae that died in
/// the background, and the larvae left, are the same with `cover_full` 0 and 0.9.
#[test]
fn background_loss_is_the_same_with_cover_on_and_off() {
    let run = |cover_full: f64| {
        let mut cfg = config(cover_full, 1.0, true);
        let t = cfg.founders[BW.index()].larva.as_mut().unwrap();
        t.death_per_s = 1.0e-3;
        let mut s = scene(cfg, Crown::Full);
        let d0 = s.fauna.view().ledger.larva.died_background;
        for _ in 0..3 {
            field_step(&mut s.fauna, &s.world, &mut s.flora);
        }
        (s.fauna.view().ledger.larva.died_background - d0, count(&s.fauna, s.host), fullness(&s.fauna, s.host))
    };
    let (off, left_off, _) = run(0.0);
    let (on, left_on, f) = run(0.9);
    assert!(off > 0.0, "fixture: larvae die in the background");
    assert!(f > 0.5, "fixture: the crown is dense, so cover would matter: {f}");
    close(on, off, 1e-12, "background deaths");
    close(left_on, left_off, 1e-12, "larvae left");
}

/// **Vines carry no cover.** Larvae on a leafy latticevine, the field stepped, cover set high:
/// an eater sees every hatched larva, the colony's take and the seedporter's bite take what
/// they would with no cover, and nothing is booked as eaten on a crown.
#[test]
fn vines_carry_no_cover() {
    let world = world();
    let mut flora = flora();
    let first = Face::new(WALL_X as u32, 3, 2, FaceDir::NegX);
    let id = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X as u32 - 1, y: 2, z: 2 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    for z in 2..6 {
        for y in 3..8 {
            let f = Face::new(WALL_X as u32, y, z, FaceDir::NegX);
            if f != first {
                assert!(flora.cover_face(&world, id, f, 1.0), "fixture: cover {f:?}");
            }
        }
    }
    let root = flora.view().cover.vine(id).expect("the vine").root;
    let host = LarvaHost::Vine(id);
    let mut fauna = Fauna::new(config(0.9, 1.0, true));
    let c = cohort(&fauna, HATCHED, true);
    fauna.introduce_larvae(BW, host, root, None, c);
    let c = cohort(&fauna, EGGS, false);
    fauna.introduce_larvae(BW, host, root, None, c);
    field_step(&mut fauna, &world, &mut flora);
    let h = fauna.view().larvae.host(host).expect("larvae on the vine").clone();
    let inc = fauna.config().founder(BW).core.reproduction.incubation_s;
    let (hn, ho) = h.hatched(inc);
    let (vn, vo) = crate::larva::visible(&fauna, host).expect("the vine's larvae are seen");
    close(vn, hn, 1e-12, "seen count on a vine");
    close(vo, ho, 1e-12, "seen tissue on a vine");
    let n0 = h.count();
    let l0 = fauna.view().ledger.larva;
    fauna.lane(|cx| crate::larva::colony_take(cx, host, 0.5)).expect("a take");
    close(count(&fauna, host), 0.5 * n0, 1e-9, "the colony takes its whole fraction on a vine");
    let hatched_left = fauna.view().larvae.host(host).expect("host").hatched(inc).0;
    let (_, n) = fauna.lane(|cx| crate::larva::take_larvae(cx, host, 1.0e9)).expect("a bite");
    close(n, hatched_left, 1e-9, "the seedporter takes every hatched larva on a vine");
    let l1 = fauna.view().ledger.larva;
    assert_eq!(l1.eaten_crown, l0.eaten_crown, "nothing on a vine is booked as eaten on a crown");
}

/// Every map entry named `key`, at any depth, removed.
fn strip_key(v: &mut ciborium::Value, key: &str) -> usize {
    use ciborium::Value;
    match v {
        Value::Map(m) => {
            let before = m.len();
            m.retain(|(k, _)| !matches!(k, Value::Text(t) if t == key));
            let mut n = before - m.len();
            for (_, x) in m.iter_mut() {
                n += strip_key(x, key);
            }
            n
        }
        Value::Array(a) => a.iter_mut().map(|x| strip_key(x, key)).sum(),
        Value::Tag(_, x) => strip_key(x, key),
        _ => 0,
    }
}

/// **A save keeps the crown's cover; a save from before the field loads safely.** A full crown
/// saved and loaded: an eater sees what it saw before. The same save with every
/// `crown_fullness` removed (a save made before BW-COVER) loads, its larvae uncovered (as a host
/// not yet stepped), and the next field step reads the crown and covers them again.
#[test]
fn a_save_keeps_cover_and_an_old_save_loads_uncovered_until_the_next_step() {
    let mut s = scene(config(HIDE, SHAPE, true), Crown::Full);
    let inc = s.fauna.config().founder(BW).core.reproduction.incubation_s;
    let hatched = s.fauna.view().larvae.host(s.host).expect("host").hatched(inc).0;
    let (seen, _) = crate::larva::visible(&s.fauna, s.host).expect("seen");
    assert!(seen < hatched * 0.9, "fixture: the full crown hides some: {seen} of {hatched}");

    let bytes = s.fauna.save();
    let mut back = Fauna::load(&bytes).expect("the save loads");
    let (seen_back, _) = crate::larva::visible(&back, s.host).expect("seen after load");
    close(seen_back, seen, 1e-12, "seen after a save and load");

    let (mut v, rest): (ciborium::Value, &[u8]) =
        cubarium_voxel::statecodec::decode_prefix(&bytes).expect("the save reads as a named document");
    assert!(strip_key(&mut v, "crown_fullness") >= 1, "fixture: the save carried the crown read");
    let mut old = cubarium_voxel::statecodec::encode(&v);
    old.extend_from_slice(rest);
    let mut old = Fauna::load(&old).expect("a save without the crown read loads");
    let (seen_old, _) = crate::larva::visible(&old, s.host).expect("seen in the old save");
    close(seen_old, hatched, 1e-12, "an old save's larvae are uncovered until the field reads the crown");
    // The step changes the crown a little (the larvae feed), so the reference is the intact
    // save stepped on an identical copy of the plants.
    let mut flora_back = s.flora.clone();
    field_step(&mut old, &s.world, &mut s.flora);
    field_step(&mut back, &s.world, &mut flora_back);
    let (seen_again, _) = crate::larva::visible(&old, s.host).expect("seen after a step");
    let (seen_ref, _) = crate::larva::visible(&back, s.host).expect("seen after a step");
    assert!(seen_again < hatched * 0.9, "the next step covers them again: {seen_again} of {hatched}");
    close(seen_again, seen_ref, 1e-12, "after one step an old save sees what the intact save sees");
}
