//! Film queries in the original column scan order. M5 reads the ripple-snail's
//! frozen support/water/moisture/edibility facts, then scores live edible film.
//! Without a prepared field, the local scan borrows the current plant view.

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Site};

pub(super) struct RoamFilm<'a, 'v> {
    fv: &'a FloraView<'v>,
    field: Option<&'a crate::maps::water::WaterField>,
}

impl<'a, 'v> RoamFilm<'a, 'v> {
    pub(super) fn new(_view: &VoxelView<'_>, fv: &'a FloraView<'v>) -> Self {
        Self { fv, field: None }
    }

    pub(super) fn with_field(_view: &VoxelView<'_>, fv: &'a FloraView<'v>, field: Option<&'a crate::maps::water::WaterField>) -> Self {
        Self { fv, field }
    }

    #[cfg(test)]
    pub(super) fn faces(
        &self,
        view: &VoxelView<'_>,
        a: &crate::Animal,
        am: &crate::Amphibious,
        margin: f64,
    ) -> Vec<(f64, Site)> {
        self.candidates(view, a, am, margin, false).0
    }

    pub(super) fn candidates(
        &self,
        view: &VoxelView<'_>,
        a: &crate::Animal,
        am: &crate::Amphibious,
        margin: f64,
        banks: bool,
    ) -> (Vec<(f64, Site)>, Vec<(f64, Site)>) {
        let c = view.config;
        let v = c.voxel_m;
        let k = (am.roam_search_m / v).ceil() as i64;
        let hx = i64::from(a.site.x);
        let top = (a.site.y + k.max(0) as u32).min(c.height.saturating_sub(1));
        let ring = c.wrap_m();
        let mut film_faces = Vec::new();
        let mut near = Vec::new();
        for z in c.wrap().z_span(a.site.z, k as u32).iter() {
            let dz = c.wrap().dz(i64::from(a.site.z), i64::from(z));
            for dx in -k..=k {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let x = (hx + dx).rem_euclid(i64::from(c.width));
                let (ddx, ddz) = ring.delta(
                    (a.pose.x, a.pose.z),
                    ((x as f64 + 0.5) * v, (f64::from(z) + 0.5) * v),
                );
                let d = (ddx * ddx + ddz * ddz).sqrt();
                if !(d <= am.roam_search_m && d > 0.0) {
                    continue;
                }
                if let Some(field) = self.field {
                    let Some(s) = field.film_face(x as u32, z, top) else { continue };
                    let film = self.fv.edible_film_at(s);
                    if film > 0.0 { film_faces.push((film / d, s)); }
                    continue;
                }
                let Some(y) = view.highest_support_in(x, z, 0, top) else {
                    continue;
                };
                let s = Site { x: x as u32, y, z };
                // A swimmer needs every wet bank, even where there is no film. Ashore
                // only film can be a target, so reject empty stocks before terrain reads.
                let early_film = if banks {
                    0.0
                } else {
                    self.fv.edible_film_at(s)
                };
                if !banks && !(early_film > 0.0) {
                    continue;
                }
                if crate::body::water_within(view, x, y, z, margin)
                    || crate::body::ground_moisture(view, x, y, z) < am.step_moisture_min
                {
                    continue;
                }
                let film = if banks {
                    self.fv.edible_film_at(s)
                } else {
                    early_film
                };
                if film > 0.0 {
                    film_faces.push((film / d, s));
                }
                if banks {
                    near.push((d, s));
                }
            }
        }
        (film_faces, near)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
    use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, Ground};

    #[test]
    fn local_swimmer_scan_keeps_wet_banks_without_edible_film() {
        let world = crate::reflex_test_support::flat(Topology::Torus);
        let flora = crate::reflex_test_support::plants();
        let fauna = crate::reflex_test_support::snail(&world, 0, 0);
        let a = &fauna.animals()[0];
        let mut am = fauna
            .config
            .founder(Founder::RippleSnail)
            .amphibious
            .unwrap();
        am.step_moisture_min = 0.0;
        am.roam_search_m = 0.75;
        let (view, fv) = (world.view(), flora.view());
        let film = RoamFilm::new(&view, &fv);
        assert_eq!(film.candidates(&view, a, &am, 0.0, false), (vec![], vec![]));
        let swimmer = film.candidates(&view, a, &am, 0.0, true);
        assert!(swimmer.0.is_empty());
        assert!(
            !swimmer.1.is_empty(),
            "a swimmer still sees film-free banks"
        );
        assert_eq!(
            swimmer,
            super::super::controllers::roam_faces(&view, &fv, a, &am, 0.0, false)
        );
    }

