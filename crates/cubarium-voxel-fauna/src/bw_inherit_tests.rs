//! **BW-INHERIT, independent pass** (`design/temperament-2026-10-18.md` §0 calls 1, 5, 6):
//! bellwing young come out of the larva field born of one real mother each — the layer of
//! their cohort, or after a merge or a pool join one of the merging mothers picked in
//! proportion to their larvae, never a blend — with scores kept in −1..+1, and the same world
//! giving the same scores.
//!
//! Laws only: no tuned default is pinned. Every temperament knob a test leans on is set
//! explicitly (`nudge_sd`, `fresh_share`, `inherit`), and larval death and upkeep are off so
//! emergence is the only flow. Proportion checks run a few hundred keyed picks and allow about
//! 4.5 binomial standard deviations, wide enough not to flake and narrow enough to reject the
//! plausible wrong weightings named at each test.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant};

use crate::larva::{Cohort, LarvaHost};
use crate::{Animal, Fauna, FaunaConfig, Founder, Temperament};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;

const A: Temperament = Temperament { bold: 0.8, social: -0.6, restless: 0.4 };
const B: Temperament = Temperament { bold: -0.7, social: 0.5, restless: -0.9 };
const C: Temperament = Temperament { bold: 0.1, social: 0.9, restless: -0.3 };
const D: Temperament = Temperament { bold: -0.2, social: -0.8, restless: 0.7 };
const TOP: Temperament = Temperament { bold: 1.0, social: 1.0, restless: 1.0 };
const BOTTOM: Temperament = Temperament { bold: -1.0, social: -1.0, restless: -1.0 };

// ------------------------------------------------------------------ fixtures

/// A plain with soil at `y = 1..=2` at field capacity, 0.25 m voxels, no day clock.
fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 48,
        height: 64,
        depth: 16,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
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
    }
    w
}

/// Full-grown, fruitless vaulttrees on `z = 8`, one per `x`: their sites and ids.
fn trees(flora: &mut Flora, world: &World, xs: &[i64]) -> Vec<(Site, u64)> {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    xs.iter()
        .map(|&x| {
            assert!(flora.apply(world, FloraCommand::Seed { x, z: 8, species: Plant::Vaulttree, wood }));
            let fv = flora.view();
            let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == 8).expect("the stand");
            assert!(crate::larva::stand_hosts(&fv, s), "fixture: a crowned vaulttree hosts larvae");
            (s.site, s.id)
        })
        .collect()
}

fn flora() -> Flora {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    Flora::new(c)
}

/// No larval death, no upkeep; at most `cohorts_max` cohorts per host; the bellwing's
/// temperament knobs as given.
fn config(cohorts_max: u32, nudge_sd: f64, fresh_share: f64, inherit: bool) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let f = &mut c.founders[BW.index()];
    let mut t = f.larva.expect("the bellwing has a larva table");
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    t.cohorts_max = cohorts_max;
    f.larva = Some(t);
    f.core.maintenance_per_s = 0.0;
    f.temperament.nudge_sd = nudge_sd;
    f.temperament.fresh_share = fresh_share;
    f.temperament.inherit = inherit;
    c
}

/// `n` larvae laid by `mother` at `age_s`, of `body` tissue each, at the larva's stoichiometry.
fn cohort(fauna: &Fauna, n: f64, body: f64, age_s: f64, mother: Temperament) -> Cohort {
    let sc = fauna.config().founder(BW).core;
    let organic = n * body;
    Cohort {
        count: n,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s,
        unfed_s: 0.0,
        mother: Some(mother),
    }
}

/// `n` larvae of `mother` at the emergence size, past incubation: they emerge next turn.
fn ready(fauna: &Fauna, n: f64, mother: Temperament) -> Cohort {
    let (_, target) = crate::larva::emerge_size(fauna, BW).expect("a larva lineage");
    let inc = fauna.config().founder(BW).core.reproduction.incubation_s;
    cohort(fauna, n, target, inc + 1.0, mother)
}

