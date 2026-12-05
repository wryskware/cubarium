//! **SUCCULENT probe: a stonecushion mat on dry rock through a dry spell**, today's numbers
//! against the succulent's, on one plot. Changes nothing in the sim; flora only, no rain, no
//! animals, no newcomers (propagules off).
//!
//! `cargo run --release -p cubarium-voxel-flora --example stonecushion_plot -- [SECONDS] [EVERY_S]`
//!
//! The plot is 12 x 12 columns at 0.125 m: a rock support (row 2) over one soil row (row 1),
//! so each cushion's root box holds the soil voxel under it and its neighbours'. Columns
//! `z < 6` start their soil at available water 1.0 (a full pocket), `z > 6` at 0.15 (a pocket
//! already part dry); `z = 6` is rock to the floor and holds no stand. Every other column
//! is seeded with one cushion at half its `wood_max`. Each arm prints, every `EVERY_S`
//! seconds, per strip: mean available water of its soil, stands alive, cured, and the sums of
//! foliage, wood and reserve.
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Species};

const W: u32 = 12;
const D: u32 = 12;
const SPLIT: u32 = 6;

/// The stonecushion's numbers before SUCCULENT (2026-12-05).
fn today(c: &mut FloraConfig) {
    let s = c.species_mut(Species::Stonecushion);
    s.light_half = 0.3;
    s.reserve_cap = 0.5;
    s.transpiration_m_per_s = 0.048 / 7200.0;
    s.defence_per_bite = 0.003;
    s.establish_light_min = 0.4;
    s.cure_water = 0.0;
    s.cure_after_s = 0.0;
    s.cure_shed = 0.0;
    s.cure_upkeep = 1.0;
    s.cure_resume_water = 0.0;
    s.cure_cover = 0.0;
}

fn run(name: &str, old: bool, seconds: f64, every_s: f64) {
    let mut cfg = VoxelConfig { width: W, height: 6, depth: D, voxel_m: 0.125, seed: 7, rain_m_per_s: 0.0, ..VoxelConfig::default() };
    cfg.closed_water_budget = false;
    let mut world = World::empty(cfg);
    let mats = world.config().materials;
    let (wp, fc, cap) = (mats.wilting_point(Material::Soil), mats.field_capacity(Material::Soil), mats.pore_capacity(Material::Soil));
    let vol = world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            if z == SPLIT {
                world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Rock });
            } else {
                let aw = if z < SPLIT { 1.0 } else { 0.15 };
                world.apply(WorldCommand::AddWater { x, y: 1, z, volume_m3: (wp + aw * (fc - wp)) * cap * vol });
                world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
            }
            world.apply(WorldCommand::SetMaterial { x, y: 2, z, material: Material::Rock });
        }
    }
    let mut fconf = FloraConfig::default().rescaled_to(0.125);
    if old {
        today(&mut fconf);
    }
    for sp in Species::ALL {
        fconf.species_mut(sp).propagule_rate = 0.0;
    }
    let wood = 0.5 * fconf.species(Species::Stonecushion).wood_max;
    let mut flora = Flora::new(fconf);
    let mut seeded = 0;
    for z in 0..D {
        for x in 0..i64::from(W) {
            if z != SPLIT && flora.apply(&world, Command::Seed { x, z, species: Species::Stonecushion, wood }) {
                seeded += 1;
            }
        }
    }
    println!("arm {name}: seeded {seeded} cushions, wood {wood:.5} each");
    println!("arm t_s strip aw alive cured foliage wood reserve transpired_m3");
    let ticks = (seconds / DT).round() as u64;
    let every = (every_s / DT).round().max(1.0) as u64;
    let l0 = world.view().ledger.transpiration_out;
    for k in 0..=ticks {
        if k % every == 0 {
            let v = world.view();
            let fv = flora.view();
            for (strip, wet) in [("full", true), ("part", false)] {
                let mut aw = (0.0, 0u32);
                for z in (0..D).filter(|&z| z != SPLIT && (z < SPLIT) == wet) {
                    for x in 0..i64::from(W) {
                        let i = v.config.index(x, 1, z);
                        aw.0 += (v.pore(i) - wp) / (fc - wp);
                        aw.1 += 1;
                    }
                }
                let (mut alive, mut cured, mut fol, mut wd, mut q) = (0, 0, 0.0, 0.0, 0.0);
                for s in fv.stands.iter().filter(|s| s.species == Species::Stonecushion && (s.site.z < SPLIT) == wet) {
                    alive += 1;
                    cured += u32::from(s.cured);
                    fol += s.foliage;
                    wd += s.wood;
                    q += s.reserve;
                }
                println!("{name} {:.0} {strip} {:.3} {alive} {cured} {fol:.5} {wd:.5} {q:.5} {:.3e}",
                    k as f64 * DT, aw.0 / f64::from(aw.1.max(1)), v.ledger.transpiration_out - l0);
            }
        }
        if k < ticks {
            world.step();
            flora.step_clocked(&mut world, 1);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: f64 = args.next().map_or(4320.0, |a| a.parse().expect("SECONDS"));
    let every_s: f64 = args.next().map_or(720.0, |a| a.parse().expect("EVERY_S"));
    run("today", true, seconds, every_s);
    run("succulent", false, seconds, every_s);
}
