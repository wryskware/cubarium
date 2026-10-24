//! Bounded erosion, local-frame habitat, protected shells, and installation.
use super::{MacroPlan, Opening, Settings, basins, channel, fields};
use crate::{
    Config, Material, World,
    generate::{Heightfield, Volume},
};
use anyhow::{Result, ensure};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct BasinSite {
    pub intent: usize,
    pub basin: usize,
    pub level_y: u32,
    pub capacity_m3: f64,
    pub columns: Vec<bool>,
}
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub stages_s: Vec<(&'static str, f64)>,
    pub eroded_m3: f64,
    pub deposited_m3: f64,
    pub erosion_residual_m3: f64,
    pub channel_cut_m3: f64,
    /// Deliberate rock added to retain coarse spill lips during interpolation.
    pub sill_raise_m3: f64,
    pub carved_cells: usize,
    pub unsupported_cells: usize,
    pub tidied: crate::tidy::Thin,
    /// What the stacked-masses pipeline built, when it ran.
    pub stack: Option<crate::terrain_stack::StackReport>,
}
/// No live water: prepared geometry plus the principal closed-cycle connections.
/// `basins` describes final, quantized terrain; `sites` maps recipe intents to it.
#[derive(Clone, Debug)]
pub struct PreparedTerrain {
    pub volume: Volume,
    pub basins: basins::Hierarchy,
    pub sites: Vec<BasinSite>,
    pub spring: (u32, u32, u32),
    pub drain: Vec<(u32, u32, u32)>,
    pub lake_datum_y: u32,
    pub river: Vec<(u32, u32)>,
    pub report: Report,
    /// Lakes held above the table (RAISED-LAKES), which the install declares before the
    /// world is hydrated: the stacked map's tarn.
    pub raised: Vec<crate::raised::RaisedLake>,
}
impl PreparedTerrain {
    /// The founding step graph before water rest, using every solid/void support face.
    /// The caller supplies the same climb used by its founding gate.
    pub fn walk_routes(&self, step_m: f64) -> Vec<crate::walk::Routes> {
        let c = &self.volume.config;
        let plane = (c.width * c.depth) as usize;
        let faces: Vec<Vec<u32>> = (0..plane)
            .map(|i| {
                (0..c.height - 1)
                    .filter(|&y| {
                        let j = y as usize * plane + i;
                        self.volume.material[j].is_solid()
                            && !self.volume.material[j + plane].is_solid()
                    })
                    .collect()
            })
            .collect();
        crate::walk::torus_columns(
            &faces,
            c.width,
            c.depth,
            crate::walk::climb_voxels(step_m, c.voxel_m),
        )
    }
}
fn mark(report: &mut Report, name: &'static str, clock: &mut Instant) {
    report.stages_s.push((name, clock.elapsed().as_secs_f64()));
    *clock = Instant::now();
}
fn column(c: &Config, p: &MacroPlan, point: [f64; 2]) -> usize {
    let (x, z) = c
        .wrap_m()
        .canon(point[0] + p.origin_m[0], point[1] + p.origin_m[1])
        .unwrap();
    let (x, z) = (
        (x / c.voxel_m).floor() as i64,
        (z / c.voxel_m).floor() as i64,
    );
    let (x, z) = c.wrap().col(x, z).unwrap();
    z as usize * c.width as usize + x as usize
}
fn surfaces(f: &Heightfield) -> Vec<f64> {
    (0..f.samples()).map(|i| f.surface_m(i)).collect()
}

