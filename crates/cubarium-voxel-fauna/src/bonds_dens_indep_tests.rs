//! **BONDS-DENS, the independent pass** (`/build/scratch/BONDS/brief-dens-tests.md`; Wrysk
//! 2026-12-05): a Veilhound whose mate holds a different den moves to its mate's den; one
//! active den per litter, so a pack with two carrying pairs can hold two dens and otherwise the
//! pack converges on one. A den is active while it holds dependent pups or a carrier near term.
//!
//! Every expectation is worked by hand from the brief's seven statements, on knobs each case
//! sets itself: packmate level 0.5, the near-term share 0.5 (a carrier 0.75 through its
//! gestation is near term, one 0.25 through is not), ties at stated strengths and slow to fade,
//! dens never forgotten in a case's span. Den ages are given by taking each den at a stated
//! tick; the older den is always placed at the HIGHER site, so a rule that fell back on the
//! site order (or lost the stamp) picks the wrong one. The den rules are run as passes of
//! [`crate::bonded::dens`] on a hand-built layer (one pass per tick); one case runs whole ticks.
//! The world is a flat soil plain 20 m round and 6 m deep at 0.5 m voxels.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::bonds::{BondKind, Rules};
use crate::test_social::{make_dependent, set_den, share_odour, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores, State};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const V: f64 = 0.5;
const FLOOR: u32 = 2;
/// The packmate level every case sets (`social.group_level`).
const GROUP: f64 = 0.5;
/// The near-term share every case sets (`social.den_term_share`).
const TERM_SHARE: f64 = 0.5;
/// How far through its gestation a carrier near term is, and one that is not.
const NEAR_TERM: f64 = 0.75;
const EARLY: f64 = 0.25;
/// The tick the passes start at; every den is taken before it.
const NOW: u64 = 1_000;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: FLOOR, z }
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 40,
        height: 16,
        depth: 12,
        voxel_m: V,
        seed: 905,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..12 {
        for x in 0..40 {
            for y in 1..=FLOOR {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// A full-height wall across the plain at column `x`. Two of them cut the ring in two.
fn wall(w: &mut World, x: i64) {
    for z in 0..12 {
        for y in FLOOR + 1..16 {
            w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
        }
    }
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founding.clearance_margin_m = 0.0;
    (c.route_clearance_m, c.route_line_clearance_m) = (0.0, 0.0);
    c.founders[VH.index()].active = Activity::Always;
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    so.group_level = GROUP;
    so.familiar_level = 0.25;
    so.bond_drop = 0.05;
    so.half_fade_days = 1.0e6;
    so.den_forget_days = 1.0e6;
    so.den_term_share = TERM_SHARE;
    so.found_den_spacing_m = 0.0;
    c.founders[VH.index()].social = Some(so);
    c
}

struct Scene {
    w: World,
    f: Fauna,
}

fn scene_on(w: World) -> Scene {
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    Scene { w, f }
}

impl Scene {
    /// A grown Veilhound on face `at`, awake and resting; whatever introducing it tied it to
    /// is cut at [`Scene::ties_cleared`].
    fn hound(&mut self, at: Site) -> u64 {
        assert!(
            self.f.apply(&self.w, Command::IntroduceFounderOnFace { site: at, founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }),
            "fixture: a Veilhound introduced on {at:?}"
        );
        let id = self.f.animals().last().expect("just introduced").id;
        self.f.body_mut(id).state = State::Resting;
        id
    }

    /// Every bond table emptied: a case then ties exactly what it states.
    fn ties_cleared(&mut self) {
        self.f.lane(|cx| {
            let ids: Vec<u64> = cx.side.bonds.iter().map(|(k, _)| *k).collect();
            for id in ids {
                cx.side.bonds.remove(&id);
            }
        });
    }

    /// `a` and `b` tied both ways as companions at exactly `s`.
    fn tie_at(&mut self, a: u64, b: u64, s: f64) {
        self.one_way(a, b, s);
        self.one_way(b, a, s);
    }

    /// `holder`'s own slot for `peer` as a companion at `s`; nothing on `peer`'s side.
    fn one_way(&mut self, holder: u64, peer: u64, s: f64) {
        let r = Rules::of(self.f.config(), VH).expect("rules");
        let now = self.f.tick;
        self.f.lane(|cx| {
            cx.side.bonds.entry(holder).or_default().note(peer, BondKind::Companion, s, now, &r, 0);
        });
    }

    /// The bodies `ids` made one pack (BONDS-ODOUR: a pack is the odour its members share;
    /// ties then only rank them): each takes the first's odour.
    fn one_pack(&mut self, ids: &[u64]) {
        for &id in &ids[1..] {
            share_odour(&mut self.f, ids[0], id);
        }
        for &id in &ids[1..] {
            assert!(crate::pack::packmate(&self.f, ids[0], id), "fixture: one pack by odour");
        }
    }

    /// Body `id` holding den `den`, taken at tick `since` (its age), the clock left at [`NOW`].
    fn hold(&mut self, id: u64, den: Site, since: u64) {
        set_den(&mut self.f, id, None);
        self.f.tick = since;
        set_den(&mut self.f, id, Some(den));
        self.f.tick = NOW;
    }

    /// Body `id` carrying a litter of two, `done` of the way through its gestation.
    fn carry(&mut self, id: u64, done: f64) {
        let a = fixture::animal(&self.f, id);
        let g = crate::body::effective_config(&self.f.config, &a).reproduction.gestation_ticks();
        assert!(g >= 8, "fixture: a gestation long enough to split ({g} ticks)");
        self.f.body_mut(id).reproduction.escrow = Some(crate::Escrow { young: 2, ticks: (done * g as f64).round() as u64, ..Default::default() });
    }

    /// A dependent pup of `carer`, on its den (call after the carer's den is set).
    fn pup(&mut self, carer: u64, at: Site) -> u64 {
        let p = self.hound(at);
        make_dependent(&mut self.f, p, carer);
        let a = fixture::animal(&self.f, p);
        assert!(crate::social::dependent(&self.f.config, &a), "fixture: the pup is dependent");
        assert_eq!(self.f.den_of(p), self.f.den_of(carer), "fixture: the pup's den is its carer's");
        p
    }

    /// One pass of the den rules at the clock's tick, then the clock on one tick.
    fn pass(&mut self) {
        let view = self.w.view();
        self.f.lane(|cx| crate::bonded::dens(cx, &view));
        self.f.tick += 1;
    }

    fn dens(&self, ids: &[u64]) -> Vec<Option<Site>> {
        ids.iter().map(|&id| self.f.den_of(id)).collect()
    }

    fn stamp(&self, id: u64) -> Option<u64> {
        self.f.side().place_memory.get(&id).filter(|m| m.den.is_some()).map(|m| m.den_since)
    }
}

/// Two dens on the open plain: `OLD` is taken first (tick 100) and lies at the higher site.
const OLD_AT: (u32, u32) = (28, 8);
const NEW_AT: (u32, u32) = (8, 4);
const OLD_SINCE: u64 = 100;
const NEW_SINCE: u64 = 200;

fn old() -> Site {
    site(OLD_AT.0, OLD_AT.1)
}

fn new() -> Site {
    site(NEW_AT.0, NEW_AT.1)
}

/// Two mates `a < b` on the open plain, standing apart, away from both dens; nothing held.
fn mates() -> (Scene, u64, u64) {
    let mut s = scene_on(plain());
    let a = s.hound(site(16, 2));
    let b = s.hound(site(20, 10));
    s.ties_cleared();
    s.f.tick = NOW;
    tie(&mut s.f, a, b, BondKind::Mate);
    assert_eq!(crate::bonded::living_mate(&s.f, a), Some(b), "fixture: mates");
    assert!(old() > new(), "fixture: the older den is the higher site");
    (s, a, b)
}

// ------------------------------------------------------------------ 1. two quiet dens

/// **Requirement 1**: two mates on different dens, neither active, end on ONE den, the one
/// held longer, whichever of the two (the lower id or the higher) holds it; the stay-er keeps
/// it and the den keeps its age for both; then further passes move nothing (no den taken).
#[test]
fn mates_on_two_quiet_dens_end_on_the_older_whichever_holds_it_and_then_nothing_moves() {
    for older_is_lower_id in [true, false] {
        let (mut s, a, b) = mates();
        let (o, n) = if older_is_lower_id { (a, b) } else { (b, a) };
        s.hold(o, old(), OLD_SINCE);
        s.hold(n, new(), NEW_SINCE);
        s.pass();
        let case = if older_is_lower_id { "older den with the lower id" } else { "older den with the higher id" };
        assert_eq!(s.dens(&[a, b]), vec![Some(old()); 2], "{case}: both on the den held longer");
        assert_eq!((s.stamp(a), s.stamp(b)), (Some(OLD_SINCE), Some(OLD_SINCE)), "{case}: the den keeps its age for both");
        let taken = s.f.ledger.dens_taken;
        for k in 0..5 {
            s.pass();
            assert_eq!(s.dens(&[a, b]), vec![Some(old()); 2], "{case}: pass {k} after joining moves nothing");
        }
        assert_eq!(s.f.ledger.dens_taken, taken, "{case}: no den taken once joined");
    }
}

/// **Requirement 1 through whole ticks**: the same pair under stand-still controllers, stepped
/// as the world steps them (the den upkeep beside everything else a tick does), ends on the
/// older den and stays on it.
#[test]
fn mates_on_two_quiet_dens_join_the_older_through_whole_ticks() {
    let (mut s, a, b) = mates();
    s.hold(b, old(), OLD_SINCE);
    s.hold(a, new(), NEW_SINCE);
    for id in [a, b] {
        fixture::drive(&mut s.f, id, 0.0, false);
    }
    let mut flora = Flora::new(FloraConfig::default());
    for t in 0..6 {
        s.f.step_with(&s.w, &mut flora, 1);
        if t >= 2 {
            assert_eq!(s.dens(&[a, b]), vec![Some(old()); 2], "tick {t}: both on the older den");
        }
    }
}

// ------------------------------------------------------------------ 2. an active den holds

/// **Requirement 2, and the near-term share**: mate `b` holds the NEWER den. With a dependent
/// pup there, or `b` carrying 0.75 through its gestation (0.25 left, within the 0.5 share), its
/// den is active: `b` stays and `a` comes to it. Carrying only 0.25 through (0.75 left) the den
/// is not active, so requirement 1 holds: the pair ends on the older den.
#[test]
fn a_mate_on_an_active_den_stays_and_the_other_comes_even_to_the_newer_den() {
    #[derive(Debug, Clone, Copy)]
    enum Litter {
        Pup,
        NearTerm,
        Early,
    }
    for litter in [Litter::Pup, Litter::NearTerm, Litter::Early] {
        let (mut s, a, b) = mates();
        s.hold(a, old(), OLD_SINCE);
        s.hold(b, new(), NEW_SINCE);
        let pup = match litter {
            Litter::Pup => Some(s.pup(b, site(9, 4))),
            Litter::NearTerm => {
                s.carry(b, NEAR_TERM);
                None
            }
            Litter::Early => {
                s.carry(b, EARLY);
                None
            }
        };
        s.ties_cleared_keep_pair(a, b, pup);
        for _ in 0..3 {
            s.pass();
        }
        let want = match litter {
            Litter::Pup | Litter::NearTerm => new(),
            Litter::Early => old(),
        };
        assert_eq!(s.dens(&[a, b]), vec![Some(want); 2], "{litter:?}: the pair's one den");
        if let Some(p) = pup {
            assert_eq!(s.f.den_of(p), Some(new()), "{litter:?}: the pup's den is not moved");
        }
    }
}

impl Scene {
    /// Keeps the mates' tie (and the carer's care tie to `pup`) as [`mates`] and
    /// [`Scene::pup`] wrote them; nothing else is tied. (A pup introduced after the
    /// clearing could have been seated with ties of its own.)
    fn ties_cleared_keep_pair(&mut self, a: u64, b: u64, pup: Option<u64>) {
        self.ties_cleared();
        tie(&mut self.f, a, b, BondKind::Mate);
        if let Some(p) = pup {
            tie(&mut self.f, b, p, BondKind::Young);
        }
    }
}

// ------------------------------------------------------------------ 3. the litter rule

/// **Requirement 3, the follower**: a grown hound with no mate and no litter, on the OLDEST
/// den, has two packmates (one odour with it and their pups) each on its own active den (each
/// with a dependent pup). It moves to the active den of the packmate it is more strongly tied
/// to, whichever id that is; the two carers keep their dens.
#[test]
fn a_litterless_hound_joins_the_active_den_of_its_strongest_packmate() {
    let (d0, d1, d2) = (site(30, 6), site(6, 2), site(14, 10));
    for (s1, s2) in [(0.9, 0.7), (0.7, 0.9)] {
        let mut s = scene_on(plain());
        let h = s.hound(site(24, 6));
        let p1 = s.hound(site(5, 2));
        let p2 = s.hound(site(13, 10));
        s.ties_cleared();
        s.hold(h, d0, 50);
        s.hold(p1, d1, 100);
        s.hold(p2, d2, 200);
        let pup1 = s.pup(p1, site(6, 3));
        let pup2 = s.pup(p2, site(14, 9));
        s.ties_cleared();
        tie(&mut s.f, p1, pup1, BondKind::Young);
        tie(&mut s.f, p2, pup2, BondKind::Young);
        s.tie_at(h, p1, s1);
        s.tie_at(h, p2, s2);
        s.tie_at(p1, p2, 1.0);
        s.one_pack(&[h, p1, p2, pup1, pup2]);
        s.pass();
        let want = if s1 > s2 { d1 } else { d2 };
        assert_eq!(s.f.den_of(h), Some(want), "ties {s1}/{s2}: the strongest packmate's active den");
        assert_eq!(s.dens(&[p1, p2]), vec![Some(d1), Some(d2)], "ties {s1}/{s2}: each carer keeps its den");
        for _ in 0..3 {
            s.pass();
        }
        assert_eq!(s.dens(&[h, p1, p2]), vec![Some(want), Some(d1), Some(d2)], "ties {s1}/{s2}: settled");
    }
}

/// **Requirement 3, two litters**: one pack of two mated pairs, every member a packmate of
/// every other at full strength (one odour). Pair A's carrier is near term (its den, the newer, active);
/// pair B's carrier is early (its den, the older, not active). Each pair has a litter of its
/// own, so each keeps its den: B is not drawn to A's active den, A not to B's older one. A
/// fifth, litterless packmate on the newest den goes to the one active den.
#[test]
fn two_carrying_pairs_in_one_pack_keep_two_dens_and_a_litterless_packmate_joins_the_active_one() {
    let (da, db, dh) = (site(22, 8), site(34, 9), site(10, 3));
    let mut s = scene_on(plain());
    let a1 = s.hound(site(21, 8));
    let a2 = s.hound(site(23, 8));
    let b1 = s.hound(site(33, 9));
    let b2 = s.hound(site(35, 9));
    let h = s.hound(site(10, 4));
    s.ties_cleared();
    s.hold(a1, da, 300);
    s.hold(a2, da, 300);
    s.hold(b1, db, 100);
    s.hold(b2, db, 100);
    s.hold(h, dh, 400);
    let all = [a1, a2, b1, b2, h];
    for (k, &x) in all.iter().enumerate() {
        for &y in &all[k + 1..] {
            s.tie_at(x, y, 1.0);
        }
    }
    tie(&mut s.f, a1, a2, BondKind::Mate);
    tie(&mut s.f, b1, b2, BondKind::Mate);
    s.one_pack(&all);
    s.carry(a1, NEAR_TERM);
    s.carry(b1, EARLY);
    for k in 0..5 {
        s.pass();
        assert_eq!(s.dens(&[a1, a2, b1, b2]), vec![Some(da), Some(da), Some(db), Some(db)], "pass {k}: two litters, two dens");
    }
    assert_eq!(s.f.den_of(h), Some(da), "the litterless packmate is at the one active den");
}

// ------------------------------------------------------------------ 4. a quiet pack converges

/// **Requirement 4**: four unpaired hounds with no litter, one pack (one odour; BONDS-ODOUR:
/// it was a chain of ties above the 0.5 level), tied 0.9, 0.6, 0.8 along a chain and 0.3 across
/// it, each on its own den. For every one of
/// the 24 orders of the dens' ages: within 12 passes all four hold one den, one of the dens
/// they held; the dens in use never grow in number, no layout recurs once left (no cycle),
/// and once joined, four more passes move nothing.
#[test]
fn a_quiet_pack_converges_on_one_den_and_stays_for_every_order_of_den_ages() {
    let at = [site(4, 2), site(12, 9), site(22, 3), site(34, 8)];
    let mut ages = [100u64, 200, 300, 400];
    let mut orders = Vec::new();
    permutations(&mut ages, 0, &mut orders);
    assert_eq!(orders.len(), 24);
    for ages in orders {
        let mut s = scene_on(plain());
        let h: Vec<u64> = at.iter().map(|&d| s.hound(Site { z: (d.z + 1) % 12, ..d })).collect();
        s.ties_cleared();
        for k in 0..4 {
            s.hold(h[k], at[k], ages[k]);
        }
        s.tie_at(h[0], h[1], 0.9);
        s.tie_at(h[1], h[2], 0.6);
        s.tie_at(h[2], h[3], 0.8);
        s.tie_at(h[0], h[2], 0.3);
        s.one_pack(&h);
        let mut seen = vec![s.dens(&h)];
        let distinct = |d: &[Option<Site>]| {
            let mut v: Vec<Option<Site>> = d.to_vec();
            v.sort();
            v.dedup();
            v.len()
        };
        let mut joined = None;
        for pass in 0..12 {
            s.pass();
            let now = s.dens(&h);
            assert!(now.iter().all(|d| d.is_some_and(|d| at.contains(&d))), "ages {ages:?}, pass {pass}: every hound holds one of the dens: {now:?}");
            let last = seen.last().unwrap().clone();
            assert!(distinct(&now) <= distinct(&last), "ages {ages:?}, pass {pass}: dens in use grew: {last:?} -> {now:?}");
            if now != last {
                assert!(!seen.contains(&now), "ages {ages:?}, pass {pass}: a layout recurs (a cycle): {now:?}");
            }
            seen.push(now.clone());
            if distinct(&now) == 1 {
                joined = Some(now);
                break;
            }
        }
        let joined = joined.unwrap_or_else(|| panic!("ages {ages:?}: no single den after 12 passes: {seen:?}"));
        for k in 0..4 {
            s.pass();
            assert_eq!(s.dens(&h), joined, "ages {ages:?}: pass {k} after joining moves nothing");
        }
    }
}

fn permutations(v: &mut [u64; 4], k: usize, out: &mut Vec<[u64; 4]>) {
    if k == v.len() {
        out.push(*v);
        return;
    }
    for i in k..v.len() {
        v.swap(k, i);
        permutations(v, k + 1, out);
        v.swap(k, i);
    }
}

// ------------------------------------------------------------------ 5. weak ties, strangers

/// **Requirement 5** (BONDS-ODOUR: a pack is a shared odour, so "a tie below the packmate
/// level" is now a hound of another odour): a litterless hound on the NEWEST den, quiet. A
/// hound of another odour it is tied to at 0.4 holds an older, active den; a stranger (another
/// odour, no tie of its own, though the stranger holds one to it at full strength) holds the
/// oldest, active den. Neither is followed. The control: the tied hound made its packmate (one
/// odour, the tie unchanged) is followed, to that den and not the stranger's.
#[test]
fn a_hound_of_another_odour_and_a_stranger_are_never_followed() {
    let (dh, dn, ds) = (site(30, 6), site(14, 9), site(6, 3));
    let mut s = scene_on(plain());
    let h = s.hound(site(29, 6));
    let n = s.hound(site(14, 8));
    let x = s.hound(site(6, 2));
    s.ties_cleared();
    s.hold(h, dh, 300);
    s.hold(n, dn, 200);
    s.hold(x, ds, 100);
    let pn = s.pup(n, site(15, 9));
    let px = s.pup(x, site(7, 3));
    s.ties_cleared();
    tie(&mut s.f, n, pn, BondKind::Young);
    tie(&mut s.f, x, px, BondKind::Young);
    s.tie_at(h, n, 0.4);
    s.one_way(x, h, 1.0);
    assert!(!crate::pack::packmate(&s.f, h, n) && !crate::pack::packmate(&s.f, h, x), "fixture: both of other odours");
    for k in 0..4 {
        s.pass();
        assert_eq!(s.f.den_of(h), Some(dh), "pass {k}: neither the other odour's den nor the stranger's");
    }
    s.one_pack(&[n, h, pn]);
    s.pass();
    assert_eq!(s.f.den_of(h), Some(dn), "control: a packmate's active den is taken");
}

// ------------------------------------------------------------------ 6. flooded, out of reach

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pull {
    /// The target den is the mover's mate's, and older.
    Mate,
    /// The target den is a packmate's, active with its pup.
    Packmate,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    None,
    /// The target den under water deeper than the den-flood depth the config gives.
    Flood,
    /// The target den beyond two full-height walls, on the other walking component.
    Wall,
}

/// Mover `m` standing at x = 20 on its own newer, quiet den; the den that would pull it held by
/// `t`, blocked as `block` says. Returns the scene, the mover, its den and the target den.
fn blocked(pull: Pull, block: Block) -> (Scene, u64, Site, Site) {
    let mut w = plain();
    let (dm, dt) = (site(22, 6), if block == Block::Wall { site(36, 6) } else { site(16, 6) });
    if block == Block::Wall {
        wall(&mut w, 12);
        wall(&mut w, 30);
    }
    if block == Block::Flood {
        let vol = w.config().voxel_volume();
        assert!(w.apply(WorldCommand::AddWater { x: i64::from(dt.x), y: dt.y + 1, z: dt.z, volume_m3: vol }) > 0.0, "fixture: water added");
    }
    let mut s = scene_on(w);
    let m = s.hound(site(20, 6));
    let t = s.hound(Site { z: 7, ..dt });
    s.ties_cleared();
    s.hold(m, dm, 300);
    s.hold(t, dt, 100);
    let pup = (pull == Pull::Packmate).then(|| s.pup(t, Site { z: 5, ..dt }));
    s.ties_cleared();
    match pull {
        Pull::Mate => tie(&mut s.f, m, t, BondKind::Mate),
        Pull::Packmate => {
            s.tie_at(m, t, 1.0);
            tie(&mut s.f, t, pup.unwrap(), BondKind::Young);
            s.one_pack(&[t, m, pup.unwrap()]);
        }
    }
    let view = s.w.view();
    let phys = *s.f.config.founder(VH);
    let table = phys.pack.expect("pack table");
    assert_eq!(crate::pack::flooded(&view, &phys, &table, dt), block == Block::Flood, "fixture: {block:?} floods the target den or not");
    let graph = s.f.pack_routes(&view, VH);
    let here = graph.face(fixture::animal(&s.f, m).site).map(|i| graph.components[i]);
    assert!(here.is_some(), "fixture: the mover stands on its walking graph");
    if block != Block::Flood {
        let there = graph.face(dt).map(|i| graph.components[i]);
        assert!(there.is_some(), "fixture: the target den is on the walking graph");
        assert_eq!(here == there, block == Block::None, "fixture: {block:?}, the components");
    }
    (s, m, dm, dt)
}

/// **Requirement 6**: nothing moves to a flooded den or to one it cannot walk to, whether the
/// den pulls by the mate rule or as a packmate's active den. The control, unblocked, moves.
#[test]
fn nothing_moves_to_a_flooded_den_or_one_it_cannot_walk_to() {
    for pull in [Pull::Mate, Pull::Packmate] {
        let (mut s, m, _, dt) = blocked(pull, Block::None);
        s.pass();
        assert_eq!(s.f.den_of(m), Some(dt), "control, {pull:?}: unblocked, the mover takes the den");
        for block in [Block::Flood, Block::Wall] {
            let (mut s, m, dm, _) = blocked(pull, block);
            for k in 0..3 {
                s.pass();
                assert_eq!(s.f.den_of(m), Some(dm), "{pull:?}, {block:?}, pass {k}: the mover keeps its own den");
            }
        }
    }
}

// ------------------------------------------------------------------ 7. save and load

/// **Requirement 7**: the den's age stamp survives a save and load, for each holder, and still
/// decides: loaded before any pass, the mates end on the den held longer (the higher site, so
/// a stamp lost to 0 on both would pick the other by the site order).
#[test]
fn the_den_age_stamp_survives_a_save_and_load_and_still_decides() {
    let (mut s, a, b) = mates();
    s.hold(a, new(), 700);
    s.hold(b, old(), 300);
    let before = (s.stamp(a), s.stamp(b));
    assert_eq!(before, (Some(700), Some(300)), "fixture: the stamps as taken");
    let back = Fauna::load(&s.f.save()).expect("the layer round-trips");
    let mut s = Scene { w: s.w, f: back };
    assert_eq!((s.stamp(a), s.stamp(b)), before, "each den's age after the load");
    assert_eq!(s.dens(&[a, b]), vec![Some(new()), Some(old())], "each den after the load");
    s.pass();
    assert_eq!(s.dens(&[a, b]), vec![Some(old()); 2], "loaded, the pair still joins the den held longer");
}
