//! **DIRECT-WETTING-2's probe**: where the root-box water the direct founding misses sits.
//!
//! Both founding modes are pre-rolled on the same terrain, the species' founder gates are
//! read on every support face, and for the faces only the simulated founding admits with
//! the direct one refusing them "root box too dry", every soil cell of their root boxes
//! (union, each once) is compared: pore water simulate minus direct, cubic metres, split by
//! where the cell sits against the simulated world's standing water (under it, beside it
//! within k columns, above its surface, near the water table), and by its depth in its run.
//!
//! `wetting_gap_probe [config=FILE.toml] [set=KEY=VALUE ...] [seed=1] [threads=4]
//! [species=umbrellafrond]`
use cubarium_voxel::{Material, World};
use cubarium_voxel_flora::{Site, Species, SpeciesConfig, establishment_gates_with_sky};
use cubarium_voxel_sim::habitat::{self, FoundingWatch, PreRoll};
use std::collections::BTreeMap;

struct Quiet;
impl FoundingWatch for Quiet {}

/// The founder gates the seeder applies, minus shading and the flood map: pore, aeration,
/// depth and light (light by the establishment gate alone; the face sets are compared).
fn gates(world: &World, sc: &SpeciesConfig, pre: &PreRoll) -> Vec<(bool, bool)> {
    let view = world.view();
    pre.sites
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let sky = view.sky_visibility(i64::from(s.x), s.y, s.z);
            let g = establishment_gates_with_sky(&view, s, sc, sky, 0.0, 0.0);
            let rest = g.aeration_ok && g.depth_ok && g.ground_ok && g.light_ok && pre.wettest[i] <= sc.drown_depth_m;
            (g.pore_ok, rest)
        })
        .collect()
}

fn root_box(world: &World, s: Site, sc: &SpeciesConfig, out: &mut Vec<usize>) {
    let c = world.config();
    let view = world.view();
    let span = sc.rooting_depth.min(s.y + 1);
    let r = i64::from(sc.rooting_radius);
    for dz in -r..=r {
        let Some(z) = c.wrap().z(i64::from(s.z) + dz) else { continue };
        for y in (s.y + 1 - span)..=s.y {
            for dx in -r..=r {
                let i = c.index(i64::from(s.x) + dx, y, z);
                if view.material[i] == Material::Soil {
                    out.push(i);
                }
            }
        }
    }
}

