//! CREEK probe (development diagnostics): where a terrarium's cut creek runs against where its
//! water goes. `cargo run --release -p cubarium-voxel --example creek_probe -- CONFIG SEED
//! MINUTES WATER_EVERY OUT [SWELL_FROM-SWELL_TO]`
//!
//! SWELL: minutes over which the spring runs at the downpour's peak swell (`1 +
//! storm_stream_gain` times its base rate; the extra added at the spring cell each tick), the
//! stream's part of a downpour without the rain everywhere else.
//!
//! Writes `OUT/s{SEED}-w{EVERY}-section.txt` (the cut channel's cross-section along its course:
//! bed, the lower bank's freeboard, the bank's material), `OUT/s{SEED}-w{EVERY}-log.csv` (once a
//! simulated minute: water in the creek's band, water outside it and the lake, the lake) and
//! `OUT/s{SEED}-w{EVERY}-mNN.png` top-down maps (2 px a column, z = 0 at the bottom): lake blue,
//! the course cyan where dry and white where wet, the overflow course green, standing water
//! elsewhere yellow < 0.05 voxel, orange < 0.25, red < 1, magenta >= 1, ground grey by height.

use std::collections::HashSet;
use std::path::PathBuf;

use cubarium_voxel::{Command, Material, TICK_HZ, World, hydrate, world_table};

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) {
    let f = std::fs::File::create(path).expect("png file");
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().expect("png header").write_image_data(rgba).expect("png data");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut config = world_table::world_config_from_file(std::path::Path::new(&a[0])).expect("config");
    config.seed = a[1].parse().expect("seed");
    let minutes: u64 = a[2].parse().expect("minutes");
    let every: u32 = a[3].parse().expect("water_every");
    let out = PathBuf::from(&a[4]);
    let swell: Option<(u64, u64)> = a.get(5).map(|s| {
        let (f, t) = s.split_once('-').expect("FROM-TO");
        (f.parse().expect("from"), t.parse().expect("to"))
    });
    std::fs::create_dir_all(&out).expect("out dir");
    let tag = format!("s{}-w{every}", config.seed);
    let t0 = std::time::Instant::now();
    let (mut world, report) = World::new_reporting(config);
    let report = report.expect("a terrarium");
    eprintln!(
        "{tag}: generated in {:.1} s; river {:.1} m, drop {:.1} m, spring {:?}; creek bed {:.2} m wide (flattest slope {:.3}), {} plunge pool(s), overflow {} columns",
        t0.elapsed().as_secs_f64(),
        report.river_m,
        report.river_drop_m,
        world.spring_cell(),
        report.creek_width_m,
        report.creek_slope,
        report.plunges,
        report.overflow.len()
    );
    world.set_water_every(every);
    let c = world.config().clone();
    let (w, d) = (c.width as i64, c.depth as i64);
    let course: Vec<(i64, i64)> = report.river.iter().map(|&(x, z)| (x as i64, z as i64)).collect();
    let overflow: Vec<(i64, i64)> = report.overflow.iter().map(|&(x, z)| (x as i64, z as i64)).collect();
    let col = |x: i64, z: i64| (z * w + x.rem_euclid(w)) as usize;
    let ring = |a: i64, b: i64| (a - b).rem_euclid(w).min((b - a).rem_euclid(w));
    // The overflow against the creek: its length, which way it went, and the least distance
    // from the creek of its columns more than 1, 2 and 3 m (straight line) from its head.
    if let Some(&(hx, hz)) = overflow.first() {
        let vm = c.voxel_m;
        let euclid = |a: (i64, i64), b: (i64, i64)| (ring(a.0, b.0) as f64).hypot((a.1 - b.1) as f64);
        let away: Vec<String> = [1.0, 2.0, 3.0]
            .iter()
            .map(|&r| {
                let least = overflow
                    .iter()
                    .filter(|&&p| euclid(p, (hx, hz)) * vm > r)
                    .map(|&p| course.iter().map(|&q| euclid(p, q)).fold(f64::INFINITY, f64::min))
                    .fold(f64::INFINITY, f64::min);
                format!("past {r} m {:.2} m", least * vm)
            })
            .collect();
        eprintln!(
            "{tag}: overflow {:.1} m ({}), least distance from the creek {}",
            overflow.len() as f64 * vm,
            report.overflow_fallback.map_or("the other way round".to_string(), |why| format!("fell back beside the creek: {why}")),
            away.join(", ")
        );
    }
    // The creek's band: within two columns of the course or the overflow.
    let mut band = vec![false; (w * d) as usize];
    let mut nearest = vec![usize::MAX; (w * d) as usize];
    for z in 0..d {
        for x in 0..w {
            let mut best = (i64::MAX, usize::MAX);
            for (k, &(cx, cz)) in course.iter().enumerate() {
                let r = ring(x, cx).max((z - cz).abs());
                if r < best.0 {
                    best = (r, k);
                }
            }
            nearest[col(x, z)] = best.1;
            let near_overflow = overflow.iter().any(|&(cx, cz)| ring(x, cx).max((z - cz).abs()) <= 2);
            band[col(x, z)] = best.0 <= 2 || near_overflow;
        }
    }

    // The cross-section along the course, as generated.
    let v = world.view();
    let top = |x: i64, z: i64| v.surface_y(x, z.clamp(0, d - 1) as u32).map_or(0, |y| y as i64);
    let mut sec = String::from("k,x,z,bed,left_rim,right_rim,freeboard,bank_mat,fall_in\n");
    let mut freeboards = Vec::new();
    for k in 0..course.len() {
        let (x, z) = course[k];
        let (px, pz) = course[k.saturating_sub(1)];
        let (nx, nz) = course[(k + 1).min(course.len() - 1)];
        let (dx, dz) = ((nx - px).signum(), (nz - pz).signum());
        // Perpendicular to the course here.
        let (sx, sz) = (-dz, dx);
        let bed = top(x, z);
        let rim = |s: i64| {
            (1..=8)
                .map(|r| {
                    let (xx, zz) = (x + s * sx * r, z + s * sz * r);
                    if !(0..d).contains(&zz) { 99 } else { top(xx, zz) - bed }
                })
                .take_while(|_| true)
                .fold(i64::MIN, i64::max)
        };
        let (l, r) = (rim(1), rim(-1));
        let fb = l.min(r);
        let bank = if l <= r { (x + sx, z + sz) } else { (x - sx, z - sz) };
        let bank_mat = if (0..d).contains(&bank.1) {
            let y = top(bank.0, bank.1);
            format!("{:?}", v.material_at(bank.0, y.max(0) as u32, bank.1 as u32))
        } else {
            "glass".into()
        };
        let fall_in = if k > 0 { top(px, pz) - bed } else { 0 };
        if k > 0 && k + 1 < course.len() {
            freeboards.push(fb);
        }
        sec.push_str(&format!("{k},{x},{z},{bed},{l},{r},{fb},{bank_mat},{fall_in}\n"));
    }
    for (k, &(x, z)) in overflow.iter().enumerate().take(12) {
        sec.push_str(&format!("overflow {k}: x {x} z {z} top {}\n", top(x, z)));
    }
    if let Some(&(ox, oz)) = overflow.first() {
        // The ground round the overflow's start, rows of z (back first), columns of x.
        for z in (oz - 8..=oz + 8).rev() {
            let row: Vec<String> = (ox - 10..=ox + 10).map(|x| format!("{:3}", top(x, z))).collect();
            sec.push_str(&format!("z{z:3}: {}\n", row.join("")));
        }
    }
    let hist = |lo: i64, hi: i64| freeboards.iter().filter(|&&f| f >= lo && f <= hi).count();
    let summary = format!(
        "{tag}: course {} cols; freeboard (lower bank over bed, voxels) <=0: {}, 1: {}, 2: {}, 3-4: {}, >=5: {}\n",
        course.len(),
        hist(i64::MIN, 0),
        hist(1, 1),
        hist(2, 2),
        hist(3, 4),
        hist(5, i64::MAX)
    );
    eprint!("{summary}");
    std::fs::write(out.join(format!("{tag}-section.txt")), format!("{summary}{sec}")).expect("section");

    let course_set: HashSet<usize> = course.iter().map(|&(x, z)| col(x, z)).collect();
    let overflow_set: HashSet<usize> = overflow.iter().map(|&(x, z)| col(x, z)).collect();
    let ticks_per_min = 60 * u64::from(TICK_HZ);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let mut log = String::from("min,mode,band_m3,stray_m3,stray_cols,stray_ge1,lake_m3,overflow_wet_cols,leak_k\n");
    for minute in 0..=minutes {
        if minute > 0 {
            let swelling = swell.is_some_and(|(f, t)| minute > f && minute <= t);
            let extra = world.config().reentry_m3_per_s * world.config().climate.storm_stream_gain * cubarium_voxel::DT;
            for _ in 0..ticks_per_min {
                if swelling && let Some((x, y, z)) = world.spring_cell() {
                    // Into the first cell over the spring with room: the spring's own is full.
                    let x = i64::from(x);
                    let mut left = extra;
                    for yy in y..c.height {
                        if left <= 0.0 || world.view().material_at(x, yy, z).is_solid() {
                            continue;
                        }
                        left -= world.apply(Command::AddWater { x, y: yy, z, volume_m3: left });
                    }
                }
                world.step_with(threads);
            }
        }
        let lake = hydrate::lake(&world);
        let lake_cells: HashSet<usize> = lake.cells.iter().copied().collect();
        let v = world.view();
        let plane = (w * d) as usize;
        let mut depth = vec![0.0f64; plane];
        let mut in_lake = vec![false; plane];
        for (i, &f) in v.free.iter().enumerate() {
            if f > 0.0 {
                if lake_cells.contains(&i) {
                    in_lake[i % plane] = true;
                } else {
                    depth[i % plane] += f;
                }
            }
        }
        let cell = c.voxel_volume();
        let (mut band_m3, mut stray_m3, mut stray_cols, mut stray_ge1) = (0.0, 0.0, 0usize, 0usize);
        let mut leak = std::collections::BTreeMap::<usize, usize>::new();
        let mut overflow_wet = 0usize;
        for i in 0..plane {
            if overflow_set.contains(&i) && depth[i] > 1e-3 {
                overflow_wet += 1;
            }
            if depth[i] <= 1e-4 || in_lake[i] {
                continue;
            }
            if band[i] {
                band_m3 += depth[i] * cell;
            } else {
                stray_m3 += depth[i] * cell;
                stray_cols += 1;
                stray_ge1 += usize::from(depth[i] >= 1.0);
                *leak.entry(nearest[i] / 10 * 10).or_default() += 1;
            }
        }
        if std::env::var_os("CREEK_DEBUG").is_some() && let Some(&(ox, oz)) = overflow.first() {
            let near: Vec<String> = course
                .iter()
                .enumerate()
                .filter(|(_, p)| ring(p.0, ox).max((p.1 - oz).abs()) <= 8)
                .map(|(k, &(x, z))| format!("k{k}({x},{z}) top {:?} dep {:.2}", v.surface_y(x, z as u32), depth[col(x, z)]))
                .collect();
            let of: Vec<String> = overflow.iter().take(6).map(|&(x, z)| format!("({x},{z}) top {:?} dep {:.3}", v.surface_y(x, z as u32), depth[col(x, z)])).collect();
            eprintln!("  creek near inlet: {}\n  overflow head: {}", near.join("; "), of.join("; "));
        }
        let leak_s: Vec<String> = leak.iter().filter(|e| *e.1 >= 20).map(|(k, n)| format!("{k}:{n}")).collect();
        let line = format!(
            "{minute},{},{band_m3:.3},{stray_m3:.3},{stray_cols},{stray_ge1},{:.2},{overflow_wet},{}\n",
            if swell.is_some_and(|(f, t)| minute > f && minute <= t) { "swell" } else { "base" },
            lake.volume_m3,
            leak_s.join(" ")
        );
        eprint!("{tag} {line}");
        log.push_str(&line);
        std::fs::write(out.join(format!("{tag}-log.csv")), &log).expect("log");
        let shoot = minute == minutes || minute % 10 == 0 || swell.is_some_and(|(_, t)| minute == t);
        if shoot {
            let (iw, ih) = (w as u32 * 2, d as u32 * 2);
            let mut rgba = vec![0u8; (iw * ih * 4) as usize];
            for z in 0..d {
                for x in 0..w {
                    let i = col(x, z);
                    let t = v.surface_y(x, z as u32).unwrap_or(0);
                    let g = (30 + t * 2).min(210) as u8;
                    let dep = depth[i];
                    let px = if in_lake[i] {
                        [20, 60, 200]
                    } else if course_set.contains(&i) {
                        if dep > 1e-3 { [255, 255, 255] } else { [0, 200, 200] }
                    } else if overflow_set.contains(&i) {
                        if dep > 1e-3 { [180, 255, 180] } else { [0, 140, 0] }
                    } else if dep > 1e-4 {
                        match dep {
                            d if d < 0.05 => [255, 255, 0],
                            d if d < 0.25 => [255, 160, 0],
                            d if d < 1.0 => [255, 40, 0],
                            _ => [255, 0, 255],
                        }
                    } else {
                        [g, g, g]
                    };
                    for dy in 0..2u32 {
                        for dx in 0..2u32 {
                            let xx = x as u32 * 2 + dx;
                            let yy = (d as u32 - 1 - z as u32) * 2 + dy;
                            let o = ((yy * iw + xx) * 4) as usize;
                            rgba[o..o + 4].copy_from_slice(&[px[0], px[1], px[2], 255]);
                        }
                    }
                }
            }
            write_png(&out.join(format!("{tag}-m{minute:03}.png")), iw, ih, &rgba);
        }
        let _ = Material::Air;
    }
    std::fs::write(out.join(format!("{tag}-DONE")), "done\n").expect("done");
}
