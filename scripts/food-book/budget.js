// FOOD-BOOK budget.js: the food book's formulas in plain JavaScript, for the page's what-ifs.
//
// The same arithmetic as crates/cubarium-webmodel/examples/food_book.rs, which calls the sim's
// own laws (crates/cubarium-webmodel/src/fauna/laws.rs, mirroring crates/cubarium-voxel-fauna/
// src/step/*.rs). Every branch and cap of those laws is kept here; scripts/food-book/check.mjs
// holds this file to budget.json at 1e-9 relative.
//
// Use:
//   import { knobMap, resolveInputs, budget, speciesBudget } from "./budget.js";
//   const knobs = knobMap(knobsJson);                 // path -> value, from knobs.json
//   knobs["fauna.predation.heal_cost"] = 0.25;         // a what-if
//   const inp = resolveInputs(budgetJson.species[i].inputs, knobs);
//   const sp = budgetJson.species[i];                  // its code id and display name
//   const rows = budget(inp, sp.species, sp.sizes[2].body); // one body size
//   const all = speciesBudget(inp, sp.species, sp.display); // the budget.json entry
//
// Units: organic units (org-units) of matter, seconds; rates come as {per_s, per_h, per_day}.

export const DT = 0.05; // the sim's tick, s (cubarium_voxel::DT, 20 Hz)
export const FOODS = ["litter", "cap_tissue", "carrion", "foliage", "film", "nectar", "fruit", "larva"];

const clamp = (x, lo, hi) => Math.min(Math.max(x, lo), hi);
// Rust's f64::max/min ignore a NaN operand; Math.max/min propagate it. The laws only call
// these on numbers, but keep Rust's meaning.
const fmax = (a, b) => (Number.isNaN(a) ? b : Number.isNaN(b) ? a : Math.max(a, b));
const fmin = (a, b) => (Number.isNaN(a) ? b : Number.isNaN(b) ? a : Math.min(a, b));
const num = (x) => (Number.isFinite(x) ? x : null);

/** knobs.json -> {path: value}. */
export function knobMap(knobsJson) {
  const m = {};
  for (const r of knobsJson.rows) m[r.path] = r.value;
  return m;
}

/** budget.json's `inputs` spec (key -> {path, value}) read against a knob map: a key with a
 * path takes the knob's current value, one without keeps its fixed value. */
export function resolveInputs(spec, knobs) {
  const inp = {};
  for (const [k, v] of Object.entries(spec)) {
    inp[k] = v.path != null && knobs && v.path in knobs ? knobs[v.path] : v.value;
  }
  return inp;
}

const g = (inp, k) => {
  const v = inp[k];
  if (v === undefined) throw new Error(`input ${k} missing`);
  return v;
};
const opt = (inp, k, d) => (inp[k] === undefined ? d : inp[k]);
const yieldFor = (inp, food) => opt(inp, `yield_by_food.${food}`, 0);
const digestibilityFor = (inp, food) => opt(inp, `protein_digestibility.${food}`, 0);
const tauOf = (inp, food) => opt(inp, `gut.digestion_s.${food}`, 0);

// --- config methods (crates/cubarium-voxel-fauna/src/{body,lib}.rs) ---

/** Gut::throughput_factor: (body / body_max)^(e - 1). */
export function throughput(inp, body) {
  const e = g(inp, "gut.mass_exponent");
  const bmax = g(inp, "body_max");
  if (e === 1.0 || !(body > 0) || !(bmax > 0)) return 1.0;
  return Math.pow(body / bmax, e - 1.0);
}
export const capacity = (inp, body) => g(inp, "gut.stomach_k") * body;
export const reserveOf = (inp, body) => g(inp, "reserve_cap") * body;
const holdsGrowthFloor = (inp, body) => body < g(inp, "birth_body") && body < g(inp, "body_max");

