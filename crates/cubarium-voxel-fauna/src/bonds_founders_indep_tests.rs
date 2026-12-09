//! **BONDS-FOUNDERS, the independent pass** (`/build/scratch/BONDS/brief-founders-tests.md`;
//! Wrysk 2026-12-05: Veilhound founders arrive as "young adults like a dispersing pair").
//!
//! A grown Veilhound founder's age lies in `[pack.founder_age_min, pack.founder_age_max]` ×
//! `pack.independence_age_s`. Age is not stored: every arrival starts at `age_ticks` 0, so a
//! founder's age shows as the life it lacks, (the whole lifespan a newborn of the same
//! identity would draw) − (its remaining `lifespan_ticks`). The newborn draw is
//! [`crate::draw_lifespan_ticks`] with `arriving` false on the body's id and
//! [`crate::lifespan_salt`] of the site and tick it appeared at.
//!
//! Every case sets its own knobs: a lifespan median of [`MEDIAN_S`], newborn draws between
//! half and twice it, an independence age of [`INDEP_S`] (far below the shortest whole life,
//! so no remaining life is clipped to one tick), and the band it names. The steady-population
//! draw the band replaces would give ages anywhere from about 0 to twice the median, so any
//! case reading that draw falls far outside a band of a few thousand seconds.
//!
//! Tolerance: both lifespans are whole ticks rounded from seconds, so the age read back lies
//! within one tick ([`crate::DT`]) of the age drawn.

use crate::{
    draw_lifespan_ticks, lifespan_salt, Animal, ArrivalAge, BodySpec, BodyStage, Command, Fauna, FaunaConfig, Founder,
    Group, Placed, Spot, StartingStores, DT,
};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
/// The grazer whose life must not follow the Veilhound's knobs.
const GRAZER: Founder = Founder::Browser;
const FLOOR: u32 = 2;
const W: u32 = 40;
const D: u32 = 12;
/// Every lineage's lifespan median in these cases, seconds.
const MEDIAN_S: f64 = 50_000.0;
/// The Veilhound's independence age in these cases, seconds.
const INDEP_S: f64 = 1_000.0;
/// One tick's rounding on either lifespan, and float slack.
const TOL_S: f64 = 1.01 * DT;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: FLOOR, z }
}

