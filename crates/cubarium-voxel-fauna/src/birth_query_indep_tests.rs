//! **BIRTH-QUERY, the independent tests** (commit a8974b5c3): the parents' pass makes no site
//! query for an egg layer that the laying step holds before it reads her site, and nothing a
//! tick does changes for it. A child of `step`, so a case reaches `lay`, `lay_query` and the
//! births stage (`reproduce`) as the tick runs them.
//!
//! Oracles are the rules as stated, worked by hand from each case's own construction, never
//! today's output:
//! - R1, the gates in `lay`: a layer whose season is shut (outside her window, or the year's
//!   `litters_per_year` laid) lays nothing and her full-clutch wait does not advance; with
//!   `clutch_max` > 0 and a wait, a layer whose reserve pays for fewer than the full clutch lays
//!   nothing and her `clutch_wait_ticks` goes up one a tick; a reserve paying for the full
//!   clutch lays it at once; at `clutch_wait_ticks == wait` she is no longer held and lays what
//!   she can.
//! - R2, the pass's answer: `Some(Held)` exactly for a querying parent (a larva lineage or a
//!   vine nester) those gates hold; `None` for a parent that makes no query (a lineage that
//!   queries nothing, a retry running, a hold not met, on a wall); a real site answer else.
//! - R3, the law: for one parent on one tick, the pass says Held if and only if `lay` returns
//!   at the season gate or the clutch-wait gate, over a sweep of body states.
//! - R4, a held mother's tick reads no site: the same held mother with a vine in reach and
//!   with none ends the births stage alike; a mother not held lays on the vine.
//!
//! Every rule value is set here (`rule`), with why; no lineage's tuned default is read or
//! pinned. The world is a soil plain with a rock wall (a latticevine on its west faces in the
//! vine cases) and a one-day year of one minute, so the clock is moved in or out of the
//! breeding window with `World::advance_tick` alone.

use super::predation_fixture::animal;
use super::*;
use crate::{Command, EggSite, Fauna, FaunaConfig, MobilityMode, Perch, PerchAnchor, PerchKind, Reproduction, Season, StartingStores, WallClimb};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, DT, TICK_HZ};
use cubarium_voxel_flora::{Face, FaceDir, FloraConfig, VineSeed};

const BW: Founder = Founder::Bellwing;
/// An egg layer that makes no site query (it lays on the litter it stands in).
const SHREDDER: Founder = Founder::Blind;

// The world: a plain with a rock wall, as `fauna_par_tests::stage_scene` builds it.
const SV: f64 = 0.25;
const SW: u32 = 40;
const SH: u32 = 16;
const SD: u32 = 12;
const SURFACE: u32 = 2;
const WALL_X: u32 = 30;
/// The wall's top row: tall and sheer, on rock from the bedrock up, two columns thick, so it
/// reads as a cliff and not as ground soil could hold (a vine stays only where soil cannot).
const WALL_TOP: u32 = SH - 3;

/// The full clutch: three, so a reserve can pay for one or two (short), exactly three, or more
/// (capped at three).
const CLUTCH_MAX: u32 = 3;
/// The wait for a full clutch, ticks: a few, so a case runs it out in a handful of ticks and
/// `wait - 1`, `wait` and `wait + 1` are distinct states.
const WAIT: u64 = 4;
/// One egg's organic cost and the floor the clutch is paid above: powers of two, so
/// `FLOOR + n * EGG` divides back to exactly `n` eggs and "exactly the full clutch" is exact.
const EGG: f64 = 1.0 / 256.0;
const FLOOR: f64 = 1.0 / 512.0;
/// The breeding window: a quarter of the year opening at its middle. Phase 0 (tick 0) is
/// outside it; phase 0.6 is inside.
const WINDOW_OPEN: f64 = 0.5;
const WINDOW_WIDTH: f64 = 0.25;
const PHASE_IN: f64 = 0.6;

