//! **Grazers reading the ground-cover field** (GROUNDCOVER-3,
//! `design/groundcover-field-plan-2026-10-18.md` §3.5–3.6, §8 D4): the independent test
//! pass on the flora side — the mouth's reach of one stock, the bite, its defence and its
//! books, and the occupancy's dirty list.
//!
//! Expected values are hand arithmetic on settings made in this file (`config`): every layer
//! profile, refuge, defence knob and crown height a test leans on is set here, so no shipped
//! default is read back as an expectation. The floors follow the stand rule the plan points
//! to: each foliage layer keeps `graze_refuge × share × alpha × W`, the stock's foliage is
//! binned into its layers bottom-up, and a bite takes `(1 − defence) × want` capped by what
//! the band holds above its floors.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

use crate::groundcover::{self, CoverStock, FieldCell, FieldRead, GroundCover};
use crate::step::Climate;
use crate::{Command, Flora, FloraConfig, Ground, Site, Species, SpeciesConfig};

/// A one-layer mat (one row over its support).
const MAT: Species = Species::Springturf;
/// A two-layer cushion: 0.7 of its capacity in the row over its support, 0.3 in the next.
const TWO: Species = Species::Stonecushion;
const REFUGE: f64 = 0.4;
const RISE: f64 = 0.25;
const HALF_LIFE_S: f64 = 100.0;
/// The bottom layer's share of the two-layer cushion.
const LOW_SHARE: f64 = 0.7;

/// The field on, cells of 1 m, and every knob the tests lean on set here.
fn config() -> FloraConfig {
    let mut c = FloraConfig { groundcover_field: true, voxel_m: 1.0, ..FloraConfig::default() };
    {
        let m = c.species_mut(MAT);
        m.graze_refuge = REFUGE;
        m.defence_per_bite = RISE;
        m.defence_half_life_s = HALF_LIFE_S;
        // Half a cell tall: its one disc rounds up to the row over the support.
        m.crown_height_m = [0.5, 0.5];
        m.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    }
    {
        let k = c.species_mut(TWO);
        k.graze_refuge = REFUGE;
        k.defence_per_bite = RISE;
        k.defence_half_life_s = HALF_LIFE_S;
        // Two cells tall: the low layer's disc in row +1, the high one's in row +2.
        k.crown_height_m = [2.0, 2.0];
        k.profile = SpeciesConfig::one_stage(vec![
            SpeciesConfig::foliage_layer([0.0, 0.5], 1.0, LOW_SHARE, 0.2),
            SpeciesConfig::foliage_layer([0.5, 1.0], 0.6, 1.0 - LOW_SHARE, 0.2),
        ]);
    }
    for s in [MAT, TWO, Species::Velvetpad] {
        let sc = c.species_mut(s);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
    }
    c
}

