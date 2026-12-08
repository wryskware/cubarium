//! Independent references copied from main b0372eda, not the optimized fixtures.
use super::*;
use crate::FaunaConfig;
use crate::reflex_test_support::*;
use crate::step::reflex_scan::RoamFilm;
use cubarium_voxel::{Command as Edit, Material, Topology, World};
use cubarium_voxel_flora::Flora;

fn check_film(world: &World, flora: &Flora, a: &Animal, am: &crate::Amphibious) {
    let view = world.view();
    let fv = flora.view();
    let indexed = RoamFilm::new(&view, &fv);
    for radius in [V - 1e-12, V, V + 1e-12, 0.75, 7.0] {
        let am = crate::Amphibious {
            roam_search_m: radius,
            ..*am
        };
        let got = indexed.faces(&view, a, &am, 0.0);
        let expected = wide_faces(&view, &fv, a, &am, 0.0, false).0;
        assert_eq!(got, expected, "radius={radius}, site={:?}", a.site);
        let mut ranked = got;
        let mut wide_ranked = expected;
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        wide_ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        assert_eq!(ranked, wide_ranked, "score ties retain wide scan order");
    }
}

#[test]
fn independent_reflex_film_mutations_edges_seams_and_load() {
    for topology in [Topology::Ring, Topology::Torus] {
        let mut world = flat(topology);
        let mut flora = plants();
        let fauna = snail(&world, 0, 0);
        let a = fauna.animals()[0];
        let am = fauna
            .config
            .founder(Founder::RippleSnail)
            .amphibious
            .unwrap();
        check_film(&world, &flora, &a, &am); // Warm an empty stage before growth.
        seed_land_film(&mut world, &mut flora);
        check_film(&world, &flora, &a, &am);
        let edge = Site { x: 24, y: 2, z: 0 };
        let view = world.view();
        let fv = flora.view();
        let exact = crate::Amphibious {
            roam_search_m: V,
            ..am
        };
        let got = RoamFilm::new(&view, &fv).faces(&view, &a, &exact, 0.0);
        assert!(
            got.iter().any(|p| p.1 == edge),
            "inclusive x seam edge is exercised"
        );
        let z_edge = Site { x: 0, y: 2, z: 24 };
        assert_eq!(
            got.iter().any(|p| p.1 == z_edge),
            topology == Topology::Torus
        );
        assert!(flora.take_film(edge, 10.0).unwrap().organic > 0.0);
        assert_eq!(flora.view().edible_film_at(edge), 0.0);
        check_film(&world, &flora, &a, &am); // Actual grazing, with refuge left behind.
        let got = RoamFilm::new(&world.view(), &flora.view()).faces(&world.view(), &a, &exact, 0.0);
        assert!(
            !got.iter().any(|p| p.1 == edge),
            "eaten film is no target next stage"
        );
        seed_land_film(&mut world, &mut flora);
        check_film(&world, &flora, &a, &am);
        let before_growth = flora.view().film_at(edge);
        for _ in 0..cubarium_voxel_flora::TICK_HZ {
            flora.step(&mut world);
        }
        assert!(
            flora.view().film_at(edge) > before_growth,
            "one plant tick grows film"
        );
        check_film(&world, &flora, &a, &am);
        world.apply(Edit::SetMaterial {
            x: 24,
            y: 3,
            z: 0,
            material: Material::Rock,
        });
        check_film(&world, &flora, &a, &am); // Existing stock is now below the highest support.
        world.apply(Edit::AddWater {
            x: 1,
            y: 3,
            z: 0,
            volume_m3: world.config().voxel_volume(),
        });
        check_film(&world, &flora, &a, &am);
        let (w, f) = reload(&world, &flora);
        check_film(&w, &f, &a, &am);
        assert_eq!(
            RoamFilm::new(&w.view(), &f.view()).faces(&w.view(), &a, &am, 0.0),
            RoamFilm::new(&world.view(), &flora.view()).faces(&world.view(), &a, &am, 0.0),
        );
    }
}

