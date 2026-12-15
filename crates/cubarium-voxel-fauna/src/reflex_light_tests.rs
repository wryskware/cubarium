//! Independent wide references copied from main b0372eda. No optimized fixture expectations.
use super::*;
use crate::reflex_test_support::*;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as Edit, Material, Topology, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, SpurPhase};

fn check_flowers(world: &World, flora: &Flora) {
    let view = world.view();
    let fv = flora.view();
    let full = 0.5;
    // Neither reference reads the flower-phase index or the optimized build helper.
    let slots: Vec<_> = fv
        .cover
        .iter()
        .enumerate()
        .filter(|(_, f)| f.spur == SpurPhase::Flower)
        .map(|(s, f)| (s, f.face))
        .collect();
    let indexed: Vec<_> = fv
        .cover
        .flower_phase_in_slots()
        .map(|(s, f)| (s, f.face))
        .collect();
    assert_eq!(indexed, slots);
    let expected = wide_beacons(&view, &fv, full);
    assert_eq!(Beacons::build_sourced(&view, &fv, full), expected);
    let mut config = FaunaConfig::default();
    config.scent.nectar_full = full;
    config.founders[Founder::Bellwing.index()].senses.light_m = 3.0;
    let mut fauna = Fauna::new(config);
    let mut founders = [false; Founder::COUNT];
    founders[Founder::Bellwing.index()] = true;
    fauna.lane(|f| warm_beacons(f, &view, &fv, &founders));
    assert_eq!(fauna.beacons.list(), expected.0);
    let (w, f) = reload(world, flora);
    assert_eq!(
        Beacons::build_sourced(&w.view(), &f.view(), full),
        wide_beacons(&w.view(), &f.view(), full),
        "rebuilt phase candidates equal loaded wide scan"
    );
    let live: Vec<_> = fv
        .cover
        .flower_phase_in_slots()
        .map(|(s, f)| (s, f.face))
        .collect();
    let loaded: Vec<_> = f
        .view()
        .cover
        .flower_phase_in_slots()
        .map(|(s, f)| (s, f.face))
        .collect();
    assert_eq!(
        loaded, live,
        "candidate index rebuilt after load equals maintained slots"
    );
}

#[test]
#[ignore = "DEFECT: loaded blooms lose their grouping before the next plant step; also present in the old wide build"]
fn independent_reflex_defect_loaded_bloom_geometry_before_plant_step() {
    let mut world = flat(Topology::Ring);
    let mut flora = plants();
    let (_, faces) = pillar(&mut world, &mut flora, 8, 8);
    for &face in &faces[..2] {
        assert!(flora.set_spur(face, SpurPhase::Flower, 0.02));
    }
    let live = Beacons::build(&world.view(), &flora.view(), 0.5);
    assert_eq!(live.0.len(), 1, "two flowering members share one bloom");
    let (w, f) = reload(&world, &flora);
    // DEFECT: Cover::bloom_of returns each face separately while its runtime is
    // unbuilt after decode_in_world. The phase slots survive, but the cue changes.
    assert_eq!(Beacons::build(&w.view(), &f.view(), 0.5), live);
}

