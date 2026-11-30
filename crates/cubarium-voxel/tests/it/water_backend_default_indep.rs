//! GPU-WATER-DEFAULT, the independent pass: a whole world save from before the flip.
//!
//! Before the flip a CPU world's save carried no `water_backend` key (the CPU was the default
//! and was skipped). Wrysk (2026-11-02) asked for the GPU by default, and the brief says old
//! saves and configs without the key load as the new default. So a pre-flip save, read through
//! the real `World::load` (the compressed disk form included), must come back as a GPU world
//! with every other config field exactly as saved: the missing key takes the default, and
//! nothing else in the document is dropped with it.

use cubarium_voxel::{Config, WaterBackend, World, savefile};

/// A small world whose config differs from the default in several places, so a load that
/// fell back to the default config would show.
fn cpu_world() -> World {
    let mut w = World::new(Config { width: 24, height: 16, depth: 2, seed: 9, rain_m_per_s: 3e-5, ..Config::default() });
    w.set_water_backend(WaterBackend::Cpu);
    w
}

/// `save` with the backend key taken out of the config document: what a pre-flip build wrote
/// for this world.
fn without_backend_key(save: &[u8]) -> Vec<u8> {
    edit_config_doc(save, |fields| {
        let before = fields.len();
        fields.retain(|(k, _)| k.as_text() != Some("water_backend"));
        assert_eq!(fields.len() + 1, before, "this build's save names the backend once at the top level");
    })
}

/// `save` (the named world envelope: `{schema, config, world}`, the config a CBOR document in a
/// binary entry) with its config document's top-level fields edited by `f`.
fn edit_config_doc(save: &[u8], f: impl FnOnce(&mut Vec<(ciborium::Value, ciborium::Value)>)) -> Vec<u8> {
    use ciborium::Value;
    let mut env: Value = rmp_serde::from_slice(save).expect("a world save is a named envelope");
    let Value::Map(top) = &mut env else { panic!("the envelope is a map") };
    let (_, Value::Bytes(doc)) = top.iter_mut().find(|(k, _)| k.as_text() == Some("config")).expect("a config entry")
    else {
        panic!("the config is a binary entry")
    };
    let mut cfg: Value = ciborium::from_reader(&doc[..]).expect("the config is CBOR");
    let Value::Map(fields) = &mut cfg else { panic!("a config document is a map") };
    f(fields);
    doc.clear();
    ciborium::into_writer(&cfg, &mut *doc).unwrap();
    cubarium_voxel::statecodec::encode(&env)
}

#[test]
fn a_cpu_world_saved_before_the_flip_loads_as_gpu_with_its_other_settings_kept() {
    let w = cpu_world();
    let old = without_backend_key(&w.save());
    let want = Config { water_backend: WaterBackend::Gpu, ..w.config().clone() };
    for (form, bytes) in [("raw", old.clone()), ("compressed", savefile::compress(&old))] {
        let back = World::load(&bytes).unwrap_or_else(|e| panic!("{form}: a pre-flip save loads: {e:#}"));
        assert_eq!(back.config().water_backend, WaterBackend::Gpu, "{form}: no key is the new default");
        assert_eq!(*back.config(), want, "{form}: every other setting is the saved one");
        // Saved again, it now names its backend, and keeps it.
        let again = World::load(&back.save()).expect("re-saved loads");
        assert_eq!(again.config().water_backend, WaterBackend::Gpu, "{form}: re-saved");
    }
    // Control: the same world saved by this build keeps its CPU backend.
    assert_eq!(World::load(&w.save()).unwrap().config().water_backend, WaterBackend::Cpu);
}
