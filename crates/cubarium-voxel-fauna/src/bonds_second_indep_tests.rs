//! **BONDS-SECOND, the independent pass** (`/build/scratch/BONDS/brief-second-tests.md`; Wrysk
//! 2026-12-05: a pair ready to breed leaves to found its own den, but "they shouldnt have
//! another litter unless theres really an abundance of food"). A hound is in abundance when,
//! over the last `abundance_days`, at least `abundance_share` of the time its reserve was at or
//! above `abundance_reserve_fraction` of its cap and it was not hungry.
//!
//! Every expectation is worked by hand from the brief's seven statements on knobs each case
//! sets itself: the abundance line at [`LINE`] of the cap, a span of exactly [`HOLD`] ticks and
//! a share of 0.8 (so 16 abundant ticks of the last 20 are abundance and 15 are not), the
//! packmate level 0.5, ties slow to fade, dens never forgotten, the pair check every tick, the
//! breeding season opened or closed by the lineage's calendar window. A fed tick sits just
//! above the line ([`RICH`]) and a lean one just below it ([`LEAN`]), so a rule reading another
//! threshold (the shipped default, or the carrier's breeding floor) falls on the wrong side.
//!
//! The rules run as passes on a hand-built layer, in the order a tick runs them: the den
//! upkeep ([`crate::pack::renew_dens`]), then abundance kept ([`crate::bonded::track_abundance`])
//! and the den rules ([`crate::bonded::dens`]); reserves and stomachs are set by the case
//! before each pass. Conception is read at its gate, [`crate::bonded::pair_ready`] (the
//! season, the litter interval and the litter's funding are checked elsewhere and are not
//! this change). The world is a flat soil plain 20 m round and 6 m deep at 0.5 m voxels.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::bonds::{BondKind, Rules};
use crate::test_social::{make_dependent, set_den, share_odour, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Food, Founder, StartingStores, State};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species, Taken};

const VH: Founder = Founder::Chorister;
const V: f64 = 0.5;
const FLOOR: u32 = 2;
/// The abundance line every case sets (`social.abundance_reserve_fraction`).
const LINE: f64 = 0.6;
/// A fed tick's reserve and a lean tick's, as fractions of the cap: just either side of it.
const RICH: f64 = LINE + 0.03;
const LEAN: f64 = LINE - 0.03;
/// The abundance span every case sets, in ticks (`social.abundance_days` is derived from it).
const HOLD: u64 = 20;
/// The share every case sets (`social.abundance_share`): 16 of the last 20 ticks.
const SHARE: f64 = 0.8;
/// The tick the passes start at; the litter's den is taken before it.
const NOW: u64 = 1_000;
const LITTER_DEN_SINCE: u64 = 100;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: FLOOR, z }
}

/// The litter's den.
fn litter_den() -> Site {
    site(10, 6)
}

/// Another den some way off, newer than the litter's.
fn other_den() -> Site {
    site(30, 6)
}

