// FOOD-BOOK check: budget.js against the Rust example's budget.json.
//
//   node scripts/food-book/check.mjs DATA_DIR
//
// For every species, reads its inputs from knobs.json by path (as the page will), runs
// speciesBudget, and requires every number in the result to match budget.json within 1e-9
// relative, every string, boolean and null exactly, and the same keys at every level.
// Exits 1 on any mismatch.

import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const dir = process.argv[2];
if (!dir) {
  console.error("usage: node check.mjs DATA_DIR");
  process.exit(2);
}
const here = dirname(fileURLToPath(import.meta.url));
const { knobMap, resolveInputs, speciesBudget, probes } = await import(pathToFileURL(join(here, "budget.js")).href);
const budgetJson = JSON.parse(readFileSync(join(dir, "budget.json"), "utf8"));
const knobs = knobMap(JSON.parse(readFileSync(join(dir, "knobs.json"), "utf8")));

const TOL = 1e-9;
let numbers = 0, maxRel = 0, worst = "";
const bad = [];

function cmp(a, b, path) {
  if (typeof a === "number" && typeof b === "number") {
    numbers++;
    if (a === b) return;
    const rel = Math.abs(a - b) / Math.max(Math.abs(a), Math.abs(b));
    if (rel > maxRel) { maxRel = rel; worst = path; }
    if (!(rel <= TOL)) bad.push(`${path}: rust ${a} js ${b} (rel ${rel.toExponential(2)})`);
    return;
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) { bad.push(`${path}: length ${a.length} vs ${b.length}`); return; }
    a.forEach((x, i) => cmp(x, b[i], `${path}[${i}]`));
    return;
  }
  if (a && b && typeof a === "object" && typeof b === "object") {
    const ka = Object.keys(a).sort(), kb = Object.keys(b).sort();
    const missing = ka.filter((k) => !(k in b)), extra = kb.filter((k) => !(k in a));
    if (missing.length || extra.length) bad.push(`${path}: keys only in rust ${missing} / only in js ${extra}`);
    for (const k of ka) if (k in b) cmp(a[k], b[k], `${path}.${k}`);
    return;
  }
  if (a !== b) bad.push(`${path}: rust ${JSON.stringify(a)} js ${JSON.stringify(b)}`);
}

let inputsChecked = 0;
for (const sp of budgetJson.species) {
  const inp = resolveInputs(sp.inputs, knobs);
  for (const [k, v] of Object.entries(sp.inputs)) {
    inputsChecked++;
    if (v.path != null && knobs[v.path] !== v.value) bad.push(`${sp.species} input ${k}: knobs.json ${knobs[v.path]} != budget.json ${v.value}`);
  }
  const js = { ...speciesBudget(inp, sp.species, sp.display), probes: probes(inp) };
  const { inputs, ...rust } = sp;
  cmp(rust, js, sp.species);
}
console.log(`species ${budgetJson.species.length}, inputs read by path ${inputsChecked}, numbers compared ${numbers}, max relative difference ${maxRel.toExponential(3)}${worst ? ` at ${worst}` : ""}, mismatches ${bad.length}`);
for (const b of bad.slice(0, 40)) console.log("  " + b);
process.exit(bad.length ? 1 : 0);
