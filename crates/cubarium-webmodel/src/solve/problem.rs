//! **The problem as posed**: a spec file (TOML) names the knobs that vary, the yardsticks
//! as ranges on the model's outputs, and the coexistence goal; [`Problem`] turns a point of
//! the unit box into a parameter set and scores it.
//!
//! ```toml
//! [solve]                 # the search: seed, evaluations, first step, growth step, met tolerance
//! [web]                   # the coexistence check (closed loop from a save); on = false skips it
//! free = [...]            # ties set free (the genome's own key), optional
//! [[gene]]                # the knobs: the genome format (crates/cubarium-voxel/src/genome.rs)
//! [[yardstick]]           # name, metric, species, food, range, weight, source
//! ```
//!
//! **Variables.** Each gene is the genome's: a multiplier on the paths it names (ties such as
//! `motor_follows_upkeep` follow), boxed by the registry rows' search intervals unless the
//! gene gives a `range`. The search sees each gene in `[0, 1]` across its box, on a log
//! scale for a multiplier (the genome's own search coordinates, rescaled).
//!
//! **Loss.** A yardstick row (one yardstick on one species) with value `x` and range
//! `[lo, hi]` is `d = max(0, ln(lo/x), ln(x/hi))` outside its range (a ratio off, both
//! sides alike; `lo = 0` bounds only above) and `weight · (d + d²)` in the loss: the linear
//! part is an exact penalty (a row that can be met is met, not left just outside to save a
//! move), the square part pulls hardest on the rows furthest off. A value that is
//! not a positive finite number is `d =` [`D_MAX`]. A row that does not apply (a lineage
//! that does not nurse) is left out. The total is the sum: a penalty method, no hard
//! constraint, so the search always has a gradient of improvement to follow and the
//! leftovers show as rows with `d > 0` at the optimum. A small stay-near-base term,
//! `stay · Σ (ln multiplier)²`, keeps every rate no yardstick needs moved where it is
//! ([`Problem::stay_at`]).

use std::collections::BTreeMap;

use cubarium_voxel::genome::{Genome, SearchFile};
use cubarium_voxel_fauna::{Food, Founder};
use cubarium_voxel_sim::params::Params;

use super::budget::{self, SpeciesBudget, Typical, STATIC_METRICS};
use super::web::{self, WebOutcome, WebStart};

/// The distance charged for a value that is missing where it applies, zero, negative or not
/// finite (a lineage that never grows up, a gut with no ceiling).
pub const D_MAX: f64 = 5.0;
/// The loss of a parameter set the sim's own validation refuses (a cross-field rule).
pub const INVALID_LOSS: f64 = 1e6;
/// How many times a focused row's loss counts ([`Problem::evaluate`]).
pub const FOCUS_WEIGHT: f64 = 100.0;

/// The metrics the closed loop answers, per lineage or for the world (`species = "world"`).
pub const WEB_METRICS: [&str; 5] = ["pop_ratio", "pop_min_ratio", "adult_fullness", "leaf_share", "consumed_share"];

/// One yardstick of the spec.
#[derive(Clone, Debug, PartialEq)]
pub struct Yardstick {
    pub name: String,
    pub metric: String,
    /// The lineages it is read on (empty: the world).
    pub species: Vec<Founder>,
    pub food: Option<Food>,
    pub lo: f64,
    pub hi: f64,
    pub weight: f64,
    pub source: String,
}

impl Yardstick {
    pub fn is_web(&self) -> bool {
        WEB_METRICS.contains(&self.metric.as_str())
    }
}

/// The search's settings from `[solve]`.
#[derive(Clone, Debug, PartialEq)]
pub struct SolveSettings {
    pub seed: u64,
    pub evals: usize,
    pub sigma0: f64,
    pub growth_dt: f64,
    /// A row counts as met when `d` is at most this (0.05: within 5 % of its range).
    pub tolerance: f64,
    /// Evaluations for each leftover's solo search.
    pub solo_evals: usize,
    /// The weight of the stay-near-base term ([`Problem::stay_at`]).
    pub stay: f64,
    /// Lineages a `species = "*"` leaves out.
    pub exclude: Vec<Founder>,
}

