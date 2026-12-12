//! Ground area supporting transpiration. The crown sets the footprint and the existing
//! specific leaf area sets how much of it green foliage can cover. Root geometry only
//! determines where the resulting volume can be withdrawn.
use crate::spread::{Active, SliceMap};
use crate::{Flora, Site, Species, SpeciesConfig, Stand, Trophic};
use cubarium_voxel::{Config, Wrap};
use rustc_hash::FxHashMap;
use std::ops::Range;

impl Flora {
    /// Effective square metres in stand order, then in flat field-stock order (the field's
    /// cells in site order, [`crate::GroundCover::sorted`]).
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
        for cell in self.field.sorted() {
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

    /// Stand areas in the order of the step's stand list, followed by the area of every stock
    /// of the step's field cells ([`crate::GroundCover`]'s members of `act`, GC-SLICE) in flat
    /// order: the slice's own, each read against its column's whole competition.
    pub(crate) fn step_ground_m2(&self, grid: &Config, act: &Active, mine: &[u32]) -> (Vec<f64>, Vec<f64>) {
        self.step_ground_m2_with(grid, act, mine, 1)
    }

    /// [`Flora::step_ground_m2`] over `threads` (PAR-START): the slice's crowns and each
    /// requested column's field cover read in contiguous runs on the compute pool and
    /// joined in order; every column's total takes the same additions in the same order.
    pub(crate) fn step_ground_m2_with(&self, grid: &Config, act: &Active, mine: &[u32], threads: usize) -> (Vec<f64>, Vec<f64>) {
        if act.is_all() {
            return self.transpiring_ground_m2(grid);
        }
        let wrap = grid.wrap();
        let face = grid.cell_area();
        let parts = crate::step::for_chunks(mine.len(), threads, &mut Vec::new(), || (), |r, _| {
            let mut columns = Vec::with_capacity(r.len());
            let mut plants = Vec::with_capacity(r.len());
            for &i in &mine[r] {
                let stand = &self.stands[i as usize];
                let area = slice_cover(self.config.species(stand.species), stand, grid.voxel_m, face, wrap, &mut columns);
                plants.push((columns.len(), area));
            }
            (columns, plants)
        });
        let mut columns = Vec::with_capacity(mine.len());
        let mut plants = Vec::with_capacity(mine.len());
        for (part, ends) in parts {
            let base = columns.len();
            plants.extend(ends.into_iter().map(|(end, area)| (base + end, area)));
            columns.extend(part);
        }
        let mut totals = ColumnTotals::default();
        for range in &columns {
            totals.mark(range.clone());
        }
        let field_mine = self.field.members(act);
        for &slot in &field_mine {
            let cell = &self.field.cells()[slot as usize];
            let col = column(wrap, cell.site.x, cell.site.z);
            totals.mark(col..col + 1);
        }
        let candidates = self.area_neighbours(grid, wrap, &totals);
        // The other slices' neighbours' crowns, read in runs on the compute pool (PAR-START).
        let others = crate::step::for_chunks(candidates.len(), threads, &mut Vec::new(), || (), |r, _| {
            let (mut runs, mut ends) = (Vec::new(), Vec::new());
            for &i in &candidates[r] {
                if mine.binary_search(&i).is_err() {
                    let stand = &self.stands[i as usize];
                    let area = slice_cover(self.config.species(stand.species), stand, grid.voxel_m, face, wrap, &mut runs);
                    ends.push((runs.len(), area));
                }
            }
            (runs, ends)
        });
        let mut others = others.iter().flat_map(|(runs, ends)| {
            ends.iter().scan(0, move |start, &(end, area)| {
                let r = &runs[*start..end];
                *start = end;
                Some((r, area))
            })
        });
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
                totals.add(&columns[start..end], area);
                active += 1;
            } else {
                let (runs, area) = others.next().expect("a crown read per other neighbour");
                totals.add(runs, area);
            }
        }
        // A crown can reach another slice's field even when field_mine is empty.
        // Add field cover bottom-up after the stands, as in the whole-world pass.
        if !self.field.is_empty() {
            let wanted: Vec<usize> = totals.wanted().collect();
            let field_totals = crate::step::for_chunks(wanted.len(), threads, &mut Vec::new(), || (), |r, _| {
                wanted[r]
                    .iter()
                    .map(|&col| {
                        let (x, z) = ((col % wrap.width as usize) as u32, (col / wrap.width as usize) as u32);
                        let mut total = totals.at(col);
                        for cell in self.field.column_cells(x, z) {
                            for stock in &cell.stocks {
                                total += stock_cover(self, cell, stock, face) / f64::from(cell.faces.max(1));
                            }
                        }
                        total
                    })
                    .collect::<Vec<f64>>()
            });
            for (&col, total) in wanted.iter().zip(field_totals.into_iter().flatten()) {
                *totals.at_mut(col) = total;
            }
        }
        let mut stocks = Vec::new();
        for &slot in &field_mine {
            let cell = &self.field.cells()[slot as usize];
            let col = column(wrap, cell.site.x, cell.site.z);
            for stock in &cell.stocks {
                stocks.push((col, stock_cover(self, cell, stock, face)));
            }
        }

