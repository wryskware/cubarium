//! KIN-RAMP mechanism tests (`design/handoffs/kin-ramp-2026-10-15.md`), on hand-built rosters
//! and windows. Knob values are the fixture's own; no tuned default is asserted. The
//! relatedness values asserted (0.5, 0.25) are the definitions of kinship, not tunings.


use cubarium_voxel_fauna::{Founder, founding_mother};

use super::config::{Comparison, KinConfig, KinMode, KinShares, KinTargets, KinWeights, LineageKin};
use super::relatedness::{Pedigree, targets};
use super::roster::{KinRecord, Relation, Roster};
use crate::es::voxel::pg::reward::{self, PgBody, PgWorld, RewardTerm};
use crate::es::voxel::pg::{JudgeKnobs, PgKnobs, TeacherKnobs};

fn rec(id: u64, mother: Option<u64>, father: Option<u64>, pack: Option<u64>) -> KinRecord {
    KinRecord { id, mother, father, pack }
}

fn ramped(start: f64, length: f64) -> PgKnobs {
    PgKnobs { kin_ramp_start: start, kin_ramp_generations: length, ..PgKnobs::default() }
}

#[test]
fn the_kin_ramp_rises_from_its_start_to_the_target() {
    let (start, length) = (0.4, 50.0);
    let k = ramped(start, length);
    let target = 0.5;
    assert_eq!(target * k.kin_ramp_at(0), start * target, "generation 0: start × target");
    for g in [50, 51, 200, 100_000] {
        assert_eq!(target * k.kin_ramp_at(g), target, "at and after the ramp's length: the target (g = {g})");
    }
    let mut last = k.kin_ramp_at(0);
    for g in 1..=60 {
        let now = k.kin_ramp_at(g);
        assert!(now >= last, "monotone: g = {g}, {now} < {last}");
        if g < 50 {
            assert!(now > last && now < 1.0, "strictly between start and target before the length: g = {g}");
        }
        last = now;
    }
    // Ramp length 0: the target from the start, whatever the start says.
    for g in [0, 1, 7, 1000] {
        assert_eq!(ramped(start, 0.0).kin_ramp_at(g), 1.0);
        assert_eq!(ramped(1.0, length).kin_ramp_at(g), 1.0, "start 1 is no ramp either");
    }
}

/// A window of bodies, each with its own energy series (a different slope per body, so every
/// relative's term is distinct).
fn window(ids: &[u64]) -> PgWorld {
    let bodies = ids
        .iter()
        .enumerate()
        .map(|(k, &id)| PgBody {
            id,
            start: 0,
            series: (0..=12).map(|t| (k as f64 + 1.0) * 0.013 * t as f64 - 0.002 * (t * t) as f64 * k as f64).collect(),
            ..PgBody::default()
        })
        .collect();
    PgWorld { founder: Founder::Lanternjaw, bodies }
}

/// Every term's reward per body over a few spans.
fn rewards(terms: &[Box<dyn RewardTerm>], w: &PgWorld) -> Vec<(String, usize, u64, u64, u64)> {
    let mut out = Vec::new();
    for t in terms {
        for b in 0..w.bodies.len() {
            for (from, to) in [(0, 3), (3, 9), (0, 12), (5, 6)] {
                out.push((t.name().to_string(), b, from, to, t.reward(w, b, from, to).to_bits()));
            }
        }
    }
    out
}

fn family_roster() -> Roster {
    Roster::fixed(&[
        rec(1, None, None, Some(4)),
        rec(2, Some(1), None, Some(4)),
        rec(3, Some(1), None, Some(4)),
        rec(5, None, None, Some(4)),
        rec(6, Some(2), None, None),
        rec(9, None, None, None),
    ])
}

