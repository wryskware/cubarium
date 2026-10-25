//! WRAP-FLORA, an independent test pass (`design/wrap-both-ways-plan-2026-10-23.md` §2.6 and
//! §5.1 FLORA: seeds cross the z seam and the mass ledger closes; a root box straddles the
//! seam; a rolled world grows the same stands). Everything goes through the plant layer's
//! public interface (`Flora::apply`, `Flora::step`, the view, the delivery receipts), on
//! hand-built worlds whose answers are worked out here:
//!
//! - **Seeds**: a donor whose only reachable face is across the `z` seam, or across the
//!   corner, sends every package there, and the books close every tick; on the ring the
//!   same pair is a strip's two ends and nothing lands at the far one.
//! - **Roots**: a thirsty stand drains exactly the wrapped root box to the wilting point,
//!   across both seams, and touches nothing outside it; on the ring the box is clipped at
//!   the glass.
//! - **Shade**: a tall crown across the `z` seam shades its neighbour exactly as the same
//!   pair does inside the world, and on the ring (where the two are the strip's two ends)
//!   it does not.
//! - **A rolled world**: founders on the corner of both seams grow statistically the same
//!   stands as founders in the middle. Draws are keyed by site, so a roll is a different
//!   realisation, not the same one; the test is a rank comparison against the spread of
//!   world seeds (see its comment for the tolerance).
//!
//! Run once, in a debug build (the plan's §1.3 aliasing hazard).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, Topology, World, WaterSleep};
use cubarium_voxel_flora::{Command, Dispersal, Flora, FloraConfig, Site, Species};

// --- fixtures ----------------------------------------------------------------------------

/// A still world `w × 8 × d` at 1 m cells on `topology`: no rain, no evaporation, and
/// the world is never stepped, so only the plant layer moves water.
fn config(w: u32, d: u32, topology: Topology, seed: u64) -> VoxelConfig {
    VoxelConfig {
        width: w,
        height: 8,
        depth: d,
        voxel_m: 1.0,
        topology,
        seed,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        water_sleep: WaterSleep { enabled: false, ..WaterSleep::default() },
        ..VoxelConfig::default()
    }
}

/// Turn the air cell `(x, y, z)` into soil holding `pore` of soil's pore capacity: the water
/// first, the material after (the construction `tests/plant_water.rs` uses).
fn soil(w: &mut World, x: i64, y: u32, z: u32, pore: f64) {
    let want = pore * Materials::DEFAULT.pore_capacity(Material::Soil) * w.config().voxel_volume();
    if want > 0.0 {
        let got = w.apply(WorldCommand::AddWater { x, y, z, volume_m3: want });
        assert!((got - want).abs() < 1e-12, "the void took {got} of {want}");
    }
    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
}

/// Bedrock at `y = 0`, soil at `y = 1..=2` holding `pore` in the columns `keep` says, and
/// no ground at all elsewhere (the column emptied to the floor, so it has no support face).
fn ground(w: u32, d: u32, topology: Topology, seed: u64, pore: f64, keep: impl Fn(u32, u32) -> bool) -> World {
    let mut world = World::empty(config(w, d, topology, seed));
    for z in 0..d {
        for x in 0..w {
            if keep(x, z) {
                for y in 1..=2 {
                    soil(&mut world, i64::from(x), y, z, pore);
                }
            } else {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 0, z, material: Material::Air });
            }
        }
    }
    world
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn residuals_closed(flora: &Flora, when: &str) {
    let v = flora.view();
    let (o, n, e) = (
        v.organic() - v.ledger.expected_organic(),
        v.mineral() - v.ledger.expected_mineral(),
        v.energy() - v.ledger.expected_energy(),
    );
    assert!(o.abs() <= 1e-9 * v.organic().abs().max(1.0), "{when}: organic residual {o}");
    assert!(n.abs() <= 1e-9 * v.mineral().abs().max(1.0), "{when}: mineral residual {n}");
    assert!(e.abs() <= 1e-9 * v.energy().abs().max(1.0), "{when}: energy residual {e}");
}