        let share = |total: f64, area: f64| area * (face / total.max(face));
        let mut start = 0;
        let areas = plants.into_iter().map(|(end, area)| {
            let covered = columns[start..end].iter().flat_map(|range| totals.values(range.clone()))
                .map(|total| share(total, area)).sum();
            start = end;
            covered
        }).collect();
        let field = stocks.into_iter().map(|(col, area)| share(totals.at(col), area)).collect();
        (areas, field)
    }

    fn area_neighbours(&self, grid: &Config, wrap: Wrap, totals: &ColumnTotals) -> Vec<u32> {
        // Reach boxes cover all the profile's layers, regardless of which ones still have
        // foliage. A mycelium bite can change the profile between crown refreshes. A fungus
        // with a possible multi-column crown therefore needs the geometry-independent search.
        let indexed = self.config.voxel_m == grid.voxel_m
            && self.crowns.wrap() == Some(wrap)
            && self.crowns.indexed == Some(self.stands.len())
            && !Species::ALL.iter().any(|&sp| {
                let sc = self.config.species(sp);
                sc.trophic == Trophic::Saprotroph && radius_bound(sc, grid.voxel_m) > 0
            });
        if indexed {
            // The requested columns' slots, each once, ascending: a dense bitset over the
            // slots read out in order (PAR-START; it was a hash map of words and a sort).
            let mut seen = vec![0u64; self.crowns.reach.slot_space().div_ceil(64)];
            for col in totals.wanted() {
                for &slot in self.crowns.reach.column_slots(col) {
                    seen[slot as usize / 64] |= 1 << (slot % 64);
                }
            }
            let mut slots = Vec::new();
            for (word, &bits) in seen.iter().enumerate() {
                let mut bits = bits;
                while bits != 0 {
                    slots.push((word * 64) as u32 + bits.trailing_zeros());
                    bits &= bits - 1;
                }
            }
            let mut candidates: Vec<_> = self.crowns.reach.dense_ranks(&slots).collect();
            candidates.sort_unstable();
            return candidates;
        }
        self.area_neighbours_by_site(grid, wrap, totals)
    }

    /// Walk the union of the requested columns' radius-wide boxes in site order.
    /// This also works after a worldless decode, or with another grid's voxel size.
    fn area_neighbours_by_site(&self, grid: &Config, wrap: Wrap, totals: &ColumnTotals) -> Vec<u32> {
        let reach = Species::ALL.iter().map(|&sp| radius_bound(self.config.species(sp), grid.voxel_m))
            .max().unwrap_or(0).min(wrap.width.max(wrap.depth));
        let mut rows: FxHashMap<u32, Vec<Range<u32>>> = FxHashMap::default();
        for col in totals.wanted() {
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
        let map = SliceMap::new(self.schedule.slices, self.schedule.tile, wrap);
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

// Allocate only pages containing requested columns. The mask drives the reach query.
// Totals for the other slots in those pages can be added along with their neighbours.
const PAGE: usize = u64::BITS as usize;

struct ColumnPage {
    wanted: u64,
    totals: [f64; PAGE],
}

#[derive(Default)]
struct ColumnTotals {
    index: FxHashMap<usize, usize>,
    pages: Vec<ColumnPage>,
}

fn page_parts(range: Range<usize>) -> impl Iterator<Item = (usize, Range<usize>)> {
    (range.start / PAGE..range.end.div_ceil(PAGE)).map(move |page| {
        let base = page * PAGE;
        (page, range.start.saturating_sub(base)..(range.end - base).min(PAGE))
    })
}

impl ColumnTotals {
    fn mark(&mut self, range: Range<usize>) {
        for (page, offsets) in page_parts(range) {
            let i = *self.index.entry(page).or_insert_with(|| {
                let i = self.pages.len();
                self.pages.push(ColumnPage { wanted: 0, totals: [0.0; PAGE] });
                i
            });
            self.pages[i].wanted |= (u64::MAX >> (PAGE - offsets.len())) << offsets.start;
        }
    }

    fn wanted(&self) -> impl Iterator<Item = usize> {
        let mut pages: Vec<_> = self.index.iter().map(|(&page, &i)| (page, self.pages[i].wanted)).collect();
        pages.sort_unstable_by_key(|&(page, _)| page);
        pages.into_iter().flat_map(|(page, mut bits)| {
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let col = page * PAGE + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some(col)
            })
        })
    }

    fn add(&mut self, ranges: &[Range<usize>], area: f64) {
        for range in ranges {
            for (page, offsets) in page_parts(range.clone()) {
                if let Some(&i) = self.index.get(&page) {
                    for total in &mut self.pages[i].totals[offsets] {
                        *total += area;
                    }
                }
            }
        }
    }

    fn values(&self, range: Range<usize>) -> impl Iterator<Item = f64> + '_ {
        page_parts(range).flat_map(|(page, offsets)| &self.pages[self.index[&page]].totals[offsets]).copied()
    }

    fn at(&self, col: usize) -> f64 {
        self.pages[self.index[&(col / PAGE)]].totals[col % PAGE]
    }

    fn at_mut(&mut self, col: usize) -> &mut f64 {
        &mut self.pages[self.index[&(col / PAGE)]].totals[col % PAGE]
    }
}