#[test]
fn independent_reflex_blooms_drain_close_swap_terrain_and_load() {
    for topology in [Topology::Ring, Topology::Torus] {
        let mut world = flat(topology);
        let mut flora = plants();
        check_flowers(&world, &flora); // Initialize the empty candidate index.
        let (root, faces) = pillar(&mut world, &mut flora, 8, 0);
        let (other_root, other) = pillar(&mut world, &mut flora, 24, 24);
        check_flowers(&world, &flora);
        for &face in faces.iter().chain(&other) {
            assert!(flora.set_spur(face, SpurPhase::Flower, 0.02));
        }
        check_flowers(&world, &flora);
        assert!(
            faces
                .iter()
                .all(|&face| flora.view().cover.bloom_of(face)
                    == flora.view().cover.bloom_of(faces[0])),
            "fixture contains a multi-face bloom"
        );
        let before = wide_beacons(&world.view(), &flora.view(), 0.5).0;
        assert!(!before.is_empty());
        assert!(flora.take_nectar(faces[1], 10.0).unwrap().organic > 0.0);
        check_flowers(&world, &flora);
        let drained = wide_beacons(&world.view(), &flora.view(), 0.5).0;
        assert_eq!(
            (before[0].x, before[0].y_m, before[0].z),
            (drained[0].x, drained[0].y_m, drained[0].z),
            "drained members keep the geometry vote"
        );
        assert!(flora.set_spur(faces[0], SpurPhase::Fruit, 0.01));
        check_flowers(&world, &flora);
        assert_eq!(flora.clear_vines_at(root), 1); // Swap removes slots ahead of the second vine.
        check_flowers(&world, &flora);
        world.apply(Edit::SetMaterial {
            x: 24,
            y: 4,
            z: 24,
            material: Material::Air,
        });
        check_flowers(&world, &flora);
        // One explicit plant tick closes the short-lived flowers naturally.
        flora.step(&mut world);
        check_flowers(&world, &flora);
        assert!(
            !flora
                .view()
                .cover
                .iter()
                .any(|f| f.spur == SpurPhase::Flower)
        );
        flora.clear_vines_at(other_root);
        check_flowers(&world, &flora);
        let (_, faces) = pillar(&mut world, &mut flora, 8, 0);
        assert!(flora.set_spur(faces[2], SpurPhase::Flower, 0.03));
        check_flowers(&world, &flora); // Birth and reopening after all slots disappeared.
    }
}

