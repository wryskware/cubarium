//! Ground area supporting transpiration. The crown sets the footprint and the existing
//! specific leaf area sets how much of it green foliage can cover. Root geometry only
//! determines where the resulting volume can be withdrawn.
use crate::spread::{Active, SliceMap};
use crate::{Flora, Species, SpeciesConfig, Stand, Trophic};
use cubarium_voxel::{Config, Wrap};
use rustc_hash::FxHashMap;
use std::ops::Range;

impl Flora {
    /// Effective square metres in stand order, then in flat field-stock order.
    /// Include neighbours in other scheduling slices when sharing a column.
    pub fn transpiring_ground_m2(&self, grid: &Config) -> (Vec<f64>, Vec<f64>) {
        let wrap = grid.wrap();
        let face = grid.cell_area();
        let mut totals = vec![0.0; wrap.columns()];
        let mut columns = Vec::new();
        let mut plants = Vec::with_capacity(self.stands.len());
        for stand in &self.stands {
            let start = columns.len();
            let area = stand_cover(self.config.species(stand.species), stand, grid.voxel_m, face, wrap, &mut columns);
            for &col in &columns[start..] {
                totals[col] += area;
            }
            plants.push((columns.len(), area));
        }

        let mut stocks = Vec::new();
        for cell in self.field.cells() {
            let col = column(wrap, cell.site.x, cell.site.z);
            for stock in &cell.stocks {
                let area = stock_cover(self, cell, stock, face);
                // The stock is integrated over its cell, the column competition is per face.
                totals[col] += area / f64::from(cell.faces.max(1));
                stocks.push((col, area));
            }
        }

        // Each column pays for at most one face of ground. Below closure it pays
        // only for covered area; above closure it is split in proportion to cover.
        let share = |col: usize, area: f64| area * (face / totals[col].max(face));
        let mut start = 0;
        let areas = plants.into_iter().map(|(end, area)| {
            let covered = columns[start..end].iter().map(|&col| share(col, area)).sum();
            start = end;
            covered
        }).collect();
        let field = stocks.into_iter().map(|(col, area)| share(col, area)).collect();
        (areas, field)
    }
    /// Stand areas in the order of the step's stand list, followed by every field stock's
    /// area in flat order. The field's drink reads every stock on every slice.
    pub(crate) fn step_ground_m2(&self, grid: &Config, act: &Active, mine: &[u32]) -> (Vec<f64>, Vec<f64>) {
        if act.is_all() {
            return self.transpiring_ground_m2(grid);
        }
        let wrap = grid.wrap();
        let face = grid.cell_area();
        let mut columns = Vec::with_capacity(mine.len());
        let mut plants = Vec::with_capacity(mine.len());
        let mut totals = FxHashMap::with_capacity_and_hasher(mine.len(), Default::default());
        for &i in mine {
            let stand = &self.stands[i as usize];
            let start = columns.len();
            let area = stand_cover(self.config.species(stand.species), stand, grid.voxel_m, face, wrap, &mut columns);
            for &col in &columns[start..] {
                totals.insert(col, 0.0);
            }
            plants.push((columns.len(), area));
        }
        for cell in self.field.cells() {
            totals.insert(column(wrap, cell.site.x, cell.site.z), 0.0);
        }
        let candidates = self.area_neighbours(grid, wrap, &totals);
        let mut scratch = Vec::new();
        let mut active = 0;
        // Ascending stand indices, then field cells and stocks in their original order:
        // every requested column receives the same additions as the whole-world pass.
        for i in candidates {
            while mine.get(active).is_some_and(|&j| j < i) {
                active += 1;
            }
            if mine.get(active) == Some(&i) {
                let start = if active == 0 { 0 } else { plants[active - 1].0 };
                let (end, area) = plants[active];
                for col in &columns[start..end] {
                    *totals.get_mut(col).unwrap() += area;
                }
                active += 1;
            } else {
                let stand = &self.stands[i as usize];
                scratch.clear();
                let area = stand_cover(self.config.species(stand.species), stand, grid.voxel_m, face, wrap, &mut scratch);
                for col in &scratch {
                    if let Some(total) = totals.get_mut(col) {
                        *total += area;
                    }
                }
            }
        }
        let mut stocks = Vec::new();
        for cell in self.field.cells() {
            let col = column(wrap, cell.site.x, cell.site.z);
            let total = totals.get_mut(&col).unwrap();
            for stock in &cell.stocks {
                let area = stock_cover(self, cell, stock, face);
                *total += area / f64::from(cell.faces.max(1));
                stocks.push((col, area));
            }
        }

        let share = |col: usize, area: f64| area * (face / totals[&col].max(face));
        let mut start = 0;
        let areas = plants.into_iter().map(|(end, area)| {
            let covered = columns[start..end].iter().map(|&col| share(col, area)).sum();
            start = end;
            covered
        }).collect();
        let field = stocks.into_iter().map(|(col, area)| share(col, area)).collect();
        (areas, field)
    }

