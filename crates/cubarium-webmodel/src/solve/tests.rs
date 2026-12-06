//! The solver's own checks: the search finds a known optimum, a seed fixes the answer, and
//! the budget lines match hand-worked arithmetic on the Food Book's numbers.

use cubarium_voxel_fauna::{Food, Founder};
use cubarium_voxel_sim::params::Params;

use super::budget::{self, Typical};
use super::cma::{minimize, Settings};
use super::problem::{distance, Problem, Spec};

/// A shifted, badly scaled quadratic in 6 dimensions with its optimum inside the box, and one
/// coordinate whose unconstrained optimum lies outside it (at 1.3): the bounded optimum puts
/// that coordinate on the wall.
fn bowl(x: &[f64]) -> f64 {
    let target = [0.2, 0.7, 0.5, 0.9, 0.35, 1.3];
    let scale = [1.0, 10.0, 100.0, 1.0, 30.0, 3.0];
    x.iter().zip(target.iter().zip(scale)).map(|(v, (t, s))| s * (v - t) * (v - t)).sum()
}

#[test]
fn the_search_finds_a_known_bounded_optimum() {
    let b = minimize(bowl, &[0.5; 6], Settings { max_evals: 6000, seed: 7, ..Settings::default() });
    let want = [0.2, 0.7, 0.5, 0.9, 0.35, 1.0];
    for (i, (x, w)) in b.x.iter().zip(want).enumerate() {
        assert!((x - w).abs() < 1e-3, "coordinate {i}: {x} vs {w} (loss {}, {} evals, {})", b.f, b.evals, b.stop);
    }
    // The floor is the wall's cost: 3 · 0.3².
    assert!((b.f - 0.27).abs() < 1e-5, "loss {}", b.f);
}

#[test]
fn the_search_solves_a_rosenbrock_valley() {
    // Rosenbrock on [0, 1]² mapped to [-0.5, 1.5]²: the optimum (1, 1) sits at (0.75, 0.75).
    let f = |x: &[f64]| {
        let (a, b) = (2.0 * x[0] - 0.5, 2.0 * x[1] - 0.5);
        (1.0 - a).powi(2) + 100.0 * (b - a * a).powi(2)
    };
    let b = minimize(f, &[0.1, 0.9], Settings { max_evals: 8000, seed: 3, ..Settings::default() });
    assert!((b.x[0] - 0.75).abs() < 1e-3 && (b.x[1] - 0.75).abs() < 1e-3, "{:?} loss {}", b.x, b.f);
}

#[test]
fn a_fixed_seed_gives_the_same_answer_and_another_seed_a_different_path() {
    let s = Settings { max_evals: 500, seed: 11, ..Settings::default() };
    let a = minimize(bowl, &[0.5; 6], s);
    let b = minimize(bowl, &[0.5; 6], s);
    assert_eq!(a.x, b.x);
    assert_eq!(a.f.to_bits(), b.f.to_bits());
    assert_eq!(a.evals, b.evals);
    let c = minimize(bowl, &[0.5; 6], Settings { seed: 12, ..s });
    assert_ne!(a.x, c.x, "the seed drives the sampling");
}

#[test]
fn the_distance_is_a_log_ratio_outside_the_range() {
    assert_eq!(distance(3.0, 2.0, 4.0), 0.0);
    assert!((distance(8.0, 2.0, 4.0) - 2f64.ln()).abs() < 1e-12);
    assert!((distance(1.0, 2.0, 4.0) - 2f64.ln()).abs() < 1e-12);
    // lo = 0 bounds only above.
    assert_eq!(distance(1e-9, 0.0, 1.0), 0.0);
    assert_eq!(distance(f64::INFINITY, 0.0, 1.0), super::problem::D_MAX);
    assert_eq!(distance(0.0, 0.1, 1.0), super::problem::D_MAX);
}