/// The cell under test: support face at `y = 2`, so a mat's row is 3 and the cushion's 3, 4.
fn site(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

/// A stock holding `cover` of a `faces`-face cell, base at `fill` of the occupied area's
/// `wood_max`, foliage at `leaf` of its capacity `alpha · W`, mineral at `n_tissue`.
fn stock(c: &FloraConfig, species: Species, cover: f64, faces: u32, fill: f64, leaf: f64) -> CoverStock {
    let sc = c.species(species);
    let wood = fill * sc.wood_max * cover * f64::from(faces);
    let foliage = leaf * sc.alpha * wood;
    let reserve = 0.2 * wood;
    CoverStock {
        species,
        cover,
        wood,
        foliage,
        reserve,
        mineral: sc.n_tissue * (wood + foliage + reserve),
        aeration_stress: 0.0,
        cured: false,
        dry_s: 0.0,
        defence: 0.0,
        light: 0.0,
        moisture: 0.0,
        water_m3: 0.0,
        parcel: 0.0,
    }
}

fn field_of(cells: Vec<FieldCell>) -> GroundCover {
    let mut f = GroundCover::default();
    f.cells = cells;
    f.reindex();
    f
}

fn one_cell(s: CoverStock, faces: u32) -> GroundCover {
    field_of(vec![FieldCell { site: site(0), faces, stocks: vec![s] }])
}

fn held(f: &GroundCover) -> CoverStock {
    f.cells[0].stocks[0]
}

/// **The layers by hand**: `(capacity, stock, floor)` of each foliage layer of `s`, bottom-up,
/// as cell totals — capacity `share · alpha · W`, the stock's foliage filled bottom-up, the
/// floor `refuge · capacity`.
fn layers_by_hand(c: &FloraConfig, s: &CoverStock) -> Vec<(f64, f64, f64)> {
    let sc = c.species(s.species);
    let cap = sc.alpha * s.wood;
    let shares: &[f64] = if s.species == TWO { &[LOW_SHARE, 1.0 - LOW_SHARE] } else { &[1.0] };
    let mut left = s.foliage;
    shares
        .iter()
        .map(|&sh| {
            let capacity = sh * cap;
            let held = left.min(capacity).max(0.0);
            left -= held;
            (capacity, held, REFUGE * capacity)
        })
        .collect()
}

/// The rows (absolute `y`) of `s`'s layers, bottom-up, on a support at `y = 2`.
fn rows_of(species: Species) -> Vec<i64> {
    if species == TWO { vec![3, 4] } else { vec![3] }
}

/// What the layers in `band` hold above their floors, by hand.
/// Per layer in the band above its floor, capped by the whole stock above its floors: the
/// field keeps one foliage scalar re-binned bottom-up, so a stock bitten to its floors can
/// show stock above the low layer's own floor, and that is not food (plan §3.5).
fn edible_by_hand(c: &FloraConfig, s: &CoverStock, band: Option<&std::ops::RangeInclusive<i64>>) -> f64 {
    let layers = layers_by_hand(c, s);
    let whole: f64 = layers.iter().map(|&(_, stock, floor)| stock - floor).sum();
    let in_band: f64 = layers
        .into_iter()
        .zip(rows_of(s.species))
        .filter(|(_, row)| band.is_none_or(|b| b.contains(row)))
        .map(|((_, stock, floor), _)| (stock - floor).max(0.0))
        .sum();
    in_band.min(whole.max(0.0))
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-12)
}

/// SplitMix64: the seeded draw for the property cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ------------------------------------------------------------------ reach

/// **A stock's reach is what its layers in the band hold above their floors, in cell
/// totals** (plan §3.5: `max(0, P − refuge · cap)` per layer in the mouth's band, capped by
/// the whole stock's `P − refuge · cap`). By hand,
/// for the mat and the two-layer cushion, at full, part and floor-level foliage, whole cells
/// and part-covered four-face cells, bands holding every row, the low row, the high row,
/// rows over the crown and an empty band. `full` is the same sum at full foliage.
///
/// Catches: per-occupied-face stocks returned without the area factor; the band test
/// skipped or applied to the wrong row; the floor taken off the whole stock instead of per
/// layer, or the whole stock's floor not capping the band; foliage binned top-down.
#[test]
fn a_stock_reaches_what_its_layers_in_the_band_hold_above_their_floors() {
    let c = config();
    let bands: [Option<std::ops::RangeInclusive<i64>>; 6] =
        [None, Some(3..=4), Some(3..=3), Some(4..=4), Some(5..=9), Some(4..=3)];
    let mut nonzero = 0;
    for species in [MAT, TWO] {
        for (cover, faces) in [(1.0, 1), (0.35, 4)] {
            for leaf in [1.0, 0.8, 0.55, 0.3, REFUGE, 0.1] {
                let s = stock(&c, species, cover, faces, 0.9, leaf);
                for band in &bands {
                    let (edible, full) = groundcover::stock_reach(&c, site(0), faces, &s, band.as_ref());
                    let want = edible_by_hand(&c, &s, band.as_ref());
                    let full_want = edible_by_hand(&c, &CoverStock { foliage: c.species(species).alpha * s.wood, ..s }, band.as_ref());
                    assert!(
                        (edible - want).abs() <= 1e-12 * edible.abs().max(want.abs()).max(1e-6),
                        "{species:?} cover {cover} × {faces} faces, leaf {leaf}, band {band:?}: reach {edible}, by hand {want}"
                    );
                    assert!(
                        (full - full_want).abs() <= 1e-12 * full.abs().max(full_want.abs()).max(1e-6),
                        "{species:?} leaf {leaf}, band {band:?}: full {full}, by hand {full_want}"
                    );
                    if want > 0.0 {
                        nonzero += 1;
                    }
                }
            }
        }
    }
    assert!(nonzero > 20, "the cases reached stock above the floors only {nonzero} times");
    // The cell's edible stock sums every cover over every layer.
    let a = stock(&c, MAT, 0.4, 1, 0.8, 0.9);
    let b = stock(&c, TWO, 0.5, 1, 0.7, 0.75);
    let f = field_of(vec![FieldCell { site: site(0), faces: 1, stocks: vec![a, b] }]);
    let want = edible_by_hand(&c, &a, None) + edible_by_hand(&c, &b, None);
    assert!(close(f.edible_at(&c, site(0)), want, 1e-12), "edible_at {} by hand {want}", f.edible_at(&c, site(0)));
    assert_eq!(f.edible_at(&c, site(1)), 0.0, "no cell, no stock");
}