function clutchFor(inp, reserve) {
  const max = g(inp, "reproduction.clutch_max");
  const egg = g(inp, "reproduction.egg_organic");
  if (max === 0) return g(inp, "reproduction.clutch_size");
  if (!(egg > 0) || !Number.isFinite(reserve)) return 0;
  const paid = Math.floor((reserve - g(inp, "reproduction.surplus_floor")) / egg);
  if (!(paid >= 1)) return 0;
  return Math.trunc(Math.min(paid, max));
}
function fullClutch(inp, cap) {
  if (g(inp, "reproduction.clutch_max") === 0) {
    const size = g(inp, "reproduction.clutch_size");
    const fits = size * g(inp, "reproduction.egg_organic") + g(inp, "reproduction.surplus_floor") <= cap;
    return fits ? size : 0;
  }
  return clutchFor(inp, cap);
}
function broodTarget(inp, body) {
  if (!(g(inp, "reproduction.brood_share") > 0) || g(inp, "reproduction.mode") !== "eggs") return 0;
  const n = fullClutch(inp, reserveOf(inp, body));
  if (n === 0) return 0;
  return n * g(inp, "reproduction.egg_organic") + g(inp, "reproduction.surplus_floor");
}
function packageCost(inp) {
  if (g(inp, "reproduction.mode") === "gestation") return g(inp, "birth_cost");
  if (g(inp, "reproduction.clutch_max") > 0) return g(inp, "reproduction.egg_organic");
  return g(inp, "reproduction.clutch_size") * g(inp, "reproduction.egg_organic");
}

// --- the laws (crates/cubarium-webmodel/src/fauna/laws.rs) ---

export function newBody(body) {
  return {
    body, reserve: 0, fuel: 0, brood: 0, n_pool: 0,
    stomach: Object.fromEntries(FOODS.map((f) => [f, 0])),
    stomach_mineral: Object.fromEntries(FOODS.map((f) => [f, null])),
  };
}
const stomachTotal = (b) => FOODS.reduce((s, f) => s + b.stomach[f], 0);

/** laws::upkeep_per_s */
export const upkeepPerS = (inp, body, awake) =>
  g(inp, "maintenance_per_s") * body * (awake + (1.0 - awake) * g(inp, "sleep_upkeep"));
/** laws::motor_per_s */
export const motorPerS = (inp, body, awake, effort) => g(inp, "motor_respiration_per_s") * body * awake * effort;

/** laws::digested_share */
export function digestedShare(tau, dt) {
  if (!(tau > 0)) return 1.0;
  const perTick = fmin(DT / tau, 1.0);
  return 1.0 - Math.pow(1.0 - perTick, dt / DT);
}

const poolTissue = (inp, nPool) => {
  const nt = g(inp, "n_tissue");
  return nt > 0 ? fmax(nPool / nt, 0) : Infinity;
};

function earmarkBrood(inp, b, placed) {
  const share = g(inp, "reproduction.brood_share");
  if (share > 0 && b.body >= g(inp, "birth_body")) {
    const target = broodTarget(inp, b.body);
    if (b.brood < target) b.brood = fmin(b.brood + share * placed, target);
  }
}

function nPoolStep(inp, b, dt) {
  if (!(b.n_pool > 0)) return;
  const nt = g(inp, "n_tissue");
  const room = fmax(reserveOf(inp, b.body) - b.reserve, 0);
  const x = fmax(fmin(fmin(b.fuel, poolTissue(inp, b.n_pool)), room), 0);
  if (x > 0) {
    b.fuel -= x;
    b.reserve += x;
    b.n_pool = fmax(b.n_pool - nt * x, 0);
    earmarkBrood(inp, b, x);
  }
  const hl = g(inp, "n_pool_half_life_s");
  const kept = hl > 0 ? Math.pow(0.5, dt / hl) : 0.0;
  b.n_pool = fmax(fmin(b.n_pool * kept, fmax(g(inp, "n_pool_cap") * nt * b.body, 0)), 0);
}

