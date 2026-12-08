//! Startup is checked before any probe can fill a missing cache. Cold controls load
//! only the layers; prepared arms pass through the actual Sim installation/load path.
use std::sync::Arc;

use cubarium_voxel::{Command as Terrain, Config, Material, World};
use cubarium_voxel_fauna::{
    Activity, Command, Fauna, FaunaConfig, Founder, RouteGraph, RouteTerrain, StartingStores,
};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::{saved, Sim, SimConfig};

const V: f64 = 0.25;
const WALKERS: [Founder; 3] = [Founder::Blind, Founder::Browser, Founder::Seedporter];

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.route_clearance_m = 0.0;
    c.route_line_clearance_m = 0.05;
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    c.teachers.route_water_every_s = 0.0;
    for f in Founder::ALL {
        let p = &mut c.founders[f.index()];
        p.active = Activity::Always;
        p.founding_count = 0;
        p.adult_length_m = 0.2;
        p.adult_width_m = 0.2;
        p.adult_height_m = 0.2;
        p.step_up_m = 0.0;
        p.step_down_m = 0.0;
        p.climbs_walls = false;
        p.aquatic = false;
        p.amphibious = None;
        p.glider = None;
        p.wade_height_fraction = 0.1;
        if f != Founder::Bellwing {
            p.flight = None;
        }
    }
    let browser = &mut c.founders[Founder::Browser.index()];
    browser.adult_height_m = 0.6;
    browser.adult_width_m = 0.5;
    browser.step_up_m = 0.5;
    browser.step_down_m = 0.5;
    c.founders[Founder::Seedporter.index()].aquatic = true;
    c
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Terrain::SetMaterial { x, y, z, material });
}

fn fixture(height: u32) -> (World, Flora, Fauna, u32) {
    let ground = if height > 256 { 127 } else { 2 };
    let c = Config {
        width: 12,
        depth: 5,
        height,
        voxel_m: V,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            cells[c.index(x, ground, z)] = Material::Rock;
            if (6..9).contains(&x) {
                cells[c.index(x, ground + 1, z)] = Material::Rock;
            }
            // A low ceiling distinguishes the explicit body heights/widths.
            if (2..5).contains(&x) && (1..4).contains(&z) {
                cells[c.index(x, ground + 2, z)] = Material::Rock;
            }
            if height > 256 {
                cells[c.index(x, 256, z)] = Material::Rock;
            }
        }
    }
    let mut w = World::from_terrain(c, cells).unwrap();
    w.apply(Terrain::AddWater {
        x: 1,
        y: ground + 1,
        z: 2,
        volume_m3: V.powi(3),
    });
    let flora = Flora::new(FloraConfig::default());
    (w, flora, Fauna::new(config()), ground)
}

fn introduce(f: &mut Fauna, w: &World, who: &[Founder]) {
    for &founder in who {
        assert!(
            f.apply(
                w,
                Command::IntroduceFounder {
                    x: 10,
                    z: 2,
                    founder,
                    stores: StartingStores::FULL,
                    heading_rad: 0.0,
                }
            ),
            "fixture introduction: {}",
            founder.name()
        );
    }
}

fn install(w: World, flora: Flora, f: Fauna) -> Sim {
    Sim::new(
        w,
        flora,
        f,
        SimConfig {
            threads: 1,
            overlap: false,
            water_every: 1,
        },
        None,
    )
}

fn decode(w: &World, flora: &Flora, f: &Fauna) -> (World, Flora, Fauna) {
    saved::decode(
        &w.save(),
        &cubarium_voxel_flora::snapshot::encode(flora),
        &f.save(),
        &[],
    )
    .unwrap()
}

fn graph(f: &mut Fauna, w: &World, who: Founder) -> Arc<RouteGraph> {
    f.probe_routes(&w.view(), who)
}

fn oracle(f: &Fauna, w: &World, who: Founder) -> RouteGraph {
    let c = f.config();
    let view = w.view();
    let view = if who.passes_doors() {
        view.doors_open()
    } else {
        view
    };
    let terrain = RouteTerrain::oracle_for_walking(
        &view,
        c.founder(who),
        c.route_clearance_m,
        c.route_line_clearance_m,
    );
    let mut keep = Vec::new();
    terrain.wadeable(&view, &mut keep);
    terrain.graph(&keep)
}

