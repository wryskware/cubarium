//! Stacked rock masses round a big lake (TERRAIN-STACK, Look 1 of
//! `design/7_Research/terrain-creative-opus-2026-10-23.md`): a Compose → Stack → Water →
//! Carve pipeline beside [`crate::terrain_plan`], not an edit of its kernel sum.
//!
//! - **Compose** ([`compose`]): a handful of elements per composition cell, in metres: one
//!   irregular lake basin, a ring of masses round it (footprint, storey heights, inset
//!   means, ramp heading), spires on the tallest, one spring.
//! - **Stack** ([`stack`]): per column a ground height plus up to [`stack::K`] overhanging
//!   slabs. Storeys step back by wandering inset fields (flush cliffs to broad ledges; a
//!   negative inset is a lip), risers drift between sheer and steep, treads roll. Each mass
//!   gets a graded ramp corridor by design. Then the water table by **area share**, the
//!   spring course over the risers into the lake, and a thick anchored arch found on the
//!   finished field.
//! - **Carve** ([`carve`]): voxels only for what the stack cannot hold: soft-bed undercuts
//!   on cliffs, halls in tall risers. Then the shared tidy, unsupported removal and soil.
//!
//! Water is today's single-table hydrology: every hollow under the table is the table
//! showing, joined to the aquifer through its floor; the spring is the aquifer coming up.
//! Torus-periodic in both axes. The look is Wrysk's; defaults are a first proposal.

pub mod carve;
pub mod compose;
pub mod stack;
#[cfg(test)]
mod tests;

use crate::Config;
use crate::terrain_plan::{BasinIntent, MacroPlan, Streams};
use serde::{Deserialize, Serialize};

