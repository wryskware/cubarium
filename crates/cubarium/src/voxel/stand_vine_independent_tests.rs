//! Plain vine cells at version boundaries, against a fresh whole stamp.
use super::*;
use crate::sink::gpu::pack_timer;
use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Ground, Site, SpurPhase, VineSeed};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const DIMS: (u32, u32, u32) = (32, 12, 12);
type Pos = (u32, u32, u32);

fn plot(topology: Topology) -> (World, Flora) {
    let (width, height, depth) = DIMS;
    let world = World::empty(Config { width, height, depth, topology, seed: 71, ..Config::default() });
    let flora = Flora::new(FloraConfig { voxel_m: world.config().voxel_m, ..Default::default() });
    (world, flora)
}

fn set(world: &mut World, (x, y, z): Pos, material: Material) {
    world.apply(Command::SetMaterial { x: x.into(), y, z, material });
}

fn rock(world: &mut World, f: Face) {
    set(world, (f.x, f.y, f.z), Material::Rock);
}

fn seed(world: &World, flora: &mut Flora, root: Site, first: Face) -> u64 {
    flora.seed_vine(world, VineSeed { root, first, reserve: 1.0, lineage: None })
        .expect("fixture: supported root and open face")
}

fn stands(incremental: bool) -> Stands {
    let (w, h, d) = DIMS;
    let mut s = Stands::empty(w, h, d);
    s.set_incremental(incremental);
    s.track_owners();
    s.set_emission(true);
    s.set_foliage_fade_s(0.0);
    s
}

#[derive(Debug, PartialEq)]
struct Resolved {
    part: Part,
    style: Option<Style>,
    emission: Option<[f32; 3]>,
    whole_emission: bool,
    owner: Option<u64>,
}

fn resolved(s: &Stands, (x, y, z): Pos) -> Resolved {
    let part = s.at(x.into(), y.into(), z);
    // The style slot is local to a rebuild. Compare the part and the style it names.
    let kind = match part {
        Part::None => Part::None,
        Part::Trunk(_) => Part::Trunk(0),
        Part::Crown { heart, .. } => Part::Crown { style: 0, heart },
        Part::Sprout(_) => Part::Sprout(0),
        Part::Log(_) => Part::Log(0),
        Part::Litter(_) => Part::Litter(0),
        Part::Carrion(_) => Part::Carrion(0),
        Part::Film(_) => Part::Film(0),
    };
    Resolved {
        part: kind,
        style: s.style(part),
        emission: s.emission(part),
        whole_emission: s.emits_whole(part),
        owner: s.owner_id(x.into(), y, z),
    }
}

fn compare(s: &Stands, whole: &Stands, what: &str) {
    let (w, h, d) = DIMS;
    for z in 0..d {
        for x in 0..w {
            for y in 0..h {
                let p = (x, y, z);
                assert_eq!(resolved(s, p), resolved(whole, p), "{what} at {p:?}");
            }
        }
    }
    // Stands::stamped specifies membership, with no ordering guarantee.
    let mut got: Vec<_> = s.stamped().collect();
    let mut expected: Vec<_> = whole.stamped().collect();
    got.sort_unstable();
    expected.sort_unstable();
    assert_eq!(got, expected, "{what}: stamped indices, including multiplicity");
}

fn draw(face: Face) -> FaceDraw {
    FaceDraw { face, owner: 1, leafiness: 1.0, rooted: false, dormant: false, spur: SpurPhase::Bare }
}

