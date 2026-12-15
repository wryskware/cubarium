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
    save_map(f.map(), &w, &MapMeta::new("asymmetric", &w), None, None).unwrap();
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
        save_map(f.map(), &loaded, &meta, Some(b"thumbnail"), None).unwrap();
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
    save_map(f.map(), &w, &MapMeta::new("shape", &w), None, None).unwrap();
    edit_meta(&f, |v| {
        v["voxel_m"] = 0.1.into();
        v["resolved_config"]["voxel_m"] = 0.1.into();
    });
    let err = load_map(f.map()).err().unwrap().to_string();
    assert!(err.contains("shape digest"), "{err}");
    save_map(f.map(), &w, &MapMeta::new("shape", &w), None, None).unwrap();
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
    save_map(f.map(), &w, &MapMeta::new("previous", &w), Some(b"thumb"), None).unwrap();
    let mut bad = MapMeta::new("replacement", &w);
    bad.required_capabilities.push("unknown-population".into());
    assert!(save_map(f.map(), &w, &bad, None, None).is_err());
    assert_eq!(read_info(f.map()).unwrap().name, "previous");
    assert!(f.map().join("thumb.png").exists());
    save_map(f.map(), &w, &MapMeta::new("replacement", &w), None, None).unwrap();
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
        format!("{:#}", load_map(f.map()).err().unwrap()).contains("water_intent")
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
    save_map(f.map(), &w, &MapMeta::new("declarations", &w), None, None).unwrap();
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

// ---- map editor checkpoint 2: water intent, W#, water.bin, authored water ----

/// A flat slab over a charged aquifer with a little standing water, stepped `ticks`.
fn wet(ticks: u32) -> World {
    let c = config(Topology::Ring);
    let mut w = flat_blank(c, Some(0.8)).unwrap();
    w.charge_and_hydrate().unwrap();
    for x in 0..3 {
        w.apply(crate::Command::AddWater { x, y: 4, z: 2, volume_m3: 0.004 });
    }
    for _ in 0..ticks {
        w.step_with(1);
    }
    w
}

fn with_intent(w: &World) -> MapMeta {
    let mut meta = MapMeta::new("wet", w);
    meta.water_intent = Some(WaterIntent { prepared: true, ..WaterIntent::default() });
    meta
}

#[test]
fn water_bin_round_trips_the_live_water() {
    let f = Fixture::new();
    let mut w = wet(5);
    // A spell under way, so the round trip carries the spell machine's state.
    w.weather.spell = crate::weather::Spell {
        kind: crate::weather::SpellKind::StormFront,
        start_tick: 2,
        end_tick: 900,
        hard_from: 300,
        hard_to: 600,
        drawn: 4,
        rate_r0: 0.4,
        sky_in_m3: Some(1.5),
        fair_scale: 0.0,
    };
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    let (meta, dry) = load_map(f.map()).unwrap();
    assert!(meta.required_capabilities.iter().any(|c| c == WATER_INTENT_CAPABILITY));
    assert_eq!(dry.view().total_water_m3(), 0.0, "load_map still returns dry terrain");
    let back = load_water(f.map(), &meta, &dry).unwrap().expect("a matching water.bin loads");
    assert_eq!(back.view().free, w.view().free);
    assert_eq!(back.water_digest(), w.water_digest());
    assert_eq!(back.tick(), w.tick());
    assert_eq!(back.ledger, w.ledger);
    assert_eq!(back.books(), w.books());
    assert!(back.view().total_residual().abs() < 1e-12);
    // The weather comes back whole, the rain's spell machine with it (water.bin schema 2).
    assert_eq!(back.weather().spell(), w.weather().spell());
    assert_eq!(back.weather().mode(), w.weather().mode());
}