/// Every number of the stacked-masses map type. Lengths and heights in metres, angles in
/// radians; `[lo, hi]` pairs are seeded ranges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StackRecipe {
    /// Composition cell, m: one lake with its ring of masses per cell; a larger world
    /// holds more cells of the same physical size.
    pub cell_m: f64,
    /// Nominal water table, m above the floor: the lowland and the masses' feet are built
    /// round it before the area share sets the real one.
    pub table_m: f64,
    /// Share of the world's area the table floods, 0..1.
    pub water_share: f64,
    /// How far the area-share table may fall below / rise above `table_m`, m.
    pub table_range_m: [f64; 2],
    /// Lake footprint radius range, m.
    pub lake_radius_m: [f64; 2],
    /// Lake footprint aspect range (minor/major axis).
    pub lake_aspect: [f64; 2],
    /// Lobe amplitude of the lake outline, fraction of its radius.
    pub lake_lobes: f64,
    /// Warp amplitude of the lake outline, m.
    pub lake_warp_m: f64,
    /// Warp wavelength of the lake outline, m.
    pub lake_warp_wavelength_m: f64,
    /// How far the lake centre may sit from its cell centre, m.
    pub lake_jitter_m: f64,
    /// Bed depth under the nominal table at the shore, m.
    pub lake_shelf_m: f64,
    /// Further bed depth reached in the middle, m.
    pub lake_depth_m: f64,
    /// Distance inside the shore over which the bed deepens, m.
    pub lake_deep_reach_m: f64,
    /// Rise of the lowland above the shore from the lake outward, m.
    pub lowland_rise_m: f64,
    /// Distance from the shore over which the lowland rises, m.
    pub lowland_reach_m: f64,
    /// Lowland undulation amplitude, m: islands, bays and ponds come from it.
    pub lowland_relief_m: f64,
    /// Lowland undulation wavelength, m.
    pub lowland_wavelength_m: f64,
    /// Masses per composition cell.
    pub masses: u32,
    /// Distance of a mass centre from its lake centre, range, m.
    pub mass_distance_m: [f64; 2],
    /// How far every mass keeps back from the lake outline, m: its footprint is clipped
    /// there, so its lakeward faces stand straight from the water (negative stands into it).
    pub lake_margin_m: f64,
    /// Seeded spread of a mass's bearing round the lake, radians.
    pub mass_angle_jitter_rad: f64,
    /// Mass footprint radius range, m.
    pub mass_radius_m: [f64; 2],
    /// Mass footprint aspect range.
    pub mass_aspect: [f64; 2],
    /// Lobe amplitude of a mass footprint, fraction of its radius.
    pub mass_lobes: f64,
    /// Warp amplitude of a mass footprint, m.
    pub mass_warp_m: f64,
    /// Warp wavelength of a mass footprint, m.
    pub mass_warp_wavelength_m: f64,
    /// Height of a mass's foot above the nominal table, m.
    pub mass_foot_m: f64,
    /// Storeys per mass, range (inclusive).
    pub storeys: [u32; 2],
    /// Storey height range, m; drawn per storey, so no two share one height.
    pub storey_m: [f64; 2],
    /// Slow drift of a storey's height across its mass, fraction of the storey.
    pub storey_drift: f64,
    /// Wavelength of that drift, m.
    pub storey_drift_wavelength_m: f64,
    /// Highest a stacked mass may stand, m above the floor; taller stacks are scaled down.
    pub max_top_m: f64,
    /// Mean step-back of a storey from the one below, range, m (drawn per storey).
    pub inset_m: [f64; 2],
    /// Wander of the step-back round its mean, m; where it goes negative the storey above
    /// overhangs as a lip.
    pub inset_swing_m: f64,
    /// Wavelength of that wander, m.
    pub inset_wavelength_m: f64,
    /// Horizontal run of a riser, range, m: near zero is a sheer cliff, the top a steep
    /// slope; it drifts along every face.
    pub riser_run_m: [f64; 2],
    /// Wavelength of the riser drift, m.
    pub riser_wavelength_m: f64,
    /// Furthest a lip reaches past its riser, m.
    pub lip_m: f64,
    /// Thickness of a lip slab, m.
    pub lip_thickness_m: f64,
    /// Clear height a lip needs under it, m; lower lips are left solid.
    pub lip_clear_m: f64,
    /// Roll of the treads, m (scaled up the stack): no tread is flat.
    pub tread_roll_m: f64,
    /// Wavelength of the tread roll, m.
    pub tread_roll_wavelength_m: f64,
    /// Width of each mass's ramp corridor, m.
    pub ramp_width_m: f64,
    /// Ramp grade, rise per run (the walk rule allows far steeper).
    pub ramp_grade: f64,
    /// Spires on the tallest masses, per cell.
    pub spires: u32,
    /// Spire base radius range, m.
    pub spire_radius_m: [f64; 2],
    /// Spire rise above its mass's top, range, m.
    pub spire_rise_m: [f64; 2],
    /// Highest a spire may stand, m above the floor.
    pub spire_max_m: f64,
    /// Arch deck thickness at the crown, m.
    pub arch_deck_m: f64,
    /// Arch deck width across the passage under it, m.
    pub arch_width_m: f64,
    /// How much the deck widens into each abutment, m.
    pub arch_widen_m: f64,
    /// Span between abutments, range, m.
    pub arch_span_m: [f64; 2],
    /// Least clear height under the crown, m.
    pub arch_window_m: f64,
    /// Vault exponent of the soffit (2 round, higher flatter).
    pub arch_vault_exponent: f64,
    /// Halls per cell.
    pub halls: u32,
    /// Hall width, height and depth, m.
    pub hall_size_m: [f64; 3],
    /// Rock kept over a hall's roof, m.
    pub hall_roof_m: f64,
    /// How far a hall floor (and an arch's window floor) must stand above the table, m.
    pub dry_margin_m: f64,
    /// Soft-bed undercut depth into a cliff face, m.
    pub undercut_m: f64,
    /// Rock that must continue above a cut cell, m (keeps gentle slopes whole).
    pub undercut_roof_m: f64,
    /// Lowest undercut, m above the table.
    pub undercut_above_m: f64,
    /// Layer table: period of a soft bed and the hard cap over it, m.
    pub bed_period_m: f64,
    /// Share of each period that is soft bed, 0..1.
    pub soft_bed_share: f64,
    /// Bed dip and wander amplitude, m.
    pub bed_warp_m: f64,
    /// Bed wander wavelength, m.
    pub bed_wavelength_m: f64,
    /// Spring channel bed width, m.
    pub channel_width_m: f64,
    /// Spring channel depth below the ground it crosses, m.
    pub channel_depth_m: f64,
    /// How far inside its top tread the spring rises, m.
    pub spring_inset_m: f64,
    /// Soil over open floors, m; deeper on level ground.
    pub soil_m: f64,
    pub soil_level_m: f64,
    /// Neighbourhood that decides "level ground" for deep soil, m.
    pub soil_level_reach_m: f64,
    /// Bounded tidy sweeps.
    pub tidy_passes: u32,
}

