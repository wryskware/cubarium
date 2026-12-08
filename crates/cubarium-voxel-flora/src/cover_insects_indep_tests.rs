//! RS-SEAMS-TESTS: the independent pass over the ground-cover field's insect take
//! ([`Flora::take_field_foliage_by_insects`], requirement `/build/scratch/RS-SEAMS/brief.md`
//! "Deliver" 4: it takes above the layer floor, raises no defence, conserves all three
//! currencies). Driven through the plant layer's public entry and its own totals, which the
//! implementer's tests (on the stock's numbers) leave open: what the layer holds plus what left
//! it is what it held, take after take, and the layer's books close.
//!
//! Every knob a test leans on (refuge, defence rise, a one-layer mat) is set here; no shipped
//! tuned number is read back as an expectation.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

use crate::{Command, Flora, FloraConfig, Site, Species, SpeciesConfig};

const MAT: Species = Species::Springturf;
const REFUGE: f64 = 0.3;

/// The field on at 1 m cells; the mat one layer holding all its foliage, a refuge of 0.3, a
/// defence that rises by a fifth of the way to 1 at each grazer's bite; nothing spreads.
fn config() -> FloraConfig {
    let mut c = FloraConfig { groundcover_field: true, voxel_m: 1.0, ..FloraConfig::default() };
    let m = c.species_mut(MAT);
    m.graze_refuge = REFUGE;
    m.defence_per_bite = 0.2;
    m.crown_height_m = [0.5, 0.5];
    m.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    m.cure_after_s = 0.0;
    m.cure_max_s = 0.0;
    m.propagule_rate = 0.0;
    c
}

/// A strip of `n` damp soil columns two cells deep, one cell wide; support faces at `y = 2`.
fn strip(n: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width: n,
        height: 8,
        depth: 1,
        voxel_m: 1.0,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = &Materials::DEFAULT;
    let pore = m.wilting_point(Material::Soil) + 0.7 * (m.field_capacity(Material::Soil) - m.wilting_point(Material::Soil));
    for x in 0..i64::from(n) {
        for y in 1..=2 {
            let v = pore * m.pore_capacity(Material::Soil) * w.config().voxel_volume();
            w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: v });
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

/// The layer's organic matter, mineral and energy.
fn totals(f: &Flora) -> [f64; 3] {
    let v = f.view();
    [v.organic(), v.mineral(), v.energy()]
}

/// The layer's books close: each held total is what its ledger expects.
fn books_close(f: &Flora, when: &str) {
    let v = f.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!((held - expected).abs() <= 1e-9 * held.abs().max(1e-12), "{when}: {what} held {held}, the books expect {expected}");
    }
}

/// **Insects strip the cover to its floor, conserving the layer, never touching the defence.**
/// A mat seeded on a cell and grown one step is first bitten by a grazer, so its defence is
/// above zero (the fixture shows the defence is live). Then insects ask, again and again, for a
/// quarter of what the mat held above its floor at the start (`refuge x alpha x W`, by hand for
/// one layer holding everything): the first take is the whole ask (not cut by the defence);
/// every take lowers the layer's organic matter, mineral and energy by exactly what it carries
/// (to 1e-12 of the take) and the books still close; the defence stays where the grazer left
/// it, the base and reserve stay put. When the takes stop, the mat holds its floor (all above
/// it was taken, nothing below), and one more ask returns nothing and moves nothing.
///
/// Catches: the take scaled by `1 - defence` or raising it; a take dipping under the floor or
/// stopping above it (a mouth band left on); mineral or energy booked out of step with what
/// left the stock.
#[test]
fn insects_strip_the_cover_to_its_floor_conserving_the_layer_and_leaving_the_defence() {
    let c = config();
    let mut world = strip(3);
    let mut flora = Flora::new(c.clone());
    let site = Site { x: 1, y: 2, z: 0 };
    assert!(flora.apply(&world, Command::SeedOnFace { site, species: MAT, wood: c.species(MAT).wood_max }), "fixture: the mat is planted");
    flora.step(&mut world);
    let stock = |f: &Flora| *f.field.cell_at(site).and_then(|cell| cell.stock(MAT)).expect("the mat's stock");

    flora.take_field_foliage(site, MAT, 1e-9, &(0..=7)).expect("fixture: a grazer's bite");
    let s0 = stock(&flora);
    assert!(s0.defence > 0.0, "fixture: the grazer raised the defence");
    let floor = REFUGE * c.species(MAT).alpha * s0.wood;
    assert!(s0.foliage > 1.5 * floor, "fixture: the mat holds leaf above its floor: {} vs {floor}", s0.foliage);
    books_close(&flora, "before");

    let ask = 0.25 * (s0.foliage - floor);
    let mut takes = 0;
    let mut first = true;
    loop {
        let before = totals(&flora);
        let Some(t) = flora.take_field_foliage_by_insects(site, MAT, ask) else { break };
        takes += 1;
        assert!(takes <= 8, "the insects never stopped");
        assert!(t.organic > 0.0 && t.organic <= ask * (1.0 + 1e-12), "take {takes}: {} of {ask}", t.organic);
        if first {
            assert!((t.organic - ask).abs() <= 1e-12 * ask, "the first take is the whole ask under a defence of {}: {}", s0.defence, t.organic);
            first = false;
        }
        let after = totals(&flora);
        for (k, moved) in [t.organic, t.mineral, t.energy].into_iter().enumerate() {
            assert!(moved >= 0.0, "take {takes}: currency {k} moved {moved}");
            assert!((before[k] - after[k] - moved).abs() <= 1e-12 * before[k].abs().max(1e-12), "take {takes}, currency {k}: {} - {} != {moved}", before[k], after[k]);
        }
        books_close(&flora, &format!("take {takes}"));
        let s = stock(&flora);
        assert_eq!(s.defence, s0.defence, "take {takes}: the defence moved");
        assert_eq!((s.wood, s.reserve), (s0.wood, s0.reserve), "take {takes}: base or reserve moved");
    }
    assert!(takes >= 4, "four quarter-asks fit above the floor, {takes} were taken");
    let end = stock(&flora);
    assert!(end.foliage >= floor * (1.0 - 1e-12), "below the floor: {} < {floor}", end.foliage);
    assert!(end.foliage <= floor * (1.0 + 1e-9), "stopped above the floor: {} > {floor}", end.foliage);
    let held = totals(&flora);
    assert!(flora.take_field_foliage_by_insects(site, MAT, ask).is_none());
    assert_eq!(totals(&flora), held, "a take of nothing moved something");
}
