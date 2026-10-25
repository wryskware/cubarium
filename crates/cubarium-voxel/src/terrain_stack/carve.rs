//! Carve: voxels from the stack, then only what the stack cannot hold (soft-bed undercuts on
//! cliffs, halls in tall risers), then the shared tidy, unsupported removal and soil.
use super::StackRecipe;
use super::stack::{Field, Hall, par_rows};
use crate::{Config, Material, generate::Volume, tidy::Thin};

pub struct Carved {
    pub volume: Volume,
    /// Cells opened by halls.
    pub carved: usize,
    pub halls: usize,
    pub undercut: usize,
    pub tidied: Thin,
    pub unsupported: usize,
}

/// Whether row `y_m` (m) of a column whose bed table is shifted by `warp_m` lies in a soft bed.
pub fn soft_bed(r: &StackRecipe, y_m: f64, warp_m: f64) -> bool {
    ((y_m + warp_m) / r.bed_period_m).rem_euclid(1.0) < r.soft_bed_share
}

pub fn carve(c: &Config, r: &StackRecipe, f: &Field, halls: &[Hall], table_m: f64, seed: u64) -> Carved {
    let g = f.geo;
    let plane = g.w * g.d;
    let v = c.voxel_m;
    let hmax = c.height as i32 - 3;
    let top_row: Vec<i32> = f.ground.iter().map(|&h| ((h / v).round() as i32 - 1).clamp(0, hmax)).collect();
    let slab_rows: Vec<Vec<[i32; 2]>> = f
        .slabs
        .iter()
        .map(|s| {
            s.iter()
                .filter(|q| q[1] > q[0])
                .map(|q| [(q[0] / v).round() as i32, ((q[1] / v).round() as i32 - 1).min(hmax)])
                .filter(|q| q[1] >= q[0])
                .collect()
        })
        .collect();
    let col_top: Vec<i32> = (0..plane)
        .map(|i| slab_rows[i].iter().map(|q| q[1]).fold(top_row[i], i32::max))
        .collect();
    // Erosion's talus lies on the rock as soil: the top rows of the ground it covers.
    let loose_from: Vec<i32> = (0..plane)
        .map(|i| top_row[i] + 1 - ((f.loose[i] / v).round() as i32).clamp(0, top_row[i].max(0)))
        .collect();
    let mut material = vec![Material::Air; c.cells()];
    par_rows(&mut material, plane, |y, layer| {
        let y = y as i32;
        for (i, m) in layer.iter_mut().enumerate() {
            if y == 0 {
                *m = Material::Bedrock;
            } else if y <= top_row[i] {
                *m = if y >= loose_from[i] && y >= 2 { Material::Soil } else { Material::Rock };
            } else if slab_rows[i].iter().any(|q| q[0] <= y && y <= q[1]) {
                *m = Material::Rock;
            }
        }
    });

    // Soft-bed undercuts: a soft cell within `undercut_m` of air in its own layer, with rock
    // continuing `undercut_roof_m` above it, opens. Gentle slopes keep their beds (no rock
    // stands over them); thin fins cut from both sides open by themselves.
    let bed_warp = super::erode::bed_warp(f, r, seed);
    let k = (r.undercut_m / v).round() as usize;
    let roof = (r.undercut_roof_m / v).ceil() as i32;
    let lowest = ((table_m + r.undercut_above_m) / v).ceil() as usize;
    let mut cut = vec![0usize; c.height as usize];
    if k > 0 {
        let wrap = c.wrap();
        let counts: Vec<usize> = {
            let mut per = vec![0usize; c.height as usize];
            // Rows are independent: each reads and writes only its own layer.
            let mut rows: Vec<(usize, &mut [Material])> = material.chunks_mut(plane).enumerate().collect();
            let work = |(y, layer): &mut (usize, &mut [Material])| -> usize {
                let y = *y;
                if y < lowest || y + 1 >= c.height as usize {
                    return 0;
                }
                let y_m = (y as f64 + 0.5) * v;
                let soft: Vec<bool> = (0..plane)
                    .map(|i| {
                        layer[i] == Material::Rock
                            && !f.protect[i]
                            && col_top[i] - y as i32 >= roof
                            && soft_bed(r, y_m, bed_warp[i])
                    })
                    .collect();
                if !soft.iter().any(|&s| s) {
                    return 0;
                }
                let mut cur: Vec<bool> = layer.iter().map(|m| m.is_solid()).collect();
                let mut depth = vec![0u8; plane];
                for _ in 0..k {
                    let next: Vec<bool> = (0..plane)
                        .map(|i| cur[i] && wrap.neighbours4(i).iter().all(|&j| cur[j]))
                        .collect();
                    for i in 0..plane {
                        depth[i] += u8::from(next[i]);
                    }
                    cur = next;
                }
                let mut n = 0;
                for i in 0..plane {
                    if soft[i] && (depth[i] as usize) < k {
                        layer[i] = Material::Air;
                        n += 1;
                    }
                }
                n
            };
            #[cfg(feature = "parallel")]
            {
                use rayon::prelude::*;
                let got: Vec<usize> = rows.par_iter_mut().map(work).collect();
                for (y, n) in got.into_iter().enumerate() {
                    per[y] = n;
                }
            }
            #[cfg(not(feature = "parallel"))]
            {
                for (y, row) in rows.iter_mut().enumerate() {
                    per[y] = work(row);
                }
            }
            per
        };
        cut = counts;
    }
    let undercut: usize = cut.iter().sum();

    // Halls: a rounded vault into the riser from the mouth, floor level with the foot,
    // rock kept over the roof.
    let [hw, hh, hd] = r.hall_size_m;
    let roof_rows = (r.hall_roof_m / v).ceil() as i32;
    let mut carved = 0usize;
    let mut made = 0usize;
    for hall in halls {
        let before = carved;
        let reach = ((hd + hw) / v).ceil() as i64;
        let m = g.col(hall.mouth);
        let (mx, mz) = ((m % g.w) as i64, (m / g.w) as i64);
        let floor_y = (hall.floor_m / v).round() as i32;
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                let j = ((mz + dz).rem_euclid(g.d as i64) * g.w as i64 + (mx + dx).rem_euclid(g.w as i64)) as usize;
                if f.protect[j] {
                    continue;
                }
                let rel = g.delta(hall.mouth, g.local(j));
                let t = rel[0] * hall.into[0] + rel[1] * hall.into[1];
                let lat = (rel[0] * hall.into[1] - rel[1] * hall.into[0]).abs();
                if lat >= 0.5 * hw || !(-0.25..hd).contains(&t) {
                    continue;
                }
                let flank = 0.5 * hw - lat;
                let head = hh - crate::terrarium::round_in(hh.min(0.5 * hw), flank);
                let back = crate::terrarium::round_in(hh, hd - t);
                let ceil = (((hall.floor_m + head - back) / v).floor() as i32 - 1).min(col_top[j] - roof_rows);
                for y in floor_y.max(1)..=ceil {
                    let i = y as usize * plane + j;
                    if material[i].is_solid() && material[i] != Material::Bedrock {
                        material[i] = Material::Air;
                        carved += 1;
                    }
                }
            }
        }
        made += usize::from(carved > before);
    }

    // The shared finish: the two-voxel rule, support, soil. The spring channel and a
    // two-voxel shell round the water are fixed, so tidy can neither roof the lake nor
    // plug the channel.
    let level = (table_m / v).round() as i32;
    let wrap = c.wrap();
    let mut shell: Vec<bool> = (0..plane).map(|i| top_row[i] + 1 < level).collect();
    for _ in 0..2 {
        shell = (0..plane).map(|i| shell[i] || wrap.neighbours4(i).iter().any(|&j| shell[j])).collect();
    }
    let mut fixed = vec![false; c.cells()];
    for (i, flag) in fixed.iter_mut().enumerate() {
        *flag = f.channel[i % plane] || shell[i % plane];
    }
    let tidied = crate::tidy::tidy(c, &mut material, &fixed, r.tidy_passes as usize);
    drop(fixed);
    let unsupported = crate::terrarium::remove_unsupported(c, &mut material, |_| {});
    let mut surface = vec![0i32; plane];
    for (i, s) in surface.iter_mut().enumerate() {
        *s = (0..c.height as usize).rev().find(|&y| material[y * plane + i].is_solid()).unwrap_or(0) as i32;
    }
    soil(c, r, f, &mut material, &surface);
    Carved {
        volume: Volume { config: c.clone(), material, surface },
        carved,
        halls: made,
        undercut,
        tidied,
        unsupported,
    }
}

