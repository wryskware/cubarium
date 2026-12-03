//! Carrion decays at its own rate: `carrion_decomposition` in every preset. (A dead body's
//! record lives on the animal layer now, REMAINS; the ground pool holds only carrion.)

use crate::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel::DT;

const SITE: Site = Site { x: 3, y: 2, z: 1 };

fn corpse(flora: &mut Flora, organic: f64) {
    assert!(flora.deposit(
        SITE,
        Deposit {
            kind: DepositKind::Carrion,
            organic,
            mineral: 0.02 * organic,
            energy: 2.0 * organic,
        }
    ));
}

fn assert_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!(
            (held - expected).abs() <= 1e-12 * held.abs().max(1e-6),
            "{when}: flora {what} holds {held}, the ledger expects {expected}"
        );
    }
}

/// Case 9: a corpse decays at `k · dt` of the pool per tick, its organic matter respired
/// and its mineral released to the soil at the pool's own fraction, as before; the books
/// close.
#[test]
fn carrion_decays_at_the_new_rate_and_its_mineral_goes_to_the_soil() {
    let mut flora = Flora::new(FloraConfig::default());
    corpse(&mut flora, 0.05);
    let g0 = flora.view().ground_at(SITE).expect("the pool").clone();
    let respired0 = flora.view().ledger.respired_out;
    let k = flora.view().config.carrion_decomposition;
    const TICKS: i32 = 200;
    for _ in 0..TICKS {
        flora.decompose_dead_pools();
    }
    let g = flora.view().ground_at(SITE).expect("the pool").clone();
    let want = g0.carrion * (1.0 - k * DT).powi(TICKS);
    assert!(
        (g.carrion - want).abs() <= 1e-12 * want,
        "carrion {} after {TICKS} ticks, the rate gives {want}",
        g.carrion
    );
    let gone = g0.carrion - g.carrion;
    assert!(
        ((flora.view().ledger.respired_out - respired0) - gone).abs() <= 1e-15,
        "what left the pool was respired"
    );
    // Mineral: out of the carrion and into the soil, at the pool's own fraction.
    let released = g0.carrion_mineral - g.carrion_mineral;
    // One rounding of the soil pool (≈ 1.0 of initial mineral) per tick: the bound is
    // that, not 1e-15 absolute, which 200 additions onto 1.0 cannot meet.
    assert!(
        ((g.mineral - g0.mineral) - released).abs()
            <= f64::from(TICKS) * f64::EPSILON * g.mineral
    );
    assert!((released - 0.02 * gone).abs() <= 1e-12 * released);
    assert!((g.carrion_mineral / g.carrion - 0.02).abs() < 1e-12);
    assert_closes(&flora, "decayed");
}