/// The coexistence check's settings from `[web]`.
#[derive(Clone, Debug, PartialEq)]
pub struct WebSettings {
    pub on: bool,
    pub save: String,
    pub days: f64,
    pub wseed: u64,
    pub evals: usize,
}

/// The spec, parsed.
#[derive(Clone, Debug)]
pub struct Spec {
    pub solve: SolveSettings,
    pub web: WebSettings,
    /// The `[[gene]]` part, as a genome search file.
    pub genes: String,
    /// A gene's own `stay` weight (its key is stripped from the genome file), by gene name:
    /// a stronger pull to base for a rate set from biology rather than left free.
    pub gene_stay: BTreeMap<String, f64>,
    /// `species = "*"` and lists, unresolved (resolved against a parameter set).
    pub yardsticks: Vec<(Yardstick, Option<Vec<String>>)>,
}

/// A lineage by its code name.
pub fn founder(name: &str) -> Result<Founder, String> {
    Founder::ALL.iter().copied().find(|f| f.name() == name).ok_or_else(|| format!("no lineage `{name}`"))
}

/// A food class by its name.
pub fn food(name: &str) -> Result<Food, String> {
    Food::ALL.iter().copied().find(|f| f.name() == name).ok_or_else(|| format!("no food `{name}`"))
}

/// The display name: the pack predator is the Veilhound (its code id is only an identifier).
pub fn display(f: Founder) -> String {
    match f {
        Founder::Chorister => "Veilhound".to_string(),
        _ => {
            let n = f.name().replace('-', " ");
            let mut c = n.chars();
            c.next().map(|h| h.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

fn num(t: &toml::Table, k: &str, default: f64) -> Result<f64, String> {
    match t.get(k) {
        None => Ok(default),
        Some(v) => v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).ok_or_else(|| format!("`{k}` is a number")),
    }
}

fn text(t: &toml::Table, k: &str) -> Option<String> {
    t.get(k).and_then(|v| v.as_str()).map(str::to_string)
}

impl Spec {
    pub fn parse(src: &str) -> Result<Spec, String> {
        let doc: toml::Table = src.parse().map_err(|e| format!("the spec is not TOML: {e}"))?;
        let empty = toml::Table::new();
        let s = doc.get("solve").and_then(|v| v.as_table()).unwrap_or(&empty);
        let exclude = match s.get("exclude").and_then(|v| v.as_array()) {
            Some(a) => a.iter().map(|x| x.as_str().ok_or("exclude: lineage names").map_err(str::to_string).and_then(founder)).collect::<Result<_, _>>()?,
            None => Vec::new(),
        };
        let solve = SolveSettings {
            seed: num(s, "seed", 1.0)? as u64,
            evals: num(s, "evals", 6000.0)? as usize,
            sigma0: num(s, "sigma0", 0.25)?,
            growth_dt: num(s, "growth_dt", 5.0)?,
            tolerance: num(s, "tolerance", 0.05)?,
            solo_evals: num(s, "solo_evals", 800.0)? as usize,
            stay: num(s, "stay", 0.0)?,
            exclude,
        };
        let w = doc.get("web").and_then(|v| v.as_table()).unwrap_or(&empty);
        let web = WebSettings {
            on: w.get("on").and_then(|v| v.as_bool()).unwrap_or(false),
            save: text(w, "save").unwrap_or_default(),
            days: num(w, "days", 3.0)?,
            wseed: num(w, "wseed", 1.0)? as u64,
            evals: num(w, "evals", 200.0)? as usize,
        };
        let mut g = toml::Table::new();
        for k in ["gene", "free", "retrain"] {
            if let Some(v) = doc.get(k) {
                g.insert(k.into(), v.clone());
            }
        }
        let mut gene_stay = BTreeMap::new();
        if let Some(toml::Value::Array(genes)) = g.get_mut("gene") {
            for gene in genes.iter_mut().filter_map(|v| v.as_table_mut()) {
                if let Some(v) = gene.remove("stay") {
                    let name = text(gene, "name").ok_or("a [[gene]] with `stay` needs a name")?;
                    let w = v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).filter(|w| *w >= 0.0).ok_or_else(|| format!("{name}: stay is a number >= 0"))?;
                    gene_stay.insert(name, w);
                }
            }
        }
        let genes = toml::to_string(&g).map_err(|e| e.to_string())?;
        let mut yardsticks = Vec::new();
        for y in doc.get("yardstick").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]) {
            let t = y.as_table().ok_or("a [[yardstick]] is a table")?;
            let name = text(t, "name").ok_or("a yardstick needs a name")?;
            let metric = text(t, "metric").ok_or_else(|| format!("{name}: needs a metric"))?;
            if !STATIC_METRICS.contains(&metric.as_str()) && !WEB_METRICS.contains(&metric.as_str()) {
                return Err(format!("{name}: unknown metric `{metric}`"));
            }
            let range = t.get("range").and_then(|v| v.as_array()).ok_or_else(|| format!("{name}: needs range = [lo, hi]"))?;
            let r: Vec<f64> = range.iter().map(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64))).collect::<Option<_>>().ok_or_else(|| format!("{name}: range is numbers"))?;
            if r.len() != 2 || !(r[0] >= 0.0 && r[0] <= r[1] && r[1] > 0.0) {
                return Err(format!("{name}: range must be [lo, hi] with 0 <= lo <= hi, hi > 0"));
            }
            let species = match t.get("species") {
                Some(toml::Value::String(s)) if s == "*" => None,
                Some(toml::Value::String(s)) if s == "world" => Some(Vec::new()),
                Some(toml::Value::String(s)) => Some(vec![s.clone()]),
                Some(toml::Value::Array(a)) => Some(a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("{name}: species are names"))).collect::<Result<_, _>>()?),
                None => return Err(format!("{name}: needs species (\"*\", \"world\" or names)")),
                Some(_) => return Err(format!("{name}: species is a name or a list")),
            };
            let food = match text(t, "food") {
                None => None,
                Some(n) => Some(self::food(&n)?),
            };
            yardsticks.push((
                Yardstick { name, metric, species: Vec::new(), food, lo: r[0], hi: r[1], weight: num(t, "weight", 1.0)?, source: text(t, "source").unwrap_or_default() },
                species,
            ));
        }
        Ok(Spec { solve, web, genes, gene_stay, yardsticks })
    }
}