/// Soil on every open floor: `soil_m` over rock, `soil_level_m` where the top is level
/// ground (six of its eight neighbours `soil_level_reach_m` away within two voxels of it).
/// The spring channel keeps a rock bed.
fn soil(c: &Config, r: &StackRecipe, f: &Field, material: &mut [Material], surface: &[i32]) {
    let g = f.geo;
    let plane = g.w * g.d;
    let v = c.voxel_m;
    let shallow = ((r.soil_m / v).round() as i32).max(0);
    let deep = ((r.soil_level_m / v).round() as i32).max(shallow);
    let k = ((r.soil_level_reach_m / v).round() as i64).max(1);
    let (w, d) = (g.w as i64, g.d as i64);
    for i in 0..plane {
        if f.channel[i] {
            continue;
        }
        let (x, z) = ((i % g.w) as i64, (i / g.w) as i64);
        let top = surface[i];
        let level = {
            let near = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)]
                .iter()
                .filter(|&&(dx, dz)| {
                    let j = ((z + dz * k).rem_euclid(d) * w + (x + dx * k).rem_euclid(w)) as usize;
                    (surface[j] - top).abs() <= 2
                })
                .count();
            near >= 6
        };
        for y in (2..c.height as i32 - 1).rev() {
            let at = y as usize * plane + i;
            if !material[at].is_solid() || material[at + plane].is_solid() {
                continue;
            }
            let depth = if y == top && level { deep } else { shallow };
            for dy in 0..depth {
                let j = (y - dy) as usize * plane + i;
                if y - dy < 2 || material[j] != Material::Rock {
                    break;
                }
                material[j] = Material::Soil;
            }
        }
    }
}