impl Default for StackRecipe {
    fn default() -> Self {
        Self {
            cell_m: 64.0,
            table_m: 2.75,
            water_share: 0.2,
            table_range_m: [0.5, 1.25],
            lake_radius_m: [15.0, 18.0],
            lake_aspect: [0.65, 0.9],
            lake_lobes: 0.3,
            lake_warp_m: 3.0,
            lake_warp_wavelength_m: 14.0,
            lake_jitter_m: 3.0,
            lake_shelf_m: 0.4,
            lake_depth_m: 1.4,
            lake_deep_reach_m: 6.0,
            lowland_rise_m: 2.5,
            lowland_reach_m: 14.0,
            lowland_relief_m: 0.45,
            lowland_wavelength_m: 9.0,
            masses: 6,
            mass_distance_m: [21.0, 27.0],
            lake_margin_m: 0.0,
            mass_angle_jitter_rad: 0.3,
            mass_radius_m: [11.0, 15.0],
            mass_aspect: [0.6, 1.0],
            mass_lobes: 0.3,
            mass_warp_m: 3.0,
            mass_warp_wavelength_m: 12.0,
            mass_foot_m: 0.35,
            storeys: [3, 5],
            storey_m: [1.4, 3.0],
            storey_drift: 0.15,
            storey_drift_wavelength_m: 20.0,
            max_top_m: 12.5,
            inset_m: [0.8, 2.4],
            inset_swing_m: 2.2,
            inset_wavelength_m: 9.0,
            riser_run_m: [0.05, 0.9],
            riser_wavelength_m: 7.0,
            lip_m: 0.6,
            lip_thickness_m: 0.5,
            lip_clear_m: 0.75,
            tread_roll_m: 0.3,
            tread_roll_wavelength_m: 5.0,
            ramp_width_m: 1.75,
            ramp_grade: 0.75,
            spires: 2,
            spire_radius_m: [1.0, 1.6],
            spire_rise_m: [2.0, 3.0],
            spire_max_m: 14.5,
            arch_deck_m: 1.25,
            arch_width_m: 3.0,
            arch_widen_m: 1.5,
            arch_span_m: [4.0, 10.0],
            arch_window_m: 1.5,
            arch_vault_exponent: 2.0,
            halls: 3,
            hall_size_m: [2.0, 1.5, 3.0],
            hall_roof_m: 0.75,
            dry_margin_m: 0.5,
            undercut_m: 0.5,
            undercut_roof_m: 1.0,
            undercut_above_m: 0.5,
            bed_period_m: 3.1,
            soft_bed_share: 0.18,
            bed_warp_m: 0.8,
            bed_wavelength_m: 14.0,
            channel_width_m: 0.75,
            channel_depth_m: 0.25,
            spring_inset_m: 1.0,
            soil_m: 0.25,
            soil_level_m: 0.5,
            soil_level_reach_m: 0.75,
            tidy_passes: 2,
        }
    }
}

impl StackRecipe {
    /// Composition cells across x and z for this world.
    pub fn cells(&self, c: &Config) -> [usize; 2] {
        [c.width, c.depth].map(|n| ((n as f64 * c.voxel_m / self.cell_m).round() as usize).max(1))
    }

