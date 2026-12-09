//! **STONECUSHION-2, runners keep to thin soil, independent pass** (Wrysk 2026-12-08: "most
//! spread by runners"; it "does not root on fully bare rock"). A stonecushion spreading by
//! offsets puts its daughters only on neighbouring faces its own gates pass: a crack, never
//! bare rock (no soil in its root box) and never soil deeper than its thin-soil limit. The
//! runner share here is an explicit 1 (every package a runner), not the tuned default.
//!
//! The plot, 0.25 m voxels, ring of 5 x 5 columns at noon, no rain or evaporation, rows 1..=2
//! solid. The cushion's root box is the 2 cells under its face (`rooting_radius` 0):
//! - a crack: rock on top, soil under it: half the box soil (passes a limit of 0.6);
//! - deep soil: both soil: all the box (fails 0.6);
//! - bare rock: no soil: no water to read, so the water gate fails at any limit.
//!
//! Row z = 2 is, by x: deep, deep, crack (the donor), crack, crack; x wraps, so the last crack
//! is beside the first deep face. Every other row is bare rock.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Site, Species, SpeciesConfig};

const CUSHION: Species = Species::Stonecushion;
const N: u32 = 5;
const ROW: u32 = 2;
const DONOR_X: u32 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ground {
    Crack,
    Deep,
    Bare,
}

fn ground_at(x: u32, z: u32) -> Ground {
    match (x, z) {
        (0 | 1, ROW) => Ground::Deep,
        (_, ROW) => Ground::Crack,
        _ => Ground::Bare,
    }
}

fn plot() -> World {
    let mut grid = VoxelConfig {
        width: N,
        height: 8,
        depth: N,
        voxel_m: 0.25,
        seed: 1208,
        topology: Topology::Ring,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_atmosphere_m3: 0.0,
        day: DayClock { start_hour: 12.0, plant_night_factor: 1.0, ..DayClock::default() },
        ..VoxelConfig::default()
    };
    grid.climate.cc_per_c = 0.0;
    let mut world = World::empty(grid);
    let m = world.config().materials.clone();
    let wilt = m.wilting_point(Material::Soil);
    let pore = wilt + 0.5 * (m.field_capacity(Material::Soil) - wilt);
    let water = pore * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for x in 0..N {
        for z in 0..N {
            for y in 1..=2u32 {
                let soil = match ground_at(x, z) {
                    Ground::Deep => true,
                    Ground::Crack => y == 1,
                    Ground::Bare => false,
                };
                if soil {
                    world.apply(WorldCommand::AddWater { x: x.into(), y, z, volume_m3: water });
                    world.apply(WorldCommand::SetMaterial { x: x.into(), y, z, material: Material::Soil });
                } else {
                    world.apply(WorldCommand::SetMaterial { x: x.into(), y, z, material: Material::Rock });
                }
            }
        }
    }
    world
}

/// The cushion alone, every gate open but water-in-the-box and the thin-soil limit; every
/// package a runner, runners one face out (diagonals included), packages fast. Every other
/// species quiet.
fn config(limit: f64) -> FloraConfig {
    let mut fc = FloraConfig { groundcover_field: false, ..FloraConfig::default() };
    for sp in Species::ALL {
        fc.species_mut(sp).propagule_rate = 0.0;
    }
    let sc: &mut SpeciesConfig = fc.species_mut(CUSHION);
    sc.rooting_depth = 2;
    sc.rooting_radius = 0;
    sc.establish_soil_share_max = limit;
    sc.establish_water_min = 0.0;
    sc.establish_saturated_max = 1.0;
    sc.establish_light_min = 0.0;
    sc.establish_light_margin = 0.0;
    sc.drown_depth_m = 1.0;
    sc.propagule_rate = 0.05;
    sc.clonal_share = 1.0;
    sc.runner_reach = 1;
    fc
}

/// Every cushion stand ever seen in `ticks` from one donor on the middle crack, by the
/// ground under it, and the runner births the ledger counted.
fn spread(limit: f64, ticks: u32) -> (Vec<(Site, Ground)>, u64) {
    let mut world = plot();
    let mut flora = Flora::new(config(limit));
    let wood = flora.view().config.species(CUSHION).wood_max;
    assert!(
        flora.apply(&world, Command::Seed { x: DONOR_X.into(), z: ROW, species: CUSHION, wood }),
        "fixture: the donor on the middle crack"
    );
    let mut seen: Vec<(Site, Ground)> = Vec::new();
    for _ in 0..ticks {
        world.step();
        flora.step(&mut world);
        for s in flora.view().stands.iter().filter(|s| s.species == CUSHION) {
            let entry = (s.site, ground_at(s.site.x, s.site.z));
            if !seen.contains(&entry) {
                seen.push(entry);
            }
        }
    }
    (seen, flora.view().ledger.clonal_births[CUSHION.index()])
}

/// **Runners go only onto thin soil.** Under a limit of 0.6 the donor's offsets fill the two
/// cracks beside it in the row and nothing else: no stand is ever seen on bare rock or deep
/// soil. With the limit lifted (1.0) the same runners also take the deep faces, and still
/// never bare rock: so the first case fails if the runner path skips the thin-soil gate.
///
/// Catches: the runner target chosen by a gate set without the thin-soil gate (a daughter
/// on deep soil); a runner sent to any free neighbouring face (a daughter on bare rock);
/// runners that never leave (no birth: the check above would be empty).
#[test]
fn runners_root_on_cracks_never_on_bare_rock_or_deep_soil() {
    const TICKS: u32 = 400;
    let (gated, births) = spread(0.6, TICKS);
    assert!(births >= 1, "fixture: the donor sent runners ({births} births in {TICKS} ticks)");
    let cracks = gated.iter().filter(|(s, g)| *g == Ground::Crack && s.x != DONOR_X).count();
    assert!(cracks >= 1, "no daughter on a crack: {gated:?}");
    assert!(gated.iter().all(|(_, g)| *g == Ground::Crack), "a cushion off the cracks under a limit of 0.6: {gated:?}");

    let (open, _) = spread(1.0, TICKS);
    assert!(open.iter().any(|(_, g)| *g == Ground::Deep), "fixture: with no limit the runners take deep soil too: {open:?}");
    assert!(open.iter().all(|(_, g)| *g != Ground::Bare), "a cushion on bare rock: {open:?}");
}
