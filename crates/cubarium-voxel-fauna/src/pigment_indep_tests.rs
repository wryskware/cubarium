//! **BELLWING-PIGMENT, the independent pass.** The bellwing takes its colour from the nectar
//! it drinks. Every expectation here comes from the requirement, by hand, not from the code:
//!
//! - a plant species' nectar carries at most one pigment at a strength;
//! - a body carries one amount per pigment in `[0, 1]`, 0 when it arrives;
//! - a sip closes the missing amount `1 − p` by `exp(−gain · strength · nectar / body)`, so two
//!   sips of `n` equal one of `2n`, no sip passes 1, and one pigment's sip leaves the other;
//! - every pigment halves in one half-life whatever the step; a half-life of 0 or less is no
//!   fade; fade never goes below 0;
//! - taking pigment up changes nothing else: gain 0 and gain > 0 differ only in pigment;
//! - only the bellwing takes pigment up;
//! - pigment is saved by pigment name, and a record without it loads 0.
//!
//! "Body size" is read as the lineage's adult structure (`core.body_max`), the commit's reading;
//! the hand cases of the pure law use their own explicit body. Every test sets its own gain,
//! half-life, pigment and strength: none of the shipped defaults is pinned. A child of the
//! flight tests, for their bellwing and bloomcrown fixtures.