/// One species that funds a package every tick and hops one column (by drop), the rest
/// as shipped: `tests/replacement.rs`'s `fast_donor`.
fn fast_donor(species: Species, dispersal: Dispersal) -> FloraConfig {
    let mut config = FloraConfig::default().drop_seeds_checked_each_tick().minimum_seeds();
    let sc = config.species_mut(species);
    sc.propagule_rate = 3.0;
    sc.reserve_cap = 40.0;
    sc.hop = 1;
    sc.dispersal = dispersal;
    config
}

// --- seeds -------------------------------------------------------------------------------

/// A donor at `(0, 0)` whose world holds one other face, `target`: every receipt names that
/// face, and the books close every tick. Returns the receipts.
fn deliveries_to_the_only_other_face(topology: Topology, dispersal: Dispersal, target: (u32, u32), ticks: u32) -> Vec<Site> {
    let (w, d) = (6, 6);
    let mut world = ground(w, d, topology, 3, 0.5, |x, z| (x, z) == (0, 0) || (x, z) == target);
    let mut flora = Flora::new(fast_donor(Species::Bloomcrown, dispersal));
    let wood = flora.config().species(Species::Bloomcrown).wood_max;
    assert!(flora.apply(&world, Command::SeedOnFace { site: face(0, 0), species: Species::Bloomcrown, wood }));
    let mut got = Vec::new();
    for t in 0..ticks {
        flora.step(&mut world);
        residuals_closed(&flora, &format!("{topology:?} {dispersal:?} tick {t}"));
        got.extend(flora.deliveries().iter().map(|r| r.recipient));
    }
    got
}

#[test]
fn a_seed_whose_only_landing_is_across_the_z_seam_or_the_corner_lands_there_on_a_torus() {
    // Drop with a one-column hop: from (0, 0) the candidates are the 3 x 3 block round it,
    // which on a torus holds (0, 5) (one row back across the z seam) and (5, 5) (the corner,
    // one column and one row back across both). Each is the only other face in its world.
    for target in [(0u32, 5u32), (5, 5)] {
        let got = deliveries_to_the_only_other_face(Topology::Torus, Dispersal::Drop, target, 6);
        assert!(!got.is_empty(), "{target:?}: no package left the donor");
        assert!(got.iter().all(|&s| s == face(target.0, target.1)), "{target:?}: {got:?}");
    }
    // The fat-tailed modes draw their own distances; whatever they reach, the only face
    // they can land on is the one across the seam.
    for dispersal in [Dispersal::Wind, Dispersal::Wald, Dispersal::Spores] {
        let got = deliveries_to_the_only_other_face(Topology::Torus, dispersal, (0, 5), 24);
        assert!(got.iter().all(|&s| s == face(0, 5)), "{dispersal:?}: {got:?}");
        assert!(!got.is_empty(), "{dispersal:?}: in 24 ticks nothing crossed the z seam to the only other face");
    }
}

#[test]
fn on_the_ring_the_strips_far_end_is_out_of_a_drops_reach() {
    // The same pair on a ring: (0, 0) and (0, 5) are the strip's glass and its back, five
    // rows apart, and a one-column drop reaches neither the back nor round a wall.
    for target in [(0u32, 5u32), (5, 5)] {
        let got = deliveries_to_the_only_other_face(Topology::Ring, Dispersal::Drop, target, 6);
        assert!(got.is_empty(), "{target:?}: a ring drop landed {got:?}");
    }
}

// --- roots -------------------------------------------------------------------------------