/// `d`, the log distance of `x` outside `[lo, hi]` ([`D_MAX`] for a value that is not a
/// positive finite number).
pub fn distance(x: f64, lo: f64, hi: f64) -> f64 {
    if !(x.is_finite() && x > 0.0) {
        return D_MAX;
    }
    let below = if lo > 0.0 { (lo / x).ln() } else { 0.0 };
    let above = (x / hi).ln();
    below.max(above).max(0.0).min(D_MAX)
}

/// One yardstick read on one lineage (or the world).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub yardstick: usize,
    pub species: Option<Founder>,
    pub value: f64,
    pub d: f64,
    pub loss: f64,
}

/// A parameter set's score.
#[derive(Clone, Debug, Default)]
pub struct Evaluation {
    pub rows: Vec<Row>,
    pub total: f64,
    pub web: Option<WebOutcome>,
    pub budgets: BTreeMap<String, SpeciesBudget>,
    /// The stay-near-base term in `total` ([`Problem::stay_at`]; 0 from [`Problem::evaluate`]).
    pub stay: f64,
}

/// **The problem**: the base set, the genome over it, the yardsticks resolved to lineages,
/// each lineage's typical day, and the save the closed loop starts from.
pub struct Problem {
    pub base: Params,
    pub genome: Genome,
    pub bounds: Vec<(f64, f64)>,
    pub yardsticks: Vec<Yardstick>,
    pub settings: SolveSettings,
    pub web_settings: WebSettings,
    pub typical: [Option<Typical>; Founder::COUNT],
    pub minerals: [f64; Food::COUNT],
    pub web: Option<WebStart>,
    /// The genome as a product map, when every gene is a multiplier on animal leaves: each
    /// leaf is its base value times `Π multiplier^exponent` over the genes that reach it
    /// (directly, by a ratio tie, or inversely). Found by resolving the genome once per gene
    /// ([`Problem::new`]); it replaces the genome's per-call glob resolve (80 ms) with a
    /// handful of sets. `None`: the genome's own path ([`Params::apply_genome`]).
    pub leaves: Option<Vec<Leaf>>,
    /// Why [`Problem::leaves`] is `None`.
    pub slow_path: Option<String>,
    /// Each gene's stay weight ([`Problem::stay_at`]): its own `stay`, else `[solve] stay`.
    pub stay_weights: Vec<f64>,
}