pub fn prepare(c: &Config, s: &Settings, p: &MacroPlan) -> Result<PreparedTerrain> {
    let mut check = s.clone();
    check.plan = p.clone();
    check.validate(c)?;
    if let Some(r) = &s.stack {
        return crate::terrain_stack::prepare(c, s, r, p);
    }
    // Keep the coarse sampling phase in recipe coordinates. Translate whole voxels
    // in place only after finishing; even a one-voxel shift retains the same erosion,
    // route ties, materials and cavities. Fractional voxel offsets stay in the field.
    let mut local = p.clone();
    let (ox, oz) = c.wrap_m().canon(p.origin_m[0], p.origin_m[1]).unwrap();
    let shift = [
        (ox / c.voxel_m).floor() as usize,
        (oz / c.voxel_m).floor() as usize,
    ];
    local.origin_m = [
        ox - shift[0] as f64 * c.voxel_m,
        oz - shift[1] as f64 * c.voxel_m,
    ];
    let mut out = prepare_local(c, s, &local)?;
    let clock = Instant::now();
    let (w, d) = (c.width as usize, c.depth as usize);
    fn roll<T>(values: &mut [T], w: usize, d: usize, shift: [usize; 2]) {
        for plane in values.chunks_mut(w * d) {
            plane.rotate_right(shift[1] * w);
            for row in plane.chunks_mut(w) {
                row.rotate_right(shift[0]);
            }
        }
    }
    let col = |i: usize| ((i / w + shift[1]) % d) * w + (i % w + shift[0]) % w;
    roll(&mut out.volume.material, w, d, shift);
    roll(&mut out.volume.surface, w, d, shift);
    roll(&mut out.basins.labels, w, d, shift);
    for basin in &mut out.basins.basins {
        basin.minimum = col(basin.minimum);
        if let Some(edge) = &mut basin.spill_edge {
            for i in edge {
                *i = col(*i);
            }
        }
    }
    for site in &mut out.sites {
        roll(&mut site.columns, w, d, shift);
    }
    for point in &mut out.drain {
        point.0 = (point.0 + shift[0] as u32) % c.width;
        point.2 = (point.2 + shift[1] as u32) % c.depth;
    }
    out.spring.0 = (out.spring.0 + shift[0] as u32) % c.width;
    out.spring.2 = (out.spring.2 + shift[1] as u32) % c.depth;
    for point in &mut out.river {
        point.0 = (point.0 + shift[0] as u32) % c.width;
        point.1 = (point.1 + shift[1] as u32) % c.depth;
    }
    out.report
        .stages_s
        .push(("translate", clock.elapsed().as_secs_f64()));
    Ok(out)
}