/// Defaults with the capgnawer's numbers set to the Food Book's
/// (`runs/food-book-2026-10-29/budget.json`, `inputs`, the fork tip's resolved set).
fn food_book_params() -> Params {
    let mut p = Params::defaults();
    let sets: Vec<(String, toml::Value)> = [
        ("fauna.founders.capgnawer.core.maintenance_per_s", 4.166666666666667e-06),
        ("fauna.founders.capgnawer.motor_respiration_per_s", 4.166666666666667e-06),
        ("fauna.founders.capgnawer.sleep_upkeep", 0.3),
        ("fauna.founders.capgnawer.core.reserve_cap", 0.5),
        ("fauna.founders.capgnawer.core.fuel_cap", 0.2),
        ("fauna.founders.capgnawer.gut.stomach_k", 0.02),
        ("fauna.founders.capgnawer.gut.digestion_s.cap_tissue", 342.8571428571429),
        ("fauna.founders.capgnawer.yield_by_food.cap_tissue", 0.5),
        ("fauna.predation.heal_cost", 1.0),
        ("fauna.predation.wound_heal_per_s", 0.00045544584368506117),
        ("fauna.life.ecological_day_s", 7200.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), toml::Value::Float(v)))
    .collect();
    let mut sets = sets;
    // Founded, so the genome gives it genes (an unfounded lineage has none).
    sets.push(("fauna.founders.capgnawer.founding_count".to_string(), toml::Value::Integer(4)));
    cubarium_voxel_fauna::registry().apply(&mut p.fauna, &sets).expect("the Food Book's numbers are in range");
    // The Food Book predates CARE-COSTS's per-lineage heal cost: the capgnawer inherits the shared one.
    p.fauna.founders[Founder::Capgnawer.index()].heal_cost = None;
    p
}

/// The capgnawer's measured typical day (`budget.json` `typical.*`).
const CAPGNAWER_DAY: Typical = Typical { awake: 0.9821361471849458, effort: 0.020915065831316297 };

#[test]
fn the_budget_lines_match_the_food_books_hand_worked_numbers() {
    let p = food_book_params();
    let m = budget::minerals(&p).expect("minerals");
    let b = budget::species_budget(&p, Founder::Capgnawer, CAPGNAWER_DAY, &m, 5.0);
    // Every line is per unit body, so body_max cancels.
    // Gut ceiling over awake upkeep (adult, throughput 1): yield · k / τ / maintenance
    // = 0.5 · 0.02 / 342.857 / 4.1667e-6 = 7.0 (budget.json headroom_rest 6.999999999999999).
    let s = b.scope[Food::CapTissue.index()].expect("cap tissue is on its diet");
    assert!((s - 7.0).abs() < 1e-9, "scope {s}");
    // A full reserve over the typical day: 0.5 / (4.1667e-6 · (0.98214 + 0.01786 · 0.3)
    // + 4.1667e-6 · 0.98214 · 0.020915) s = 33.07 h = 16.534 game days
    // (yardsticks.json sim_game_days_full_reserve_typical 16.53378881868817).
    assert!((b.fast_days - 16.53378881868817).abs() < 1e-9, "fast days {}", b.fast_days);
    // Fat share: 0.5 / (1 + 0.5 + 0.2) (yardsticks.json sim 0.29411764705882354).
    assert!((b.fat_share - 0.29411764705882354).abs() < 1e-12, "fat share {}", b.fat_share);
    // Healing at full speed over awake upkeep: 1.0 · 4.5545e-4 / 4.1667e-6 = 109.307
    // (yardsticks.json sim_full_speed_over_awake_upkeep 109.3070024844147).
    assert!((b.heal_raise - 109.3070024844147).abs() < 1e-9, "heal raise {}", b.heal_raise);
    assert!((b.heal_half_wound - 0.5).abs() < 1e-12);
    // The capgnawer does not nurse or provision: those rows do not apply.
    assert_eq!(b.lactation_scope, None);
    assert_eq!(b.provision_scope, None);
}

