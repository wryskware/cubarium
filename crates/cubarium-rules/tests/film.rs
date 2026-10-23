//! WATER-FILM (independent tests): the retention depth in the per-column exchange, worked by
//! hand on the smallest grid that shows it.
//!
//! The rule (Wrysk 2026-10-19, "surface tension would never allow this"): a cell standing on
//! a floor — the row under it solid, or the world floor — offers sideways only while it holds
//! more than its floor's retention depth (soil rows by the `soil` mask, any other floor rock;
//! an empty mask is all rock), and gives at most the excess. Water over void keeps none.
//!
//! The strip: three columns one row deep, two rows tall. Column 0 holds one cell of water,
//! column 1 is open and dry at that row, column 2 is solid (the x-wrap makes it column 0's
//! other neighbour). Fills and depths are powers of two so every expectation is exact.
//! With a film of 1/8 and a dry neighbour, the drop is 1/8, the one open face's offer is
//! `FLOW_PER_SUBSTEP` (1/2) × 1/8 = 1/16, and the giver's stock caps what moves.

use cubarium_rules::water::host::{ExchangeBackend, Serial};
use cubarium_rules::water::{Grid, Params};

const FILM: f64 = 0.125;

fn params(rock: f64, soil: f64) -> Params {
    Params {
        min_spread: 1e-9,
        transfer_cap: 0.0,
        deadband: 0.0,
        retain_rock: rock,
        retain_soil: soil,
    }
}

/// Where column 0's film sits.
#[derive(Clone, Copy, Debug)]
enum Under {
    /// Row 0, on the world floor (no row below).
    WorldFloor,
    /// Row 1, row 0 solid and not soil.
    Rock,
    /// Row 1, row 0 solid and in the soil mask.
    Soil,
    /// Row 1, row 0 solid, and the soil slice empty.
    NoSoilMask,
    /// Row 1, row 0 open and dry: hanging water.
    Air,
}

/// One substep of the strip; returns (column 0, column 1) at the film's row, plus what went
/// down into column 0's row 0 (hanging water only).
fn one_substep(under: Under, p: &Params) -> (f64, f64, f64) {
    let grid = Grid {
        width: 3,
        depth: 1,
        height: 2,
        wrap_z: false,
    };
    let plane = grid.plane();
    let y = match under {
        Under::WorldFloor => 0,
        _ => 1,
    };
    // Void masks: columns 0 and 1 open at the film's row (and at row 0 under a world-floor
    // film or hanging water); column 2 solid.
    let row0_open = matches!(under, Under::WorldFloor | Under::Air);
    let open = |col_open: bool| -> u128 {
        if !col_open {
            0
        } else if row0_open {
            0b11
        } else {
            0b10
        }
    };
    let void = vec![open(true), open(true), open(false)];
    let soil = match under {
        // Row 0 of every column a soil bit: only the film over the soil floor may read it.
        Under::Soil => vec![0b01, 0b01, 0b11],
        Under::NoSoilMask => vec![],
        // Soil bits where nothing is a floor of the film (column 2's solid rows), so a
        // lookup in the wrong column or row would find one.
        _ => vec![0, 0, 0b11],
    };
    let mut free = vec![0.0; grid.cells()];
    free[y * plane] = FILM;
    let mut wet = vec![1u128 << y, 0, 0];
    Serial::default().exchange(grid, &mut free, &void, &soil, &mut wet, p);
    let total: f64 = free.iter().sum();
    assert_eq!(total, FILM, "{under:?}: water conserved exactly");
    let down = if y == 1 { free[0] } else { 0.0 };
    (free[y * plane], free[y * plane + 1], down)
}

/// A film at or under its floor's retention depth offers nothing sideways; above it, the
/// giver keeps exactly the depth when the offer would take more, and the offer otherwise.
/// Catches: giving the whole cell instead of the excess (column 0 would end at 1/16 under a
/// 3/32 retention), retention ignored, and a threshold that trades at the depth.
#[test]
fn a_floored_film_gives_only_its_excess_over_the_retention_depth() {
    for under in [Under::WorldFloor, Under::Rock] {
        // Zero retention: the old rule, the full offer of 1/16.
        assert_eq!(one_substep(under, &params(0.0, 0.0)), (0.0625, 0.0625, 0.0));
        // Retention 1/16: the excess (1/16) equals the offer; the giver ends at the depth.
        assert_eq!(
            one_substep(under, &params(0.0625, 0.5)),
            (0.0625, 0.0625, 0.0)
        );
        // Retention 3/32: the excess, 1/32, is less than the offer; only it moves.
        assert_eq!(
            one_substep(under, &params(0.09375, 0.5)),
            (0.09375, 0.03125, 0.0)
        );
        // At the depth exactly, and under it: nothing moves.
        assert_eq!(one_substep(under, &params(FILM, 0.0)), (FILM, 0.0, 0.0));
        assert_eq!(one_substep(under, &params(0.25, 0.0)), (FILM, 0.0, 0.0));
    }
}

/// Which depth a floor holds: the soil mask's bit under the film selects the soil depth; a
/// floor without it, the world floor, and an empty mask are rock.
#[test]
fn the_soil_mask_picks_the_floor_s_retention_depth() {
    // Rock 1/16, soil 3/32: the two depths give different, exact answers.
    let p = params(0.0625, 0.09375);
    assert_eq!(
        one_substep(Under::Soil, &p),
        (0.09375, 0.03125, 0.0),
        "soil floor"
    );
    assert_eq!(
        one_substep(Under::Rock, &p),
        (0.0625, 0.0625, 0.0),
        "rock floor"
    );
    assert_eq!(
        one_substep(Under::NoSoilMask, &p),
        (0.0625, 0.0625, 0.0),
        "empty mask"
    );
    assert_eq!(
        one_substep(Under::WorldFloor, &p),
        (0.0625, 0.0625, 0.0),
        "world floor"
    );
    // A soil film at its own depth holds while the same film on rock would spread.
    let soil_holds = params(0.0625, FILM);
    assert_eq!(one_substep(Under::Soil, &soil_holds), (FILM, 0.0, 0.0));
    assert_eq!(one_substep(Under::Rock, &soil_holds), (0.0625, 0.0625, 0.0));
}

/// Hanging water keeps nothing: a film over an open dry cell moves exactly as with no
/// retention at all (down and sideways), however deep the floors' retention is.
#[test]
fn hanging_water_is_not_retained() {
    let free = one_substep(Under::Air, &params(0.0, 0.0));
    let held = one_substep(Under::Air, &params(0.25, 0.25));
    assert_eq!(
        (held.0.to_bits(), held.1.to_bits(), held.2.to_bits()),
        (free.0.to_bits(), free.1.to_bits(), free.2.to_bits()),
        "retention changed hanging water: {held:?} against {free:?}"
    );
    assert!(free.1 > 0.0 && free.2 > 0.0, "fixture: it offers both ways");
}