/// The test's egg rule, every value that a gate or a laying reads set here.
fn rule(litters_per_year: u32) -> Reproduction {
    Reproduction {
        // Lays by the animal rule (the shipped bellwing breeds through its nest instead).
        breeds: true,
        dormant: false,
        // A clutch from surplus of at most CLUTCH_MAX eggs of EGG above FLOOR.
        clutch_size: 1,
        clutch_max: CLUTCH_MAX,
        egg_organic: EGG,
        surplus_floor: FLOOR,
        // The wait for a full clutch, WAIT ticks.
        clutch_hold_max_s: WAIT as f64 * DT,
        // A one-tick hold met by every eligible tick: the births stage's clock keeps a ready
        // mother ready, so a case is about the two gates only.
        surplus_hold_s: DT,
        surplus_share: 1.0,
        // A long interval and incubation: one clutch per case, no hatching inside one.
        birth_interval_s: 1000.0 * DT,
        incubation_s: 1000.0 * DT,
        // No nest crowding, no brood saving: neither brake is under test.
        nest_radius_m: 0.0,
        brood_share: 0.0,
        // The season: `litters_per_year` 0 is no season; else the window above, by the year
        // alone (no dry-season timing).
        litters_per_year,
        breeding_phase: WINDOW_OPEN,
        breeding_window: WINDOW_WIDTH,
        breeding_after_dry_days: 0.0,
        ..Reproduction::EGGS_PLACEHOLDER
    }
}

/// The parent's lineage, as the site query sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The bellwing as a vine nester (`EggSite::Vine`, no larva, no nest).
    Vine,
    /// The bellwing as a larva lineage (its retired insect life).
    Larva,
    /// The shredder: lays eggs, makes no site query.
    Litter,
}

impl Kind {
    fn founder(self) -> Founder {
        if self == Kind::Litter { SHREDDER } else { BW }
    }
}

/// The default table with `kind`'s lineage laying by [`rule`], its reserve cap far above a
/// full clutch (so the full clutch is `CLUTCH_MAX`, not a share of the cap).
fn config(kind: Kind, litters_per_year: u32) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let f = kind.founder();
    match kind {
        Kind::Vine => c.founders[f.index()].nest = None,
        Kind::Larva => {
            crate::larva::insect_life(&mut c.founders[f.index()]);
        }
        // The shredder's own hatchling is bigger than this file's egg, and a config whose egg
        // cannot build its hatchling is refused: its hatchling is one egg here.
        Kind::Litter => c.founders[f.index()].core.body_min = EGG,
    }
    let core = &mut c.founders[f.index()].core;
    core.reproduction = rule(litters_per_year);
    core.reserve_cap = 64.0;
    let phys = c.founders[f.index()];
    match kind {
        Kind::Vine => assert!(phys.larva.is_none() && phys.egg_site == EggSite::Vine, "setup: a vine nester"),
        Kind::Larva => assert!(phys.larva.is_some(), "setup: a larva lineage"),
        Kind::Litter => assert!(phys.larva.is_none() && phys.egg_site != EggSite::Vine, "setup: no site query"),
    }
    c
}

