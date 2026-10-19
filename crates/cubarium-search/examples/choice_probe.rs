//! **CHOICE-PROBE** (`design/handoffs/choice-probe-2026-10-15.md`): does one intent choice
//! change a body's judge, and by how much against the noise floor? The mechanics are
//! `cubarium_search::es::voxel::probe`; this is its command line.
//!
//! ```text
//! choice_probe lineage=NAME centre=CLONE.json starts=DIR[,DIR…] out=DIR [kin=KIN.toml]
//!     [threads=14] [forks=25] [warmup_s=60] [spacing_s=60] [horizons_s=10,30,120,300,600]
//!     [long_every=0: every fork reads every horizon] [short_s=120]
//!     [perturb_sigmas=0.01,0.01] [repeat_every=4] [peek_ticks=40]
//!     [water_every=20] [seed=1] [held_only=NAME[,NAME…]: fork only bodies holding these]
//!     [fullness=F: the lineage's stores set to F at each start] [info=1: load and check the
//!     clone and the starts, run nothing] [force_hold_s=S: a forced intent kept S s after
//!     its decision unless released (0: one decision)]
//! ```
//!
//! `lineage` is the code name (`lanternjaw`, `loftstrider`, `chorister` for the Veilhound).
//! `kin` is a kin file: the lineage's `[<lineage>]` shares and `[<lineage>.pg.judge]`,
//! `[<lineage>.pg.teacher]` knobs give the judge and the teacher (the defaults without).
//! Writes `out/forks.jsonl`, `out/status`, `out/summary.json` and `out/DONE`; read with
//! `python3 -I scripts/studies/choice_probe_read.py out`. Every number here is a probe
//! argument, not a world knob.

use std::path::PathBuf;

use cubarium_search::es::voxel::kin::KinConfig;
use cubarium_search::es::voxel::kin::matched::SimStart;
use cubarium_search::es::voxel::probe::run::{StartDir, run};
use cubarium_search::es::voxel::probe::{ProbeKnobs, ProbeLineage};
use cubarium_search::es::voxel::two_layer::TwoLayerPolicyFile;

fn arg<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let need = |k: &str| arg(&args, k).unwrap_or_else(|| panic!("{k}= is required"));
    let founder = cubarium_search::es::voxel::parse_founder(need("lineage")).expect("lineage");
    let centre = PathBuf::from(need("centre"));
    let out = PathBuf::from(need("out"));
    let starts: Vec<StartDir> = need("starts")
        .split(',')
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(index, d)| StartDir { index, dir: PathBuf::from(d) })
        .collect();
    let d = ProbeKnobs::default();
    let num = |k: &str, v: f64| arg(&args, k).map_or(v, |s| s.parse().unwrap_or_else(|e| panic!("{k}: {e}")));
    let knobs = ProbeKnobs {
        horizons_s: arg(&args, "horizons_s")
            .map_or(d.horizons_s.clone(), |s| s.split(',').map(|x| x.parse().expect("horizons_s")).collect()),
        long_every: num("long_every", d.long_every as f64) as usize,
        short_s: num("short_s", d.short_s),
        warmup_s: num("warmup_s", d.warmup_s),
        spacing_s: num("spacing_s", d.spacing_s),
        forks: num("forks", d.forks as f64) as usize,
        perturb_sigmas: arg(&args, "perturb_sigmas")
            .map_or(d.perturb_sigmas.clone(), |s| s.split(',').filter(|x| !x.is_empty()).map(|x| x.parse().expect("perturb_sigmas")).collect()),
        repeat_every: num("repeat_every", d.repeat_every as f64) as usize,
        peek_ticks: num("peek_ticks", d.peek_ticks as f64) as u64,
        water_every: num("water_every", f64::from(d.water_every)) as u32,
        seed: num("seed", d.seed as f64) as u64,
        held_only: arg(&args, "held_only")
            .map_or(Vec::new(), |s| s.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect()),
        fullness: arg(&args, "fullness").map(|s| s.parse().unwrap_or_else(|e| panic!("fullness: {e}"))),
        force_hold_s: arg(&args, "force_hold_s").map_or(d.force_hold_s, |s| s.parse().unwrap_or_else(|e| panic!("force_hold_s: {e}"))),
    };
    // An unknown intent name, a fullness outside 0..=1 or a negative or non-finite
    // force_hold_s refuses at startup, by name.
    if let Err(e) = knobs.resolve(founder) {
        eprintln!("# {e}");
        std::process::exit(2);
    }
    let threads = num("threads", 14.0) as usize;
    let kin = KinConfig::from_flag(arg(&args, "kin").map(std::path::Path::new)).expect("kin file");
    cubarium_voxel::world::set_thread_override(1);

    // The clone: if it does not load on this build the probe refuses by name (the rules have
    // no top to force).
    let file = TwoLayerPolicyFile::load(&centre).expect("a two-layer clone");
    assert_eq!(cubarium_search::es::voxel::parse_founder(&file.founder).expect("founder"), founder, "the clone's lineage");
    let net = file.net().unwrap_or_else(|e| panic!("the clone does not load on this build: {e}"));
    let lineage = ProbeLineage::new(founder, net, *kin.of(founder));
    eprintln!(
        "# {}: clone {} ({} parameters), {} starts, knobs {:?}, judge {:?}, teacher {:?}, shares {:?}",
        founder.name(),
        centre.display(),
        file.theta.len(),
        starts.len(),
        knobs,
        lineage.kin.pg.judge,
        lineage.kin.pg.teacher,
        lineage.kin.shares
    );
    if arg(&args, "info").is_some() {
        for s in &starts {
            let start = SimStart::read(&s.dir, &[founder]).expect("a start");
            let sim = cubarium_search::es::voxel::probe::run::open_start(&start, s.index, &lineage, &knobs).expect("opens");
            let n = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(founder)).count();
            eprintln!("# start {} {}: {n} bodies, tick {}", s.index, s.dir.display(), sim.fauna().tick());
        }
        return;
    }
    let summary = run(&lineage, &starts, &knobs, threads, &out).expect("the probe");
    eprintln!("# {}", serde_json::to_string(&summary).expect("summary"));
}
