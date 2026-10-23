//! **WRAP-CORE, the independent test-author pass** (`design/wrap-both-ways-plan-2026-10-23.md`
//! §2.2–2.4, §5.1 CORE). Twins of the implementer's `tests/torus.rs` built another way: every
//! translated world here is built from scratch with its terrain and pours moved by hand (not
//! through `fixture::rolled`), a lake's level is worked out by hand from its basin, a dug world's
//! sky is compared with the same world built fresh (not with a lap-shifted march), and saves are
//! stepped after loading, not only compared.
//!
//! Small bedrock fixtures (`fixture::terrain`: no soil, no rain, no evaporation, so water has
//! no source or sink but what a test pours), one thread, a few hundred ticks at most, a debug
//! build (`debug_assert!` on `Config::index` catches a `z = depth` that slips through).

use cubarium_voxel::fixture;
use cubarium_voxel::savedoc;
use cubarium_voxel::{CellEdit, Command, Config, Material, TORUS_MIN_DEPTH, Topology, World};

/// Water in column `(x, z)`, cells.
fn column(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    (0..w.config().height).map(|y| v.free_at(x, y, z)).sum()
}

/// All free water, cells: with no source or sink, what was poured.
fn free_total(w: &World) -> f64 {
    w.view().free.iter().sum()
}

/// Shortest distance from `a` to `b` round an axis of `n`.
fn ring_dist(a: u32, b: u32, n: u32) -> u32 {
    let d = a.abs_diff(b);
    d.min(n - d)
}

/// The corner of both seams is no different from the middle of the world: six cells poured
/// at `(0, 0)` of a flat torus spread exactly as six poured at `(4, 5)`, column for column,
/// reaching the diagonal neighbour `(w-1, d-1)` only through both seams; nothing is lost on the
/// way (the free water itself, not only the ledger). On the ring twin the same pour is against
/// the front wall and nothing reaches the back row as it reaches row 1.
/// Catches: a seam face or the corner left out of the exchange or the pipes, a `-z` neighbour
/// of row 0 read as `NONE` (the ring's), flow lost or doubled through a seam face.
#[test]
fn a_pour_on_the_corner_spreads_as_one_in_the_middle() {
    let (w, h, d) = (8u32, 8u32, 10u32);
    let (sx, sz) = (4i64, 5u32);
    let mut corner = fixture::flat(fixture::torus(w, h, d), 1);
    let mut middle = fixture::flat(fixture::torus(w, h, d), 1);
    let mut ring = fixture::flat(fixture::ring(w, h, d), 1);
    fixture::pour(&mut corner, 0, 0, 6.0);
    fixture::pour(&mut middle, sx, sz, 6.0);
    fixture::pour(&mut ring, 0, 0, 6.0);
    for tick in 0..30 {
        for world in [&mut corner, &mut middle, &mut ring] {
            world.step_with(1);
            let f = free_total(world);
            assert!((f - 6.0).abs() < 1e-9, "tick {tick}: {f} cells of the 6 poured");
            assert!(world.view().water_residual().abs() < 1e-9, "tick {tick}: the ledger does not close");
        }
    }
    for z in 0..d {
        for x in 0..w {
            let a = column(&corner, i64::from(x), z);
            let b = column(&middle, i64::from(x) + sx, (z + sz) % d);
            assert!((a - b).abs() < 1e-9 * 6.0, "column ({x}, {z}): {a} at the corner against {b} in the middle");
        }
    }
    let diagonal = column(&corner, i64::from(w) - 1, d - 1);
    assert!(diagonal > 1e-3, "nothing reached ({}, {}) across both seams: {diagonal}", w - 1, d - 1);
    assert!(
        column(&ring, 0, d - 1) < 0.5 * column(&ring, 0, 1),
        "the ring's back row is a world away from its front, not a neighbour"
    );
}

/// Ground for the rolled test: a trough whose lowest column `(7, 0)` sits on the `z` seam,
/// rising twice as steeply in `x` as in `z` (so an `x`/`z` swap shows), and one rock pillar.
fn trough(w: u32, d: u32) -> impl Fn(u32, u32) -> u32 {
    move |x, z| {
        if (x, z) == (3, 4) {
            return 9;
        }
        (1 + (2 * ring_dist(x, 7, w) + ring_dist(z, 0, d)) / 2).min(7)
    }
}