    #[test]
    fn water_fields_film_facts_match_current_scores_and_keep_live_depletion() {
        let mut world = crate::reflex_test_support::flat(Topology::Torus);
        let mut flora = crate::reflex_test_support::plants();
        crate::reflex_test_support::seed_land_film(&mut world, &mut flora);
        let mut fauna = crate::reflex_test_support::snail(&world, 0, 0);
        let view = world.view();
        crate::maps::water::warm(&mut fauna, &view, &flora.view());
        let a = &fauna.animals()[0];
        let phys = fauna.config.founder(Founder::RippleSnail);
        let am = phys.amphibious.unwrap();
        let field = fauna.maps.water.0.as_deref();
        let fv = flora.view();
        let cached = RoamFilm::with_field(&view, &fv, field).faces(&view, a, &am, phys.water_margin_m);
        let old = RoamFilm::new(&view, &fv).faces(&view, a, &am, phys.water_margin_m);
        assert!(!old.is_empty());
        assert_eq!(cached, old, "seams, scan order and exact film/metre scores");
        let eaten = cached[0].1;
        flora.take_film(eaten, 1.0e9);
        let fv = flora.view();
        let cached = RoamFilm::with_field(&view, &fv, field).faces(&view, a, &am, phys.water_margin_m);
        assert!(!cached.iter().any(|(_,s)| *s == eaten), "a cached edible bit cannot restore eaten film");
    }

    #[test]
    #[ignore = "study: run by name with ROAM_CHECKPOINT"]
    fn saved_roam_walk_split() {
        use std::time::Instant;
        let dir = std::path::PathBuf::from(std::env::var_os("ROAM_CHECKPOINT").unwrap());
        let read = |name| std::fs::read(dir.join(name)).unwrap();
        let world = World::load(&read("world.bin")).unwrap();
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin"), &world).unwrap();
        let mut fauna = Fauna::load(&read("fauna.bin")).unwrap();
        let (view, fv) = (world.view(), flora.view());
        let mut queries = Vec::new();
        let mut scan = std::time::Duration::ZERO;
        for (i, a) in fauna.animals().iter().enumerate() {
            let Some(f) = a.founder else { continue };
            let phys = fauna.config.founder(f);
            let Some(am) = phys.amphibious.filter(|am| am.on_land && am.roam_search_m > 0.0) else { continue };
            if a.mobility.thirsty || a.mobility.retract_ticks > 0 || a.eating
                || a.mobility.mode != crate::MobilityMode::Ground || a.attached.is_some()
                || a.state == crate::State::Asleep { continue }
            let at = Instant::now();
            let (mut food, mut banks) = RoamFilm::new(&view, &fv).candidates(&view, a, &am, phys.water_margin_m, !a.mobility.ashore);
            scan += at.elapsed();
            food.sort_by(|p, q| q.0.total_cmp(&p.0));
            banks.sort_by(|p, q| p.0.total_cmp(&q.0));
            queries.push((i, f, am.roam_search_m, a.mobility.ashore,
                food.into_iter().map(|(_, s)| s).collect::<Vec<_>>(),
                banks.into_iter().map(|(_, s)| s).collect::<Vec<_>>()));
        }
        for &(_, f, ..) in &queries { fauna.routes(&view, f); }
        let at = Instant::now();
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::set_fine(true);
        #[cfg(feature = "profile")]
        let mut profile = crate::act_profile::Window::default();
        let mut took = 0;
        for (i, _f, reach, ashore, food, banks) in &queries {
            #[cfg(feature = "profile")]
            let _scope = crate::act_profile::Context::enter(Some(*_f));
            let mut go = fauna.lane(|f| super::super::controllers::walk_to_face(f, *i, &view, &fv, food, *reach, 0.0));
            if go.is_none() && !ashore {
                go = fauna.lane(|f| super::super::controllers::walk_to_face(f, *i, &view, &fv, banks, *reach, 0.0));
            }
            took += usize::from(go.is_some());
        }
        let walk = at.elapsed();
        #[cfg(feature = "profile")]
        profile.report(0, 1);
        eprintln!("roam-split eligible={} took={} scan_ms={:.6} route_walk_ms={:.6} route_share={:.6}",
            queries.len(), took, scan.as_secs_f64()*1000.0, walk.as_secs_f64()*1000.0,
            walk.as_secs_f64() / (walk + scan).as_secs_f64());
        assert!(!queries.is_empty(), "save must exercise roam");
    }