    pub(crate) fn validate(&self, c: &Config) -> anyhow::Result<()> {
        use anyhow::ensure;
        ensure!(c.topology.wraps_z(), "stacked masses need a torus");
        let cells = self.cells(c);
        ensure!(cells[0] * cells[1] <= 64, "stacked masses exceed the bounded cell budget");
        let half = [c.width, c.depth]
            .map(|n| n as f64 * c.voxel_m / cells[0].max(cells[1]) as f64)
            .into_iter()
            .fold(f64::INFINITY, f64::min)
            .min(self.cell_m)
            * 0.5;
        let half_world = [c.width, c.depth].map(|n| n as f64 * c.voxel_m * 0.5).into_iter().fold(f64::INFINITY, f64::min);
        for (name, r) in [
            ("lake_radius_m", self.lake_radius_m),
            ("lake_aspect", self.lake_aspect),
            ("mass_distance_m", self.mass_distance_m),
            ("mass_radius_m", self.mass_radius_m),
            ("mass_aspect", self.mass_aspect),
            ("storey_m", self.storey_m),
            ("inset_m", self.inset_m),
            ("riser_run_m", self.riser_run_m),
            ("spire_radius_m", self.spire_radius_m),
            ("spire_rise_m", self.spire_rise_m),
            ("arch_span_m", self.arch_span_m),
        ] {
            ensure!(r[0] <= r[1], "stack.{name} must be ordered");
        }
        ensure!(self.storeys[0] >= 1 && self.storeys[0] <= self.storeys[1] && self.storeys[1] <= 6, "stack.storeys must be 1..=6 and ordered");
        ensure!((1..=12).contains(&self.masses), "stack.masses must be 1..=12");
        ensure!(self.spires <= self.masses, "more spires than masses");
        let reach = |r: f64, lobes: f64, warp: f64| r * (1.0 + lobes * 1.25) + warp;
        ensure!(
            reach(self.mass_radius_m[1], self.mass_lobes, self.mass_warp_m) + self.ramp_extent() < half_world,
            "a mass must end before its antipode"
        );
        ensure!(
            reach(self.lake_radius_m[1], self.lake_lobes, self.lake_warp_m) < half_world,
            "a lake must end before its antipode"
        );
        ensure!(self.mass_distance_m[1] < half + self.cell_m * 0.5, "masses must stay near their lake");
        ensure!(self.lake_aspect[0] > 0.0 && self.mass_aspect[0] > 0.0, "aspects must be positive");
        ensure!(self.ramp_grade > 0.0 && self.ramp_width_m > 0.0, "ramps need a grade and a width");
        ensure!(self.bed_period_m > 0.0 && (0.0..1.0).contains(&self.soft_bed_share), "invalid layer table");
        let top = self.table_m + self.table_range_m[1] + self.mass_foot_m;
        let ceiling = (c.height as f64 - 3.0) * c.voxel_m;
        ensure!(self.max_top_m > top && self.max_top_m < ceiling, "max_top_m must clear the foot and the world ceiling");
        ensure!(self.spire_max_m < ceiling, "spires must stay under the world ceiling");
        ensure!(self.table_m - self.lake_shelf_m - self.lake_depth_m - self.lowland_relief_m >= 2.0 * c.voxel_m,
            "the lake bed must stay above the floor");
        ensure!(self.hall_size_m.iter().all(|&v| v > 0.0), "hall size must be positive");
        Ok(())
    }

    /// The furthest a ramp corridor reaches past its mass's footprint, m.
    fn ramp_extent(&self) -> f64 {
        self.storey_m[1] / self.ramp_grade * 0.5 + 1.0
    }

    /// The minimal shared plan: the translation and one principal basin intent at the
    /// first lake (the table is set later by area share; `level_m` is the nominal table).
    pub fn layout(&self, c: &Config, streams: &Streams) -> MacroPlan {
        let comp = compose::compose(c, self, streams);
        let lake = &comp.lakes[0];
        MacroPlan {
            origin_m: [0.0, 0.0],
            base_m: self.table_m,
            nodes: vec![],
            curves: vec![],
            basins: vec![BasinIntent { position_m: lake.blob.centre, level_m: self.table_m, principal: true }],
            frames: vec![],
            spring_m: comp.masses[comp.spring_mass].blob.centre,
        }
    }
}