#[test]
fn a_water_bin_whose_keys_or_bytes_do_not_match_is_ignored() {
    let f = Fixture::new();
    let w = wet(2);
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    edit_meta(&f, |v| v["water_bin"]["water_digest"] = "0".repeat(64).into());
    let (meta, dry) = load_map(f.map()).unwrap();
    assert!(load_water(f.map(), &meta, &dry).unwrap().is_none(), "a mismatched W# is ignored");

    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    let path = f.map().join("water.bin");
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&path, bytes).unwrap();
    let (meta, dry) = load_map(f.map()).unwrap();
    assert!(load_water(f.map(), &meta, &dry).unwrap().is_none(), "a damaged file is ignored");

    // A dry map has no water.bin and needs no capability.
    let f = Fixture::new();
    save_map(f.map(), &w, &MapMeta::new("dry", &w), None, None).unwrap();
    let (meta, dry) = load_map(f.map()).unwrap();
    assert_eq!(meta.required_capabilities, vec![ENCODING.to_string()]);
    assert!(meta.water_digest.is_none() && !f.map().join("water.bin").exists());
    // Nothing a checkpoint 1a reader would refuse: no new config section, no water_bin.
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(f.map().join("map.json")).unwrap()).unwrap();
    assert!(json["resolved_config"].get("map_editor").is_none() && json.get("water_bin").is_none());
    assert!(load_water(f.map(), &meta, &dry).unwrap().is_none());
}

#[test]
fn the_water_key_moves_with_a_declaration_and_not_with_a_tick() {
    let f = Fixture::new();
    let w = wet(0);
    save_map(f.map(), &w, &with_intent(&w), None, None).unwrap();
    let first = load_map(f.map()).unwrap().0.water_digest.unwrap();
    let later = wet(7);
    assert_ne!(later.tick(), w.tick());
    save_map(f.map(), &later, &with_intent(&later), None, None).unwrap();
    assert_eq!(load_map(f.map()).unwrap().0.water_digest.unwrap(), first, "ticks are not inputs");
    let mut meta = with_intent(&w);
    meta.declarations.spring = Some((1, 5, 2));
    save_map(f.map(), &w, &meta, None, None).unwrap();
    assert_ne!(load_map(f.map()).unwrap().0.water_digest.unwrap(), first, "a declaration is");
    let mut meta = with_intent(&w);
    meta.water_intent.as_mut().unwrap().authored.add([1, 4, 2], 0.001);
    assert_ne!(meta.water_key(), Some(first));
}

#[test]
fn authored_water_changes_the_total_by_net_plus_the_uncovered_withdrawal() {
    let w0 = wet(0);
    let cell = w0.config().voxel_volume();
    let mut a = Authored::default();
    a.add([0, 4, 1], 0.3 * cell);
    // More than one cell: the rest climbs the column.
    a.add([2, 4, 3], 2.5 * cell);
    // Under solid ground: nothing above takes it in this column but the air rows do.
    a.add([4, 1, 0], 0.7 * cell);
    a.add([5, 4, 4], -0.25 * cell);
    a.add([5, 4, 4], 0.05 * cell);
    assert_eq!(a.pours.len(), 4, "pours are net per cell");
    assert!(a.pours.windows(2).all(|p| p[0].cell < p[1].cell), "and sorted");
    let mut w = w0.clone();
    let before = w.view().total_water_m3();
    let got = apply_authored(&mut w, &a);
    let after = w.view().total_water_m3();
    assert_eq!(got.short_m3, 0.0);
    assert!((after - before - (a.net_m3 + got.short_m3)).abs() < 1e-12);
    // A withdrawal past the aquifer is short by what it could not take.
    let aquifer = w0.view().aquifer_m3;
    let mut big = Authored::default();
    big.add([1, 4, 1], -(aquifer + 0.5));
    let mut w = w0.clone();
    let got = apply_authored(&mut w, &big);
    assert!((got.short_m3 - 0.5).abs() < 1e-12 && (got.withdrawn_m3 - aquifer).abs() < 1e-12);
    let after = w.view().total_water_m3();
    // The withdrawal the aquifer could not cover never left: net (negative) plus short.
    let want = w0.view().total_water_m3() + big.net_m3 + got.short_m3;
    assert!((after - want).abs() < 1e-12, "{after} against {want} ({got:?}, aquifer {aquifer})");
}

#[test]
fn hand_around_capability_tracks_the_automatic_entries_combination() {
    let w = World::empty(config(Topology::Ring));
    let mut m = MapMeta::new("hand",&w);
    for mode in ["none","authored","automatic"] {
        for entries in [false,true] {
            m.population_intent = Some(serde_json::json!({"version":1,"mode":mode,"plants":if entries { vec![serde_json::json!({"id":1})] } else { vec![] }}));
            m.refresh_keys(); m.refresh_keys();
            assert_eq!(m.required_capabilities.iter().filter(|c| c.as_str() == POPULATION_AROUND_CAPABILITY).count(),usize::from(mode == "automatic" && entries));
        }
    }
    // The named capability is the same rejection old readers use for any unknown one.
    m.required_capabilities.push("population-around-v999".into());
    assert!(m.validate().unwrap_err().to_string().contains("population-around-v999"));
}