#[test]
fn a_lineages_own_heal_cost_replaces_the_shared_one_in_the_healing_rows() {
    let mut p = food_book_params();
    p.fauna.founders[Founder::Capgnawer.index()].heal_cost = Some(0.1);
    let m = budget::minerals(&p).expect("minerals");
    let b = budget::species_budget(&p, Founder::Capgnawer, CAPGNAWER_DAY, &m, 5.0);
    // 0.1 · 4.5545e-4 / 4.1667e-6 = 10.93 (a tenth of the shared 1.0's 109.307); half wound 0.05.
    assert!((b.heal_raise - 10.93070024844147).abs() < 1e-9, "heal raise {}", b.heal_raise);
    assert!((b.heal_half_wound - 0.05).abs() < 1e-12);
}

#[test]
fn the_coarse_growth_step_agrees_with_the_one_second_run() {
    let p = Params::defaults();
    let m = budget::minerals(&p).expect("minerals");
    let t = Typical { awake: 0.6, effort: 0.3 };
    for f in [Founder::Capgnawer, Founder::Browser] {
        let ph = p.fauna.founder(f);
        let Some(food) = ph.diet.foods().next() else { continue };
        let life_h = ph.core.lifespan_median_s / 3600.0;
        let fine = budget::hours_to_adult(&p.fauna, f, food, m[food.index()], t, 1.0, 3.0 * life_h);
        let coarse = budget::hours_to_adult(&p.fauna, f, food, m[food.index()], t, 2.0, 3.0 * life_h);
        match (fine, coarse) {
            (Some(a), Some(b)) => assert!((a - b).abs() < 0.03 * a, "{}: 1 s {a} h vs 2 s {b} h", f.name()),
            (None, None) => {}
            other => panic!("{}: {other:?}", f.name()),
        }
    }
}

#[test]
fn a_spec_poses_the_problem_and_the_base_point_reproduces_the_base_set() {
    let spec = Spec::parse(
        r#"
[solve]
seed = 2
evals = 200
[[gene]]
name = "upkeep"
path = "fauna.founders.capgnawer.core.maintenance_per_s"
[[yardstick]]
name = "fat"
metric = "fat_share"
species = ["capgnawer"]
range = [0.05, 0.15]
"#,
    )
    .expect("parses");
    let p = food_book_params();
    let mut typ = [None; Founder::COUNT];
    typ[Founder::Capgnawer.index()] = Some(CAPGNAWER_DAY);
    let pr = Problem::new(&spec, p.clone(), typ, None).expect("poses");
    assert_eq!(pr.dim(), 1);
    let x = pr.x_base();
    let q = pr.params_at(&x).expect("base point validates");
    let a = p.fauna.founder(Founder::Capgnawer).core.maintenance_per_s;
    let b = q.fauna.founder(Founder::Capgnawer).core.maintenance_per_s;
    assert!((a - b).abs() < 1e-12 * a, "{a} vs {b}");
    let e = pr.evaluate(&q, false, None).expect("evaluates");
    assert_eq!(e.rows.len(), 1);
    let d = distance(0.5 / 1.7, 0.05, 0.15);
    assert!((e.rows[0].d - d).abs() < 1e-12 && (e.total - (d + d * d)).abs() < 1e-12);
}

