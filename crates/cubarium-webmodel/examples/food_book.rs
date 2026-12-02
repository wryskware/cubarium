//! **FOOD-BOOK**: the numbers behind the food web, for a page Wrysk can read
//! (Wrysk 2026-10-29: "i havent really looked at all the numbers or analyzed any of the data
//! myself. i think thats the missing link here").
//!
//! ```text
//! food_book params=FILE runs=runs.json out=DIR
//! ```
//!
//! - `params=FILE`: a run's resolved parameter set (`params.toml`, every number the run used),
//!   read back through the sim's own registry ([`config::load`]).
//! - `runs=FILE`: `runs.json` from `scripts/food-book/runs.py`; its `budget_inputs` give each
//!   species' measured awake share and motor effort (the "typical day").
//! - `out=DIR`: writes `knobs.json` (the registry dump of that set: every ecological setting,
//!   its value, unit and the registry row's meaning) and `budget.json` (per species, at birth,
//!   a mid juvenile and adult size: intake ceilings, upkeep, moving, growth, reserve,
//!   breeding, nursing, healing, lifespan, and the derived headroom lines).
//!
//! Every rate is a call to the sim's own law where the webmodel has one
//! ([`laws::gut_ceiling_per_s`], [`laws::digest`], [`laws::bite_want`], [`laws::upkeep_per_s`],
//! [`laws::motor_per_s`], [`laws::grow`], [`laws::respire`], [`laws::lifespan_survival`]) and a
//! config method otherwise (`Gut::capacity`, `Gut::throughput_factor`,
//! `SpeciesConfig::reserve_of`, `Reproduction::package_cost`, `full_clutch`, `brood_target`).
//! Two rules the webmodel does not carry are mirrored here with their source: healing
//! (`step/maintenance.rs` `heal`, lines 1346-1349) and the nursing/provisioning transfer
//! rates (`nurse.rs` `Nursing::nurse_rate_per_s`, `body.rs` `Pack::provision_rate_per_s`,
//! both "per unit of the giver's body").
//!
//! `web/budget.js` is the same arithmetic in plain JavaScript; `scripts/food-book/check.mjs`
//! holds it to this file's output at 1e-9 relative.

use std::collections::BTreeMap;
use std::path::PathBuf;

use cubarium_voxel_fauna::{BirthMode, DT, FaunaConfig, Food, Founder, FounderPhysiology};
use cubarium_webmodel::fauna::{config, laws, Body};
use serde_json::{json, Map, Value};

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(k).map(str::to_string))
}