// Reproduce an older struct serializer, before this defaulted Config section existed.
fn map_compat_older_water(f: &Fixture, w: &World) -> String {
    let meta = with_intent(w);
    let full = serde_json::to_string(&(&meta.resolved_config, &meta.declarations, meta.water_intent.as_ref().unwrap())).unwrap();
    let section = serde_json::to_string(&meta.resolved_config.map_editor).unwrap();
    let older = full.replace(&format!(",\"map_editor\":{section}"), "");
    assert_ne!(full, older, "the simulated old writer lacks the section");
    let mut h = Sha256::new();
    h.update(WATER_DIGEST_PREFIX);
    h.update(older.as_bytes());
    let key = format!("{:x}", h.finalize());
    edit_meta(f, |v| {
        v["resolved_config"].as_object_mut().unwrap().remove("map_editor");
        v["water_digest"] = key.clone().into();
        v["water_bin"]["water_digest"] = key.clone().into();
    });
    key
}

#[test]
fn map_compat_old_config_keeps_water_and_detects_edits() {
    let f = Fixture::new();
    let w = wet(0);
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    let old = map_compat_older_water(&f, &w);
    let (mut meta, dry) = load_map(f.map()).expect("an old Config gains defaults without invalidating W#");
    assert_eq!(meta.water_key().as_deref(), Some(old.as_str()));
    meta.refresh_keys();
    assert_eq!(meta.water_digest.as_deref(), Some(old.as_str()), "refresh without an edit keeps W#");
    let back = load_water(f.map(), &meta, &dry).unwrap().expect("old water.bin is accepted");
    assert_eq!(back.water_digest(), w.water_digest());
    meta.declarations.spring = Some((1, 5, 2));
    assert_ne!(meta.water_key().as_deref(), Some(old.as_str()), "a real in-memory edit changes W#");
    assert!(load_water(f.map(), &meta, &dry).unwrap().is_none(), "edited inputs cannot reuse old water.bin");
    edit_meta(&f, |v| v["declarations"]["spring"] = serde_json::json!([1, 5, 2]));
    let error = load_map(f.map()).err().expect("hand-edited water inputs are refused");
    assert!(error.to_string().contains("water_digest"), "{error:#}");
    edit_meta(&f, |v| {
        v["declarations"]["spring"] = serde_json::Value::Null;
        v["resolved_config"]["initial_aquifer_head_m"] = (w.config().initial_aquifer_head_m + w.config().voxel_m).into();
    });
    let error = load_map(f.map()).err().expect("a hand-edited Config value is refused");
    assert!(error.to_string().contains("water_digest"), "{error:#}");
}

#[test]
fn map_compat_current_legacy_water_loads_and_resaves() {
    let f = Fixture::new();
    let w = wet(0);
    let meta = with_intent(&w);
    save_map(f.map(), &w, &meta, None, Some(&w)).unwrap();
    // Today's main hashes the full typed config despite omitting default map_editor.
    let mut h = Sha256::new();
    h.update(WATER_DIGEST_PREFIX);
    h.update(serde_json::to_vec(&(&meta.resolved_config, &meta.declarations, meta.water_intent.as_ref().unwrap())).unwrap());
    let key = format!("{:x}", h.finalize());
    edit_meta(&f, |v| {
        v["water_digest"] = key.clone().into();
        v["water_bin"]["water_digest"] = key.into();
    });
    let (loaded, dry) = load_map(f.map()).unwrap();
    let back = load_water(f.map(), &loaded, &dry).unwrap().expect("main's water is accepted");
    save_map(f.map(), &dry, &loaded, None, Some(&back)).unwrap();
    let (loaded, dry) = load_map(f.map()).unwrap();
    assert!(load_water(f.map(), &loaded, &dry).unwrap().is_some());
    let key = loaded.water_digest.clone();
    save_map(f.map(), &dry, &loaded, None, Some(&back)).unwrap();
    assert_eq!(load_meta(f.map()).unwrap().water_digest, key, "same-build saves keep W#");
}