// ------------------------------------------------------------------ the bite

/// **A bite takes `(1 − defence) × want`, capped by what the band holds above its floors,
/// and nothing when there is nothing to take** (plan §3.5, D4; the stand rule). A seeded
/// property over 4000 single bites: either species, cover and cell size, foliage from bare
/// to full, defence 0 to 1, a want from nothing (and NaN, negative, infinite) to far more
/// than the stock, any band. Each bite is checked against the hand reach before it:
/// - nothing to take (no want, defence 1, nothing in band) → `None` and the stock untouched,
///   its defence included;
/// - otherwise organic = `min((1 − d) · want, reach in band)` exactly, foliage down by it,
///   the mineral by the stock's fraction rule, the energy at the species' density, and the
///   defence raised to `d + rise · (1 − d)`;
/// - the stock's total foliage is never below what its layers held under their floors.
///
/// Catches: the defence ignored or applied twice; the cap read from every layer instead of
/// the band; a bite that books nothing but still raises the defence; mineral leaving by the
/// foliage share instead of the whole organic share; a bite taking from wood or reserve.
#[test]
fn a_bite_takes_the_defended_share_of_the_want_capped_by_the_band() {
    let c = config();
    let mut rng = Rng(0x6c3f_11d2);
    let (mut took, mut refused, mut capped) = (0, 0, 0);
    for case in 0..4000 {
        let species = if rng.below(2) == 0 { MAT } else { TWO };
        let faces = [1u32, 4][rng.below(2) as usize];
        let cover = 0.05 + 0.95 * rng.unit();
        let above = REFUGE + (1.0 - REFUGE) * rng.unit();
        let leaf = [0.0, REFUGE, 1.0, rng.unit(), above, above, above][rng.below(7) as usize];
        let mut s = stock(&c, species, cover, faces, 0.2 + 0.8 * rng.unit(), leaf);
        s.defence = [0.0, 1.0, rng.unit(), 0.5 * rng.unit(), 0.0, rng.unit()][rng.below(6) as usize];
        let organic0 = s.organic();
        let f0 = s.foliage;
        let want = match rng.below(16) {
            0 => 0.0,
            1 => -1.0,
            2 => f64::NAN,
            3 => f64::INFINITY,
            4 | 5 => 1e9,
            _ => 1.5 * rng.unit() * f0.max(1e-6),
        };
        // Mostly bands over some row of the crown; one in eight empty or over it.
        let lo = 2 + rng.below(2) as i64;
        let hi = match rng.below(8) {
            0 => lo - 1,
            1 => 9,
            _ => lo + rng.below(3) as i64,
        };
        let (lo, hi) = if hi == 9 { (5, 9) } else { (lo, hi) };
        let band = lo..=hi;
        let reach = edible_by_hand(&c, &s, Some(&band));
        let floor_total: f64 = layers_by_hand(&c, &s).iter().map(|&(_, st, fl)| st.min(fl)).sum();
        let mut f = one_cell(s, faces);
        let got = groundcover::bite(&c, &mut f, site(0), species, want, &band);
        let after = held(&f);
        let d = s.defence;
        let ask = if want.is_finite() && want > 0.0 { want * (1.0 - d) } else { 0.0 };
        let when = format!("case {case}: {species:?} leaf {leaf:.3} defence {d:.3} want {want} band {band:?}");
        if !(ask > 0.0) || !(reach > 1e-12) {
            assert!(got.is_none(), "{when}: nothing to take, took {got:?}");
            assert_eq!(after, s, "{when}: a bite that took nothing moved the stock");
            refused += 1;
            continue;
        }
        let (o, m, e) = got.unwrap_or_else(|| panic!("{when}: {reach} in band, asked {ask}, took nothing"));
        let expected = ask.min(reach);
        if reach < ask {
            capped += 1;
        }
        assert!(close(o, expected, 1e-9), "{when}: took {o}, expected min({ask}, {reach}) = {expected}");
        assert!(close(after.foliage, f0 - o, 1e-12), "{when}: foliage {f0} − {o} ≠ {}", after.foliage);
        assert_eq!((after.wood, after.reserve), (s.wood, s.reserve), "{when}: a bite took base or reserve");
        assert!(close(m, s.mineral * o / organic0, 1e-9), "{when}: mineral {m} ≠ fraction rule {}", s.mineral * o / organic0);
        assert!(close(after.mineral, s.mineral - m, 1e-12), "{when}: the stock's mineral did not lose {m}");
        assert!(close(e, c.species(species).energy_density * o, 1e-12), "{when}: energy {e}");
        assert!(close(after.defence, d + RISE * (1.0 - d), 1e-12), "{when}: defence {d} → {}", after.defence);
        assert!(
            after.foliage >= floor_total * (1.0 - 1e-12) - 1e-15,
            "{when}: foliage {} under the floors {floor_total}",
            after.foliage
        );
        took += 1;
    }
    assert!(took > 1000 && refused > 500 && capped > 300, "case mix: took {took}, refused {refused}, capped {capped}");
}