/** laws::digest: returns the step's flows. */
export function digest(inp, b, dt) {
  const f = { digested: 0, assimilated: 0, egested: 0, digestion_heat: 0 };
  const nt = g(inp, "n_tissue");
  if (stomachTotal(b) > 0) {
    const speed = throughput(inp, b.body);
    const room = fmax(reserveOf(inp, b.body) - b.reserve, 0);
    const raw = {}, funded = {}, nShare = {};
    let yields = 0, spare = 0;
    for (const food of FOODS) {
      raw[food] = 0; funded[food] = 0; nShare[food] = 0;
      const p = b.stomach[food];
      if (!(p > 0)) continue;
      const tau = tauOf(inp, food) / speed;
      raw[food] = p * digestedShare(tau, dt);
      const mineral = b.stomach_mineral[food] ?? nt * p;
      nShare[food] = (clamp(digestibilityFor(inp, food), 0, 1) * mineral) / p;
      const mineralShare = nt > 0 ? nShare[food] / nt : Infinity;
      const y = clamp(yieldFor(inp, food), 0, 1);
      funded[food] = fmin(y, fmax(mineralShare, 0));
      yields += raw[food] * funded[food];
      if (funded[food] > 0) spare += raw[food] * (y - funded[food]);
    }
    yields += fmin(spare, poolTissue(inp, b.n_pool));
    const scale = yields > room && yields > 0 ? room / yields : 1.0;
    for (const food of FOODS) {
      const poolScale = funded[food] > 0 ? scale : 1.0;
      const d = raw[food] * poolScale;
      if (!(d > 0)) continue;
      const before = b.stomach[food];
      b.stomach[food] = fmax(before - d, 0);
      if (b.stomach_mineral[food] !== null) b.stomach_mineral[food] *= fmax(1.0 - d / before, 0);
      b.n_pool += nShare[food] * d;
      const y = clamp(yieldFor(inp, food), 0, 1);
      const absorbed = y * d;
      const tissue = fmin(absorbed, poolTissue(inp, b.n_pool));
      const placed = fmin(tissue, fmax(reserveOf(inp, b.body) - b.reserve, 0));
      const fuel = fmin(fmax(absorbed - tissue, 0), fmax(g(inp, "fuel_cap") * b.body - b.fuel, 0));
      b.reserve += placed;
      b.n_pool = fmax(b.n_pool - nt * placed, 0);
      b.fuel += fuel;
      earmarkBrood(inp, b, placed);
      f.digested += d;
      f.assimilated += placed + fuel;
      f.digestion_heat += absorbed - placed - fuel;
      f.egested += (1.0 - y) * d;
    }
  }
  nPoolStep(inp, b, dt);
  return f;
}

/** laws::respire: fuel, then reserve, then structure; the brood pays its share. */
export function respire(inp, b, want) {
  if (!(want > 0)) return [0, 0];
  const fromFuel = fmin(want, fmax(b.fuel, 0));
  const fromReserve = fmin(want - fromFuel, fmax(b.reserve, 0));
  const fromBody = fmin(want - fromFuel - fromReserve, fmax(b.body, 0));
  b.fuel -= fromFuel;
  b.reserve -= fromReserve;
  b.body -= fromBody;
  if (b.brood > 0) b.brood = fmax(b.brood - g(inp, "reproduction.brood_share") * fromReserve, 0);
  b.brood = fmin(b.brood, fmax(b.reserve, 0));
  return [fromFuel + fromReserve + fromBody, fromBody];
}

/** laws::grow: returns what was built. */
export function grow(inp, b, dt) {
  b.brood = fmax(fmin(b.brood, fmax(b.reserve, 0)), 0);
  const free = b.reserve - b.brood;
  const room = fmax(g(inp, "body_max") - b.body, 0);
  if (!(room > 0) || !(free > 0)) return 0;
  const cap = reserveOf(inp, b.body);
  const fullness = cap > 0 ? fmin(b.reserve / cap, 1.0) : 1.0;
  const floor = holdsGrowthFloor(inp, b.body) ? g(inp, "growth_reserve_floor") : 0.0;
  const rate = floor < 1.0 ? clamp((fullness - floor) / (1.0 - floor), 0, 1) : 0.0;
  const aboveFloor = fmax((b.reserve - floor * cap) / (1.0 + floor * g(inp, "reserve_cap")), 0);
  const built = fmin(fmin(fmin(g(inp, "growth_max_per_s") * dt * rate, room), free), aboveFloor);
  b.reserve -= built;
  b.body += built;
  return built;
}