fn plain() -> World {
    let mut cfg = VoxelConfig {
        width: 40,
        height: 16,
        depth: 12,
        voxel_m: V,
        seed: 977,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    };
    cfg.climate.bio_year_days = 10.0;
    let mut w = World::empty(cfg);
    for z in 0..12 {
        for x in 0..40 {
            for y in 1..=FLOOR {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The breeding season by the lineage's calendar window, the world's year at phase 0 (it is
/// never stepped): `open` a window over the whole year, else a window from phase 0.5 to 0.75.
fn season(c: &mut FaunaConfig, open: bool) {
    let rp = &mut c.founders[VH.index()].core.reproduction;
    rp.litters_per_year = 1;
    rp.breeding_after_dry_days = 0.0;
    (rp.breeding_phase, rp.breeding_window) = if open { (0.0, 1.0) } else { (0.5, 0.25) };
}

fn config(open: bool) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founding.clearance_margin_m = 0.0;
    (c.route_clearance_m, c.route_line_clearance_m) = (0.0, 0.0);
    c.founders[VH.index()].active = Activity::Always;
    let day_s = c.life.ecological_day_s;
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    so.group_level = 0.5;
    so.familiar_level = 0.25;
    so.bond_drop = 0.05;
    so.half_fade_days = 1.0e6;
    so.den_forget_days = 1.0e6;
    so.den_term_share = 0.5;
    so.found_den_spacing_m = 0.0;
    so.mate_recent_days = 1.0e6;
    so.pair_check_s = crate::DT;
    so.abundance_reserve_fraction = LINE;
    so.abundance_days = HOLD as f64 * crate::DT / day_s;
    so.abundance_share = SHARE;
    c.founders[VH.index()].social = Some(so);
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    pk.den_search_m = 3.0;
    pk.den_radius_m = 1.5;
    c.founders[VH.index()].pack = Some(pk);
    season(&mut c, open);
    c
}

/// How a hound is fed for one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Feed {
    /// Reserve just above the line, stomach full: an abundant tick.
    Rich,
    /// Reserve just below the line, stomach full.
    Lean,
    /// Reserve above the line, stomach empty: hungry.
    Hungry,
}

/// The other pair's litter.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Litter {
    /// Its carrier just conceived (early: the den is not yet active).
    Pregnancy,
    /// A dependent pup at the den (active).
    Pups,
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
    /// The pair under test, `a` and `b` (either id order), and the litter's pair `c1` (the
    /// carrier) and `c2`, and the pup when there is one.
    a: u64,
    b: u64,
    c1: u64,
    c2: u64,
    pup: Option<u64>,
}

impl Scene {
    fn hound(&mut self, at: Site) -> u64 {
        assert!(
            self.f.apply(&self.w, Command::IntroduceFounderOnFace { site: at, founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }),
            "fixture: a Veilhound introduced on {at:?}"
        );
        let id = self.f.animals().last().expect("just introduced").id;
        self.f.body_mut(id).state = State::Resting;
        id
    }

    fn ties_cleared(&mut self) {
        self.f.lane(|cx| {
            let ids: Vec<u64> = cx.side.bonds.iter().map(|(k, _)| *k).collect();
            for id in ids {
                cx.side.bonds.remove(&id);
            }
        });
    }

    /// `x` and `y` packmates: companions at full strength and (BONDS-ODOUR: a pack is the
    /// odour it shares) one odour, `y` taking `x`'s.
    fn companions(&mut self, x: u64, y: u64) {
        let r = Rules::of(self.f.config(), VH).expect("rules");
        let now = self.f.tick;
        self.f.lane(|cx| {
            cx.side.bonds.entry(x).or_default().note(y, BondKind::Companion, 1.0, now, &r, 0);
            cx.side.bonds.entry(y).or_default().note(x, BondKind::Companion, 1.0, now, &r, 0);
        });
        share_odour(&mut self.f, x, y);
    }

    fn hold_at(&mut self, id: u64, den: Site, since: u64) {
        set_den(&mut self.f, id, None);
        let t = self.f.tick;
        self.f.tick = since;
        set_den(&mut self.f, id, Some(den));
        self.f.tick = t;
    }

    fn cap(&self, id: u64) -> f64 {
        let a = fixture::animal(&self.f, id);
        crate::body::effective_config(&self.f.config, &a).reserve_of(a.body)
    }

    /// Body `id` fed as `feed` for the coming tick.
    fn feed(&mut self, id: u64, feed: Feed) {
        let cap = self.cap(id);
        let a = fixture::animal(&self.f, id);
        let k = self.f.config.founder(VH).gut.capacity(a.body);
        let (reserve, meal) = match feed {
            Feed::Rich => (RICH, 0.9),
            Feed::Lean => (LEAN, 0.9),
            Feed::Hungry => (RICH, 0.0),
        };
        let mut b = self.f.body_mut(id);
        b.reserve = reserve * cap;
        b.eating = false;
        b.stomach = crate::Stomach::default();
        b.stomach.pools[Food::Carrion.index()] = Taken { organic: meal * k, mineral: 0.01 * meal * k, energy: 2.0 * meal * k };
    }

    /// One pass at the clock's tick, the pair fed as `fa` and `fb` and the litter's pair fed
    /// well; then the clock on one tick.
    fn pass(&mut self, fa: Feed, fb: Feed) {
        self.feed(self.a, fa);
        self.feed(self.b, fb);
        self.feed(self.c1, Feed::Rich);
        self.feed(self.c2, Feed::Rich);
        let view = self.w.view();
        let glowcap = self.flora.config().species(Species::Glowcap);
        self.f.lane(|cx| crate::pack::renew_dens(cx, &view, glowcap));
        self.f.lane(|cx| crate::bonded::track_abundance(cx));
        self.f.lane(|cx| crate::bonded::dens(cx, &view));
        self.f.tick += 1;
    }

    fn pair_dens(&self) -> (Option<Site>, Option<Site>) {
        (self.f.den_of(self.a), self.f.den_of(self.b))
    }

    /// The litter's pair and pup are still at the litter's den.
    fn litter_home(&self, when: &str) {
        assert_eq!(self.f.den_of(self.c1), Some(litter_den()), "{when}: the litter's carrier keeps its den");
        assert_eq!(self.f.den_of(self.c2), Some(litter_den()), "{when}: the litter's sire keeps its den");
        if let Some(p) = self.pup {
            assert_eq!(self.f.den_of(p), Some(litter_den()), "{when}: the pup keeps its den");
        }
    }

    fn ready(&self, id: u64) -> Option<u64> {
        let i = self.f.animals().iter().position(|x| x.id == id).expect("in the roster");
        crate::bonded::pair_ready(&self.f, i)
    }

    /// Whether the pair may conceive now: one of its two mates is ready with the other.
    fn pair_may_conceive(&self) -> bool {
        self.ready(self.a) == Some(self.b) || self.ready(self.b) == Some(self.a)
    }

    fn abundant(&self, id: u64) -> bool {
        crate::bonded::abundant(&self.f, &fixture::animal(&self.f, id))
    }
}

/// A pack of four grown hounds and (with [`Litter::Pups`]) a pup: the litter's pair `c1`
/// (carrier) and `c2` on the litter's den with their litter; the pair under test `a`, `b`
/// mated, also on the litter's den, neither with a litter. Every grown hound is a packmate of
/// every other at full strength, all of one odour. `pair_first`: the pair under test has the
/// lower ids.
fn pack(litter: Litter, pair_first: bool, open: bool) -> Scene {
    let mut f = Fauna::new(config(open));
    f.set_births_enabled(false);
    let mut s = Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()), a: 0, b: 0, c1: 0, c2: 0, pup: None };
    let (pa, pb, pc1, pc2) = (site(16, 6), site(16, 9), site(10, 8), site(10, 4));
    if pair_first {
        s.a = s.hound(pa);
        s.b = s.hound(pb);
        s.c1 = s.hound(pc1);
        s.c2 = s.hound(pc2);
    } else {
        s.c1 = s.hound(pc1);
        s.c2 = s.hound(pc2);
        s.a = s.hound(pa);
        s.b = s.hound(pb);
    }
    let pup = (litter == Litter::Pups).then(|| s.hound(site(11, 6)));
    s.ties_cleared();
    s.f.tick = NOW;
    for id in [s.a, s.b, s.c1, s.c2] {
        s.hold_at(id, litter_den(), LITTER_DEN_SINCE);
    }
    let grown = [s.a, s.b, s.c1, s.c2];
    for (k, &x) in grown.iter().enumerate() {
        for &y in &grown[k + 1..] {
            s.companions(x, y);
        }
    }
    tie(&mut s.f, s.a, s.b, BondKind::Mate);
    tie(&mut s.f, s.c1, s.c2, BondKind::Mate);
    match litter {
        Litter::Pregnancy => {
            s.f.body_mut(s.c1).reproduction.escrow = Some(crate::Escrow { young: 2, ticks: 0, ..Default::default() });
        }
        Litter::Pups => {
            let p = pup.expect("a pup");
            make_dependent(&mut s.f, p, s.c1);
            assert!(crate::social::dependent(&s.f.config, &fixture::animal(&s.f, p)), "fixture: the pup is dependent");
            s.pup = Some(p);
        }
    }
    // The fixture's facts, checked rather than assumed.
    for &x in &grown {
        assert!(crate::pack::packmate(&s.f, s.a, x) || x == s.a, "fixture: one pack by odour");
    }
    assert_eq!(crate::bonded::living_mate(&s.f, s.a), Some(s.b), "fixture: a and b are mates");
    assert_eq!(crate::bonded::living_mate(&s.f, s.c1), Some(s.c2), "fixture: c1 and c2 are mates");
    let year = s.w.view().year().expect("fixture: the world keeps a biological year");
    assert!(year.in_window(0.0, 1.0), "fixture: the open window holds phase {}", year.phase);
    assert!(!year.in_window(0.5, 0.25), "fixture: phase {} lies outside the closed window", year.phase);
    for feed in [Feed::Rich, Feed::Lean, Feed::Hungry] {
        s.feed(s.a, feed);
        let a = fixture::animal(&s.f, s.a);
        assert_eq!(crate::pack::hungry(&s.f.config, &a), feed == Feed::Hungry, "fixture: {feed:?} is hungry or not");
    }
    s
}

