//! Three colonists build from a supplied blueprint, cook two portions and arm for a hunt.
//! The grazer is placed after cooking. Its first hunt offer is made before ordering the spear.
use anyhow::{Result, ensure};
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_colony::{self as colony, BioFood, BuildingKind, Stock, blueprints, jobs};
use cubarium_voxel_fauna::{BodySpec, Departure, Fauna, FaunaConfig, Founder, Placed, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::{Sim, SimConfig, edit::At, staged::Residuals};

const V: f64 = 0.25;
const FLOOR: u32 = 2;
const PORTIONS: u32 = 2;

fn main() -> Result<()> {
    let mut world = World::empty(Config { width: 36, height: 12, depth: 18, voxel_m: V, ..Config::default() });
    for z in 0..18 {
        for x in 0..36 {
            for y in 1..=FLOOR {
                if y == FLOOR && (18..24).contains(&x) && (10..14).contains(&z) {
                    continue;
                }
                // A rock basin keeps the pond available while the builders work.
                let material = if (17..=24).contains(&x) && (9..=14).contains(&z) { Material::Bedrock } else { Material::Soil };
                world.apply(Command::SetMaterial { x, y, z, material });
            }
        }
    }
    for z in 10..14 {
        for x in 18..24 {
            world.apply(Command::AddWater { x, y: FLOOR, z, volume_m3: V.powi(3) });
        }
    }
    let mut sim = Sim::new(
        world,
        Flora::new(FloraConfig::default()),
        Fauna::new(FaunaConfig::default()),
        SimConfig { threads: 1, overlap: false, water_every: 1 },
        None,
    );
    let at = [7.5 * V, 3.0 * V, 7.5 * V];
    let (_, n) = sim.land(at, Some(3)).map_err(anyhow::Error::msg)?;
    ensure!(n == 3, "expected three colonists, landed {n}");
    for (food, organic) in [(BioFood::Wood, 2.0), (BioFood::Fruit, 2.0), (BioFood::Meat, 0.5)] {
        colony::place_item(sim.fauna_mut(), Stock::bio(food, Taken { organic, mineral: 0.01 * organic, energy: organic }), at)
            .map_err(anyhow::Error::msg)?;
    }
    colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), at).map_err(anyhow::Error::msg)?;
    let mut place = |kind, x, z| {
        let bp = blueprints::plan(sim.fauna().config(), kind, [x, FLOOR, z], &sim.world().view());
        blueprints::place(sim.fauna_mut(), bp).map_err(anyhow::Error::msg)
    };
    let grill = place(BuildingKind::Grill, 11, 6)?;
    let bench = place(BuildingKind::Workbench, 6, 10)?;
    blueprints::grant_supply(sim.fauna_mut(), grill).map_err(anyhow::Error::msg)?;
    jobs::craft::order(sim.fauna_mut(), grill, PORTIONS).map_err(anyhow::Error::msg)?;
    let mut built_at = None;
    let mut hunt = None;
    let mut refused = false;
    let mut armed = false;
    let mut bare_starts = 0;
    let mut armed_starts = 0;
    let mut last_hunt = None;
    for tick in 1..=600 * u64::from(TICK_HZ) {
        sim.step();
        let s = sim.fauna().ecs().resource::<colony::ColonyState>();
        let b = s.buildings.get(grill).unwrap();
        if b.complete && built_at.is_none() {
            built_at = Some(tick);
        }
        let cooked = PORTIONS - b.craft.remaining;
        if cooked == PORTIONS && hunt.is_none() {
            let Placed::Body { id, .. } = sim
                .edit(|e| {
                    e.place_animal(
                        Founder::Browser,
                        At::Face { x: 16, y: FLOOR, z: 6 },
                        BodySpec { fullness: Some(1.0), ..Default::default() },
                    )
                })
                .map_err(anyhow::Error::msg)?
            else {
                anyhow::bail!("expected a grazer")
            };
            hunt = Some(jobs::hunt::designate(sim.fauna_mut(), id).map_err(anyhow::Error::msg)?);
            continue;
        }
        if let Some(d) = hunt.and_then(|id| s.designations.get(id)) {
            if !refused && d.refusals.iter().any(|r| r.why == colony::designate::Refuse::Danger) {
                refused = true;
                jobs::craft::order(sim.fauna_mut(), bench, 1).map_err(anyhow::Error::msg)?;
                continue;
            }
            if let colony::Status::Claimed(id) = d.status {
                let with_spear = colony::colonist(sim.fauna(), id).is_some_and(|(_, _, c, _)| c.spear.is_some());
                armed |= with_spear;
                if last_hunt != Some(id) {
                    if with_spear {
                        armed_starts += 1;
                    } else {
                        bare_starts += 1;
                    }
                }
                last_hunt = Some(id);
            } else {
                last_hunt = None;
            }
        }
        let kills = sim.fauna().view().ledger.deaths_by_cause[Departure::Killed { by: Founder::Colonist }.index()];
        if armed && kills == 1 {
            ensure!(bare_starts == 0 && refused && cooked == PORTIONS);
            let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
            ensure!(r.out_of(1e-8).is_none(), "ledger {:?}", r.out_of(1e-8));
            println!(
                "colonists={n} grill_build_s={} meals={cooked} water_L={} wood_org={} spears={} bare_hunts={bare_starts} bare_kills=0 armed_hunts={armed_starts} armed_kills={kills}",
                built_at.unwrap() as f64 / f64::from(TICK_HZ),
                s.ledger.water_cooked_m3 * 1000.0,
                s.ledger.burned_out.organic,
                1 - s.buildings.get(bench).unwrap().craft.remaining
            );
            return Ok(());
        }
    }
    anyhow::bail!("scenario incomplete: build tick {built_at:?}, bare refusal {refused}, armed hunt {armed}")
}
