//! MAP-COMPAT fixture writer (scratch, commit 9187b737): a tiny flat map with water intent
//! (one hose pour), live water (water.bin) and an authored population intent, saved with
//! this commit's `map::save_map`.
use cubarium_voxel::map::{self, MapMeta, WaterIntent};
use cubarium_voxel::{Command, Config};
use cubarium_voxel_flora::{PlantStage, Species};
use cubarium_voxel_sim::found::intent::{self, Mode, PlantEntry, PopulationIntent};

fn main() {
    let out = std::env::args().nth(1).expect("output map dir");
    let config = Config { width: 16, height: 8, depth: 6, voxel_m: 0.25, ..Config::default() };
    let terrain = map::flat_blank(config, Some(1.0)).unwrap();
    let mut meta = MapMeta::new("compat-9187b737", &terrain);
    let mut wi = WaterIntent { prepared: true, ..WaterIntent::default() };
    // The hose: 0.01 m3 poured onto the soil surface cell row (y = 4, first air row).
    wi.authored.add([5, 4, 3], 0.01);
    meta.water_intent = Some(wi);
    let mut wet = terrain.clone();
    let took = wet.apply(Command::AddWater { x: 5, y: 4, z: 3, volume_m3: 0.01 });
    eprintln!("AddWater took {took} m3");
    for _ in 0..3 {
        wet.step();
    }
    let species = Species::ALL[0];
    let pop = PopulationIntent {
        mode: Mode::Authored,
        next_id: 2,
        plants: vec![PlantEntry {
            id: 1,
            species: species.name().into(),
            face: [8, 3, 2],
            stage: PlantStage::Seedling,
            wood_frac: None,
        }],
        ..PopulationIntent::default()
    };
    meta.population_intent = Some(serde_json::to_value(&pop).unwrap());
    meta.population_digest = Some(intent::digest(&pop));
    map::save_map(&out, &terrain, &meta, None, Some(&wet)).unwrap();
    // Read back with this commit's own loader: the fixture is valid where it was written.
    let (m, w) = map::load_map(&out).unwrap();
    let back = map::load_water_why(&out, &m, &w).unwrap();
    assert!(back.is_some(), "this commit accepts its own water.bin");
    eprintln!("wrote {out}: species {}, free water {} m3", species.name(),
        back.unwrap().books().free_m3);
}