#[test]
fn map_compat_nested_and_declaration_defaults_keep_water() {
    for canonical in [false, true] {
        for omitted_editor in [false, true] {
            let f = Fixture::new();
            let w = wet(0);
            let meta = with_intent(&w);
            save_map(f.map(), &w, &meta, None, Some(&w)).unwrap();
            let inputs = serde_json::to_string(&(&meta.resolved_config, &meta.declarations, meta.water_intent.as_ref().unwrap())).unwrap();
            let reach = serde_json::to_string(&meta.resolved_config.map_editor.hose_reach_m).unwrap();
            let older = inputs.replace(&format!(",\"hose_reach_m\":{reach}"), "")
                .replace(",\"lake_datum_y\":null", "");
            assert_ne!(inputs, older);
            let raw: serde_json::Value = serde_json::from_str(&older).unwrap();
            let key = if canonical {
                // A future reader sees the exact same situation after a new defaulted field.
                digest::canonical(WATER_DIGEST_PREFIX, &raw)
            } else {
                digest::hash(WATER_DIGEST_PREFIX, older.as_bytes())
            };
            // Only legacy writers hashed map_editor despite omitting it from the file.
            if canonical && omitted_editor { continue; }
            edit_meta(&f, |doc| {
                doc["resolved_config"] = raw[0].clone();
                if omitted_editor { doc["resolved_config"].as_object_mut().unwrap().remove("map_editor"); }
                doc["declarations"] = raw[1].clone();
                doc["water_digest"] = key.clone().into();
                doc["water_bin"]["water_digest"] = key.into();
            });
            let (mut meta, dry) = load_map(f.map()).expect("nested Config and Declarations defaults are compatible");
            let key = meta.water_digest.clone();
            meta.refresh_keys();
            assert_eq!(meta.water_digest, key);
            assert!(load_water(f.map(), &meta, &dry).unwrap().is_some());
        }
    }
}

#[test]
fn map_compat_canonical_older_document_resaves_without_inserting_defaults() {
    let f = Fixture::new();
    let w = wet(0);
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    edit_meta(&f, |doc| {
        doc["declarations"].as_object_mut().unwrap().remove("lake_datum_y");
        let inputs = serde_json::json!([doc["resolved_config"], doc["declarations"], doc["water_intent"]]);
        let key = digest::canonical(WATER_DIGEST_PREFIX, &inputs);
        doc["water_digest"] = key.clone().into();
        doc["water_bin"]["water_digest"] = key.into();
    });
    let (meta, dry) = load_map(f.map()).unwrap();
    let back = load_water(f.map(), &meta, &dry).unwrap().unwrap();
    save_map(f.map(), &dry, &meta, None, Some(&back)).unwrap();
    let (saved, dry) = load_map(f.map()).unwrap();
    assert_eq!(saved.water_digest, meta.water_digest, "a same-build save keeps document identity");
    assert!(load_water(f.map(), &saved, &dry).unwrap().is_some());
    let doc: serde_json::Value = serde_json::from_slice(&fs::read(f.map().join("map.json")).unwrap()).unwrap();
    assert!(doc["declarations"].get("lake_datum_y").is_none(), "no edit inserts no defaults");
}

// ---- TESTS-DRYSOIL (ECO-REBALANCE DRY-SOIL, 2026-12-11): older water.bin schemas load and
// ---- dry on. Independent of the reader's own schema structs: schema 2 is made from a schema-3
// ---- file by removing the one field DRY-SOIL appended (the ledger's last f64, just before
// ---- the tick), and schema 1 is the archived map an older build wrote.

/// A small world of the map tests' shape in a dry season (two days of four, from day 0, no
/// lead, lag or jitter), the sun drying one row of topsoil.
fn dry_season_wet() -> World {
    let mut c = config(Topology::Ring);
    let cl = &mut c.climate;
    cl.dry_season = true;
    cl.dry_season_every_days = 4.0;
    cl.dry_season_len_days = 2.0;
    cl.dry_season_phase_days = 0.0;
    cl.dry_season_len_step_days = 0.0;
    cl.dry_season_wet_step_days = 0.0;
    cl.dry_season_jitter_days = 0.0;
    cl.dry_season_lead_days = 0.0;
    cl.dry_season_lag_days = 0.0;
    cl.dry_soil_evaporation_m_per_s = 1e-4;
    cl.dry_soil_evaporation_depth_m = c.voxel_m;
    // Dry air, so the closed budget's air has demand.
    c.initial_atmosphere_m3 = 0.0;
    let mut w = flat_blank(c, Some(0.8)).unwrap();
    w.charge_and_hydrate().unwrap();
    assert!(w.rh() < 1.0, "fixture: the air is not saturated");
    // The soil row (row 3) at field capacity, its water the world's founding store.
    let m = w.config.materials;
    let row = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * w.config.voxel_volume();
    for z in 0..w.config.depth {
        for x in 0..w.config.width {
            let i = w.config.index(i64::from(x), 3, z);
            assert_eq!(w.material[i], Material::Soil, "fixture: soil on row 3");
            assert!((w.add_pore_at(i, row) - row).abs() < 1e-15, "fixture: the soil takes its water");
        }
    }
    w.rebuild_active_sets();
    w.ledger.initial_stored = w.view().stored_m3();
    w
}

