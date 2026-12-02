use ciborium::Value;
use cubarium_voxel::{Config, World, statecodec};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, Species, snapshot};
use cubarium_voxel_sim::{params::{Layers, Params}, saved};

const OLD_RATE: &str = "transpiration_m3_per_s";
const GROUND_RATE: &str = "transpiration_m_per_s";

#[test]
fn retired_foliage_rates_in_all_toml_species_tables_load_at_current_defaults() {
    let mut file = String::new();
    for (i, species) in Species::ALL.into_iter().enumerate() {
        file.push_str(&format!("[flora.{}]\n{OLD_RATE} = {}.0\n", species.name(), i + 1));
    }
    let params = Params::resolve(&Layers {
        file: Some(file.parse().unwrap()),
        ..Layers::default()
    }).expect("old TOML resolves");
    let defaults = FloraConfig::default();
    for species in Species::ALL {
        assert_eq!(
            params.flora.species(species).transpiration_m_per_s,
            defaults.species(species).transpiration_m_per_s,
            "{} keeps its current default depth rate", species.name()
        );
    }

    // An explicitly authored new rate wins even if the same table also names the old key.
    file = file.replace("[flora.springturf]\n", &format!("[flora.springturf]\n{GROUND_RATE} = 0.125\n"));
    let params = Params::resolve(&Layers {
        file: Some(file.parse().unwrap()),
        ..Layers::default()
    }).expect("mixed-era TOML resolves");
    assert_eq!(params.flora.springturf.transpiration_m_per_s, 0.125);
}

fn field<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    value.as_map_mut().unwrap().iter_mut()
        .find(|(k, _)| k.as_text() == Some(key))
        .map(|(_, v)| v)
        .unwrap_or_else(|| panic!("fixture field {key} is absent"))
}

#[test]
fn a_saved_flora_document_with_only_old_foliage_rates_loads_at_current_defaults() {
    let voxel_m = 0.5;
    let world = World::empty(Config { width: 3, depth: 2, height: 6, voxel_m, seed: 703, ..Config::default() });
    let mut cfg = FloraConfig::default().rescaled_to(voxel_m);
    cfg.latticevine.transpiration_m3_per_s = 0.125;
    let flora = Flora::new(cfg);
    let bytes = snapshot::encode(&flora);
    let (mut envelope, tail): (Value, &[u8]) = statecodec::decode_prefix(&bytes).unwrap();
    assert!(tail.is_empty());
    let doc = field(&mut envelope, "config");
    let mut legacy: Value = ciborium::from_reader(doc.as_bytes().unwrap().as_slice()).unwrap();
    for (i, species) in Species::ALL.into_iter().enumerate() {
        let knobs = field(&mut legacy, species.name()).as_map_mut().unwrap();
        let (key, value) = knobs.iter_mut().find(|(k, _)| k.as_text() == Some(GROUND_RATE)).unwrap();
        *key = Value::Text(OLD_RATE.into());
        *value = Value::Float((i + 1) as f64);
    }
    let mut legacy_bytes = Vec::new();
    ciborium::into_writer(&legacy, &mut legacy_bytes).unwrap();
    *doc = Value::Bytes(legacy_bytes);
    let fauna = Fauna::new(FaunaConfig::default());
    let (_, loaded, _) = saved::decode(&world.save(), &statecodec::encode(&envelope), &fauna.save(), &[])
        .expect("full-world load accepts the old flora document");
    let defaults = FloraConfig::default().rescaled_to(voxel_m);
    for species in Species::ALL {
        assert_eq!(
            loaded.config().species(species).transpiration_m_per_s,
            defaults.species(species).transpiration_m_per_s,
            "{} keeps its current default depth rate", species.name()
        );
    }
    assert_eq!(loaded.config().latticevine.transpiration_m3_per_s, 0.125);
}