fn same(a: &RouteGraph, b: &RouteGraph, context: &str) {
    assert_eq!(a.differs_from(b), None, "{context}");
    assert_eq!(b.differs_from(a), None, "{context}: reverse");
    // Compare actual route costs by face, independent of cache-local node numbers.
    for from in a.nodes() {
        let other = b.face(a.faces[from]).unwrap();
        let costs = |g: &RouteGraph, node| {
            let mut rows: Vec<_> = g
                .distances(node, u32::MAX)
                .into_iter()
                .map(|(n, d)| {
                    let s = g.faces[n];
                    ((s.x, s.y, s.z), d)
                })
                .collect();
            rows.sort_unstable();
            rows
        };
        assert_eq!(costs(a, from), costs(b, other), "{context}: route costs");
    }
}

#[test]
fn startup_prepares_the_present_lineage_set_once() {
    for height in [16, 128, 260] {
        let (w, flora, mut f, _) = fixture(height);
        // One absent lineage, one anchored lineage, one duplicate body and one flyer.
        let present: Vec<_> = Founder::ALL
            .into_iter()
            // RS-SEAMS: a counted lineage (the rimling) never has a body.
            .filter(|&f| f != Founder::Loftstrider && f != Founder::Colony && !cubarium_voxel_fauna::FounderPhysiology::frozen(f).counted())
            .collect();
        introduce(&mut f, &w, &present);
        introduce(&mut f, &w, &[Founder::Blind]);
        let id = f
            .animals()
            .iter()
            .find(|a| a.founder == Some(Founder::Lanternjaw))
            .unwrap()
            .id;
        f.body_mut(id).anchor = Some(cubarium_voxel_fauna::Anchor {
            host: cubarium_voxel_fauna::larva::LarvaHost::Stand(1),
        });
        for other in [Founder::Browser, Founder::Seedporter] {
            assert!(
                oracle(&f, &w, Founder::Blind)
                    .differs_from(&oracle(&f, &w, other))
                    .is_some(),
                "fixture: body/step and swim parameters distinguish the walking graphs"
            );
        }
        let expected = present
            .iter()
            .filter(|&&f| f != Founder::Bellwing && f != Founder::Lanternjaw)
            .count() as u64;
        let mut cold = f.clone();
        let before = f.animals().to_vec();
        let mut sim = install(w, flora, f);
        assert_eq!(sim.world().tick(), 0);
        assert_eq!(sim.fauna().tick(), 0);
        assert_eq!(
            sim.fauna().animals(),
            before,
            "preparation changes no saved animal state"
        );
        assert_eq!(
            sim.fauna().route_stats().terrain_builds,
            expected,
            "present walking lineages only, once each"
        );
        sim.with_layers_mut(|w, _, ready| {
            ready.prepare_routes(&w.view(), 1);
            assert_eq!(
                ready.route_stats().terrain_builds,
                expected,
                "second preparation reuses every graph"
            );
            for &who in &present {
                if who == Founder::Bellwing || who == Founder::Lanternjaw {
                    continue;
                }
                let got = graph(ready, w, who);
                same(&got, &graph(&mut cold, w, who), who.name());
                same(&got, &oracle(ready, w, who), who.name());
            }
            assert_eq!(
                ready.route_stats().terrain_builds,
                expected,
                "first use adds no builds"
            );
        });
    }
}

#[test]
fn startup_handles_empty_and_flyer_only_worlds_on_founding_and_load() {
    for height in [8, 128, 260] {
        for who in [&[][..], &[Founder::Bellwing][..]] {
            let (w, flora, mut f, _) = fixture(height);
            introduce(&mut f, &w, who);
            let mut sim = install(w, flora, f);
            for _ in 0..2 {
                assert_eq!(sim.fauna().animals().len(), who.len());
                assert_eq!(
                    sim.fauna().route_stats().terrain_builds,
                    0,
                    "no walking lineage"
                );
                let (w, flora, f) = sim.layers();
                let (w, flora, f) = decode(w, flora, f);
                sim = install(w, flora, f);
            }
        }
    }
}