/// The postcard varint length of `v`.
fn varint_len(mut v: u64) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

#[test]
fn dry_soil_a_schema_2_water_bin_loads_without_the_soil_term_and_dries_like_the_world_it_saved() {
    let f = Fixture::new();
    let mut w = dry_season_wet();
    crate::water::dry_soil(&mut w, 1, 20);
    let x = w.ledger.soil_evaporation_out;
    assert!(x > 0.0, "fixture: the soil dried before the save");
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    let (meta, dry) = load_map(f.map()).unwrap();
    // The current schema carries the soil term.
    let now = load_water(f.map(), &meta, &dry).unwrap().expect("the current schema loads");
    assert_eq!(now.ledger, w.ledger, "current schema round trip");

    // Schema 2: the same content without the ledger's last three fields (DRY-SOIL's soil term
    // and DRY-AIR's draw, new in schema 3, and WET-BREAK's return, new in schema 4).
    let path = f.map().join("water.bin");
    let mut raw = zstd::decode_all(fs::read(&path).unwrap().as_slice()).unwrap();
    assert_eq!(raw[0], 4, "fixture: a schema-4 file");
    let tail = varint_len(w.tick());
    let at = raw.len() - tail - 24;
    assert_eq!(raw[at..at + 8], x.to_le_bytes(), "fixture: the soil term sits just before the draw");
    assert_eq!(raw[at + 8..at + 16], w.ledger.core_drawn.to_le_bytes(), "fixture: the draw sits just before the return");
    assert_eq!(raw[at + 16..at + 24], w.ledger.core_returned.to_le_bytes(), "fixture: the return sits just before the tick");
    raw.drain(at..at + 24);
    raw[0] = 2;
    let bytes = crate::savefile::compress(&raw);
    fs::write(&path, &bytes).unwrap();
    edit_meta(&f, |v| v["water_bin"]["digest"] = format!("{:x}", Sha256::digest(&bytes)).into());
    let (meta, dry) = load_map(f.map()).unwrap();
    let mut back = load_water_why(f.map(), &meta, &dry).expect("a schema-2 water.bin loads").expect("and is used");
    let mut want = w.ledger.clone();
    want.soil_evaporation_out = 0.0;
    want.core_drawn = 0.0;
    want.core_returned = 0.0;
    assert_eq!(back.ledger, want, "schema 2's ledger reads field for field, the soil term and the draw at 0");
    assert_eq!(back.view().free, w.view().free);
    assert_eq!(back.tick(), w.tick());
    assert!((back.view().water_residual() - w.view().water_residual()).abs() < 1e-12);
    assert!((back.view().atmosphere_residual() - w.view().atmosphere_residual()).abs() < 1e-12);

    // It dries on exactly as the world it was saved from.
    let (pore0, res0, ares0) = (back.pore_m3(), back.view().water_residual(), back.view().atmosphere_residual());
    crate::water::dry_soil(&mut back, 1, 20);
    crate::water::dry_soil(&mut w, 1, 20);
    let second = w.ledger.soil_evaporation_out - x;
    assert!(second > 0.0, "fixture: the second call dried soil");
    assert!((back.ledger.soil_evaporation_out - second).abs() <= 1e-12 * second);
    assert_eq!(back.ledger.evaporation_out, w.ledger.evaporation_out);
    assert!((pore0 - back.pore_m3() - second).abs() <= 1e-9 * second);
    assert!((back.view().water_residual() - res0).abs() < 1e-12, "in-world books moved");
    assert!((back.view().atmosphere_residual() - ares0).abs() < 1e-12, "sky books moved");
}

