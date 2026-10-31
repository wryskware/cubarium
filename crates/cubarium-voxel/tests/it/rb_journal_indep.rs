//! Independent RB-JOURNAL contracts. Expectations come from cell differences and
//! explicit brick geometry, never from the implementation's marking helpers.

use std::collections::BTreeSet;

use cubarium_voxel::water;
use cubarium_voxel::water_journal::{TileChanges, WaterJournal};
use cubarium_voxel::{Command, Config, Material, Pipes, Topology, WaterLend, WaterSleep, World};

fn config(topology: Topology, pipes: bool) -> Config {
    Config {
        width: 32,
        height: 24,
        depth: 24,
        topology,
        seed: 0x5eed,
        voxel_m: 0.125,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        water_substeps: 2,
        free_transfer_cap: 0.25,
        free_flow_deadband: 0.0,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        water_sleep: WaterSleep {
            enabled: false,
            ..WaterSleep::default()
        },
        pipes: Pipes {
            enabled: pipes,
            max_steps: 2,
            ..Pipes::default()
        },
        ..Config::default()
    }
}

fn pour(w: &mut World, x: u32, y: u32, z: u32, cells: f64) {
    w.apply(Command::AddWater {
        x: i64::from(x),
        y,
        z,
        volume_m3: cells * w.config().voxel_volume(),
    });
}

fn values(w: &World) -> [Vec<u64>; 2] {
    let v = w.view();
    [
        v.free.iter().map(|f| f.to_bits()).collect(),
        (0..v.free.len()).map(|i| v.pore(i).to_bits()).collect(),
    ]
}

struct Reader {
    keys: [(u64, u64); 2],
    values: [Vec<u64>; 2],
}

impl Reader {
    fn new(w: &World) -> Self {
        Self {
            keys: [w.free_water_key(), w.soil_water_key()],
            values: values(w),
        }
    }

    fn read(&mut self, w: &World) -> [usize; 2] {
        let v = w.view();
        let answers = [
            v.free_water_changes_since(self.keys[0]),
            v.soil_water_changes_since(self.keys[1]),
        ];
        let after = values(w);
        let c = w.config();
        let mut counts = [0; 2];
        for (channel, answer) in answers.into_iter().enumerate() {
            let ch = answer.expect("a reader within the retained history must have an answer");
            let bricks: BTreeSet<_> = ch.iter().collect();
            assert_eq!(bricks.len(), ch.len(), "iter lists each brick once");
            for (i, (&old, &new)) in self.values[channel].iter().zip(&after[channel]).enumerate() {
                if old == new {
                    continue;
                }
                counts[channel] += 1;
                let (x, y, z) = c.coords(i);
                let mut cells = vec![(x, y, z)];
                // Independent arithmetic oracle: x wraps; only a torus wraps in z.
                cells.extend([
                    ((x + c.width - 1) % c.width, y, z),
                    ((x + 1) % c.width, y, z),
                ]);
                if z > 0 {
                    cells.push((x, y, z - 1));
                } else if c.topology == Topology::Torus {
                    cells.push((x, y, c.depth - 1));
                }
                if z + 1 < c.depth {
                    cells.push((x, y, z + 1));
                } else if c.topology == Topology::Torus {
                    cells.push((x, y, 0));
                }
                if y > 0 {
                    cells.push((x, y - 1, z));
                }
                if y + 1 < c.height {
                    cells.push((x, y + 1, z));
                }
                for (nx, ny, nz) in cells {
                    assert!(
                        bricks.contains(&(nx / 8, ny / 8, nz / 8)),
                        "channel {channel}: changed ({x},{y},{z}) needs brick of ({nx},{ny},{nz})"
                    );
                    assert!(ch.chunk_contains(16, nx / 16, ny / 16, nz / 16));
                }
            }
            self.keys[channel] = ch.key();
        }
        self.values = after;
        counts
    }
}