// Independent nest rule: scan every covered wall face, rank by distance then Face.
#[allow(clippy::too_many_arguments)]
fn wide_nests(
    world: &World,
    flora: &Flora,
    x: f64,
    z: f64,
    lo: f64,
    hi: f64,
    radius: f64,
    n: usize,
) -> Vec<(f64, Face)> {
    let mut found: Vec<_> = flora
        .view()
        .cover
        .iter()
        .filter_map(|f| {
            let face = f.face;
            let y = (f64::from(face.y) + 0.5) * V;
            if face.dir == FaceDir::Down || y < lo || y > hi {
                return None;
            }
            let (dx, dz) = world.config().wrap_m().delta(
                (x, z),
                ((f64::from(face.x) + 0.5) * V, (f64::from(face.z) + 0.5) * V),
            );
            let d = (dx * dx + dz * dz).sqrt();
            (d <= radius).then_some((d, face))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    found.truncate(n);
    found
}

fn check_nests(world: &World, flora: &Flora) {
    for (x, z) in [(0.125, 0.125), (6.125, 6.125), (3.875, 2.125)] {
        for radius in [0.0, V - 1e-12, V, V + 1e-12, 1.0, 5.0] {
            for n in [0, 1, 2, 16] {
                for (lo, hi) in [(0.875, 0.875), (0.875 + 1e-12, 1.375), (0.0, 3.0)] {
                    assert_eq!(
                        crate::near::nearest_wall_faces(
                            world.config(),
                            &flora.view(),
                            x,
                            z,
                            lo,
                            hi,
                            radius,
                            n
                        ),
                        wide_nests(world, flora, x, z, lo, hi, radius, n),
                        "({x},{z}), radius={radius}, n={n}, band={lo}..{hi}"
                    );
                }
            }
        }
    }
}

#[test]
fn independent_reflex_nests_ties_edges_growth_death_and_load() {
    for topology in [Topology::Ring, Topology::Torus] {
        let mut world = flat(topology);
        let mut flora = plants();
        check_nests(&world, &flora);
        let (root, _) = pillar(&mut world, &mut flora, 1, 0);
        let (_, _) = pillar(&mut world, &mut flora, 24, 0);
        pillar(&mut world, &mut flora, 16, 24);
        pillar(&mut world, &mut flora, 8, 8);
        check_nests(&world, &flora);
        let got = crate::near::nearest_wall_faces(
            world.config(),
            &flora.view(),
            0.125,
            0.125,
            0.875,
            0.875,
            V,
            1,
        );
        assert_eq!(
            got,
            vec![(V, Face::new(1, 3, 0, FaceDir::NegX))],
            "equal seam distances choose Face order across separate heap cells"
        );
        flora.clear_vines_at(root);
        check_nests(&world, &flora);
        world.apply(Edit::SetMaterial {
            x: 24,
            y: 4,
            z: 0,
            material: Material::Air,
        });
        flora.step(&mut world);
        check_nests(&world, &flora);
        let (w, f) = reload(&world, &flora);
        check_nests(&w, &f);
        for n in [1, 4, 32] {
            assert_eq!(
                crate::near::nearest_wall_faces(
                    w.config(),
                    &f.view(),
                    0.125,
                    0.125,
                    0.0,
                    3.0,
                    5.0,
                    n
                ),
                crate::near::nearest_wall_faces(
                    world.config(),
                    &flora.view(),
                    0.125,
                    0.125,
                    0.0,
                    3.0,
                    5.0,
                    n
                )
            );
        }
    }
}

fn light_scene(topology: Topology) -> (World, Fauna) {
    let world = flat(topology);
    let mut config = FaunaConfig::default();
    let senses = &mut config.founders[Founder::Bellwing.index()].senses;
    senses.light_m = 2.0;
    senses.loom_m = 2.0;
    senses.light_min = 0.0;
    senses.cyan_m = 2.0;
    senses.nir = true;
    config.light.learn = false;
    config.light.loom_tau_s = 0.0;
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut fauna = Fauna::new(config);
    assert!(fauna.apply(
        &world,
        Command::IntroduceAloft {
            pose: crate::Pose {
                x: 3.125,
                z: 3.125,
                y_m: 1.0,
                heading_rad: 0.0
            },
            founder: Founder::Bellwing,
            stores: StartingStores::FULL,
        }
    ));
    let observer = fauna.animals()[0].id;
    {
        let mut a = fauna.body_mut(observer);
        a.pose.x = 0.125;
        a.pose.z = 0.125;
        a.site.x = 0;
        a.site.z = 0;
    }
    // Place valid bodies first, then supply precise light-query inputs at the wall.
    // The lower id deliberately occupies the later spatial bucket.
    for (i, (x, z)) in [(24, 0), (1, 0), (0, 24)].into_iter().enumerate() {
        assert!(fauna.apply(
            &world,
            Command::IntroduceFounder {
                x: 6 + 6 * i as i64,
                z: 8,
                founder: Founder::Lanternjaw,
                heading_rad: 0.0,
                stores: StartingStores::FULL,
            }
        ));
        let id = fauna.animals().last().unwrap().id;
        let mut a = fauna.body_mut(id);
        a.pose.x = (f64::from(x) + 0.5) * V;
        a.pose.z = (f64::from(z) + 0.5) * V;
        a.site.x = x;
        a.site.z = z;
    }
    (world, fauna)
}

fn check_light(world: &World, fauna: &Fauna) {
    let view = world.view();
    let a = fauna.animals()[0];
    let bodies = BodyLights::new(&fauna.config, fauna.animals(), &view, fauna.tick);
    assert_eq!(
        light_reading_among(fauna, None, &a, &view, 0.0, Some(&bodies)),
        wide_light(fauna, None, &a, &view, 0.0)
    );
}

#[test]
fn independent_reflex_light_roster_ties_radius_mutations_and_load() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (mut world, mut fauna) = light_scene(topology);
        let target = fauna.animals()[1].id;
        for i in 1..fauna.animals().len() {
            let id = fauna.animals()[i].id;
            let mut body = fauna.body_mut(id);
            body.still_ticks = 0;
            body.founder_state.lure = 0.5;
        }
        check_light(&world, &fauna);
        let a = fauna.animals()[0];
        let b = fauna.animals()[1];
        let geometry = crate::body_of(&fauna.config, &b).unwrap();
        let eye = eye_of(&fauna.config, &a, V).unwrap();
        let (dx, dz) = world
            .config()
            .wrap_m()
            .delta((a.pose.x, a.pose.z), (b.pose.x, b.pose.z));
        let dy = crate::perception::base_m(&b, V) + 0.5 * geometry.height_m - eye.1;
        let edge = (dx * dx + dy * dy + dz * dz).sqrt();
        for radius in [edge - 1e-12, edge, edge + 1e-12] {
            fauna.config_mut().founders[Founder::Bellwing.index()]
                .senses
                .loom_m = radius;
            check_light(&world, &fauna);
            let reading = wide_light(&fauna, None, &a, &world.view(), 0.0).unwrap();
            assert_eq!(reading.looming > 0.0, radius >= edge);
            if radius >= edge {
                assert!(
                    reading.loom_bearing < 0.0,
                    "roster's first equal-distance body wins"
                );
            }
        }
        fauna.config_mut().founders[Founder::Bellwing.index()]
            .senses
            .loom_m = 2.0;
        for change in 0..7 {
            match change {
                0 => {
                    let mut b = fauna.body_mut(target);
                    b.pose.x = 2.125;
                    b.site.x = 8;
                }
                1 => {
                    fauna.body_mut(target).body *= 0.6;
                }
                2 => {
                    fauna.body_mut(target).still_ticks = u64::MAX / 2;
                }
                3 => {
                    fauna.body_mut(target).founder_state.lure = 0.0;
                }
                4 => {
                    world.apply(Edit::SetMaterial {
                        x: 0,
                        y: 4,
                        z: 1,
                        material: Material::Rock,
                    });
                }
                5 => {
                    fauna.lane(|f| {
                        f.animals.remove(1);
                    });
                }
                6 => {
                    assert!(fauna.apply(
                        &world,
                        Command::IntroduceFounder {
                            x: 6,
                            z: 8,
                            founder: Founder::Lanternjaw,
                            heading_rad: 0.0,
                            stores: StartingStores::FULL,
                        }
                    ));
                }
                _ => unreachable!(),
            }
            check_light(&world, &fauna);
        }
        let loaded_world =
            cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).unwrap();
        let loaded = crate::snapshot::decode(&crate::snapshot::encode(&fauna)).unwrap();
        check_light(&loaded_world, &loaded);
        let a = fauna.animals()[0];
        assert_eq!(
            wide_light(&loaded, None, &a, &loaded_world.view(), 0.0),
            wide_light(&fauna, None, &a, &world.view(), 0.0)
        );
    }
}