/// A flat soil plain 20 m × 6 m at 0.5 m voxels, no day clock.
fn plain() -> World {
    let mut cfg = VoxelConfig {
        width: W,
        height: 16,
        depth: D,
        voxel_m: 0.5,
        seed: 4_211,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    };
    cfg.climate.bio_year_days = 10.0;
    let mut w = World::empty(cfg);
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=FLOOR {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The cases' knobs, the Veilhound's founder band `[lo, hi]` × [`INDEP_S`].
fn config(lo: f64, hi: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founding.clearance_margin_m = 0.0;
    (c.route_clearance_m, c.route_line_clearance_m) = (0.0, 0.0);
    c.life.lifespan_shape = 3.0;
    c.life.lifespan_draw_min = 0.5;
    c.life.lifespan_draw_max = 2.0;
    c.life.arriving_age_min = 0.2;
    for f in [VH, GRAZER] {
        c.founders[f.index()].core.lifespan_median_s = MEDIAN_S;
    }
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    pk.independence_age_s = INDEP_S;
    pk.founder_age_min = lo;
    pk.founder_age_max = hi;
    // VH-AGES: every founder in the young band here (the old share has its own cases).
    pk.founder_old_share = 0.0;
    c.founders[VH.index()].pack = Some(pk);
    c
}

fn fauna(lo: f64, hi: f64) -> Fauna {
    let mut f = Fauna::new(config(lo, hi));
    f.set_births_enabled(false);
    f.tick = 3_001;
    f
}

fn body(f: &Fauna, id: u64) -> Animal {
    f.animals().iter().find(|a| a.id == id).expect("in the roster").clone()
}

/// The whole lifespan, ticks, a newborn with body `a`'s identity would draw: its id, and the
/// site and tick it appeared at (`tick`: the clock at its placement).
fn newborn_ticks(f: &Fauna, a: &Animal, tick: u64) -> u64 {
    let sc = f.config().founder(a.founder.expect("a founder lineage")).core;
    draw_lifespan_ticks(&f.config().life, sc.lifespan_median_s, a.id, lifespan_salt(a.site, tick), false)
}

/// Body `a`'s age at arrival, seconds: the newborn's whole life less its remaining life.
fn arrival_age_s(f: &Fauna, a: &Animal, tick: u64) -> f64 {
    let whole = newborn_ticks(f, a, tick);
    assert!(
        whole as f64 * DT > 10.0 * INDEP_S,
        "fixture: body {}'s whole life {} s is far above the band, so nothing is clipped",
        a.id,
        whole as f64 * DT
    );
    (whole as f64 - a.lifespan_ticks as f64) * DT
}

/// A grown founder of `founder` introduced on `at` with full stores: its id.
fn introduce(f: &mut Fauna, w: &World, founder: Founder, at: Site) -> u64 {
    assert!(
        f.apply(w, Command::IntroduceFounderOnFace { site: at, founder, stores: StartingStores::FULL, heading_rad: 0.0 }),
        "fixture: a {founder:?} introduced on {at:?}"
    );
    let a = f.animals().last().expect("just introduced").clone();
    assert_eq!((a.site, a.age_ticks), (at, 0), "fixture: it stands where placed and starts at age 0");
    a.id
}

/// `n` grown Veilhounds introduced on distinct sites (distinct ids and salts): their ages.
fn ages_of_founders(f: &mut Fauna, w: &World, n: u32) -> Vec<f64> {
    let tick = f.tick;
    (0..n)
        .map(|k| {
            // Rows of 13 along x, three voxels apart; rows three voxels apart along z.
            let id = introduce(f, w, VH, site(1 + 3 * (k % 13), 1 + 3 * (k / 13)));
            arrival_age_s(f, &body(f, id), tick)
        })
        .collect()
}

// ------------------------------------------------------------------ 1. arrives in the band

/// **Requirement 1**: with the band one age `A` (min = max), every grown founder's remaining
/// life is its newborn draw less exactly `A × independence age`; with the band at 0, its
/// remaining life is the newborn's whole draw. Many founders, so many ids and salts.
#[test]
fn a_one_age_band_takes_exactly_that_age_off_every_founders_newborn_life() {
    let w = plain();
    for a in [0.0, 1.25, 3.0] {
        let mut f = fauna(a, a);
        let ages = ages_of_founders(&mut f, &w, 12);
        for (k, age) in ages.iter().enumerate() {
            assert!(
                (age - a * INDEP_S).abs() <= TOL_S,
                "band {a} x {INDEP_S} s: founder {k} arrived {age} s old, not {} s",
                a * INDEP_S
            );
        }
    }
}

/// **Requirement 1, the pack founding**: every member of a pack founded at a den (the world's
/// stock: [`Command::FoundPack`]) arrives at the band's age.
#[test]
fn every_member_of_a_founded_pack_arrives_at_the_band_age() {
    let w = plain();
    let a = 2.0;
    let mut cfg = config(a, a);
    let mut pk = cfg.founders[VH.index()].pack.expect("pack table");
    pk.pack_size = 4;
    cfg.founders[VH.index()].pack = Some(pk);
    let mut f = Fauna::new(cfg);
    f.set_births_enabled(false);
    f.tick = 3_001;
    let tick = f.tick;
    assert!(
        f.apply(&w, Command::FoundPack { den: site(20, 6), founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }),
        "fixture: the pack is founded"
    );
    let members: Vec<Animal> = f.animals().iter().filter(|b| b.founder == Some(VH)).cloned().collect();
    assert_eq!(members.len(), 4, "fixture: a pack of four");
    for m in &members {
        let age = arrival_age_s(&f, m, tick);
        assert!((age - a * INDEP_S).abs() <= TOL_S, "pack member {} arrived {age} s old, not {} s", m.id, a * INDEP_S);
    }
}

/// **Requirement 1, the edit placement**: a grown Veilhound summoned at the default arrival
/// age ([`ArrivalAge::Mixed`]) arrives in the band.
#[test]
fn a_summoned_grown_veilhound_arrives_at_the_band_age() {
    let w = plain();
    let flora = Flora::new(FloraConfig::default());
    let a = 1.75;
    let mut f = fauna(a, a);
    let tick = f.tick;
    let placed = f.place_body(&w, &flora, VH, Spot::Face(site(20, 6)), BodySpec { group: Group::New, ..BodySpec::default() });
    let Ok(Placed::Body { id, .. }) = placed else { panic!("fixture: the summon is refused: {placed:?}") };
    let b = body(&f, id);
    assert!(b.body >= f.config().founder(VH).core.birth_body, "fixture: a grown body");
    let age = arrival_age_s(&f, &b, tick);
    assert!((age - a * INDEP_S).abs() <= TOL_S, "a summoned grown Veilhound arrived {age} s old, not {} s", a * INDEP_S);
}

/// **Requirement 1, "every" grown founder**: a grown Veilhound summoned as a **young adult**
/// ([`ArrivalAge::Young`]) is a founder too, so it arrives in the band as well. (Ambiguous in
/// the brief: the summon's young-adult age is its own knob, `life.arriving_age_min` medians,
/// which these cases set to 10 000 s, far outside the band.)
#[test]
fn a_summoned_young_adult_veilhound_arrives_at_the_band_age() {
    let w = plain();
    let flora = Flora::new(FloraConfig::default());
    let a = 1.75;
    let mut f = fauna(a, a);
    let tick = f.tick;
    let spec = BodySpec { group: Group::New, age: ArrivalAge::Young, ..BodySpec::default() };
    let placed = f.place_body(&w, &flora, VH, Spot::Face(site(20, 6)), spec);
    let Ok(Placed::Body { id, .. }) = placed else { panic!("fixture: the summon is refused: {placed:?}") };
    let age = arrival_age_s(&f, &body(&f, id), tick);
    assert!((age - a * INDEP_S).abs() <= TOL_S, "a young-adult Veilhound summon arrived {age} s old, not {} s", a * INDEP_S);
}

// ------------------------------------------------------------------ 2. no settled-population spread

/// **Requirement 2**: across 40 founders with a narrow band `[1.0, 1.1]`, every age lies in
/// the band and their spread is no wider than it. (The steady population's draw would spread
/// them over tens of thousands of seconds.)
#[test]
fn founders_ages_stay_inside_a_narrow_band() {
    let w = plain();
    let (lo, hi) = (1.0, 1.1);
    let mut f = fauna(lo, hi);
    let ages = ages_of_founders(&mut f, &w, 40);
    for (k, age) in ages.iter().enumerate() {
        assert!(
            *age >= lo * INDEP_S - TOL_S && *age <= hi * INDEP_S + TOL_S,
            "founder {k} arrived {age} s old, outside [{}, {}] s",
            lo * INDEP_S,
            hi * INDEP_S
        );
    }
    let (min, max) = ages.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
    assert!(max - min <= (hi - lo) * INDEP_S + 2.0 * TOL_S, "the founders' ages spread {} s, wider than the band", max - min);
}

// ------------------------------------------------------------------ 3. other lineages unchanged

/// **Requirement 3**: a grazer founder introduced at the same place, tick and id draws the same
/// remaining life whatever the Veilhound's band is.
#[test]
fn a_grazer_founders_life_does_not_follow_the_veilhound_band() {
    let w = plain();
    let at = site(12, 5);
    let lives: Vec<u64> = [(0.0, 0.0), (1.0, 1.5), (8.0, 9.0)]
        .iter()
        .map(|&(lo, hi)| {
            let mut f = fauna(lo, hi);
            let id = introduce(&mut f, &w, GRAZER, at);
            assert_eq!(id, 0, "fixture: the same id in every world");
            body(&f, id).lifespan_ticks
        })
        .collect();
    assert!(lives.iter().all(|&l| l == lives[0]), "the grazer's remaining life moved with the Veilhound band: {lives:?}");
}

// ------------------------------------------------------------------ 4. a pup keeps a newborn's life

/// **Requirement 4**: a Veilhound placed as a pup (under its grown body, by the founder
/// introduction or a juvenile summon) keeps a newborn's whole life, with a band that would
/// take 2 500 s off a grown one.
#[test]
fn a_placed_pup_keeps_a_newborns_whole_life() {
    let w = plain();
    let flora = Flora::new(FloraConfig::default());
    let a = 2.5;
    let mut f = fauna(a, a);
    let core = f.config().founder(VH).core;
    assert!(core.body_min < core.birth_body, "fixture: a pup's body lies below the grown body");
    let tick = f.tick;
    let pup_body = 0.5 * (core.body_min + core.birth_body);
    let stores = StartingStores { body: pup_body / core.body_max, reserve: 0.5 };
    let at = site(8, 5);
    assert!(f.apply(&w, Command::IntroduceFounderOnFace { site: at, founder: VH, stores, heading_rad: 0.0 }), "fixture: a pup introduced");
    let pup = f.animals().last().expect("just introduced").clone();
    assert!(pup.body < core.birth_body, "fixture: the introduced body is a pup");
    assert_eq!(pup.lifespan_ticks, newborn_ticks(&f, &pup, tick), "an introduced pup lost part of a newborn's life");

    // A juvenile summon joins a grown body as its young (it cannot found a group).
    let parent = introduce(&mut f, &w, VH, site(28, 5));
    let spec = BodySpec { stage: BodyStage::Juvenile, group: Group::Join(parent), ..BodySpec::default() };
    let placed = f.place_body(&w, &flora, VH, Spot::Face(site(30, 5)), spec);
    let Ok(Placed::Body { id, .. }) = placed else { panic!("fixture: the juvenile summon is refused: {placed:?}") };
    let young = body(&f, id);
    assert!(young.body < core.birth_body, "fixture: the summoned juvenile is a pup");
    assert_eq!(young.lifespan_ticks, newborn_ticks(&f, &young, tick), "a summoned pup lost part of a newborn's life");
}

// ------------------------------------------------------------------ 5. age does not bar breeding

/// **Requirement 5**: a founded pair at the band's low end (min = max = 1.0, the age a pup
/// joins its pack) may conceive at once: the better fed (here the lower id, both full) is
/// ready with its mate at the conception gate [`crate::bonded::pair_ready`]. The season,
/// litter interval and funding gates are not read here.
#[test]
fn a_founded_pair_at_the_low_end_of_the_band_may_conceive() {
    let w = plain();
    let mut cfg = config(1.0, 1.0);
    let mut pk = cfg.founders[VH.index()].pack.expect("pack table");
    pk.pack_size = 2;
    cfg.founders[VH.index()].pack = Some(pk);
    let mut f = Fauna::new(cfg);
    f.set_births_enabled(false);
    f.tick = 3_001;
    let tick = f.tick;
    assert!(
        f.apply(&w, Command::FoundPack { den: site(20, 6), founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }),
        "fixture: the pair is founded"
    );
    let ids: Vec<u64> = f.animals().iter().map(|b| b.id).collect();
    assert_eq!(ids.len(), 2, "fixture: a pair");
    for &id in &ids {
        let age = arrival_age_s(&f, &body(&f, id), tick);
        assert!((age - INDEP_S).abs() <= TOL_S, "fixture: founder {id} arrived {age} s old, at the band's low end");
    }
    let (lo, hi) = (ids[0].min(ids[1]), ids[0].max(ids[1]));
    let i = f.animals().iter().position(|b| b.id == lo).expect("in the roster");
    assert_eq!(crate::bonded::pair_ready(&f, i), Some(hi), "a just-founded pair at the band's low end is not ready to conceive");
}

// ------------------------------------------------------------------ 6. save and load

/// **Requirement 6**: a save and load keeps every founder's remaining life (and its age at
/// 0), and the band itself: a founder arriving after the load is still aged by it.
#[test]
fn a_save_and_load_keeps_each_founders_remaining_life_and_the_band() {
    let w = plain();
    let a = 2.0;
    let mut f = fauna(a, a);
    let tick = f.tick;
    let ids: Vec<u64> = (0..6).map(|k| introduce(&mut f, &w, VH, site(3 + 5 * k, 4))).collect();
    let before: Vec<(u64, u64, u64)> = ids
        .iter()
        .map(|&id| {
            let b = body(&f, id);
            assert!(b.lifespan_ticks < newborn_ticks(&f, &b, tick), "fixture: founder {id} lacks part of a newborn's life");
            (id, b.lifespan_ticks, b.age_ticks)
        })
        .collect();
    let mut g = Fauna::load(&f.save()).expect("the layer round-trips");
    let after: Vec<(u64, u64, u64)> = ids
        .iter()
        .map(|&id| {
            let b = body(&g, id);
            (id, b.lifespan_ticks, b.age_ticks)
        })
        .collect();
    assert_eq!(after, before, "a founder's remaining life or age changed across a save and load");

    g.set_births_enabled(false);
    let tick = g.tick;
    let late = introduce(&mut g, &w, VH, site(20, 9));
    let age = arrival_age_s(&g, &body(&g, late), tick);
    assert!((age - a * INDEP_S).abs() <= TOL_S, "a founder arriving after the load is {age} s old, not the band's {} s", a * INDEP_S);
}