/// A torus world and the same world translated by `(4, 6)` across both seams, each built from
/// its own terrain and pours, step to translated states: the water to rounding (the sums may
/// run in another order), every face's sky bit for bit. The roll is half the depth, so the
/// flow down onto the seam row in one is a flow across the middle in the other.
/// Catches: a seam face handled to first order (the pipes' line fit not read across the seam),
/// a seam limiter or spill that differs from the interior, a sun march that stops or clips at a
/// `z` end, any absolute-position dependence on a torus.
#[test]
fn a_world_built_translated_steps_translated() {
    let (w, h, d) = (10u32, 12u32, 12u32);
    let (dx, dz) = (4u32, 6u32);
    let g = trough(w, d);
    let mut cfg = fixture::torus(w, h, d);
    // Flux centring on (θ < 1), so every face's flow reads its in-line neighbours' and a seam
    // face that does not read them across the seam differs from its translate in the middle.
    cfg.pipes.theta = 0.7;
    let mut a = fixture::terrain(cfg.clone(), &g);
    let mut b = fixture::terrain(cfg.clone(), |x, z| g((x + w - dx) % w, (z + d - dz) % d));
    let pours = [(2u32, 9u32, 3.0), (7, 3, 3.0)];
    for &(x, z, cells) in &pours {
        fixture::pour(&mut a, i64::from(x), z, cells);
        fixture::pour(&mut b, i64::from((x + dx) % w), (z + dz) % d, cells);
    }
    let at = |x: u32, y: u32, z: u32| cfg.index(i64::from(x), y, z);
    for z in 0..d {
        for x in 0..w {
            for y in 0..h {
                let (ma, mb) = (a.view().material_at(i64::from(x), y, z), b.view().material_at(i64::from(x + dx), y, (z + dz) % d));
                assert_eq!(ma, mb, "the two worlds are not translates at ({x}, {y}, {z})");
            }
        }
    }
    for _ in 0..60 {
        a.step_with(1);
        b.step_with(1);
    }
    let total = free_total(&a);
    assert!((total - 6.0).abs() < 1e-9 && (free_total(&b) - 6.0).abs() < 1e-9);
    assert!(column(&a, 7, 0) > 0.1, "the water never ran down to the seam row: {}", column(&a, 7, 0));
    let (fa, fb) = (a.view().free.to_vec(), b.view().free.to_vec());
    let (va, vb) = (a.view(), b.view());
    for z in 0..d {
        for x in 0..w {
            let (bx, bz) = ((x + dx) % w, (z + dz) % d);
            for y in 0..h {
                let (qa, qb) = (fa[at(x, y, z)], fb[at(bx, y, bz)]);
                assert!((qa - qb).abs() <= 1e-9 * total, "water at ({x}, {y}, {z}): {qa} against its translate {qb}");
                if y + 1 < h {
                    let (sa, sb) = (va.sky_visibility(i64::from(x), y, z), vb.sky_visibility(i64::from(bx), y, bz));
                    assert_eq!(sa.to_bits(), sb.to_bits(), "sky at ({x}, {y}, {z}): {sa} against its translate {sb}");
                }
            }
        }
    }
}

/// The pit across both seams: columns `x ∈ {23, 0}` × `z ∈ {30, 31, 0, 1}` of a 24 × 32 torus
/// whose ground fills rows `0..=5`. The `z ∈ {30, 31}` half (deep) is floored at row 2, the
/// `z ∈ {0, 1}` half (shallow) at row 3, so the halves meet across the `z` seam (31 | 0) and
/// each straddles the `x` seam (23 | 0). A few rock pillars stand round it. The world is big
/// enough that a dig's sky cone is a small part of it (so the sky memo follows the cone rather
/// than clearing) and less deep than the depth (so the cone has a `z` extent to get wrong).
const PIT_W: u32 = 24;
const PIT_D: u32 = 32;
const PIT_X: [u32; 2] = [PIT_W - 1, 0];
const DEEP_Z: [u32; 2] = [PIT_D - 2, PIT_D - 1];
const SHALLOW_Z: [u32; 2] = [0, 1];
const PILLARS: [(u32, u32); 4] = [(1, 2), (7, 5), (2, 29), (20, 16)];
const GROUND: u32 = 5;

/// The finished pit's ground row in column `(x, z)`.
fn pit_ground(x: u32, z: u32) -> u32 {
    if PIT_X.contains(&x) && DEEP_Z.contains(&z) {
        2
    } else if PIT_X.contains(&x) && SHALLOW_Z.contains(&z) {
        3
    } else if PILLARS.contains(&(x, z)) {
        8
    } else {
        GROUND
    }
}

fn pit_config(sleep: bool) -> Config {
    let mut c = fixture::torus(PIT_W, 10, PIT_D);
    c.water_sleep.enabled = sleep;
    c
}

/// The world with only the deep half of the pit, built so (no edits).
fn deep_half(config: Config) -> World {
    fixture::terrain(config, |x, z| if PIT_X.contains(&x) && SHALLOW_Z.contains(&z) { GROUND } else { pit_ground(x, z) })
}

