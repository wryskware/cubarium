use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn map(&self) -> PathBuf {
        self.0.join("map")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn config(topology: Topology) -> Config {
    Config {
        width: 7,
        height: 9,
        depth: 5,
        voxel_m: 0.2,
        topology,
        initial_aquifer_head_m: 0.4,
        initial_atmosphere_m3: 2.0,
        closed_water_budget: true,
        ..Config::default()
    }
}

fn patterned(topology: Topology) -> World {
    let c = config(topology);
    let materials = (0..c.cells())
        .map(|i| {
            let (x, y, z) = c.coords(i);
            Material::ALL[((x + 3 * y + 5 * z) as usize) % Material::ALL.len()]
        })
        .collect();
    World::from_terrain(c, materials).unwrap()
}

fn saved(topology: Topology) -> (Fixture, World) {
    let f = Fixture::new();
    let w = patterned(topology);
    save_map(f.map(), &w, &MapMeta::new("asymmetric", &w), None).unwrap();
    (f, w)
}

fn edit_meta(f: &Fixture, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = f.map().join("map.json");
    let mut json = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut json);
    fs::write(path, serde_json::to_vec(&json).unwrap()).unwrap();
}

fn replace_blob(f: &Fixture, raw: &[u8]) {
    let bytes = crate::savefile::compress(raw);
    fs::write(f.map().join("terrain.bin"), &bytes).unwrap();
    let meta = read_meta(&f.map()).unwrap();
    let (blob, terrain) = digests(&meta, &bytes);
    edit_meta(f, |v| {
        v["terrain_bin_digest"] = blob.into();
        v["terrain_digest"] = terrain.into();
    });
}

#[test]
fn dry_world_and_flat_blank_have_no_water_in_any_store() {
    for topology in [Topology::Ring, Topology::Torus] {
        let c = config(topology);
        let dry = World::dry(c.clone()).unwrap();
        let blank = flat_blank(c.clone(), Some(0.8)).unwrap();
        for w in [&dry, &blank] {
            let v = w.view();
            assert_eq!(v.total_water_m3(), 0.0);
            assert_eq!(v.total_residual(), 0.0);
            assert!(v.free.iter().all(|&n| n == 0.0));
            assert!((0..c.cells()).all(|i| v.pore(i) == 0.0));
            assert_eq!(
                (v.aquifer_m3, v.reservoir_m3, v.atmosphere_m3, v.cloud_m3),
                (0.0, 0.0, 0.0, 0.0)
            );
            assert_eq!(w.config().topology, topology);
        }
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                assert_eq!(blank.view().material_at(x, 0, z), Material::Bedrock);
                assert_eq!(blank.view().material_at(x, 1, z), Material::Rock);
                assert_eq!(blank.view().material_at(x, 3, z), Material::Soil);
                assert_eq!(blank.view().material_at(x, 4, z), Material::Air);
            }
        }
    }
}

#[test]
fn map_asymmetric_world_order_and_both_topologies_round_trip() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (f, original) = saved(topology);
        let (meta, loaded) = load_map(f.map()).unwrap();
        assert_eq!(loaded.view().material, original.view().material);
        assert_eq!(loaded.config(), original.config());
        assert_eq!(loaded.view().total_water_m3(), 0.0);
        let c = original.config();
        let raw =
            zstd::stream::decode_all(File::open(f.map().join("terrain.bin")).unwrap()).unwrap();
        for y in 0..c.height {
            for z in 0..c.depth {
                for x in 0..c.width {
                    let i = ((y * c.depth + z) * c.width + x) as usize;
                    assert_eq!(raw[i], original.view().material_at(x as i64, y, z) as u8);
                }
            }
        }
        assert_eq!(
            read_info(f.map()).unwrap().terrain_digest,
            meta.terrain_digest
        );
        save_map(f.map(), &loaded, &meta, Some(b"thumbnail")).unwrap();
        let (again, _) = load_map(f.map()).unwrap();
        assert_eq!(meta.terrain_digest, again.terrain_digest);
        assert_eq!(meta.terrain_bin_digest, again.terrain_bin_digest);
    }
}

#[test]
fn map_optional_fields_load_and_required_capability_is_named() {
    let (f, _) = saved(Topology::Ring);
    edit_meta(&f, |v| {
        v["future_optional"] = serde_json::json!({"note": true})
    });
    load_map(f.map()).unwrap();
    edit_meta(&f, |v| {
        v["required_capabilities"] = serde_json::json!(["future-spring"])
    });
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("future-spring"), "{err}");
}

