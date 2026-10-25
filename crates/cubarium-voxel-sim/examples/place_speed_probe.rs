//! Headless editor Populate / Fill around parity and phase timings on 512² terrain.
//! Run through labd, with CUBARIUM_FOUNDING_PROFILE=1, under run-study.py.
//! Usage: place_speed_probe OUT [CONFIG] [THREADS]
use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::{
    found::{
        self, LayerConfig, Population, TerrainFounding, WaterInputs,
        intent::{self, AnimalAt, AnimalEntry, AnimalStage, Mode, PopulationIntent, Source},
    },
    habitat::FoundingWatch,
    params::{Layers, Params},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

#[derive(Default)]
struct Watch(RefCell<WatchState>);
#[derive(Default)]
struct WatchState {
    started: Option<Instant>,
    accepting: Option<Instant>,
    rows: Vec<Value>,
}
impl FoundingWatch for Watch {
    fn attempt(&self, k: usize, _: usize, seed: u64) {
        let mut s = self.0.borrow_mut();
        s.started = Some(Instant::now());
        s.rows.push(json!({"attempt": k, "placement_seed": seed}));
    }
    fn accepting(&self) {
        let mut s = self.0.borrow_mut();
        let now = Instant::now();
        let elapsed = s.started.unwrap().elapsed().as_secs_f64();
        s.rows.last_mut().unwrap()["place_s"] = json!(elapsed);
        s.accepting = Some(now);
    }
    fn judged(&self) {
        let mut s = self.0.borrow_mut();
        if let Some(started) = s.accepting.take() {
            s.rows.last_mut().unwrap()["accept_s"] = json!(started.elapsed().as_secs_f64());
        }
    }
}
// Compressed artifacts keep this disposable comparison small. Comparison decompresses
// and checks every byte; gzip's timestamp is suppressed for reproducibility as well.
fn gzip(path: &Path, bytes: &[u8]) {
    let output = std::fs::File::create(path).unwrap();
    let mut child = Command::new("gzip")
        .args(["-n", "-1", "-c"])
        .stdin(Stdio::piped())
        .stdout(output)
        .spawn()
        .expect("gzip installed");
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    assert!(child.wait().unwrap().success());
}
fn write_case(dir: &Path, f: &found::FoundedTerrain, intent: &PopulationIntent) {
    std::fs::create_dir_all(dir).unwrap();
    gzip(&dir.join("world.bin.gz"), &f.world.save());
    gzip(
        &dir.join("flora.bin.gz"),
        &cubarium_voxel_flora::snapshot::encode(&f.flora),
    );
    gzip(&dir.join("fauna.bin.gz"), &f.fauna.save());
    std::fs::write(
        dir.join("intent.json"),
        serde_json::to_vec_pretty(intent).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("verdict.txt"),
        format!("{:?}\n{:?}\n", f.seeded.acceptance, f.seeded.fill_verdict),
    )
    .unwrap();
}
fn stamp(intent: &mut PopulationIntent, counts: [usize; Founder::COUNT], seed: u64, tick: u64) {
    intent.counts = Some(
        Founder::ALL
            .iter()
            .filter(|l| counts[l.index()] > 0)
            .map(|l| (l.name().to_string(), counts[l.index()]))
            .collect::<BTreeMap<_, _>>(),
    );
    intent.source = Some(Source {
        placement_seed: seed,
        terrain_digest: None,
        water_digest: None,
        tick,
    });
}
fn founded(result: TerrainFounding) -> Box<found::FoundedTerrain> {
    match result {
        TerrainFounding::Founded(f) => f,
        TerrainFounding::Refused(why) => panic!("fixture refused: {why:?}"),
        TerrainFounding::Rejected(why) => panic!("fixture rejected: {why:?}"),
        TerrainFounding::Cancelled => panic!("fixture cancelled"),
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let out = Path::new(
        args.get(1)
            .expect("usage: place_speed_probe OUT [CONFIG] [THREADS]"),
    );
    let config = args
        .get(2)
        .map(String::as_str)
        .unwrap_or("config/desktop/terrarium-wide.toml");
    let threads: usize = args.get(3).map(|s| s.parse().unwrap()).unwrap_or(8);
    // default_threads and the compute pool must agree and fit the assigned L3 group.
    // The job also sets CUBARIUM_THREADS before this process starts.
    assert_eq!(cubarium_voxel::default_threads(), threads);
    ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(threads).build());
    std::fs::create_dir_all(out).unwrap();
    let doc = std::fs::read_to_string(config)
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    let mut params = Params::resolve(&Layers {
        file: Some(doc),
        ..Layers::default()
    })
    .unwrap();
    params.world.width = 512;
    params.world.height = 128;
    params.world.depth = 512;
    params.world.seed = 1;
    let layers = LayerConfig::new(&params, params.world.voxel_m);
    let counts = params.fauna.founder_counts();
    let start = Instant::now();
    let mut world = World::dry(params.world.clone()).expect("dry terrain");
    let prepared =
        found::prepare_water(&mut world, &WaterInputs::default(), &()).expect("prepare water");
    let prepare_s = start.elapsed().as_secs_f64();
    let mut summary = json!({"threads": threads, "world": {"width":512,"height":128,"depth":512,"seed":1,"prepare_s":prepare_s}});

    let trace = cubarium_voxel::profile::founding::span("editor_populate");
    let watch = Watch::default();
    let start = Instant::now();
    let f = founded(found::place_life_judged(
        &world,
        &prepared,
        &Population::Automatic,
        &layers,
        counts,
        3,
        &watch,
        |s| s.acceptance.accepted,
    ));
    let place_s = start.elapsed().as_secs_f64();
    drop(trace);
    let start = Instant::now();
    let mut next = 1;
    let mut frozen = intent::freeze(&f.world, &f.flora, &f.fauna, &mut next);
    stamp(&mut frozen.intent, counts, f.placement_seed, world.tick());
    let freeze_s = start.elapsed().as_secs_f64();
    write_case(&out.join("populate"), &f, &frozen.intent);
    summary["populate"] = json!({"place_and_accept_s": place_s, "freeze_s": freeze_s,
        "attempts": watch.0.borrow().rows});
    let hand = f
        .fauna
        .view()
        .animals
        .iter()
        .find(|a| a.founder == Some(Founder::Browser))
        .expect("fixture has a frondgrazer support face")
        .site;
    drop(frozen);
    drop(f);

    let fixed = PopulationIntent {
        version: intent::VERSION,
        mode: Mode::Authored,
        next_id: 2,
        animals: vec![AnimalEntry {
            id: 1,
            lineage: "lanternjaw".into(),
            stage: AnimalStage::Adult,
            at: AnimalAt::Face([hand.x, hand.y, hand.z]),
            heading_rad: 0.0,
            fullness: None,
            pack: None,
        }],
        ..PopulationIntent::default()
    };
    std::fs::write(
        out.join("hand.json"),
        serde_json::to_vec_pretty(&fixed).unwrap(),
    )
    .unwrap();
    let trace = cubarium_voxel::profile::founding::span("editor_fill_around");
    let watch = Watch::default();
    let start = Instant::now();
    // Same choice as map_life::populate: Fill judges automatic bodies while retaining
    // authored-body expectations in the frozen result.
    let f = founded(found::place_life_judged(
        &world,
        &prepared,
        &Population::Around(Box::new(fixed.clone())),
        &layers,
        counts,
        3,
        &watch,
        |s| s.fill_acceptance().accepted,
    ));
    assert!(
        f.placed.refused.is_empty(),
        "hand-placed animal must be installed"
    );
    assert!(
        f.placed.ids.contains_key(&1),
        "authored ID survives Fill around"
    );
    let place_s = start.elapsed().as_secs_f64();
    drop(trace);
    let start = Instant::now();
    let mut next = fixed.next_id;
    let mut frozen = intent::freeze_around(
        &f.world,
        &f.flora,
        &f.fauna,
        &fixed,
        &f.placed.ids,
        &mut next,
    );
    stamp(&mut frozen.intent, counts, f.placement_seed, world.tick());
    let freeze_s = start.elapsed().as_secs_f64();
    write_case(&out.join("fill_around"), &f, &frozen.intent);
    summary["fill_around"] = json!({"place_and_accept_s": place_s, "freeze_s":freeze_s,
        "attempts":watch.0.borrow().rows});
    drop(frozen);
    drop(f);

    // Exercise all three attempts deliberately, without relying on tuned acceptance
    // thresholds to happen to reject this fixture. Ordinary editor cases above use
    // their real verdicts. Persist refusal text for parity as well.
    let trace = cubarium_voxel::profile::founding::span("editor_forced_three_attempts");
    let watch = Watch::default();
    let start = Instant::now();
    let result = found::place_life_judged(
        &world,
        &prepared,
        &Population::Around(Box::new(fixed)),
        &layers,
        counts,
        3,
        &watch,
        |_| false,
    );
    let total_s = start.elapsed().as_secs_f64();
    drop(trace);
    let why = match result {
        TerrainFounding::Refused(why) => why,
        _ => panic!("forced refusal must refuse"),
    };
    assert_eq!(watch.0.borrow().rows.len(), 3);
    summary["forced_three_attempts"] = json!({"total_s":total_s,
        "attempts":watch.0.borrow().rows});
    std::fs::write(
        out.join("refused.json"),
        serde_json::to_vec_pretty(&why).unwrap(),
    )
    .unwrap();
    std::fs::write(
        out.join("timings.json"),
        serde_json::to_vec_pretty(&summary).unwrap(),
    )
    .unwrap();
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let allowed = status
        .lines()
        .find(|s| s.starts_with("Cpus_allowed_list:"))
        .unwrap();
    let mut affinities = Vec::new();
    for task in std::fs::read_dir("/proc/self/task").unwrap() {
        let status = std::fs::read_to_string(task.unwrap().path().join("status")).unwrap();
        let mask = status
            .lines()
            .find(|s| s.starts_with("Cpus_allowed_list:"))
            .unwrap();
        assert_eq!(
            mask, allowed,
            "every worker must inherit the study's L3 mask"
        );
        affinities.push(mask.to_string());
    }
    std::fs::write(
        out.join("thread-affinity.json"),
        serde_json::to_vec_pretty(&affinities).unwrap(),
    )
    .unwrap();
    println!("{}", serde_json::to_string(&summary).unwrap());
}
