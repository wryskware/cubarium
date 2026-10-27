//! Stage-local edible film index. It indexes the frozen plant view's stocks: a new
//! decision stage gets a new index, so growth, grazing and terrain edits cannot leave
//! old candidates behind. Only terrain checks on sites that can supply film remain.

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Site};

pub(super) struct RoamFilm {
    rows: Vec<Vec<(Site, f64)>>,
}

impl RoamFilm {
    pub(super) fn new(view: &VoxelView<'_>, fv: &FloraView<'_>) -> Self {
        let mut rows = vec![Vec::new(); view.config.depth as usize];
        for g in fv.ground {
            let film = fv.edible_film(g);
            if film > 0.0 && g.site.z < view.config.depth && g.site.x < view.config.width {
                rows[g.site.z as usize].push((g.site, film));
            }
        }
        for row in &mut rows {
            row.sort_unstable_by_key(|(s, _)| (s.x, s.y));
        }
        Self { rows }
    }

    pub(super) fn faces(
        &self,
        view: &VoxelView<'_>,
        a: &crate::Animal,
        am: &crate::Amphibious,
        margin: f64,
    ) -> Vec<(f64, Site)> {
        let c = view.config;
        let v = c.voxel_m;
        let k = (am.roam_search_m / v).ceil() as i64;
        let hx = i64::from(a.site.x);
        let top = (a.site.y + k.max(0) as u32).min(c.height.saturating_sub(1));
        let ring = c.wrap_m();
        let mut out = Vec::new();
        for z in c.wrap().z_span(a.site.z, k as u32).iter() {
            let dz = c.wrap().dz(i64::from(a.site.z), i64::from(z));
            let row = &self.rows[z as usize];
            let mut found = Vec::new();
            // Walk the unwrapped x interval in ring-sized pieces, retaining the old
            // scan's repeated copies when the radius is wider than the world.
            let mut dx = -k;
            while dx <= k {
                let x = (hx + dx).rem_euclid(i64::from(c.width));
                let len = (i64::from(c.width) - x).min(k - dx + 1);
                let start = row.partition_point(|(s, _)| i64::from(s.x) < x);
                let end = row.partition_point(|(s, _)| i64::from(s.x) < x + len);
                for &(s, film) in &row[start..end] {
                    let scan_dx = dx + i64::from(s.x) - x;
                    if scan_dx == 0 && dz == 0 {
                        continue;
                    }
                    let (ddx, ddz) = ring.delta(
                        (a.pose.x, a.pose.z),
                        ((f64::from(s.x) + 0.5) * v, (f64::from(z) + 0.5) * v),
                    );
                    let d = (ddx * ddx + ddz * ddz).sqrt();
                    if !(d <= am.roam_search_m && d > 0.0)
                        || view.highest_support_in(i64::from(s.x), z, 0, top) != Some(s.y)
                        || crate::body::water_within(view, i64::from(s.x), s.y, z, margin)
                        || crate::body::ground_moisture(view, i64::from(s.x), s.y, z)
                            < am.step_moisture_min
                    {
                        continue;
                    }
                    found.push((scan_dx, film / d, s));
                }
                dx += len;
            }
            found.sort_unstable_by_key(|p| p.0);
            out.extend(found.into_iter().map(|(_, score, s)| (score, s)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
    use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, Ground};

    #[test]
    fn indexed_roam_equals_scan_at_seams_radius_edges_and_after_changes() {
        for topology in [Topology::Ring, Topology::Torus] {
            let mut world = World::empty(Config {
                width: 19,
                height: 10,
                depth: 17,
                voxel_m: 0.25,
                topology,
                ..Config::default()
            });
            let pore = world.config().materials.pore_capacity(Material::Soil)
                * world.config().voxel_volume();
            for z in 0..17 {
                for x in 0..19 {
                    world.apply(Edit::SetMaterial {
                        x,
                        y: 1,
                        z,
                        material: Material::Soil,
                    });
                    world.apply(Edit::AddWater {
                        x,
                        y: 2,
                        z,
                        volume_m3: 0.6 * pore,
                    });
                    world.apply(Edit::SetMaterial {
                        x,
                        y: 2,
                        z,
                        material: Material::Soil,
                    });
                }
            }
            let mut fauna = Fauna::new(FaunaConfig::default());
            assert!(fauna.apply(
                &world,
                Command::IntroduceFounder {
                    x: 0,
                    z: 0,
                    founder: Founder::RippleSnail,
                    stores: StartingStores::FULL,
                    heading_rad: 0.0
                }
            ));
            let mut a = fauna.animals()[0];
            let phys = *fauna.config.founder(Founder::RippleSnail);
            let mut am = phys.amphibious.unwrap();
            am.step_moisture_min = 0.5;
            let flora = Flora::new(FloraConfig::default());
            let mut ground: Vec<_> = (0..19)
                .flat_map(|x| {
                    (0..17).map(move |z| {
                        let mut g = Ground::new(Site { x, y: 2, z }, 0.0);
                        g.film = if (x + z) % 3 == 0 { 1.0 } else { 0.0 };
                        g
                    })
                })
                .collect();
            let mut hits = 0;
            for change in 0..5 {
                match change {
                    1 => {
                        for g in &mut ground {
                            g.film = 1.0;
                        }
                    } // growth
                    2 => {
                        for g in &mut ground {
                            if g.site.x % 2 == 0 {
                                g.film = 0.0;
                            }
                        }
                    } // depletion
                    3 => {
                        world.apply(Edit::SetMaterial {
                            x: 18,
                            y: 3,
                            z: 16,
                            material: Material::Rock,
                        });
                    }
                    4 => {
                        world.apply(Edit::AddWater {
                            x: 1,
                            y: 3,
                            z: 0,
                            volume_m3: world.config().voxel_volume(),
                        });
                    }
                    _ => {}
                }
                let view = world.view();
                let fv = FloraView {
                    ground: &ground,
                    ..flora.view()
                };
                let films = RoamFilm::new(&view, &fv);
                for (x, z) in [(0, 0), (18, 16), (9, 8)] {
                    a.site = Site { x, y: 2, z };
                    a.pose.x = (f64::from(x) + 0.5) * 0.25;
                    a.pose.z = (f64::from(z) + 0.5) * 0.25;
                    for reach in [0.0, 0.25 - 1e-12, 0.25, 0.25 + 1e-12, 1.25, 5.0] {
                        am.roam_search_m = reach;
                        let indexed = films.faces(&view, &a, &am, phys.water_margin_m);
                        let old = super::super::controllers::roam_faces(
                            &view,
                            &fv,
                            &a,
                            &am,
                            phys.water_margin_m,
                            false,
                        )
                        .0;
                        assert_eq!(
                            indexed, old,
                            "{topology:?} change={change} ({x},{z}) reach={reach}"
                        );
                        hits += indexed.len();
                    }
                }
            }
            assert!(hits > 0, "fixture exercised film candidates");
        }
    }
}