    fn area_neighbours(&self, grid: &Config, wrap: Wrap, totals: &FxHashMap<usize, f64>) -> Vec<u32> {
        // Reach boxes cover all the profile's layers, regardless of which ones still have
        // foliage. A mycelium bite can change the profile between crown refreshes. A fungus
        // with a possible multi-column crown therefore needs the geometry-independent search.
        let indexed = self.config.voxel_m == grid.voxel_m
            && self.crowns.wrap() == Some(wrap)
            && !Species::ALL.iter().any(|&sp| {
                let sc = self.config.species(sp);
                sc.trophic == Trophic::Saprotroph && radius_bound(sc, grid.voxel_m) > 0
            });
        if indexed {
            let mut candidates = Vec::with_capacity(totals.len());
            for &col in totals.keys() {
                let (x, z) = (col % wrap.width as usize, col / wrap.width as usize);
                let Some(near) = self.crowns.near_column(self.stands.len(), wrap.width, wrap.depth, x as i64, z as u32) else {
                    return self.area_neighbours_by_site(grid, wrap, totals);
                };
                candidates.extend(near);
            }
            candidates.sort_unstable();
            candidates.dedup();
            return candidates;
        }
        self.area_neighbours_by_site(grid, wrap, totals)
    }

    /// Walk the union of the requested columns' radius-wide boxes in site order.
    /// This also works after a worldless decode, or with another grid's voxel size.
    fn area_neighbours_by_site(&self, grid: &Config, wrap: Wrap, totals: &FxHashMap<usize, f64>) -> Vec<u32> {
        let reach = Species::ALL.iter().map(|&sp| radius_bound(self.config.species(sp), grid.voxel_m))
            .max().unwrap_or(0).min(wrap.width.max(wrap.depth));
        let mut rows: FxHashMap<u32, Vec<Range<u32>>> = FxHashMap::default();
        for &col in totals.keys() {
            let x = (col % wrap.width as usize) as u32;
            let z = (col / wrap.width as usize) as u32;
            let zs = wrap.z_span(z, reach).runs();
            for x in wrap.x_span(x, reach).iter() {
                rows.entry(x).or_default().extend(zs.iter().filter(|r| !r.is_empty()).cloned());
            }
        }
        let mut rows: Vec<_> = rows.into_iter().collect();
        rows.sort_unstable_by_key(|&(x, _)| x);
        let mut candidates = Vec::new();
        for (x, mut zs) in rows {
            zs.sort_unstable_by_key(|r| r.start);
            let mut merged: Vec<Range<u32>> = Vec::new();
            for r in zs {
                match merged.last_mut() {
                    Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                    _ => merged.push(r),
                }
            }
            let mut start = self.stands.partition_point(|s| s.site.x < x);
            let mut slab = &self.stands[start..self.stands.partition_point(|s| s.site.x <= x)];
            // z is ordered within a single support height in the stand list.
            while let Some(first) = slab.first() {
                let len = slab.partition_point(|s| s.site.y == first.site.y);
                let level = &slab[..len];
                for r in &merged {
                    let a = level.partition_point(|s| s.site.z < r.start);
                    let b = level.partition_point(|s| s.site.z < r.end);
                    candidates.extend((start + a..start + b).map(|i| i as u32));
                }
                slab = &slab[len..];
                start += len;
            }
        }
        candidates
    }