/** laws::bite_want */
export function biteWant(inp, b, dt) {
  const want = g(inp, "gut.bite_per_body_s") * throughput(inp, b.body) * b.body * dt;
  const room = fmax(capacity(inp, b.body) - stomachTotal(b), 0);
  const reaches = fmax(1.0 - clamp(g(inp, "bite_spill_fraction"), 0, 1), 1e-12);
  return fmin(fmax(want, 0), room / reaches);
}

/** laws::gut_ceiling_per_s */
export function gutCeilingPerS(inp, body, food) {
  const tau = tauOf(inp, food);
  if (!(tau > 0)) return 0;
  return (clamp(yieldFor(inp, food), 0, 1) * capacity(inp, body) * throughput(inp, body)) / tau;
}

/** laws::lifespan_survival for a newborn (`arriving` false). */
export function lifespanSurvival(inp, medianS, ageS) {
  if (!(medianS > 0)) return 1.0;
  const k = g(inp, "lifespan_shape");
  const dmin = g(inp, "lifespan_draw_min"), dmax = g(inp, "lifespan_draw_max");
  const lo = Number.isFinite(dmin) ? clamp(dmin, 0, 1) : 0.0;
  const hi = Number.isFinite(dmax) ? fmax(dmax, 1.0) : 1.0;
  const shaped = Number.isFinite(k) && k > 0;
  const ln2 = Math.LN2;
  const cdf = (x) => 1.0 - Math.exp(-ln2 * Math.pow(x, k));
  const flo = cdf(lo), fhi = cdf(hi);
  const x = ageS / medianS;
  if (!shaped) return x < 1.0 ? 1.0 : 0.0;
  if (x <= lo) return 1.0;
  if (x >= hi) return 0.0;
  if (x <= 1.0) return 1.0 - (0.5 * (cdf(x) - flo)) / fmax(0.5 - flo, 1e-300);
  return (0.5 * (fhi - cdf(x))) / fmax(fhi - 0.5, 1e-300);
}

/** The healing floor (CARE-COSTS), organic: `heal_reserve_floor` x the reserve cap; 0 when
 * the input is absent (a book made before the knob). */
export const healFloor = (inp, cap) => (inp.heal_reserve_floor !== undefined ? g(inp, "heal_reserve_floor") : 0) * cap;

/** Healing one tick (step/maintenance.rs `heal`): [healed, paid]. `reserve` is what stands
 * above the healing floor. */
export function healTick(inp, body, reserve, wound) {
  if (!(reserve > 0)) return [0, 0];
  const unit = g(inp, "heal_cost") * body;
  let healed = fmin(wound, g(inp, "wound_heal_per_s") * DT);
  if (unit > 0 && healed * unit > reserve) healed = reserve / unit;
  if (!(healed > 0)) return [0, 0];
  return [healed, healed * unit];
}

// --- the book (food_book.rs) ---

const rate = (x, day) => ({ per_s: num(x), per_h: num(x * 3600.0), per_day: num(x * day) });

function minerals(inp) {
  return g(inp, "diet").map((food) => [food, g(inp, `mineral.${food}`)]);
}
const typical = (inp) => ({ awake: g(inp, "typical.awake_share"), effort: g(inp, "typical.motor_effort") });

function fullStomachTick(inp, body, food, mineral) {
  const k = capacity(inp, body);
  const b = newBody(body);
  b.stomach[food] = k;
  b.stomach_mineral[food] = mineral * k;
  const f = digest(inp, b, DT);
  return [f.digested / DT, b.reserve / DT, b.fuel / DT, f.digestion_heat / DT, f.egested / DT];
}