#[test]
fn the_default_lineage_keeps_todays_shares_at_every_generation() {
    let roster = family_roster();
    let w = window(&[1, 2, 3, 5, 6, 9]);
    let shares = KinShares { calf: 0.3, mother: 0.6, sibling: 0.45, packmate: 0.2 };
    for judge in [JudgeKnobs::off(), JudgeKnobs { life_young: 0.7, life_adult: 0.2, life_breeding: 0.9 }] {
        let pg = PgKnobs { judge, teacher: TeacherKnobs::off(), ..PgKnobs::default() };
        let lineage = LineageKin { shares, comparison: Comparison::PolicyGradient, pg, ..LineageKin::default() };
        let today = rewards(&reward::teacher_terms(&w, &roster, &shares, &pg), &w);
        for g in [0, 1, 10, 600, 100_000] {
            assert_eq!(rewards(&reward::teacher_terms_at(&w, &roster, &lineage, g), &w), today, "generation {g}");
        }
    }
    // The targets in shares mode are today's per-relation shares, by the roster's relations.
    let ids = [1, 2, 3, 5, 6, 9];
    let lineage = LineageKin { shares, ..LineageKin::default() };
    for (i, t) in targets(&ids, &roster, &lineage).iter().enumerate() {
        let expect: Vec<(usize, f64)> = roster
            .relatives(ids[i])
            .iter()
            .map(|(o, rel)| (ids.iter().position(|x| x == o).unwrap(), shares.of(*rel)))
            .collect();
        assert_eq!(t, &expect, "body {}", ids[i]);
    }
    // v1 and v2 kin files: the shares mode and no ramp, so they reproduce.
    let dir = crate::manifest_dir().join("../../config/training");
    for file in ["pg-pilot-2026-10-14.toml", "score-v2-2026-10-15.toml"] {
        let c = KinConfig::load(&dir.join(file)).unwrap();
        for f in Founder::ALL {
            assert_eq!(c.of(f).relatedness, KinTargets::default(), "{file}");
            for g in [0, 1, 300, 100_000] {
                assert_eq!(c.of(f).pg.kin_ramp_at(g), 1.0, "{file}");
            }
        }
    }
    // The v3 file opts in: it parses, with the relatedness mode and a ramp.
    let v3 = KinConfig::load(&dir.join("kin-ramp-v3-2026-10-15.toml")).unwrap();
    let lj = v3.of(Founder::Lanternjaw);
    assert_eq!(lj.relatedness.mode, KinMode::Relatedness);
    assert!(lj.pg.kin_ramp_at(0) < lj.pg.kin_ramp_at(u32::MAX));
}

#[test]
fn relatedness_follows_the_recorded_pedigree() {
    let (founders, unknown_father) = (0.41, 0.37);
    let pack = 9;
    // Founding families of a lineage whose sim records only the mother: one family named 9,
    // another named 8.
    let founding = founding_mother(pack);
    let other_founding = founding_mother(8);
    let records = [
        rec(1, None, None, None),            // a mother
        rec(2, Some(1), None, None),         // her calf, father unrecorded
        rec(3, Some(1), Some(50), None),     // her calves by father 50 ...
        rec(4, Some(1), Some(50), None),
        rec(5, Some(1), Some(51), None),     // ... and by father 51
        rec(7, Some(2), None, None),         // her grandcalf, through 2
        rec(10, Some(founding), None, Some(pack)), // founders of pack 9
        rec(11, Some(founding), None, Some(pack)),
        rec(12, Some(10), None, Some(pack)), // a pup of founder 10
        rec(20, None, None, None),           // a stranger
        rec(30, Some(other_founding), None, Some(8)), // a founder of another pack
    ];
    let t = KinTargets { mode: KinMode::Relatedness, founders, unknown_father, weights: KinWeights::default() };
    let mut p = Pedigree::new(&records, &t);
    let close = |x: f64, y: f64| (x - y).abs() < 1e-15;

    assert!(close(p.relatedness(1, 2), 0.5), "mother and calf");
    assert!(close(p.relatedness(1, 3), 0.5), "mother and calf with a recorded father");
    assert!(close(p.relatedness(3, 4), 0.5), "maternal siblings sharing a recorded father: full");
    assert!(close(p.relatedness(3, 5), 0.25), "maternal siblings by different fathers: half");
    assert!(close(p.relatedness(2, 3), unknown_father), "a father unrecorded: the knob");
    assert!(close(p.relatedness(1, 7), 0.25), "grandmother and grandcalf");
    assert!(close(p.relatedness(7, 3), 0.5 * p.relatedness(2, 3)), "aunt and niece: half the aunt's sibling relatedness");
    assert!(close(p.relatedness(10, 11), founders), "founders of one pack: the founder knob");
    assert!(close(p.relatedness(12, 10), 0.5), "a founder's pup and its mother");
    assert!(close(p.relatedness(12, 11), 0.5 * founders), "a founder's pup and its mother's fellow founder");
    assert_eq!(p.relatedness(1, 20), 0.0, "strangers");
    assert_eq!(p.relatedness(10, 30), 0.0, "founders of different packs");
    assert_eq!(p.relatedness(12, 30), 0.0, "different packs");
    assert_eq!(p.relatedness(1, 10), 0.0, "different lines");

    let ids: Vec<u64> = records.iter().map(|r| r.id).collect();
    for &a in &ids {
        for &b in &ids {
            let mut fresh = Pedigree::new(&records, &t);
            let ab = fresh.relatedness(a, b);
            assert_eq!(ab.to_bits(), p.relatedness(b, a).to_bits(), "symmetric: {a}, {b}");
        }
    }
}

