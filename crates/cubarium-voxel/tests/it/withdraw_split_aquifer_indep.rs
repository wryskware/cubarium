//! PAR-START independent test pass: `World::withdraw_pores_below` (the batch split by soil
//! column over the water pool) against `World::withdraw_pores` (the serial batch) where
//! the shared aquifer decides the outcome.
//!
//! The law: the split batch leaves the same receipts, books and world as the serial batch,
//! to the bit, at any thread count. A saturated row's draw comes from the one aquifer, and
//! a draw the aquifer cannot fill lowers the saturated zone for every later entry, so the
//! split may only run when no draw can come up short. These cases sit the aquifer on both
//! sides of the split's guard (half the batch's ask) and on the point where the serial
//! batch runs it short by rounding alone (a batch asking exactly the whole aquifer, its last
//! ask under half an ulp of the running draw). Expectations are the serial batch's own
//! result; the fixture checks only say which regime each case is in.

use cubarium_voxel::{Command, Config, Material, World};

const THREADS: [usize; 3] = [2, 3, 8];

/// A 6 x 5 soil slab, rows 1..=7, every cell at its own wetness; two columns hold a rock
/// row at y = 4 (two soil runs each), one column has no soil at all. A water table holds the
/// lowest rows saturated. One step fits the change journals.
fn slab() -> World {
    let (width, depth) = (6u32, 5u32);
    let config = Config {
        width,
        height: 10,
        depth,
        voxel_m: 0.25,
        seed: 3,
        rain_m_per_s: 0.0,
        aquifer_porosity: 1.0,
        initial_aquifer_head_m: 0.8,
        ..Config::default()
    };
    let mut w = World::empty(config.clone());
    let cap = config.materials.pore_capacity(Material::Soil) * config.voxel_volume();
    let mut k = 0u32;
    for z in 0..depth {
        for x in 0..width as i64 {
            if (x, z) == (5, 0) {
                continue;
            }
            for y in 1..=7u32 {
                k += 1;
                let wet = (k * 53 % 97) as f64 / 96.0;
                if wet > 0.05 {
                    w.apply(Command::AddWater { x, y, z, volume_m3: wet * cap });
                }
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for (x, z) in [(1i64, 1u32), (4, 3)] {
        w.apply(Command::SetMaterial { x, y: 4, z, material: Material::Rock });
    }
    cubarium_voxel::water::water_table(&mut w, 1);
    w.step();
    w
}

fn unit(w: &World) -> f64 {
    let c = w.config();
    c.materials.pore_capacity(Material::Soil) * c.voxel_volume()
}

/// Set the aquifer to exactly `volume_m3`: drain it (a withdrawal takes all there is, so
/// it lands on zero exactly), then charge it from zero.
fn set_aquifer(w: &mut World, volume_m3: f64) {
    let now = w.view().aquifer_m3;
    w.apply(Command::ChargeAquifer { volume_m3: -now });
    assert_eq!(w.view().aquifer_m3, 0.0, "fixture: the aquifer drained to zero");
    w.apply(Command::ChargeAquifer { volume_m3 });
    assert_eq!(w.view().aquifer_m3.to_bits(), volume_m3.to_bits(), "fixture: the aquifer set exactly");
}

/// A small fixed-seed generator (no dependency): xorshift64*.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }
}

/// The soil cells under the saturated floor (`y < sat_rows`, rows 1 and up), every column.
fn saturated_cells(w: &World) -> Vec<usize> {
    let c = w.config();
    let sat = w.view().soil().expect("fixture: soil").sat_rows();
    let mut v = Vec::new();
    for y in 1..sat {
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                if w.view().material_at(x, y, z) == Material::Soil {
                    v.push(c.index(x, y, z));
                }
            }
        }
    }
    v
}

/// Run the serial batch and the split one (forced to fan out from one entry) on copies of
/// `start` and require them equal: receipts to the bit, the aquifer, the saturated floor,
/// the ledger, the whole world, and the world a step later. Returns the serial world.
fn same_as_serial(label: &str, start: &World, cells: &[(usize, f64)]) -> (World, Vec<f64>) {
    let mut serial = start.clone();
    let before = serial.view().ledger.transpiration_out;
    let mut want = Vec::new();
    serial.withdraw_pores(cells, &mut want);
    assert_eq!(want.len(), cells.len());
    // The books: what the batch gave, summed in entry order, is what transpiration took.
    let mut total = 0.0;
    for (&(i, v), &g) in cells.iter().zip(&want) {
        if v.is_finite() && v >= 0.0 && i < start.config().cells() {
            total += g;
        }
    }
    assert_eq!(
        serial.view().ledger.transpiration_out.to_bits(),
        (before + total).to_bits(),
        "{label}: transpiration books the receipts' sum"
    );
    let r0 = start.view().water_residual();
    let r1 = serial.view().water_residual();
    // Water conserved: the residual moves by rounding only (the stores are under a few m3,
    // the receipts' sum under one; 1e-12 m3 is thousands of ulps of either).
    assert!((r1 - r0).abs() < 1e-12, "{label}: the water residual moved {r0} -> {r1}");
    let mut serial_on = serial.clone();
    serial_on.step();
    for threads in THREADS {
        let mut split = start.clone();
        let mut got = Vec::new();
        split.withdraw_pores_below(cells, &mut got, threads, 1);
        assert_eq!(got.len(), want.len(), "{label}, {threads} threads");
        for (k, (&a, &b)) in want.iter().zip(&got).enumerate() {
            assert!(a.to_bits() == b.to_bits(), "{label}, {threads} threads: entry {k} {:?}: serial {a:e}, split {b:e}", cells[k]);
        }
        let (s, p) = (serial.view(), split.view());
        assert_eq!(s.aquifer_m3.to_bits(), p.aquifer_m3.to_bits(), "{label}, {threads} threads: the aquifer");
        assert_eq!(
            s.soil().unwrap().sat_rows(),
            p.soil().unwrap().sat_rows(),
            "{label}, {threads} threads: the saturated floor"
        );
        assert_eq!(s.ledger, p.ledger, "{label}, {threads} threads: the ledger");
        assert!(serial == split, "{label}, {threads} threads: the worlds differ");
        split.step();
        assert!(serial_on == split, "{label}, {threads} threads: the worlds differ a step later");
    }
    (serial, want)
}