    /// Time the area pass used by prep, with the configured slices of the current state.
    #[doc(hidden)]
    pub fn time_transpiring_ground_slices(&self, grid: &Config) -> Vec<std::time::Duration> {
        let wrap = grid.wrap();
        let map = SliceMap::new(self.config.spread_slices(), self.config.plant_slice_tile, wrap);
        let index = crate::columns::StandColumns::build(&self.stands, grid.width, grid.depth);
        (0..map.count()).map(|k| {
            let act = Active::slice(map.clone(), k);
            let mine = act.stands_indexed(&self.stands, index.as_ref(), 1);
            let t = std::time::Instant::now();
            std::hint::black_box(self.step_ground_m2(grid, &act, &mine));
            t.elapsed()
        }).collect()
    }
}

fn column(wrap: Wrap, x: u32, z: u32) -> usize {
    z as usize * wrap.width as usize + x as usize
}

fn stand_cover(sc: &SpeciesConfig, stand: &Stand, voxel_m: f64, face: f64, wrap: Wrap, columns: &mut Vec<usize>) -> f64 {
    let leaf = green_leaf_area(sc, stand.foliage, stand.cured);
    let start = columns.len();
    if leaf > 0.0 {
        let site = stand.site;
        let radius = crown_radius(sc, stand, voxel_m);
        if radius < 1.0 {
            columns.push(column(wrap, site.x, site.z));
        } else {
            let span = radius.floor() as u32;
            for z in wrap.z_span(site.z, span).iter() {
                let dz = wrap.dz(site.z.into(), z.into()) as f64;
                for x in wrap.x_span(site.x, span).iter() {
                    let dx = wrap.dx(site.x.into(), x.into()) as f64;
                    if dx * dx + dz * dz <= radius * radius {
                        columns.push(column(wrap, x, z));
                    }
                }
            }
        }
    }
    let count = columns.len() - start;
    (leaf / count.max(1) as f64).min(face)
}

fn stock_cover(flora: &Flora, cell: &crate::groundcover::FieldCell, stock: &crate::groundcover::CoverStock, face: f64) -> f64 {
    let leaf = green_leaf_area(flora.config.species(stock.species), stock.foliage, stock.cured);
    leaf.min(stock.cover * f64::from(cell.faces) * face)
}

/// Bound the radius over all stages and stocks. Each crown dimension interpolates over
/// a clamped fraction, so bound both endpoints using the same floating-point arithmetic.
fn radius_bound(sc: &SpeciesConfig, voxel_m: f64) -> u32 {
    if sc.ground_cover || sc.transpiration_m_per_s == 0.0 {
        return 0;
    }
    let [a, b] = sc.crown_radius_m;
    let mut metres = a.max(a + (b - a));
    if let Some((_, cap)) = sc.capped_seedling() {
        let from = cap.min(b);
        metres = metres.max(from).max(from + (b - from));
    }
    let layer = sc.profile.iter().flat_map(|p| p.foliage_layers())
        .map(|(_, l)| l.radius).fold(0.0, f64::max);
    (layer * (metres / voxel_m)).floor() as u32
}

fn green_leaf_area(sc: &SpeciesConfig, foliage: f64, cured: bool) -> f64 {
    if cured || sc.transpiration_m_per_s == 0.0 {
        return 0.0;
    }
    foliage * sc.foliage_kg_per_unit * sc.specific_leaf_area_m2_per_kg
}