/// **Bites never take a cover below its floors, however many** (plan §3.5: each cell keeps
/// its own refuge; spec item 1, "for any want, band or defence"). A full stock of the
/// one-layer mat and of the two-layer cushion bitten forty times for everything, with the
/// band over every row and with the band over the low row only: after every bite the
/// stock's foliage stays at or above the sum of its layers' floors, `refuge · alpha · W`,
/// and once a bite finds nothing the next does too.
///
/// Catches: the floor defined only against the current binning, so a stock re-binned
/// after a bite (foliage refilling the low layer from the high one) offers its floor again
/// and is grazed through it bite by bite.
#[test]
fn bites_never_take_a_cover_below_its_floors_however_many() {
    let mut c = config();
    for s in [MAT, TWO] {
        c.species_mut(s).defence_per_bite = 0.0;
    }
    for species in [MAT, TWO] {
        for band in [3..=4, 3..=3] {
            let s = stock(&c, species, 1.0, 1, 0.8, 1.0);
            let floors = REFUGE * c.species(species).alpha * s.wood;
            let mut f = one_cell(s, 1);
            let mut dry = false;
            for k in 0..40 {
                let got = groundcover::bite(&c, &mut f, site(0), species, 1e9, &band);
                let now = held(&f).foliage;
                assert!(
                    now >= floors * (1.0 - 1e-12),
                    "{species:?} band {band:?}, bite {k}: foliage {now} under the floors {floors} (took {got:?})"
                );
                if dry {
                    assert!(got.is_none(), "{species:?} band {band:?}, bite {k}: took {got:?} after a bite found nothing");
                }
                dry |= got.is_none();
            }
        }
    }
}

