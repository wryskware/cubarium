// FOOD-BOOK compare: what the runs measured against the budget's maxima, into runs.json.
//
//   node scripts/food-book/compare.mjs DATA_DIR
//
// For each group, species and hour of runs.json: the budget (budget.js on the run's knobs) at
// the hour's measured mean body; the most it could eat of the food mix it actually ate (each
// food's full-stomach digestion rate, weighted by the life.csv intake shares); the measured
// raw intake against that; and the measured intake's assimilable energy against the measured
// upkeep and motor (a measured headroom, the budget's headroom_typical seen in the run).

import { readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const dir = process.argv[2];
const here = dirname(fileURLToPath(import.meta.url));
const { knobMap, resolveInputs, budget } = await import(pathToFileURL(join(here, "budget.js")).href);
const runsPath = join(dir, "runs.json");
const runs = JSON.parse(readFileSync(runsPath, "utf8"));
const budgetJson = JSON.parse(readFileSync(join(dir, "budget.json"), "utf8"));
const knobs = knobMap(JSON.parse(readFileSync(join(dir, "knobs.json"), "utf8")));

const out = {};
for (const [group, data] of Object.entries(runs.groups)) {
  out[group] = {};
  for (const sp of budgetJson.species) {
    const inp = resolveInputs(sp.inputs, knobs);
    const rows = [];
    for (const row of data.species[sp.species].rows) {
      const body = row.mean_body?.mean;
      const intake = row.intake_raw_per_unit_body_h?.mean;
      const upkeep = row.upkeep_per_unit_body_h?.mean;
      const motor = row.motor_per_unit_body_h?.mean;
      if (!(body > 0) || intake == null) { rows.push({ hour: row.hour, note: "no bodies" }); continue; }
      const shares = {};
      let total = 0;
      for (const [k, v] of Object.entries(row)) {
        if (k.startsWith("intake_by_food_raw.") && v) { shares[k.slice(19)] = v.mean; total += v.mean; }
      }
      const b = budget(inp, sp.species, body, "measured_mean_body");
      let maxMix = 0, yieldMix = 0, covered = 0;
      const outside = [];
      for (const [food, q] of Object.entries(shares)) {
        const s = total > 0 ? q / total : 0;
        const f = b.foods[food];
        if (!f) { if (s > 0) outside.push(food); continue; }
        maxMix += s * f.eat_max_raw.per_h / body;
        yieldMix += s * inp[`yield_by_food.${food}`];
        covered += s;
      }
      if (covered > 0 && covered < 1) { maxMix /= covered; yieldMix /= covered; }
      const costs = (upkeep ?? 0) + (motor ?? 0);
      rows.push({
        hour: row.hour,
        mean_body: body,
        food_shares: Object.fromEntries(Object.entries(shares).map(([f, q]) => [f, total > 0 ? q / total : 0])),
        foods_outside_budget_diet: outside,
        measured_raw_intake_per_unit_body_h: intake,
        max_raw_intake_per_unit_body_h_for_this_mix: maxMix || null,
        measured_over_max: maxMix > 0 ? intake / maxMix : null,
        measured_assimilable_per_unit_body_h: intake * yieldMix,
        measured_costs_per_unit_body_h: costs,
        measured_headroom: costs > 0 ? (intake * yieldMix) / costs : null,
        budget_costs_typical_per_unit_body_h: b.costs_typical.per_h / body,
        budget_upkeep_awake_per_unit_body_h: b.upkeep_awake.per_h / body,
      });
    }
    out[group][sp.species] = { display: sp.display, rows };
  }
}
runs.measured_vs_budget = {
  what: "Per group, species and hour: measured raw intake per unit body per hour (vitals.csv intake_organic) against the most the gut digests at a full stomach of the same food mix (life.csv intake shares x budget eat_max_raw at the hour's mean body); measured assimilable intake (raw x mix yield) over measured upkeep + motor.",
  note: "Mean body and mix are hour means, the budget is nonlinear in body (gut throughput), so these ratios are approximate. The food mix is from life.csv, spread over each life's window.",
  groups: out,
};
writeFileSync(runsPath, JSON.stringify(runs, null, 1));
console.log(`added measured_vs_budget to ${runsPath}`);