/// A ground-cover stand occupies its support face, like a full-cover field stock.
/// Other stands spread their leaves over the widest live foliage disc.
fn crown_radius(sc: &SpeciesConfig, stand: &Stand, voxel_m: f64) -> f64 {
    if sc.ground_cover {
        return 0.0;
    }
    let widest = sc.profile_at(stand.wood).foliage_layers()
        .zip(stand.layer_stock.iter())
        .filter(|(_, stock)| **stock > 0.0)
        .map(|((_, layer), _)| layer.radius)
        .fold(0.0, f64::max);
    widest * sc.crown_radius(stand.wood, voxel_m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, FloraConfig, Species};
    use cubarium_voxel::{Command as WorldCommand, DT, Material, World};

    // One square metre, subdivided into 1 or 4 soil columns. Every bloomcrown
    // spans it; the soil and the air multipliers both equal one.
    fn wet_plot(n: u32) -> World {
        let mut world = World::empty(Config {
            width: n, depth: n, height: 6, voxel_m: 1.0 / f64::from(n),
            closed_water_budget: true,
            ..Config::default()
        });
        let soil = Material::Soil;
        let volume = world.config().materials.pore_capacity(soil)
            * world.config().materials.field_capacity(soil) * world.config().voxel_volume();
        for z in 0..n {
            for x in 0..i64::from(n) {
                world.apply(WorldCommand::AddWater { x, y: 1, z, volume_m3: volume });
                world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: soil });
            }
        }
        world
    }

    fn soil_water(world: &World) -> f64 {
        let v = world.view();
        v.material.iter().enumerate().filter(|(_, m)| **m == Material::Soil)
            .map(|(i, _)| v.pore(i) * v.config.materials.pore_capacity(Material::Soil)
                * v.config.voxel_volume()).sum()
    }

    #[test]
    fn a_square_metre_of_closed_canopy_drinks_one_depth_at_either_resolution() {
        for (n, stands) in [(1, 1), (2, 1), (2, 2)] {
            let mut w = wet_plot(n);
            let mut cfg = FloraConfig::default();
            let sc = &mut cfg.bloomcrown;
            sc.transpiration_m_per_s = 0.01;
            sc.crown_radius_m = [3.0; 2];
            sc.rooting_radius = 0;
            sc.alpha = 1.0;
            sc.foliage_kg_per_unit = 1.0;
            sc.specific_leaf_area_m2_per_kg = 10.0;
            let wood = sc.wood_max;
            let mut f = Flora::new(cfg);
            for x in 0..stands {
                assert!(f.apply(&w, Command::Seed { x, z: 0, species: Species::Bloomcrown, wood }));
            }
            let soil = soil_water(&w);
            let air = w.atmosphere_m3();
            f.step(&mut w);
            let expected = 0.01 * DT;
            assert!((soil - soil_water(&w) - expected).abs() < 1e-14);
            assert!((w.atmosphere_m3() - air - expected).abs() < 1e-14);
            for s in &f.stands {
                assert!((s.water_m3 - expected / stands as f64).abs() < 1e-14);
            }
        }
    }

    #[test]
    fn a_quarter_face_of_turf_shares_a_closed_column_with_a_tree() {
        let mut w = wet_plot(1);
        let mut cfg = FloraConfig {
            groundcover_field: true, groundcover_founder_cover: 0.25,
            ..FloraConfig::default()
        };
        for sc in [&mut cfg.springturf, &mut cfg.vaulttree] {
            sc.transpiration_m_per_s = 0.01;
            sc.specific_leaf_area_m2_per_kg = 10.0;
            sc.foliage_kg_per_unit = 1.0;
            sc.alpha = 1.0;
            sc.rooting_radius = 0;
            sc.wilt_water = 0.0;
            sc.full_water = 0.5;
        }
        let mut f = Flora::new(cfg);
        for species in [Species::Springturf, Species::Vaulttree] {
            let wood = f.config.species(species).wood_max;
            assert!(f.apply(&w, Command::Seed { x: 0, z: 0, species, wood }));
        }
        f.step(&mut w);
        let total = 0.01 * DT;
        assert!((f.field.cells[0].stocks[0].water_m3 - total / 5.0).abs() < 1e-14);
        assert!((f.stands[0].water_m3 - total * 4.0 / 5.0).abs() < 1e-14);
    }

    #[test]
    fn dormant_turf_in_either_representation_leaves_the_soil_untouched() {
        for field in [false, true] {
            let mut w = wet_plot(2);
            let cfg = FloraConfig { groundcover_field: field, ..FloraConfig::default() };
            let wood = cfg.springturf.wood_max;
            let mut f = Flora::new(cfg);
            assert!(f.apply(&w, Command::Seed { x: 0, z: 0, species: Species::Springturf, wood }));
            if field {
                f.field.cells[0].stocks[0].cured = true;
            } else {
                f.stands[0].cured = true;
            }
            let soil = soil_water(&w);
            f.step(&mut w);
            assert_eq!(soil_water(&w), soil);
            assert_eq!(w.view().ledger.transpiration_out, 0.0);
            assert_eq!(f.ledger.transpired_m3, 0.0);
        }
    }
}