/// **A batch asking exactly the whole aquifer comes up short by rounding, and the split
/// steps aside.** Every saturated cell asked under its cap, in shuffled column order, then
/// one more ask on the first cell under half an ulp of the running draw: the asks sum (in
/// entry order) to exactly the aquifer, yet the last finds nothing left, so the serial batch
/// lowers the zone. A guard that let a batch through whenever it asked no more than the
/// aquifer would hand every saturated entry its whole cap here and keep the zone.
#[test]
fn a_batch_asking_the_whole_aquifer_is_short_by_rounding_and_runs_serially() {
    let mut w = slab();
    let sat0 = w.view().soil().unwrap().sat_rows();
    assert!(sat0 >= 2, "fixture: the zone holds soil rows (sat_rows {sat0})");
    let unit = unit(&w);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut cells: Vec<(usize, f64)> = saturated_cells(&w).into_iter().map(|i| (i, unit * (0.5 + 0.4 * rng.unit()))).collect();
    assert!(cells.len() >= 30, "fixture: {} saturated cells", cells.len());
    rng.shuffle(&mut cells);
    let mut asked = 0.0;
    for &(_, v) in &cells {
        asked += v;
    }
    let tiny = asked * 1e-18;
    assert_eq!(asked + tiny, asked, "fixture: the last ask is under half an ulp of the draw");
    cells.push((cells[0].0, tiny));
    set_aquifer(&mut w, asked);
    let (serial, gave) = same_as_serial("whole aquifer", &w, &cells);
    assert!(
        serial.view().soil().unwrap().sat_rows() < sat0,
        "fixture: the serial batch did not run the aquifer short"
    );
    assert!(gave.iter().all(|&g| g > 0.0), "fixture: every ask was paid, from the aquifer or the row");
}

/// **Around the split's guard, the split equals the serial batch**: a shuffled batch over
/// every cell (saturated rows, multi-row layer buckets, both runs of the split columns, rock,
/// air, the soilless column, a cell asked three times far apart, zero and malformed asks)
/// with the aquifer at exactly twice the batch's ask (the guard's edge: serial), one ulp
/// over it (split), well over it (split), a little under (serial), and under what the
/// saturated entries draw (short: the zone falls).
#[test]
fn around_half_the_aquifer_the_split_batch_is_the_serial_batch() {
    let w = slab();
    let sat0 = w.view().soil().unwrap().sat_rows();
    let unit = unit(&w);
    let c = w.config().clone();
    let sat_cells = saturated_cells(&w);
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut cells: Vec<(usize, f64)> = Vec::new();
    for y in 0..9u32 {
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                let r = rng.unit();
                let ask = if r < 0.05 {
                    0.0
                } else if r < 0.08 {
                    f64::NAN
                } else if r < 0.1 {
                    -unit
                } else {
                    2.0 * unit * rng.unit()
                };
                cells.push((c.index(x, y, z), ask));
            }
        }
    }
    cells.push((c.cells() + 3, unit));
    rng.shuffle(&mut cells);
    // A cell of a two-row layer bucket (rows 4 and 5 of an unsplit column), asked three
    // times at three far-apart places in the batch: each later draw sees the earlier ones.
    let shared = c.index(2, 5, 2);
    let n = cells.len();
    for (k, at) in [n / 5, n / 2, 4 * n / 5].into_iter().enumerate() {
        cells.insert(at, (shared, unit * (0.3 + 0.2 * k as f64)));
    }
    let mut asked = 0.0;
    for &(i, v) in &cells {
        if v.is_finite() && v >= 0.0 && i < c.cells() {
            asked += v;
        }
    }
    let sat_set: std::collections::HashSet<usize> = sat_cells.iter().copied().collect();
    let mut sat_draw = 0.0;
    for &(i, v) in &cells {
        if sat_set.contains(&i) && v.is_finite() && v > 0.0 {
            sat_draw += v.min(unit);
        }
    }
    assert!(sat_draw > 0.0, "fixture: the batch asks saturated rows");
    let twice = 2.0 * asked;
    let cases = [
        ("at the guard", twice, false),
        ("an ulp over the guard", f64::from_bits(twice.to_bits() + 1), false),
        ("well over the guard", 5.0 * asked, false),
        ("under the guard", 1.9 * asked, false),
        ("short", 0.6 * sat_draw, true),
    ];
    for (label, aquifer, short) in cases {
        let mut start = w.clone();
        set_aquifer(&mut start, aquifer);
        let (serial, _) = same_as_serial(label, &start, &cells);
        let after = serial.view();
        if short {
            assert!(after.soil().unwrap().sat_rows() < sat0, "fixture: {label}: the zone did not fall");
        } else {
            assert_eq!(after.soil().unwrap().sat_rows(), sat0, "fixture: {label}: the zone fell");
            // The saturated entries drew their whole caps from the aquifer.
            let drop = aquifer - after.aquifer_m3;
            assert!((drop - sat_draw).abs() <= 1e-12 * aquifer, "fixture: {label}: the aquifer gave {drop}, not {sat_draw}");
        }
    }
}
