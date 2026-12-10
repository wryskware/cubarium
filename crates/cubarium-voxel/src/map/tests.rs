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