    #[test]
    #[ignore = "study: run by name with ROAM_CHECKPOINT"]
    fn saved_roam_scan_cost() {
        use std::{hint::black_box, time::Instant};
        let dir = std::path::PathBuf::from(std::env::var_os("ROAM_CHECKPOINT").unwrap());
        let read = |name| std::fs::read(dir.join(name)).unwrap();
        let world = World::load(&read("world.bin")).unwrap();
        let flora =
            cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin"), &world).unwrap();
        let fauna = Fauna::load(&read("fauna.bin")).unwrap();
        let view = world.view();
        let fv = flora.view();
        let roamers: Vec<_> = fauna
            .animals()
            .iter()
            .filter_map(|a| {
                let phys = fauna.config.founder(a.founder?);
                let am = phys
                    .amphibious
                    .filter(|am| am.on_land && am.roam_search_m > 0.0)?;
                (!a.mobility.thirsty
                    && a.mobility.retract_ticks == 0
                    && a.mobility.mode == crate::MobilityMode::Ground
                    && a.attached.is_none()
                    && a.state != crate::State::Asleep)
                    .then_some((a, am, phys.water_margin_m))
            })
            .collect();
        let due: Vec<_> = roamers
            .iter()
            .copied()
            .filter(|(a, _, _)| a.age_ticks % a.founder.unwrap().manifest().cadence_ticks() == 0)
            .collect();
        // Feeding decisions usually stop at the reflex's eating guard. Measure the
        // due, nonfeeding bodies separately without inventing controller actions.
        let searchers: Vec<_> = due.iter().copied().filter(|(a, _, _)| !a.eating).collect();
        // Reconstruct only the former build, so this study can attribute its cost
        // after production has dropped it. This is never used by a simulation.
        let global = || {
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
            rows
        };
        let start = Instant::now();
        let rows = global();
        let build = start.elapsed();
        let entries: usize = rows.iter().map(Vec::len).sum();
        // Flora's site lookup is a persistent lazy cache: prime it outside both timings.
        for &(a, am, margin) in &searchers {
            let scan = super::super::controllers::roam_faces(&view, &fv, a, &am, margin, true);
            let local =
                RoamFilm::new(&view, &fv).candidates(&view, a, &am, margin, !a.mobility.ashore);
            assert_eq!(local.0, scan.0);
            if !a.mobility.ashore {
                assert_eq!(local.1, scan.1);
            }
        }
        let start = Instant::now();
        for &(a, am, margin) in &searchers {
            black_box(super::super::controllers::roam_faces(
                &view, &fv, a, &am, margin, true,
            ));
        }
        let scan = start.elapsed();
        let start = Instant::now();
        for &(a, am, margin) in &searchers {
            black_box(RoamFilm::new(&view, &fv).candidates(
                &view,
                a,
                &am,
                margin,
                !a.mobility.ashore,
            ));
        }
        let local = start.elapsed();
        let columns: usize = searchers
            .iter()
            .map(|(a, am, _)| {
                let k = (am.roam_search_m / view.config.voxel_m).ceil() as u32;
                view.config.wrap().z_span(a.site.z, k).iter().count() * (2 * k + 1) as usize - 1
            })
            .sum();
        let feeding = due.iter().filter(|(a, _, _)| a.eating).count();
        eprintln!("roam cost ground={} edible={} rows={} roster={} eligible={} due={} feeding_latched={} nonfeeding={} columns={} build_ms={:.3} scan_ms={:.3} local_ms={:.3}",
            fv.ground.len(), entries, rows.len(), fauna.animals().len(), roamers.len(), due.len(), feeding, searchers.len(), columns,
            build.as_secs_f64()*1000.0, scan.as_secs_f64()*1000.0, local.as_secs_f64()*1000.0);
    }

    #[test]
    fn local_roam_equals_scan_at_seams_radius_edges_and_after_changes() {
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
                        let banks = films.candidates(&view, &a, &am, phys.water_margin_m, true);
                        assert_eq!(
                            banks,
                            super::super::controllers::roam_faces(
                                &view,
                                &fv,
                                &a,
                                &am,
                                phys.water_margin_m,
                                false
                            )
                        );
                        assert!(films
                            .candidates(&view, &a, &am, phys.water_margin_m, false)
                            .1
                            .is_empty());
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