/// Dig the shallow half, rows 4..=5 of its 2 × 2 columns, in one batch: the cells changed.
fn dig_shallow_half(world: &mut World) -> usize {
    let mut edits: Vec<CellEdit> = Vec::new();
    for x in PIT_X {
        for z in SHALLOW_Z {
            for y in (pit_ground(x, z) + 1)..=GROUND {
                edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Air });
            }
        }
    }
    world.apply_batch(&edits).changed
}

/// Digging the pit's shallow half, across the `x` seam, opens sky to the deep half's floor and
/// walls across the `z` seam, columns the dig never touched. With the memo full before the dig,
/// the world afterwards answers every face, bit for bit, as the same pit built fresh does.
/// Catches: an edit's sky cone clipped at a `z` end or wrapped only in `x` (the deep half's
/// faces keep their stale memo), a cone over the `x` seam taken as a hull the wrong way round.
#[test]
fn a_dig_across_both_seams_leaves_the_sky_of_a_world_built_dug() {
    let mut dug = deep_half(pit_config(false));
    let c = dug.config().clone();
    let mut before = Vec::with_capacity(c.cells());
    for i in 0..c.cells() {
        let (x, y, z) = c.coords(i);
        before.push(dug.view().sky_visibility(i64::from(x), y, z)); // fills the memo
    }
    assert_eq!(dig_shallow_half(&mut dug), 2 * 2 * 2);
    let fresh = fixture::terrain(pit_config(false), pit_ground);
    assert_eq!(dug.view().material, fresh.view().material, "the dug world is not the fresh one");
    let (vd, vf) = (dug.view(), fresh.view());
    let mut untouched_changed = 0;
    for i in 0..c.cells() {
        let (x, y, z) = c.coords(i);
        let (sd, sf) = (vd.sky_visibility(i64::from(x), y, z), vf.sky_visibility(i64::from(x), y, z));
        assert_eq!(sd.to_bits(), sf.to_bits(), "face ({x}, {y}, {z}): {sd} after the dig against {sf} built dug");
        if sf.to_bits() != before[i].to_bits() && !(PIT_X.contains(&x) && SHALLOW_Z.contains(&z)) {
            untouched_changed += 1;
        }
    }
    assert!(untouched_changed > 0, "the dig changed no face outside its own columns, so the memo was never at risk");
}

/// Water in that pit comes to rest as one lake across both seams at the level its basin gives:
/// 8 cells over four columns floored at row 3 and four at row 4 stand at `L` with
/// `4·(L − 3) + 4·(L − 4) = 8`, `L = 4.5`, so each deep column holds 1.5 and each shallow 0.5.
/// It is poured all on the `x = 23` side and the shallow cells only at the far end, so it must
/// cross the `x` seam and the `z` seam to get there. Settled, the lake sleeps; a shower wakes it,
/// and the ledger closes throughout.
/// Catches: a lake that settles at two levels either side of a seam (a seam face that stops
/// conducting at rest, or a sleeping column that does not wake its neighbour across the seam),
/// water stranded or lost at the seam.
#[test]
fn a_lake_across_both_seams_levels_at_its_basin_level_then_sleeps_and_wakes() {
    let mut world = deep_half(pit_config(true));
    dig_shallow_half(&mut world);
    // Deep columns on the x = 23 side to the brim of the ground (rows 3..=5), shallow ones a cell.
    fixture::pour(&mut world, i64::from(PIT_X[0]), DEEP_Z[0], 3.0);
    fixture::pour(&mut world, i64::from(PIT_X[0]), DEEP_Z[1], 3.0);
    fixture::pour(&mut world, i64::from(PIT_X[0]), SHALLOW_Z[0], 1.0);
    fixture::pour(&mut world, i64::from(PIT_X[0]), SHALLOW_Z[1], 1.0);
    for tick in 0..400 {
        world.step_with(1);
        assert!(world.view().water_residual().abs() < 1e-9, "tick {tick}: the ledger does not close");
    }
    // A wrong level is off by 0.25 cells or more (all on one side) and two levels differ by
    // the pour's imbalance; 1e-3 of a cell is rest to well inside either.
    for x in PIT_X {
        for (zs, want) in [(DEEP_Z, 1.5), (SHALLOW_Z, 0.5)] {
            for z in zs {
                let held = column(&world, i64::from(x), z);
                assert!((held - want).abs() < 1e-3, "pit column ({x}, {z}) holds {held}, the level gives {want}");
            }
        }
    }
    assert!((free_total(&world) - 8.0).abs() < 1e-9);
    let rested = world.water_sleep_stats();
    for _ in 0..20 {
        world.step_with(1);
    }
    let asleep = world.water_sleep_stats();
    assert!(asleep.asleep > rested.asleep && asleep.sleeps > 0, "the settled seam lake never slept: {asleep:?}");
    let pulse = 0.1 * f64::from(PIT_W * PIT_D) * world.config().cell_area() * world.config().voxel_m;
    assert!(world.apply(Command::RainPulse { volume_m3: pulse }) > 0.0);
    for _ in 0..5 {
        world.step_with(1);
    }
    let woken = world.water_sleep_stats();
    assert!(woken.wakes > asleep.wakes, "the shower woke nothing: {woken:?}");
    assert!(world.view().water_residual().abs() < 1e-9);
}