#[test]
fn a_thirsty_stand_drains_its_root_box_across_both_seams_and_nothing_else() {
    // Stonecushion keeps drinking down to the wilting point (`tests/plant_water.rs`), so with
    // a thirst no box can satisfy, after a few ticks every root cell sits at the wilting
    // point and every other cell is as it was. Root box: radius 2 round (0, 0), the face
    // cell and the one under it (rooting depth 2). On a 9 x 9 torus that is x and z in
    // {7, 8, 0, 1, 2}; on the ring z is clipped to {0, 1, 2}.
    let (w, d, r) = (9u32, 9u32, 2u32);
    let (wp, fc) = (Materials::DEFAULT.wilting_point(Material::Soil), Materials::DEFAULT.field_capacity(Material::Soil));
    let start = wp + 0.3 * (fc - wp);
    let near = |a: u32, n: u32, wraps: bool| if wraps { a.min(n - a) <= r } else { a <= r };
    for topology in [Topology::Torus, Topology::Ring] {
        let mut world = ground(w, d, topology, 7, start, |_, _| true);
        let mut config = FloraConfig::default();
        let sc = config.species_mut(Species::Stonecushion);
        sc.transpiration_m3_per_s = 1.0e3;
        sc.rooting_radius = r;
        sc.rooting_depth = 2;
        let mut flora = Flora::new(config);
        let wood = flora.config().species(Species::Stonecushion).wood_max;
        assert!(flora.apply(&world, Command::SeedOnFace { site: face(0, 0), species: Species::Stonecushion, wood }));
        for _ in 0..10 {
            flora.step(&mut world);
        }
        assert!(flora.view().ledger.transpired_m3 > 0.0, "{topology:?}: the stand drank nothing");
        let torus = topology == Topology::Torus;
        let v = world.view();
        let mut drained = 0;
        for z in 0..d {
            for x in 0..w {
                let in_box = near(x, w, true) && near(z, d, torus);
                for y in 1..=2u32 {
                    let p = v.pore_at(i64::from(x), y, z);
                    if in_box {
                        assert!((p - wp).abs() < 1e-9, "{topology:?}: root cell ({x}, {y}, {z}) left at {p}, not the wilting point {wp}");
                        drained += 1;
                    } else {
                        assert!((p - start).abs() < 1e-12, "{topology:?}: ({x}, {y}, {z}) is outside the root box and was touched: {p}");
                    }
                }
            }
        }
        let rows = if torus { 2 * r + 1 } else { r + 1 };
        assert_eq!(drained, (2 * r + 1) * rows * 2, "{topology:?}");
    }
}

// --- shade -------------------------------------------------------------------------------

/// The light a bloomcrown at `small` reads after one tick, with a vaulttree at `tall` (or
/// alone), on a flat soil world `9 × d`.
fn light_of(topology: Topology, d: u32, small: (u32, u32), tall: Option<(u32, u32)>) -> f64 {
    let mut world = ground(9, d, topology, 11, 0.5, |_, _| true);
    let mut config = FloraConfig::default();
    for s in Species::ALL {
        config.species_mut(s).propagule_rate = 0.0;
    }
    let mut flora = Flora::new(config);
    if let Some((x, z)) = tall {
        let wood = flora.config().species(Species::Vaulttree).wood_max;
        assert!(flora.apply(&world, Command::SeedOnFace { site: face(x, z), species: Species::Vaulttree, wood }));
    }
    let wood = flora.config().species(Species::Bloomcrown).wood_max * 0.2;
    assert!(flora.apply(&world, Command::SeedOnFace { site: face(small.0, small.1), species: Species::Bloomcrown, wood }));
    flora.step(&mut world);
    flora.view().stand_at(face(small.0, small.1)).map(|s| s.light).expect("the bloomcrown stands")
}