#[test]
fn independent_reflex_roam_target_ties_and_bank_fallback() {
    let mut world = flat(Topology::Ring);
    let mut flora = plants();
    seed_land_film(&mut world, &mut flora);
    let mut fauna = snail(&world, 12, 12);
    let id = fauna.animals()[0].id;
    let sky = Sky {
        downpour: false,
        rain_m_per_s: 0.0,
        clock_on: false,
        daylight: 0.0,
        life_daylight: 0.0,
    };
    let first = Site { x: 12, y: 2, z: 11 };
    let film_target = Site { x: 14, y: 2, z: 12 };
    for case in 0..6 {
        if case == 1 {
            let sites: Vec<_> = flora.view().ground.iter().map(|g| g.site).collect();
            for s in sites {
                if s != film_target {
                    flora.take_film(s, 10.0);
                }
            }
        }
        if case == 2 {
            flora.take_film(film_target, 10.0);
        }
        fauna.body_mut(id).mobility.ashore = case == 3;
        if case == 4 {
            fauna.body_mut(id).mobility.thirsty = true;
        }
        if case == 5 {
            fauna.body_mut(id).mobility.thirsty = false;
            for y in 3..=6 {
                world.apply(Edit::SetMaterial {
                    x: 14,
                    y,
                    z: 12,
                    material: Material::Rock,
                });
            }
            seed_land_film(&mut world, &mut flora);
            let sites: Vec<_> = flora.view().ground.iter().map(|g| g.site).collect();
            for s in sites {
                if s != (Site { x: 14, y: 6, z: 12 }) {
                    flora.take_film(s, 10.0);
                }
            }
            // A previous failed walk has shunned the only film target. Nonempty
            // film candidates must still fall through when no walk accepts one.
            crate::own::Own::run_id(&mut fauna, id, |own| {
                own.shun_target(
                    id,
                    FaunaCore::walk_key_face(Site { x: 14, y: 6, z: 12 }),
                    10,
                );
            })
            .unwrap();
        }
        let view = world.view();
        let fv = flora.view();
        let mut old = crate::snapshot::decode(&crate::snapshot::encode(&fauna)).unwrap();
        if case == 5 {
            // Walk shuns are transient and are deliberately absent from saves.
            // Give the wide reference the same failed-walk record as the live reader.
            crate::own::Own::run_id(&mut old, id, |own| {
                own.shun_target(
                    id,
                    FaunaCore::walk_key_face(Site { x: 14, y: 6, z: 12 }),
                    10,
                );
            })
            .unwrap();
        }
        let expected = old.lane(|f| wide_roam(f, 0, &view, &fv, &sky, Actions::default()));
        let got = fauna.lane(|f| roam_reflex(f, 0, &view, &fv, &sky, Actions::default()));
        assert_eq!(got, expected, "case={case}");
        match case {
            0 | 2 | 5 => assert_eq!(got.unwrap().1, Some(FaunaCore::walk_key_face(first))),
            1 => assert_eq!(got.unwrap().1, Some(FaunaCore::walk_key_face(film_target))),
            _ => assert!(got.is_none()),
        }
    }
}