#[test]
fn serial_pour_records_the_write_before_any_tick() {
    let mut w = World::empty(config(Topology::Ring, false));
    water::begin(&mut w);
    let mut reader = Reader::new(&w);
    pour(&mut w, 0, 8, 0, 0.75);
    assert!(reader.read(&w)[0] > 0, "the isolated serial write must run");
}

fn exchange_case(threads: usize, pipes: bool) {
    let mut w = World::empty(config(Topology::Torus, pipes));
    water::begin(&mut w);
    pour(&mut w, 0, 1, 8, 0.9);
    let mut reader = Reader::new(&w);
    water::exchange(&mut w, threads);
    assert!(reader.read(&w)[0] >= 2, "donor and receiver must change");
    assert!(
        w.view().free[w.config().index(31, 1, 8)] > 0.0,
        "flow crosses the x seam"
    );
    if pipes {
        let (qx, qz, _) = w.pipe_faces();
        assert!(
            qx.iter().chain(qz).any(|q| *q != 0.0),
            "the pipe path really runs"
        );
    }
}

#[test]
fn serial_exchange_records_its_commit() {
    exchange_case(1, false);
}

#[test]
#[cfg(feature = "parallel")]
fn parallel_exchange_records_its_commit() {
    exchange_case(3, false);
}

#[test]
fn pipes_record_their_apply_without_other_phases() {
    exchange_case(1, true);
}

#[test]
fn infiltration_records_both_sides_of_the_transfer() {
    for threads in [1, 3] {
        let c = config(Topology::Ring, false);
        let mut materials = vec![Material::Air; c.cells()];
        for z in 0..c.depth {
            for x in 0..c.width {
                materials[c.index(i64::from(x), 0, z)] = Material::Bedrock;
                for y in 1..=8 {
                    materials[c.index(i64::from(x), y, z)] = Material::Soil;
                }
            }
        }
        let mut w = World::from_terrain(c, materials).unwrap();
        water::begin(&mut w);
        pour(&mut w, 0, 9, 0, 0.8);
        let mut reader = Reader::new(&w);
        water::infiltrate(&mut w, 1.0, threads);
        let changed = reader.read(&w);
        assert!(
            changed[0] > 0 && changed[1] > 0,
            "both transfer endpoints must change"
        );
    }
}

fn journal(c: &Config) -> WaterJournal {
    let mut j = WaterJournal::default();
    j.fit(c);
    j
}

fn bricks(ch: &TileChanges) -> BTreeSet<(u32, u32, u32)> {
    ch.iter().collect()
}