#[test]
fn startup_graphs_follow_each_edit_before_first_use() {
    for edit in ["dig", "build", "door", "water"] {
        let (w, flora, mut f, ground) = fixture(260);
        introduce(&mut f, &w, &WALKERS);
        let before: Vec<_> = WALKERS.iter().map(|&who| oracle(&f, &w, who)).collect();
        let mut cold = Fauna::load(&f.save()).unwrap();
        let mut ready = install(w, flora, f);
        ready.with_layers_mut(|w, _, ready| {
            match edit {
                "dig" => set(w, 10, ground, 2, Material::Air),
                "build" => set(w, 10, ground + 1, 2, Material::Rock),
                "door" => set(w, 10, ground + 1, 2, Material::Door),
                "water" => {
                    w.apply(Terrain::AddWater {
                        x: 10,
                        y: ground + 1,
                        z: 2,
                        volume_m3: V.powi(3),
                    });
                }
                _ => unreachable!(),
            }
            // No water step disperses the deliberately flooded crossing. A live tick reads
            // a new clock pair; the terrain cases must also invalidate by edit version.
            w.advance_tick();
            let mut changed = false;
            for (i, who) in WALKERS.into_iter().enumerate() {
                let want = oracle(&cold, w, who);
                changed |= before[i].differs_from(&want).is_some();
                let got = graph(ready, w, who);
                same(&got, &want, &format!("{edit}: {}", who.name()));
                same(&got, &graph(&mut cold, w, who), "cold first use after edit");
            }
            assert!(
                changed,
                "fixture: {edit} must actually change a route graph"
            );
        });
    }
}

#[test]
fn prepared_save_load_rebuilds_once_and_keeps_route_answers() {
    for height in [16, 128, 260] {
        let (w, flora, mut f, ground) = fixture(height);
        introduce(&mut f, &w, &WALKERS);
        // Keep a never-prepared save as the independent load control.
        let (cw, cf, cold) = decode(&w, &flora, &f);
        let sim = install(w, flora, f);
        let (w, flora, f) = sim.layers();
        let (w, flora, f) = decode(w, flora, f);
        assert_eq!(
            f.route_stats().terrain_builds,
            0,
            "graphs are session state"
        );
        let mut loaded = install(w, flora, f);
        assert_eq!(
            loaded.fauna().route_stats().terrain_builds,
            WALKERS.len() as u64,
            "load prepares each lineage once"
        );
        let mut control = install(cw, cf, cold);
        for edit in [false, true] {
            for sim in [&mut loaded, &mut control] {
                sim.with_layers_mut(|w, _, f| {
                    if edit {
                        set(w, 10, ground + 1, 2, Material::Rock);
                    }
                    w.advance_tick();
                    for who in WALKERS {
                        let got = graph(f, w, who);
                        same(
                            &got,
                            &oracle(f, w, who),
                            "after load, including a later build",
                        );
                    }
                });
            }
            let (w, _, f) = control.layers();
            let mut cold = Fauna::load(&f.save()).unwrap();
            for who in WALKERS {
                let a = graph(&mut cold, w, who);
                let b = loaded.with_layers_mut(|w, _, f| graph(f, w, who));
                same(&a, &b, "prepared-save and never-prepared-save routes");
            }
            if !edit {
                assert_eq!(
                    loaded.fauna().route_stats().terrain_builds,
                    WALKERS.len() as u64,
                    "first loaded use does not duplicate construction"
                );
            }
        }
        // The node query itself is part of the save/load contract.
        let site = Site {
            x: 10,
            y: ground + 1,
            z: 2,
        };
        let a = loaded.with_layers_mut(|w, _, f| graph(f, w, Founder::Browser));
        let b = control.with_layers_mut(|w, _, f| graph(f, w, Founder::Browser));
        assert_eq!(a.component_of(site), b.component_of(site));
    }
}
