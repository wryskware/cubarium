// The pre-split update retained independently as the byte oracle.
use super::*;

/// The field's readable state: every node's value, bit for bit, and the nodes holding a
/// non-zero value, ascending (DETRITUS-SPIKE: the dense update keeps its scratch, the
/// active list's order and zero-valued entries differently; none of them is ever read).
fn bytes(field: &DetritusField) -> Vec<u8> {
    let mut holding: Vec<u32> = field.active.iter().copied().filter(|&n| field.value[n as usize] != 0.0).collect();
    holding.sort_unstable();
    let nonzero = field.value.iter().filter(|v| **v != 0.0).count();
    postcard::to_stdvec(&(
        field.value.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        holding,
        nonzero,
    ))
    .unwrap()
}

fn exact(threads: usize) {
    use cubarium_voxel::{Command, Material, fixture};
    use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};
    for wrap_z in [false, true] {
        let cfg = if wrap_z {
            fixture::torus(64, 8, 32)
        } else {
            fixture::ring(64, 8, 32)
        };
        let mut world = fixture::flat(cfg, 1);
        // Two independent support layers, with open/blocked neighbours and seams.
        for z in 0..32 {
            for x in 0..64 {
                if x % 7 < 3 {
                    world.apply(Command::SetMaterial {
                        x,
                        y: 4,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        let mut flora = Flora::new(FloraConfig::default());
        let site = Site { x: 0, y: 1, z: 0 };
        assert!(flora.deposit(
            site,
            Deposit {
                kind: DepositKind::Litter,
                organic: 0.2,
                mineral: 0.01,
                energy: 0.4
            }
        ));
        let mut ground = Vec::new();
        for z in 0..32 {
            for x in 0..64 {
                for y in [1, 4] {
                    if y == 4 && x % 7 >= 3 {
                        continue;
                    }
                    let mut g = flora.view().ground[0].clone();
                    g.site = Site { x, y, z };
                    g.litter = f64::from((x + z) % 5) * 0.03;
                    g.carrion = f64::from(x % 3) * 0.02;
                    g.film = f64::from(z % 4) * 0.05;
                    ground.push(g);
                }
            }
        }
        // Multiple fungal sources share a face: their floating-point fold must stay
        // in stand order. Clone a real seeded stand so its edible tissue is valid.
        let wood_max = flora
            .config()
            .species(cubarium_voxel_flora::Species::Glowcap)
            .wood_max;
        assert!(flora.apply(
            &world,
            cubarium_voxel_flora::Command::Seed {
                x: 0,
                z: 0,
                species: cubarium_voxel_flora::Species::Glowcap,
                wood: wood_max,
            }
        ));
        let mut stands = flora.view().stands.to_vec();
        assert!(!stands.is_empty());
        stands.push(stands[0].clone());
        for source in [CueSource::Detritus, CueSource::Film, CueSource::Fungal] {
            for threshold in [CueConfig::default().threshold, 0.0, -0.1] {
                let view = world.view();
                let mut serial = DetritusField {
                    source,
                    cue: CueConfig {
                        threshold,
                        ..CueConfig::default()
                    },
                    ..Default::default()
                };
                serial.ensure_graph(&view);
                // Uneven residue fills both layers, including the fungal field whose
                // sources alone would use the small sparse fallback.
                for n in (0..serial.graph.len()).rev() {
                    serial.active.push(n as u32);
                    serial.value[n] = (n % 13) as f64 * 0.013;
                }
                // Include nonfinite inputs to pin threshold flags and max reduction.
                serial.value[3] = f64::NAN;
                serial.value[19] = f64::INFINITY;
                let mut split = serial.clone();
                for turn in 0..5 {
                    if turn == 2 {
                        serial.epoch = u32::MAX;
                        split.epoch = u32::MAX;
                    }
                    let fv = FloraView {
                        ground: if turn >= 3 { &[] } else { &ground },
                        stands: if turn >= 3 { (&[]).into() } else { (&stands).into() },
                        ..flora.view()
                    };
                    let a = serial.serial_update(&view, &fv);
                    // The live stage calls the split from one of several field jobs.
                    // Exercise that nested scope on the same compute pool too.
                    let jobs: Vec<crate::par::Job<'_, f64>> = vec![
                        Box::new(|| split.update_with_threads(&view, &fv, threads)),
                        Box::new(|| 0.0),
                    ];
                    let b = crate::par::run(threads, jobs)[0];
                    assert_eq!(
                        a.to_bits(),
                        b.to_bits(),
                        "max change: {source:?} t{threads} turn{turn}"
                    );
                    assert_eq!(
                        bytes(&serial),
                        bytes(&split),
                        "{source:?} t{threads} turn{turn}"
                    );
                }
                // Reset to empty and exercise a sparse source-only update too.
                let mut serial = DetritusField {
                    source,
                    ..Default::default()
                };
                let mut split = serial.clone();
                let fv = FloraView {
                    ground: &ground[..1],
                    stands: (&stands).into(),
                    ..flora.view()
                };
                assert_eq!(
                    serial.serial_update(&view, &fv).to_bits(),
                    split.update_with_threads(&view, &fv, threads).to_bits()
                );
                assert_eq!(bytes(&serial), bytes(&split));
            }
        }
    }
}

#[test]
fn field_split_exact_threads_1() {
    exact(1);
}
#[test]
fn field_split_exact_threads_2() {
    exact(2);
}
#[test]
fn field_split_exact_threads_7() {
    exact(7);
}

impl DetritusField {
    fn serial_update(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>) -> f64 {
        self.ensure_graph(view);
        let graph = std::sync::Arc::clone(&self.graph);
        // A fresh epoch marks this update's working set; on wrapping, clear the marks.
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.seen.fill(0);
            self.epoch = 1;
        }
        let epoch = self.epoch;

        // Sources: for the detritus field every site holding detritus — litter or
        // carrion on the ground — that is a node; a fungal cap standing on a face is food
        // and not a source there ([`detritus_of`]). For the fungal field every stocked
        // saprotroph stand's root face. Each is a root, with its emission noted.
        self.work.clear();
        match self.source {
            CueSource::Detritus => {
                for g in fv
                    .ground
                    .iter()
                    .filter(|g| g.litter > 0.0 || g.carrion > 0.0)
                {
                    let Some(n) = graph.node(i64::from(g.site.x), g.site.y, g.site.z) else {
                        continue;
                    };
                    let n = n as usize;
                    // Ground is one entry per site, so a face is a source once.
                    self.emit[n] = (detritus_of(g) / self.cue.emit_reference).min(1.0) * UPDATE_S;
                    self.seen[n] = epoch;
                    self.work.push(n as u32);
                }
            }
            CueSource::Film => {
                // A film face emits against the film's own capacity per face, not the
                // detritus reference: glassfilm is far thinner per face than litter, and
                // against `emit_reference` a full film emitted about 0.1 (roster R2b).
                let voxel_m = view.config.voxel_m;
                let capacity = fv.config.film_capacity_per_m2 * voxel_m * voxel_m;
                // TASTE: by its edible film, above the grazing refuge; a face grazed to the
                // refuge is no source.
                for g in fv
                    .ground
                    .iter()
                    .filter(|g| g.film > 0.0 && fv.edible_film(g) > 0.0)
                {
                    let Some(n) = graph.node(i64::from(g.site.x), g.site.y, g.site.z) else {
                        continue;
                    };
                    let n = n as usize;
                    // Ground is one entry per site, so a face is a source once.
                    self.emit[n] = film_strength(fv.edible_film(g), capacity) * UPDATE_S;
                    self.seen[n] = epoch;
                    self.work.push(n as u32);
                }
            }
            CueSource::Fungal => {
                // Edible caps emit first; a cropped fungus still advertises exposed
                // mycelium when the species offers it to grazers.
                for st in fv.stands.iter().filter(|st| {
                    fv.config.species(st.species).trophic
                        == cubarium_voxel_flora::Trophic::Saprotroph
                }) {
                    let edible = fv.edible_foliage(st) + fv.edible_mycelium(st);
                    if !(edible > 0.0) {
                        continue;
                    }
                    let Some(n) = graph.node(i64::from(st.site.x), st.site.y, st.site.z) else {
                        continue;
                    };
                    let n = n as usize;
                    let add = edible / self.cue.emit_reference * UPDATE_S;
                    if self.seen[n] == epoch {
                        // Two stands on one face emit as their summed stock would.
                        self.emit[n] = (self.emit[n] + add).min(UPDATE_S);
                    } else {
                        self.emit[n] = add.min(UPDATE_S);
                        self.seen[n] = epoch;
                        self.work.push(n as u32);
                    }
                }
            }
        }
        // Working set: active (nodes holding a value) + sources + exactly their
        // immediate same-height neighbours — not transitively. Every node that is not a
        // source emits nothing this update.
        for &n in &self.active {
            if self.seen[n as usize] != epoch {
                self.seen[n as usize] = epoch;
                self.emit[n as usize] = 0.0;
                self.work.push(n);
            }
        }
        let roots = self.work.len();
        for r in 0..roots {
            let n = self.work[r] as usize;
            for &m in &graph.neighbors[n] {
                if m != NO_NODE && self.seen[m as usize] != epoch {
                    self.seen[m as usize] = epoch;
                    self.emit[m as usize] = 0.0;
                    self.work.push(m);
                }
            }
        }

        // Order 1+2: emission then decay.
        let decay = decay_factor(&self.cue);
        for &n in &self.work {
            let n = n as usize;
            self.prime[n] = (self.value[n] + self.emit[n]) * decay;
        }

        // Order 3: convex nearest-neighbour diffusion. A missing/blocked neighbour
        // (a direction with no node) reflects the local value, so the mix is always over
        // four directions. A connected neighbour outside the working set holds nothing.
        // Diffusion reads only `prime`, so each node's new value is written in place.
        let mut max_change = 0.0f64;
        self.active.clear();
        for &n in &self.work {
            let n = n as usize;
            let p = self.prime[n];
            let z = (graph.cell[n] / graph.width as usize) % graph.depth as usize;
            let mut total = 0.0;
            for (k, (_, dz)) in DIRS.into_iter().enumerate() {
                let nz = z as i64 + dz;
                let wrap = cubarium_voxel::Wrap {
                    width: graph.width,
                    depth: graph.depth,
                    wrap_z: graph.wrap_z,
                };
                let nb_value = if wrap.z(nz).is_none() {
                    p // the world's non-wrapping z boundary reflects
                } else {
                    match graph.neighbors[n][k] {
                        NO_NODE => p, // blocked/missing support reflects the local value
                        m if self.seen[m as usize] == epoch => self.prime[m as usize],
                        _ => 0.0,
                    }
                };
                total += nb_value;
            }
            let mean = total / 4.0;
            let updated = (1.0 - self.cue.diffuse_fraction) * p + self.cue.diffuse_fraction * mean;
            let old = self.value[n];
            max_change = max_change.max((updated - old).abs());
            // Order 4: discard below the threshold.
            if updated >= self.cue.threshold {
                self.value[n] = updated;
                self.active.push(n as u32);
            } else {
                self.value[n] = 0.0;
            }
        }
        max_change
    }
}

#[test]
#[ignore = "study: run by name"]
fn field_split_serial_job_timing() {
    let dir =
        std::path::PathBuf::from(std::env::var("FIELD_SPLIT_SAVE").expect("FIELD_SPLIT_SAVE"));
    let read = |prefix: &str| {
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.file_name().unwrap().to_str().unwrap().starts_with(prefix))
            .unwrap();
        std::fs::read(path).unwrap()
    };
    let world = cubarium_voxel::World::load(&read("world-")).unwrap();
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora-"), &world).unwrap();
    let fauna = crate::Fauna::load(&read("fauna-")).unwrap();
    let view = world.view();
    let fv = flora.view();
    let animals = fauna.view();
    let mut senses = Senses::with_cue(fauna.config().cue);
    let mut scent = crate::scent::ScentField::default();
    for _ in 0..3 {
        for (name, field) in [
            ("detritus", &mut senses.field),
            ("fungal", &mut senses.fungal),
            ("film", &mut senses.film),
        ] {
            let mut split = field.clone();
            let at = std::time::Instant::now();
            field.serial_update(&view, &fv);
            eprintln!("{name}: {:?}", at.elapsed());
            let at = std::time::Instant::now();
            split.update_with_threads(&view, &fv, 7);
            eprintln!("{name} split t7: {:?}", at.elapsed());
            assert_eq!(bytes(field), bytes(&split));
        }
        let at = std::time::Instant::now();
        scent.update(&view, &fv, animals.animals, fauna.config());
        eprintln!("scent: {:?}", at.elapsed());
    }
}