/// One animal leaf the genes reach: its path, base value, and (gene, exponent) pairs.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaf {
    pub path: String,
    pub base: f64,
    pub genes: Vec<(usize, f64)>,
}

/// The genome's edits as (path, number), per part ([flora, animals]).
fn resolved(genome: &Genome, p: &Params) -> Result<[Vec<(String, f64)>; 2], String> {
    let flora = cubarium_voxel::registry::to_value(&p.flora)?;
    let fauna = cubarium_voxel::registry::to_value(&p.fauna)?;
    let edits = genome.resolve(&[(cubarium_voxel_flora::registry(), &flora), (cubarium_voxel_fauna::registry(), &fauna)])?;
    let num = |v: &toml::Value| v.as_float().or_else(|| v.as_integer().map(|i| i as f64));
    let mut out = [Vec::new(), Vec::new()];
    for (k, part) in edits.iter().enumerate().take(2) {
        for (path, v) in part {
            out[k].push((path.clone(), num(v).ok_or_else(|| format!("{path}: not a number"))?));
        }
    }
    Ok(out)
}

/// [`Problem::leaves`] for `genome` over `base`, or why the genome cannot be written so
/// (a gene that is not a multiplier on animal leaves only).
fn product_map(genome: &Genome, base: &Params) -> Result<Result<Vec<Leaf>, String>, String> {
    use cubarium_voxel::genome::Mode;
    if let Some(g) = genome.genes.iter().find(|g| g.mode != Mode::Scale || g.frozen) {
        return Ok(Err(format!("gene `{}` is not a free multiplier", g.name)));
    }
    // The genome writes only the leaves a gene moves off x1, so each gene is probed alone at
    // a multiplier off 1 and its leaves read against the base set's own values.
    let dump: BTreeMap<String, String> = base.dump()?.into_iter().map(|l| (l.path, l.value)).collect();
    let neutral = genome.neutral();
    let mut leaves: Vec<Leaf> = Vec::new();
    for (i, g) in genome.genes.iter().enumerate() {
        let m = if g.range.1 > 1.0 { g.range.1.min(2.0) } else { g.range.0.max(0.5) };
        let mut probe = neutral.clone();
        probe.genes[i].value = m;
        let moved = resolved(&probe, base)?;
        if let Some((path, _)) = moved[0].first() {
            return Ok(Err(format!("gene `{}` moves a plant leaf ({path})", g.name)));
        }
        for (path, v) in &moved[1] {
            let b: f64 = match dump.get(path).and_then(|t| t.parse().ok()) {
                Some(b) => b,
                None => return Ok(Err(format!("gene `{}` writes {path}, which has no number in the dump", g.name))),
            };
            if *v == b {
                continue;
            }
            if !(b > 0.0 && *v > 0.0) {
                return Ok(Err(format!("gene `{}` moves {path} from {b} to {v}: not a ratio", g.name)));
            }
            let e = (v / b).ln() / m.ln();
            match leaves.iter_mut().find(|l| &l.path == path) {
                Some(l) => l.genes.push((i, e)),
                None => leaves.push(Leaf { path: path.clone(), base: b, genes: vec![(i, e)] }),
            }
        }
    }
    Ok(Ok(leaves))
}