/// The plain with the rock wall at `WALL_X`, the day clock off and a one-day year of one
/// minute (phase 0 at tick 0), dry seasons off.
fn wall_world() -> World {
    let mut climate = cubarium_voxel::weather::Climate::default();
    climate.bio_year_days = 1.0;
    climate.dry_season = false;
    climate.dry_season_every_days = 1.0;
    climate.dry_season_len_days = 0.2;
    climate.dry_season_phase_days = 0.0;
    let mut world = World::empty(VoxelConfig {
        width: SW,
        height: SH,
        depth: SD,
        voxel_m: SV,
        seed: 29,
        day: DayClock { mode: DayMode::Off, length_min: 1.0, ..DayClock::default() },
        climate,
        // Soil holds nowhere, so the vine stands on this hand-built wall (a vine lives only
        // where soil cannot hold; the wall alone read as gentle ground and the vine never
        // founded). As main's other hand-built vine worlds set it (VINE-FIXTURES).
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..SD {
        for x in 0..i64::from(SW) {
            for y in 1..=SURFACE {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for x in [WALL_X, WALL_X + 1] {
            for y in 1..=WALL_TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    world
}

/// Move `world`'s clock to phase [`PHASE_IN`] of its first year, inside the window.
fn into_window(world: &mut World) {
    let c = world.config();
    let year_ticks = (c.climate.year_s(&c.day) * f64::from(TICK_HZ)).round() as u64;
    let to = (PHASE_IN * year_ticks as f64).round() as u64;
    while world.tick() < to {
        world.advance_tick();
    }
}

fn in_window(world: &World) -> bool {
    world.view().year().expect("setup: the world has a year").in_window(WINDOW_OPEN, WINDOW_WIDTH)
}

/// The face the mother clings to, a lowest row of the wall's west side.
fn nest_face() -> Face {
    Face::new(WALL_X, SURFACE + 1, SD / 2, FaceDir::NegX)
}

/// A latticevine over every west face of the wall. Fixture check: the vine is there, over
/// the nest face, when it is handed out (no case steps the plants afterwards).
fn vine_flora(world: &World) -> Flora {
    let mut flora = Flora::new(FloraConfig::default());
    let first = Face::new(WALL_X, SURFACE + 1, 0, FaceDir::NegX);
    let vine = flora
        .seed_vine(world, VineSeed { root: Site { x: WALL_X - 1, y: SURFACE, z: 0 }, first, reserve: 100.0, lineage: None })
        .expect("setup: the vine");
    for z in 0..SD {
        for y in SURFACE + 1..=WALL_TOP {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first {
                assert!(flora.cover_face(world, vine, f, 1.0), "setup: the vine covers {f:?}");
            }
        }
    }
    assert!(flora.view().cover.face(nest_face()).is_some(), "setup: the vine is on the nest face");
    flora
}

/// One adult of `kind`'s lineage on the plain, a few columns west of the wall.
fn one_mother(kind: Kind, litters_per_year: u32, world: &World) -> Fauna {
    let mut fauna = Fauna::new(config(kind, litters_per_year));
    let stores = StartingStores { body: 1.0, reserve: 0.01 };
    assert!(
        fauna.apply(world, Command::IntroduceFounder { x: i64::from(WALL_X) - 6, z: SD / 2, founder: kind.founder(), stores, heading_rad: 0.0 }),
        "setup: introduce the mother"
    );
    assert_eq!(fauna.roster().len(), 1);
    let a = fauna.roster()[0];
    let sc = body::effective_config(&fauna.config, &a);
    assert!(a.body >= sc.birth_body, "setup: of breeding size");
    assert_eq!(sc.reproduction.full_clutch(sc.reserve_of(a.body)), CLUTCH_MAX, "setup: her reserve cap pays for a full clutch");
    fauna
}

/// The mother clinging to [`nest_face`] on the vine wall, as a vine landing leaves a flyer.
fn cling(fauna: &mut Fauna, world: &World) {
    let a = fauna.roster()[0];
    let phys = *fauna.config.founder(BW);
    let flight = phys.flight.expect("a bellwing flies");
    let view = world.view();
    let (pose, under) = crate::flight::vine_cling(&view, &phys, &flight, a.body, nest_face()).expect("setup: she clings to the nest face");
    let mut b = fauna.body_mut(a.id);
    b.pose = pose;
    b.site = under;
    b.mobility.mode = MobilityMode::Perched;
    b.mobility.perch = Some(Perch { kind: PerchKind::VineFace, anchor: PerchAnchor::Vine(nest_face()) });
    b.mobility.climb = None;
    b.mobility.falling = false;
}

/// The open air her site queries read, made current (the births stage does this first).
fn warm(fauna: &mut Fauna, world: &World) {
    let flight = fauna.config.founder(BW).flight;
    if let Some(flight) = flight {
        let _ = fauna.core_mut().open_air(&world.view(), &flight);
    }
}

/// A reserve paying for `eggs` eggs above the floor (`eggs` may be fractional).
fn reserve_for(eggs: f64) -> f64 {
    FLOOR + eggs * EGG
}

/// Put the mother in a body state: her reserve, her clutch-wait count, her season count; ready
/// to lay (hold met, no retry, no refractory, no escrow).
fn set_mother(fauna: &mut Fauna, reserve: f64, wait: u64, season: Season) {
    let id = fauna.roster()[0].id;
    {
        let mut a = fauna.body_mut(id);
        a.reserve = reserve;
        let r = &mut a.reproduction;
        r.clutch_wait_ticks = wait;
        r.season = season;
        r.eligible_now = true;
        r.surplus_ticks = 1;
        r.retry_ticks = 0;
        r.refractory_ticks = 0;
        r.escrow = None;
    }
    let a = fauna.roster()[0];
    let rule = body::effective_config(&fauna.config, &a).reproduction;
    assert!(rule.hold_met(&a.reproduction), "setup: her hold is met");
}

/// The pass's question for the mother, on the layer as it stands.
fn ask(fauna: &Fauna, world: &World, flora: &Flora) -> Option<LaySite> {
    let me = fauna.roster()[0];
    lay_query(fauna, 0, &me, &world.view(), flora)
}

/// What the laying step leaves that the two gates write, and what a laying writes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    season_waits: u64,
    clutch_wait_ticks: u64,
    clutch_wait_refusals: u64,
    site_refusals: u64,
    clutches: usize,
}

fn seen(fauna: &Fauna) -> Seen {
    let a = fauna.roster()[0];
    let f = a.founder.expect("a founder");
    let refusals = fauna.lay_refusals_by_founder()[f.index()];
    Seen {
        season_waits: fauna.ledger.season_waits,
        clutch_wait_ticks: a.reproduction.clutch_wait_ticks,
        clutch_wait_refusals: refusals[LAY_CLUTCH_WAIT],
        site_refusals: refusals[LAY_SITE],
        clutches: fauna.clutches.len(),
    }
}

/// The laying step for the mother with the pass's answer `pre`, as the births stage runs it.
fn lay_once(fauna: &mut Fauna, world: &World, flora: &mut Flora, pre: Option<LaySite>) {
    let a = fauna.roster()[0];
    let sc = body::effective_config(&fauna.config, &a);
    let rule = sc.reproduction;
    let view = world.view();
    let mut laid_on = Vec::new();
    fauna.lane(|cx| lay(cx, 0, &view, flora, &sc, &rule, pre, &mut laid_on));
}

/// One births stage (the parents' pass, then the layings) on the world's clock.
fn births_tick(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    let view = world.view();
    fauna.with_parts(|core, bodies| reproduce(core, bodies, &view, flora, false));
    fauna.settle();
}

/// Where the hand-worked rule says the laying step stops her.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    Season,
    ClutchWait,
    Free,
}

// ---------------------------------------------------------------- R3: the law, swept

/// **The pass says Held exactly when the laying step returns at the season gate or the
/// clutch-wait gate**, for a vine nester and a larva lineage, over the clock out of and in the
/// window, no season / one clutch a year with none, this year's or last year's counted, a
/// reserve paying for 1.5, 2.5, exactly 3 (the full clutch) and 4.5 eggs, and a wait count of
/// 0, `WAIT - 1`, `WAIT` and `WAIT + 1`. Each case's gate is worked by hand from how the case
/// was built; the laying step's gate is read off what it wrote (the season-wait ledger, the
/// clutch-wait count and its refusal tally). No vine is in the world, so a free mother never
/// lays and the body state is the case's own each time.
#[test]
fn birth_query_pass_holds_exactly_when_lay_stops_at_season_or_clutch_wait() {
    let world_out = wall_world();
    let mut world_in = wall_world();
    into_window(&mut world_in);
    assert!(!in_window(&world_out) && in_window(&world_in), "setup: one clock outside the window, one inside");
    let mut flora = Flora::new(FloraConfig::default());
    let mut tally = [0usize; 3];
    for kind in [Kind::Vine, Kind::Larva] {
        for litters_per_year in [0u32, 1] {
            let mut fauna = one_mother(kind, litters_per_year, &world_out);
            for (world, inside) in [(&world_out, false), (&world_in, true)] {
                warm(&mut fauna, world);
                let year = world.view().year().expect("a year").number;
                let seasons = [("none counted", Season::default(), false), ("one this year", Season { year, litters: 1 }, true), ("one last year", Season { year: year - 1, litters: 1 }, false)];
                for (season_label, season, used_this_year) in seasons {
                    for eggs in [1.5f64, 2.5, 3.0, 4.5] {
                        for wait in [0, WAIT - 1, WAIT, WAIT + 1] {
                            let case = format!("{kind:?}, litters/year {litters_per_year}, in window {inside}, {season_label}, reserve pays {eggs} eggs, wait count {wait}");
                            // The hand-worked gate.
                            let season_open = litters_per_year == 0 || (inside && !used_this_year);
                            let short = eggs < f64::from(CLUTCH_MAX);
                            let expect = if !season_open {
                                Expect::Season
                            } else if short && wait < WAIT {
                                Expect::ClutchWait
                            } else {
                                Expect::Free
                            };
                            set_mother(&mut fauna, reserve_for(eggs), wait, season);
                            let pre = ask(&fauna, world, &flora);
                            let before = seen(&fauna);
                            lay_once(&mut fauna, world, &mut flora, pre);
                            let after = seen(&fauna);
                            let at_season = after.season_waits - before.season_waits;
                            let waited = after.clutch_wait_ticks.wrapping_sub(before.clutch_wait_ticks);
                            let wait_refused = after.clutch_wait_refusals - before.clutch_wait_refusals;
                            let lay_held = at_season == 1 || waited == 1;
                            let said_held = matches!(pre, Some(LaySite::Held));
                            assert_eq!(said_held, lay_held, "{case}: the pass said {pre:?}, the laying step held her: {lay_held}");
                            assert_eq!(at_season, u64::from(expect == Expect::Season), "{case}: the season gate (expected {expect:?})");
                            assert_eq!(waited, u64::from(expect == Expect::ClutchWait), "{case}: the wait count moves one only while held for a full clutch (expected {expect:?})");
                            assert_eq!(wait_refused, waited, "{case}: the clutch-wait gate is counted when it holds");
                            assert_eq!(said_held, expect != Expect::Free, "{case}: the pass's answer {pre:?} (expected {expect:?})");
                            assert_eq!(after.clutches, 0, "{case}: no vine, no clutch");
                            tally[expect as usize] += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(tally.iter().all(|&n| n > 0), "non-vacuous: every outcome is swept ({tally:?}, season / clutch wait / free)");
}

// ---------------------------------------------------------------- R2: what the pass asks

/// **The pass's answer by the rule**: for a vine nester at the vine (the clock in the window,
/// one clutch a year) `Held` when her year's clutch is laid or she is saving for a full clutch,
/// a real vine site when she pays for the full clutch or her wait has run out (`== WAIT`);
/// `None`, held or not, with a retry running, her hold not met, or on a wall. A larva lineage
/// held is `Held`, free is a host answer. A shredder, held or free, makes no query.
#[test]
fn birth_query_pass_answers_held_none_or_a_site_by_the_rule() {
    let mut world = wall_world();
    into_window(&mut world);
    let flora = vine_flora(&world);
    let year = world.view().year().expect("a year").number;
    let laid = Season { year, litters: 1 };
    let none = Season::default();

    // The vine nester, clinging to the vine.
    let mut fauna = one_mother(Kind::Vine, 1, &world);
    cling(&mut fauna, &world);
    warm(&mut fauna, &world);
    let vine_site = |q: Option<LaySite>| matches!(q, Some(LaySite::Vine(Some(_))));
    set_mother(&mut fauna, reserve_for(3.0), 0, none);
    let q = ask(&fauna, &world, &flora);
    assert!(vine_site(q), "free, a full clutch paid: a vine site ({q:?})");
    set_mother(&mut fauna, reserve_for(3.0), 0, laid);
    let q = ask(&fauna, &world, &flora);
    assert!(matches!(q, Some(LaySite::Held)), "the year's clutch laid: Held ({q:?})");
    set_mother(&mut fauna, reserve_for(1.5), 0, none);
    let q = ask(&fauna, &world, &flora);
    assert!(matches!(q, Some(LaySite::Held)), "saving for a full clutch: Held ({q:?})");
    set_mother(&mut fauna, reserve_for(1.5), WAIT - 1, none);
    let q = ask(&fauna, &world, &flora);
    assert!(matches!(q, Some(LaySite::Held)), "one tick of the wait left: Held ({q:?})");
    set_mother(&mut fauna, reserve_for(1.5), WAIT, none);
    let q = ask(&fauna, &world, &flora);
    assert!(vine_site(q), "the wait run out: no longer held, a vine site ({q:?})");

    // No query, though the gates would hold her.
    let id = fauna.roster()[0].id;
    set_mother(&mut fauna, reserve_for(1.5), 0, laid);
    fauna.body_mut(id).reproduction.retry_ticks = 3;
    assert!(ask(&fauna, &world, &flora).is_none(), "a retry running: None");
    set_mother(&mut fauna, reserve_for(1.5), 0, laid);
    fauna.body_mut(id).reproduction.eligible_now = false;
    assert!(ask(&fauna, &world, &flora).is_none(), "her hold not met: None");
    set_mother(&mut fauna, reserve_for(1.5), 0, laid);
    {
        let mut a = fauna.body_mut(id);
        let from = a.site;
        a.mobility.climb = Some(WallClimb { ascending: true, from, to: Site { y: from.y + 1, ..from }, dir: (1, 0), progress_m: 0.1, rise_m: SV });
    }
    assert!(ask(&fauna, &world, &flora).is_none(), "on a wall: None");

    // A larva lineage on the plain, no vine.
    let bare = Flora::new(FloraConfig::default());
    let mut larva = one_mother(Kind::Larva, 1, &world);
    warm(&mut larva, &world);
    set_mother(&mut larva, reserve_for(1.5), 0, none);
    let q = ask(&larva, &world, &bare);
    assert!(matches!(q, Some(LaySite::Held)), "a larva layer saving for a full clutch: Held ({q:?})");
    set_mother(&mut larva, reserve_for(3.0), 0, laid);
    let q = ask(&larva, &world, &bare);
    assert!(matches!(q, Some(LaySite::Held)), "a larva layer whose year's clutch is laid: Held ({q:?})");
    set_mother(&mut larva, reserve_for(3.0), 0, none);
    let q = ask(&larva, &world, &bare);
    assert!(matches!(q, Some(LaySite::Larva(_))), "a free larva layer: her host search's answer ({q:?})");

    // A lineage that makes no site query.
    let mut shredder = one_mother(Kind::Litter, 1, &world);
    for (why, eggs, season) in [("held by her season", 3.0, laid), ("held for a full clutch", 1.5, none), ("free", 3.0, none)] {
        set_mother(&mut shredder, reserve_for(eggs), 0, season);
        let q = ask(&shredder, &world, &bare);
        assert!(q.is_none(), "a shredder {why}: None ({q:?})");
    }
}

// ---------------------------------------------------------------- R1: the gates, tick by tick

/// **A shut season keeps the wait; then the wait runs out and she lays what she can**, through
/// the births stage, at the vine. A mother paying for two eggs of a full three: outside her
/// window three stages wait on the season (the season-wait ledger moves, her wait count and
/// the clutch-wait tally do not); inside it she is held for the full clutch for exactly `WAIT`
/// stages (her count one more each), and on the next she lays her two eggs on the vine.
#[test]
fn birth_query_shut_season_keeps_the_wait_then_she_lays_what_she_can_when_it_runs_out() {
    let mut world = wall_world();
    let mut flora = vine_flora(&world);
    let mut fauna = one_mother(Kind::Vine, 1, &world);
    cling(&mut fauna, &world);
    set_mother(&mut fauna, reserve_for(2.5), 0, Season::default());
    assert!(!in_window(&world), "setup: the clock outside the window");
    let start = seen(&fauna);
    for t in 1..=3u64 {
        births_tick(&mut fauna, &world, &mut flora);
        let s = seen(&fauna);
        assert_eq!(s.season_waits, start.season_waits + t, "stage {t}: held by her season");
        assert_eq!(s.clutch_wait_ticks, 0, "stage {t}: the wait does not run while the season is shut");
        assert_eq!(s.clutch_wait_refusals, start.clutch_wait_refusals, "stage {t}: not counted at the clutch wait");
        assert_eq!(s.clutches, 0, "stage {t}: nothing laid");
    }

    into_window(&mut world);
    assert!(in_window(&world), "setup: the clock inside the window");
    let open = seen(&fauna);
    let reserve = animal(&fauna, fauna.roster()[0].id).reserve;
    for t in 1..=WAIT {
        births_tick(&mut fauna, &world, &mut flora);
        let s = seen(&fauna);
        assert_eq!(s.clutches, 0, "wait tick {t}: short of a full clutch, nothing laid");
        assert_eq!(s.clutch_wait_ticks, t, "wait tick {t}: her wait count");
        assert_eq!(s.clutch_wait_refusals, open.clutch_wait_refusals + t, "wait tick {t}: counted at the clutch wait");
        assert_eq!(s.season_waits, open.season_waits, "wait tick {t}: the season is open");
    }
    births_tick(&mut fauna, &world, &mut flora);
    let s = seen(&fauna);
    assert_eq!(s.clutches, 1, "the wait run out (count == WAIT): she lays");
    let c = &fauna.clutches[0];
    assert_eq!(c.count, 2, "what her reserve pays for: two eggs");
    assert!(c.face.is_some_and(|f| flora.view().cover.face(f).is_some()), "on a vine face ({:?})", c.face);
    let after = animal(&fauna, fauna.roster()[0].id);
    assert!((reserve - after.reserve - 2.0 * EGG).abs() < 1e-12, "two eggs paid: {} -> {}", reserve, after.reserve);
    assert_eq!(s.clutch_wait_refusals, open.clutch_wait_refusals + WAIT, "not held at the clutch wait on the laying stage");
}

// ---------------------------------------------------------------- R4: a held tick reads no site

/// **A held mother's stage does not depend on any site.** The same mother, clinging where the
/// vine is in one world and where there is none in the other, held by her season (the year's
/// clutch laid) and, separately, saving for a full clutch: the pass answers Held in both
/// worlds, and after one births stage her body, the season-wait ledger, the gate tallies and
/// the clutches are the same in both, with no clutch.
#[test]
fn birth_query_held_mother_ends_the_stage_alike_with_and_without_a_vine() {
    let mut world = wall_world();
    into_window(&mut world);
    let year = world.view().year().expect("a year").number;
    for (why, eggs, season) in [("her year's clutch laid", 3.0, Season { year, litters: 1 }), ("saving for a full clutch", 1.5, Season::default())] {
        let mut ends = Vec::new();
        for with_vine in [true, false] {
            let mut flora = if with_vine { vine_flora(&world) } else { Flora::new(FloraConfig::default()) };
            let mut fauna = one_mother(Kind::Vine, 1, &world);
            cling(&mut fauna, &world);
            warm(&mut fauna, &world);
            set_mother(&mut fauna, reserve_for(eggs), 0, season);
            let q = ask(&fauna, &world, &flora);
            assert!(matches!(q, Some(LaySite::Held)), "{why}, vine {with_vine}: the pass holds her ({q:?})");
            let before = seen(&fauna);
            births_tick(&mut fauna, &world, &mut flora);
            let after = seen(&fauna);
            assert_eq!(after.clutches, 0, "{why}, vine {with_vine}: no clutch");
            assert_eq!(after.site_refusals, before.site_refusals, "{why}, vine {with_vine}: never reached the site");
            assert_eq!(flora.view().cover.face(nest_face()).is_some(), with_vine, "fixture: the vine is where the case put it");
            let a = animal(&fauna, fauna.roster()[0].id);
            ends.push((format!("{a:?}"), after, fauna.lay_refusals_by_founder()[BW.index()]));
        }
        assert_eq!(ends[0], ends[1], "{why}: the stage ends alike with a vine in reach and without");
    }
}

/// **A mother not held lays on the vine at once** (the other half of R4, and R1's full
/// clutch): mid-wait (count 1) with a reserve paying exactly the full clutch, at the vine one
/// births stage lays the full clutch on the face the pass found; with no vine she is held at
/// the site and lays nothing, so the site does matter for a mother who is not held.
#[test]
fn birth_query_free_mother_lays_her_full_clutch_on_the_vine_at_once() {
    let world = wall_world();
    let reserve = reserve_for(f64::from(CLUTCH_MAX));
    for with_vine in [true, false] {
        let mut flora = if with_vine { vine_flora(&world) } else { Flora::new(FloraConfig::default()) };
        let mut fauna = one_mother(Kind::Vine, 0, &world);
        cling(&mut fauna, &world);
        warm(&mut fauna, &world);
        set_mother(&mut fauna, reserve, 1, Season::default());
        let q = ask(&fauna, &world, &flora);
        let before = seen(&fauna);
        births_tick(&mut fauna, &world, &mut flora);
        let after = seen(&fauna);
        assert_eq!(after.clutch_wait_refusals, before.clutch_wait_refusals, "vine {with_vine}: a full clutch paid is not held at the wait");
        if with_vine {
            let Some(LaySite::Vine(Some((face, _)))) = q else { panic!("setup: the pass finds a vine site ({q:?})") };
            assert_eq!(after.clutches, 1, "at the vine: laid at once");
            let c = &fauna.clutches[0];
            assert_eq!(c.count, CLUTCH_MAX, "the full clutch");
            assert_eq!(c.face, Some(face), "on the face the pass found");
            assert_eq!(fauna.ledger.vine_clutches_by_founder[BW.index()], 1);
            let a = animal(&fauna, fauna.roster()[0].id);
            assert!((reserve - a.reserve - f64::from(CLUTCH_MAX) * EGG).abs() < 1e-12, "the full clutch paid");
        } else {
            assert!(matches!(q, Some(LaySite::Vine(None))), "setup: no vine, no site ({q:?})");
            assert_eq!(after.clutches, 0, "no vine: nothing laid");
            assert_eq!(after.site_refusals, before.site_refusals + 1, "no vine: held at the site");
        }
    }
}