fn wide_beacons(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    nectar_full: f64,
) -> (
    Vec<Beacon>,
    Vec<f64>,
    Vec<Source>,
    Vec<(u32, cubarium_voxel_flora::Face)>,
) {
    let c = view.config;
    let v = c.voxel_m;
    let mut out = Vec::new();
    let mut scent = Vec::new();
    let mut sources = Vec::new();
    let full = nectar_full;
    let share = |n: f64| if full > 0.0 { (n / full).max(0.0) } else { 1.0 };
    for (at, st) in fv.stands.iter().enumerate() {
        let kind = if st.nectar > 0.0 {
            BeaconKind::Flower
        } else {
            continue;
        };
        let (row, y_m) = match top_layer(fv, st) {
            Some(l) => (l.cell.max(0) as u32, (l.cell + 1) as f64 * v),
            None => (st.site.y, crate::surface_m(st.site.y, v)),
        };
        let sky = view.sky_visibility(
            i64::from(st.site.x),
            row.min(c.height.saturating_sub(1)),
            st.site.z,
        );
        scent.push(if kind == BeaconKind::Flower {
            share(st.nectar)
        } else {
            0.0
        });
        sources.push(Source::Stand {
            at: at as u32,
            site: st.site,
            species: st.species,
            wood_bits: st.wood.to_bits(),
            sky_row: row.min(c.height.saturating_sub(1)),
        });
        out.push(Beacon {
            kind,
            x: (f64::from(st.site.x) + 0.5) * v,
            z: (f64::from(st.site.z) + 0.5) * v,
            y_m,
            sky,
            power: if kind == BeaconKind::Flower {
                share(st.nectar).min(1.0)
            } else {
                1.0
            },
            moving: false,
            body: 0,
        });
    }
    for (net, troop) in fv.troops() {
        if troop.caps.organic > 0.0 {
            let s = troop.site;
            out.push(Beacon {
                kind: BeaconKind::Glowcap,
                x: (f64::from(s.x) + 0.5) * v,
                z: (f64::from(s.z) + 0.5) * v,
                y_m: crate::surface_m(s.y, v),
                sky: view.sky_visibility(i64::from(s.x), s.y, s.z),
                power: 1.0, moving: false, body: 0,
            });
            scent.push(0.0);
            sources.push(Source::Troop { net });
        }
    }
    // POLLINATION (Wrysk 2026-10-22): a latticevine bloom — one face, or the faces of one
    // cluster (`VineConfig::faces_per_bloom`, `Cover::bloom_of`) — is one flower: one beacon holding the nectar of
    // its faces in flower together, at the face in flower nearest their middle; a bloom
    // whose flowers hold none is no beacon. Its place is read from every face in flower,
    // nectar or not, so a withdrawal never moves it. Blooms in the order of their first
    // face in flower.
    let mut members: Vec<(u32, cubarium_voxel_flora::Face)> = Vec::new();
    let mut blooms: Vec<(
        cubarium_voxel_flora::Face,
        Vec<(u32, cubarium_voxel_flora::Face, f64)>,
    )> = Vec::new();
    let mut at: rustc_hash::FxHashMap<cubarium_voxel_flora::Face, usize> =
        rustc_hash::FxHashMap::default();
    for slot in 0..fv.cover.face_count() {
        let Some(f) = fv.cover.in_slot(slot) else {
            break;
        };
        if f.spur != cubarium_voxel_flora::SpurPhase::Flower {
            continue;
        }
        let b = fv.cover.bloom_of(f.face);
        let k = *at.entry(b).or_insert_with(|| {
            blooms.push((b, Vec::new()));
            blooms.len() - 1
        });
        blooms[k].1.push((
            slot as u32,
            f.face,
            if f.in_flower() { f.nectar } else { 0.0 },
        ));
    }
    let width = f64::from(c.width) * v;
    for (_, faces) in &blooms {
        // The faces' points, `x` taken around the ring to the first face's copy.
        let point = |face: cubarium_voxel_flora::Face| -> Option<(f64, f64, f64, (u32, u32, u32))> {
            let (x, y, z) = face.front(view)?;
            // The flower is on the rock face, not at the centre of the air voxel
            // in front. Keep the point just outside the plane for terrain sight rays.
            let (nx, ny, nz) = face.dir.offset();
            let inset = 0.5 * v - crate::flight::EPS;
            Some((
                ((f64::from(x) + 0.5) * v - nx as f64 * inset).rem_euclid(width),
                (f64::from(y) + 0.5) * v - ny as f64 * inset,
                (f64::from(z) + 0.5) * v - nz as f64 * inset,
                (x, y, z),
            ))
        };
        let points: Vec<_> = faces
            .iter()
            .filter_map(|&(_, face, _)| point(face))
            .collect();
        let Some(first) = points.first().copied() else {
            continue;
        };
        let unwrap = |px: f64| px + ((first.0 - px) / width).round() * width;
        let n = points.len() as f64;
        let mid = (
            points.iter().map(|p| unwrap(p.0)).sum::<f64>() / n,
            points.iter().map(|p| p.1).sum::<f64>() / n,
            points.iter().map(|p| p.2).sum::<f64>() / n,
        );
        let d2 = |p: &(f64, f64, f64, (u32, u32, u32))| {
            let (dx, dy, dz) = (unwrap(p.0) - mid.0, p.1 - mid.1, p.2 - mid.2);
            dx * dx + dy * dy + dz * dz
        };
        let mut best = first;
        for p in &points[1..] {
            if d2(p) < d2(&best) {
                best = *p;
            }
        }
        let held: f64 = faces.iter().map(|f| f.2).sum();
        if !(held > 0.0) {
            continue;
        }
        let (x, y, z) = best.3;
        scent.push(share(held));
        sources.push(Source::Bloom {
            first: members.len() as u32,
            len: faces.len() as u32,
            sky_cell: c.index(i64::from(x), y, z) as u32,
        });
        members.extend(faces.iter().map(|&(slot, face, _)| (slot, face)));
        out.push(Beacon {
            kind: BeaconKind::Flower,
            x: best.0,
            z: best.2,
            y_m: best.1,
            sky: view.sky_visibility(i64::from(x), y, z),
            power: share(held).min(1.0),
            moving: false,
            body: 0,
        });
    }
    (out, scent, sources, members)
}