#[test]
fn independent_reflex_warm_reads_current_lures_and_serial_changes() {
    let world = flat(Topology::Torus);
    let flora = plants();
    let mut config = FaunaConfig::default();
    let senses = &mut config.founders[Founder::Bellwing.index()].senses;
    senses.light_m = 3.0;
    senses.loom_m = 1.0;
    senses.light_min = 0.0;
    senses.cyan_m = 3.0;
    senses.nir = true;
    config.light.learn = false;
    config.light.loom_tau_s = 0.0;
    config.light.lure_masks_loom = false;
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut fauna = Fauna::new(config);
    assert!(fauna.apply(
        &world,
        crate::Command::IntroduceAloft {
            pose: crate::Pose {
                x: 3.125,
                z: 3.125,
                y_m: 1.0,
                heading_rad: 0.0
            },
            founder: Founder::Bellwing,
            stores: crate::StartingStores::FULL,
        }
    ));
    assert!(fauna.apply(
        &world,
        crate::Command::IntroduceFounder {
            x: 14,
            z: 12,
            founder: Founder::Lanternjaw,
            heading_rad: 0.0,
            stores: crate::StartingStores::FULL,
        }
    ));
    let prey = fauna.animals()[0].id;
    let source = fauna.animals()[1].id;
    for (lure, moving, x) in [
        (0.0, false, 3.625),
        (1.0, true, 6.125),
        (0.0, true, 3.625),
        (0.5, false, 4.125),
    ] {
        fauna.lane(|f| f.tick += 1);
        fauna.body_mut(source).founder_state.lure = lure;
        {
            let mut body = fauna.body_mut(source);
            body.still_ticks = if moving { 0 } else { u64::MAX / 2 };
            body.pose.x = x;
            body.site.x = (x / V).floor() as u32;
            if moving && x == 3.625 {
                body.body *= 0.8;
            }
        }
        let rows = fauna.animals().to_vec();
        let view = world.view();
        let fv = flora.view();
        fauna.lane(|f| warm(f, &rows, &view, &fv, &[0]));
        let mut own = crate::own::Own::frozen(fauna.see(), 0);
        crate::light::refresh_light(&mut own, &view, &fv, 0.0);
        assert!(!own.bailed());
        let reading = own.percept(prey).unwrap().light;
        let expected = crate::light::reflex_independent_tests::wide_light(
            &fauna,
            fauna.see().percept(prey),
            &rows[0],
            &view,
            0.0,
        )
        .unwrap();
        assert_eq!(reading, expected);
        assert_eq!(
            reading.beacon,
            lure > 0.0 && !moving,
            "the new stage reads this tick's lure"
        );
        assert_eq!(
            reading.looming > 0.0,
            moving && x == 3.625,
            "the current snapshot follows body movement, stillness and geometry"
        );
        drop(own);
        // Same tick and roster length: serial decisions must bypass the frozen snapshot.
        fauna.body_mut(source).founder_state.lure = if lure > 0.0 { 0.0 } else { 1.0 };
        let expected = crate::light::reflex_independent_tests::wide_light(
            &fauna,
            fauna.see().percept(prey),
            &rows[0],
            &view,
            0.0,
        )
        .unwrap();
        let live = crate::own::Own::run_id(&mut fauna, prey, |own| {
            crate::light::refresh_light(own, &view, &fv, 0.0);
            own.percept(prey).unwrap().light
        })
        .unwrap();
        assert_eq!(live, expected);
    }
}

fn wide_faces(
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    a: &crate::Animal,
    am: &crate::body::Amphibious,
    water_margin_m: f64,
    reach_first: bool,
) -> (Vec<(f64, Site)>, Vec<(f64, Site)>) {
    let c = view.config;
    let v = c.voxel_m;
    let reach = am.roam_search_m;
    let k = (reach / v).ceil() as i64;
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    // A pond's bank stands above the bed it grazes: faces up to the search reach above
    // its own (a slope it walks up in strides; the step rule refuses what it cannot).
    let top = (a.site.y + k.max(0) as u32).min(c.height.saturating_sub(1));
    // (score, face): the most film per metre; (distance, face): the nearest wet faces.
    let mut film_faces: Vec<(f64, Site)> = Vec::new();
    let mut near: Vec<(f64, Site)> = Vec::new();
    let within = |x: i64, z: u32| {
        let (tx, tz) = ((x as f64 + 0.5) * v, (f64::from(z) + 0.5) * v);
        let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
        let d = (ddx * ddx + ddz * ddz).sqrt();
        (d <= reach && d > 0.0).then_some(d)
    };
    for canonical_z in c.wrap().z_span(hz as u32, k as u32).iter() {
        let dz = c.wrap().dz(hz, i64::from(canonical_z));
        let z = hz + dz;
        let Some(z) = c.wrap().z(z) else {
            continue;
        };
        for dx in -k..=k {
            if dx == 0 && dz == 0 {
                continue;
            }
            let x = (hx + dx).rem_euclid(i64::from(c.width));
            let early = if reach_first {
                match within(x, z as u32) {
                    Some(d) => Some(d),
                    None => continue,
                }
            } else {
                None
            };
            let Some(y) = view.highest_support_in(x, z as u32, 0, top) else {
                continue;
            };
            let z = z as u32;
            if body::water_within(view, x, y, z, water_margin_m)
                || body::ground_moisture(view, x, y, z) < am.step_moisture_min
            {
                continue;
            }
            let Some(d) = early.or_else(|| within(x, z)) else {
                continue;
            };
            // TASTE: the edible film, above the grazing refuge.
            let s = Site { x: x as u32, y, z };
            let film = fv.edible_film_at(s);
            if film > 0.0 {
                film_faces.push((film / d, s));
            }
            near.push((d, s));
        }
    }
    (film_faces, near)
}