#[test]
fn vine_versions_equal_whole_stamps_at_both_seams() {
    for topology in [Topology::Ring, Topology::Torus] {
        let (mut world, mut flora) = plot(topology);
        let z = if topology == Topology::Torus { 11 } else { 4 };
        let seam = (0, 3, z);
        let low = Face::new(31, 3, z, FaceDir::PosX);
        let high = Face::new(0, 3, (z + 1) % DIMS.2, FaceDir::NegZ);
        let base = Face::new(8, 3, 6, FaceDir::NegZ);
        let runner = Face { y: 4, ..base };
        let floor = Site { x: 0, y: 2, z };
        let lip = Site { x: high.x, y: high.y, z: high.z };
        for f in [low, high, base, runner] {
            rock(&mut world, f);
        }
        for (x, y, z) in [(floor.x, floor.y, floor.z), (8, 2, 5)] {
            set(&mut world, (x, y, z), Material::Soil);
        }
        seed(&world, &mut flora, floor, low);
        seed(&world, &mut flora, lip, high);
        let vine = seed(&world, &mut flora, Site { x: 8, y: 2, z: 5 }, base);
        let epoch = Instant::now();
        let mut inc = stands(true);
        let mut ground = Vec::new();
        let mut override_draws = None;
        let mut rng = 71u32;
        let mut stand = None;
        for version in 0..30 {
            let mut touched = None;
            match version {
                1 => assert!(flora.cover_face(&world, vine, runner, 0.0)),
                2 => assert!(flora.set_spur(high, SpurPhase::Flower, 1.0)),
                3 => assert!(flora.set_spur(low, SpurPhase::Fruit, 1.0)),
                4 => {
                    set(&mut world, seam, Material::Rock);
                    touched = Some(seam);
                }
                5 => {
                    assert!(flora.set_spur(high, SpurPhase::Fruit, 1.0));
                    set(&mut world, seam, Material::Air);
                    touched = Some(seam);
                }
                6 => {
                    assert_eq!(flora.clear_vines_at(lip), 1);
                    set(&mut world, (high.x, high.y, high.z), Material::Air);
                    touched = Some((high.x, high.y, high.z));
                }
                7 => {
                    let mut film = Ground::new(floor, 0.0);
                    film.film = flora.config().film_capacity_per_m2 * world.config().voxel_m.powi(2);
                    ground.push(film);
                }
                8 => ground.clear(),
                9 => override_draws = Some(vec![draw(low), draw(base), draw(runner)]),
                10..=16 => {
                    rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                    let faces = override_draws.as_mut().unwrap();
                    match version {
                        10 => faces[2].dormant = true,
                        11 => faces[2].dormant = false,
                        12 => { faces.remove(1); }
                        13..=16 => {
                            let i = (rng >> 16) as usize % faces.len();
                            faces[i].leafiness = if rng & 1 == 0 { 1.0 } else { 0.0 };
                            faces[i].spur = if rng & 2 == 0 { SpurPhase::Flower } else { SpurPhase::Bud };
                        }
                        _ => unreachable!(),
                    }
                }
                17 => override_draws = None,
                18 => {
                    let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
                    flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).unwrap();
                    inc.reset_incremental();
                }
                19 => {
                    // Two edits are made before posting either one to the consumer.
                    assert!(flora.set_spur(base, SpurPhase::Flower, 1.0));
                    assert!(flora.set_spur(runner, SpurPhase::Fruit, 1.0));
                }
                20 => inc.set_vine_cells(false),
                21 => inc.set_vine_cells(true),
                22 => assert_eq!(flora.clear_vines_at(floor), 1),
                24 => {
                    seed(&world, &mut flora, floor, low);
                    let species = Species::Bloomcrown;
                    let wood = flora.config().species(species).wood_max;
                    assert!(flora.apply(&world, cubarium_voxel_flora::Command::SeedOnFace {
                        site: floor, species, wood,
                    }));
                    stand = Some(flora.view().stands[0].id);
                }
                25 => assert!(flora.set_spur(low, SpurPhase::Flower, 1.0)),
                26 => flora.remove_stand(&world, stand.unwrap()).unwrap(),
                27 => {
                    // The override interface can receive two draws of the same face.
                    // At equal kinds, whole stamping takes the first draw.
                    override_draws = Some(vec![draw(low), FaceDraw { spur: SpurPhase::Flower, ..draw(low) }]);
                }
                28 => override_draws.as_mut().unwrap().reverse(),
                29 => override_draws = None,
                _ => {}
            }
            let now = epoch + Duration::from_secs(24 * version);
            inc.set_film_now(Some(now));
            inc.set_cover_draws(override_draws.clone());
            inc.terrain_flipped(touched);
            let f = FloraView { ground: &ground, ..flora.view() };
            let mut whole = stands(false);
            whole.set_film_now(Some(now));
            whole.set_vine_cells(version != 20);
            whole.set_cover_draws(override_draws.clone());
            inc.rebuild(&world.view(), f);
            whole.rebuild(&world.view(), f);
            compare(&inc, &whole, &format!("{topology:?} version {version}"));
            // Hand-worked overlap: the -z face wins until removed, and an actual
            // floor mark outranks the surviving vine. Neither plant owns the cell.
            let at = resolved(&inc, seam);
            assert_eq!(at.owner, if (24..=25).contains(&version) { stand } else { None });
            match version {
                0 => assert_eq!(at.part, Part::Crown { style: 0, heart: false }),
                2 | 3 => assert!(at.emission.is_some(), "{topology:?}: the flower still wins"),
                4 | 20 | 22 | 23 => assert_eq!(at.part, Part::None),
                5 | 6 => assert_eq!((at.part, at.emission), (Part::Crown { style: 0, heart: true }, None)),
                7 => assert_eq!(at.part, Part::Film(0)),
                26 | 28 | 29 => assert!(at.emission.is_some(), "{topology:?}: the flower is exposed"),
                27 => assert_eq!((at.part, at.emission), (Part::Crown { style: 0, heart: false }, None)),
                _ => {}
            }
        }
    }
}