/// **The induced defence rises per bite and relaxes by its half-life** (D4: each cell keeps
/// its own induced defence; the stand rule). With `defence_per_bite` 0.25 and a 100 s
/// half-life: a first bite gets the whole ask and leaves 0.25; the second gets 0.75 of the
/// same ask and leaves 0.4375; a bite whose band reaches nothing leaves it as it was; 50 s
/// of plant growth halves it by √2, another 50 s by 2 in all. A neighbouring cell never
/// bitten keeps none.
///
/// Catches: the defence raised additively (0.5 after two bites); raised by a failed bite;
/// shared across cells; decayed per call rather than by elapsed time.
#[test]
fn the_defence_rises_per_bite_and_relaxes_by_its_half_life() {
    let c = config();
    let s = stock(&c, MAT, 1.0, 1, 0.8, 1.0);
    let ask = 0.05 * edible_by_hand(&c, &s, None);
    let mut f = field_of(vec![
        FieldCell { site: site(0), faces: 1, stocks: vec![s] },
        FieldCell { site: site(1), faces: 1, stocks: vec![s] },
    ]);
    let band = 3..=3;
    let (o1, _, _) = groundcover::bite(&c, &mut f, site(0), MAT, ask, &band).expect("first bite");
    assert!(close(o1, ask, 1e-12), "first bite {o1} of {ask}");
    assert!(close(f.cells[0].stocks[0].defence, RISE, 1e-12));
    let (o2, _, _) = groundcover::bite(&c, &mut f, site(0), MAT, ask, &band).expect("second bite");
    assert!(close(o2, (1.0 - RISE) * ask, 1e-12), "second bite {o2}, want {}", (1.0 - RISE) * ask);
    let d2 = RISE + RISE * (1.0 - RISE);
    assert!(close(f.cells[0].stocks[0].defence, d2, 1e-12), "after two bites {}", f.cells[0].stocks[0].defence);
    assert!(groundcover::bite(&c, &mut f, site(0), MAT, ask, &(5..=6)).is_none(), "a band over the crown");
    assert!(close(f.cells[0].stocks[0].defence, d2, 1e-12), "a failed bite moved the defence");
    assert_eq!(f.cells[1].stocks[0].defence, 0.0, "the neighbour was never bitten");

    let mut ground: Vec<Ground> = Vec::new();
    let mut ledger = crate::FloraLedger::default();
    let read = FieldRead { moisture: 1.0, available: 1.0, saturated: 0.0 };
    let climate = |dt: f64| Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 0, dt };
    groundcover::grow(&c, &mut f, &mut ground, &mut ledger, &[1.0, 1.0], &[read, read], climate(50.0), &crate::spread::Active::all());
    assert!(
        close(f.cells[0].stocks[0].defence, d2 * 0.5f64.sqrt(), 1e-9),
        "50 s of a 100 s half-life: {} want {}",
        f.cells[0].stocks[0].defence,
        d2 * 0.5f64.sqrt()
    );
    groundcover::grow(&c, &mut f, &mut ground, &mut ledger, &[1.0, 1.0], &[read, read], climate(50.0), &crate::spread::Active::all());
    assert!(close(f.cells[0].stocks[0].defence, 0.5 * d2, 1e-9), "100 s: {}", f.cells[0].stocks[0].defence);
}

// ------------------------------------------------------------------ the books (world)

/// A strip of `n` soil columns (`y = 1..=2`, moist), 1 m cells, day clock off.
fn strip(n: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width: n,
        height: 8,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = &Materials::DEFAULT;
    let pore = m.wilting_point(Material::Soil) + 0.8 * (m.field_capacity(Material::Soil) - m.wilting_point(Material::Soil));
    for x in 0..i64::from(n) {
        for y in 1..=2 {
            let v = pore * m.pore_capacity(Material::Soil) * w.config().voxel_volume();
            w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: v });
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

fn assert_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!(
            (held - expected).abs() <= 1e-9 * held.abs().max(1e-6),
            "{when}: flora {what} holds {held}, the ledger expects {expected}"
        );
    }
}