fn prepare_local(c: &Config, s: &Settings, p: &MacroPlan) -> Result<PreparedTerrain> {
    let mut report = Report::default();
    let mut clock = Instant::now();
    let mut coarse = fields::raster(c, p, s);
    mark(&mut report, "macro_fields", &mut clock);
    let sampler = fields::Sampler::new(c, p, s);
    let cell = coarse.cell_m;
    crate::erosion::erode_sheet(&mut coarse, &s.erosion, s.fields.hardness[0], |x, z, y| {
        sampler
            .strata([(x as f64 + 0.5) * cell, (z as f64 + 0.5) * cell])
            .hardness(y)
    });
    report.eroded_m3 =
        (coarse.budget.removed_bedrock_m + coarse.budget.removed_sediment_m) * cell * cell;
    report.deposited_m3 = coarse.budget.deposited_m * cell * cell;
    report.erosion_residual_m3 = coarse.budget.imbalance_m() * cell * cell;
    let coarse_basins = basins::analyze(
        &surfaces(&coarse),
        cubarium_rules::wrap::Wrap::torus(coarse.width as u32, coarse.depth as u32),
        cell,
    );
    mark(&mut report, "erosion_basins", &mut clock);
    let mut field = fields::refine(&coarse, (s.coarse_cell_m / c.voxel_m).round() as usize);
    let sill_floor = preserve_sills(c, p, &coarse, &coarse_basins, &mut field, &mut report)?;
    drop(coarse_basins);
    drop(coarse);
    let initial = surfaces(&field);
    let origin = [
        (p.origin_m[0] / c.voxel_m).floor() as i64,
        (p.origin_m[1] / c.voxel_m).floor() as i64,
    ];
    ensure!(
        initial
            .iter()
            .all(|h| *h >= c.voxel_m && *h < (c.height - 2) as f64 * c.voxel_m),
        "terrain exceeds floor/headroom; adjust recipe, do not clip it"
    );
    let principal = p.basins.iter().position(|b| b.principal).unwrap();
    let target = column(c, p, p.basins[principal].position_m);
    // Find the bottom reached from the intent, then route from that terminal.
    let hierarchy = basins::analyze_at(&initial, c.wrap(), c.voxel_m, origin);
    let terminal = hierarchy.basins[hierarchy.labels[target]].minimum;
    let secondary: Vec<_> = p
        .basins
        .iter()
        .filter(|b| !b.principal)
        .map(|b| basins::footprint(&initial, c.wrap(), column(c, p, b.position_m), b.level_m))
        .collect();
    let cut_floor: Vec<_> = initial
        .iter()
        .enumerate()
        .map(|(i, &h)| {
            if secondary.iter().any(|mask| mask[i]) {
                h
            } else {
                (h - s.channel_max_cut_m).max(sill_floor[i])
            }
        })
        .collect();
    let spring_column = column(c, p, p.spring_m);
    let hardness: Vec<_> = initial
        .iter()
        .enumerate()
        .map(|(i, &h)| {
            sampler
                .strata([
                    ((i % c.width as usize) as f64 + 0.5) * c.voxel_m,
                    ((i / c.width as usize) as f64 + 0.5) * c.voxel_m,
                ])
                .hardness(h)
        })
        .collect();
    let (_, receiver) = basins::incision_routing_at(
        &initial,
        &cut_floor,
        &hardness,
        c.wrap(),
        c.voxel_m,
        spring_column,
        terminal,
        origin,
        s,
    );
    let mut route = vec![spring_column];
    for _ in 0..field.samples() {
        let here = *route.last().unwrap();
        if here == terminal {
            break;
        }
        let next = receiver[here];
        ensure!(
            next < field.samples(),
            "principal spring has no descending basin route within protected sills and incision budget"
        );
        route.push(next);
    }
    ensure!(route.last() == Some(&terminal), "spring routing cycle");
    let course = channel::course(&route, &initial, &cut_floor, c.wrap(), c.voxel_m, s)?;
    let cuts = channel::incise(&course, &initial, &cut_floor, c.wrap(), c.voxel_m, s)?;
    let route = course.columns;
    for i in 0..cuts.len() {
        if cuts[i] < initial[i] {
            ensure!(
                cuts[i] + 1e-9 >= sill_floor[i],
                "channel would lower a protected spill lip at column {i}"
            );
            ensure!(
                initial[i] - cuts[i] <= s.channel_max_cut_m,
                "channel exceeds incision budget at column {i}"
            );
            ensure!(
                !secondary.iter().any(|m| m[i]),
                "channel intersects a secondary basin shell"
            );
            report.channel_cut_m3 += (initial[i] - cuts[i]) * c.cell_area();
            field.bedrock_m[i] = cuts[i];
            field.sediment_m[i] = 0.0;
        }
    }
    mark(&mut report, "refine_route", &mut clock);
    let surface = surfaces(&field);
    let hierarchy = basins::analyze_at(&surface, c.wrap(), c.voxel_m, origin);
    let mut sites = Vec::new();
    let mut shell: Vec<bool> = sill_floor.iter().map(|h| h.is_finite()).collect();
    for (intent, b) in p.basins.iter().enumerate() {
        let start = column(c, p, b.position_m);
        let leaf = hierarchy.labels[start];
        let mut id = leaf;
        while hierarchy.basins[id].spill_m < b.level_m {
            let Some(parent) = hierarchy.basins[id].parent else {
                break;
            };
            id = parent;
        }
        let level_y = (b.level_m.min(hierarchy.basins[id].spill_m) / c.voxel_m).floor() as u32;
        ensure!(level_y > 0 && level_y < c.height, "invalid basin level");
        let mask = basins::footprint(
            &surface,
            c.wrap(),
            hierarchy.basins[leaf].minimum,
            level_y as f64 * c.voxel_m,
        );
        ensure!(
            mask.iter().any(|v| *v),
            "basin intent {intent} has no storage at its level"
        );
        let reach = (s.shell_m / c.voxel_m).ceil() as i64;
        for (i, &inside) in mask.iter().enumerate() {
            if inside {
                let (x, z) = (i % c.width as usize, i / c.width as usize);
                for dz in -reach..=reach {
                    for dx in -reach..=reach {
                        if (dx as f64).hypot(dz as f64) * c.voxel_m > s.shell_m {
                            continue;
                        }
                        let (x, z) = c.wrap().col(x as i64 + dx, z as i64 + dz).unwrap();
                        shell[z as usize * c.width as usize + x as usize] = true;
                    }
                }
            }
        }
        sites.push(BasinSite {
            intent,
            basin: id,
            level_y,
            capacity_m3: 0.0,
            columns: mask,
        });
    }
    // Allocate the dense material exactly once. Geology is sampled once per column.
    let mut volume = Volume {
        config: c.clone(),
        material: vec![Material::Air; c.cells()],
        surface: vec![0; field.samples()],
    };
    for i in 0..field.samples() {
        let (x, z) = (i % c.width as usize, i / c.width as usize);
        let top = (surface[i] / c.voxel_m).round() as i32;
        let soil = (field.sediment_m[i] / c.voxel_m).round() as i32;
        let strata = sampler.strata([(x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m]);
        for y in 0..=top {
            volume.material[c.index(x as i64, y as u32, z as u32)] = if y == 0 {
                Material::Bedrock
            } else if shell[i] {
                Material::Rock
            } else if y > top - soil {
                Material::Soil
            } else if strata.hardness(y as f64 * c.voxel_m) >= s.fields.bedrock_hardness {
                Material::Bedrock
            } else {
                Material::Rock
            };
        }
        volume.surface[i] = top;
    }
    drop(field);
    // Fix shell solid AND air above it; tidy cannot raise a sill or plug its clearance.
    let mut protected = vec![false; c.cells()];
    for i in 0..c.cells() {
        protected[i] = shell[i % surface.len()];
    }
    for &col in &route {
        for y in 0..c.height {
            protected[y as usize * surface.len() + col] = true;
        }
    }
    report.carved_cells = carve_frames(&mut volume, p, s, &protected);
    mark(&mut report, "voxelize_habitat", &mut clock);
    report.tidied = crate::tidy::tidy(c, &mut volume.material, &protected, s.tidy_passes as usize);
    report.unsupported_cells =
        crate::terrarium::remove_unsupported(c, &mut volume.material, |_| {});
    for i in 0..volume.surface.len() {
        let (x, z) = (i % c.width as usize, i / c.width as usize);
        volume.surface[i] = (0..c.height)
            .rev()
            .find(|&y| volume.material[c.index(x as i64, y, z as u32)].is_solid())
            .unwrap_or(0) as i32;
    }
    mark(&mut report, "finish", &mut clock);
    let final_surface: Vec<_> = volume
        .surface
        .iter()
        .map(|&y| (y + 1) as f64 * c.voxel_m)
        .collect();
    let basins = basins::analyze_at(&final_surface, c.wrap(), c.voxel_m, origin);
    for site in &mut sites {
        let b = &p.basins[site.intent];
        let start = column(c, p, b.position_m);
        let wet = basins::footprint(
            &final_surface,
            c.wrap(),
            basins.basins[basins.labels[start]].minimum,
            site.level_y as f64 * c.voxel_m,
        );
        ensure!(
            wet.iter().any(|&v| v),
            "quantization erased basin {}",
            site.intent
        );
        ensure!(
            wet.iter().enumerate().all(|(i, &v)| !v || site.columns[i]),
            "late cut broke basin {} sill",
            site.intent
        );
        audit_containment(&volume, &wet, site.level_y)?;
        site.capacity_m3 = wet
            .iter()
            .enumerate()
            .filter(|(_, v)| **v)
            .map(|(i, _)| (site.level_y as f64 * c.voxel_m - final_surface[i]) * c.cell_area())
            .sum();
        site.columns = wet;
        site.basin = basins.labels[start];
    }
    let site = &sites[principal];
    let drain: Vec<_> = site
        .columns
        .iter()
        .enumerate()
        .filter(|(_, v)| **v)
        .map(|(i, _)| {
            (
                (i % c.width as usize) as u32,
                (volume.surface[i] + 1) as u32,
                (i / c.width as usize) as u32,
            )
        })
        .collect();
    let first = route[0];
    let spring = (
        (first % c.width as usize) as u32,
        (volume.surface[first] + 1) as u32,
        (first / c.width as usize) as u32,
    );
    ensure!(
        route
            .windows(2)
            .all(|p| volume.surface[p[1]] <= volume.surface[p[0]]),
        "finished spring channel climbs"
    );
    ensure!(
        site.columns[*route.last().unwrap()],
        "spring misses principal lake"
    );
    let lake_datum_y = site.level_y + 1;
    let river = route
        .iter()
        .map(|i| ((i % c.width as usize) as u32, (i / c.width as usize) as u32))
        .collect();
    mark(&mut report, "final_basins_audit", &mut clock);
    Ok(PreparedTerrain {
        volume,
        basins,
        sites,
        spring,
        drain,
        lake_datum_y,
        river,
        report,
        raised: Vec::new(),
    })
}

/// A dry coarse boundary around each intended basin stays at or above its spill.
/// This is a local finite mask, not a seam band. Sediment is untouched; rock added by
/// this layout constraint is booked separately from conservative geological transport.
fn preserve_sills(
    c: &Config,
    p: &MacroPlan,
    coarse: &Heightfield,
    tree: &basins::Hierarchy,
    fine: &mut Heightfield,
    report: &mut Report,
) -> Result<Vec<f64>> {
    let wrap = cubarium_rules::wrap::Wrap::torus(coarse.width as u32, coarse.depth as u32);
    let heights = surfaces(coarse);
    let factor = fine.width / coarse.width;
    let mut floor = vec![f64::NEG_INFINITY; fine.samples()];
    for intent in &p.basins {
        let col = column(c, p, intent.position_m);
        let at = coarse.idx((col % fine.width) / factor, (col / fine.width) / factor);
        let leaf = tree.labels[at];
        let mut id = leaf;
        while tree.basins[id].spill_m < intent.level_m {
            let Some(parent) = tree.basins[id].parent else {
                break;
            };
            id = parent;
        }
        let spill = if tree.basins[id].spill_m.is_finite() {
            tree.basins[id].spill_m
        } else {
            // A closed torus has a terminal root, not an exterior drain.
            intent.level_m
        };
        let inside = basins::footprint(&heights, wrap, tree.basins[leaf].minimum, spill);
        for i in 0..coarse.samples() {
            if inside[i] || !wrap.neighbours4(i).into_iter().any(|j| inside[j]) {
                continue;
            }
            for dz in 0..factor {
                for dx in 0..factor {
                    let j = fine.idx(
                        (i % coarse.width) * factor + dx,
                        (i / coarse.width) * factor + dz,
                    );
                    floor[j] = floor[j].max(spill);
                    let add = (spill - fine.surface_m(j)).max(0.0);
                    fine.bedrock_m[j] += add;
                    report.sill_raise_m3 += add * fine.cell_m * fine.cell_m;
                }
            }
        }
    }
    Ok(floor)
}

/// Hall/arch mouths in local cliff frames. Uses the terrarium's rounded vault profile;
/// floors and roofs remain real rock, and shell/stream cells cannot be carved.
fn carve_frames(v: &mut Volume, p: &MacroPlan, s: &Settings, protected: &[bool]) -> usize {
    let c = &v.config;
    let mut carved = 0;
    for frame in &p.frames {
        let (sn, cs) = frame.yaw_rad.sin_cos();
        let [width, height, depth] = frame.size_m;
        let origin = [
            frame.origin_m[0] + p.origin_m[0],
            frame.origin_m[2] + p.origin_m[1],
        ];
        let radius = (width.hypot(depth) / c.voxel_m).ceil() as i64;
        let (ox, oz) = (
            (origin[0] / c.voxel_m).floor() as i64,
            (origin[1] / c.voxel_m).floor() as i64,
        );
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let (x, z) = c.wrap().col(ox + dx, oz + dz).unwrap();
                let delta = c.wrap_m().delta(
                    (origin[0], origin[1]),
                    ((x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m),
                );
                let (u, t) = (cs * delta.0 - sn * delta.1, sn * delta.0 + cs * delta.1);
                if u.abs() >= width * 0.5 || t < 0.0 || t >= depth {
                    continue;
                }
                let flank = width * 0.5 - u.abs();
                let head = height - crate::terrarium::round_in(height.min(width * 0.5), flank);
                let back = if frame.opening == Opening::Hall {
                    crate::terrarium::round_in(height, depth - t)
                } else {
                    0.0
                };
                let floor = (frame.origin_m[1] / c.voxel_m).ceil() as i32;
                let col = z as usize * c.width as usize + x as usize;
                let roof = (s.shell_m / c.voxel_m).ceil() as i32;
                let ceil = ((frame.origin_m[1] + head - back) / c.voxel_m).floor() as i32;
                // A roof must already exist. Near the mouth the opening may meet the sky.
                let ceil = ceil.min(v.surface[col] - roof);
                for y in (floor + 1).max(1)..=ceil.min(c.height as i32 - 2) {
                    let i = c.index(x as i64, y as u32, z);
                    if !protected[i] && v.material[i].is_solid() {
                        v.material[i] = Material::Air;
                        carved += 1;
                    }
                }
            }
        }
    }
    carved
}

