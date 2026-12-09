//! **Where a ground cover's seed goes on a saved world** (ROCK-FOUNDERS read-out): for
//! stonecushion, springturf and velvetpad, the ledger's seed lines (asked, funded, landed,
//! germinated, died, lost), the stands that can send seed (wood at `donor_min`, reserve above
//! the donor floor), the seeds still banked by the first gate their face fails, and the
//! chance that one wind seed from each stand lands on a face that passes every gate and holds
//! no plant (the wind kernel drawn here, `seeds::wind_offset`'s Lomax law). Read only.
//!
//! `cargo run --release -p cubarium-voxel-flora --example seed_fate -- <save dir>...`
//! (each a directory holding `world.bin` and `flora.bin`, as `voxel_census save=` writes).
use std::collections::BTreeMap;

use cubarium_voxel::{Material, World};
use cubarium_voxel_flora::{FaceLayer, Site, Species, adult_light_cover, establishment_gates, highest_support};

/// A small keyed generator for the kernel draws (splitmix64): read-out only.
struct Mix(u64);
impl Mix {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn main() -> anyhow::Result<()> {
    for dir in std::env::args().skip(1).map(std::path::PathBuf::from) {
        let read = |n: &str| -> anyhow::Result<Vec<u8>> { Ok(std::fs::read(dir.join(n))?) };
        let world = World::load(&read("world.bin")?)?;
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin")?, &world)?;
        let v = world.view();
        let c = v.config;
        let fv = flora.view();
        let l = fv.ledger;
        println!("save {} (flora tick {})", dir.display(), fv.tick);
        let held = |s: &Site| fv.stands.iter().find(|t| t.site == *s && t.place == FaceLayer::Plant).map(|t| t.species);
        let mat = |s: &Site| match v.material_at(i64::from(s.x), s.y, s.z) {
            Material::Soil => "soil",
            Material::Rock | Material::Bedrock => "rock",
            _ => "other",
        };
        for species in [Species::Stonecushion, Species::Springturf, Species::Velvetpad] {
            let sc = fv.config.species(species);
            let k = species.index();
            let package = f64::from(sc.seed_mass.max(1)) * sc.alive_min / sc.propagule_split[0].max(f64::MIN_POSITIVE);
            let gate = |s: &Site| -> &'static str {
                let g = establishment_gates(&v, *s, sc);
                if !g.ground_ok {
                    "built"
                } else if g.soil_voxels == 0 {
                    "no-soil-in-box"
                } else if !g.soil_ok {
                    "thick-soil"
                } else if !g.pore_ok {
                    "pore-floor"
                } else if !g.aeration_ok {
                    "saturation"
                } else if !g.depth_ok {
                    "standing-water"
                } else if !g.light_ok {
                    "sky"
                } else if adult_light_cover(sc, v.sky_visibility(i64::from(s.x), s.y, s.z)) < 1.0 {
                    "adult-light"
                } else {
                    "PASS"
                }
            };
            println!("== {}", species.name());
            println!(
                "ledger: asked {:.4} funded {:.4} landed {:.4} (= {:.0} packages of {:.5}); seeds landed {} germinated {} died {} lost {}; runner births {}; overtopped {}",
                l.propagule_requested[k], l.propagule_funded[k], l.propagule_landed[k], l.propagule_landed[k] / package, package,
                l.seeds_landed[k], l.seeds_germinated[k], l.seeds_died[k], l.seeds_lost[k], l.clonal_births[k], l.overtopped[k]
            );
            let mine: Vec<_> = fv.stands.iter().filter(|t| t.species == species).collect();
            let donors = mine.iter().filter(|t| t.wood >= sc.donor_min).count();
            let funded = mine
                .iter()
                .filter(|t| t.wood >= sc.donor_min && t.reserve > sc.donor_reserve_floor * sc.reserve_cap * t.wood)
                .count();
            let cured = mine.iter().filter(|t| t.cured).count();
            let mut on: BTreeMap<&str, u32> = BTreeMap::new();
            for t in &mine {
                *on.entry(mat(&t.site)).or_default() += 1;
            }
            println!(
                "stands {} {:?}: wood >= donor_min {}, of them reserve above the donor floor {}; cured {}",
                mine.len(), on, donors, funded, cured
            );
            // Seeds still banked, by (material, first failing gate, what holds the face).
            let mut bank: BTreeMap<(&str, &str, &str), u64> = BTreeMap::new();
            for g in fv.ground {
                let n: f64 = g.seeds.iter().filter(|s| s.species == species).map(|s| s.organic).sum();
                if n > 0.0 {
                    let seeds = (n / package).round() as u64;
                    let who = held(&g.site).map_or("bare", |s| s.name());
                    *bank.entry((mat(&g.site), gate(&g.site), who)).or_default() += seeds;
                }
            }
            println!("banked seeds by (material, first failing gate, holder): {bank:?}");
            // One wind seed's landing per stand, drawn `DRAWS` times: the share that falls on
            // a face passing every gate with no plant on it, and on a passing face at all.
            if sc.dispersal != cubarium_voxel_flora::Dispersal::Wind || mine.is_empty() {
                continue;
            }
            const DRAWS: u32 = 4000;
            let a = fv.config.wind_scale_hops * f64::from(sc.hop.max(1));
            let shape = fv.config.wind_shape;
            let cap = f64::from(c.width.max(c.depth));
            let mut memo: BTreeMap<(u32, u32), (bool, bool, &str)> = BTreeMap::new();
            let (mut free_pass, mut pass, mut total) = (0u64, 0u64, 0u64);
            let mut by_gate: BTreeMap<&str, u64> = BTreeMap::new();
            for (i, t) in mine.iter().enumerate() {
                let mut rng = Mix(0x5EED ^ (i as u64) << 20);
                for _ in 0..DRAWS {
                    let u = rng.unit();
                    let r = (a * ((1.0 - u).powf(-1.0 / shape) - 1.0)).min(cap);
                    let th = std::f64::consts::TAU * rng.unit();
                    let (s, co) = th.sin_cos();
                    let (mut dx, mut dz) = ((r * co).round() as i64, (r * s).round() as i64);
                    if (dx, dz) == (0, 0) {
                        (dx, dz) = (co.round() as i64, s.round() as i64);
                    }
                    let x = (i64::from(t.site.x) + dx).rem_euclid(i64::from(c.width)) as u32;
                    let z = i64::from(t.site.z) + dz;
                    if z < 0 || z >= i64::from(c.depth) {
                        continue;
                    }
                    let z = z as u32;
                    let e = *memo.entry((x, z)).or_insert_with(|| match highest_support(&v, i64::from(x), z) {
                        Some(site) => {
                            let g = gate(&site);
                            (g == "PASS", g == "PASS" && held(&site).is_none(), g)
                        }
                        None => (false, false, "no-support"),
                    });
                    total += 1;
                    pass += u64::from(e.0);
                    free_pass += u64::from(e.1);
                    *by_gate.entry(if e.0 && !e.1 { "PASS-held" } else { e.2 }).or_default() += 1;
                }
            }
            println!(
                "wind seed landings drawn {total}: on a passing face {:.3}, on a passing face with no plant {:.3}; by landing face {:?}",
                pass as f64 / total.max(1) as f64,
                free_pass as f64 / total.max(1) as f64,
                by_gate.iter().map(|(g, n)| (*g, (*n as f64 / total.max(1) as f64 * 1000.0).round() / 1000.0)).collect::<BTreeMap<_, _>>()
            );
            // Each stand's store against the donor floor, its size, and the faces a runner of
            // it could root on now: within `runner_reach` columns, within a voxel of its
            // height (`seeds::support_near`), every gate passing, no plant there.
            let near = |home: Site| -> usize {
                let r = i64::from(sc.runner_reach);
                let mut n = 0;
                for dz in -r..=r {
                    for dx in -r..=r {
                        let z = i64::from(home.z) + dz;
                        if (dx, dz) == (0, 0) || z < 0 || z >= i64::from(c.depth) {
                            continue;
                        }
                        let x = (i64::from(home.x) + dx).rem_euclid(i64::from(c.width));
                        let found = [Some(home.y), home.y.checked_add(1), home.y.checked_sub(1)]
                            .into_iter()
                            .flatten()
                            .find(|&y| v.is_support(x, y, z as u32) && !v.material_at(x, y, z as u32).is_built());
                        if let Some(y) = found {
                            let site = Site { x: x as u32, y, z: z as u32 };
                            n += usize::from(gate(&site) == "PASS" && held(&site).is_none());
                        }
                    }
                }
                n
            };
            let mut with_room = 0;
            for t in &mine {
                let room = near(t.site);
                with_room += usize::from(room > 0);
                println!(
                    "  stand {:?} {} wood/max {:.2} reserve/(cap*wood) {:.2} (floor {:.2}) foliage/(alpha*wood) {:.2} moisture {:.2} parcel/package {:.2} runner faces {}",
                    t.site, mat(&t.site), t.wood / sc.wood_max, t.reserve / (sc.reserve_cap * t.wood).max(f64::MIN_POSITIVE),
                    sc.donor_reserve_floor, t.foliage / (sc.alpha * t.wood).max(f64::MIN_POSITIVE), t.moisture, t.parcel / package, room
                );
            }
            println!("stands with a free face a runner could root on (runner_reach {}): {with_room} of {}", sc.runner_reach, mine.len());
            // The same draw from every passing face no plant holds, as if a stand stood there:
            // by the origin's material, the share of seeds that land on another such face.
            let mut from: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
            let mut origins = 0u64;
            for z in 0..c.depth {
                for x in 0..c.width {
                    let Some(o) = highest_support(&v, i64::from(x), z) else { continue };
                    if !memo.entry((x, z)).or_insert_with(|| { let g = gate(&o); (g == "PASS", g == "PASS" && held(&o).is_none(), g) }).1 {
                        continue;
                    }
                    origins += 1;
                    let mut rng = Mix(0xFACE ^ (u64::from(x) << 20) ^ u64::from(z));
                    let e = from.entry(mat(&o)).or_default();
                    e.0 += 1;
                    for _ in 0..200 {
                        let u = rng.unit();
                        let r = (a * ((1.0 - u).powf(-1.0 / shape) - 1.0)).min(cap);
                        let th = std::f64::consts::TAU * rng.unit();
                        let (s, co) = th.sin_cos();
                        let (mut dx, mut dz) = ((r * co).round() as i64, (r * s).round() as i64);
                        if (dx, dz) == (0, 0) {
                            (dx, dz) = (co.round() as i64, s.round() as i64);
                        }
                        let tx = (i64::from(x) + dx).rem_euclid(i64::from(c.width)) as u32;
                        let tz = i64::from(z) + dz;
                        if tz < 0 || tz >= i64::from(c.depth) {
                            continue;
                        }
                        let tz = tz as u32;
                        let hit = memo.entry((tx, tz)).or_insert_with(|| match highest_support(&v, i64::from(tx), tz) {
                            Some(site) => {
                                let g = gate(&site);
                                (g == "PASS", g == "PASS" && held(&site).is_none(), g)
                            }
                            None => (false, false, "no-support"),
                        });
                        e.1 += 1;
                        e.2 += u64::from(hit.1);
                    }
                }
            }
            println!(
                "skyline faces passing with no plant {origins}; a seed from one lands on another, by origin material (origins, share): {:?}",
                from.iter().map(|(m, (n, d, h))| (*m, *n, (*h as f64 / (*d).max(1) as f64 * 1000.0).round() / 1000.0)).collect::<Vec<_>>()
            );
        }
    }
    Ok(())
}