#[test]
fn the_kin_reward_with_relatedness_is_relatedness_times_weight_times_ramp_times_the_term() {
    // 1 mother of 2 and 3 (father unrecorded), 6 calf of 2, packmates 1, 2, 3 and 5, 9 a
    // stranger.
    let roster = family_roster();
    let ids = [1, 2, 3, 5, 6, 9];
    let w = window(&ids);
    let weights = KinWeights { calf: 1.3, mother: 0.7, sibling: 0.9, packmate: 1.1, other: 0.6 };
    let unknown_father = 0.37;
    let pg = PgKnobs { judge: JudgeKnobs::off(), teacher: TeacherKnobs::off(), ..ramped(0.3, 40.0) };
    let lineage = LineageKin {
        shares: KinShares::uniform(0.5),
        comparison: Comparison::PolicyGradient,
        pg,
        relatedness: KinTargets { mode: KinMode::Relatedness, founders: 0.0, unknown_father, weights },
        ..LineageKin::default()
    };
    let g = 12;
    let ramp = pg.kin_ramp_at(g);
    let terms = reward::teacher_terms_at(&w, &roster, &lineage, g);
    let kin = terms.iter().find(|t| t.name() == "kin").unwrap();
    let d = |b: usize, from: u64, to: u64| w.bodies[b].s(to) - w.bodies[b].s(from);
    let (from, to) = (2, 11);
    // By hand, body 1 (index 0): calves 2 and 3 at 0.5 under the calf weight, grandcalf 6 at
    // 0.25 under `other` (no roster relation), packmate 5 at 0 (no recorded kinship), 9 at 0.
    let expect = ramp * (0.5 * weights.calf * (d(1, from, to) + d(2, from, to)) + 0.25 * weights.other * d(4, from, to));
    assert!((kin.reward(&w, 0, from, to) - expect).abs() < 1e-14);
    // Body 2 (index 1): mother 1, sibling 3 at the unknown-father knob, calf 6.
    let expect = ramp
        * (0.5 * weights.mother * d(0, from, to)
            + unknown_father * weights.sibling * d(2, from, to)
            + 0.5 * weights.calf * d(4, from, to));
    assert!((kin.reward(&w, 1, from, to) - expect).abs() < 1e-14);
    // Every body: Σ relatedness × weight × ramp × the relative's term, over the pedigree.
    let mut p = Pedigree::of(&roster, &lineage.relatedness);
    for (b, &id) in ids.iter().enumerate() {
        let mut expect = 0.0;
        for (j, &other) in ids.iter().enumerate().filter(|&(_, &o)| o != id) {
            let rel: Option<Relation> = roster.relation(id, other);
            expect += p.relatedness(id, other) * weights.of(rel) * ramp * d(j, from, to);
        }
        assert!((kin.reward(&w, b, from, to) - expect).abs() < 1e-14, "body {id}");
    }
    assert_eq!(kin.reward(&w, 5, from, to), 0.0, "the stranger has no kin term");
}

#[test]
fn the_relatedness_mode_is_refused_off_the_policy_gradient() {
    let text = "[lanternjaw]\ncomparison = \"per_body\"\n[lanternjaw.relatedness]\nmode = \"relatedness\"\n";
    assert!(KinConfig::parse(text).is_err());
    let ok = "[lanternjaw]\ncomparison = \"policy_gradient\"\n[lanternjaw.relatedness]\nmode = \"relatedness\"\n";
    assert!(KinConfig::parse(ok).is_ok());
    let bad_ramp = "[lanternjaw]\ncomparison = \"policy_gradient\"\n[lanternjaw.pg]\nkin_ramp_start = 0.0\n";
    assert!(KinConfig::parse(bad_ramp).is_err(), "a ramp starting at 0 would leave the judge's kin unreadable");
}