#[test]
fn map_corrupt_oversize_and_unknown_material_are_refused() {
    let (f, w) = saved(Topology::Ring);
    fs::write(f.map().join("terrain.bin"), b"broken").unwrap();
    assert!(load_map(f.map()).is_err());
    replace_blob(&f, &vec![0; w.config().cells() + 1]);
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("decompressed size"), "{err}");
    replace_blob(&f, &vec![255; w.config().cells()]);
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("material code 255"), "{err}");
}

#[test]
fn map_unknown_size_and_concatenated_frames_cannot_expand_past_cells() {
    let (f, w) = saved(Topology::Ring);
    let n = w.config().cells();
    let mut bytes = zstd::stream::encode_all(vec![0; n].as_slice(), 1).unwrap();
    bytes.extend(zstd::stream::encode_all([0].as_slice(), 1).unwrap());
    fs::write(f.map().join("terrain.bin"), bytes).unwrap();
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("decompressed size"), "{err}");
}

#[test]
fn map_digest_covers_bytes_scale_and_topology() {
    let (f, w) = saved(Topology::Ring);
    let mut codes: Vec<u8> = w.view().material.iter().map(|m| *m as u8).collect();
    codes[0] = (codes[0] + 1) % Material::ALL.len() as u8;
    fs::write(
        f.map().join("terrain.bin"),
        crate::savefile::compress(&codes),
    )
    .unwrap();
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("digest mismatch"), "{err}");
    save_map(f.map(), &w, &MapMeta::new("shape", &w), None).unwrap();
    edit_meta(&f, |v| {
        v["voxel_m"] = 0.1.into();
        v["resolved_config"]["voxel_m"] = 0.1.into();
    });
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("shape digest"), "{err}");
    save_map(f.map(), &w, &MapMeta::new("shape", &w), None).unwrap();
    edit_meta(&f, |v| {
        v["topology"] = "torus".into();
        v["resolved_config"]["topology"] = "torus".into();
    });
    assert!(
        load_map(f.map())
            .err()
            .unwrap()
            .to_string()
            .contains("shape digest")
    );
}

#[test]
fn map_info_never_reads_terrain_and_failed_save_preserves_previous_directory() {
    let (f, w) = saved(Topology::Ring);
    fs::remove_file(f.map().join("terrain.bin")).unwrap();
    assert_eq!(read_info(f.map()).unwrap().name, "asymmetric");
    save_map(f.map(), &w, &MapMeta::new("previous", &w), Some(b"thumb")).unwrap();
    let mut bad = MapMeta::new("replacement", &w);
    bad.required_capabilities.push("unknown-population".into());
    assert!(save_map(f.map(), &w, &bad, None).is_err());
    assert_eq!(read_info(f.map()).unwrap().name, "previous");
    assert!(f.map().join("thumb.png").exists());
    save_map(f.map(), &w, &MapMeta::new("replacement", &w), None).unwrap();
    assert!(!f.map().join("thumb.png").exists());
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
}

#[test]
fn map_invalid_shape_format_and_intent_are_refused() {
    let (f, _) = saved(Topology::Ring);
    edit_meta(&f, |v| {
        v["width"] = u32::MAX.into();
        v["height"] = u32::MAX.into();
    });
    assert!(load_map(f.map()).is_err());
    assert!(World::from_terrain(config(Topology::Ring), Vec::new()).is_err());
    let (f, _) = saved(Topology::Ring);
    edit_meta(&f, |v| {
        v["water_intent"] = serde_json::json!({"spring": {}})
    });
    assert!(
        load_map(f.map())
            .err()
            .unwrap()
            .to_string()
            .contains("water_intent")
    );
    let (f, _) = saved(Topology::Ring);
    edit_meta(&f, |v| v["format"] = 999.into());
    assert!(
        load_map(f.map())
            .err()
            .unwrap()
            .to_string()
            .contains("format 999")
    );
}

#[test]
fn map_declarations_round_trip_and_out_of_range_coordinates_are_named() {
    let f = Fixture::new();
    let mut w = patterned(Topology::Torus);
    w.outlet_cell = Some((1, 2, 3));
    w.outlet_open = true;
    w.spring_cell = Some((2, 3, 4));
    w.lake_drain = vec![(3, 4, 1)];
    w.lake_datum_y = Some(5);
    save_map(f.map(), &w, &MapMeta::new("declarations", &w), None).unwrap();
    let (meta, loaded) = load_map(f.map()).unwrap();
    assert_eq!(meta.declarations, Declarations::of(&w));
    assert_eq!(Declarations::of(&loaded), Declarations::of(&w));
    edit_meta(&f, |v| {
        v["declarations"]["spring"] = serde_json::json!([7, 0, 0])
    });
    assert!(
        load_map(f.map())
            .err()
            .unwrap()
            .to_string()
            .contains("spring coordinate")
    );
}