const nursingOn = (inp) => g(inp, "nursing.weaning_age_s") > 0 && g(inp, "nursing.nurse_rate_per_s") > 0;
const hasPack = (inp) => inp["pack.provision_rate_per_s"] !== undefined;

/** One body size's rows: what budget.json's `sizes[i]` holds. */
export function budget(inp, species, body, label = "custom") {
  const day = g(inp, "ecological_day_s");
  const t = typical(inp);
  const cap = reserveOf(inp, body);
  const upAwake = upkeepPerS(inp, body, 1.0);
  const upAsleep = upkeepPerS(inp, body, 0.0);
  const upDay = upkeepPerS(inp, body, t.awake);
  const motorCruise = motorPerS(inp, body, 1.0, 1.0);
  const motorDay = motorPerS(inp, body, t.awake, t.effort);
  const costs = upDay + motorDay;
  const bite = biteWant(inp, newBody(body), DT) / DT;
  const foods = {};
  let bestEnergy = -Infinity, bestGain = -Infinity, bestFood = null;
  for (const [food, mineral] of minerals(inp)) {
    const ceiling = gutCeilingPerS(inp, body, food);
    const [raw, toReserve, toFuel, heat, dung] = fullStomachTick(inp, body, food, mineral);
    const gain = toReserve - fmax(costs - toFuel, 0);
    const biteFood = food === "foliage" ? bite * g(inp, "foliage_handling") : bite;
    if (gain > bestGain) { bestGain = gain; bestFood = food; }
    bestEnergy = fmax(bestEnergy, ceiling - costs);
    foods[food] = {
      eat_max_raw: rate(raw, day),
      bite_max_raw: rate(biteFood, day),
      assimilate_max: rate(ceiling, day),
      to_reserve: rate(toReserve, day),
      to_fuel: rate(toFuel, day),
      to_heat: rate(heat, day),
      to_dung: rate(dung, day),
      reserve_gain_max: rate(gain, day),
      headroom_rest: num(ceiling / upAwake),
      headroom_typical: num(ceiling / costs),
      reserve_headroom_typical: num((toReserve + fmin(toFuel, costs)) / costs),
    };
  }
  const gb = newBody(body);
  gb.reserve = cap;
  const growFull = grow(inp, gb, DT) / DT;
  const mode = g(inp, "reproduction.mode");
  const gs = g(inp, "reproduction.gestation_s");
  const gestationDraw = mode === "gestation" && gs > 0 ? g(inp, "birth_cost") / gs : 0;
  const gestationRaise = (fmax(g(inp, "reproduction.gestation_upkeep_factor"), 0) - 1.0) * upDay;
  const nursing = nursingOn(inp) ? g(inp, "nursing.nurse_rate_per_s") * body : 0;
  const provision = hasPack(inp) ? g(inp, "pack.provision_rate_per_s") * body : 0;
  const provisionEff = hasPack(inp) ? g(inp, "pack.provision_efficiency") : 0;
  const [, healPaid] = healTick(inp, body, cap - healFloor(inp, cap), 1.0);
  const healRate = healPaid / DT;
  const share = (cost, surplus) => (cost > 0 ? num(cost / surplus) : 0.0);
  const clutch = fullClutch(inp, cap);
  const healCost = g(inp, "heal_cost");
  const healPerS = g(inp, "wound_heal_per_s");
  return {
    label,
    body,
    size_of_adult: body / g(inp, "body_max"),
    stomach_capacity: capacity(inp, body),
    reserve_capacity: cap,
    fuel_capacity: g(inp, "fuel_cap") * body,
    throughput_factor: throughput(inp, body),
    foods,
    best_food: bestFood,
    upkeep_awake: rate(upAwake, day),
    upkeep_asleep: rate(upAsleep, day),
    upkeep_typical: rate(upDay, day),
    motor_cruise: rate(motorCruise, day),
    motor_typical: rate(motorDay, day),
    costs_typical: rate(costs, day),
    growth_full_reserve: rate(growFull, day),
    growth_relative_per_h: num((growFull * 3600.0) / body),
    full_reserve_hours: {
      awake: num(cap / upAwake / 3600.0),
      asleep: num(cap / upAsleep / 3600.0),
      typical: num(cap / costs / 3600.0),
      fuel_typical: num((g(inp, "fuel_cap") * body) / costs / 3600.0),
      structure_to_body_min_typical: num(fmax(body - g(inp, "body_min"), 0) / costs / 3600.0),
    },
    best_energy_surplus: rate(bestEnergy, day),
    best_reserve_gain: rate(bestGain, day),
    breeding: {
      gestation_draw: rate(gestationDraw, day),
      gestation_upkeep_raise: rate(gestationRaise, day),
      full_clutch: clutch,
      full_clutch_cost: clutch * g(inp, "reproduction.egg_organic"),
      brood_target: broodTarget(inp, body),
      nursing_given: rate(nursing, day),
      nursing_received: rate(nursing * g(inp, "nursing.nurse_efficiency"), day),
      provision_given: rate(provision, day),
      provision_received: rate(provision * provisionEff, day),
    },
    healing: {
      cost_per_wound: healCost * body,
      cost_per_wound_share_of_full_reserve: num((healCost * body) / cap),
      reserve_floor: healFloor(inp, cap),
      heal_rate_wound: rate(healPerS, day),
      cost_at_full_speed: rate(healRate, day),
      hours_to_heal_half_wound: num(0.5 / healPerS / 3600.0),
    },
    shares_of_energy_surplus: {
      nursing: share(nursing, bestEnergy),
      provisioning: share(provision, bestEnergy),
      gestation: share(gestationDraw + gestationRaise, bestEnergy),
      healing_full_speed: share(healRate, bestEnergy),
    },
    shares_of_reserve_gain: {
      nursing: share(nursing, bestGain),
      provisioning: share(provision, bestGain),
      gestation: share(gestationDraw + gestationRaise, bestGain),
      healing_full_speed: share(healRate, bestGain),
    },
  };
}