/// `n` passes fed as `plan(pass)` gives for `a` and `b`; checks `each` after every pass.
fn run(s: &mut Scene, n: u64, plan: impl Fn(u64) -> (Feed, Feed), mut each: impl FnMut(&Scene, u64)) {
    for k in 0..n {
        let (fa, fb) = plan(k);
        s.pass(fa, fb);
        each(s, k);
    }
}

/// How the pair under test is fed on pass `k`: `(a, b)`.
type Plan = fn(u64) -> (Feed, Feed);

fn rich(_: u64) -> (Feed, Feed) {
    (Feed::Rich, Feed::Rich)
}

/// Rich for exactly 16 of every 20 ticks (any 20 in a row hold 16: 0.8 of the span).
fn sixteen_of_twenty(k: u64) -> (Feed, Feed) {
    (if k % HOLD < 16 { Feed::Rich } else { Feed::Lean }, Feed::Rich)
}

// ------------------------------------------------------------------ 1. it leaves, in abundance

/// **Requirement 1**: with the other pair's litter a pregnancy or a pup, both mates fed above
/// the line (always, or for exactly the share of the span), in season: the pair ends on one
/// den of its own, not the litter's, and may conceive there; the litter keeps its den. Not
/// before 16 ticks of record (fewer than the share of the span; one big meal is not abundance).
#[test]
fn a_pair_in_abundance_founds_its_own_den_away_from_the_litter_and_may_conceive_there() {
    for litter in [Litter::Pregnancy, Litter::Pups] {
        let plans: [(&str, Plan); 2] = [("always fed", rich), ("fed 16 of every 20 ticks", sixteen_of_twenty)];
        for (name, plan) in plans {
            let case = format!("{litter:?}, {name}");
            let mut s = pack(litter, true, true);
            run(&mut s, 15, plan, |s, k| {
                assert_eq!(s.pair_dens(), (Some(litter_den()), Some(litter_den())), "{case}, pass {k}: under 16 ticks of record, not in abundance yet");
            });
            run(&mut s, 25, |k| plan(k + 15), |_, _| {});
            let (da, db) = s.pair_dens();
            assert!(da.is_some() && da != Some(litter_den()), "{case}: the pair holds a den of its own, not the litter's: {da:?}");
            assert_eq!(da, db, "{case}: both mates on the same den");
            s.litter_home(&case);
            assert!(s.pair_may_conceive(), "{case}: the pair may conceive on its own den");
        }
    }
}