/// **A field bite is booked exactly as a stand's bite** (plan §3.7: the field books into the
/// same flows; `take_field_foliage`'s contract): `consumed_organic_out`, `_mineral_out`,
/// `_energy_out` and `foliage_taken[species]` each rise by exactly what the bite returned,
/// nothing else in the ledger moves, and organic, mineral and energy still close. A bite
/// with nothing to take (no cell, a species not there, a band over the crown, no want)
/// returns `None` and leaves the ledger and the field as they were.
///
/// Catches: a bite booked into `foliage_taken` of the wrong species or not at all; a
/// withdrawal that moves the field but not the ledger (the books stop closing); a `None`
/// that still books.
#[test]
fn a_field_bite_is_booked_as_a_stand_bite_and_the_books_close() {
    let c = config();
    let world = strip(3);
    let mut flora = Flora::new(c.clone());
    for x in 0..2 {
        assert!(flora.apply(&world, Command::SeedOnFace { site: site(x), species: MAT, wood: c.species(MAT).wood_max }));
    }
    assert!(flora.stands.is_empty() && flora.field.cells().len() == 2, "fixture: two field cells, no stands");
    assert_closes(&flora, "founded");
    let s0 = *flora.field.cell_at(site(0)).and_then(|c| c.stock(MAT)).expect("the cell");
    let l0 = flora.ledger.clone();
    let want = 0.3 * edible_by_hand(&c, &s0, None);
    let t = flora.take_field_foliage(site(0), MAT, want, &(0..=7)).expect("a bite of a full mat");
    assert!(close(t.organic, want, 1e-12), "took {} of {want}", t.organic);
    let l = &flora.ledger;
    assert!(close(l.consumed_organic_out - l0.consumed_organic_out, t.organic, 1e-12));
    assert!(close(l.consumed_mineral_out - l0.consumed_mineral_out, t.mineral, 1e-12));
    assert!(close(l.consumed_energy_out - l0.consumed_energy_out, t.energy, 1e-12));
    assert!(close(l.foliage_taken[MAT.index()] - l0.foliage_taken[MAT.index()], t.organic, 1e-12));
    let mut rest = l.clone();
    rest.consumed_organic_out = l0.consumed_organic_out;
    rest.consumed_mineral_out = l0.consumed_mineral_out;
    rest.consumed_energy_out = l0.consumed_energy_out;
    rest.foliage_taken = l0.foliage_taken;
    assert_eq!(rest, l0, "a bite moved a ledger flow other than the consumed ones");
    assert_closes(&flora, "after a bite");

    let (l1, f1) = (flora.ledger.clone(), flora.field.cells().to_vec());
    for (s, sp, want, band) in [
        (site(2), MAT, 1.0, 0..=7),
        (site(1), Species::Velvetpad, 1.0, 0..=7),
        (site(1), MAT, 1.0, 5..=7),
        (site(1), MAT, 0.0, 0..=7),
    ] {
        assert!(flora.take_field_foliage(s, sp, want, &band).is_none(), "{s:?} {sp:?} {want} {band:?}");
    }
    assert_eq!(flora.ledger, l1, "a refused bite booked something");
    assert_eq!(flora.field.cells(), &f1[..], "a refused bite moved the field");
}

// ------------------------------------------------------------------ the dirty list

/// Every cell's showing, by site.
fn showing(flora: &Flora) -> std::collections::BTreeMap<Site, Option<crate::Shown>> {
    flora.field.cells().iter().map(|c| (c.site, GroundCover::shown_of(&flora.config, c))).collect()
}

/// The sites whose showing differs between two readings (came, went or changed).
fn changed(
    a: &std::collections::BTreeMap<Site, Option<crate::Shown>>,
    b: &std::collections::BTreeMap<Site, Option<crate::Shown>>,
) -> std::collections::BTreeSet<Site> {
    a.keys()
        .chain(b.keys())
        .filter(|s| a.get(s).copied().flatten() != b.get(s).copied().flatten())
        .copied()
        .collect()
}

fn listed(flora: &Flora, at: crate::FieldCursor) -> std::collections::BTreeSet<Site> {
    flora.field.changes_since(at).expect("the log reaches back to the cursor").iter().copied().collect()
}