#[test]
fn seam_neighbours_and_ring_walls_have_exact_bricks() {
    for topology in [Topology::Ring, Topology::Torus] {
        // Partial last bricks make wrapping distinguishable from brick-index modulo.
        let c = Config {
            width: 26,
            height: 17,
            depth: 25,
            ..config(topology, false)
        };
        let j = journal(&c);
        for (x, z) in [(0, 0), (25, 24)] {
            let key = j.key();
            j.mark_cell(c.index(i64::from(x), 3, z));
            let ch = j.changes_since(key).unwrap();
            let bx = x / 8;
            let bz = z / 8;
            let mut expected = BTreeSet::from([(bx, 0, bz), (3 - bx, 0, bz)]);
            if topology == Topology::Torus {
                expected.extend([(bx, 0, 3 - bz)]);
            } else if z == 24 {
                // The final partial brick's inward neighbour is row 23.
                expected.extend([(bx, 0, 2)]);
            }
            if x == 25 {
                // x=24 remains in its partial edge brick; no extra x brick.
                assert!(ch.contains_cell(24, 3, z));
            }
            if topology == Topology::Torus && z == 24 {
                expected.extend([(bx, 0, 2)]);
            }
            assert_eq!(bricks(&ch), expected, "{topology:?}, ({x},3,{z})");
            let chunks: BTreeSet<_> = expected
                .iter()
                .map(|&(x, y, z)| (x / 2, y / 2, z / 2))
                .collect();
            for cy in 0..2 {
                for cz in 0..2 {
                    for cx in 0..2 {
                        assert_eq!(
                            ch.chunk_contains(16, cx, cy, cz),
                            chunks.contains(&(cx, cy, cz))
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn sixty_four_seals_are_retained_but_sixty_five_are_not() {
    let c = config(Topology::Ring, false);
    let j = journal(&c);
    let oldest = j.key();
    let mut previous = oldest;
    for version in 1..=65 {
        j.mark_cell(c.index(3, 3, 3));
        let answer = j.changes_since(previous).unwrap();
        assert_eq!(
            answer.key().1,
            oldest.1 + version,
            "exactly one seal per marked query"
        );
        previous = answer.key();
        assert_eq!(
            j.changes_since(oldest).is_some(),
            version <= 64,
            "age {version}"
        );
    }
    let now = j.key();
    assert!(
        j.changes_since((now.0, now.1 + 1)).is_none(),
        "future version"
    );
    for _ in 0..70 {
        assert_eq!(j.key(), now, "reads without marks must not consume history");
    }
    assert!(j.changes_since((now.0, now.1 - 64)).is_some());
}

#[test]
fn dense_starts_one_brick_after_exactly_one_quarter() {
    let c = Config {
        width: 32,
        height: 16,
        depth: 16,
        ..config(Topology::Ring, false)
    };
    let j = journal(&c); // 4 * 2 * 2 = 16 bricks.
    let start = j.key();
    for x in [3, 11, 19, 27] {
        j.mark_cell(c.index(x, 3, 3));
        let ch = j.changes_since(start).unwrap();
        assert!(!ch.is_dense(), "{} / 16 is at most one quarter", ch.len());
    }
    assert_eq!(j.changes_since(start).unwrap().len(), 4);
    j.mark_cell(c.index(3, 11, 3));
    let ch = j.changes_since(start).unwrap();
    assert_eq!(ch.len(), 5);
    assert!(ch.is_dense(), "5 / 16 is strictly more than one quarter");
    j.mark_all();
    let all = j.changes_since(ch.key()).unwrap();
    assert_eq!(all.iter().count(), 16);
    assert!(all.is_dense());
}

#[test]
fn readers_keep_independent_cursors_and_unions() {
    let c = config(Topology::Ring, false);
    let j = journal(&c);
    let slow = j.key();
    j.mark_cell(c.index(3, 3, 3));
    let a = j.changes_since(slow).unwrap();
    j.mark_cell(c.index(19, 19, 19));
    let b = j.changes_since(a.key()).unwrap();
    assert_eq!(bricks(&a), BTreeSet::from([(0, 0, 0)]));
    assert_eq!(bricks(&b), BTreeSet::from([(2, 2, 2)]));
    let union = j.changes_since(slow).unwrap();
    assert_eq!(
        bricks(&union),
        bricks(&a).union(&bricks(&b)).copied().collect()
    );
    assert_eq!(
        j.changes_since(slow).unwrap(),
        union,
        "queries do not consume another reader's history"
    );
    assert!(j.changes_since(union.key()).unwrap().is_empty());
}

fn invalidation_fixture() -> World {
    let mut w = World::empty(config(Topology::Ring, false));
    water::begin(&mut w);
    w
}

fn assert_new_identity(w: &World, mut other: World) {
    let keys = [w.free_water_key(), w.soil_water_key()];
    // Refit first: an unfitted clone alone would mask a copied identity defect.
    water::begin(&mut other);
    assert!(
        other.free_water_changes_since(keys[0]).is_none(),
        "new free water identity"
    );
    assert!(
        other.soil_water_changes_since(keys[1]).is_none(),
        "new soil water identity"
    );
    assert_ne!(other.free_water_key().0, keys[0].0);
    assert_ne!(other.soil_water_key().0, keys[1].0);
}

#[test]
fn clone_invalidates_both_keys_after_refit() {
    let w = invalidation_fixture();
    assert_new_identity(&w, w.clone());
}

#[test]
fn decode_invalidates_both_keys_after_refit() {
    let w = invalidation_fixture();
    assert_new_identity(&w, World::load(&w.save()).unwrap());
}

#[test]
fn replacement_and_refit_invalidate_even_equal_sized_channels() {
    let c = config(Topology::Ring, false);
    let mut j = journal(&c);
    let key = j.key();
    j.mark_all();
    j.reset();
    assert!(
        j.changes_since(key).is_none(),
        "replacement invalidates even an equal-sized channel"
    );
    let changed_shape = Config {
        height: c.height + 1,
        ..c
    };
    let key = j.key();
    j.fit(&changed_shape);
    assert!(j.changes_since(key).is_none(), "refit invalidates");
}

#[test]
fn lent_read_copies_cannot_answer_deltas_and_restore_preserves_live_keys() {
    let mut w = World::empty(config(Topology::Torus, false));
    water::begin(&mut w);
    let mut copy = w.clone_for_read();
    let mut lend = WaterLend::default();
    for t in 0..3 {
        pour(&mut w, 3 + t, 1, 3, 0.4);
        let mut reader = Reader::new(&w);
        let digest = w.water_digest();
        copy.take_readable_from(&mut w, &mut lend);
        let view = copy.view();
        assert!(
            view.free_water_changes_since(view.free_water_key().unwrap())
                .is_none()
        );
        assert!(
            view.soil_water_changes_since(view.soil_water_key().unwrap())
                .is_none()
        );
        w.restore_water_from(&copy, &mut lend, 1);
        assert_eq!(w.water_digest(), digest);
        assert_eq!(reader.read(&w), [0, 0]);
        assert_eq!([w.free_water_key(), w.soil_water_key()], reader.keys);
        w.advance_tick();
    }
}

#[test]
fn bounded_commands_and_phases_cover_two_reader_rates() {
    let mut rng = 0x6a09_e667_f3bc_c909u64;
    for (topology, threads, pipes) in [
        (Topology::Ring, 1, false),
        (Topology::Torus, 3, false),
        (Topology::Ring, 3, true),
        (Topology::Torus, 1, true),
    ] {
        let mut c = config(topology, pipes);
        c.rain_m_per_s = 0.0002;
        c.evaporation_m_per_s = 0.00001;
        c.water_sleep = WaterSleep {
            enabled: true,
            rest_substeps: 2,
            ..WaterSleep::default()
        };
        let mut w = World::empty(c);
        water::begin(&mut w);
        let mut fast = Reader::new(&w);
        let mut slow = Reader::new(&w);
        for tick in 0..8 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let x = (rng % 32) as u32;
            let z = ((rng >> 16) % 24) as u32;
            w.apply(Command::SetMaterial {
                x: i64::from(x),
                y: 1,
                z,
                material: Material::Soil,
            });
            fast.read(&w);
            pour(&mut w, x, 2, z, 0.8);
            fast.read(&w);
            for phase in [water::rain, water::evaporate] {
                phase(&mut w);
                fast.read(&w);
            }
            water::infiltrate(&mut w, 1.0, threads);
            fast.read(&w);
            w.apply(Command::WithdrawPore {
                x: i64::from(x),
                y: 1,
                z,
                volume_m3: 1e-5,
            });
            fast.read(&w);
            w.apply(Command::ChargeAquifer {
                volume_m3: if tick % 2 == 0 { 2.0 } else { -1.5 },
            });
            fast.read(&w);
            water::fall(&mut w, threads);
            fast.read(&w);
            water::exchange(&mut w, threads);
            fast.read(&w);
            water::drain(&mut w, threads);
            fast.read(&w);
            water::water_table(&mut w, threads);
            fast.read(&w);
            w.apply(Command::SetMaterial {
                x: i64::from(x),
                y: 1,
                z,
                material: Material::Air,
            });
            fast.read(&w);
            if tick % 2 == 1 {
                slow.read(&w);
            }
            w.advance_tick();
        }
        slow.read(&w);
    }
}