use super::{BW, EAST, SURFACE, aloft, animal, blooming, centre, clock_at, config, crown_top, fly, plain, plain_with, stand_nectar, steps};
use crate::pigment::{self, Pigment, PigmentUptake, Pigments};
use crate::{Animal, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::DT;
use cubarium_voxel::statecodec;
use cubarium_voxel_flora::{Flora, FloraConfig};

const NONE: Pigments = [0.0; Pigment::COUNT];

fn mag() -> usize {
    Pigment::Magenta.index()
}

fn amb() -> usize {
    Pigment::Amber.index()
}

/// Amounts with magenta `m` and amber `a`, by each pigment's own slot.
fn amounts(m: f32, a: f32) -> Pigments {
    let mut p = NONE;
    p[mag()] = m;
    p[amb()] = a;
    p
}

/// A record's fields, as the save codec wrote them (a map by field name).
fn fields(v: &mut ciborium::Value) -> &mut Vec<(ciborium::Value, ciborium::Value)> {
    let ciborium::Value::Map(m) = v else { panic!("fixture: a record is a map") };
    m
}

fn close(got: f32, want: f64, tol: f64, what: &str) {
    let got = f64::from(got);
    assert!((got - want).abs() <= tol, "{what}: got {got}, want {want} (tolerance {tol})");
}

// ------------------------------------------------------------------ the sip's law, by hand

/// **A sip closes the missing amount by `exp(−gain · strength · nectar / body)`** (hand
/// worked). Gain 2, strength 0.5, body 1, nectar ln 2: the exponent is ln 2, so the missing
/// amount halves: 0 → 0.5, then 0.5 → 0.75. The same nectar drunk by a body twice the size
/// closes only `1 − 2^−½` (0.29289); twice the strength and half the nectar is the first case.
/// The tolerance 1e-6 is a few f32 steps at these values (the amount is stored as f32).
///
/// Catches: a linear gain (`p += x` would give 0.693 then 1.386 → clamped 1); a missing
/// strength or body factor (0.75 / 0.5 for the bigger body); the gain read from a constant
/// instead of the uptake it is given.
#[test]
fn a_sip_closes_the_missing_amount_by_the_exponential_law_hand_worked() {
    let ln2 = std::f64::consts::LN_2;
    let up = PigmentUptake { gain: 2.0, half_life_s: 0.0 };
    let mut a = NONE;
    pigment::gain(&mut a, Some(Pigment::Magenta), 0.5, ln2, 1.0, &up);
    close(a[mag()], 0.5, 1e-6, "one sip of exponent ln 2 halves the missing amount");
    pigment::gain(&mut a, Some(Pigment::Magenta), 0.5, ln2, 1.0, &up);
    close(a[mag()], 0.75, 1e-6, "a second one halves it again");

    let mut big = NONE;
    pigment::gain(&mut big, Some(Pigment::Magenta), 0.5, ln2, 2.0, &up);
    close(big[mag()], 1.0 - 0.5f64.sqrt(), 1e-6, "twice the body: exponent ln 2 / 2");

    let mut strong = NONE;
    pigment::gain(&mut strong, Some(Pigment::Magenta), 1.0, ln2 / 2.0, 1.0, &up);
    close(strong[mag()], 0.5, 1e-6, "twice the strength, half the nectar: the same exponent");
}

/// **Two sips of `n` leave what one sip of `2n` leaves, every sip rises, and none passes 1.**
/// Over starting amounts 0, 0.2, 0.9 and sips 0.01, 0.3, 2 (gain 1.5, strength 0.7, body 0.4).
/// The tolerance 3e-7 is two f32 roundings of values below 1 (the two-sip path stores once
/// more). Then a sip of 1e9 from 0.2 and a thousand sips of 1 from 0 stay in `[0, 1]` and end
/// within 1e-6 of 1.
///
/// Catches: a first-order step `p += (1 − p)·x` (two sips of 0.01 from 0.2 differ from one of
/// 0.02 by about 7e-4); a gain that does not saturate (`p += x` passes 1 on the big sip).
#[test]
fn two_sips_of_n_equal_one_sip_of_2n_and_no_sip_passes_one() {
    let up = PigmentUptake { gain: 1.5, half_life_s: 0.0 };
    let (s, body) = (0.7, 0.4);
    for p0 in [0.0f32, 0.2, 0.9] {
        for n in [0.01, 0.3, 2.0] {
            let mut two = amounts(p0, 0.0);
            pigment::gain(&mut two, Some(Pigment::Magenta), s, n, body, &up);
            let after_one = two[mag()];
            pigment::gain(&mut two, Some(Pigment::Magenta), s, n, body, &up);
            let mut one = amounts(p0, 0.0);
            pigment::gain(&mut one, Some(Pigment::Magenta), s, 2.0 * n, body, &up);
            assert!(after_one > p0, "a sip of {n} from {p0} rises: {after_one}");
            close(two[mag()], f64::from(one[mag()]), 3e-7, &format!("two sips of {n} against one of {} from {p0}", 2.0 * n));
            assert!(one[mag()] <= 1.0 && two[mag()] <= 1.0, "from {p0}, sip {n}: {} / {}", one[mag()], two[mag()]);
        }
    }
    let mut flood = amounts(0.2, 0.0);
    pigment::gain(&mut flood, Some(Pigment::Magenta), s, 1e9, body, &up);
    assert!(flood[mag()] <= 1.0, "a flood of nectar passes 1: {}", flood[mag()]);
    close(flood[mag()], 1.0, 1e-6, "a flood of nectar saturates");
    let mut many = NONE;
    for k in 0..1000 {
        pigment::gain(&mut many, Some(Pigment::Magenta), s, 1.0, body, &up);
        assert!((0.0..=1.0).contains(&many[mag()]), "sip {k}: {}", many[mag()]);
    }
    close(many[mag()], 1.0, 1e-6, "a thousand sips saturate");
}

/// **One pigment's sip leaves the other, and no pigment, no strength, no gain or no nectar
/// adds nothing.** From magenta 0.3 and amber 0.6 (exact as f32): a magenta sip raises magenta
/// and leaves amber at exactly 0.6, an amber sip the reverse; each "nothing" case leaves both.
///
/// Catches: amber written into the magenta slot (or both slots, or the slots swapped); a
/// strength of 0 treated as full; a missing pigment defaulting to one.
#[test]
fn a_pigments_sip_leaves_the_other_and_nothing_adds_nothing() {
    assert_ne!(mag(), amb(), "two pigments, two slots");
    let up = PigmentUptake { gain: 4.0, half_life_s: 0.0 };
    let start = amounts(0.3, 0.6);

    let mut m = start;
    pigment::gain(&mut m, Some(Pigment::Magenta), 1.0, 0.5, 1.0, &up);
    assert!(m[mag()] > 0.3, "magenta rose: {}", m[mag()]);
    assert_eq!(m[amb()], 0.6, "a magenta sip leaves amber");

    let mut a = start;
    pigment::gain(&mut a, Some(Pigment::Amber), 1.0, 0.5, 1.0, &up);
    assert!(a[amb()] > 0.6, "amber rose: {}", a[amb()]);
    assert_eq!(a[mag()], 0.3, "an amber sip leaves magenta");

    let off = PigmentUptake { gain: 0.0, half_life_s: 0.0 };
    for (what, p, strength, nectar, uptake) in [
        ("no pigment", None, 1.0, 0.5, up),
        ("strength 0", Some(Pigment::Magenta), 0.0, 0.5, up),
        ("gain 0", Some(Pigment::Amber), 1.0, 0.5, off),
        ("no nectar", Some(Pigment::Magenta), 1.0, 0.0, up),
    ] {
        let mut x = start;
        pigment::gain(&mut x, p, strength, nectar, 1.0, &uptake);
        assert_eq!(x, start, "{what} adds nothing");
    }
}

// ------------------------------------------------------------------ the fade's law

/// **One half-life halves every pigment whatever the step; a half-life of 0 or less is no
/// fade; fade never goes below 0.** A half-life of 1234.5 s (explicit) cut into 1, 7, 20 and
/// 1000 steps, each step's share applied in turn to magenta 0.8 and amber 0.4: 0.4 and 0.2.
/// The relative tolerance grows with the steps, 1e-6 + 3e-7·k: each step rounds the share and
/// the product to f32 (about 6e-8 each), so 1000 steps may drift by about 1.2e-4.
///
/// Catches: the fade applied per call without scaling by the step (0.5 per step: 0.8 → 0.006
/// after 7); a linear share `1 − dt/h` (1000 steps leave 0.37 of it, not a half); an e-folding
/// time read as the half-life (0.37); a half-life of 0 dividing by zero or wiping the pigment.
#[test]
fn one_half_life_halves_every_pigment_whatever_the_step() {
    let h = 1234.5;
    for k in [1u32, 7, 20, 1000] {
        let kept = pigment::kept(h, h / f64::from(k));
        let mut p = amounts(0.8, 0.4);
        for _ in 0..k {
            pigment::fade(&mut p, kept);
        }
        let tol = 1e-6 + 3e-7 * f64::from(k);
        close(p[mag()], f64::from(0.8f32) * 0.5, tol * 0.4, &format!("magenta after {k} steps of one half-life"));
        close(p[amb()], f64::from(0.4f32) * 0.5, tol * 0.2, &format!("amber after {k} steps of one half-life"));
    }
    for h in [0.0, -5.0] {
        let kept = pigment::kept(h, 0.05);
        assert_eq!(kept, 1.0, "a half-life of {h} keeps all");
        let mut p = amounts(0.8, 0.4);
        pigment::fade(&mut p, kept);
        assert_eq!(p, amounts(0.8, 0.4), "a half-life of {h} fades nothing");
    }
    let mut p = amounts(0.0, 1e-30);
    let kept = pigment::kept(1.0, 1e9);
    for _ in 0..3 {
        pigment::fade(&mut p, kept);
    }
    assert!(p.iter().all(|&x| x >= 0.0 && x.is_finite()), "fade went below 0 or broke: {p:?}");
}

/// **Only the bellwing takes pigment up.** In the shipped config every lineage but the
/// bellwing has no gain (any amount of nectar leaves it at 0), and the bellwing has some.
/// Not a pinned number: only the sign the requirement names.
///
/// Catches: the uptake given to every lineage, or to none (the bellwing left at the default).
#[test]
fn only_the_bellwing_takes_pigment_up() {
    let c = FaunaConfig::default();
    for f in Founder::ALL {
        let g = c.founder(f).pigment.gain;
        if f == BW {
            assert!(g > 0.0, "the bellwing takes pigment up: gain {g}");
        } else {
            assert_eq!(g, 0.0, "{} takes no pigment up", f.name());
        }
    }
}

// ------------------------------------------------------------------ in the world

/// What a bloomcrown sip run left: each tick's bodies with their pigment masked and their
/// books, each tick's plants, the nectar eaten, the sips, the bellwing's pigment at the end
/// and the lineage's adult structure.
struct SipRun {
    ticks: Vec<String>,
    plants: Vec<Vec<u8>>,
    eaten: f64,
    sips: u64,
    pigment: Pigments,
    body_max: f64,
}

/// A hungry bellwing put 0.3 m over a blooming bloomcrown, holding `feed` and descending, for
/// 60 ticks (the flight tests' sip scene), with the bellwing's uptake `gain` and no fade, and
/// the bloomcrown's nectar carrying `pigment` at `strength` (explicit, whatever it ships with).
fn sip_run(gain: f64, pigment: Option<Pigment>, strength: f64) -> SipRun {
    let mut world = plain_with(config(16, 20, 8, clock_at(12.0)));
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.bloomcrown.nectar_pigment = pigment;
    fc.bloomcrown.nectar_pigment_strength = strength;
    let mut flora = Flora::new(fc);
    let site = blooming(&mut flora, &mut world, 8, 4, 60);
    assert!(stand_nectar(&flora, site) > 0.0, "fixture: the bloomcrown holds nectar");
    let top = crown_top(&flora, site);

    let mut c = FaunaConfig::default();
    c.founders[BW.index()].pigment = PigmentUptake { gain, half_life_s: 0.0 };
    let mut fauna = Fauna::new(c);
    let body_max = fauna.config().founder(BW).core.body_max;
    let (x, z) = centre(8, 4);
    let id = aloft(&mut fauna, &world, x, z, top + 0.3, EAST, StartingStores::HUNGRY);
    assert_eq!(animal(&fauna, id).pigment, NONE, "a body arrives with no pigment");
    fly(&mut fauna, id, 0.0, 1.0, -1.0);
    let mut ticks = Vec::new();
    let mut plants = Vec::new();
    for _ in 0..60 {
        fauna.step(&world, &mut flora);
        let bodies: Vec<String> = fauna
            .animals()
            .iter()
            .map(|a| {
                let mut a: Animal = *a;
                a.pigment = NONE;
                format!("{a:?}")
            })
            .collect();
        ticks.push(format!("{bodies:?}\n{:?}", fauna.view().ledger));
        plants.push(cubarium_voxel_flora::snapshot::encode(&flora));
    }
    let l = &fauna.view().ledger;
    SipRun {
        ticks,
        plants,
        eaten: l.eaten_by_food[Food::Nectar.index()],
        sips: l.bites_by_founder_food[BW.index()][Food::Nectar.index()],
        pigment: animal(&fauna, id).pigment,
        body_max,
    }
}

/// **Taking pigment up changes nothing but the pigment.** The sip scene with gain 0 and with
/// gain 5 (both explicit, no fade), the bloomcrown's nectar magenta at full strength: tick by
/// tick the bodies (pigment masked: energy, stores, gut, pose, everything else), the animal
/// books and the plants (their nectar and books) are identical. Gain 0 leaves no pigment; gain
/// 5 leaves some magenta and no amber.
///
/// Catches: the pigment gain taking from the nectar, the bite or an energy book; pigment
/// written into a field that steers the body; a gain-0 lineage still taking pigment up; a
/// magenta sip leaking into amber in the world's own sip path.
#[test]
fn taking_pigment_up_changes_nothing_but_the_pigment() {
    let off = sip_run(0.0, Some(Pigment::Magenta), 1.0);
    let on = sip_run(5.0, Some(Pigment::Magenta), 1.0);
    assert!(off.sips >= 1, "fixture: it sipped ({} sips)", off.sips);
    assert_eq!(off.pigment, NONE, "gain 0 takes no pigment up");
    assert!(on.pigment[mag()] > 0.0, "gain 5 took magenta up: {:?}", on.pigment);
    assert_eq!(on.pigment[amb()], 0.0, "magenta nectar adds no amber");
    assert_eq!(on.ticks.len(), off.ticks.len());
    for (t, (a, b)) in on.ticks.iter().zip(&off.ticks).enumerate() {
        assert!(a == b, "tick {t}: the bodies or the books differ with pigment taken up\n on: {a}\noff: {b}");
    }
    for (t, (a, b)) in on.plants.iter().zip(&off.plants).enumerate() {
        assert!(a == b, "tick {t}: the plants differ with pigment taken up");
    }
}

/// **The configured gain and the plant's own pigment and strength set the amount.** The
/// bloomcrown is configured to carry *amber* at strength 0.5 (not what it ships with). A gain-0
/// run measures the nectar the bellwing drinks, `E`, and the lineage's adult structure `B`;
/// with the gain set to `g = ln 2 · B / (0.5 · E)` the same run (pigment changes nothing else)
/// sums to one sip of exponent ln 2 by the two-sips law, so it must end at amber 0.5 and
/// magenta 0. Strength 0, or no pigment, at that gain leaves none. The tolerance 1e-5 covers
/// one f32 rounding per sip (under 3e-8 each) over at most 60 sips.
///
/// Catches: the gain read from the bellwing's built-in number instead of the config; the
/// plant's pigment taken from its species name instead of its config (magenta would rise);
/// a strength left out or applied twice; a sip path (planned or not) that drinks nectar without
/// the pigment, or books pigment for nectar it did not drink.
#[test]
fn the_configured_gain_and_the_plants_pigment_and_strength_set_the_amount() {
    let s = 0.5;
    let probe = sip_run(0.0, Some(Pigment::Amber), s);
    assert!(probe.eaten > 0.0 && probe.sips >= 1, "fixture: it drank ({} over {} sips)", probe.eaten, probe.sips);
    let g = std::f64::consts::LN_2 * probe.body_max / (s * probe.eaten);
    let run = sip_run(g, Some(Pigment::Amber), s);
    assert_eq!(run.eaten, probe.eaten, "the gain changed the nectar drunk");
    close(run.pigment[amb()], 0.5, 1e-5, &format!("amber after {} of nectar over {} sips at gain {g}", run.eaten, run.sips));
    assert_eq!(run.pigment[mag()], 0.0, "amber nectar adds no magenta");

    let weak = sip_run(g, Some(Pigment::Amber), 0.0);
    assert!(weak.sips >= 1, "fixture: it sipped");
    assert_eq!(weak.pigment, NONE, "strength 0 adds nothing");
    let plain_nectar = sip_run(g, None, 1.0);
    assert!(plain_nectar.sips >= 1, "fixture: it sipped");
    assert_eq!(plain_nectar.pigment, NONE, "nectar with no pigment adds nothing");
}

/// **A bellwing's pigment halves in one configured half-life of ticks, and holds without
/// one.** A fed bellwing over a bare plain (no plant, so no sip) given magenta 0.8 and amber 0.4,
/// with its lineage's half-life set to 40 ticks: after 40 ticks 0.4 and 0.2, after 80 0.2 and
/// 0.1. With a half-life of 0 or −1 s they hold. The relative tolerance 1e-4 covers 80 f32
/// multiplications by a rounded share (about 1.2e-7 each, 1e-5 in all).
///
/// Catches: the fade not run each tick, run twice a tick, or scaled by a second rather than the
/// tick; the fade read from another lineage's (or the built-in) half-life; the fade skipped for
/// a body the maintenance pass otherwise passes over.
#[test]
fn a_bellwings_pigment_halves_in_one_configured_half_life_of_ticks() {
    const N: usize = 40;
    for (half_life_s, f) in [(N as f64 * DT, 0.5), (0.0, 1.0), (-1.0, 1.0)] {
        let world = plain(16, 20, 8);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = FaunaConfig::default();
        c.founders[BW.index()].pigment = PigmentUptake { gain: 5.0, half_life_s };
        let mut fauna = Fauna::new(c);
        let (x, z) = centre(4, 4);
        let id = aloft(&mut fauna, &world, x, z, SURFACE + 1.0, EAST, StartingStores::FULL);
        fly(&mut fauna, id, 0.0, 0.0, 0.0);
        // Past the layer's first ticks, so every counted tick is an ordinary one.
        steps(&mut fauna, &world, &mut flora, 3);
        {
            let mut a = fauna.body_mut(id);
            a.pigment = amounts(0.8, 0.4);
        }
        let (m0, a0) = (f64::from(0.8f32), f64::from(0.4f32));
        for (round, factor) in [(1usize, f), (2, f * f)] {
            steps(&mut fauna, &world, &mut flora, N);
            let p = animal(&fauna, id).pigment;
            let what = format!("half-life {half_life_s} s, after {} ticks", round * N);
            close(p[mag()], m0 * factor, 1e-4 * m0, &format!("magenta, {what}"));
            close(p[amb()], a0 * factor, 1e-4 * a0, &format!("amber, {what}"));
        }
    }
}

// ------------------------------------------------------------------ the save

/// **Pigment survives a save, is saved by pigment name, and a record without it loads 0.**
/// A bellwing given magenta 0.625 and amber 0.25 (exact in f32): the layer's own save loads
/// with the same amounts. Its record, written by the save codec, holds a `pigment` map whose
/// keys are the names `magenta` and `amber` with those values. The record with no `pigment`
/// entry (a save from before this change) loads with none; one holding only `amber` and a
/// pigment this build does not know loads magenta 0, amber as saved. The record is edited as a
/// tree read back from the codec's own bytes; a control checks the unedited tree reads back
/// whole, so a failure there is the fixture's plumbing, not the rule.
///
/// Catches: pigment left out of the save; amounts saved by index (a pigment added or
/// reordered would move them); the names swapped; a missing entry refused instead of read as
/// 0; an unknown pigment refused.
#[test]
fn pigment_is_saved_by_name_and_a_save_without_it_loads_none() {
    let world = plain(16, 20, 8);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = FaunaConfig::default();
    c.founders[BW.index()].pigment = PigmentUptake { gain: 0.0, half_life_s: 0.0 };
    let mut fauna = Fauna::new(c);
    let (x, z) = centre(4, 4);
    let id = aloft(&mut fauna, &world, x, z, SURFACE + 1.0, EAST, StartingStores::FULL);
    fly(&mut fauna, id, 0.0, 0.0, 0.0);
    steps(&mut fauna, &world, &mut flora, 3);
    let saved = amounts(0.625, 0.25);
    fauna.body_mut(id).pigment = saved;

    let back = Fauna::load(&fauna.save()).expect("the layer's own save loads");
    assert_eq!(back.view().animal(id).expect("the bellwing").pigment, saved, "pigment survives the save");

    let record = statecodec::encode(&animal(&fauna, id));
    let (mut tree, rest): (ciborium::Value, _) = statecodec::decode_prefix(&record).expect("fixture: the record reads as a tree");
    assert!(rest.is_empty(), "fixture: one record");
    let entries = |v: &ciborium::Value| -> Vec<(String, f64)> {
        let ciborium::Value::Map(m) = v else { panic!("pigment is saved as a map by name, not {v:?}") };
        m.iter()
            .map(|(k, x)| (k.as_text().expect("a pigment's name").to_owned(), x.as_float().expect("an amount")))
            .collect()
    };
    let pig = fields(&mut tree).iter().find(|(k, _)| k.as_text() == Some("pigment")).map(|(_, v)| v.clone()).expect("the record has a pigment entry");
    let mut got = entries(&pig);
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, vec![("amber".to_owned(), 0.25), ("magenta".to_owned(), 0.625)], "saved by pigment name");

    let original: Animal = statecodec::decode(&record).expect("fixture: the record reads");
    let control: Animal = statecodec::decode(&statecodec::encode(&tree)).expect("fixture: the unedited tree reads back");
    assert_eq!(format!("{control:?}"), format!("{original:?}"), "fixture: the tree keeps the record whole");

    fields(&mut tree).retain(|(k, _)| k.as_text() != Some("pigment"));
    let old: Animal = statecodec::decode(&statecodec::encode(&tree)).expect("a record from before pigment loads");
    assert_eq!(old.pigment, NONE, "a record without pigment loads none");

    fields(&mut tree).push((
        ciborium::Value::Text("pigment".to_owned()),
        ciborium::Value::Map(vec![
            (ciborium::Value::Text("amber".to_owned()), ciborium::Value::Float(0.5)),
            (ciborium::Value::Text("ultraviolet".to_owned()), ciborium::Value::Float(0.9)),
        ]),
    ));
    let later: Animal = statecodec::decode(&statecodec::encode(&tree)).expect("a record with an unknown pigment loads");
    assert_eq!(later.pigment, amounts(0.0, 0.5), "magenta missing loads 0, amber as saved, the unknown ignored");
}