/** food_book.rs growth_hours: newborn to birth_body and to 0.999 body_max, fully fed. */
export function growthHours(inp, food, mineral, gutLimited) {
  const t = typical(inp);
  const bodyMin = g(inp, "body_min"), birthBody = g(inp, "birth_body"), bodyMax = g(inp, "body_max");
  const pkg = g(inp, "reproduction.mode") === "gestation" ? g(inp, "birth_cost") : g(inp, "reproduction.egg_organic");
  const b = newBody(bodyMin);
  b.reserve = fmax(pkg - bodyMin, 0);
  const dt = 1.0;
  let toMature = NaN, toAdult = NaN;
  const adult = 0.999 * bodyMax;
  let ts = 0, fullSum = 0, fullN = 0, died = false;
  const limit = 1000.0 * 3600.0;
  while (ts < limit) {
    const before = b.body;
    if (gutLimited) {
      const k = capacity(inp, b.body);
      for (const f of FOODS) { b.stomach[f] = 0; b.stomach_mineral[f] = null; }
      b.stomach[food] = k;
      b.stomach_mineral[food] = mineral * k;
      const want = (upkeepPerS(inp, b.body, t.awake) + motorPerS(inp, b.body, t.awake, t.effort)) * dt;
      respire(inp, b, want);
      digest(inp, b, dt);
    } else {
      b.reserve = reserveOf(inp, b.body);
    }
    grow(inp, b, dt);
    ts += dt;
    if (b.body < bodyMin) { died = true; break; }
    const cap = reserveOf(inp, b.body);
    if (Number.isNaN(toMature)) {
      fullSum += cap > 0 ? b.reserve / cap : 0;
      fullN += 1;
    }
    const cross = (target) => ts - dt + (dt * (target - before)) / (b.body - before);
    if (Number.isNaN(toMature) && b.body >= birthBody) toMature = cross(birthBody);
    if (b.body >= adult) { toAdult = cross(adult); break; }
    if (!gutLimited && b.body <= before) break;
  }
  return {
    food: gutLimited ? food : null,
    hours_to_birth_body: num(toMature / 3600.0),
    hours_to_adult: num(toAdult / 3600.0),
    body_at_end: b.body,
    hours_run: ts / 3600.0,
    died,
    mean_fullness_to_maturity: num(fullSum / fullN),
  };
}

