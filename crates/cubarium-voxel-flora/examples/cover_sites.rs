//! **Where the ground covers stand on a saved world** (SUCCULENT read-out): for stonecushion,
//! springturf and velvetpad, the stands by support material (rock or soil), by their root
//! box's mean available water (dry < 0.2, mid, wet >= 1 = field capacity and over), and by
//! sky (< 0.6, >= 0.6), with how many are cured and their summed foliage. Read only.
//! STONECUSHION-ROCK adds the soil's depth: `thin` where soil is at most 0.3 of the root box's
//! cells (the stonecushion's thin-soil gate), `deep` above, and the stands whose root-box mean
//! available water is below 0.5 (`low`).
//! STONECUSHION-2 adds one `clumps` line: the stonecushion's stands in groups, two stands
//! in one group when they are within two faces of each other on each axis (the same
//! support row give or take two): how many groups, how many of them hold two or more
//! stands, and the group sizes, largest first.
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
        // (species, support, soil depth, water, sky) -> (stands, cured, foliage, low water)
        let mut tally: BTreeMap<(&str, &str, &str, &str, &str), (u32, u32, f64, u32)> = BTreeMap::new();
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
            // The thin-soil gate's denominator: the whole box, past the floor and walls too.
            let cells = (2 * sc.rooting_radius + 1).pow(2) * sc.rooting_depth;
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
            let depth = if f64::from(n) <= 0.3 * f64::from(cells.max(1)) { "thin" } else { "deep" };
            let sky = if v.sky_visibility(i64::from(site.x), site.y, site.z) < 0.6 { "shade" } else { "open" };
            let e = tally.entry((s.species.name(), support, depth, water, sky)).or_default();
            e.0 += 1;
            e.1 += u32::from(s.cured);
            e.2 += s.foliage;
            e.3 += u32::from(mean < 0.5);
        }
        println!("save {}", dir.display());
        println!("species support depth water sky stands cured foliage low");
        for ((sp, support, depth, water, sky), (n, cured, fol, low)) in tally {
            println!("{sp} {support} {depth} {water} {sky} {n} {cured} {fol:.4} {low}");
        }
        let cushions: Vec<_> = flora.view().stands.iter().filter(|s| s.species == Species::Stonecushion).map(|s| s.site).collect();
        let sizes = clumps(&cushions, |a, b| {
            let dx = a.x.abs_diff(b.x);
            let dx = dx.min(c.width - dx);
            let dz = a.z.abs_diff(b.z);
            let dz = if wrap.wrap_z { dz.min(c.depth - dz) } else { dz };
            dx <= 2 && dz <= 2 && a.y.abs_diff(b.y) <= 2
        });
        println!(
            "clumps stonecushion stands {} groups {} of_two_or_more {} sizes {:?}",
            cushions.len(),
            sizes.len(),
            sizes.iter().filter(|&&n| n >= 2).count(),
            sizes
        );
    }
    Ok(())
}

/// Group sizes of `sites` linked by `near` (union-find over every pair), largest first.
fn clumps<T>(sites: &[T], near: impl Fn(&T, &T) -> bool) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..sites.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for i in 0..sites.len() {
        for j in i + 1..sites.len() {
            if near(&sites[i], &sites[j]) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a] = b;
            }
        }
    }
    let mut size = vec![0usize; sites.len()];
    for i in 0..sites.len() {
        size[root(&mut parent, i)] += 1;
    }
    let mut out: Vec<usize> = size.into_iter().filter(|&n| n > 0).collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    out
}