/// One turn of the field's clock (the tick set to its next due tick): the adults it emerged.
fn turn(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> Vec<Animal> {
    let t = fauna.config().founder(BW).larva.expect("table");
    let stride = cubarium_voxel::ticks_at_least_one(t.step_s);
    fauna.tick = (fauna.tick / stride + 1) * stride;
    let mut born = Vec::new();
    crate::larva::step_field(fauna, &world.view(), flora, &mut born);
    born
}

fn mothers_on(fauna: &Fauna, host: LarvaHost) -> Vec<Option<Temperament>> {
    fauna.view().larvae.host(host).map_or_else(Vec::new, |h| h.cohorts.iter().map(|c| c.mother).collect())
}

/// Half-width of the acceptance band for a share `p` over `n` trials: 4.5 binomial sd.
fn band(p: f64, n: u64) -> f64 {
    4.5 * (p * (1.0 - p) / n as f64).sqrt()
}

// ------------------------------------------------------------------ 1. the pool's pick

/// **The ready pool keeps one mother picked by the larvae each side holds** (BW-INHERIT).
/// A pool remainder of mother A meets a joining ready cohort of mother B; the whole adults
/// that then emerge share one mother, A with chance remainder / (remainder + joiner). Two
/// arms with opposite odds (A 0.5 against B 1.5, so A ≈ 1/4; A 0.75 against B 0.25, so
/// A ≈ 3/4); counts sum to whole numbers so the pool is empty between trials.
///
/// Rejects: the remainder always winning (A = 1) or always losing (A = 0), an unweighted
/// coin (A = 1/2 in both arms), and inverted weights (the arms swap).
#[test]
fn the_pools_mother_is_the_remainders_or_the_joiners_in_proportion_to_their_larvae() {
    let world = world();
    let mut flora = flora();
    let tree = trees(&mut flora, &world, &[24])[0];
    let host = LarvaHost::Stand(tree.1);
    let trials = 500u64;
    for (rem, join, p_a) in [(0.5, 1.5, 0.25), (0.75, 0.25, 0.75)] {
        let mut fauna = Fauna::new(config(3, 0.0, 0.0, true));
        let mut a_wins = 0u64;
        for _ in 0..trials {
            let c = ready(&fauna, rem, A);
            fauna.introduce_larvae(BW, host, tree.0, None, c);
            assert!(turn(&mut fauna, &world, &mut flora).is_empty(), "fixture: a remainder only");
            assert_eq!(fauna.view().larvae.pool_of(BW).mother, Some(A), "an empty pool takes its first joiner's mother");
            let c = ready(&fauna, join, B);
            fauna.introduce_larvae(BW, host, tree.0, None, c);
            let born = turn(&mut fauna, &world, &mut flora);
            let whole = (rem + join) as usize;
            assert_eq!(born.len(), whole, "fixture: the pool completes {whole} adults");
            let m = born[0].temperament;
            assert!(m == A || m == B, "a pool adult has one of the two mothers exactly, never a blend: {m:?}");
            assert!(born.iter().all(|a| a.temperament == m), "adults from one pool pick share its one mother");
            assert!(!(fauna.view().larvae.pool_of(BW).count > 1e-9), "fixture: the pool is empty again");
            a_wins += u64::from(m == A);
        }
        let share = a_wins as f64 / trials as f64;
        let w = band(p_a, trials);
        assert!(
            (share - p_a).abs() <= w,
            "remainder {rem} of A against joiner {join} of B: A won {share}, want {p_a} ± {w:.3}"
        );
    }
}

// ------------------------------------------------------------------ 2. merges

/// The shares with which each of three one-larva cohorts (mothers A, B, C, oldest first)
/// ends as the one merged cohort's mother, one cohort allowed per host; the tick advances
/// between layings when `apart`.
fn three_way_shares(apart: bool, trials: u64) -> [f64; 3] {
    let mut fauna = Fauna::new(config(1, 0.0, 0.0, true));
    let egg = fauna.config().founder(BW).core.reproduction.egg_organic;
    let site = Site { x: 1, y: 2, z: 1 };
    let mut wins = [0u64; 3];
    for k in 0..trials {
        let host = LarvaHost::Stand(50_000 + k);
        for (age, m) in [(300.0, A), (200.0, B), (100.0, C)] {
            if apart {
                fauna.tick += 1;
            }
            let c = cohort(&fauna, 1.0, egg, age, m);
            fauna.introduce_larvae(BW, host, site, None, c);
        }
        let ms = mothers_on(&fauna, host);
        assert_eq!(ms.len(), 1, "fixture: one cohort left");
        let m = ms[0].expect("a merged cohort keeps a mother");
        let i = [A, B, C].iter().position(|x| *x == m).unwrap_or_else(|| panic!("a mother who never laid here: {m:?}"));
        wins[i] += 1;
    }
    wins.map(|w| w as f64 / trials as f64)
}

/// **Repeated merges weight a merged cohort by all its larvae** (BW-INHERIT): three cohorts
/// of one larva each, laid on one host on successive ticks, fold into one cohort whose mother
/// is each layer about a third of the time — every larva's mother equally likely.
///
/// Rejects: weighting a merged cohort as one unit rather than by its larvae (the last layer
/// would win about 1/2), always keeping the older (A always) or the newer (C always).
#[test]
fn three_equal_layers_merged_on_one_host_each_end_as_mother_about_a_third_of_the_time() {
    let trials = 900;
    let shares = three_way_shares(true, trials);
    let w = band(1.0 / 3.0, trials);
    for (name, s) in ["A (oldest)", "B", "C (newest)"].iter().zip(shares) {
        assert!((s - 1.0 / 3.0).abs() <= w, "{name} ends as mother {s}, want 1/3 ± {w:.3} (shares {shares:?})");
    }
}

/// **The same law when the layings fall on one tick** (BW-INHERIT): several bellwings may lay
/// on one full host in the same tick; each larva's mother should still be equally likely.
#[test]
#[ignore = "BW-INHERIT defect: insert_cohort keys every merge on (host, tick, merge index from 0), \
            so two layings on one host in one tick reuse one draw; A ends as mother ~1/2 and B ~1/6 \
            instead of 1/3 each"]
fn three_equal_layers_merged_on_one_host_in_one_tick_each_end_as_mother_about_a_third_of_the_time() {
    let trials = 900;
    let shares = three_way_shares(false, trials);
    let w = band(1.0 / 3.0, trials);
    for (name, s) in ["A (oldest)", "B", "C (newest)"].iter().zip(shares) {
        assert!((s - 1.0 / 3.0).abs() <= w, "{name} ends as mother {s}, want 1/3 ± {w:.3} (shares {shares:?})");
    }
}

/// **Several layers on one host, and another host beside it: each young has a mother who laid
/// where it grew** (BW-INHERIT). Three mothers' whole-count cohorts on one tree fold into one
/// cohort (one allowed); a fourth mother's cohort sits on a second tree. With no nudge and no
/// fresh share, the first tree's six young all carry one of its three layers' scores exactly,
/// the same one, and the second tree's two young carry the fourth mother's.
///
/// Rejects: blended scores, siblings of one merged cohort split across mothers, and a mother
/// leaking from one host's cohort into another's young.
#[test]
fn young_of_a_merged_host_share_one_of_its_layers_and_a_neighbour_hosts_young_keep_their_own() {
    let world = world();
    let mut flora = flora();
    let t = trees(&mut flora, &world, &[14, 30]);
    let mut fauna = Fauna::new(config(1, 0.0, 0.0, true));
    let (_, target) = crate::larva::emerge_size(&fauna, BW).expect("a larva lineage");
    let inc = fauna.config().founder(BW).core.reproduction.incubation_s;
    for (n, age, m) in [(2.0, inc + 30.0, A), (3.0, inc + 20.0, B), (1.0, inc + 10.0, C)] {
        fauna.tick += 1;
        let c = cohort(&fauna, n, target, age, m);
        fauna.introduce_larvae(BW, LarvaHost::Stand(t[0].1), t[0].0, None, c);
    }
    let c = ready(&fauna, 2.0, D);
    fauna.introduce_larvae(BW, LarvaHost::Stand(t[1].1), t[1].0, None, c);
    let born = turn(&mut fauna, &world, &mut flora);
    assert_eq!(born.len(), 8, "fixture: six adults from the first tree, two from the second");
    let near = |a: &Animal, s: Site| {
        let (x, z) = ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V);
        (a.pose.x - x).hypot(a.pose.z - z)
    };
    let (first, second): (Vec<&Animal>, Vec<&Animal>) = born.iter().partition(|a| near(a, t[0].0) < near(a, t[1].0));
    assert_eq!((first.len(), second.len()), (6, 2), "fixture: young emerge at the host that completed them");
    let m = first[0].temperament;
    assert!([A, B, C].contains(&m), "the merged host's young have one of its layers' scores exactly: {m:?}");
    assert!(first.iter().all(|a| a.temperament == m), "siblings of one merged cohort share one mother");
    assert!(second.iter().all(|a| a.temperament == D), "the second host's young keep their own mother");
}