function meanLifeS(inp, median) {
  if (!(median > 0)) return NaN;
  const hi = fmax(g(inp, "lifespan_draw_max"), 1.0) * median;
  const n = 4000;
  const d = hi / n;
  let s = 0;
  for (let i = 0; i < n; i++) s += lifespanSurvival(inp, median, (i + 0.5) * d) * d;
  return s;
}

/** The whole budget.json entry for one species. */
export function speciesBudget(inp, species, display) {
  const day = g(inp, "ecological_day_s");
  const bodyMin = g(inp, "body_min"), birthBody = g(inp, "birth_body"), bodyMax = g(inp, "body_max");
  const sizes = [["birth", bodyMin], ["mid_juvenile", 0.5 * (bodyMin + birthBody)], ["adult", bodyMax]];
  const rows = sizes.map(([label, b]) => budget(inp, species, b, label));
  const hasLarva = inp["larva.period_s"] !== undefined;
  const ms = minerals(inp);
  const growFood = ms.find(([f]) => f === rows[0].best_food);
  const growth = hasLarva
    ? { note: "adults emerge from the larva field at emerge_body_fraction x body_max and do not grow; see `larva`" }
    : {
        reserve_full: growthHours(inp, "litter", 0.0, false),
        gut_limited: growFood ? growthHours(inp, growFood[0], growFood[1], true) : null,
      };
  let larva = null;
  if (hasLarva) {
    const adult = g(inp, "larva.emerge_body_fraction") * bodyMax * (1.0 + g(inp, "larva.emerge_reserve_fraction"));
    larva = {
      emerged_adult_organic: adult,
      leaf_per_adult_at_yield: num(adult / g(inp, "larva.foliage_yield")),
      period_h: g(inp, "larva.period_s") / 3600.0,
      survival_over_period_background: Math.exp(-g(inp, "larva.death_per_s") * g(inp, "larva.period_s")),
    };
  }
  const median = g(inp, "lifespan_median_s");
  const lifespan = {
    median_h: median / 3600.0,
    median_days: median / day,
    mean_h: num(meanLifeS(inp, median) / 3600.0),
    draw_range_h: [(g(inp, "lifespan_draw_min") * median) / 3600.0, (g(inp, "lifespan_draw_max") * median) / 3600.0],
  };
  const mode = g(inp, "reproduction.mode");
  const breeding = {
    mode,
    package_cost: packageCost(inp),
    surplus_reserve: packageCost(inp) + g(inp, "reproduction.surplus_floor"),
    cost_per_offspring: mode === "gestation" ? g(inp, "birth_cost") / Math.max(g(inp, "reproduction.young_per_birth"), 1) : g(inp, "reproduction.egg_organic"),
    gestation_h: g(inp, "reproduction.gestation_s") / 3600.0,
    incubation_h: g(inp, "reproduction.incubation_s") / 3600.0,
    birth_interval_h: g(inp, "reproduction.birth_interval_s") / 3600.0,
    nursing_on: nursingOn(inp),
    weaning_h: g(inp, "nursing.weaning_age_s") / 3600.0,
    pack_litter_interval_h: hasPack(inp) ? g(inp, "pack.litter_interval_s") / 3600.0 : null,
    pack_independence_h: hasPack(inp) ? g(inp, "pack.independence_age_s") / 3600.0 : null,
  };
  return { species, display, sizes: rows, growth, larva, breeding, lifespan };
}