// ------------------------------------------------------------------ 2. not in abundance

/// **Requirement 2**: the same pack, in season, but one mate not in abundance: its reserve just
/// below the line throughout; above it only in bursts (6 of every 20 ticks); fed above the
/// line but hungry 15 of every 20 ticks; or fed above it 15 of every 20 ticks (just under the
/// share). The pair never leaves the litter's den, and cannot conceive there. Set on a den of
/// its own, still not in abundance, it cannot conceive either while the litter is in its pack.
#[test]
fn a_pair_not_in_abundance_stays_at_the_litter_den_and_does_not_conceive() {
    let plans: [(&str, Plan); 4] = [
        ("b below the line", |_| (Feed::Rich, Feed::Lean)),
        ("a above the line only in bursts", |k| (if k % HOLD < 6 { Feed::Rich } else { Feed::Lean }, Feed::Rich)),
        ("a hungry most of the time", |k| (if k % HOLD < 5 { Feed::Rich } else { Feed::Hungry }, Feed::Rich)),
        ("a fed 15 of every 20 ticks", |k| (if k % HOLD < 15 { Feed::Rich } else { Feed::Lean }, Feed::Rich)),
    ];
    for litter in [Litter::Pregnancy, Litter::Pups] {
        for (name, plan) in plans {
            let case = format!("{litter:?}, {name}");
            let mut s = pack(litter, true, true);
            run(&mut s, 60, plan, |s, k| {
                assert_eq!(s.pair_dens(), (Some(litter_den()), Some(litter_den())), "{case}, pass {k}: the pair stays at the litter's den");
                assert!(!s.pair_may_conceive(), "{case}, pass {k}: no conception");
            });
            s.litter_home(&case);
            let lean = if name.starts_with("b ") { s.b } else { s.a };
            assert!(!s.abundant(lean), "{case}: the lean mate is not in abundance");
            set_den(&mut s.f, s.a, Some(other_den()));
            set_den(&mut s.f, s.b, Some(other_den()));
            assert!(!s.pair_may_conceive(), "{case}: on a den of its own, still no conception while the litter is in its pack");
        }
    }
}