#[test]
fn the_product_map_decodes_as_the_genome_does_ties_included() {
    // Upkeep carries the walking cost by the `motor_follows_upkeep` tie; the gut gene moves
    // two leaves; heal_cost is a global leaf.
    let spec = Spec::parse(
        r#"
[[gene]]
name = "upkeep"
path = "fauna.founders.capgnawer.core.maintenance_per_s"
[[gene]]
name = "gut"
path = ["fauna.founders.capgnawer.gut.stomach_k", "fauna.founders.capgnawer.gut.bite_per_body_s"]
[[gene]]
name = "heal"
path = "fauna.predation.heal_cost"
range = [0.1, 3.0]
[[yardstick]]
name = "fat"
metric = "fat_share"
species = ["capgnawer"]
range = [0.05, 0.15]
"#,
    )
    .expect("parses");
    let p = food_book_params();
    let mut typ = [None; Founder::COUNT];
    typ[Founder::Capgnawer.index()] = Some(CAPGNAWER_DAY);
    let pr = Problem::new(&spec, p.clone(), typ, None).expect("poses");
    let leaves = pr.leaves.as_ref().expect("all genes are multipliers on animal leaves");
    assert!(leaves.iter().any(|l| l.path.ends_with("capgnawer.motor_respiration_per_s")), "the tie's leaf is mapped");
    for x in [[0.1, 0.9, 0.3], [0.7, 0.2, 0.95], [0.5, 0.5, 0.5]] {
        let fast = pr.params_at(&x).expect("fast path");
        let mut slow = p.clone();
        slow.apply_genome(&pr.genome_at(&x)).expect("genome path");
        let (a, b) = (&fast.fauna.founder(Founder::Capgnawer), &slow.fauna.founder(Founder::Capgnawer));
        for (u, v) in [
            (a.core.maintenance_per_s, b.core.maintenance_per_s),
            (a.motor_respiration_per_s, b.motor_respiration_per_s),
            (a.gut.stomach_k, b.gut.stomach_k),
            (a.gut.bite_per_body_s, b.gut.bite_per_body_s),
            (fast.fauna.predation.heal_cost, slow.fauna.predation.heal_cost),
        ] {
            assert!((u - v).abs() <= 1e-12 * v.abs(), "{x:?}: fast {u} vs genome {v}");
        }
    }
}

#[test]
fn threads_do_not_change_the_answer() {
    let one = minimize(bowl, &[0.5; 6], Settings { max_evals: 400, seed: 5, threads: 1, ..Settings::default() });
    let four = minimize(bowl, &[0.5; 6], Settings { max_evals: 400, seed: 5, threads: 4, ..Settings::default() });
    assert_eq!(one.x, four.x);
    assert_eq!(one.f.to_bits(), four.f.to_bits());
}

#[test]
fn a_genes_own_stay_weighs_its_pull_to_base() {
    // Two upkeep-like genes; `gut` carries its own stay 2.0, `upkeep` the solve's 0.1.
    let spec = Spec::parse(
        r#"
[solve]
stay = 0.1
[[gene]]
name = "upkeep"
path = "fauna.founders.capgnawer.core.maintenance_per_s"
[[gene]]
name = "gut"
path = "fauna.founders.capgnawer.gut.stomach_k"
range = [0.25, 4.0]
stay = 2.0
[[yardstick]]
name = "fat"
metric = "fat_share"
species = ["capgnawer"]
range = [0.05, 0.15]
"#,
    )
    .expect("parses, `stay` taken out of the genome file");
    assert_eq!(spec.gene_stay.get("gut"), Some(&2.0));
    let p = food_book_params();
    let mut typ = [None; Founder::COUNT];
    typ[Founder::Capgnawer.index()] = Some(CAPGNAWER_DAY);
    let pr = Problem::new(&spec, p, typ, None).expect("poses");
    assert_eq!(pr.stay_weights, vec![0.1, 2.0]);
    let mut x = pr.x_base();
    assert!(pr.stay_at(&x).abs() < 1e-12, "no pull at base");
    // gut at its box's top (x4): 2.0 · ln(4)^2.
    x[1] = 1.0;
    let want = 2.0 * 4f64.ln().powi(2);
    assert!((pr.stay_at(&x) - want).abs() < 1e-9, "{} vs {want}", pr.stay_at(&x));
}

#[test]
fn a_stay_on_no_gene_is_refused() {
    let spec = Spec::parse(
        r#"
[[gene]]
name = "upkeep"
path = "fauna.founders.capgnawer.core.maintenance_per_s"
stay = 1.0
[[yardstick]]
name = "fat"
metric = "fat_share"
species = ["capgnawer"]
range = [0.05, 0.15]
"#,
    )
    .expect("parses");
    let mut spec = spec;
    spec.gene_stay.insert("nope".into(), 1.0);
    let mut typ = [None; Founder::COUNT];
    typ[Founder::Capgnawer.index()] = Some(CAPGNAWER_DAY);
    assert!(Problem::new(&spec, food_book_params(), typ, None).is_err());
}
