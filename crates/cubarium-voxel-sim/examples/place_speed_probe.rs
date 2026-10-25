//! 512² Map Editor `Populate` (`Population::Automatic`) and `Fill around` (`Population::Around`)
//! timing and byte-identity probe for PLACE-SPEED.
//!
//! Usage:
//!   CUBARIUM_FOUNDING_PROFILE=1 cargo run --release -p cubarium-voxel-sim --example place_speed_probe -- <out-dir>

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::found::intent::{
    self, AnimalAt, AnimalEntry, AnimalStage, Mode, PopulationIntent, Source,
};
use cubarium_voxel_sim::found::{self, LayerConfig, Population, TerrainFounding, WaterInputs};
use cubarium_voxel_sim::params::{Layers, Params};
use serde_json::json;

fn spans_json() -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (name, calls, secs) in cubarium_voxel::profile::founding::report() {
        map.insert(
            name.to_string(),
            json!({
                "calls": calls,
                "seconds": secs,
            }),
        );
    }
    serde_json::Value::Object(map)
}

fn write_case(
    dir: & std::path::Path,
    world: &World,
    flora: &cubarium_voxel_flora::Flora,
    fauna: &cubarium_voxel_fauna::Fauna,
    intent: &PopulationIntent,
) {
    std::fs::create_dir_all(dir).expect("create case dir");
    std::fs::write(dir.join("world.bin"), world.save()).expect("write world.bin");
    std::fs::write(
        dir.join("flora.bin"),
        cubarium_voxel_flora::snapshot::encode(flora),
    )
    .expect("write flora.bin");
    std::fs::write(dir.join("fauna.bin"), fauna.save()).expect("write fauna.bin");
    let intent_bytes = serde_json::to_vec_pretty(intent).expect("serialize intent");
    std::fs::write(dir.join("intent.json"), intent_bytes).expect("write intent.json");
    std::fs::write(dir.join("intent_digest.txt"), intent::digest(intent))
        .expect("write intent_digest.txt");
}

fn stamp_intent(
    intent: &mut PopulationIntent,
    counts: [usize; Founder::COUNT],
    placement_seed: u64,
    tick: u64,
) {
    intent.counts = Some(
        Founder::ALL
            .iter()
            .filter(|l| counts[l.index()] > 0)
            .map(|l| (l.name().to_string(), counts[l.index()]))
            .collect::<BTreeMap<_, _>>(),
    );
    intent.source = Some(Source {
        placement_seed,
        terrain_digest: None,
        water_digest: None,
        tick,
    });
}

