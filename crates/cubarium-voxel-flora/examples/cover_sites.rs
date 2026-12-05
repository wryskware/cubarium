//! **Where the ground covers stand on a saved world** (SUCCULENT read-out): for stonecushion,
//! springturf and velvetpad, the stands by support material (rock or soil), by their root
//! box's mean available water (dry < 0.2, mid, wet >= 1 = field capacity and over), and by
//! sky (< 0.6, >= 0.6), with how many are cured and their summed foliage. Read only.
//!
//! `cargo run --release -p cubarium-voxel-flora --example cover_sites -- <save dir>...`
//! (each a directory holding `world.bin` and `flora.bin`, as `voxel_census save=` writes).
use std::collections::BTreeMap;

use cubarium_voxel::{Material, World};
use cubarium_voxel_flora::Species;

fn main() -> anyhow::Result<()> {
    for dir in std::env::args().skip(1).map(std::path::PathBuf::from) {
        let read = |n: &str| -> anyhow::Result<Vec<u8>> { Ok(std::fs::read(dir.join(n))?) };
        let world = World::load(&read("world.bin")?)?;
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin")?, &world)?;
        let v = world.view();
        let c = v.config;
        let wrap = c.wrap();
        let mats = c.materials;
        let (wp, fc) = (mats.wilting_point(Material::Soil), mats.field_capacity(Material::Soil));
        // (species, support, water, sky) -> (stands, cured, foliage)
        let mut tally: BTreeMap<(&str, &str, &str, &str), (u32, u32, f64)> = BTreeMap::new();
        for s in flora.view().stands {
            if !matches!(s.species, Species::Stonecushion | Species::Springturf | Species::Velvetpad) {
                continue;
            }
            let sc = flora.config().species(s.species);
            let site = s.site;
            let support = match v.material[c.index(i64::from(site.x), site.y, site.z)] {
                Material::Soil => "soil",
                Material::Rock | Material::Bedrock => "rock",
                _ => "other",
            };
            let (mut aw, mut n) = (0.0, 0u32);
            let span = sc.rooting_depth.min(site.y + 1);
            for z in wrap.z_span(site.z, sc.rooting_radius).iter() {
                for y in site.y + 1 - span..=site.y {
                    for x in wrap.x_span(site.x, sc.rooting_radius).iter() {
                        let i = c.index(i64::from(x), y, z);
                        if v.material[i] == Material::Soil {
                            aw += (v.pore(i) - wp) / (fc - wp);
                            n += 1;
                        }
                    }
                }
            }
            let mean = if n > 0 { aw / f64::from(n) } else { 0.0 };
            let water = if mean < 0.2 { "dry" } else if mean < 1.0 { "mid" } else { "wet" };
            let sky = if v.sky_visibility(i64::from(site.x), site.y, site.z) < 0.6 { "shade" } else { "open" };
            let e = tally.entry((s.species.name(), support, water, sky)).or_default();
            e.0 += 1;
            e.1 += u32::from(s.cured);
            e.2 += s.foliage;
        }
        println!("save {}", dir.display());
        println!("species support water sky stands cured foliage");
        for ((sp, support, water, sky), (n, cured, fol)) in tally {
            println!("{sp} {support} {water} {sky} {n} {cured} {fol:.4}");
        }
    }
    Ok(())
}