impl Problem {
    /// Expand the spec over `base`. `typical` must hold every lineage a static yardstick is
    /// read on. `web` is the save's start when the coexistence check is on.
    pub fn new(spec: &Spec, base: Params, typical: [Option<Typical>; Founder::COUNT], web: Option<WebStart>) -> Result<Problem, String> {
        let file = SearchFile::parse(&spec.genes)?;
        let genome = base.expand_genome(file)?;
        if web.is_some() {
            if let Some(g) = genome.genes.iter().find(|g| g.paths.iter().chain(&g.inverse).any(|p| p.starts_with("flora."))) {
                return Err(format!("gene `{}` moves a plant knob, but the coexistence check builds the plant half once", g.name));
            }
        }
        let bounds = genome.search_bounds();
        let founded: Vec<Founder> = Founder::ALL.iter().copied().filter(|f| base.fauna.founder(*f).founding_count > 0 && !spec.solve.exclude.contains(f)).collect();
        let mut yardsticks = Vec::new();
        for (y, names) in &spec.yardsticks {
            let mut y = y.clone();
            y.species = match names {
                None => founded.clone(),
                Some(v) => v.iter().map(|n| founder(n)).collect::<Result<_, _>>()?,
            };
            if !y.is_web() {
                if y.species.is_empty() {
                    return Err(format!("{}: a static metric is read on lineages, not the world", y.name));
                }
                for f in &y.species {
                    if typical[f.index()].is_none() {
                        return Err(format!("{}: no typical day for {}", y.name, f.name()));
                    }
                }
            }
            yardsticks.push(y);
        }
        let minerals = budget::minerals(&base)?;
        let (leaves, slow_path) = match product_map(&genome, &base)? {
            Ok(l) => (Some(l), None),
            Err(why) => (None, Some(why)),
        };
        for name in spec.gene_stay.keys() {
            if !genome.genes.iter().any(|g| &g.name == name) {
                return Err(format!("stay names gene `{name}`, which the genome does not have"));
            }
        }
        let stay_weights = genome.genes.iter().map(|g| spec.gene_stay.get(&g.name).copied().unwrap_or(spec.solve.stay)).collect();
        Ok(Problem { base, genome, bounds, yardsticks, settings: spec.solve.clone(), web_settings: spec.web.clone(), typical, minerals, web, leaves, slow_path, stay_weights })
    }

    /// The search's dimension.
    pub fn dim(&self) -> usize {
        self.bounds.len()
    }

    /// The unit-box point of the base set (every gene at its decoded-over value).
    pub fn x_base(&self) -> Vec<f64> {
        self.to_unit(&self.genome.to_search())
    }

    pub fn to_unit(&self, s: &[f64]) -> Vec<f64> {
        s.iter().zip(&self.bounds).map(|(v, (lo, hi))| if hi > lo { (v - lo) / (hi - lo) } else { 0.5 }).collect()
    }

    pub fn from_unit(&self, x: &[f64]) -> Vec<f64> {
        x.iter().zip(&self.bounds).map(|(u, (lo, hi))| lo + u.clamp(0.0, 1.0) * (hi - lo)).collect()
    }

    /// The genome at unit point `x`.
    pub fn genome_at(&self, x: &[f64]) -> Genome {
        self.genome.from_search(&self.from_unit(x))
    }

    /// The parameter set at unit point `x`, validated by the sim's own rules.
    pub fn params_at(&self, x: &[f64]) -> Result<Params, String> {
        let g = self.genome_at(x);
        let mut p = self.base.clone();
        match &self.leaves {
            Some(leaves) => {
                let sets: Vec<(String, toml::Value)> = leaves
                    .iter()
                    .map(|l| {
                        let v = l.genes.iter().fold(l.base, |acc, &(i, e)| acc * g.genes[i].value.powf(e));
                        (l.path.clone(), toml::Value::Float(v))
                    })
                    .collect();
                cubarium_voxel_fauna::registry().apply(&mut p.fauna, &sets).map_err(|e| format!("genome: {e}"))?;
                // Only animal leaves moved: the world and the plants are the base's, validated.
                p.fauna.validate()?;
            }
            None => p.apply_genome(&g)?,
        }
        Ok(p)
    }

    /// Every lineage a static yardstick reads, budgeted on `p`.
    pub fn budgets(&self, p: &Params) -> Vec<Option<SpeciesBudget>> {
        let mut out: Vec<Option<SpeciesBudget>> = vec![None; Founder::COUNT];
        for y in self.yardsticks.iter().filter(|y| !y.is_web()) {
            for &f in &y.species {
                if out[f.index()].is_none() {
                    let t = self.typical[f.index()].expect("checked at Problem::new");
                    out[f.index()] = Some(budget::species_budget(p, f, t, &self.minerals, self.settings.growth_dt));
                }
            }
        }
        out
    }

