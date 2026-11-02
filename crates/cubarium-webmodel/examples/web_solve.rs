//! **WEB-SOLVE**: solve the food web's rates against real-biology yardsticks
//! (`cubarium_webmodel::solve`, Wrysk 2026-11-02).
//!
//! ```text
//! web_solve spec=FILE params=FILE runs=runs.json out=DIR [web=0] [evals=N] [web_evals=N] [seed=S] [solo=0] [save=DIR] [days=D] [threads=N]
//! web_solve probe spec=FILE params=FILE runs=runs.json [days=D]      time one evaluation of each kind
//! ```
//!
//! - `spec=`: the problem (`crates/cubarium-webmodel/specs/web-solve.toml`).
//! - `params=`: a resolved parameter set (`params.toml`) or a scenario file; read through the
//!   sim's own registry (`fauna::config::load`).
//! - `runs=`: the Food Book's `runs.json`; `budget_inputs` give each lineage's typical day.
//! - `out=`: writes `result.json`, `result.md` and `proposed.toml` (the `set=` lines).
//!
//! Phases: (1) the static yardsticks alone from the base set (fast); (2) with the closed
//! loop's coexistence rows, from phase 1's best (only when the spec's `[web] on`); (3) for
//! every row still unmet, a solo search on that row alone: if even alone no in-range numbers
//! meet it, it points at a rule. Between (2) and (3) a prune puts back every gene the answer
//! does not need, so the table lists only the settings that matter. `DONE` is written last.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::fauna::config;
use cubarium_webmodel::solve::budget::Typical;
use cubarium_webmodel::solve::cma::{self, Settings};
use cubarium_webmodel::solve::problem::{display, Evaluation, Problem, Spec};
use cubarium_webmodel::solve::web;
use serde_json::{json, Value};

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(k).map(str::to_string))
}

