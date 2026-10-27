//! Independent checks derived from the picker brief, using no full-size generated worlds.
use super::*;
use cubarium_voxel::{Config, Landform, Topology};
use cubarium_voxel_flora::Species;

#[test]
fn catalog_names_resolve_and_unrelated_sizes_keep_their_config() {
    let c = catalog();
    let listed = crate::params::preset_table();
    for terrain in c["terrain"].as_array().unwrap() {
        let name = terrain["name"].as_str().unwrap();
        assert!(
            listed["terrain"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == name),
            "unnameable catalog terrain {name}"
        );
        for size in c["sizes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["custom"] != true)
        {
            let id = size["id"].as_str().unwrap();
            let spec = world_spec(id, Some(name), Some(59));
            if name == "terrain-stack" && id != "w512" {
                let error = spec.unwrap_err();
                assert!(error.contains(name), "{id}: {error}");
                continue;
            }
            let spec = spec.unwrap_or_else(|e| panic!("{id}/{name}: {e}"));
            let params = spec
                .sim_params()
                .unwrap_or_else(|e| panic!("{id}/{name}: {e:#}"));
            let base = SimParams::from_config_file(&repo().join(size["config"].as_str().unwrap()))
                .unwrap();
            assert_eq!(params.flora, base.flora, "{id}/{name}: flora");
            assert_eq!(params.fauna, base.fauna, "{id}/{name}: fauna");
            if name != "terrain-stack" {
                let dims: [u32; 3] = serde_json::from_value(size["size"].clone()).unwrap();
                assert_eq!(
                    [params.world.width, params.world.height, params.world.depth],
                    dims,
                    "{id}/{name}"
                );
                assert_eq!(params.world.topology, base.world.topology, "{id}/{name}");
                assert_eq!(params.world.voxel_m, base.world.voxel_m, "{id}/{name}");
            }
            if size["terrain"] == name {
                let mut expected = base.world;
                [expected.width, expected.height, expected.depth] = spec.size.unwrap();
                assert_eq!(
                    params.world, expected,
                    "{id}: selecting its own terrain must retain its knobs"
                );
            }
        }
    }
    assert!(
        world_spec("w512", Some("missing-stack-fixture"), Some(59))
            .unwrap_err()
            .contains("missing-stack-fixture")
    );
}

#[test]
fn short_stack_is_refused_before_any_generation() {
    let spec = WorldSpec {
        config: Some(repo().join("config/desktop/terrain-stack-512.toml")),
        size: Some([512, 128, 512]),
        terrain: Some("terrain-stack".into()),
        seed: Some(59),
        ..Default::default()
    };
    let error = format!("{:#}", spec.sim_params().unwrap_err());
    assert!(error.contains("landform"), "{error}");
}

#[test]
fn stack_infers_torus_over_an_inherited_ring() {
    let scratch = Scratch::new();
    let path = scratch.0.join("inherited-ring.toml");
    std::fs::write(
        &path,
        "[world]\nwidth=512\nheight=256\ndepth=512\nvoxel_m=0.125\ntopology='ring'\n",
    )
    .unwrap();
    let spec = WorldSpec {
        config: Some(path),
        terrain: Some("terrain-stack".into()),
        ..Default::default()
    };
    assert_eq!(
        spec.sim_params()
            .expect("the named stacked preset supplies its topology")
            .world
            .topology,
        Topology::Torus
    );
}

#[test]
#[ignore = "DEFECT: an explicit ring is silently rewritten to a torus rather than refused"]
fn explicit_ring_stack_must_be_refused_by_name() {
    let spec = WorldSpec {
        size: Some([512, 256, 512]),
        terrain: Some("terrain-stack".into()),
        topology: Some(Topology::Ring),
        ..Default::default()
    };
    let result = spec.sim_params();
    assert!(
        result.is_err(),
        "explicit ring accepted as {:?}",
        result.as_ref().map(|p| p.world.topology)
    );
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("ring") && (error.contains("stack") || error.contains("torus")),
        "{error}"
    );
}

// Small geometry at the real 256-row height. Only spatial knobs are reduced; the
// resolved preset's water settings are deliberately retained for the inventory comparison.
fn compact(mut config: Config, seed: u64) -> Config {
    config.width = 32;
    config.height = 256;
    config.depth = 32;
    config.voxel_m = 0.125;
    config.seed = seed;
    let Landform::Planned(ref mut plan) = config.landform else {
        panic!("the stack is a planned landform")
    };
    let stack = plan
        .stack
        .as_mut()
        .expect("the stacked generator survived resolution");
    stack.cell_m = 4.0;
    stack.lake_radius_m = [0.45, 0.6];
    stack.lake_warp_m = 0.05;
    stack.lake_jitter_m = 0.1;
    stack.arm_length_m = [0.2, 0.4];
    stack.arm_width_m = [0.15, 0.25];
    stack.arm_warp_m = 0.025;
    stack.upland_radius_m = [0.35, 0.5];
    stack.upland_distance_m = [0.6, 1.2];
    stack.upland_warp_m = 0.025;
    stack.upland_soft_m = 0.1;
    stack.reach_m = [0.2, 0.5];
    config.founding.water_preroll = cubarium_voxel::WaterPreroll::Direct;
    config.climate.opening_min_s = 0.0;
    config
}

