//! Ground area supporting transpiration. The crown sets the footprint and the existing
//! specific leaf area sets how much of it green foliage can cover. Root geometry only
//! determines where the resulting volume can be withdrawn.
use crate::{Flora, SpeciesConfig, Stand};
use cubarium_voxel::Config;

impl Flora {
    /// Effective square metres in stand order, then in flat field-stock order.
    /// Include neighbours in other scheduling slices when sharing a column.
    pub fn transpiring_ground_m2(&self, grid: &Config) -> (Vec<f64>, Vec<f64>) {
        let wrap = grid.wrap();
        let face = grid.cell_area();
        let mut totals = vec![0.0; wrap.columns()];
        let mut columns = Vec::new();
        let mut plants = Vec::with_capacity(self.stands.len());
        let column = |x: u32, z: u32| z as usize * grid.width as usize + x as usize;

        for stand in &self.stands {
            let sc = self.config.species(stand.species);
            let leaf = green_leaf_area(sc, stand.foliage, stand.cured);
            let start = columns.len();
            if leaf > 0.0 {
                let site = stand.site;
                let radius = crown_radius(sc, stand, grid.voxel_m);
                if radius < 1.0 {
                    columns.push(column(site.x, site.z));
                } else {
                    let span = radius.floor() as u32;
                    for z in wrap.z_span(site.z, span).iter() {
                        let dz = wrap.dz(site.z.into(), z.into()) as f64;
                        for x in wrap.x_span(site.x, span).iter() {
                            let dx = wrap.dx(site.x.into(), x.into()) as f64;
                            if dx * dx + dz * dz <= radius * radius {
                                columns.push(column(x, z));
                            }
                        }
                    }
                }
            }
            let count = columns.len() - start;
            let area = (leaf / count.max(1) as f64).min(face);
            for &col in &columns[start..] {
                totals[col] += area;
            }
            plants.push((columns.len(), area));
        }

        for cell in self.field.cells() {
            let col = column(cell.site.x, cell.site.z);
            for stock in &cell.stocks {
                let leaf = green_leaf_area(self.config.species(stock.species), stock.foliage, stock.cured);
                let area = leaf.min(stock.cover * f64::from(cell.faces) * face);
                totals[col] += area;
                columns.push(col);
                plants.push((columns.len(), area));
            }
        }

        // Each column pays for at most one face of ground. Below closure it pays
        // only for covered area; above closure it is split in proportion to cover.
        let mut start = 0;
        let mut areas: Vec<f64> = plants.into_iter().map(|(end, area)| {
            let share = columns[start..end].iter()
                .map(|&col| area * (face / totals[col].max(face)))
                .sum();
            start = end;
            share
        }).collect();
        let field = areas.split_off(self.stands.len());
        (areas, field)
    }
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