#[test]
fn a_crown_across_the_z_seam_shades_as_it_does_inside_and_not_on_the_ring() {
    // A tall vaulttree one row behind a small bloomcrown. Inside the world: tall at z = 12,
    // small at z = 13. Across the seam: tall at z = d - 1, small at z = 0. A torus cannot
    // tell the two apart. On the ring the seam pair is the strip's two ends, d - 1 rows
    // (31 m) apart, out of any crown's reach.
    let d = 32;
    let alone = light_of(Topology::Torus, d, (4, 13), None);
    let inside = light_of(Topology::Torus, d, (4, 13), Some((4, 12)));
    let seam = light_of(Topology::Torus, d, (4, 0), Some((4, d - 1)));
    let ring = light_of(Topology::Ring, d, (4, 0), Some((4, d - 1)));
    let ring_alone = light_of(Topology::Ring, d, (4, 0), None);
    assert!(inside < alone, "the fixture must shade at all: {inside} against {alone} alone");
    assert!((seam - inside).abs() <= 1e-12 * inside.abs().max(1.0), "across the seam {seam}, inside {inside}");
    assert!((ring - ring_alone).abs() <= 1e-12 * ring_alone.abs().max(1.0), "the ring's far end shaded its glass: {ring} against {ring_alone}");
}

// --- a rolled world ----------------------------------------------------------------------

/// The live stand count after `ticks` on a 16 x 16 soil torus at 1 m, from three founders
/// around `(cx, cz)`, under world seed `seed`.
fn grown(seed: u64, (cx, cz): (u32, u32), ticks: u32) -> (usize, f64) {
    let n = 16;
    let mut world = ground(n, n, Topology::Torus, seed, 0.5, |_, _| true);
    let mut flora = Flora::new(fast_donor(Species::Bloomcrown, Dispersal::Drop));
    let wood = flora.config().species(Species::Bloomcrown).wood_max;
    for (dx, dz) in [(0i64, 0i64), (1, -1), (-1, 1)] {
        let x = (i64::from(cx) + dx).rem_euclid(i64::from(n)) as u32;
        let z = (i64::from(cz) + dz).rem_euclid(i64::from(n)) as u32;
        assert!(flora.apply(&world, Command::SeedOnFace { site: face(x, z), species: Species::Bloomcrown, wood }));
    }
    for _ in 0..ticks {
        flora.step(&mut world);
    }
    residuals_closed(&flora, &format!("seed {seed} at ({cx}, {cz})"));
    let v = flora.view();
    (v.stands.len(), v.organic())
}

#[test]
fn founders_on_the_seams_corner_grow_the_same_stands_as_founders_in_the_middle() {
    // Rolled by (8, 8), founders round (8, 8) land round (0, 0): straddling both seams. On a
    // torus that is a translation, and a translation changes only which keyed draws each
    // site gets (seeds.rs keys them by site), as a different world seed does. So the rolled
    // arm and the middle arm are two samples of one distribution, and the seed-to-seed
    // spread is the tolerance. The test is a rank comparison over six world seeds per arm:
    // U counts the (rolled, middle) pairs where the rolled count is lower. Under the
    // hypothesis U is near 18 of 36; U <= 2 or U >= 34 has two-sided probability under 1%.
    // A seam that stops seeds walls the corner founders into a quarter of their room, and
    // every rolled run then lags (U near 36).
    let ticks = TICKS;
    let seeds = 1u64..=6;
    let middle: Vec<usize> = seeds.clone().map(|s| grown(s, (8, 8), ticks).0).collect();
    let rolled: Vec<usize> = seeds.map(|s| grown(s, (0, 0), ticks).0).collect();
    let u: usize = rolled.iter().map(|&r| middle.iter().filter(|&&m| r < m).count()).sum();
    let ties: usize = rolled.iter().map(|&r| middle.iter().filter(|&&m| r == m).count()).sum();
    eprintln!("stands after {ticks} ticks: middle {middle:?}, rolled {rolled:?}; U {u} (+ {ties} ties)");
    // Not saturated and not stalled, so a lag could show: the middle arm grew past its
    // three founders and has room left on the 256 faces.
    assert!(middle.iter().all(|&m| m > 3 && m < 256 * 3 / 4), "pick a tick count mid-growth: {middle:?}");
    let u2 = 2 * u + ties; // ties count half, doubled to stay whole
    assert!(u2 > 2 * 2 && u2 < 2 * 34, "the rolled arm grows differently: middle {middle:?}, rolled {rolled:?}, 2U {u2}");
}

const TICKS: u32 = 40;