fn typical(runs: &Value) -> [Option<Typical>; Founder::COUNT] {
    let mut t = [None; Founder::COUNT];
    for f in Founder::ALL {
        let m = &runs["budget_inputs"][f.name()];
        if let (Some(awake), Some(effort)) = (m["awake_share"].as_f64(), m["motor_effort"].as_f64()) {
            t[f.index()] = Some(Typical { awake, effort });
        }
    }
    t
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A spec path: absolute, else relative to the working directory when it exists there (run
/// from the checkout that holds `runs/`), else to this build's repository.
fn resolve(p: &str) -> PathBuf {
    let p = PathBuf::from(p);
    if p.is_absolute() || p.exists() { p } else { repo().join(p) }
}

struct Setup {
    problem: Problem,
    spec_text: String,
    params_path: PathBuf,
    setup_s: f64,
}

fn setup(args: &[String], want_web: bool) -> Setup {
    let t = Instant::now();
    let spec_path = PathBuf::from(arg(args, "spec=").expect("spec=FILE"));
    let spec_text = std::fs::read_to_string(&spec_path).unwrap_or_else(|e| panic!("{}: {e}", spec_path.display()));
    let mut spec = Spec::parse(&spec_text).unwrap_or_else(|e| panic!("{}: {e}", spec_path.display()));
    if let Some(s) = arg(args, "seed=") {
        spec.solve.seed = s.parse().expect("seed=N");
    }
    if let Some(s) = arg(args, "evals=") {
        spec.solve.evals = s.parse().expect("evals=N");
    }
    if let Some(s) = arg(args, "web_evals=") {
        spec.web.evals = s.parse().expect("web_evals=N");
    }
    if let Some(s) = arg(args, "save=") {
        spec.web.save = s;
    }
    if let Some(s) = arg(args, "days=") {
        spec.web.days = s.parse().expect("days=D");
    }
    let params_path = PathBuf::from(arg(args, "params=").expect("params=FILE"));
    let base: Params = config::load(&params_path, &[]).unwrap_or_else(|e| panic!("{}: {e}", params_path.display()));
    let runs_path = PathBuf::from(arg(args, "runs=").expect("runs=runs.json"));
    let runs: Value = serde_json::from_str(&std::fs::read_to_string(&runs_path).expect("runs.json")).expect("runs.json parses");
    let start = if want_web && spec.web.on {
        let save = resolve(&spec.web.save);
        let s = web::read_start(&base, &save, spec.web.wseed).unwrap_or_else(|e| panic!("{}: {e}", save.display()));
        eprintln!("web start: {} at minute {:.0}, {} bodies, {} clutches", save.display(), s.minute0, s.census.bodies.len(), s.census.clutches.len());
        Some(s)
    } else {
        None
    };
    let problem = Problem::new(&spec, base, typical(&runs), start).unwrap_or_else(|e| panic!("{e}"));
    Setup { problem, spec_text, params_path, setup_s: t.elapsed().as_secs_f64() }
}

fn probe(args: &[String]) {
    let s = setup(args, true);
    let p = &s.problem;
    eprintln!("setup {:.2} s, {} genes", s.setup_s, p.dim());
    let x = p.x_base();
    let t = Instant::now();
    let n = 20;
    for _ in 0..n {
        let _ = p.params_at(&x).expect("base");
    }
    eprintln!("params_at: {:.2} ms (product map: {:?})", t.elapsed().as_secs_f64() * 1e3 / n as f64, p.slow_path);
    let t = Instant::now();
    for _ in 0..n {
        let _ = p.base.clone();
    }
    eprintln!("  clone: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        let mut q = p.base.clone();
        cubarium_voxel_fauna::registry().apply(&mut q.fauna, &[("fauna.predation.heal_cost".to_string(), toml::Value::Float(1.0))]).expect("set");
    }
    eprintln!("  clone + one set: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        p.base.validate().expect("valid");
    }
    eprintln!("  validate: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    let base = p.params_at(&x).expect("base");
    let t = Instant::now();
    for _ in 0..n {
        let _ = p.evaluate(&base, false, None).expect("static");
    }
    eprintln!("static evaluate: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    if p.web.is_some() {
        let t = Instant::now();
        let e = p.evaluate(&base, true, None).expect("web");
        eprintln!("web evaluate ({} days): {:.2} s", p.web_settings.days, t.elapsed().as_secs_f64());
        print_eval(p, &e);
    }
}

fn print_eval(p: &Problem, e: &Evaluation) {
    for r in &e.rows {
        let y = &p.yardsticks[r.yardstick];
        eprintln!("  {:<44} {:<14} {:>10.4} [{}, {}] d={:.3}", y.name, r.species.map_or("world".into(), display), r.value, y.lo, y.hi, r.d);
    }
    eprintln!("  total {:.4}", e.total);
}

/// The registry leaves a solved set changed against the base: (path, old, new).
fn changes(base: &Params, solved: &Params) -> Vec<(String, String, String)> {
    let a: BTreeMap<String, String> = base.dump().expect("dump").into_iter().map(|l| (l.path, l.value)).collect();
    solved
        .dump()
        .expect("dump")
        .into_iter()
        .filter_map(|l| {
            let old = a.get(&l.path)?;
            (old != &l.value).then(|| (l.path, old.clone(), l.value))
        })
        .collect()
}

fn row_json(p: &Problem, e: &Evaluation) -> Vec<Value> {
    e.rows
        .iter()
        .map(|r| {
            let y = &p.yardsticks[r.yardstick];
            json!({
                "yardstick": y.name, "metric": y.metric, "species": r.species.map(|f| f.name()),
                "display": r.species.map_or("world".to_string(), display),
                "food": y.food.map(|f| f.name()), "range": [y.lo, y.hi], "weight": y.weight,
                "value": r.value, "d": r.d, "loss": r.loss, "met": r.d <= p.settings.tolerance,
            })
        })
        .collect()
}

fn key(p: &Problem, r: &cubarium_webmodel::solve::problem::Row) -> (String, String) {
    (p.yardsticks[r.yardstick].name.clone(), r.species.map_or("world".into(), display))
}

fn fmt(x: f64) -> String {
    if !x.is_finite() {
        return "never".into();
    }
    let a = x.abs();
    if a == 0.0 {
        "0".into()
    } else if !(1e-3..1e4).contains(&a) {
        format!("{x:.3e}")
    } else if a >= 100.0 {
        format!("{x:.0}")
    } else if a >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.3}")
    }
}

/// One line of progress for labd's liveness check.
fn status(out: &Path, what: &str) {
    let _ = std::fs::create_dir_all(out);
    let _ = std::fs::write(out.join("status"), format!("{what}\n"));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("probe") {
        probe(&args);
        return;
    }
    let out = PathBuf::from(arg(&args, "out=").expect("out=DIR"));
    let use_web = arg(&args, "web=").as_deref() != Some("0");
    let do_solo = arg(&args, "solo=").as_deref() != Some("0");
    let threads: usize = arg(&args, "threads=").map_or(1, |t| t.parse().expect("threads=N"));
    let s = setup(&args, use_web);
    let p = &s.problem;
    let with_web = p.web.is_some();
    eprintln!("setup {:.1} s; {} genes; {} yardsticks; closed loop {}", s.setup_s, p.dim(), p.yardsticks.len(), if with_web { "on" } else { "off" });
    let x0 = p.x_base();
    let t_all = Instant::now();
    status(&out, "base");
    let base_eval = p.evaluate(&p.base, with_web, None).expect("base evaluates");
    eprintln!("base:");
    print_eval(p, &base_eval);

    // Phase 1: the static rows.
    let t = Instant::now();
    let st = Settings { sigma0: p.settings.sigma0, max_evals: p.settings.evals, seed: p.settings.seed, threads, ..Settings::default() };
    let b1 = cma::minimize(|x| p.loss_at(x, false, None), &x0, st);
    let phase1_s = t.elapsed().as_secs_f64();
    eprintln!("phase 1: loss {:.4} after {} evals ({}), {:.1} s", b1.f, b1.evals, b1.stop, phase1_s);
    status(&out, "phase 1 done");

    // Phase 2: with the closed loop, from phase 1's best.
    let (best, phase2) = if with_web {
        let t = Instant::now();
        let st2 = Settings { sigma0: 0.5 * p.settings.sigma0, max_evals: p.web_settings.evals, seed: p.settings.seed ^ 0xC0E, stall: 15, threads, ..Settings::default() };
        let b2 = cma::minimize(|x| p.loss_at(x, true, None), &b1.x, st2);
        let secs = t.elapsed().as_secs_f64();
        eprintln!("phase 2: loss {:.4} after {} evals ({}), {:.1} s", b2.f, b2.evals, b2.stop, secs);
        status(&out, "phase 2 done");
        (b2.x.clone(), Some((b2, secs)))
    } else {
        (b1.x.clone(), None)
    };
    // Prune: put back every gene the answer does not need, so the table lists only what
    // matters. Each moved gene is reset alone (in parallel); those costing at most 0.2 % of
    // the joint loss are reset together, and while the set costs over 1 % the costliest is
    // moved again.
    let t = Instant::now();
    let joint = p.loss_at(&best, with_web, None);
    let moved: Vec<usize> = (0..best.len()).filter(|&i| best[i] != x0[i]).collect();
    let singles: Vec<Vec<f64>> = moved
        .iter()
        .map(|&i| {
            let mut y = best.clone();
            y[i] = x0[i];
            y
        })
        .collect();
    let single_loss = cma::map_par(&|x: &[f64]| p.loss_at(x, with_web, None), &singles, threads);
    let mut cands: Vec<(usize, f64)> = moved.iter().zip(&single_loss).map(|(&i, &l)| (i, l)).filter(|&(_, l)| l <= joint * 1.002 + 1e-9).collect();
    cands.sort_by(|a, b| a.1.total_cmp(&b.1));
    let reset = |c: &[(usize, f64)]| {
        let mut y = best.clone();
        for &(i, _) in c {
            y[i] = x0[i];
        }
        y
    };
    let mut pruned = reset(&cands);
    while !cands.is_empty() && p.loss_at(&pruned, with_web, None) > joint * 1.01 + 1e-9 {
        cands.pop();
        pruned = reset(&cands);
    }
    let names: Vec<String> = p.genome.genes.iter().filter(|g| !g.frozen).map(|g| g.name.clone()).collect();
    let kept_back: Vec<String> = cands.iter().map(|&(i, _)| names[i].clone()).collect();
    let best = pruned;
    let prune_s = t.elapsed().as_secs_f64();
    eprintln!("prune: {} genes back at their base value, {:.1} s", kept_back.len(), prune_s);
    status(&out, "prune done");
    let solved = p.params_at(&best).expect("the best set validates");
    let final_eval = p.evaluate(&solved, with_web, None).expect("final evaluates");
    eprintln!("solved:");
    print_eval(p, &final_eval);

    // Phase 3: every unmet static row searched alone.
    let tol = p.settings.tolerance;
    let mut solo = Vec::new();
    if do_solo {
        for r in final_eval.rows.iter().filter(|r| r.d > tol && !p.yardsticks[r.yardstick].is_web()) {
            let only = Some((r.yardstick, r.species));
            let st3 = Settings { sigma0: 0.3, max_evals: p.settings.solo_evals, seed: p.settings.seed ^ ((r.yardstick as u64 + 1) << 8), stall: 30, threads, ..Settings::default() };
            let b = cma::minimize(|x| p.loss_at(x, false, only), &best, st3);
            let ps = p.params_at(&b.x).expect("solo set validates");
            let alone = p.evaluate(&ps, false, None).expect("solo evaluates");
            let mine = alone.rows.iter().find(|q| q.yardstick == r.yardstick && q.species == r.species).map_or(f64::NAN, |q| q.d);
            let mine_v = alone.rows.iter().find(|q| q.yardstick == r.yardstick && q.species == r.species).map_or(f64::NAN, |q| q.value);
            // Which other rows its solo optimum breaks (met in the joint answer, unmet alone).
            let broken: Vec<String> = alone
                .rows
                .iter()
                .filter(|q| q.d > tol && final_eval.rows.iter().any(|j| j.yardstick == q.yardstick && j.species == q.species && j.d <= tol))
                .map(|q| {
                    let (a, b) = key(p, q);
                    format!("{a} ({b})")
                })
                .collect();
            let (yn, sp) = key(p, r);
            eprintln!("solo {yn} ({sp}): d {:.3} -> {:.3}{}", r.d, mine, if broken.is_empty() { String::new() } else { format!(", breaks {}", broken.join("; ")) });
            solo.push(json!({
                "yardstick": yn, "species": sp, "joint_d": r.d, "joint_value": r.value,
                "alone_d": mine, "alone_value": mine_v, "meetable_alone": mine <= tol, "breaks": broken,
            }));
        }
    }
    let total_s = t_all.elapsed().as_secs_f64();

    // Outputs.
    std::fs::create_dir_all(&out).expect("out dir");
    let ch = changes(&p.base, &solved);
    let genes: Vec<Value> = p
        .genome_at(&best)
        .genes
        .iter()
        .map(|g| json!({ "name": g.name, "multiplier_or_value": g.value, "range": [g.range.0, g.range.1], "paths": g.paths }))
        .collect();
    let doc = json!({
        "what": "WEB-SOLVE: the food web's rates solved against real-biology yardsticks (crates/cubarium-webmodel/src/solve, examples/web_solve.rs).",
        "params_file": s.params_path.display().to_string(),
        "spec": s.spec_text,
        "seed": p.settings.seed,
        "closed_loop": with_web,
        "tolerance": tol,
        "timing_s": { "setup": s.setup_s, "phase1": phase1_s, "phase2": phase2.as_ref().map(|x| x.1), "prune": prune_s, "all": total_s },
        "pruned_back_to_base": kept_back,
        "phase1": { "loss": b1.f, "evals": b1.evals, "stop": b1.stop },
        "phase2": phase2.as_ref().map(|(b, _)| json!({ "loss": b.f, "evals": b.evals, "stop": b.stop })),
        "base": { "loss": base_eval.total, "rows": row_json(p, &base_eval), "web": base_eval.web.as_ref().map(|w| format!("{w:?}")) },
        "solved": { "loss": final_eval.total, "rows": row_json(p, &final_eval), "web": final_eval.web.as_ref().map(|w| format!("{w:?}")) },
        "genes": genes,
        "changes": ch.iter().map(|(k, a, b)| json!({ "path": k, "old": a, "new": b })).collect::<Vec<_>>(),
        "leftovers_solo": solo,
    });
    std::fs::write(out.join("result.json"), serde_json::to_string_pretty(&doc).unwrap()).expect("result.json");
    let mut toml = String::from("# WEB-SOLVE proposed set: the registry leaves the solve changed, as set= lines a labd fork arm\n# can take. A budget, not behaviour: a sim fork A/B must confirm it. No config default changed.\n");
    toml.push_str(&format!("# params: {}\n# seed {}; loss {:.4} -> {:.4}\nsets = [\n", s.params_path.display(), p.settings.seed, base_eval.total, final_eval.total));
    for (k, _, v) in &ch {
        toml.push_str(&format!("  \"{k}={v}\",\n"));
    }
    toml.push_str("]\n");
    std::fs::write(out.join("proposed.toml"), toml).expect("proposed.toml");

    // result.md: the short table.
    let mut md = String::new();
    md.push_str("# WEB-SOLVE result\n\n");
    md.push_str(&format!("Params `{}`; seed {}; closed loop {}; {:.0} s.\n\n", s.params_path.display(), p.settings.seed, if with_web { "on" } else { "off" }, total_s));
    md.push_str("## Settings changed\n\n| setting | old → new | yardsticks it now meets |\n| --- | --- | --- |\n");
    let met_now: Vec<(String, String)> = final_eval
        .rows
        .iter()
        .filter(|r| r.d <= tol && base_eval.rows.iter().any(|b| b.yardstick == r.yardstick && b.species == r.species && b.d > tol))
        .map(|r| key(p, r))
        .collect();
    for (k, a, b) in &ch {
        let sp = k.split('.').nth(2).unwrap_or("");
        let who = Founder::ALL.iter().find(|f| f.name() == sp).map(|&f| display(f));
        let meets: Vec<String> = met_now.iter().filter(|(_, s)| who.as_deref().is_none_or(|w| w == s)).map(|(y, s)| format!("{y} ({s})")).collect();
        let shown = k.replace("chorister", "[Veilhound]");
        let (a, b) = (a.parse::<f64>().map(fmt).unwrap_or(a.clone()), b.parse::<f64>().map(fmt).unwrap_or(b.clone()));
        md.push_str(&format!("| `{shown}` | {a} → {b} | {} |\n", if meets.is_empty() { "–".into() } else { meets.join("; ") }));
    }
    md.push_str("\n## Every yardstick, before and after\n\n| yardstick | animal | range | before | after | met |\n| --- | --- | --- | --- | --- | --- |\n");
    for r in &final_eval.rows {
        let y = &p.yardsticks[r.yardstick];
        let before = base_eval.rows.iter().find(|b| b.yardstick == r.yardstick && b.species == r.species).map_or("–".into(), |b| fmt(b.value));
        md.push_str(&format!("| {} | {} | {}–{} | {} | {} | {} |\n", y.name, r.species.map_or("world".into(), display), fmt(y.lo), fmt(y.hi), before, fmt(r.value), if r.d <= tol { "yes" } else { "no" }));
    }
    md.push_str("\n## Leftovers (unmet in the joint answer)\n\n");
    for v in &solo {
        md.push_str(&format!(
            "- {} ({}): joint {}, alone {} → {}\n",
            v["yardstick"].as_str().unwrap_or(""),
            v["species"].as_str().unwrap_or(""),
            fmt(v["joint_value"].as_f64().unwrap_or(f64::NAN)),
            fmt(v["alone_value"].as_f64().unwrap_or(f64::NAN)),
            if v["meetable_alone"].as_bool() == Some(true) { format!("meetable alone, conflicts with: {}", v["breaks"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("; ")).unwrap_or_default()) } else { "no in-range numbers meet it: points at a rule".into() }
        ));
    }
    std::fs::write(out.join("result.md"), md).expect("result.md");
    std::fs::write(out.join("DONE"), "done\n").expect("DONE");
    eprintln!("wrote {}/result.{{json,md}} and proposed.toml in {:.1} s", out.display(), total_s);
}