/// **The dirty list names exactly the cells whose showing changed** (plan §3.6: the
/// occupancy changes only when a cell crosses a level, from a dirty list). Five mats on a
/// strip; from a cursor taken after each event, the listed sites equal the sites whose
/// [`GroundCover::shown_of`] differs from before (read independently):
/// - a bite to the floors lists that cell alone; a partial bite that stays above them
///   lists nothing;
/// - each of twelve plant steps lists exactly the cells regrowth moved (and some do);
/// - a `Clear` lists the cleared cell; a founding lists the new one;
/// - a clone of the flora is another log: an old cursor gets `None` (re-lay everything).
///
/// Catches: a bite that changes the class without listing it (the live grid keeps the old
/// class); a sync that lists every cell each step (re-lay churn); a log shared by clones.
#[test]
fn the_dirty_list_names_exactly_the_cells_whose_showing_changed() {
    let c = config();
    let mut world = strip(6);
    let mut flora = Flora::new(c.clone());
    for x in 0..5 {
        assert!(flora.apply(&world, Command::SeedOnFace { site: site(x), species: MAT, wood: c.species(MAT).wood_max }));
    }
    flora.step(&mut world);
    let all = 0..=7;

    let before = showing(&flora);
    let at = flora.field.cursor();
    assert!(flora.take_field_foliage(site(1), MAT, 1e9, &all).is_some(), "strip cell 1");
    let after = showing(&flora);
    assert_eq!(changed(&before, &after), [site(1)].into(), "fixture: stripping cell 1 changes its class");
    assert_eq!(listed(&flora, at), [site(1)].into(), "a bite to the floors lists its own cell");

    let at = flora.field.cursor();
    let s3 = *flora.field.cell_at(site(3)).and_then(|c| c.stock(MAT)).expect("cell 3");
    assert!(flora.take_field_foliage(site(3), MAT, 0.1 * edible_by_hand(&c, &s3, None), &all).is_some());
    assert_eq!(changed(&after, &showing(&flora)), Default::default(), "fixture: a nibble crosses no level");
    assert!(listed(&flora, at).is_empty(), "a nibble that crosses no level lists nothing");

    let mut moved = 0;
    for step in 0..12 {
        let (before, at) = (showing(&flora), flora.field.cursor());
        flora.step(&mut world);
        let want = changed(&before, &showing(&flora));
        assert_eq!(listed(&flora, at), want, "plant step {step}");
        moved += want.len();
    }
    assert!(moved > 0, "regrowth never moved a cell's showing: the steps were vacuous");

    let (before, at) = (showing(&flora), flora.field.cursor());
    assert!(flora.apply(&world, Command::Clear { x: 2, z: 0 }));
    assert_eq!(changed(&before, &showing(&flora)), [site(2)].into());
    assert_eq!(listed(&flora, at), [site(2)].into(), "a Clear lists its cell");
    let (before, at) = (showing(&flora), flora.field.cursor());
    assert!(flora.apply(&world, Command::SeedOnFace { site: site(5), species: MAT, wood: c.species(MAT).wood_max }));
    assert_eq!(changed(&before, &showing(&flora)), [site(5)].into());
    assert_eq!(listed(&flora, at), [site(5)].into(), "a founding lists its cell");

    let copy = flora.clone();
    assert!(copy.field.changes_since(flora.field.cursor()).is_none(), "a clone answered another log's cursor");
}