fn main() {
    let out_dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: place_speed_probe <out-dir>"),
    );
    std::fs::create_dir_all(&out_dir).expect("create out_dir");

    let threads = cubarium_voxel::default_threads();
    ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(threads).build());

    let toml_text = std::fs::read_to_string("config/desktop/terrarium.toml")
        .expect("read config/desktop/terrarium.toml");
    let doc: toml::Table = toml_text.parse().expect("parse terrarium.toml");
    let params = Params::resolve(&Layers {
        file: Some(doc),
        ..Layers::default()
    })
    .expect("resolve terrarium params");
    let voxel_m = params.world.voxel_m;
    let layers = LayerConfig::new(&params, voxel_m);
    let counts = params.fauna.founder_counts();

    let t_prep = Instant::now();
    let (mut world, _report) = World::dry(params.world.clone());
    let prepared =
        found::prepare_water(&mut world, &WaterInputs::default(), &()).expect("prepare_water");
    let prep_s = t_prep.elapsed().as_secs_f64();

    // 1. Editor Populate (Population::Automatic) on 512² settled map.
    cubarium_voxel::profile::founding::reset();
    let t_pop = Instant::now();
    let pop_res = found::place_life(
        &world,
        &prepared,
        &Population::Automatic,
        &layers,
        counts,
        3,
        &(),
    );
    let pop_place_s = t_pop.elapsed().as_secs_f64();
    let pop_spans = spans_json();
    let f_pop = match pop_res {
        TerrainFounding::Founded(f) => f,
        other => panic!("expected Populate to succeed on seed 1, got {:?}", other.err()),
    };
    let t_freeze_pop = Instant::now();
    let mut next_id = 1u64;
    let mut frozen_pop = intent::freeze(&f_pop.world, &f_pop.flora, &f_pop.fauna, &mut next_id);
    stamp_intent(
        &mut frozen_pop.intent,
        counts,
        f_pop.placement_seed,
        world.tick(),
    );
    let pop_freeze_s = t_freeze_pop.elapsed().as_secs_f64();
    write_case(
        &out_dir.join("populate"),
        &f_pop.world,
        &f_pop.flora,
        &f_pop.fauna,
        &frozen_pop.intent,
    );

    // Choose the first frondgrazer's site from Populate so our hand-placed animal stands on
    // a valid dry support face in a food-bearing component.
    let hand_site = f_pop
        .fauna
        .view()
        .animals
        .iter()
        .find(|a| a.founder == Some(Founder::Browser))
        .expect("at least one frondgrazer placed")
        .site;

    // 2. Editor Fill around (Population::Around with one hand-placed frondgrazer).
    let fixed_ok = PopulationIntent {
        version: intent::VERSION,
        mode: Mode::Authored,
        next_id: 2,
        animals: vec![AnimalEntry {
            id: 1,
            lineage: "frondgrazer".into(),
            stage: AnimalStage::Adult,
            at: AnimalAt::Face([hand_site.x, hand_site.y, hand_site.z]),
            heading_rad: 0.0,
            fullness: None,
            pack: None,
        }],
        ..PopulationIntent::default()
    };
    cubarium_voxel::profile::founding::reset();
    let t_fill = Instant::now();
    let fill_res = found::place_life(
        &world,
        &prepared,
        &Population::Around(Box::new(fixed_ok.clone())),
        &layers,
        counts,
        3,
        &(),
    );
    let fill_place_s = t_fill.elapsed().as_secs_f64();
    let fill_spans = spans_json();
    let f_fill = match fill_res {
        TerrainFounding::Founded(f) => f,
        other => panic!(
            "expected Fill around (frondgrazer) to succeed on seed 1, got {:?}",
            other.err()
        ),
    };
    let t_freeze_fill = Instant::now();
    let mut next_id_fill = fixed_ok.next_id;
    let mut frozen_fill = intent::freeze_around(
        &f_fill.world,
        &f_fill.flora,
        &f_fill.fauna,
        &fixed_ok,
        &f_fill.placed.ids,
        &mut next_id_fill,
    );
    stamp_intent(
        &mut frozen_fill.intent,
        counts,
        f_fill.placement_seed,
        world.tick(),
    );
    let fill_freeze_s = t_freeze_fill.elapsed().as_secs_f64();
    write_case(
        &out_dir.join("fill_around"),
        &f_fill.world,
        &f_fill.flora,
        &f_fill.fauna,
        &frozen_fill.intent,
    );

    // 3. Editor Fill around refused across 3 tries + food_capacity_refusal (with one
    // hand-placed adult lanternjaw, matching map-editor-3-real-2-2026-10-24/shots.log).
    let fixed_refused = PopulationIntent {
        version: intent::VERSION,
        mode: Mode::Authored,
        next_id: 2,
        animals: vec![AnimalEntry {
            id: 1,
            lineage: "lanternjaw".into(),
            stage: AnimalStage::Adult,
            at: AnimalAt::Face([hand_site.x, hand_site.y, hand_site.z]),
            heading_rad: 0.0,
            fullness: None,
            pack: None,
        }],
        ..PopulationIntent::default()
    };
    cubarium_voxel::profile::founding::reset();
    let t_refused = Instant::now();
    let refused_res = found::place_life(
        &world,
        &prepared,
        &Population::Around(Box::new(fixed_refused)),
        &layers,
        counts,
        3,
        &(),
    );
    let refused_total_s = t_refused.elapsed().as_secs_f64();
    let refused_spans = spans_json();
    let refused_reasons = match refused_res {
        TerrainFounding::Refused(why) => why,
        _ => panic!("expected 3-try refusal for hand-placed adult lanternjaw at founding"),
    };
    std::fs::write(
        out_dir.join("refused_reasons.json"),
        serde_json::to_vec_pretty(&refused_reasons).expect("serialize refused_reasons"),
    )
    .expect("write refused_reasons.json");

    let summary = json!({
        "threads": threads,
        "world": {
            "width": world.config().width,
            "height": world.config().height,
            "depth": world.config().depth,
            "seed": world.config().seed,
            "prepare_s": prep_s,
        },
        "populate": {
            "place_and_accept_s": pop_place_s,
            "freeze_s": pop_freeze_s,
            "total_s": pop_place_s + pop_freeze_s,
            "intent_digest": intent::digest(&frozen_pop.intent),
            "spans": pop_spans,
        },
        "fill_around": {
            "hand_site": [hand_site.x, hand_site.y, hand_site.z],
            "place_and_accept_s": fill_place_s,
            "freeze_s": fill_freeze_s,
            "total_s": fill_place_s + fill_freeze_s,
            "intent_digest": intent::digest(&frozen_fill.intent),
            "spans": fill_spans,
        },
        "fill_around_3tries_refused": {
            "total_s": refused_total_s,
            "refused_reasons": refused_reasons,
            "spans": refused_spans,
        },
    });
    std::fs::write(
        out_dir.join("timings.json"),
        serde_json::to_vec_pretty(&summary).expect("serialize timings"),
    )
    .expect("write timings.json");
    println!(
        "place_speed_probe complete: populate={:.3}s fill_around={:.3}s fill_3tries={:.3}s",
        pop_place_s + pop_freeze_s,
        fill_place_s + fill_freeze_s,
        refused_total_s
    );
}