fn wide_roam<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    sky: &Sky,
    asked: Actions,
) -> Option<(Actions, Option<u64>)> {
    let a = &fauna.animal(i);
    let founder = a.founder?;
    let phys = fauna.layer().core().config.founder(founder);
    let am = phys
        .amphibious
        .filter(|am| am.on_land && am.roam_search_m > 0.0)?;
    let m = &a.mobility;
    if m.thirsty
        || m.retract_ticks > 0
        || m.mode != crate::MobilityMode::Ground
        || a.attached.is_some()
        || a.state == State::Asleep
        || (a.eating && asked.feed > 0.5)
        || !roam_hours(&fauna.layer(), &am, view, sky)
    {
        return None;
    }
    let reach = am.roam_search_m;
    let (mut film_faces, mut near) = wide_faces(view, fv, a, &am, phys.water_margin_m, true);
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::oracle::on() {
        let old = wide_faces(view, fv, a, &am, phys.water_margin_m, false);
        cubarium_voxel::profile::oracle::book(
            cubarium_voxel::profile::oracle::Check::RoamFaces,
            old == (film_faces.clone(), near.clone()),
        );
    }
    // SNAIL-STUCK: to the first of them it can walk to (best first, ties in scan order); in
    // water with no land film it can walk to, to the nearest wet land it can.
    let ashore = m.ashore;
    film_faces.sort_by(|p, q| q.0.total_cmp(&p.0));
    let film: Vec<Site> = film_faces.into_iter().map(|(_, s)| s).collect();
    if let Some(go) = walk_to_face(fauna, i, view, fv, &film, reach, 0.0) {
        return Some(go);
    }
    if ashore {
        return None;
    }
    near.sort_by(|p, q| p.0.total_cmp(&q.0));
    let near: Vec<Site> = near.into_iter().map(|(_, s)| s).collect();
    walk_to_face(fauna, i, view, fv, &near, reach, 0.0)
}

// These tests exercise decisions, including the no-target result, through the local
// query paths. The reference above is the pre-optimization wide scan from b0372eda.
mod local_queries {
    use super::*;
    use cubarium_voxel_flora::{FloraView, Ground};

    fn night() -> Sky {
        Sky {
            downpour: false,
            rain_m_per_s: 0.0,
            clock_on: false,
            daylight: 0.0,
            life_daylight: 0.0,
        }
    }