    /// **Score `p`**: every static row, and the closed-loop rows when `with_web` (and a save
    /// is loaded). `focus` names one row (yardstick index, lineage) whose loss counts
    /// [`FOCUS_WEIGHT`] times: a leftover's search with it put first.
    pub fn evaluate(&self, p: &Params, with_web: bool, focus: Option<(usize, Option<Founder>)>) -> Result<Evaluation, String> {
        let budgets = self.budgets(p);
        let outcome = match (&self.web, with_web) {
            (Some(s), true) if self.yardsticks.iter().any(Yardstick::is_web) => Some(web::run(p, s, self.web_settings.days)),
            _ => None,
        };
        let mut e = Evaluation::default();
        for (i, y) in self.yardsticks.iter().enumerate() {
            let targets: Vec<Option<Founder>> = if y.species.is_empty() { vec![None] } else { y.species.iter().map(|&f| Some(f)).collect() };
            for f in targets {
                let value = if y.is_web() {
                    let Some(o) = &outcome else { continue };
                    match (y.metric.as_str(), f) {
                        ("leaf_share", _) => Some(o.leaf_share()),
                        ("consumed_share", _) => Some(o.consumed_share()),
                        ("pop_ratio", Some(f)) => o.pop_ratio(f),
                        ("pop_min_ratio", Some(f)) => (o.n0[f.index()] > 0.0).then(|| o.n_min[f.index()] / o.n0[f.index()]),
                        ("adult_fullness", Some(f)) => (o.n0[f.index()] > 0.0).then(|| o.adult_fullness[f.index()]),
                        (m, None) => return Err(format!("{}: `{m}` is read on lineages", y.name)),
                        (m, _) => return Err(format!("{}: `{m}` is not a closed-loop metric", y.name)),
                    }
                } else {
                    let f = f.expect("static rows are per lineage");
                    budgets[f.index()].as_ref().expect("budgeted above").metric(&y.metric, y.food)?
                };
                let Some(value) = value else { continue };
                let d = distance(value, y.lo, y.hi);
                let loss = y.weight * (d + d * d);
                e.total += if focus == Some((i, f)) { FOCUS_WEIGHT * loss } else { loss };
                e.rows.push(Row { yardstick: i, species: f, value, d, loss });
            }
        }
        e.web = outcome;
        e.budgets = Founder::ALL.iter().zip(budgets).filter_map(|(f, b)| b.map(|b| (f.name().to_string(), b))).collect();
        Ok(e)
    }

    /// The stay-near-base term at unit point `x`: `Σ stay_g · (ln multiplier_g)²` over the
    /// multiplier genes (`stay_g` a gene's own `stay`, else `[solve] stay`). Without it nothing anchors a rate no yardstick reads directly (the
    /// upkeep), and the search would move it as far as any one yardstick likes.
    pub fn stay_at(&self, x: &[f64]) -> f64 {
        use cubarium_voxel::genome::Mode;
        let g = self.genome_at(x);
        g.genes.iter().zip(&self.stay_weights).filter(|(g, _)| g.mode == Mode::Scale && !g.frozen).map(|(g, w)| w * g.value.ln().powi(2)).sum::<f64>()
    }

    /// The evaluation at unit point `x`, its total with the stay term.
    pub fn eval_at(&self, x: &[f64], with_web: bool, focus: Option<(usize, Option<Founder>)>) -> Result<Evaluation, String> {
        let mut e = self.params_at(x).and_then(|p| self.evaluate(&p, with_web, focus))?;
        e.stay = self.stay_at(x);
        e.total += e.stay;
        Ok(e)
    }

    /// The loss at unit point `x` ([`INVALID_LOSS`] for a set the sim refuses).
    pub fn loss_at(&self, x: &[f64], with_web: bool, focus: Option<(usize, Option<Founder>)>) -> f64 {
        match self.eval_at(x, with_web, focus) {
            Ok(e) => e.total,
            Err(_) => INVALID_LOSS,
        }
    }
}
