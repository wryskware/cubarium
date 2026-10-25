//! **REED-HABITAT's probe**: the siphonreed's candidate founder sites at the moment founders
//! are placed, under the direct and the simulated founding, split by where the water is.
//!
//! One terrain is generated per mode (same seed, so the same ground), pre-rolled exactly as
//! the founding pre-rolls it ([`habitat::pre_roll_watched`]: direct = settle + pour + flood
//! map, simulate = the stepped shower, drain, lake rest and stream watch), and every support
//! face is put through the reed's own placement gates as the seeder applies them: the
//! flora's establishment gates and adult light cover on terrain sky, the flood map
//! (`wettest <= drown_depth_m`) and the lake-margin rule (copied from `habitat::lake_margin`).
//! Shading by crowns placed earlier and sites taken by earlier species are left out (the
//! same for both modes). Then both worlds' water alone is stepped `minutes=` and the
//! simulated founding's candidates are read again: does their water last?
//!
//! `reed_site_probe [config=FILE.toml] [set=KEY=VALUE ...] [seed=1] [threads=16] [minutes=10]
//! [species=siphonreed|umbrellafrond]` (umbrellafrond: no lake-margin or standing-water rule)
use cubarium_voxel::World;
use cubarium_voxel_flora::{Site, Species, SpeciesConfig, adult_light_cover, establishment_gates_with_sky};
use cubarium_voxel_sim::habitat::{self, FoundingWatch, PreRoll};

struct Quiet;
impl FoundingWatch for Quiet {}

/// Where the water a face stands in or beside sits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Water {
    Lake,
    Pool,
    Perched,
    Unbasined,
    Dry,
}
const KINDS: [Water; 5] = [Water::Lake, Water::Pool, Water::Perched, Water::Unbasined, Water::Dry];

struct Masks {
    lake: Vec<bool>,
    pool: Vec<bool>,
    perched: Vec<bool>,
}

fn masks(world: &World) -> Masks {
    let n = world.config().cells();
    let (lake, pools) = cubarium_voxel::hydrate::lake_and_pools(world);
    let mut m = Masks { lake: vec![false; n], pool: vec![false; n], perched: vec![false; n] };
    for i in lake.cells {
        m.lake[i] = true;
    }
    for p in pools {
        for i in p.cells {
            m.pool[i] = true;
        }
    }
    let h = world.config().height;
    for b in cubarium_voxel::hydrate::basins(world) {
        if b.spill_y < h {
            for i in b.cells {
                m.perched[i] = true;
            }
        }
    }
    m
}

/// The water cell (the one over the face) that gives `site` its deepest standing water, the
/// flora's `standing_water_beside` rule, and that depth.
fn water_of(world: &World, m: &Masks, site: Site) -> (Water, f64) {
    let view = world.view();
    let c = view.config;
    let x = i64::from(site.x);
    let class = |x: i64, y: u32, z: u32| {
        if y + 1 >= c.height {
            return Water::Dry;
        }
        let i = c.index(x, y + 1, z);
        if m.lake[i] {
            Water::Lake
        } else if m.pool[i] {
            Water::Pool
        } else if m.perched[i] {
            Water::Perched
        } else {
            Water::Unbasined
        }
    };
    let mut best = (Water::Dry, 0.0);
    let own = view.standing_depth_m(x, site.y, site.z);
    if own > 0.0 {
        best = (class(x, site.y, site.z), own);
    }
    let bank_m = f64::from(site.y) * c.voxel_m;
    for (dx, dz) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
        let Some(nz) = c.wrap().z(i64::from(site.z) + dz) else { continue };
        let nx = (x + dx).rem_euclid(i64::from(c.width));
        let Some(y) = (0..=site.y).rev().find(|&y| view.is_support(nx, y, nz)) else { continue };
        let d = view.standing_depth_m(nx, y, nz);
        if d > best.1 && f64::from(y + 1) * c.voxel_m + d >= bank_m {
            best = (class(nx, y, nz), d);
        }
    }
    best
}

/// `habitat::lake_margin`, copied (it is private there).
fn lake_margin(world: &World, lake: &[bool], site: Site) -> bool {
    let view = world.view();
    let c = view.config;
    let wet = |x: i64, y: u32, z: u32| y + 1 < c.height && lake[c.index(x, y + 1, z)];
    let x = i64::from(site.x);
    if wet(x, site.y, site.z) {
        return true;
    }
    for (dx, dz) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
        let Some(nz) = c.wrap().z(i64::from(site.z) + dz) else { continue };
        let nx = x + dx;
        if let Some(y) = (0..=site.y).rev().find(|&y| view.is_support(nx, y, nz))
            && wet(nx, y, nz)
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Default, Debug)]
struct Gate {
    standing: bool,
    pore: bool,
    aeration: bool,
    depth: bool,
    light: bool,
    flood: bool,
    margin: bool,
}
impl Gate {
    fn eligible(&self) -> bool {
        self.standing && self.pore && self.aeration && self.depth && self.light && self.flood && self.margin
    }
    /// The first gate that refuses, in the seeder's order of interest.
    fn why(&self) -> &'static str {
        if !self.standing {
            "no standing water >= min"
        } else if !self.margin {
            "not a lake margin"
        } else if !self.flood {
            "flood map > drown"
        } else if !self.depth {
            "water on face > drown"
        } else if !self.pore {
            "root box too dry"
        } else if !self.aeration {
            "root box saturated"
        } else if !self.light {
            "light"
        } else {
            "eligible"
        }
    }
}