/// Actual 3-D void flood under the intended water plane. A tunnel below an intact
/// heightfield sill is a leak; late cutters must rerun this before installation.
pub fn audit_containment(v: &Volume, columns: &[bool], level_y: u32) -> Result<()> {
    let c = &v.config;
    let plane = columns.len();
    let mut seen = vec![false; plane * level_y as usize];
    let mut stack = Vec::new();
    for (col, &wet) in columns.iter().enumerate() {
        if wet {
            let y = v.surface[col] + 1;
            if y >= 0 && y < level_y as i32 {
                let i = y as usize * plane + col;
                seen[i] = true;
                stack.push(i);
            }
        }
    }
    while let Some(i) = stack.pop() {
        let (x, y, z) = c.coords(i);
        let col = i % plane;
        ensure!(
            columns[col] && y > 0,
            "basin leaks below its sill at ({x},{y},{z})"
        );
        for (dx, dy, dz) in [
            (-1, 0, 0),
            (1, 0, 0),
            (0, -1, 0),
            (0, 1, 0),
            (0, 0, -1),
            (0, 0, 1),
        ] {
            let ny = y as i32 + dy;
            if ny < 0 || ny >= level_y as i32 {
                continue;
            }
            if let Some(j) = c.index_at(x as i64 + dx, ny as u32, z as i64 + dz)
                && !seen[j]
                && !v.material[j].is_solid()
            {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    Ok(())
}

pub(crate) fn install(world: &mut World, s: &Settings) {
    let c = world.config.clone();
    let p = s.layout(&c);
    let ready =
        prepare(&c, s, &p).expect("planned terrain preparation failed for the requested seed");
    for (stage, seconds) in &ready.report.stages_s {
        eprintln!("terrain-plan stage={stage} seconds={seconds:.6}");
    }
    eprintln!(
        "terrain-plan erosion removed_m3={} deposited_m3={} residual_m3={} layout_cut_m3={}",
        ready.report.eroded_m3,
        ready.report.deposited_m3,
        ready.report.erosion_residual_m3,
        ready.report.channel_cut_m3
    );
    world.material = std::sync::Arc::new(ready.volume.material);
    world.spring_cell = Some(ready.spring);
    world.lake_drain = ready.drain;
    world.lake_datum_y = Some(ready.lake_datum_y);
    world.outlet_cell = None;
    world.config.spring_k_m2_per_s = 0.0;
    world.config.reentry_floor_head_m = (ready.lake_datum_y.saturating_sub(1)) as f64 * c.voxel_m;
    // The stacked map's springs (its tarn's feed, the Core's seep) may draw the aquifer
    // `aquifer_draw_m` under the lake's datum: with the table charged to the lake's surface
    // there is otherwise nothing above the stream's floor for them to take.
    if let Some(r) = &s.stack {
        world.config.reentry_floor_head_m = (world.config.reentry_floor_head_m - r.aquifer_draw_m).max(0.0);
    }
    for lake in &ready.raised {
        match world.declare_raised_lake(*lake) {
            Ok(e) => eprintln!(
                "terrain-plan raised lake at={:?} floor_y={} level_y={} spill_y={:?} cells={} feed_m3_per_s={}",
                lake.at,
                e.floor_y,
                e.level_y,
                e.spill_y,
                e.cells.len(),
                lake.feed_m3_per_s
            ),
            Err(e) => eprintln!("terrain-plan raised lake at={:?} refused: {e}", lake.at),
        }
    }
}