/// What the stacked pipeline built, for reports and the route check.
#[derive(Clone, Default)]
pub struct StackReport {
    /// Storeys of each mass, in composition order.
    pub storeys: Vec<u32>,
    /// Top of each mass, m.
    pub mass_top_m: Vec<f64>,
    /// Columns on each mass's top tread (spires excluded), for the route check.
    pub top_columns: Vec<Vec<u32>>,
    /// The area-share water table, m (the water's top row boundary).
    pub table_m: f64,
    /// Share of columns under the table, 0..1.
    pub water_share: f64,
    pub arches: usize,
    pub halls: usize,
    pub undercut_cells: usize,
    pub lip_columns: usize,
    pub spring_drop_m: f64,
}

impl std::fmt::Debug for StackReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StackReport")
            .field("storeys", &self.storeys)
            .field("mass_top_m", &self.mass_top_m)
            .field("top_columns", &self.top_columns.iter().map(Vec::len).collect::<Vec<_>>())
            .field("table_m", &self.table_m)
            .field("water_share", &self.water_share)
            .field("arches", &self.arches)
            .field("halls", &self.halls)
            .field("undercut_cells", &self.undercut_cells)
            .field("lip_columns", &self.lip_columns)
            .field("spring_drop_m", &self.spring_drop_m)
            .finish()
    }
}

impl StackReport {
    /// Whether each mass's top tread is in the largest component of the step graph at
    /// `step_m`: the ramp guarantee, checked on the finished voxels.
    pub fn mass_routes(&self, volume: &crate::generate::Volume, step_m: f64) -> Vec<bool> {
        let c = &volume.config;
        let plane = (c.width * c.depth) as usize;
        let mut faces = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                let col = (z * c.width + x) as usize;
                for y in 0..c.height - 1 {
                    let j = y as usize * plane + col;
                    if volume.material[j].is_solid() && !volume.material[j + plane].is_solid() {
                        faces.push((x, y, z));
                    }
                }
            }
        }
        let ids = crate::walk::components_on(&faces, c.wrap(), crate::walk::climb_voxels(step_m, c.voxel_m), &[]);
        let mut sizes = rustc_hash::FxHashMap::default();
        for &id in &ids {
            *sizes.entry(id).or_insert(0usize) += 1;
        }
        let Some(main) = sizes.into_iter().max_by_key(|&(id, n)| (n, std::cmp::Reverse(id))).map(|(id, _)| id) else {
            return vec![false; self.top_columns.len()];
        };
        let mut top_main = vec![false; plane];
        for (&(x, y, z), &id) in faces.iter().zip(&ids) {
            let col = (z * c.width + x) as usize;
            if id == main && volume.surface[col] == y as i32 {
                top_main[col] = true;
            }
        }
        self.top_columns
            .iter()
            .map(|cols| cols.iter().any(|&i| top_main[i as usize]))
            .collect()
    }
}

/// Descriptive readouts printed on every sheet (not gates). `surface_m` is each column's
/// top surface, `wet` whether it holds standing water.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Readouts {
    /// Share within ±0.25 m of the commonest height (0.25 m bins).
    pub flat: f64,
    /// Share standing above 6 m.
    pub above_6m: f64,
    /// Share steeper than 63° (slope over 2 by central differences).
    pub cliff: f64,
    /// Share under water.
    pub water: f64,
    /// Connected water bodies (4-neighbour, wrapped) of at least `min_cells` columns.
    pub water_bodies: usize,
}

impl std::fmt::Display for Readouts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "flat {:.0}% | above 6 m {:.0}% | cliff {:.0}% | water {:.0}% | water bodies {}",
            self.flat * 100.0,
            self.above_6m * 100.0,
            self.cliff * 100.0,
            self.water * 100.0,
            self.water_bodies
        )
    }
}