/// The display name of a lineage: the pack predator is the Veilhound (its code id is only an
/// identifier).
fn display(f: Founder) -> String {
    match f {
        Founder::Chorister => "Veilhound".to_string(),
        _ => {
            let n = f.name().replace('-', " ");
            let mut c = n.chars();
            c.next().map(|h| h.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

/// A non-finite number is `null` in JSON (an empty reserve's "hours it lasts", a zero cost's
/// headroom).
fn num(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

/// A rate per second, with its per-hour and per-game-day forms.
fn rate(x: f64, day_s: f64) -> Value {
    json!({ "per_s": num(x), "per_h": num(x * 3600.0), "per_day": num(x * day_s) })
}

/// The law inputs one species' budget reads, each with the registry path it comes from,
/// checked against the dump so a page that moves the knob at that path moves this input.
struct Inputs {
    map: Map<String, Value>,
}

impl Inputs {
    fn knob(&mut self, dump: &BTreeMap<String, String>, key: &str, path: &str, value: f64) {
        let shown = dump.get(path).unwrap_or_else(|| panic!("{path}: not in the registry dump"));
        let parsed: f64 = shown.parse().unwrap_or_else(|_| panic!("{path} = {shown}: not a number"));
        assert!(parsed == value, "{path}: dump {parsed} != config {value}");
        self.map.insert(key.into(), json!({ "path": path, "value": value }));
    }
    fn fixed(&mut self, key: &str, value: Value, source: &str) {
        self.map.insert(key.into(), json!({ "path": Value::Null, "value": value, "source": source }));
    }
}

/// Mineral per unit of organic matter in each food class, as the run's knobs set it, with
/// the path: the funded share of a bite (`laws::digest`'s N-POOL) reads it.
fn mineral_path(food: Food) -> (&'static str, &'static str) {
    match food {
        // Every photosynthetic plant's tissue is 0.02 in this set (asserted below).
        Food::Foliage => ("flora.vaulttree.n_tissue", "a leaf's mineral: every photosynthetic plant's n_tissue (0.02 in this set)"),
        Food::CapTissue => ("flora.glowcap.n_tissue", "glowcap tissue's mineral"),
        Food::Film => ("flora.film_n_tissue", "the film's mineral"),
        // Carrion and larvae are animal tissue: every lineage's n_tissue (0.05 in this set).
        Food::Carrion => ("fauna.founders.frondgrazer.core.n_tissue", "carrion is animal tissue: the lineages' n_tissue (0.05 in this set)"),
        Food::Larva => ("fauna.founders.bellwing.core.n_tissue", "a larva is bellwing tissue"),
        Food::Nectar => ("flora.bloomcrown.nectar_mineral_fraction", "nectar's mineral (bloomcrown and lanternberry 0.01; the others 0)"),
        Food::Fruit => ("flora.lanternberry.fruit_mineral_fraction", "fruit's mineral (lanternberry and bloomcrown 0.01; vaulttree nuts 0.025)"),
        Food::Litter => ("fauna.founding.starter_litter_mineral_fraction", "ASSUMPTION: litter's real ratio varies with what fell and how far it rotted; the starter litter's 0.02"),
    }
}

/// **Healing** one tick (`crates/cubarium-voxel-fauna/src/step/maintenance.rs` `heal`):
/// a wound heals at `wound_heal_per_s`, each unit costing `heal_cost × body` out of the
/// reserve above the healing floor (`available`: the reserve less `heal_reserve_floor ×` its
/// cap); a reserve that cannot pay heals only as far as it can. Returns (healed, paid).
fn heal_tick(heal_cost: f64, wound_heal_per_s: f64, body: f64, available: f64, wound: f64) -> (f64, f64) {
    let reserve = available;
    if !(reserve > 0.0) {
        return (0.0, 0.0);
    }
    let unit = heal_cost * body;
    let mut healed = wound.min(wound_heal_per_s * DT);
    if unit > 0.0 && healed * unit > reserve {
        healed = reserve / unit;
    }
    if !(healed > 0.0) {
        return (0.0, 0.0);
    }
    (healed, healed * unit)
}

struct Typical {
    awake: f64,
    effort: f64,
}

/// One tick's digestion of a full stomach of `food` into an empty reserve and fuel, per
/// second: (raw digested, to reserve, to fuel, respired as digestion heat, to dung).
/// The lineage's heal cost (CARE-COSTS): its own override, else the shared one.
fn heal_cost_of(ph: &FounderPhysiology, p: &cubarium_voxel_sim::params::Params) -> f64 {
    ph.heal_cost.unwrap_or(p.fauna.predation.heal_cost)
}

fn full_stomach_tick(cfg: &FaunaConfig, f: Founder, body: f64, food: Food, mineral: f64) -> [f64; 5] {
    let k = cfg.founder(f).gut.capacity(body);
    let mut b = Body { body, ..Body::default() };
    b.stomach[food.index()] = k;
    b.stomach_mineral[food.index()] = Some(mineral * k);
    let f = laws::digest(cfg, f, &mut b, DT);
    [f.digested / DT, b.reserve / DT, b.fuel / DT, f.digestion_heat / DT, f.egested / DT]
}

fn size_rows(f: Founder, p: &cubarium_voxel_sim::params::Params, body: f64, label: &str, minerals: &[(Food, f64)], t: &Typical) -> Value {
    let ph = p.fauna.founder(f);
    let sc = &ph.core;
    let day = p.fauna.life.ecological_day_s;
    let cap = sc.reserve_of(body);
    let up_awake = laws::upkeep_per_s(ph, body, 1.0);
    let up_asleep = laws::upkeep_per_s(ph, body, 0.0);
    let up_day = laws::upkeep_per_s(ph, body, t.awake);
    let motor_cruise = laws::motor_per_s(ph, body, 1.0, 1.0);
    let motor_day = laws::motor_per_s(ph, body, t.awake, t.effort);
    let costs = up_day + motor_day;
    let empty = Body { body, ..Body::default() };
    let bite = laws::bite_want(ph, &empty, DT) / DT;
    let mut foods = Map::new();
    let mut best_energy_surplus = f64::NEG_INFINITY;
    let mut best_reserve_gain = f64::NEG_INFINITY;
    let mut best_food = Value::Null;
    for &(food, mineral) in minerals {
        let ceiling = laws::gut_ceiling_per_s(&p.fauna, f, body, food);
        let [raw, to_reserve, to_fuel, heat, dung] = full_stomach_tick(&p.fauna, f, body, food, mineral);
        // Fuel pays running costs first (`laws::respire`): what reaches the reserve, net, is the
        // funded tissue less whatever of the running costs the unfunded share cannot cover.
        let reserve_gain = to_reserve - (costs - to_fuel).max(0.0);
        let bite_food = if food == Food::Foliage { bite * ph.foliage_handling } else { bite };
        if reserve_gain > best_reserve_gain {
            best_reserve_gain = reserve_gain;
            best_food = json!(food.name());
        }
        best_energy_surplus = best_energy_surplus.max(ceiling - costs);
        foods.insert(food.name().into(), json!({
            "eat_max_raw": rate(raw, day),
            "bite_max_raw": rate(bite_food, day),
            "assimilate_max": rate(ceiling, day),
            "to_reserve": rate(to_reserve, day),
            "to_fuel": rate(to_fuel, day),
            "to_heat": rate(heat, day),
            "to_dung": rate(dung, day),
            "reserve_gain_max": rate(reserve_gain, day),
            "headroom_rest": num(ceiling / up_awake),
            "headroom_typical": num(ceiling / costs),
            "reserve_headroom_typical": num((to_reserve + to_fuel.min(costs)) / costs),
        }));
    }
    // Growth at a full reserve, one tick (`laws::grow`).
    let mut g = Body { body, reserve: cap, ..Body::default() };
    let grow_full = laws::grow(sc, &mut g, DT) / DT;
    // Breeding and care costs at this body.
    let r = sc.reproduction;
    let gestation_draw = if r.mode == BirthMode::Gestation && r.gestation_s > 0.0 { sc.birth_cost / r.gestation_s } else { 0.0 };
    let gestation_upkeep_raise = (r.gestation_upkeep_factor.max(0.0) - 1.0) * up_day;
    let nursing = if ph.nursing.on() { ph.nursing.nurse_rate_per_s * body } else { 0.0 };
    let provision = ph.pack.map_or(0.0, |k| k.provision_rate_per_s * body);
    let pred = &p.fauna.predation;
    let heal_cost = heal_cost_of(ph, p);
    let heal_floor = pred.heal_reserve_floor * cap;
    let (_, heal_paid) = heal_tick(heal_cost, pred.wound_heal_per_s, body, cap - heal_floor, 1.0);
    let heal_rate = heal_paid / DT;
    let share = |cost: f64, surplus: f64| if cost > 0.0 { num(cost / surplus) } else { json!(0.0) };
    let clutch = r.full_clutch(cap);
    json!({
        "label": label,
        "body": body,
        "size_of_adult": body / sc.body_max,
        "stomach_capacity": ph.gut.capacity(body),
        "reserve_capacity": cap,
        "fuel_capacity": sc.fuel_cap * body,
        "throughput_factor": ph.gut.throughput_factor(body, sc.body_max),
        "foods": foods,
        "best_food": best_food,
        "upkeep_awake": rate(up_awake, day),
        "upkeep_asleep": rate(up_asleep, day),
        "upkeep_typical": rate(up_day, day),
        "motor_cruise": rate(motor_cruise, day),
        "motor_typical": rate(motor_day, day),
        "costs_typical": rate(costs, day),
        "growth_full_reserve": rate(grow_full, day),
        "growth_relative_per_h": num(grow_full * 3600.0 / body),
        "full_reserve_hours": {
            "awake": num(cap / up_awake / 3600.0),
            "asleep": num(cap / up_asleep / 3600.0),
            "typical": num(cap / costs / 3600.0),
            "fuel_typical": num(sc.fuel_cap * body / costs / 3600.0),
            "structure_to_body_min_typical": num((body - sc.body_min).max(0.0) / costs / 3600.0),
        },
        "best_energy_surplus": rate(best_energy_surplus, day),
        "best_reserve_gain": rate(best_reserve_gain, day),
        "breeding": {
            "gestation_draw": rate(gestation_draw, day),
            "gestation_upkeep_raise": rate(gestation_upkeep_raise, day),
            "full_clutch": clutch,
            "full_clutch_cost": f64::from(clutch) * r.egg_organic,
            "brood_target": r.brood_target(sc, body),
            "nursing_given": rate(nursing, day),
            "nursing_received": rate(nursing * ph.nursing.nurse_efficiency, day),
            "provision_given": rate(provision, day),
            "provision_received": rate(provision * ph.pack.map_or(0.0, |k| k.provision_efficiency), day),
        },
        "healing": {
            "cost_per_wound": heal_cost * body,
            "cost_per_wound_share_of_full_reserve": num(heal_cost * body / cap),
            "reserve_floor": heal_floor,
            "heal_rate_wound": rate(pred.wound_heal_per_s, day),
            "cost_at_full_speed": rate(heal_rate, day),
            "hours_to_heal_half_wound": num(0.5 / pred.wound_heal_per_s / 3600.0),
        },
        "shares_of_energy_surplus": {
            "nursing": share(nursing, best_energy_surplus),
            "provisioning": share(provision, best_energy_surplus),
            "gestation": share(gestation_draw + gestation_upkeep_raise, best_energy_surplus),
            "healing_full_speed": share(heal_rate, best_energy_surplus),
        },
        "shares_of_reserve_gain": {
            "nursing": share(nursing, best_reserve_gain),
            "provisioning": share(provision, best_reserve_gain),
            "gestation": share(gestation_draw + gestation_upkeep_raise, best_reserve_gain),
            "healing_full_speed": share(heal_rate, best_reserve_gain),
        },
    })
}

/// Hours from a newborn to `birth_body` (maturity) and to `body_max` when fully fed:
/// `reserve_full` holds the reserve at its cap every step (the growth law's own ceiling);
/// `gut_limited` keeps the stomach full of `food` and steps the sim's order (upkeep and
/// motor, digestion, growth: `step/begin.rs`) at 1 s, so growth gets only what digestion
/// supplies above the typical day's costs. Crossings are interpolated within the step.
fn growth_hours(cfg: &FaunaConfig, f: Founder, food: Food, mineral: f64, t: &Typical, gut_limited: bool) -> Value {
    let ph = cfg.founder(f);
    let sc = &ph.core;
    let r = sc.reproduction;
    let package = if r.mode == BirthMode::Gestation { sc.birth_cost } else { r.egg_organic };
    let mut b = Body { body: sc.body_min, reserve: (package - sc.body_min).max(0.0), ..Body::default() };
    let dt = 1.0;
    let (mut to_mature, mut to_adult) = (f64::NAN, f64::NAN);
    let adult = 0.999 * sc.body_max;
    let mut t_s = 0.0;
    let (mut full_sum, mut full_n) = (0.0, 0.0);
    let limit_s = 1000.0 * 3600.0;
    let mut died = false;
    while t_s < limit_s {
        let before = b.body;
        if gut_limited {
            let k = ph.gut.capacity(b.body);
            b.stomach = [0.0; Food::COUNT];
            b.stomach_mineral = [None; Food::COUNT];
            b.stomach[food.index()] = k;
            b.stomach_mineral[food.index()] = Some(mineral * k);
            let want = (laws::upkeep_per_s(ph, b.body, t.awake) + laws::motor_per_s(ph, b.body, t.awake, t.effort)) * dt;
            laws::respire(sc, &mut b, want);
            laws::digest(cfg, f, &mut b, dt);
        } else {
            b.reserve = sc.reserve_of(b.body);
        }
        laws::grow(sc, &mut b, dt);
        t_s += dt;
        if b.body < sc.body_min {
            died = true;
            break;
        }
        let cap = sc.reserve_of(b.body);
        if to_mature.is_nan() {
            full_sum += if cap > 0.0 { b.reserve / cap } else { 0.0 };
            full_n += 1.0;
        }
        let cross = |target: f64| t_s - dt + dt * (target - before) / (b.body - before);
        if to_mature.is_nan() && b.body >= sc.birth_body {
            to_mature = cross(sc.birth_body);
        }
        if b.body >= adult {
            to_adult = cross(adult);
            break;
        }
        if !gut_limited && b.body <= before {
            break;
        }
    }
    json!({
        "food": if gut_limited { json!(food.name()) } else { Value::Null },
        "hours_to_birth_body": num(to_mature / 3600.0),
        "hours_to_adult": num(to_adult / 3600.0),
        "body_at_end": b.body,
        "hours_run": t_s / 3600.0,
        "died": died,
        "mean_fullness_to_maturity": num(full_sum / full_n),
    })
}

/// Mean lifespan of a newborn: `∫ S(age) d age` over the draw's range under
/// [`laws::lifespan_survival`], midpoint rule on 4,000 steps.
fn mean_life_s(life: &cubarium_voxel_fauna::LifeConfig, median: f64) -> f64 {
    if !(median > 0.0) {
        return f64::NAN;
    }
    let hi = life.lifespan_draw_max.max(1.0) * median;
    let n = 4000;
    let d = hi / n as f64;
    (0..n).map(|i| laws::lifespan_survival(life, median, (i as f64 + 0.5) * d, false) * d).sum()
}

/// **Law probes**: the laws at states the budget rows never reach (a reserve near its cap with
/// a partly funded food, a fuel near full, a carried N pool, a brood, an overdrawn respiration,
/// a reserve too small to pay a heal), so the JavaScript check exercises every branch and cap.
/// Not for the page: the check's coverage.
fn probes(f: Founder, p: &cubarium_voxel_sim::params::Params, minerals: &[(Food, f64)]) -> Value {
    let ph = p.fauna.founder(f);
    let sc = &ph.core;
    let adult = sc.body_max;
    let cap = sc.reserve_of(adult);
    let dump_body = |b: &Body| json!({
        "body": b.body, "reserve": b.reserve, "fuel": b.fuel, "brood": b.brood, "n_pool": b.n_pool,
        "stomach": b.stomach.iter().sum::<f64>(),
        "stomach_mineral": b.stomach_mineral.iter().map(|m| m.unwrap_or(0.0)).sum::<f64>(),
    });
    let mut digests = Map::new();
    // Each diet food at its own mineral and mineral-free, into a reserve and fuel within a
    // few per cent of full, with an N pool over its cap or none, so the room scale, the fuel
    // cap, the pool's spare and cap all bind.
    let pool_cap = sc.n_pool_cap * sc.n_tissue * adult;
    let k = ph.gut.capacity(adult);
    for &(food, mineral) in minerals {
        for (tag, m, pool) in [("own", mineral, 2.0 * pool_cap), ("mineral_free", 0.0, 2.0 * pool_cap), ("mineral_free_no_pool", 0.0, 0.0)] {
            let mut b = Body { body: adult, reserve: 0.99 * cap, fuel: 0.99 * sc.fuel_cap * adult, brood: 0.2 * cap,
                n_pool: pool, ..Body::default() };
            b.stomach[food.index()] = k;
            b.stomach_mineral[food.index()] = Some(m * k);
            let flows = laws::digest(&p.fauna, f, &mut b, 120.0);
            digests.insert(format!("{}.{tag}", food.name()), json!({
                "after": dump_body(&b),
                "flows": [flows.digested, flows.assimilated, flows.egested, flows.digestion_heat],
            }));
        }
    }
    // Two classes at once, carrion fully funded and litter mineral-free: a pool with no
    // funded share does not take the room scale.
    let mut mixed = Body { body: adult, reserve: 0.995 * cap, ..Body::default() };
    mixed.stomach[Food::Carrion.index()] = 0.5 * k;
    mixed.stomach_mineral[Food::Carrion.index()] = Some(sc.n_tissue * 0.5 * k);
    mixed.stomach[Food::Litter.index()] = 0.5 * k;
    mixed.stomach_mineral[Food::Litter.index()] = Some(0.0);
    let fm = laws::digest(&p.fauna, f, &mut mixed, 120.0);
    digests.insert("mixed".into(), json!({ "after": dump_body(&mixed), "flows": [fm.digested, fm.assimilated, fm.egested, fm.digestion_heat] }));
    // The pool alone: pairing with fuel where the reserve has room, then decay under the cap.
    let mut pool = Body { body: adult, reserve: 0.5 * cap, fuel: 0.1 * adult, n_pool: 0.5 * pool_cap, ..Body::default() };
    laws::digest(&p.fauna, f, &mut pool, 600.0);
    digests.insert("pool_pairs_fuel".into(), json!({ "after": dump_body(&pool) }));
    let mut decay = Body { body: adult, reserve: cap, n_pool: 0.5 * pool_cap, ..Body::default() };
    laws::digest(&p.fauna, f, &mut decay, 600.0);
    digests.insert("pool_decays".into(), json!({ "after": dump_body(&decay) }));
    let mut g = Body { body: 0.5 * (sc.body_min + sc.birth_body), reserve: 0.8 * sc.reserve_of(0.5 * (sc.body_min + sc.birth_body)), ..Body::default() };
    let built_young = laws::grow(sc, &mut g, 60.0);
    let young = 0.5 * (sc.body_min + sc.birth_body);
    let mut gl = Body { body: young, reserve: 0.6 * sc.reserve_of(young), ..Body::default() };
    let built_long = laws::grow(sc, &mut gl, 3600.0);
    let mut fed = Body { body: adult, ..Body::default() };
    fed.stomach[Food::Carrion.index()] = 0.99 * ph.gut.capacity(adult);
    let bite_room = laws::bite_want(ph, &fed, 60.0);
    let mut ga = Body { body: 0.5 * (sc.birth_body + sc.body_max), ..Body::default() };
    ga.reserve = 0.7 * sc.reserve_of(ga.body);
    ga.brood = 0.4 * sc.reserve_of(ga.body);
    let built_adult = laws::grow(sc, &mut ga, 60.0);
    let mut r = Body { body: adult, reserve: 0.1 * cap, fuel: 0.05 * adult, brood: 0.08 * cap, ..Body::default() };
    let (paid, from_body) = laws::respire(sc, &mut r, 0.1 * cap + 0.05 * adult + 0.01 * adult);
    let pred = &p.fauna.predation;
    let heal_cost = heal_cost_of(ph, p);
    let heal_floor = pred.heal_reserve_floor * cap;
    let unit_tick = heal_cost * adult * pred.wound_heal_per_s * DT;
    let (healed, heal_paid) = heal_tick(heal_cost, pred.wound_heal_per_s, adult, 0.25 * unit_tick, 0.5);
    let (healed_small, heal_paid_small) = heal_tick(heal_cost, pred.wound_heal_per_s, adult, cap - heal_floor, 1e-7);
    json!({
        "digest_near_full": digests,
        "grow_young": [built_young, g.body, g.reserve],
        "grow_adult_brood": [built_adult, ga.body, ga.reserve, ga.brood],
        "grow_young_hour": [built_long, gl.body, gl.reserve],
        "bite_into_full_stomach": bite_room,
        "respire_overdraw": [paid, from_body, r.body, r.reserve, r.fuel, r.brood],
        "heal_low_reserve": [healed, heal_paid],
        "heal_small_wound": [healed_small, heal_paid_small],
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let params = PathBuf::from(arg(&args, "params=").expect("params=FILE"));
    let runs = PathBuf::from(arg(&args, "runs=").expect("runs=runs.json"));
    let out = PathBuf::from(arg(&args, "out=").expect("out=DIR"));
    let p = config::load(&params, &[]).unwrap_or_else(|e| panic!("{}: {e}", params.display()));
    let runs: Value = serde_json::from_str(&std::fs::read_to_string(&runs).expect("runs.json")).expect("runs.json parses");

    // knobs.json: the registry dump of the run's set.
    let flora_names: Vec<&str> = cubarium_voxel_flora::Species::ALL.iter().map(|s| s.name()).collect();
    let lines = p.dump().expect("the registry dump");
    let mut dump = BTreeMap::new();
    let mut knobs = Vec::new();
    for l in &lines {
        dump.insert(l.path.clone(), l.value.clone());
        let seg: Vec<&str> = l.path.split('.').collect();
        let species = match seg.as_slice() {
            ["fauna", "founders", name, ..] => (*name).to_string(),
            ["flora", name, _, ..] if flora_names.contains(name) => (*name).to_string(),
            _ => "all".to_string(),
        };
        let shown = match Founder::ALL.iter().find(|f| f.name() == species) {
            Some(&f) => display(f),
            None => species.clone(),
        };
        let value = l.value.parse::<f64>().map(num).unwrap_or_else(|_| json!(l.value.trim_matches('"')));
        knobs.push(json!({
            "path": l.path, "species": species, "display": shown, "value": value,
            "unit": l.row.unit, "range": l.row.range.to_string(), "what": l.row.what,
            "grade": l.row.grade, "provenance": l.row.provenance,
        }));
    }
    for s in cubarium_voxel_flora::Species::ALL {
        let path = format!("flora.{}.n_tissue", s.name());
        if s.name() != "glowcap" {
            assert_eq!(dump.get(&path).map(String::as_str), Some("0.02"), "{path}: the foliage mineral assumes every leaf at 0.02");
        }
    }
    let day = p.fauna.life.ecological_day_s;
    let knobs_doc = json!({
        "what": "Every ecological setting of the run's resolved parameter set (the registry dump), with its unit and the registry row's meaning.",
        "params_file": params.display().to_string(),
        "rows": knobs,
    });
    std::fs::create_dir_all(&out).expect("out dir");
    std::fs::write(out.join("knobs.json"), serde_json::to_string_pretty(&knobs_doc).unwrap()).expect("knobs.json");

    // budget.json.
    let mut species = Vec::new();
    for f in Founder::ALL {
        let ph = p.fauna.founder(f);
        let sc = &ph.core;
        let r = sc.reproduction;
        let name = f.name();
        let at = |rest: &str| format!("fauna.founders.{name}.{rest}");
        let mut i = Inputs { map: Map::new() };
        for (k, v) in [
            ("maintenance_per_s", sc.maintenance_per_s), ("body_min", sc.body_min), ("birth_body", sc.birth_body),
            ("body_max", sc.body_max), ("birth_cost", sc.birth_cost), ("reserve_cap", sc.reserve_cap),
            ("fuel_cap", sc.fuel_cap), ("growth_max_per_s", sc.growth_max_per_s),
            ("growth_reserve_floor", sc.growth_reserve_floor), ("n_tissue", sc.n_tissue),
            ("n_pool_cap", sc.n_pool_cap), ("n_pool_half_life_s", sc.n_pool_half_life_s),
            ("lifespan_median_s", sc.lifespan_median_s),
        ] {
            i.knob(&dump, k, &at(&format!("core.{k}")), v);
        }
        for (k, v) in [
            ("stomach_k", ph.gut.stomach_k), ("bite_per_body_s", ph.gut.bite_per_body_s),
            ("mass_exponent", ph.gut.mass_exponent),
        ] {
            i.knob(&dump, &format!("gut.{k}"), &at(&format!("gut.{k}")), v);
        }
        for (k, v) in [
            ("motor_respiration_per_s", ph.motor_respiration_per_s), ("sleep_upkeep", ph.sleep_upkeep),
            ("bite_spill_fraction", ph.bite_spill_fraction), ("foliage_handling", ph.foliage_handling),
        ] {
            i.knob(&dump, k, &at(k), v);
        }
        for (k, v) in [
            ("surplus_floor", r.surplus_floor), ("gestation_s", r.gestation_s),
            ("young_per_birth", f64::from(r.young_per_birth)), ("birth_interval_s", r.birth_interval_s),
            ("clutch_size", f64::from(r.clutch_size)), ("egg_organic", r.egg_organic),
            ("incubation_s", r.incubation_s), ("clutch_max", f64::from(r.clutch_max)),
            ("brood_share", r.brood_share), ("surplus_hold_s", r.surplus_hold_s),
            ("gestation_upkeep_factor", r.gestation_upkeep_factor),
            ("litters_per_year", f64::from(r.litters_per_year)),
        ] {
            i.knob(&dump, &format!("reproduction.{k}"), &at(&format!("core.reproduction.{k}")), v);
        }
        let mode = match r.mode {
            BirthMode::Gestation => "gestation",
            BirthMode::Eggs => "eggs",
        };
        i.fixed("reproduction.mode", json!(mode), "Reproduction::mode (an enum, not a numeric knob)");
        for (k, v) in [
            ("weaning_age_s", ph.nursing.weaning_age_s), ("nurse_rate_per_s", ph.nursing.nurse_rate_per_s),
            ("nurse_efficiency", ph.nursing.nurse_efficiency), ("nurse_reserve_floor", ph.nursing.nurse_reserve_floor),
        ] {
            i.knob(&dump, &format!("nursing.{k}"), &at(&format!("nursing.{k}")), v);
        }
        if let Some(k) = ph.pack {
            for (key, v) in [
                ("litter_size_max", f64::from(k.litter_size_max)), ("litter_interval_s", k.litter_interval_s),
                ("independence_age_s", k.independence_age_s), ("provision_rate_per_s", k.provision_rate_per_s),
                ("provision_efficiency", k.provision_efficiency), ("provision_reserve_fraction", k.provision_reserve_fraction),
                ("breed_reserve_fraction", k.breed_reserve_fraction),
            ] {
                i.knob(&dump, &format!("pack.{key}"), &at(&format!("pack.{key}")), v);
            }
        }
        if let Some(l) = ph.larva {
            for (key, v) in [
                ("period_s", l.period_s), ("foliage_yield", l.foliage_yield),
                ("emerge_body_fraction", l.emerge_body_fraction), ("emerge_reserve_fraction", l.emerge_reserve_fraction),
                ("death_per_s", l.death_per_s), ("starve_s", l.starve_s),
            ] {
                i.knob(&dump, &format!("larva.{key}"), &at(&format!("larva.{key}")), v);
            }
        }
        let pred = &p.fauna.predation;
        i.knob(&dump, "wound_heal_per_s", "fauna.predation.wound_heal_per_s", pred.wound_heal_per_s);
        match ph.heal_cost {
            Some(c) => i.knob(&dump, "heal_cost", &at("heal_cost"), c),
            None => i.knob(&dump, "heal_cost", "fauna.predation.heal_cost", pred.heal_cost),
        }
        i.knob(&dump, "heal_reserve_floor", "fauna.predation.heal_reserve_floor", pred.heal_reserve_floor);
        let life = &p.fauna.life;
        for (k, v) in [
            ("lifespan_shape", life.lifespan_shape), ("lifespan_draw_min", life.lifespan_draw_min),
            ("lifespan_draw_max", life.lifespan_draw_max), ("ecological_day_s", life.ecological_day_s),
        ] {
            i.knob(&dump, k, &format!("fauna.life.{k}"), v);
        }
        let diet: Vec<Food> = ph.diet.foods().collect();
        for food in Food::ALL {
            let n = food.name();
            i.knob(&dump, &format!("gut.digestion_s.{n}"), &at(&format!("gut.digestion_s.{n}")), ph.gut.digestion_s[food.index()]);
            i.knob(&dump, &format!("yield_by_food.{n}"), &at(&format!("yield_by_food.{n}")), ph.yield_for(food));
            i.knob(&dump, &format!("protein_digestibility.{n}"), &at(&format!("protein_digestibility.{n}")), ph.digestibility_for(food));
        }
        i.fixed("diet", json!(diet.iter().map(|x| x.name()).collect::<Vec<_>>()), "FounderPhysiology::diet (a set of food classes)");
        let mut minerals = Vec::new();
        for &food in &diet {
            let n = food.name();
            let (path, why) = mineral_path(food);
            let m: f64 = dump[path].parse().expect("mineral");
            i.knob(&dump, &format!("mineral.{n}"), path, m);
            i.map.get_mut(&format!("mineral.{n}")).unwrap()["source"] = json!(why);
            minerals.push((food, m));
        }
        let measured = &runs["budget_inputs"][name];
        let t = Typical {
            awake: measured["awake_share"].as_f64().expect("awake_share"),
            effort: measured["motor_effort"].as_f64().expect("motor_effort"),
        };
        let src = measured["source"].as_str().unwrap_or("").to_string();
        i.fixed("typical.awake_share", json!(t.awake), &src);
        i.fixed("typical.motor_effort", json!(t.effort), &src);

        let sizes = [
            ("birth", sc.body_min),
            ("mid_juvenile", 0.5 * (sc.body_min + sc.birth_body)),
            ("adult", sc.body_max),
        ];
        let rows: Vec<Value> = sizes.iter().map(|&(label, b)| size_rows(f, &p, b, label, &minerals, &t)).collect();
        // The food growth is judged on: the best reserve gain at birth size.
        let grow_food = rows[0]["best_food"].as_str().and_then(|n| minerals.iter().find(|(x, _)| x.name() == n).copied());
        let growth = if ph.larva.is_some() {
            json!({ "note": "adults emerge from the larva field at emerge_body_fraction x body_max and do not grow; see `larva`" })
        } else {
            json!({
                "reserve_full": growth_hours(&p.fauna, f, Food::Litter, 0.0, &t, false),
                "gut_limited": grow_food.map_or(Value::Null, |(food, m)| growth_hours(&p.fauna, f, food, m, &t, true)),
            })
        };
        let larva = ph.larva.map_or(Value::Null, |l| {
            let adult = l.emerge_body_fraction * sc.body_max * (1.0 + l.emerge_reserve_fraction);
            json!({
                "emerged_adult_organic": adult,
                "leaf_per_adult_at_yield": num(adult / l.foliage_yield),
                "period_h": l.period_s / 3600.0,
                "survival_over_period_background": (-l.death_per_s * l.period_s).exp(),
            })
        });
        let median = sc.lifespan_median_s;
        let lifespan = json!({
            "median_h": median / 3600.0,
            "median_days": median / day,
            "mean_h": num(mean_life_s(life, median) / 3600.0),
            "draw_range_h": [life.lifespan_draw_min * median / 3600.0, life.lifespan_draw_max * median / 3600.0],
        });
        let package = r.package_cost(sc);
        let breeding = json!({
            "mode": mode,
            "package_cost": package,
            "surplus_reserve": r.surplus_reserve(sc),
            "cost_per_offspring": if r.mode == BirthMode::Gestation { sc.birth_cost / f64::from(r.young_per_birth.max(1)) } else { r.egg_organic },
            "gestation_h": r.gestation_s / 3600.0,
            "incubation_h": r.incubation_s / 3600.0,
            "birth_interval_h": r.birth_interval_s / 3600.0,
            "nursing_on": ph.nursing.on(),
            "weaning_h": ph.nursing.weaning_age_s / 3600.0,
            "pack_litter_interval_h": ph.pack.map_or(Value::Null, |k| json!(k.litter_interval_s / 3600.0)),
            "pack_independence_h": ph.pack.map_or(Value::Null, |k| json!(k.independence_age_s / 3600.0)),
        });
        species.push(json!({
            "species": name,
            "display": display(f),
            "inputs": i.map,
            "sizes": rows,
            "growth": growth,
            "larva": larva,
            "breeding": breeding,
            "lifespan": lifespan,
            "probes": probes(f, &p, &minerals),
        }));
    }
    let doc = json!({
        "what": "FOOD-BOOK budget: each species' intake ceilings, costs, growth, reserve, breeding, healing and lifespan at birth, mid-juvenile and adult size, from the sim's own laws (crates/cubarium-webmodel/examples/food_book.rs).",
        "params_file": params.display().to_string(),
        "dt_s": DT,
        "game_day_s": day,
        "units": "organic units (org-units) of matter; rates per second (per_s), per hour (per_h) and per game day (per_day = 2 h)",
        "species": species,
    });
    std::fs::write(out.join("budget.json"), serde_json::to_string_pretty(&doc).unwrap()).expect("budget.json");
    eprintln!("wrote {} and {}", out.join("knobs.json").display(), out.join("budget.json").display());
}