// ------------------------------------------------------------------ 3. out of season

/// **Requirement 3**: out of season, a pair in abundance stays at the litter's den. The
/// control: the season opened on the same scene, it leaves.
#[test]
fn out_of_season_a_pair_in_abundance_does_not_leave() {
    for litter in [Litter::Pregnancy, Litter::Pups] {
        let mut s = pack(litter, true, false);
        run(&mut s, 40, rich, |s, k| {
            assert_eq!(s.pair_dens(), (Some(litter_den()), Some(litter_den())), "{litter:?}, pass {k}: out of season the pair stays");
        });
        assert!(s.abundant(s.a) && s.abundant(s.b), "{litter:?}: the pair is in abundance all the same");
        season(s.f.config_mut(), true);
        run(&mut s, 5, rich, |_, _| {});
        let (da, db) = s.pair_dens();
        assert!(da.is_some() && da != Some(litter_den()) && da == db, "{litter:?}, control: in season the pair leaves together: {da:?} {db:?}");
    }
}

// ------------------------------------------------------------------ 4. lapsing, conceiving

/// **Requirement 4**: the pair leaves in abundance; one mate then goes lean. Two lean ticks
/// leave 18 of the last 20 abundant, still abundance: it keeps its den. Once the record falls
/// under the share, the pair comes back to the litter's den, both mates.
#[test]
fn abundance_lapsing_before_conception_brings_the_pair_back_to_the_litter_den() {
    for litter in [Litter::Pregnancy, Litter::Pups] {
        let mut s = pack(litter, true, true);
        run(&mut s, 30, rich, |_, _| {});
        let own = s.pair_dens().0;
        assert!(own.is_some() && own != Some(litter_den()) && s.pair_dens().1 == own, "{litter:?}: the pair left first: {:?}", s.pair_dens());
        run(&mut s, 2, |_| (Feed::Lean, Feed::Rich), |s, k| {
            assert_eq!(s.pair_dens(), (own, own), "{litter:?}, lean pass {k}: still in abundance by its record, it keeps its den");
        });
        run(&mut s, 30, |_| (Feed::Lean, Feed::Rich), |_, _| {});
        assert_eq!(s.pair_dens(), (Some(litter_den()), Some(litter_den())), "{litter:?}: lapsed, the pair is back at the litter's den");
        s.litter_home(&format!("{litter:?}"));
    }
}

/// **Requirement 4, the other half**: a pair that has conceived on its own den keeps it when
/// both mates go lean afterwards, for longer than the span, whichever mate carries.
#[test]
fn a_pair_that_has_conceived_keeps_its_own_den_when_lean_afterwards() {
    for litter in [Litter::Pregnancy, Litter::Pups] {
        for lower_carries in [true, false] {
            let case = format!("{litter:?}, the {} id carries", if lower_carries { "lower" } else { "higher" });
            let mut s = pack(litter, true, true);
            run(&mut s, 30, rich, |_, _| {});
            let own = s.pair_dens().0;
            assert!(own.is_some() && own != Some(litter_den()) && s.pair_dens().1 == own, "{case}: the pair left first");
            let carrier = if lower_carries { s.a.min(s.b) } else { s.a.max(s.b) };
            s.f.body_mut(carrier).reproduction.escrow = Some(crate::Escrow { young: 2, ticks: 0, ..Default::default() });
            run(&mut s, 3 * HOLD, |_| (Feed::Lean, Feed::Lean), |s, k| {
                assert_eq!(s.pair_dens(), (own, own), "{case}, lean pass {k}: the carrying pair keeps its own den");
            });
            assert!(!s.abundant(s.a) && !s.abundant(s.b), "{case}: both mates are out of abundance by now");
        }
    }
}

// ------------------------------------------------------------------ 5. no other litter