pub fn readouts(surface_m: &[f64], wet: &[bool], wrap: cubarium_rules::wrap::Wrap, cell_m: f64, min_cells: usize) -> Readouts {
    let n = surface_m.len();
    assert_eq!(n, wet.len());
    if n == 0 {
        return Readouts::default();
    }
    let bin = |h: f64| (h / 0.25).floor().max(0.0) as usize;
    let mut hist = vec![0usize; surface_m.iter().map(|&h| bin(h)).max().unwrap_or(0) + 1];
    for &h in surface_m {
        hist[bin(h)] += 1;
    }
    let mode = (hist.iter().enumerate().max_by_key(|&(i, &k)| (k, std::cmp::Reverse(i))).unwrap().0 as f64 + 0.5) * 0.25;
    let flat = surface_m.iter().filter(|&&h| (h - mode).abs() <= 0.25).count();
    let above = surface_m.iter().filter(|&&h| h > 6.0).count();
    let mut cliff = 0usize;
    for i in 0..n {
        let [w, e, s, nn] = [0, 1, 2, 3].map(|k| wrap.neighbours4(i)[k]);
        let gx = (surface_m[e] - surface_m[w]) / (2.0 * cell_m);
        let gz = (surface_m[nn] - surface_m[s]) / (2.0 * cell_m);
        cliff += usize::from(gx.hypot(gz) > 2.0);
    }
    let water = wet.iter().filter(|&&v| v).count();
    let mut seen = vec![false; n];
    let mut bodies = 0;
    let mut stack = Vec::new();
    for start in 0..n {
        if !wet[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut size = 0usize;
        while let Some(i) = stack.pop() {
            size += 1;
            for j in wrap.neighbours4(i) {
                if wet[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        bodies += usize::from(size >= min_cells.max(1));
    }
    let n = n as f64;
    Readouts { flat: flat as f64 / n, above_6m: above as f64 / n, cliff: cliff as f64 / n, water: water as f64 / n, water_bodies: bodies }
}

/// Run the four stages. `p` carries only the translation (and the basin intent for the
/// shared tools); geometry is built from the recipe.
pub fn prepare(
    c: &Config,
    s: &crate::terrain_plan::Settings,
    r: &StackRecipe,
    p: &MacroPlan,
) -> anyhow::Result<crate::terrain_plan::PreparedTerrain> {
    use crate::terrain_plan::finish::{BasinSite, PreparedTerrain, Report};
    use std::time::Instant;
    r.validate(c)?;
    let mut report = Report::default();
    let mut clock = Instant::now();
    let mut mark = |report: &mut Report, name: &'static str| {
        report.stages_s.push((name, clock.elapsed().as_secs_f64()));
        clock = Instant::now();
    };
    let comp = compose::compose(c, r, &s.streams);
    mark(&mut report, "compose");
    let origin = c.wrap_m().canon(p.origin_m[0], p.origin_m[1]).unwrap_or((0.0, 0.0));
    let mut field = stack::build(c, r, &comp, [origin.0, origin.1]);
    mark(&mut report, "stack");
    let level_y = stack::table_row(&field, c, r);
    let table_m = level_y as f64 * c.voxel_m;
    stack::spring_course(&mut field, c, r, &comp, table_m);
    let arches = stack::arch(&mut field, c, r, &comp, table_m);
    let frames = stack::hall_sites(&field, c, r, &comp, table_m);
    mark(&mut report, "water_features");
    let carved = carve::carve(c, r, &field, &frames, table_m, s.streams.geology ^ c.seed);
    mark(&mut report, "carve_finish");
    let volume = carved.volume;
    let w = c.width as usize;
    let plane = field.ground.len();
    // The ground under any lip or deck: the top of each column's run up from the floor.
    // Water stands on it, under overhangs too.
    let ground_row: Vec<i32> = (0..plane)
        .map(|i| {
            (1..c.height as usize).find(|&y| !volume.material[y * plane + i].is_solid()).map_or(c.height as i32 - 1, |y| y as i32 - 1)
        })
        .collect();
    let wet: Vec<bool> = (0..plane).map(|i| ground_row[i] + 1 < level_y as i32).collect();
    let final_surface: Vec<f64> = volume.surface.iter().map(|&y| (y + 1) as f64 * c.voxel_m).collect();
    let basins = crate::terrain_plan::basins::analyze_at(&final_surface, c.wrap(), c.voxel_m, [0, 0]);
    crate::terrain_plan::finish::audit_containment(&volume, &wet, level_y)?;
    let lake_col = field.lake_columns[0];
    anyhow::ensure!(wet[lake_col], "the principal lake stands dry at the area-share table");
    let drain: Vec<(u32, u32, u32)> = (0..plane)
        .filter(|&i| wet[i])
        .map(|i| ((i % w) as u32, (ground_row[i] + 1) as u32, (i / w) as u32))
        .collect();
    let course = &field.course;
    anyhow::ensure!(!course.is_empty(), "no spring course");
    let first = course[0];
    let spring = ((first % w) as u32, (volume.surface[first] + 1) as u32, (first / w) as u32);
    anyhow::ensure!(
        course.windows(2).all(|q| volume.surface[q[1]] <= volume.surface[q[0]]),
        "finished spring channel climbs"
    );
    anyhow::ensure!(wet[*course.last().unwrap()], "spring misses the lake");
    let capacity_m3: f64 = (0..plane)
        .filter(|&i| wet[i])
        .map(|i| (level_y as i32 - ground_row[i] - 1) as f64 * c.voxel_m * c.cell_area())
        .sum();
    let sites = vec![BasinSite { intent: 0, basin: basins.labels[lake_col], level_y, capacity_m3, columns: wet.clone() }];
    let river = course.iter().map(|&i| ((i % w) as u32, (i / w) as u32)).collect();
    report.carved_cells = carved.carved;
    report.unsupported_cells = carved.unsupported;
    report.tidied = carved.tidied;
    report.channel_cut_m3 = field.channel_cut_m3;
    report.stack = Some(StackReport {
        storeys: comp.masses.iter().map(|m| m.storeys.len() as u32).collect(),
        mass_top_m: field.mass_top_m.clone(),
        top_columns: field.top_columns.clone(),
        table_m,
        water_share: wet.iter().filter(|&&v| v).count() as f64 / plane as f64,
        arches,
        halls: carved.halls,
        undercut_cells: carved.undercut,
        lip_columns: field.lip_columns,
        spring_drop_m: final_surface[first] - final_surface[*course.last().unwrap()],
    });
    mark(&mut report, "audit");
    Ok(PreparedTerrain { volume, basins, sites, spring, drain, lake_datum_y: level_y + 1, river, report })
}

pub(crate) fn rows() -> Vec<crate::registry::Row> {
    use crate::registry::{Range, Row};
    let (p, n, f, a) = (Range::positive(), Range::nonneg(), Range::fraction(), Range::any());
    [
        ("cell_m", "m", p, "composition cell: one lake and its ring of masses"),
        ("table_m", "m", p, "nominal water table the lowland is built round"),
        ("water_share", "fraction", f, "share of the area the table floods"),
        ("table_range_m.*", "m", n, "how far the area-share table may fall / rise"),
        ("lake_radius_m.*", "m", p, "lake footprint radius range"),
        ("lake_aspect.*", "ratio", p, "lake footprint aspect range"),
        ("lake_lobes", "fraction", n, "lake outline lobe amplitude"),
        ("lake_warp_m", "m", n, "lake outline warp amplitude"),
        ("lake_warp_wavelength_m", "m", p, "lake outline warp wavelength"),
        ("lake_jitter_m", "m", n, "lake centre offset from its cell centre"),
        ("lake_shelf_m", "m", n, "bed depth under the nominal table at the shore"),
        ("lake_depth_m", "m", n, "further bed depth in the middle"),
        ("lake_deep_reach_m", "m", p, "distance inside the shore over which the bed deepens"),
        ("lowland_rise_m", "m", n, "lowland rise above the shore"),
        ("lowland_reach_m", "m", p, "distance over which the lowland rises"),
        ("lowland_relief_m", "m", n, "lowland undulation amplitude"),
        ("lowland_wavelength_m", "m", p, "lowland undulation wavelength"),
        ("masses", "count", Range::closed(1.0, 12.0), "masses per composition cell"),
        ("mass_distance_m.*", "m", p, "mass centre distance from its lake"),
        ("lake_margin_m", "m", a, "how far masses keep back from the lake outline"),
        ("mass_angle_jitter_rad", "radians", n, "spread of a mass's bearing round the lake"),
        ("mass_radius_m.*", "m", p, "mass footprint radius range"),
        ("mass_aspect.*", "ratio", p, "mass footprint aspect range"),
        ("mass_lobes", "fraction", n, "mass outline lobe amplitude"),
        ("mass_warp_m", "m", n, "mass outline warp amplitude"),
        ("mass_warp_wavelength_m", "m", p, "mass outline warp wavelength"),
        ("mass_foot_m", "m", a, "mass foot above the nominal table"),
        ("storeys.*", "count", Range::closed(1.0, 6.0), "storeys per mass, range"),
        ("storey_m.*", "m", p, "storey height range"),
        ("storey_drift", "fraction", f, "storey height drift across a mass"),
        ("storey_drift_wavelength_m", "m", p, "storey drift wavelength"),
        ("max_top_m", "m", p, "highest stacked mass top"),
        ("inset_m.*", "m", n, "mean step-back of a storey, range"),
        ("inset_swing_m", "m", n, "wander of the step-back (negative makes lips)"),
        ("inset_wavelength_m", "m", p, "step-back wander wavelength"),
        ("riser_run_m.*", "m", n, "riser horizontal run range (sheer to steep)"),
        ("riser_wavelength_m", "m", p, "riser drift wavelength"),
        ("lip_m", "m", n, "furthest lip reach past its riser"),
        ("lip_thickness_m", "m", p, "lip slab thickness"),
        ("lip_clear_m", "m", n, "clear height a lip needs under it"),
        ("tread_roll_m", "m", n, "tread roll amplitude"),
        ("tread_roll_wavelength_m", "m", p, "tread roll wavelength"),
        ("ramp_width_m", "m", p, "ramp corridor width"),
        ("ramp_grade", "m/m", p, "ramp rise per run"),
        ("spires", "count", Range::closed(0.0, 12.0), "spires per cell on the tallest masses"),
        ("spire_radius_m.*", "m", p, "spire base radius range"),
        ("spire_rise_m.*", "m", n, "spire rise above its mass, range"),
        ("spire_max_m", "m", p, "highest spire top"),
        ("arch_deck_m", "m", p, "arch deck thickness at the crown"),
        ("arch_width_m", "m", p, "arch deck width across its passage"),
        ("arch_widen_m", "m", n, "deck widening into the abutments"),
        ("arch_span_m.*", "m", p, "arch span range"),
        ("arch_window_m", "m", p, "least clear height under the crown"),
        ("arch_vault_exponent", "ratio", Range::at_least(1.0), "soffit vault exponent"),
        ("halls", "count", Range::closed(0.0, 16.0), "halls per cell"),
        ("hall_size_m.*", "m", p, "hall width height depth"),
        ("hall_roof_m", "m", n, "rock over a hall roof"),
        ("dry_margin_m", "m", n, "hall floor and arch window floor above the table"),
        ("undercut_m", "m", n, "soft-bed undercut depth"),
        ("undercut_roof_m", "m", n, "rock continuing above a cut cell"),
        ("undercut_above_m", "m", n, "lowest undercut above the table"),
        ("bed_period_m", "m", p, "layer table period"),
        ("soft_bed_share", "fraction", f, "soft share of each layer period"),
        ("bed_warp_m", "m", n, "bed dip and wander amplitude"),
        ("bed_wavelength_m", "m", p, "bed wander wavelength"),
        ("channel_width_m", "m", p, "spring channel bed width"),
        ("channel_depth_m", "m", n, "spring channel depth"),
        ("spring_inset_m", "m", n, "spring distance inside its top tread"),
        ("soil_m", "m", n, "soil over open floors"),
        ("soil_level_m", "m", n, "soil over level floors"),
        ("soil_level_reach_m", "m", p, "neighbourhood deciding level ground"),
        ("tidy_passes", "sweeps", Range::closed(0.0, 32.0), "bounded final cleanup"),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| Row::new(format!("world.landform.planned.stack.{key}"), unit, range, what).optional())
    .collect()
}