fn gates(world: &World, sc: &SpeciesConfig, pre: &PreRoll, lake: &[bool]) -> Vec<Gate> {
    let view = world.view();
    pre.sites
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let sky = view.sky_visibility(i64::from(s.x), s.y, s.z);
            let g = establishment_gates_with_sky(&view, s, sc, sky, 0.0, 0.0);
            Gate {
                standing: g.standing_ok,
                pore: g.pore_ok,
                aeration: g.aeration_ok,
                depth: g.depth_ok && g.ground_ok && g.substrate_ok,
                light: g.light_ok && adult_light_cover(sc, sky) >= 1.0,
                flood: pre.wettest[i] <= sc.drown_depth_m,
                margin: sc.water_depth_min_m <= 0.0 || lake_margin(world, lake, s),
            }
        })
        .collect()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let threads = num("threads=", 16)? as usize;
    let minutes = num("minutes=", 10)?;
    let seed = num("seed=", 1)?;
    cubarium_voxel::set_thread_override(threads);
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers {
        file: Some(doc),
        genome: None,
        sets,
    })?;
    let species = match get("species=").unwrap_or("siphonreed") {
        "siphonreed" => Species::Siphonreed,
        "umbrellafrond" => Species::Umbrellafrond,
        other => return Err(format!("species={other}: siphonreed or umbrellafrond")),
    };
    let sc = p.flora.species(species).clone();
    println!("{species:?} water_depth_min_m={} drown_depth_m={}", sc.water_depth_min_m, sc.drown_depth_m);
    let mut arms = Vec::new();
    for mode in [cubarium_voxel::WaterPreroll::Direct, cubarium_voxel::WaterPreroll::Simulate] {
        let mut cfg = p.world.clone();
        cfg.founding.water_preroll = mode;
        let t = std::time::Instant::now();
        let (mut world, _, _) = cubarium_voxel_sim::found::generate_with_a_lake(&cfg, Some(seed), 1, || 0);
        world.set_water_every(1);
        let pre = habitat::pre_roll_watched(&mut world, true, None, &Quiet).ok_or("stopped")?;
        let m = masks(&world);
        let g = gates(&world, &sc, &pre, &m.lake);
        let w: Vec<(Water, f64)> = pre.sites.iter().map(|&s| water_of(&world, &m, s)).collect();
        println!("\n== {mode:?}: pre-rolled in {:.1}s, tick {}, {} support faces, lake cells {}, lake m3 {:.2}",
            t.elapsed().as_secs_f64(), world.tick(), pre.sites.len(), m.lake.iter().filter(|&&b| b).count(),
            cubarium_voxel::hydrate::lake(&world).volume_m3);
        println!("{:<10} {:>8} {:>9} {:>8}   refusals of standing-water faces", "water", "faces", "standing", "eligible");
        for k in KINDS {
            let idx: Vec<usize> = (0..g.len()).filter(|&i| w[i].0 == k).collect();
            let standing = idx.iter().filter(|&&i| g[i].standing).count();
            let eligible = idx.iter().filter(|&&i| g[i].eligible()).count();
            let mut why = std::collections::BTreeMap::<&str, usize>::new();
            for &i in idx.iter().filter(|&&i| g[i].standing) {
                *why.entry(g[i].why()).or_default() += 1;
            }
            println!("{:<10} {:>8} {:>9} {:>8}   {why:?}", format!("{k:?}"), idx.len(), standing, eligible);
        }
        // Depth histogram of eligible faces' standing water (whole voxels).
        let mut hist = std::collections::BTreeMap::<i64, usize>::new();
        for i in (0..g.len()).filter(|&i| g[i].eligible()) {
            *hist.entry((w[i].1 / world.config().voxel_m).round() as i64).or_default() += 1;
        }
        println!("eligible by standing depth (voxels -> faces): {hist:?}");
        let mut probe = world.clone();
        let map = cubarium_voxel::poured::pour(&mut probe, false, &[]);
        let v = world.config().voxel_m;
        let lake = cubarium_voxel::hydrate::lake(&world);
        let c = world.config();
        let surface = lake.cells.iter().map(|&i| c.coords(i).1 as f64 + world.view().free[i]).fold(0.0f64, f64::max);
        let top_row = lake.cells.iter().map(|&i| c.coords(i).1).max();
        println!("lake: direct map's lake_top_y {:?}, outlet {:?}, aquifer head {:.3} m = {:.2} rows, lake top cell row {top_row:?}, highest lake surface {surface:.3} rows",
            map.lake_top_y, world.outlet_cell(), world.aquifer_head_m(), world.aquifer_head_m() / v);
        arms.push((world, pre, g, w));
    }
    let (d, s) = (&arms[0], &arms[1]);
    assert_eq!(d.1.sites, s.1.sites, "the same ground");
    let mut cross = std::collections::BTreeMap::<String, usize>::new();
    let mut only_sim = Vec::new();
    for i in 0..d.2.len() {
        match (d.2[i].eligible(), s.2[i].eligible()) {
            (false, true) => {
                only_sim.push(i);
                *cross.entry(format!("sim-only: direct {} | direct water {:?} {:.3} m, sim water {:?} {:.3} m, wettest d {:.3} s {:.3}",
                    d.2[i].why(), d.3[i].0, (d.3[i].1 * 8.0).round() / 8.0, s.3[i].0, (s.3[i].1 * 8.0).round() / 8.0,
                    (d.1.wettest[i] * 8.0).round() / 8.0, (s.1.wettest[i] * 8.0).round() / 8.0)).or_default() += 1;
            }
            (true, false) => *cross.entry(format!("direct-only: sim {}", s.2[i].why())).or_default() += 1,
            (true, true) => *cross.entry("both".into()).or_default() += 1,
            _ => {}
        }
    }
    println!("\n== eligible in one mode, not the other (depths rounded to 1/8 m)");
    let mut rows: Vec<_> = cross.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    for (k, n) in rows.iter().take(30) {
        println!("{n:>6}  {k}");
    }
    // Does the water last? Step both worlds' water alone and read the sites again.
    let ticks = minutes * 60 * u64::from(cubarium_voxel::TICK_HZ);
    let mut after = Vec::new();
    for (world, pre, g0, _) in arms.iter_mut() {
        let t = std::time::Instant::now();
        let mut seen: Vec<f64> = pre.sites.iter().map(|s| world.view().water_depth_m(i64::from(s.x), s.y, s.z)).collect();
        for k in 0..ticks {
            world.step_with(threads);
            if k % 100 == 99 {
                let view = world.view();
                for (d, s) in seen.iter_mut().zip(&pre.sites) {
                    *d = d.max(view.water_depth_m(i64::from(s.x), s.y, s.z));
                }
            }
        }
        // The map against what the water did: faces the map floods past the reed's drown
        // depth that never stood that deep.
        let over = (0..seen.len()).filter(|&i| pre.wettest[i] > sc.drown_depth_m && seen[i] <= sc.drown_depth_m && g0[i].standing && g0[i].margin).count();
        let under = (0..seen.len()).filter(|&i| seen[i] > pre.wettest[i] + 1e-9).count();
        let worst = (0..seen.len()).map(|i| seen[i] - pre.wettest[i]).fold(0.0f64, f64::max);
        let past_cm = (0..seen.len()).filter(|&i| seen[i] > pre.wettest[i] + 0.01).count();
        let flips = (0..seen.len()).filter(|&i| pre.wettest[i] <= sc.drown_depth_m && seen[i] > sc.drown_depth_m).count();
        println!("under the map: worst by {worst:.3} m, {past_cm} faces by more than 1 cm, {flips} mapped under the drown depth that stood over it");
        let excess: Vec<f64> = (0..seen.len()).filter(|&i| g0[i].standing && g0[i].margin).map(|i| pre.wettest[i] - seen[i]).collect();
        let mean = excess.iter().sum::<f64>() / excess.len().max(1) as f64;
        println!("over {minutes} min: lake-margin faces the map drowns but the water never did {over}; faces deeper than the map {under}; map minus deepest seen on lake margins, mean {mean:.3} m");
        let m = masks(world);
        let g = gates(world, &sc, pre, &m.lake);
        println!("stepped {minutes} min of water in {:.1}s; eligible then {} (at founding {})",
            t.elapsed().as_secs_f64(), g.iter().filter(|x| x.eligible()).count(), g0.iter().filter(|x| x.eligible()).count());
        after.push(g);
    }
    let kept_sim = only_sim.iter().filter(|&&i| after[1][i].eligible()).count();
    let standing_sim = only_sim.iter().filter(|&&i| after[1][i].standing && after[1][i].margin).count();
    let direct_later = only_sim.iter().filter(|&&i| after[0][i].eligible()).count();
    println!("sim-only faces {}: after {minutes} min still eligible in sim {kept_sim}, still a lake margin with standing water {standing_sim}; eligible in direct by then {direct_later}",
        only_sim.len());
    let mut why = std::collections::BTreeMap::<&str, usize>::new();
    for &i in &only_sim {
        *why.entry(after[0][i].why()).or_default() += 1;
    }
    println!("those faces in direct after {minutes} min: {why:?}");
    Ok(())
}