#[test]
fn dry_soil_the_archived_schema_1_map_loads_its_water_and_steps_with_the_soil_drying() {
    // The tree this test runs in, not the one its binary was built in: a job host keeps the
    // binary across source snapshots and prunes the old ones, so a path fixed at compile time
    // can name a folder that is gone.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let dir = &Path::new(&manifest).join("../cubarium-session/tests/data/map-9187b737");
    let raw = zstd::decode_all(fs::read(dir.join("water.bin")).unwrap().as_slice()).unwrap();
    assert_eq!(raw[0], 1, "fixture: the archived map's water.bin is schema 1");
    let (meta, dry) = load_map(dir).unwrap();
    let mut back = load_water_why(dir, &meta, &dry).expect("the schema-1 water.bin loads").expect("and is used");
    assert_eq!(back.ledger.soil_evaporation_out, 0.0);
    assert!(back.ledger.user_in > 0.0, "the hose pour is in the old ledger");
    assert!(back.view().water_residual().abs() < 1e-9, "the old ledger's books close: {:e}", back.view().water_residual());
    // Switch the dry season on (from day 0, every day of the first two) and step.
    let cl = &mut back.config.climate;
    cl.dry_season = true;
    cl.dry_season_every_days = 4.0;
    cl.dry_season_len_days = 2.0;
    cl.dry_season_phase_days = 0.0;
    cl.dry_season_len_step_days = 0.0;
    cl.dry_season_wet_step_days = 0.0;
    cl.dry_season_jitter_days = 0.0;
    cl.dry_season_lead_days = 0.0;
    cl.dry_season_lag_days = 0.0;
    cl.dry_soil_evaporation_m_per_s = 1e-3;
    cl.dry_soil_evaporation_depth_m = back.config.voxel_m;
    // Pore water in a soil cell far from the hose's puddle (row 3 is the soil), booked as the
    // player's water so the books stay whole; that soil has open sky and dries.
    let i = back.config.index(14, 3, 1);
    assert_eq!(back.material[i], Material::Soil, "fixture: soil at (14, 3, 1)");
    let far = back.add_pore_at(i, 0.002);
    assert!(far > 0.0, "fixture: water in the far soil");
    back.ledger.user_in += far;
    assert!(back.view().water_residual().abs() < 1e-9, "fixture: the added water is booked");
    let mut steps = 0;
    while back.ledger.soil_evaporation_out == 0.0 && steps < 40 {
        back.step_with(1);
        steps += 1;
    }
    assert!(back.ledger.soil_evaporation_out > 0.0, "the old map's soil never dried in {steps} ticks");
    assert!(back.ledger.evaporation_out >= back.ledger.soil_evaporation_out);
    assert!(back.view().water_residual().abs() < 1e-9, "the books after stepping: {:e}", back.view().water_residual());
}

/// **TESTS-DRYAIR: a schema-3 `water.bin` carries the Core's draw.** A world whose Core has
/// drawn some of its sky into the reservoir (moved and booked by hand as the draw books it:
/// out of the sky, into the reservoir, `core_drawn`) saves and loads with the term, the
/// reservoir and the sky as they were, every book closed. A writer or reader that dropped the
/// term would open the reservoir's and the in-world books by the drawn amount.
#[test]
fn dry_air_a_schema_3_water_bin_round_trips_the_cores_draw() {
    let f = Fixture::new();
    let mut w = dry_season_wet();
    // The sun dries some soil into the sky first, so there is vapour to draw.
    crate::water::dry_soil(&mut w, 1, 20);
    assert!(w.atmosphere_m3 > 0.0, "fixture: a sky to draw on");
    let d = 0.5 * w.atmosphere_m3;
    w.atmosphere_m3 -= d;
    w.reservoir_m3 += d;
    w.ledger.atmosphere_out += d;
    w.ledger.core_drawn += d;
    for (name, r) in [
        ("in-world", w.view().water_residual()),
        ("sky", w.view().atmosphere_residual()),
        ("reservoir", w.view().reservoir_residual()),
    ] {
        assert!(r.abs() < 1e-12, "fixture: the {name} books are off by {r:e} after the draw");
    }
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    let (meta, dry) = load_map(f.map()).unwrap();
    let raw = zstd::decode_all(fs::read(f.map().join("water.bin")).unwrap().as_slice()).unwrap();
    assert_eq!(raw[0], 4, "a schema-4 file (WET-BREAK's bump; it still carries the draw)");
    let back = load_water(f.map(), &meta, &dry).unwrap().expect("the current schema loads");
    assert_eq!(back.ledger.core_drawn, d, "the draw is kept");
    assert_eq!(back.ledger, w.ledger);
    assert_eq!(back.reservoir_m3, w.reservoir_m3);
    assert_eq!(back.atmosphere_m3, w.atmosphere_m3);
    for (name, r) in [
        ("in-world", back.view().water_residual()),
        ("sky", back.view().atmosphere_residual()),
        ("reservoir", back.view().reservoir_residual()),
        ("total", back.view().total_residual()),
    ] {
        assert!(r.abs() < 1e-12, "the loaded {name} books are off by {r:e}");
    }
}