/** food_book.rs `probes`: the laws at states the rows never reach, for the check's coverage. */
export function probes(inp) {
  const adult = g(inp, "body_max");
  const cap = reserveOf(inp, adult);
  const fuelCap = g(inp, "fuel_cap"), nt = g(inp, "n_tissue");
  const dumpBody = (b) => ({ body: b.body, reserve: b.reserve, fuel: b.fuel, brood: b.brood, n_pool: b.n_pool, stomach: stomachTotal(b),
    stomach_mineral: FOODS.reduce((t, f) => t + (b.stomach_mineral[f] ?? 0), 0) });
  const digests = {};
  const poolCap = g(inp, "n_pool_cap") * nt * adult;
  const k = capacity(inp, adult);
  for (const [food, mineral] of minerals(inp)) {
    for (const [tag, m, pool] of [["own", mineral, 2.0 * poolCap], ["mineral_free", 0.0, 2.0 * poolCap], ["mineral_free_no_pool", 0.0, 0.0]]) {
      const b = newBody(adult);
      b.reserve = 0.99 * cap; b.fuel = 0.99 * fuelCap * adult; b.brood = 0.2 * cap; b.n_pool = pool;
      b.stomach[food] = k;
      b.stomach_mineral[food] = m * k;
      const f = digest(inp, b, 120.0);
      digests[`${food}.${tag}`] = { after: dumpBody(b), flows: [f.digested, f.assimilated, f.egested, f.digestion_heat] };
    }
  }
  const mixed = newBody(adult);
  mixed.reserve = 0.995 * cap;
  mixed.stomach.carrion = 0.5 * k;
  mixed.stomach_mineral.carrion = nt * 0.5 * k;
  mixed.stomach.litter = 0.5 * k;
  mixed.stomach_mineral.litter = 0.0;
  const fm = digest(inp, mixed, 120.0);
  digests.mixed = { after: dumpBody(mixed), flows: [fm.digested, fm.assimilated, fm.egested, fm.digestion_heat] };
  const pool = newBody(adult);
  pool.reserve = 0.5 * cap; pool.fuel = 0.1 * adult; pool.n_pool = 0.5 * poolCap;
  digest(inp, pool, 600.0);
  digests.pool_pairs_fuel = { after: dumpBody(pool) };
  const decay = newBody(adult);
  decay.reserve = cap; decay.n_pool = 0.5 * poolCap;
  digest(inp, decay, 600.0);
  digests.pool_decays = { after: dumpBody(decay) };
  const bodyMin = g(inp, "body_min"), birthBody = g(inp, "birth_body");
  const gy = newBody(0.5 * (bodyMin + birthBody));
  gy.reserve = 0.8 * reserveOf(inp, gy.body);
  const builtYoung = grow(inp, gy, 60.0);
  const young = 0.5 * (bodyMin + birthBody);
  const gl = newBody(young);
  gl.reserve = 0.6 * reserveOf(inp, young);
  const builtLong = grow(inp, gl, 3600.0);
  const fed = newBody(adult);
  fed.stomach.carrion = 0.99 * capacity(inp, adult);
  const biteRoom = biteWant(inp, fed, 60.0);
  const ga = newBody(0.5 * (birthBody + adult));
  ga.reserve = 0.7 * reserveOf(inp, ga.body);
  ga.brood = 0.4 * reserveOf(inp, ga.body);
  const builtAdult = grow(inp, ga, 60.0);
  const r = newBody(adult);
  r.reserve = 0.1 * cap; r.fuel = 0.05 * adult; r.brood = 0.08 * cap;
  const [paid, fromBody] = respire(inp, r, 0.1 * cap + 0.05 * adult + 0.01 * adult);
  const unitTick = g(inp, "heal_cost") * adult * g(inp, "wound_heal_per_s") * DT;
  return {
    digest_near_full: digests,
    grow_young: [builtYoung, gy.body, gy.reserve],
    grow_adult_brood: [builtAdult, ga.body, ga.reserve, ga.brood],
    grow_young_hour: [builtLong, gl.body, gl.reserve],
    bite_into_full_stomach: biteRoom,
    respire_overdraw: [paid, fromBody, r.body, r.reserve, r.fuel, r.brood],
    heal_low_reserve: healTick(inp, adult, 0.25 * unitTick, 0.5),
    heal_small_wound: healTick(inp, adult, cap - healFloor(inp, cap), 1e-7),
  };
}