/// A square world saved as a ring loads as a ring: the topology is never read off
/// `width == depth`. The loaded world steps exactly as the one saved, and its pour against the
/// front wall never reaches the back row as a neighbour would.
#[test]
fn a_square_ring_saves_and_loads_as_a_ring() {
    let mut ring = fixture::flat(fixture::ring(8, 8, 8), 1);
    fixture::pour(&mut ring, 3, 0, 4.0);
    ring.step_with(1);
    let mut back = World::load(&ring.save()).unwrap();
    assert_eq!(back.config().topology, Topology::Ring);
    for _ in 0..20 {
        ring.step_with(1);
        back.step_with(1);
    }
    assert_eq!(back.view().free, ring.view().free, "the loaded ring steps differently");
    assert!(column(&back, 3, 7) < 0.5 * column(&back, 3, 1), "the loaded square ring wraps in z");
}

/// A torus saved mid-flow (water still crossing the `z` seam, so the seam face carries flow)
/// loads as a torus and goes on stepping exactly as the world it was saved from.
/// Catches: a load path that rebuilds its neighbour tables or the water grid before the
/// topology is read, or that drops the seam face's flow from the save.
#[test]
fn a_torus_saved_mid_flow_loads_and_steps_on_as_a_torus() {
    let mut torus = fixture::flat(fixture::torus(8, 8, 6), 1);
    fixture::pour(&mut torus, 3, 0, 4.0);
    for _ in 0..3 {
        torus.step_with(1);
    }
    assert!(column(&torus, 3, 5) > 0.0, "nothing is crossing the seam when it is saved");
    let mut back = World::load(&torus.save()).unwrap();
    assert_eq!(back.config().topology, Topology::Torus);
    for _ in 0..20 {
        torus.step_with(1);
        back.step_with(1);
    }
    assert_eq!(back.view().free, torus.view().free, "the loaded torus steps differently");
}

/// A config document with no `topology` key (every save before WRAP-CORE, and every ring
/// since) reads as a ring, even square; one with the key keeps it. This is the reader
/// `World::load` uses, over the default config.
#[test]
fn a_config_document_without_the_key_reads_as_a_ring() {
    let square_ring = fixture::ring(16, 8, 16);
    let doc = savedoc::to_doc(&square_ring);
    assert!(!doc.windows(8).any(|w| w == b"topology"), "a ring's document names a topology");
    let (read, _) = savedoc::from_doc_skipping::<Config>(&doc, &Config::default(), cubarium_voxel::config::SKIPPED_FIELDS).unwrap();
    assert_eq!(read.topology, Topology::Ring);
    assert_eq!((read.width, read.depth), (16, 16));
    let torus = fixture::torus(16, 8, 16);
    let (read, _) = savedoc::from_doc_skipping::<Config>(&savedoc::to_doc(&torus), &Config::default(), cubarium_voxel::config::SKIPPED_FIELDS).unwrap();
    assert_eq!(read.topology, Topology::Torus);
}

/// Every torus shallower than the floor is refused, however it arrives (a config, a `[world]`
/// table); every ring that shallow is fine; and at the floor every column's four neighbours are
/// four different columns, the floor's stated reason.
#[test]
fn a_torus_below_the_floor_is_refused_and_a_ring_is_not() {
    assert!(TORUS_MIN_DEPTH >= 3, "a depth of 2 makes a column's -z and +z neighbour one column");
    for depth in 1..TORUS_MIN_DEPTH {
        assert!(fixture::torus(8, 8, depth).validate().is_err(), "a torus {depth} deep was accepted");
        fixture::ring(8, 8, depth).validate().unwrap();
        let mut table = toml::Table::new();
        table.insert("topology".into(), toml::Value::String("torus".into()));
        table.insert("depth".into(), toml::Value::Integer(i64::from(depth)));
        let from_table = cubarium_voxel::world_config_from_table(table);
        assert!(from_table.is_err() || from_table.unwrap().validate().is_err(), "a [world] torus {depth} deep was accepted");
    }
    let floor = fixture::torus(5, 8, TORUS_MIN_DEPTH);
    floor.validate().unwrap();
    let wrap = floor.wrap();
    for col in 0..wrap.columns() {
        let n = wrap.neighbours4(col);
        let mut sorted = n;
        sorted.sort_unstable();
        assert!(sorted.windows(2).all(|p| p[0] != p[1]), "column {col}'s neighbours repeat: {n:?}");
        assert!(!n.contains(&col), "column {col} neighbours itself: {n:?}");
    }
}