/// The world of [`dry_season_wet`] after its Core drew `d` of its sky and gave `r` of it back
/// (moved and booked by hand as [`crate::water::core_draw`] and [`crate::water::core_return`]
/// book them), every book closed.
fn drawn_and_partly_returned() -> World {
    let mut w = dry_season_wet();
    crate::water::dry_soil(&mut w, 1, 20);
    assert!(w.atmosphere_m3 > 0.0, "fixture: a sky to draw on");
    let d = 0.5 * w.atmosphere_m3;
    w.atmosphere_m3 -= d;
    w.reservoir_m3 += d;
    w.ledger.atmosphere_out += d;
    w.ledger.core_drawn += d;
    let r = 0.375 * d;
    w.reservoir_m3 -= r;
    w.atmosphere_m3 += r;
    w.ledger.atmosphere_in += r;
    w.ledger.core_returned += r;
    for (name, res) in [
        ("in-world", w.view().water_residual()),
        ("sky", w.view().atmosphere_residual()),
        ("reservoir", w.view().reservoir_residual()),
    ] {
        assert!(res.abs() < 1e-12, "fixture: the {name} books are off by {res:e}");
    }
    w
}

/// **WET-BREAK: a schema-4 `water.bin` carries the Core's return**, and a schema-3 one (written
/// before the return) loads it as 0 with every other ledger term field for field.
#[test]
fn wet_break_water_bin_carries_the_return_and_schema_3_reads_it_as_0() {
    let f = Fixture::new();
    let w = drawn_and_partly_returned();
    save_map(f.map(), &w, &with_intent(&w), None, Some(&w)).unwrap();
    let (meta, dry) = load_map(f.map()).unwrap();
    let back = load_water(f.map(), &meta, &dry).unwrap().expect("schema 4 loads");
    assert!(back.ledger.core_returned > 0.0);
    assert_eq!(back.ledger, w.ledger, "schema 4 round trip");
    assert_eq!(back.reservoir_m3, w.reservoir_m3);
    assert_eq!(back.atmosphere_m3, w.atmosphere_m3);
    assert!(back.view().reservoir_residual().abs() < 1e-12);

    // Schema 3: the same bytes without the return, the ledger's last field.
    let path = f.map().join("water.bin");
    let mut raw = zstd::decode_all(fs::read(&path).unwrap().as_slice()).unwrap();
    assert_eq!(raw[0], 4, "fixture: a schema-4 file");
    let at = raw.len() - varint_len(w.tick()) - 8;
    assert_eq!(raw[at..at + 8], w.ledger.core_returned.to_le_bytes(), "fixture: the return sits just before the tick");
    raw.drain(at..at + 8);
    raw[0] = 3;
    let bytes = crate::savefile::compress(&raw);
    fs::write(&path, &bytes).unwrap();
    edit_meta(&f, |v| v["water_bin"]["digest"] = format!("{:x}", Sha256::digest(&bytes)).into());
    let (meta, dry) = load_map(f.map()).unwrap();
    let old = load_water_why(f.map(), &meta, &dry).expect("a schema-3 water.bin loads").expect("and is used");
    let mut want = w.ledger.clone();
    want.core_returned = 0.0;
    assert_eq!(old.ledger, want, "schema 3's ledger reads field for field, the return at 0");
    assert_eq!(old.ledger.core_owed(), w.ledger.core_drawn, "an old save owes all it drew");
    assert_eq!(old.tick(), w.tick());
    assert_eq!(old.view().free, w.view().free);
}