fn column(wrap: Wrap, x: u32, z: u32) -> usize {
    z as usize * wrap.width as usize + x as usize
}

fn stand_cover(
    sc: &SpeciesConfig,
    stand: &Stand,
    voxel_m: f64,
    face: f64,
    wrap: Wrap,
    columns: &mut Vec<usize>,
) -> f64 {
    let leaf = green_leaf_area(sc, stand.foliage, stand.cured);
    let start = columns.len();
    if leaf > 0.0 {
        let site = stand.site;
        let radius = crown_radius(sc, stand, voxel_m);
        if radius < 1.0 {
            columns.push(column(wrap, site.x, site.z));
        } else {
            disc_columns(wrap, site, radius, columns);
        }
    }
    let count = columns.len() - start;
    (leaf / count.max(1) as f64).min(face)
}

fn disc_columns(wrap: Wrap, site: Site, radius: f64, columns: &mut Vec<usize>) {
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

fn slice_cover(
    sc: &SpeciesConfig,
    stand: &Stand,
    voxel_m: f64,
    face: f64,
    wrap: Wrap,
    runs: &mut Vec<Range<usize>>,
) -> f64 {
    let leaf = green_leaf_area(sc, stand.foliage, stand.cured);
    let start = runs.len();
    if leaf > 0.0 {
        let radius = crown_radius(sc, stand, voxel_m);
        if radius < 1.0 {
            let col = column(wrap, stand.site.x, stand.site.z);
            runs.push(col..col + 1);
        } else {
            disc_rows(wrap, stand.site, radius, |r| runs.push(r));
        }
    }
    let count: usize = runs[start..].iter().map(|r| r.len()).sum();
    (leaf / count.max(1) as f64).min(face)
}

/// Emit the accepted part of each row in the same order as the full disc walk.
fn disc_rows(wrap: Wrap, site: Site, radius: f64, mut emit: impl FnMut(Range<usize>)) {
    let span = radius.floor() as u32;
    let max_dx = span.min(wrap.width / 2);
    let radius_sq = radius * radius;
    let whole_x = wrap.x_span(site.x, span).len == wrap.width;
    for z in wrap.z_span(site.z, span).iter() {
        let dz = wrap.dz(site.z.into(), z.into()) as f64;
        let dz_sq = dz * dz;
        // Use the square root to find the boundary cheaply, then apply the original
        // rounded comparison to both sides. The predicate is monotone in |dx|.
        let contains = |dx: u32| f64::from(dx) * f64::from(dx) + dz_sq <= radius_sq;
        let mut reach = ((radius_sq - dz_sq).sqrt() as u32).min(max_dx);
        while reach > 0 && !contains(reach) {
            reach -= 1;
        }
        while reach < max_dx && contains(reach + 1) {
            reach += 1;
        }
        if !contains(reach) {
            continue;
        }
        let mut runs = wrap.x_span(site.x, reach).runs();
        // A full x span starts at zero, so a clipped row that crosses the seam
        // visits its low run first. Otherwise it keeps the original span's order.
        if whole_x {
            runs.swap(0, 1);
        }
        let row = column(wrap, 0, z);
        for r in runs.into_iter().filter(|r| !r.is_empty()) {
            emit(row + r.start as usize..row + r.end as usize);
        }
    }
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

    #[test]
    fn disc_rows_match_the_ordered_column_walk() {
        let mut walked = Vec::new();
        let mut rows = Vec::new();
        for wrap in [Wrap::ring(8, 7), Wrap::torus(7, 8)] {
            for x in 0..wrap.width {
                for z in 0..wrap.depth {
                    let site = Site { x, y: 0, z };
                    for radius in [1.0, 2.0f64.sqrt().next_down(), 2.0f64.sqrt(), 2.25, 4.0, 5.5, f64::INFINITY] {
                        walked.clear();
                        rows.clear();
                        disc_columns(wrap, site, radius, &mut walked);
                        disc_rows(wrap, site, radius, |r| rows.extend(r));
                        assert_eq!(rows, walked, "{wrap:?}, {site:?}, radius={radius}");
                    }
                }
            }
        }
    }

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
            sc.wood_max = 1.0;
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
            sc.wood_max = 1.0;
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
    fn a_tree_shares_ground_with_turf_only_in_the_next_slice() {
        let w = wet_plot(2);
        let grid = w.config();
        let act = Active::slice(SliceMap::new(2, 0, grid.wrap()), 0);
        let mut cfg = FloraConfig {
            groundcover_field: true, groundcover_founder_cover: 0.25,
            ..FloraConfig::for_voxel_size(grid.voxel_m)
        };
        cfg.bloomcrown.crown_radius_m = [3.0; 2];
        for sc in [&mut cfg.bloomcrown, &mut cfg.springturf] {
            sc.transpiration_m_per_s = 0.01;
            sc.specific_leaf_area_m2_per_kg = 10.0;
            sc.foliage_kg_per_unit = 1.0;
            sc.alpha = 1.0;
            sc.wood_max = 1.0;
        }
        let mut f = Flora::new(cfg);
        assert!(f.apply(&w, Command::Seed { x: 0, z: 0, species: Species::Bloomcrown, wood: 1.0 }));
        let mine = act.stands(&f.stands);
        let (alone, _) = f.step_ground_m2(grid, &act, &mine);
        assert_eq!(alone, vec![4.0 * grid.cell_area()]);

        assert!(f.apply(&w, Command::Seed { x: 1, z: 0, species: Species::Springturf, wood: 1.0 }));
        assert!(f.field.members(&act).is_empty());
        let (shared, stocks) = f.step_ground_m2(grid, &act, &mine);
        assert!(stocks.is_empty());
        // Three full faces and four fifths of the face shared with quarter-cover turf.
        assert!((shared[0] - (3.0 + 4.0 / 5.0) * grid.cell_area()).abs() < 1e-14);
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