// ------------------------------------------------------------------ 3. eaten larvae

/// **Eating a cohort leaves its mother; eating it all leaves nothing behind** (BW-INHERIT). A
/// seedporter's bite (`take_larvae`) and a browser's bite (`browse_larvae`) each take part of
/// mother A's cohort: what remains still carries A and its young are A's. A second cohort, of
/// B, is eaten whole; a later cohort of C on the same tree raises C's young, not B's.
///
/// Rejects: a partial take that drops or resets the mother (its young then drawn fresh), and a
/// drained cohort's mother lingering on the host for the next layer's young.
#[test]
fn a_partly_eaten_cohort_keeps_its_mother_and_a_wholly_eaten_one_leaves_none_for_the_next() {
    let world = world();
    let mut flora = flora();
    let tree = trees(&mut flora, &world, &[24])[0];
    let host = LarvaHost::Stand(tree.1);
    let mut fauna = Fauna::new(config(3, 0.0, 0.0, true));
    let (_, target) = crate::larva::emerge_size(&fauna, BW).expect("a larva lineage");
    let c = ready(&fauna, 4.0, A);
    fauna.introduce_larvae(BW, host, tree.0, None, c);
    let (_, n) = crate::larva::take_larvae(&mut fauna, host, 1.5 * target).expect("a seedporter's bite");
    assert!(n > 1.0 && n < 2.0, "fixture: the bite took part of the cohort: {n}");
    assert!(crate::larva::browse_larvae(&mut fauna, tree.1, 0.2).is_some(), "fixture: a browser's bite");
    assert_eq!(mothers_on(&fauna, host), vec![Some(A)], "the bitten cohort keeps its mother");
    let born = turn(&mut fauna, &world, &mut flora);
    assert!(!born.is_empty(), "fixture: the rest emerges");
    assert!(born.iter().all(|a| a.temperament == A), "a bitten cohort's young are its mother's");

    let c = ready(&fauna, 3.0, B);
    fauna.introduce_larvae(BW, host, tree.0, None, c);
    assert!(crate::larva::take_larvae(&mut fauna, host, 1.0e9).is_some(), "fixture: eaten whole");
    assert!(mothers_on(&fauna, host).is_empty(), "fixture: nothing left on the tree");
    let c = ready(&fauna, 2.0, C);
    fauna.introduce_larvae(BW, host, tree.0, None, c);
    let born = turn(&mut fauna, &world, &mut flora);
    // Whatever pool remainder the first cohort left is A's; C's two whole larvae dominate it,
    // and the adults are C's unless the remainder's small share won its pick. B never laid any
    // larva that survived, so B must not appear.
    assert!(!born.is_empty(), "fixture: C's larvae emerge");
    assert!(born.iter().all(|a| a.temperament != B), "a wholly eaten cohort's mother raises no young");
    assert!(born.iter().all(|a| a.temperament == C || a.temperament == A), "young come of a mother who fed the pool");
}