/// Per column, the standing water on the topmost porous run's top in `world`: the run's
/// top row and the surface row (top + 1 + water rows), when water stands there.
fn standing(world: &World) -> Vec<Option<(u32, f64)>> {
    let c = world.config();
    let plane = c.width as usize * c.depth as usize;
    let mats = c.materials;
    let view = world.view();
    (0..plane)
        .map(|col| {
            // Every porous top in the column with water on it; the highest wins.
            let mut best: Option<(u32, f64)> = None;
            for y in 0..c.height.saturating_sub(1) {
                let i = y as usize * plane + col;
                let above = i + plane;
                if mats.pore_capacity(view.material[i]) > 0.0 && !view.material[above].is_solid() {
                    let mut rows = 0.0;
                    let mut k = above;
                    while k < c.cells() && !view.material[k].is_solid() && view.free[k] > 1e-6 {
                        rows += view.free[k];
                        k += plane;
                    }
                    if rows > 1e-3 {
                        best = Some((y, f64::from(y + 1) + rows));
                    }
                }
            }
            best
        })
        .collect()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let threads = num("threads=", 4)? as usize;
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
    let species = match get("species=").unwrap_or("umbrellafrond") {
        "umbrellafrond" => Species::Umbrellafrond,
        "stonecushion" => Species::Stonecushion,
        "bloomcrown" => Species::Bloomcrown,
        other => return Err(format!("species={other}")),
    };
    let sc = p.flora.species(species).clone();
    println!(
        "{species:?} rooting r={} depth={} establish_water_min={}",
        sc.rooting_radius, sc.rooting_depth, sc.establish_water_min
    );
    let mut arms = Vec::new();
    for mode in [cubarium_voxel::WaterPreroll::Direct, cubarium_voxel::WaterPreroll::Simulate] {
        let mut cfg = p.world.clone();
        cfg.founding.water_preroll = mode;
        let t = std::time::Instant::now();
        let (mut world, _, _) = cubarium_voxel_sim::found::generate_with_a_lake(&cfg, Some(seed), 1, || 0);
        world.set_water_every(1);
        let pre = habitat::pre_roll_watched(&mut world, true, None, &Quiet).ok_or("stopped")?;
        let g = gates(&world, &sc, &pre);
        println!(
            "{mode:?}: {:.1}s tick {} pore {:.2} m3 aquifer head {:.3} m sat_rows {} eligible {}",
            t.elapsed().as_secs_f64(),
            world.tick(),
            world.pore_m3(),
            world.aquifer_head_m(),
            world.view().soil().map_or(0, |s| s.sat_rows()),
            g.iter().filter(|x| x.0 && x.1).count()
        );
        println!("  report {:?}; rain_in {:.3} m3 evaporated {:.3}", pre.report, world.view().ledger.rain_in, world.view().ledger.evaporation_out);
        arms.push((world, pre, g));
    }
    {
        let mut probe = arms[0].0.clone();
        let top = cubarium_voxel::poured::pour(&mut probe, false, &[]).lake_top_y;
        let course = cubarium_voxel::poured::stream_course_cells(&arms[0].0, top);
        for (name, (w, _, _)) in ["direct", "simulate"].iter().zip(&arms) {
            let v = w.view();
            let vol = w.config().voxel_volume();
            let m3: f64 = course.iter().map(|&i| v.free[i]).sum::<f64>() * vol;
            let wet = course.iter().filter(|&&i| v.free[i] > 1e-3).count();
            // The course's water cells with the rows over them (a deeper stream stands taller).
            let plane = w.config().width as usize * w.config().depth as usize;
            let mut tall = 0.0;
            for &i in &course {
                let mut k = i;
                while k < w.config().cells() && !v.material[k].is_solid() && v.free[k] > 0.0 {
                    tall += v.free[k];
                    k += plane;
                }
            }
            println!("stream course ({} cells, lake top {top:?}) {name}: {m3:.4} m3 in the course cells, {:.4} m3 with the rows over them, {wet} wet", course.len(), tall * vol);
        }
    }
    let (dw, dp, dg) = &arms[0];
    let (sw, sp, sg) = &arms[1];
    assert_eq!(dp.sites, sp.sites);
    let faces: Vec<usize> = (0..dg.len()).filter(|&i| !dg[i].0 && dg[i].1 && sg[i].0 && sg[i].1).collect();
    println!("sim-only faces refused 'root box too dry' by direct: {}", faces.len());

    let c = sw.config().clone();
    let plane = c.width as usize * c.depth as usize;
    let vol = c.voxel_volume();
    let mats = c.materials;
    let (dview, sview) = (dw.view(), sw.view());
    let mut cells = Vec::new();
    let mut buf = Vec::new();
    let mut box_gap = Vec::new();
    for &f in &faces {
        buf.clear();
        root_box(sw, sp.sites[f], &sc, &mut buf);
        let mean = |v: &cubarium_voxel::VoxelView<'_>| {
            let (mut w, mut b) = (0.0, 0.0);
            for &i in &buf {
                let m = v.material[i];
                let band = (mats.field_capacity(m) - mats.wilting_point(m)).max(0.0) * mats.pore_capacity(m);
                w += ((v.pore(i) - mats.wilting_point(m)) / (mats.field_capacity(m) - mats.wilting_point(m))).max(0.0) * band;
                b += band;
            }
            w / b.max(1e-12)
        };
        box_gap.push((mean(&dview), mean(&sview)));
        cells.extend_from_slice(&buf);
    }
    cells.sort_unstable();
    cells.dedup();
    let mut hist = BTreeMap::<i64, usize>::new();
    for &(d, _) in &box_gap {
        *hist.entry((d / sc.establish_water_min * 10.0).floor() as i64).or_default() += 1;
    }
    println!("direct box mean available / establish_water_min, tenths -> faces: {hist:?}");
    let mut hs = BTreeMap::<i64, usize>::new();
    for &(_, s) in &box_gap {
        *hs.entry((s / sc.establish_water_min * 10.0).floor() as i64).or_default() += 1;
    }
    println!("simulate box mean, same scale: {hs:?}");

    let sstand = standing(sw);
    let dstand = standing(dw);
    let sat = sw.view().soil().map_or(0, |s| s.sat_rows());
    let k_max: i64 = 6;
    // Nearest simulate-wet column (Chebyshev), its surface row.
    let near = |col: usize, y: u32| -> (i64, Option<f64>) {
        let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as i64);
        for k in 0..=k_max {
            let mut best: Option<f64> = None;
            for dz in -k..=k {
                let Some(zz) = c.wrap().z(z + dz) else { continue };
                for dx in -k..=k {
                    if dx.abs().max(dz.abs()) != k {
                        continue;
                    }
                    let cc = zz as usize * c.width as usize + (x + dx).rem_euclid(i64::from(c.width)) as usize;
                    if let Some((top, s)) = sstand[cc]
                        && top + 8 >= y
                    {
                        best = Some(best.map_or(s, |b: f64| b.max(s)));
                    }
                }
            }
            if best.is_some() {
                return (k, best);
            }
        }
        (k_max + 1, None)
    };
    #[derive(Default, Clone, Copy)]
    struct Acc {
        cells: usize,
        dv: f64,
        pos: f64,
    }
    let mut by = BTreeMap::<String, Acc>::new();
    let mut total = Acc::default();
    for &i in &cells {
        let m = sview.material[i];
        let dv = (sview.pore(i) - dview.pore(i)) * mats.pore_capacity(m) * vol;
        let (col, y) = (i % plane, (i / plane) as u32);
        // Depth in its run: rows of porous material over it.
        let mut depth = 0;
        let mut k = i + plane;
        while k < c.cells() && mats.pore_capacity(sview.material[k]) > 0.0 {
            depth += 1;
            k += plane;
        }
        let exposed = k >= c.cells() || !sview.material[k].is_solid();
        let (dist, surf) = near(col, y);
        let place = if y < sat + 2 {
            "near table (<sat+2)".to_string()
        } else {
            match surf {
                None => format!("no sim water within {k_max}"),
                Some(s) if f64::from(y) + 0.5 < s => format!("below sim surface, dist {dist}"),
                Some(_) => format!("above sim surface, dist {dist}"),
            }
        };
        let dwet = if dstand[col].is_some() { "direct wet col" } else { "direct dry col" };
        let key = format!("{place:<30} | {dwet} | {}", if exposed { "run open on top" } else { "run roofed" });
        let e = by.entry(key).or_default();
        e.cells += 1;
        e.dv += dv;
        e.pos += dv.max(0.0);
        let dk = format!("~ depth in run {:>2}", depth.min(12));
        let e = by.entry(dk).or_default();
        e.cells += 1;
        e.dv += dv;
        e.pos += dv.max(0.0);
        total.cells += 1;
        total.dv += dv;
        total.pos += dv.max(0.0);
    }
    println!(
        "root-box soil cells (union) {}: sim - direct pore {:.3} m3 (positive part {:.3})",
        total.cells, total.dv, total.pos
    );
    println!("{:<70} {:>7} {:>9} {:>9}", "where (vs simulate's standing water)", "cells", "dv m3", "dv+ m3");
    for (k, a) in &by {
        println!("{k:<70} {:>7} {:>9.3} {:>9.3}", a.cells, a.dv, a.pos);
    }
    // What the simulate world's standing water on those columns is: is it in a perched
    // basin (by spill), and does that basin sit on soil?
    let list = cubarium_voxel::hydrate::basins(sw);
    let mut basin_of = vec![u32::MAX; c.cells()];
    for (k, b) in list.iter().enumerate() {
        for &i in &b.cells {
            basin_of[i] = k as u32;
        }
    }
    let mut kinds = BTreeMap::<String, (usize, f64)>::new();
    let mut seen = std::collections::HashSet::new();
    for &i in &cells {
        let col = i % plane;
        if !seen.insert(col) {
            continue;
        }
        if let Some((top, s)) = sstand[col] {
            let over = (top as usize + 1) * plane + col;
            let b = basin_of[over];
            let kind = if b == u32::MAX {
                "no basin".to_string()
            } else {
                let bb = &list[b as usize];
                let soil = bb.cells.iter().any(|&j| j >= plane && sview.material[j - plane] == Material::Soil);
                format!(
                    "{} sky {} soil-floored {soil}",
                    if bb.spill_y < c.height { "perched" } else { "unperched" },
                    bb.sky_catchment > 0
                )
            };
            let e = kinds.entry(kind).or_default();
            e.0 += 1;
            e.1 += (s - f64::from(top + 1)) * c.voxel_m;
        }
    }
    println!("sim-wet root-box columns by basin (columns, sum of depth m):");
    for (k, (n, d)) in kinds {
        println!("  {k:<45} {n:>6} {d:>9.2}");
    }
    // The sim-wet root-box columns: their soil top row and the sim surface, and what
    // direct has there.
    let mut rows = BTreeMap::<(u32, i64), (usize, usize, f64, f64)>::new();
    let mut seen2 = std::collections::HashSet::new();
    for &i in &cells {
        let col = i % plane;
        if !seen2.insert(col) {
            continue;
        }
        if let Some((top, s)) = sstand[col] {
            let e = rows.entry((top, ((s - f64::from(top + 1)) * 100.0 * c.voxel_m).round() as i64)).or_default();
            e.0 += 1;
            if let Some((dt, ds)) = dstand[col] {
                e.1 += 1;
                e.2 += (ds - f64::from(dt + 1)) * c.voxel_m;
            }
            // Mean pore of the column's top 4 soil rows, sim and direct.
            let mut ps = 0.0;
            for d in 0..4u32 {
                if top >= d {
                    ps += sview.pore((top - d) as usize * plane + col) - dview.pore((top - d) as usize * plane + col);
                }
            }
            e.3 += ps / 4.0;
        }
    }
    println!("sim-wet root-box columns by (soil top row, sim depth cm): columns, direct-wet columns, direct depth sum m, mean top-4 pore gap (sim-direct)");
    for ((t, d), (n, dn, dd, pg)) in rows {
        println!("  row {t:>3} depth {d:>3} cm  {n:>5} {dn:>5} {dd:>7.3} {:>6.3}", pg / n as f64);
    }
    println!("opening rain depth {:.4} m over {:.0} s; soil K {:.5} m/s rock K {:.2e} m/s",
        cubarium_voxel::poured::opening_rain_depth_m(sw), c.climate.opening_min_s,
        mats.conductivity_m_per_s(Material::Soil), mats.conductivity_m_per_s(Material::Rock));
    let mut runs = BTreeMap::<(String, u32), (usize, f64, f64)>::new();
    let mut seen3 = std::collections::HashSet::new();
    for &i in &cells {
        let col = i % plane;
        if !seen3.insert(col) {
            continue;
        }
        let Some((top, _)) = sstand[col] else { continue };
        let mut y = top;
        while y > 0 && sview.material[(y - 1) as usize * plane + col] == Material::Soil {
            y -= 1;
        }
        let floor = if y == 0 { "world floor".to_string() } else { format!("{:?}", sview.material[(y - 1) as usize * plane + col]) };
        let len = top + 1 - y;
        let (mut ps, mut pd) = (0.0, 0.0);
        for yy in y..=top {
            ps += sview.pore(yy as usize * plane + col);
            pd += dview.pore(yy as usize * plane + col);
        }
        let e = runs.entry((floor, len.min(16))).or_default();
        e.0 += 1;
        e.1 += ps / f64::from(len);
        e.2 += pd / f64::from(len);
    }
    println!("sim-wet root-box columns by (soil run floor, run rows): columns, mean run pore sim, direct");
    for ((fl, l), (n, ps, pd)) in runs {
        println!("  {fl:<12} {l:>3}  {n:>5} {:>6.3} {:>6.3}", ps / n as f64, pd / n as f64);
    }
    // Whole world: free water by row band, and pore water above the table by row band.
    let mut band = BTreeMap::<u32, (f64, f64, f64, f64)>::new();
    for i in 0..c.cells() {
        let y = (i / plane) as u32 / 4 * 4;
        let e = band.entry(y).or_default();
        e.0 += dview.free[i] * vol;
        e.1 += sview.free[i] * vol;
        let m = sview.material[i];
        if y >= sat {
            e.2 += dview.pore(i) * mats.pore_capacity(m) * vol;
            e.3 += sview.pore(i) * mats.pore_capacity(m) * vol;
        }
    }
    println!("rows: free direct, free sim, pore direct, pore sim (m3)");
    for (y, (a, b, pd, ps)) in band {
        if a + b + pd + ps > 0.01 {
            println!("  {y:>3}-{:<3} {a:>8.3} {b:>8.3} {pd:>8.3} {ps:>8.3}", y + 3);
        }
    }
    println!("totals: direct free {:.3} sim free {:.3}; atmosphere d {:.3} s {:.3}; aquifer d {:.3} s {:.3}",
        dview.total_water_m3() - dw.pore_m3(), sview.total_water_m3() - sw.pore_m3(), dw.atmosphere_m3(), sw.atmosphere_m3(),
        dw.aquifer_head_m(), sw.aquifer_head_m());
    // Free water by the basin it stands in, both arms (basins from the same terrain).
    let mut cat = BTreeMap::<String, (f64, f64, usize, usize)>::new();
    for (k, b) in list.iter().enumerate() {
        let _ = k;
        let soil = b.cells.iter().any(|&j| j >= plane && sview.material[j - plane] == Material::Soil);
        let perched = b.spill_y < c.height;
        let (d, s2): (f64, f64) = (b.cells.iter().map(|&i| dview.free[i]).sum::<f64>() * vol, b.cells.iter().map(|&i| sview.free[i]).sum::<f64>() * vol);
        // Unperched basins split by row band: the lake rows vs above.
        if perched {
            let key = format!("perched sky {} soil {soil}", b.sky_catchment > 0);
            let e = cat.entry(key).or_default();
            e.0 += d; e.1 += s2; e.2 += b.cells.iter().filter(|&&i| dview.free[i] > 1e-3).count(); e.3 += b.cells.iter().filter(|&&i| sview.free[i] > 1e-3).count();
        } else {
            for &i in &b.cells {
                let y = (i / plane) as u32;
                let key = format!("unperched rows {}", if y < 12 { "<12 (lake)" } else if y < 28 { "12-27" } else { ">=28" });
                let e = cat.entry(key).or_default();
                e.0 += dview.free[i] * vol; e.1 += sview.free[i] * vol;
                if dview.free[i] > 1e-3 { e.2 += 1; }
                if sview.free[i] > 1e-3 { e.3 += 1; }
            }
        }
    }
    println!("free water by basin: direct m3, sim m3, direct wet cells, sim wet cells");
    for (k, (d, s2, a, b)) in cat {
        println!("  {k:<32} {d:>8.3} {s2:>8.3} {a:>7} {b:>7}");
    }
    // Which simulated phase wets them: the same founding stepped without the shower, and
    // the direct one stepped on (water only) for as many ticks as the stepped one ran.
    if get("phases=").is_some() {
        let mut cfg = p.world.clone();
        cfg.founding.water_preroll = cubarium_voxel::WaterPreroll::Simulate;
        let (mut nw, _, _) = cubarium_voxel_sim::found::generate_with_a_lake(&cfg, Some(seed), 1, || 0);
        nw.set_water_every(1);
        let npre = habitat::pre_roll_watched(&mut nw, false, None, &Quiet).ok_or("stopped")?;
        let ng = gates(&nw, &sc, &npre);
        let mut dd = dw.clone();
        for _ in 0..(sw.tick() - dw.tick()) {
            dd.step_with(threads);
        }
        let dg2 = gates(&dd, &sc, dp);
        for (name, w, g) in [("simulate without shower", &nw, &ng), ("direct + stepped water", &dd, &dg2)] {
            let v = w.view();
            let gap: f64 = cells.iter().map(|&i| (v.pore(i) - dview.pore(i)) * mats.pore_capacity(v.material[i]) * vol).sum();
            println!("{name}: tick {} eligible {} of the sim-only faces eligible {}; root-box gap recovered {gap:.3} of {:.3} m3",
                w.tick(), g.iter().filter(|x| x.0 && x.1).count(), faces.iter().filter(|&&f| g[f].0 && g[f].1).count(), total.dv);
        }
    }
    // A few sample gap columns: sim-wet, direct-dry, with their 7x7 neighbourhood of tops.
    let mut shown = 0;
    let mut seen4 = std::collections::HashSet::new();
    for &i in &cells {
        let col = i % plane;
        if shown >= 6 || !seen4.insert(col) {
            continue;
        }
        let (Some((top, s)), None) = (sstand[col], dstand[col]) else { continue };
        if seen4.len() % 37 != 0 { continue; }
        shown += 1;
        let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as i64);
        println!("col ({x},{z}) top {top} sim surface {s:.2}; profile sim/direct pore top-down:");
        let mut y = top;
        let mut prof = String::new();
        loop {
            let j = y as usize * plane + col;
            if sview.material[j] != Material::Soil { prof += &format!(" [{:?}]", sview.material[j]); break; }
            prof += &format!(" {:.2}/{:.2}", sview.pore(j), dview.pore(j));
            if y == 0 { break; }
            y -= 1;
        }
        println!("  {prof}");
        println!("  tops (S soil R rock, *wet sim, +wet direct), rows:");
        for dz in -3i64..=3 {
            let Some(zz) = c.wrap().z(z + dz) else { continue };
            let mut line = String::from("   ");
            for dx in -3i64..=3 {
                let cc = zz as usize * c.width as usize + (x + dx).rem_euclid(i64::from(c.width)) as usize;
                let t = (0..c.height).rev().find(|&yy| sview.material[yy as usize * plane + cc].is_solid());
                let m = t.map(|t| sview.material[t as usize * plane + cc]);
                let ch = match m { Some(Material::Soil) => 'S', Some(Material::Rock) => 'R', Some(_) => 'B', None => '.' };
                let wet = if sstand[cc].is_some() { '*' } else { ' ' };
                let dwet = if dstand[cc].is_some() { '+' } else { ' ' };
                line += &format!(" {:>3}{ch}{wet}{dwet}", t.map_or(-1, |t| t as i64));
            }
            println!("{line}");
        }
    }
    {
        let mut probe = dw.clone();
        let top = cubarium_voxel::poured::pour(&mut probe, false, &[]).lake_top_y;
        let course = cubarium_voxel::poured::stream_course_cells(dw, top);
        let ccols: std::collections::HashSet<usize> = course.iter().map(|&i| i % plane).collect();
        println!("spring {:?}", dw.spring_cell());
        let mut hist = BTreeMap::<i64, (usize, f64)>::new();
        let mut seen5 = std::collections::HashSet::new();
        for &i in &cells {
            let col = i % plane;
            if !seen5.insert(col) || sstand[col].is_none() || dstand[col].is_some() {
                continue;
            }
            let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as i64);
            let mut best = 99;
            for dz in -8i64..=8 {
                let Some(zz) = c.wrap().z(z + dz) else { continue };
                for dx in -8i64..=8 {
                    let cc = zz as usize * c.width as usize + (x + dx).rem_euclid(i64::from(c.width)) as usize;
                    if ccols.contains(&cc) { best = best.min(dx.abs().max(dz.abs())); }
                }
            }
            let gap: f64 = cells.iter().filter(|&&j| j % plane == col).map(|&j| (sview.pore(j) - dview.pore(j)) * mats.pore_capacity(sview.material[j]) * vol).sum();
            let e = hist.entry(best).or_default();
            e.0 += 1;
            e.1 += gap;
        }
        println!("sim-wet direct-dry gap columns by distance to the traced course (99 = beyond 8): {hist:?}");
    }
    if let Some(at) = get("at=") {
        let xs: Vec<i64> = at.split(',').map(|t| t.parse().unwrap()).collect();
        let (x, z0) = (xs[0], xs[1]);
        for dz in -3i64..=3 {
            let Some(zz) = c.wrap().z(z0 + dz) else { continue };
            let mut line = format!("({x},{zz}):");
            for y in 15..24u32 {
                let i = c.index(x, y, zz);
                let m = sview.material[i];
                if m.is_solid() {
                    line += &format!(" {:>11}", format!("{:?}", m).chars().take(4).collect::<String>());
                } else {
                    line += &format!(" {:>5.2}/{:<5.2}", dview.free[i], sview.free[i]);
                }
            }
            println!("{line}");
        }
    }
    let _ = threads;
    Ok(())
}