/// **Insects on the cover** (RS-SEAMS, the rimling's young on a field cell): the insect take of
/// the two-layer cushion under a defence of 0.6 takes the whole ask, from every layer (the high
/// row too, which a low mouth's band would not reach), never below the floors; it leaves the
/// defence where it was; the organic matter leaves the foliage alone (base and reserve kept),
/// the mineral by the stock's fraction rule and the energy at the species' density, so each
/// currency the stock lost is exactly what the take carries. Asked for everything, it stops at
/// the floors and the next take finds nothing.
///
/// Catches: the take scaled by `1 − defence` or raising it (a grazer's bite); a band left on
/// it (only the low row offered); mineral or energy made or lost in the move.
#[test]
fn insects_on_the_cover_take_above_the_floors_and_leave_the_defence() {
    let c = config();
    let mut s = stock(&c, TWO, 1.0, 1, 0.8, 1.0);
    s.defence = 0.6;
    let edible = edible_by_hand(&c, &s, None);
    let low_only = edible_by_hand(&c, &s, Some(&(3..=3)));
    assert!(edible > low_only * 1.05, "fixture: the high row holds food above its floor");
    let ask = 0.5 * edible;
    let mut f = one_cell(s, 1);
    let (o, m, e) = groundcover::bite_by_insects(&c, &mut f, site(0), TWO, ask).expect("a take");
    let after = held(&f);
    assert!(close(o, ask, 1e-12), "the whole ask, not (1 - defence) of it: {o} of {ask}");
    assert_eq!(after.defence, 0.6, "the defence is neither met nor raised");
    assert!(close(after.foliage, s.foliage - o, 1e-12));
    assert_eq!((after.wood, after.reserve), (s.wood, s.reserve));
    assert!(close(m, s.mineral * o / s.organic(), 1e-12), "mineral by the fraction rule");
    assert!(close(s.mineral - after.mineral, m, 1e-9), "the mineral the stock lost is the take's");
    assert!(close(e, c.species(TWO).energy_density * o, 1e-12));

    let floors = REFUGE * c.species(TWO).alpha * s.wood;
    let (rest, _, _) = groundcover::bite_by_insects(&c, &mut f, site(0), TWO, 1e9).expect("the rest");
    assert!(close(rest, edible - o, 1e-9), "everything above the floors: {rest} vs {}", edible - o);
    assert!(held(&f).foliage >= floors * (1.0 - 1e-12), "never below the floors");
    assert!(groundcover::bite_by_insects(&c, &mut f, site(0), TWO, 1e9).is_none(), "nothing left above them");
    assert!(groundcover::bite_by_insects(&c, &mut f, site(0), MAT, 1e9).is_none(), "no such stock on the cell");
    assert!(groundcover::bite_by_insects(&c, &mut f, site(0), TWO, f64::NAN).is_none());
}

/// **The insect take through the plant layer** (RS-SEAMS): booked as every consumer's take
/// (`consumed_*_out`, `foliage_taken`), the cell listed dirty when stripping it changes what it
/// shows, and the layer's organic matter, mineral and energy conserved: what the stock lost is
/// what the ledger says left it.
#[test]
fn the_insect_take_is_booked_and_listed_like_a_bite() {
    let c = config();
    let mut world = strip(3);
    let mut flora = Flora::new(c.clone());
    assert!(flora.apply(&world, Command::SeedOnFace { site: site(1), species: MAT, wood: c.species(MAT).wood_max }));
    flora.step(&mut world);
    let s0 = *flora.field.cell_at(site(1)).and_then(|c| c.stock(MAT)).expect("cell 1");
    let (before, at) = (showing(&flora), flora.field.cursor());
    let ledger0 = flora.view().ledger.clone();
    let t = flora.take_field_foliage_by_insects(site(1), MAT, 1e9).expect("a take");
    let s1 = *flora.field.cell_at(site(1)).and_then(|c| c.stock(MAT)).expect("cell 1");
    assert!(close(s0.foliage - s1.foliage, t.organic, 1e-12));
    assert!(close(s0.mineral - s1.mineral, t.mineral, 1e-9));
    let l = &flora.view().ledger;
    assert!(close(l.foliage_taken[MAT.index()] - ledger0.foliage_taken[MAT.index()], t.organic, 1e-12));
    assert!(close(l.consumed_organic_out - ledger0.consumed_organic_out, t.organic, 1e-12));
    assert!(close(l.consumed_mineral_out - ledger0.consumed_mineral_out, t.mineral, 1e-12));
    assert!(close(l.consumed_energy_out - ledger0.consumed_energy_out, t.energy, 1e-12));
    let moved = changed(&before, &showing(&flora));
    assert_eq!(listed(&flora, at), moved, "the dirty list names the cells whose showing changed");
    assert_eq!(moved, [site(1)].into(), "fixture: stripping the mat changes its showing");
    assert_eq!(s1.defence, s0.defence, "no defence raised");
}