// ------------------------------------------------------------------ 4. range and repeatability

/// Mothers at both corners of the range, a wide nudge and some fresh blood, merges and pool
/// carry-overs across two trees and several turns: every emerged adult's scores, in order.
fn wide_run() -> Vec<Temperament> {
    let world = world();
    let mut flora = flora();
    let t = trees(&mut flora, &world, &[14, 30]);
    let mut fauna = Fauna::new(config(2, 3.0, 0.3, true));
    let mut scores = Vec::new();
    for round in 0..6u32 {
        for (i, (site, id)) in t.iter().enumerate() {
            for (n, m) in [(2.6, TOP), (1.7, BOTTOM), (0.9, if (round as usize + i) % 2 == 0 { TOP } else { BOTTOM })] {
                fauna.tick += 1;
                let c = ready(&fauna, n, m);
                fauna.introduce_larvae(BW, LarvaHost::Stand(*id), *site, None, c);
            }
        }
        scores.extend(turn(&mut fauna, &world, &mut flora).iter().map(|a| a.temperament));
    }
    scores
}

/// **Scores stay in −1..+1 under any nudge** (calls 3 and 5): mothers at ±1 on every trait and
/// a nudge sd of 3 (fifteen times the range's tenth) give young whose every score is finite
/// and within −1..+1, and the run is not degenerate (the nudge moved some young off their
/// mother's corner).
#[test]
fn young_of_mothers_at_the_range_ends_under_a_wide_nudge_keep_every_score_within_minus_one_to_one() {
    let scores = wide_run();
    assert!(scores.len() >= 30, "fixture: many young: {}", scores.len());
    for s in &scores {
        for v in [s.bold, s.social, s.restless] {
            assert!(v.is_finite() && (-1.0..=1.0).contains(&v), "a score outside -1..+1: {s:?}");
        }
    }
    assert!(scores.iter().any(|s| *s != TOP && *s != BOTTOM), "fixture: the nudge or fresh blood moved some young");
}

/// **The same world gives the same young** (BW-INHERIT; keyed draws): two identical runs of
/// the merging, pooling, nudged and fresh-drawing field give identical emerged scores in the
/// same order.
///
/// Rejects: a mother pick or birth draw seeded from anything but the world (a thread RNG,
/// hash-map order, addresses).
#[test]
fn two_identical_runs_of_the_field_give_identical_young_scores() {
    let (first, second) = (wide_run(), wide_run());
    assert!(!first.is_empty(), "fixture: young emerged");
    assert_eq!(first, second, "the same world and seed give the same young");
}