pub(crate) fn wide_light(
    fauna: &(impl crate::live::AsSee + ?Sized),
    own: Option<&crate::Percept>,
    a: &Animal,
    view: &VoxelView<'_>,
    daylight: f64,
) -> Option<LightReading> {
    let fauna = &fauna.see();
    let founder = a.founder?;
    let table = fauna.config.founder(founder).senses;
    if !(table.light_m > 0.0) && !(table.loom_m > 0.0) {
        return None;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let eye = eye_of(&fauna.config, a, v)?;
    let tick = fauna.tick;
    // Looming: the nearest moving body of another lineage within `loom_m` (3D, to its middle).
    // LJ-HUNT (`lure_masks_loom`): drawn to a lure, it sees no loom in a lit lanternjaw, nor in
    // a strike begun on it while lured; and that lure, moving, is still its beacon (below).
    let masks = fauna.config.light.lure_masks_loom;
    let lured = masks && drawn_to_lure_of(own);
    let striking_me = |o: &Animal| masks && o.strike.is_some_and(|s| s.prey == a.id && s.lure);
    let mut loom: Option<(f64, f64)> = None;
    if table.loom_m > 0.0 {
        for o in &fauna.animals {
            if o.id == a.id
                || o.founder == Some(founder)
                || o.attached.is_some()
                || !crate::moved_recently(&fauna.config.predation, o)
            {
                continue;
            }
            if (lured && o.founder_state.lure > 0.0) || striking_me(o) {
                continue;
            }
            let Some(og) = crate::body_of(&fauna.config, o) else {
                continue;
            };
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
            if dx.abs() > table.loom_m + og.length_m || dz.abs() > table.loom_m + og.length_m {
                continue;
            }
            let dy = crate::perception::base_m(o, v) + 0.5 * og.height_m - eye.1;
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            // S3b: only a body closing in, to reach the eye within `loom_tau_s` (its ground
            // velocity toward the eye; `dx, dz` run from the eye to it).
            let tau = fauna.config.light.loom_tau_s;
            let closing = || {
                let h = (dx * dx + dz * dz).sqrt();
                let (vx, vz) = (
                    o.speed_m_s * o.pose.heading_rad.sin(),
                    o.speed_m_s * o.pose.heading_rad.cos(),
                );
                let toward = if h > 0.0 {
                    -(vx * dx + vz * dz) / h
                } else {
                    0.0
                };
                toward > 0.0 && d < tau * toward
            };
            if d <= table.loom_m && (tau <= 0.0 || closing()) && loom.is_none_or(|(n, _)| d < n) {
                loom = Some((d, bearing(a.pose.heading_rad, dx, dz)));
            }
        }
    }
    let due = light_due_of(fauna, own, a);
    let ambient = daylight.clamp(0.0, 1.0)
        * view.sky_visibility(eye.0.div_euclid(v) as i64, a.sense_layer(v), a.site.z);
    let mut reading = own.map(|p| p.light).unwrap_or_default();
    reading.ambient = ambient;
    reading.looming = loom.map_or(0.0, |(d, _)| {
        (1.0 - d / table.loom_m).clamp(0.0, 1.0).max(1e-9)
    });
    reading.loom_bearing = loom.map_or(0.0, |(_, b)| b);
    if due && table.light_m > 0.0 {
        let cfg = fauna.config.light;
        let record = own.copied().unwrap_or_default();
        let lures = wide_lures(fauna, view);
        // S3b: a still beacon draws by level × its class's expectation; a class expected to
        // pay under `expect_min` is passed by. Moving lights repel by level.
        // BELLWING: the class and the level are the ones its eye sees (a lure is a flower to a
        // near-IR eye when it mimics one).
        let weight = |k: BeaconKind| {
            if cfg.learn {
                expectation_of(&cfg, &record, k.class_seen(&cfg, table.nir), tick)
            } else {
                1.0
            }
        };
        let mut seen: Vec<(f64, f64, f64, Beacon)> = Vec::new();
        let nearby = fauna.beacons.nearby(eye, ring, table.light_m);
        for b in nearby
            .into_iter()
            .map(|i| &fauna.beacons.list[i])
            .chain(lures.iter())
        {
            if (b.kind == BeaconKind::Lure && b.body == a.id)
                || (!table.nir && b.kind == BeaconKind::Flower)
            {
                continue;
            }
            // LJ-HUNT: a lure it is drawn to, or one whose strike began on it while lured, does
            // not turn into a repellent when it moves (the lunge): it stays the still light it
            // follows.
            let entranced = b.kind == BeaconKind::Lure
                && b.moving
                && (lured || fauna.animal_by_id(b.body).is_some_and(|o| striking_me(o)));
            let b = &Beacon {
                moving: b.moving && !entranced,
                ..*b
            };
            let (dx, dz) = ring.delta((eye.0, eye.2), (b.x, b.z));
            if dx.abs() > table.light_m || dz.abs() > table.light_m {
                continue;
            }
            let dy = b.y_m - eye.1;
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            if d > table.light_m {
                continue;
            }
            if !b.moving && record.marked(b.x, b.z, tick, cfg.mark_radius_m, ring) {
                continue;
            }
            // FLOWER-FRUIT: a still cyan light draws only up close (`cyan_m`).
            if !b.moving
                && table.cyan_m > 0.0
                && d > table.cyan_m
                && b.kind.class_seen(&cfg, table.nir) == CYAN
            {
                continue;
            }
            let level = received(&cfg, b.contrast_seen(&cfg, daylight, table.nir), d);
            if level >= table.light_min && level > 0.0 {
                let score = if b.moving {
                    level
                } else {
                    level * weight(b.kind)
                };
                if !b.moving && cfg.learn && weight(b.kind) < cfg.expect_min {
                    continue;
                }
                seen.push((score, level, d, *b));
            }
        }
        seen.sort_by(|p, q| q.0.total_cmp(&p.0).then(p.2.total_cmp(&q.2)));
        let (mut still, mut moving): (Option<(f64, Beacon)>, Option<(f64, Beacon)>) = (None, None);
        for &(_, level, d, b) in seen.iter().take(MAX_LIGHT_RAYS) {
            if (b.moving && moving.is_some()) || (!b.moving && still.is_some()) {
                continue;
            }
            let (dx, dz) = ring.delta((eye.0, eye.2), (b.x, b.z));
            let dy = b.y_m - eye.1;
            let clear = d <= 0.0 || {
                let dir = (dx / d, dy / d, dz / d);
                crate::senses::ray_first_hit(view, &TerrainOnly, a.id, eye, dir, d)
                    .is_none_or(|(h, _)| h >= d - v)
            };
            if !clear {
                continue;
            }
            if b.moving {
                moving = Some((level, b));
            } else {
                still = Some((level, b));
            }
        }
        reading.beacon = still.is_some();
        if let Some((level, b)) = still {
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (b.x, b.z));
            reading.beacon_kind = b.kind.index() as u8;
            reading.beacon_level = level;
            reading.beacon_bearing = bearing(a.pose.heading_rad, dx, dz);
            reading.beacon_x = b.x;
            reading.beacon_z = b.z;
            reading.beacon_y = b.y_m;
        } else {
            reading.beacon_level = 0.0;
        }
        match moving {
            Some((level, b)) => {
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (b.x, b.z));
                reading.repel_level = level;
                reading.repel_bearing = bearing(a.pose.heading_rad, dx, dz);
            }
            None => reading.repel_level = 0.0,
        }
        reading.tick = tick.max(1);
    }
    Some(reading)
}

// The old live roster scan, independent of the shared snapshot builder.
fn wide_lures(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<Beacon> {
    let fauna = &fauna.see();
    let c = view.config;
    let v = c.voxel_m;
    let depth = f64::from(c.depth) * v;
    fauna
        .animals
        .iter()
        .filter(|a| {
            a.state != crate::State::Asleep && a.attached.is_none() && a.founder_state.lure > 0.0
        })
        .filter_map(|a| {
            let (x, z, y) = lure_point(&fauna.config, a, v)?;
            let z = if c.topology.wraps_z() {
                c.wrap_m().canon(x, z)?.1
            } else {
                z.clamp(0.0, (depth - 1e-6).max(0.0))
            };
            Some(Beacon {
                kind: BeaconKind::Lure,
                x,
                z,
                y_m: y,
                sky: view.sky_visibility(i64::from(a.site.x), a.site.y, a.site.z),
                power: a.founder_state.lure,
                moving: crate::moved_recently(&fauna.config.predation, a),
                body: a.id,
            })
        })
        .collect()
}