/// **Requirement 5**: a pair sharing a den of its own in a pack with no litter anywhere
/// conceives under the old conditions, both mates lean (with a lean record, and with none at
/// all). The contrast: the moment another pair carries in the pack, the same lean pair may not.
#[test]
fn with_no_other_litter_in_the_pack_a_lean_pair_may_conceive() {
    for with_record in [true, false] {
        let mut s = pack(Litter::Pregnancy, true, true);
        s.f.body_mut(s.c1).reproduction.escrow = None;
        set_den(&mut s.f, s.a, Some(other_den()));
        set_den(&mut s.f, s.b, Some(other_den()));
        if with_record {
            for _ in 0..HOLD {
                s.feed(s.a, Feed::Lean);
                s.feed(s.b, Feed::Lean);
                s.f.lane(|cx| crate::bonded::track_abundance(cx));
                s.f.tick += 1;
            }
        }
        s.feed(s.a, Feed::Lean);
        s.feed(s.b, Feed::Lean);
        assert!(!s.abundant(s.a) && !s.abundant(s.b), "record {with_record}: fixture: the pair is not in abundance");
        assert!(s.pair_may_conceive(), "record {with_record}: no other litter in the pack, the lean pair may conceive");
        s.f.body_mut(s.c1).reproduction.escrow = Some(crate::Escrow { young: 2, ticks: 0, ..Default::default() });
        assert!(!s.pair_may_conceive(), "record {with_record}: another pair carrying in the pack, the lean pair may not");
    }
}

// ------------------------------------------------------------------ 6. no trading, settles

/// **Requirement 6**: at steady inputs (both mates fed above the line throughout), over 120
/// passes the two mates never trade dens, move only a handful of times, and the assignment
/// settles: the last 80 passes move nothing. From two starts (both on the litter's den; or the
/// lower id on the litter's den and its mate on a newer den of its own) and both id orders
/// against the litter's pair. Each ends with both on one den that is not the litter's.
#[test]
fn the_mates_never_trade_dens_and_the_assignment_settles() {
    for split in [false, true] {
        for pair_first in [true, false] {
            for litter in [Litter::Pregnancy, Litter::Pups] {
                let case = format!("{litter:?}, split {split}, pair first {pair_first}");
                let mut s = pack(litter, pair_first, true);
                if split {
                    let hi = s.a.max(s.b);
                    s.hold_at(hi, other_den(), NOW - 10);
                }
                let mut seen = vec![s.pair_dens()];
                run(&mut s, 120, rich, |s, _| seen.push(s.pair_dens()));
                for (k, w) in seen.windows(2).enumerate() {
                    let ((a0, b0), (a1, b1)) = (w[0], w[1]);
                    assert!(!(a0 != b0 && a1 == b0 && b1 == a0), "{case}, pass {k}: the mates traded dens: {:?} -> {:?}", w[0], w[1]);
                }
                // Worked by hand: at most three moves (the higher id to the litter's den, the
                // lower id to its new den, its mate after it); an oscillation makes more.
                let changes = seen.windows(2).filter(|w| w[0] != w[1]).count();
                assert!(changes <= 4, "{case}: {changes} changes of the pair's dens: {seen:?}");
                let last = *seen.last().unwrap();
                assert!(seen[seen.len() - 80..].iter().all(|&d| d == last), "{case}: the last 80 passes move nothing: {:?}", &seen[seen.len() - 80..]);
                assert!(last.0.is_some() && last.0 == last.1 && last.0 != Some(litter_den()), "{case}: both mates on one den of their own: {last:?}");
                s.litter_home(&case);
            }
        }
    }
}

// ------------------------------------------------------------------ 7. save and load

/// **Requirement 7**: a record of abundance survives a save and load: the pair in abundance
/// before is in abundance after (and the litter's lean sire, out of it before, still out), and
/// in its first pass after the load the pair leaves for a den of its own (one tick of a fresh
/// record would not be abundance).
#[test]
fn the_abundance_record_survives_a_save_and_load() {
    let mut s = pack(Litter::Pups, true, true);
    for _ in 0..HOLD {
        s.feed(s.a, Feed::Rich);
        s.feed(s.b, Feed::Rich);
        s.feed(s.c2, Feed::Lean);
        s.f.lane(|cx| crate::bonded::track_abundance(cx));
        s.f.tick += 1;
    }
    let before = (s.abundant(s.a), s.abundant(s.b), s.abundant(s.c2));
    assert_eq!(before, (true, true, false), "fixture: the pair in abundance, the sire not");
    assert_eq!(s.pair_dens(), (Some(litter_den()), Some(litter_den())), "fixture: the pair has not moved yet");
    s.f = Fauna::load(&s.f.save()).expect("the layer round-trips");
    assert_eq!((s.abundant(s.a), s.abundant(s.b), s.abundant(s.c2)), before, "abundance after the load");
    s.pass(Feed::Rich, Feed::Rich);
    let (da, db) = s.pair_dens();
    assert!(da.is_some() && da != Some(litter_den()) && da == db, "loaded, the pair leaves at once: {da:?} {db:?}");
}