fn work(s: &mut Stands, world: &World, flora: &Flora, expected_cells: &[Pos], expected_counts: (u32, u32, u32)) {
    pack_timer::start();
    s.rebuild(&world.view(), flora.view());
    let expected: BTreeSet<_> = expected_cells.iter().copied().collect();
    assert_eq!(s.dirty().iter().map(|&i| s.xyz(i)).collect::<BTreeSet<_>>(), expected);
    assert_eq!(s.dirty().len(), expected.len());
    if pack_timer::enabled() {
        let phases = pack_timer::phases();
        let counter = |key| phases.iter().find(|(name, _)| *name == key).unwrap().1;
        let (restamps, stamped, resolved) = expected_counts;
        assert_eq!((counter("#vine restamps"), counter("#vine cells"), counter("#resolved cells")),
            (f64::from(restamps), f64::from(stamped), f64::from(resolved)));
    }
}

#[test]
fn vine_work_scales_with_changed_winners() {
    for untouched in [1, 17] {
        let (mut world, flora) = plot(Topology::Ring);
        let mut s = stands(true);
        let mut faces = Vec::new();
        for x in 0..untouched + 2 {
            let f = Face::new(x, 3, 6, FaceDir::NegZ);
            rock(&mut world, f);
            faces.push(draw(f));
        }
        let loser = Face::new(31, 3, 5, FaceDir::PosX);
        rock(&mut world, loser);
        faces.push(draw(loser));
        s.set_cover_draws(Some(faces.clone()));
        s.rebuild(&world.view(), flora.view());
        work(&mut s, &world, &flora, &[], (0, 0, 0));

        faces.last_mut().unwrap().spur = SpurPhase::Flower;
        s.set_cover_draws(Some(faces.clone()));
        work(&mut s, &world, &flora, &[], (0, 0, 0));

        faces[0].spur = SpurPhase::Fruit;
        faces[1].leafiness = 0.0;
        s.set_cover_draws(Some(faces.clone()));
        work(&mut s, &world, &flora, &[(0, 3, 5), (1, 3, 5)], (1, 2, 2));

        faces.remove(0);
        s.set_cover_draws(Some(faces));
        work(&mut s, &world, &flora, &[(0, 3, 5)], (1, 1, 1));
        work(&mut s, &world, &flora, &[], (0, 0, 0));
    }
}

#[test]
fn vine_stamp_restyle_reaches_the_unchanged_flower() {
    let (mut world, flora) = plot(Topology::Ring);
    let flower = Face::new(7, 3, 6, FaceDir::NegZ);
    let distant = Face::new(23, 3, 6, FaceDir::NegZ);
    rock(&mut world, flower);
    rock(&mut world, distant);
    let mut draws = vec![FaceDraw { spur: SpurPhase::Flower, ..draw(flower) }, draw(distant)];
    let mut inc = stands(true);
    inc.set_emission(false);
    inc.set_cover_draws(Some(draws.clone()));
    inc.rebuild(&world.view(), flora.view());
    assert_eq!(resolved(&inc, (7, 3, 5)).emission, None, "initially unlit");

    // The emission setting applies to the next rebuild. The far-face edit makes
    // this a cover update even on the old path that restamped the entire cover.
    inc.set_emission(true);
    draws[1].spur = SpurPhase::Fruit;
    inc.set_cover_draws(Some(draws.clone()));
    inc.rebuild(&world.view(), flora.view());

    let mut whole = stands(false);
    whole.set_cover_draws(Some(draws));
    whole.rebuild(&world.view(), flora.view());
    assert!(resolved(&whole, (7, 3, 5)).emission.is_some(), "fixture: a lit flower");
    compare(&inc, &whole, "turn on emission while editing a remote face");
}