#[test]
fn picker_and_config_build_equal_terrain_and_water_with_square_ecology() {
    let spec = world_spec("w512", Some("terrain-stack"), Some(59)).unwrap();
    let picked = spec.sim_params().unwrap();
    let file =
        SimParams::from_config_file(&repo().join("config/desktop/terrain-stack-512.toml")).unwrap();
    let ecology =
        SimParams::from_config_file(&repo().join("config/desktop/terrarium-512.toml")).unwrap();
    assert_eq!(
        picked.world.landform, file.world.landform,
        "all landform and water knobs cross the picker path"
    );
    assert_eq!(picked.flora, ecology.flora);
    assert_eq!(picked.fauna, ecology.fauna);
    let picked_layers = picked.resolve_sets(&[]).unwrap();
    let ecology_layers = ecology.resolve_sets(&[]).unwrap();
    assert_eq!(picked_layers.flora, ecology_layers.flora);
    assert_eq!(picked_layers.fauna, ecology_layers.fauna);

    let mut exec = picked.clone();
    exec.world = compact(picked.world, 59);
    let (mut candidate, _) = crate::founding::dry_candidate(&exec, &spec, &|| true).unwrap();
    candidate.world.charge_and_hydrate().unwrap();
    let mut from_file = World::dry(compact(file.world, 59)).unwrap();
    from_file.charge_and_hydrate().unwrap();
    assert_eq!(candidate.world.terrain_hash(), from_file.terrain_hash());
    assert_eq!(candidate.world.water_digest(), from_file.water_digest());
    let a = candidate.world.view().total_water_m3();
    let b = from_file.view().total_water_m3();
    assert!(
        a > 0.0,
        "the water comparison must exercise a charged world"
    );
    assert_eq!(a, b);
    assert_eq!(candidate.world.pooled_m3(), from_file.pooled_m3());
    assert_eq!(candidate.world.pore_m3(), from_file.pore_m3());
}

#[test]
fn extent_recognition_requires_an_exact_known_extent() {
    let world = tiny().world;
    let mut meta = MapMeta::new("extent fixture", &world);
    for (dims, want) in [
        ([512, 256, 512], "w512"),
        ([512, 128, 512], "w512"),
        ([513, 256, 512], "custom"),
        ([512, 255, 512], "custom"),
        ([512, 256, 511], "custom"),
        ([17, 31, 19], "custom"),
    ] {
        [meta.width, meta.height, meta.depth] = dims;
        assert_eq!(size_of(&meta), want, "{dims:?}");
    }
}

#[test]
fn generated_stack_save_list_load_and_found_preserve_all_256_rows() {
    let scratch = Scratch::new();
    let s = session();
    let mut spec = world_spec("w512", Some("terrain-stack"), Some(59)).unwrap();
    let mut exec = spec.sim_params().unwrap();
    exec.world = compact(exec.world, 59);
    exec.threads = 1;
    let (prepared, _) = crate::founding::dry_candidate(&exec, &spec, &|| true).unwrap();
    let before = prepared.world.terrain_hash();
    reply(&s, s.install_editor(prepared)).unwrap();
    reply(
        &s,
        s.map_save(&scratch.map(), "Tall stack fixture", b"thumbnail"),
    )
    .unwrap();
    let rows = s.map_list(&scratch.0);
    let row = rows
        .iter()
        .find(|r| r["name"] == "Tall stack fixture")
        .expect("the saved stack is listed");
    assert_eq!(row["height"], 256);
    let loaded = reply(&s, s.map_load(&scratch.map())).unwrap();
    assert_eq!(loaded["map"]["height"], 256);
    let reloaded = editor_world(&s);
    assert_eq!(reloaded.terrain_hash(), before);
    assert_eq!(reloaded.config().topology, Topology::Torus);
    assert_eq!(reloaded.config().height, 256);

    // Found on the saved map with independent explicit ecology; the map owns geometry.
    // Zero founders keep this a storage/path test without habitat or tuning assumptions.
    spec = WorldSpec {
        config: Some(repo().join("config/desktop/terrarium-512.toml")),
        seed: Some(59),
        sets: Founder::ALL
            .iter()
            .map(|f| format!("fauna.founders.{}.founding_count=0", f.name()))
            .chain(
                Species::ALL
                    .iter()
                    .map(|p| format!("flora.{}.founder_cap=0", p.name())),
            )
            .collect(),
        ..Default::default()
    };
    s.command(cubarium_observatory::Command::Pause);
    let home = scratch.0.join("founded");
    s.found_map_into(&scratch.map(), &spec, Some(home.clone()))
        .unwrap();
    let founded = join_founding(&s);
    assert_eq!(founded.state, "done", "{founded:?}");
    s.save_blocking(&home, Duration::from_secs(10)).unwrap();
    let saved = prepare_loaded(&SimParams::default(), &home).unwrap();
    assert_eq!(saved.world.config().height, 256);
    assert_eq!(saved.world.config().topology, Topology::Torus);
    assert_eq!(saved.world.terrain_hash(), before);
    assert_eq!(saved.world.config().width, 32);
    assert_eq!(saved.world.config().depth, 32);
}