    fn roamer(world: &World, x: i64, z: u32, ashore: bool, large: bool) -> Fauna {
        let mut config = (*snail(world, x, z).config).clone();
        // These are the exact local-scan tests, including arbitrary same-tick views.
        // M5's timed facts and walk-distance fallback have their own water_fields tests.
        config.maps.water_fields = false;
        let phys = &mut config.founders[Founder::RippleSnail.index()];
        phys.amphibious.as_mut().unwrap().roam_search_m = 3.0 * V;
        phys.adult_length_m = if large { 3.0 * V } else { V / 2.0 };
        phys.adult_width_m = if large { 2.0 * V } else { V / 2.0 };
        phys.adult_height_m = V / 2.0;
        let body_max = phys.core.body_max;
        let mut fauna = Fauna::new(config);
        assert!(fauna.apply(
            world,
            crate::Command::IntroduceFounder {
                x,
                z,
                founder: Founder::RippleSnail,
                stores: crate::StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
        let id = fauna.animals()[0].id;
        let mut a = fauna.body_mut(id);
        a.body = body_max;
        a.mobility.ashore = ashore;
        a.mobility.thirsty = false;
        a.mobility.retract_ticks = 0;
        a.mobility.mode = crate::MobilityMode::Ground;
        a.state = State::Resting;
        a.eating = false;
        drop(a);
        if large {
            let b = fauna.config.founder(Founder::RippleSnail).body_at(body_max);
            assert!(
                b.width_m > V && b.length_m > V,
                "fixture spans multiple cells"
            );
        }
        fauna
    }

    fn film(sites: &[Site]) -> Vec<Ground> {
        let mut ground: Vec<_> = sites
            .iter()
            .map(|&site| {
                let mut g = Ground::new(site, 0.0);
                g.film = 1.0;
                g
            })
            .collect();
        ground.sort_by_key(|g| g.site);
        ground
    }

    fn face(x: u32, z: u32) -> Site {
        Site { x, y: 2, z }
    }

    fn answer(fauna: &mut Fauna, world: &World, fv: &FloraView<'_>, expected: Option<Site>) {
        let view = world.view();
        let bytes = crate::snapshot::encode(fauna);
        let mut old = crate::snapshot::decode(&bytes).unwrap();
        let want = old.lane(|f| wide_roam(f, 0, &view, fv, &night(), Actions::default()));
        assert_eq!(
            want.map(|p| p.1),
            expected.map(|s| Some(FaunaCore::walk_key_face(s))),
            "the fixture must exercise its stated target"
        );
        let got = fauna.lane(|f| roam_reflex(f, 0, &view, fv, &night(), Actions::default()));
        assert_eq!(
            got, want,
            "local decision must equal the wide scan, actions and face"
        );
    }

    #[test]
    fn local_roam_radius_seams_and_film_ties() {
        let world = flat(Topology::Torus);
        let flora = plants();
        // Positive radius edges catch exclusive local bounds; negative seam edges
        // catch clipped row/column windows. The only out-of-range film is stronger.
        for (x, z, target, beyond) in [
            (12, 12, face(15, 12), face(16, 12)),
            (12, 12, face(12, 15), face(12, 16)),
            (0, 12, face(22, 12), face(21, 12)),
            (12, 0, face(12, 22), face(12, 21)),
        ] {
            for large in [false, true] {
                let mut fauna = roamer(&world, x, z, true, large);
                let mut ground = film(&[beyond, target]);
                ground.iter_mut().find(|g| g.site == beyond).unwrap().film = 100.0;
                let fv = FloraView {
                    ground: &ground,
                    ..flora.view()
                };
                answer(&mut fauna, &world, &fv, Some(target));
                let beyond_only = film(&[beyond]);
                let fv = FloraView {
                    ground: &beyond_only,
                    ..flora.view()
                };
                answer(&mut fauna, &world, &fv, None);
            }
        }
        // Four equal film/distance scores: z scan order, then negative x wins.
        let ground = film(&[face(12, 15), face(15, 12), face(9, 12), face(12, 9)]);
        let fv = FloraView {
            ground: &ground,
            ..flora.view()
        };
        let mut fauna = roamer(&world, 12, 12, true, false);
        answer(&mut fauna, &world, &fv, Some(face(12, 9)));
        let ground = film(&[face(15, 12), face(9, 12)]);
        let fv = FloraView {
            ground: &ground,
            ..flora.view()
        };
        answer(&mut fauna, &world, &fv, Some(face(9, 12)));
    }

    #[test]
    fn local_roam_empty_land_and_submerged_film() {
        let mut world = flat(Topology::Torus);
        let flora = plants();
        let mut fauna = roamer(&world, 12, 12, true, false);
        answer(&mut fauna, &world, &flora.view(), None);
        let target = face(14, 12);
        let ground = film(&[target]);
        world.apply(Edit::AddWater {
            x: 14,
            y: 3,
            z: 12,
            volume_m3: world.config().voxel_volume(),
        });
        let fv = FloraView {
            ground: &ground,
            ..flora.view()
        };
        assert!(fv.edible_film_at(target) > 0.0);
        assert!(body::water_within(&world.view(), 14, 2, 12, 0.0));
        answer(&mut fauna, &world, &fv, None);
    }

    #[test]
    fn local_roam_swimmer_bank_ranking_and_ties() {
        let mut world = flat(Topology::Torus);
        let flora = plants();
        // Every face except three banks is submerged. The far northern bank is
        // encountered first; equal west/east banks are nearer, with west first.
        let banks = [face(12, 9), face(11, 12), face(13, 12)];
        let volume = world.config().voxel_volume();
        for z in 0..25 {
            for x in 0..25 {
                if !banks.contains(&face(x, z)) {
                    world.apply(Edit::AddWater {
                        x: i64::from(x),
                        y: 3,
                        z,
                        volume_m3: volume,
                    });
                }
            }
        }
        let mut fauna = roamer(&world, 12, 12, false, false);
        answer(&mut fauna, &world, &flora.view(), Some(face(11, 12)));
        // A shunned first tie must allow the other equal bank.
        let id = fauna.animals()[0].id;
        crate::own::Own::run_id(&mut fauna, id, |o| {
            o.shun_target(id, FaunaCore::walk_key_face(face(11, 12)), 10);
        })
        .unwrap();
        // The reference receives the same transient record (not serialized).
        let mut old = roamer(&world, 12, 12, false, false);
        crate::own::Own::run_id(&mut old, id, |o| {
            o.shun_target(id, FaunaCore::walk_key_face(face(11, 12)), 10);
        })
        .unwrap();
        let expected = old.lane(|f| {
            wide_roam(
                f,
                0,
                &world.view(),
                &flora.view(),
                &night(),
                Actions::default(),
            )
        });
        let got = fauna.lane(|f| {
            roam_reflex(
                f,
                0,
                &world.view(),
                &flora.view(),
                &night(),
                Actions::default(),
            )
        });
        assert_eq!(got, expected);
        assert_eq!(got.unwrap().1, Some(FaunaCore::walk_key_face(face(13, 12))));
        for s in banks {
            world.apply(Edit::AddWater {
                x: i64::from(s.x),
                y: 3,
                z: s.z,
                volume_m3: volume,
            });
        }
        let mut fauna = roamer(&world, 12, 12, false, false);
        answer(&mut fauna, &world, &flora.view(), None);
    }

    #[test]
    fn local_roam_film_changes_between_decisions_and_stages() {
        let world = flat(Topology::Torus);
        let flora = plants();
        let mut fauna = roamer(&world, 12, 12, true, false);
        let tick = fauna.tick();
        let mut ground = film(&[face(14, 12), face(12, 10)]);
        // Every answer is at the same tick. New stages alternate empty and stocked,
        // reversing the winner; no previous empty answer or query may be cached.
        for stocks in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 0.0], [1.0, 1.0]] {
            for g in &mut ground {
                g.film = if g.site == face(14, 12) {
                    stocks[0]
                } else {
                    stocks[1]
                };
            }
            let expected = if stocks[1] > 0.0 {
                Some(face(12, 10))
            } else if stocks[0] > 0.0 {
                Some(face(14, 12))
            } else {
                None
            };
            let fv = FloraView {
                ground: &ground,
                ..flora.view()
            };
            let rows = fauna.animals().to_vec();
            fauna.lane(|f| warm(f, &rows, &world.view(), &fv, &[0]));
            answer(&mut fauna, &world, &fv, expected);
            assert_eq!(
                fauna.tick(),
                tick,
                "film changes between decisions within one tick"
            );
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn local_roam_batch_matches_wide_for_one_and_four_threads() {
        let world = flat(Topology::Torus);
        let flora = plants();
        let mut fauna = roamer(&world, 0, 0, true, false);
        // Different local windows and some no-target answers, over multiple batches.
        for z in [0, 5, 10, 15] {
            for x in [0, 5, 10, 15] {
                if (x, z) != (0, 0) {
                    assert!(fauna.apply(
                        &world,
                        crate::Command::IntroduceFounder {
                            x,
                            z,
                            founder: Founder::RippleSnail,
                            stores: crate::StartingStores::FULL,
                            heading_rad: 0.0,
                        }
                    ));
                }
            }
        }
        let ids: Vec<_> = fauna.animals().iter().map(|a| a.id).collect();
        for (i, &id) in ids.iter().enumerate() {
            let mut a = fauna.body_mut(id);
            a.mobility.ashore = i % 3 != 0;
            a.mobility.thirsty = false;
            a.mobility.retract_ticks = 0;
            a.mobility.mode = crate::MobilityMode::Ground;
            a.state = State::Resting;
            a.eating = false;
        }
        bevy_tasks::ComputeTaskPool::get_or_init(|| {
            bevy_tasks::TaskPoolBuilder::new().num_threads(4).build()
        });
        // The pool is process-wide: under nextest (a process per test) it is this test's 4
        // threads; under `cargo test` another test may have sized it first, and the answers
        // must match the wide scan on whatever pool runs them.
        if std::env::var_os("NEXTEST").is_some() {
            assert_eq!(bevy_tasks::ComputeTaskPool::get().thread_num(), 4);
        }
        let initial = crate::snapshot::encode(&fauna);
        for ground in [
            film(&[
                face(24, 0),
                face(0, 24),
                face(6, 5),
                face(9, 10),
                face(16, 15),
            ]),
            film(&[face(1, 0), face(5, 6), face(10, 9)]),
        ] {
            let fv = FloraView {
                ground: &ground,
                ..flora.view()
            };
            let mut old = crate::snapshot::decode(&initial).unwrap();
            let expected: Vec<_> = (0..ids.len())
                .map(|i| {
                    old.lane(|f| wide_roam(f, i, &world.view(), &fv, &night(), Actions::default()))
                })
                .collect();
            assert!(expected.iter().any(Option::is_some));
            assert!(expected.iter().any(Option::is_none));
            for threads in [1, 4] {
                let mut got = crate::snapshot::decode(&initial).unwrap();
                let answers = got.with_bodies(|core, bodies| {
                    let due: Vec<_> = (0..ids.len()).collect();
                    warm(core, bodies.roster(), &world.view(), &fv, &due);
                    // Use the decision stage's real component pass and Own loan.
                    let decisions =
                        bodies.each_lent(core, threads, &ids, |fz, id, me, sides, out| {
                            let i = ids.binary_search(&id).unwrap();
                            let mut own = crate::own::Own::over(*fz, i, me, sides);
                            let answer = roam_reflex(
                                &mut own,
                                i,
                                &world.view(),
                                &fv,
                                &night(),
                                Actions::default(),
                            );
                            out.push((answer, own.into_writes()));
                        });
                    let mut answers = Vec::new();
                    let mut writes = Vec::new();
                    let mut retry = Vec::new();
                    for (id, (answer, w)) in decisions {
                        match w {
                            Ok(w) => {
                                answers.push((id, answer));
                                writes.push(w);
                            }
                            Err(_) => retry.push(id),
                        }
                    }
                    bodies.lane(core, |cx| {
                        crate::own::apply_all(cx, writes);
                        for id in retry {
                            let i = ids.binary_search(&id).unwrap();
                            let answer = crate::own::Own::run(cx, i, |own| {
                                roam_reflex(
                                    own,
                                    i,
                                    &world.view(),
                                    &fv,
                                    &night(),
                                    Actions::default(),
                                )
                            });
                            answers.push((id, answer));
                        }
                    });
                    answers.sort_by_key(|a| a.0);
                    answers.into_iter().map(|a| a.1).collect::<Vec<_>>()
                });
                assert_eq!(
                    answers, expected,
                    "threads={threads}: every body's actions and face"
                );
            }
        }
    }
}
