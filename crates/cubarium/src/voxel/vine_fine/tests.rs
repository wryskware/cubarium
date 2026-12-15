use super::*;
use cubarium_voxel::Topology;
use cubarium_voxel_flora::SpurPhase;
use rayon::prelude::*;

fn config() -> Config {
    Config {
        width: 32,
        height: 16,
        depth: 32,
        soil_hold_deg: 0.0,
        ..Config::default()
    }
}
fn face(x: u32, z: u32, dir: FaceDir) -> Input {
    Input {
        draw: FaceDraw {
            face: Face::new(x, 6, z, dir),
            owner: 9,
            leafiness: 0.5,
            rooted: true,
            dormant: false,
            spur: SpurPhase::Bare,
        },
        parent: None,
        distance: 0,
        lip_root: false,
    }
}
fn line_wall() -> Vec<Input> {
    (2..25)
        .map(|x| {
            let mut f = face(x, 5, FaceDir::PosZ);
            if x > 2 {
                f.parent = Some(face(x - 1, 5, FaceDir::PosZ).draw.face);
                f.distance = x - 2;
                f.draw.rooted = false;
            }
            f
        })
        .collect()
}
#[test]
fn storage_order_and_parallel_slices_agree() {
    let w = config();
    let inputs = line_wall();
    let solid = |p: Cell| p[2] <= 5;
    let bake = |v: Vec<Input>| Wall::new(&w, v).cubes(&Look::default(), solid);
    let whole = bake(inputs.clone());
    assert_eq!(whole, bake(inputs.iter().rev().copied().collect()));
    for n in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap();
        let parts: Vec<_> = pool.install(|| {
            (0..4)
                .into_par_iter()
                .map(|part| {
                    let lo = part * 8;
                    let local = inputs
                        .iter()
                        .copied()
                        .filter(|i| (lo - HALO..lo + 8 + HALO).contains(&(i.draw.face.x as i32)))
                        .collect();
                    bake(local)
                        .into_iter()
                        .filter(|(p, _)| (lo..lo + 8).contains(&p[0].div_euclid(8)))
                        .collect::<Vec<_>>()
                })
                .collect()
        });
        assert_eq!(whole, parts.into_iter().flatten().collect());
    }
}
#[test]
fn changing_one_face_preserves_distant_cubes() {
    let w = config();
    let mut inputs = line_wall();
    let outside = |v: &[Input]| {
        Wall::new(&w, v.iter().copied())
            .cubes(&Look::default(), |p| p[2] <= 5)
            .into_iter()
            .filter(|(p, _)| (p[0] / 8 - 12).abs() > HALO)
            .collect::<Vec<_>>()
    };
    let before = outside(&inputs);
    assert!(!before.is_empty());
    inputs.retain(|i| i.draw.face.x != 12);
    assert_eq!(before, outside(&inputs));
}
#[test]
fn runners_join_across_the_ring_and_both_torus_laps() {
    for (topology, axis, dir) in [
        (Topology::Ring, 0, FaceDir::PosZ),
        (Topology::Torus, 0, FaceDir::PosZ),
        (Topology::Torus, 2, FaceDir::PosX),
    ] {
        let w = Config {
            topology,
            ..config()
        };
        let make = |t| {
            if axis == 0 {
                face(t, 5, dir)
            } else {
                face(5, t, dir)
            }
        };
        let mut a = make(31);
        let mut b = make(0);
        b.parent = Some(a.draw.face);
        b.distance = 1;
        a.draw.dormant = true;
        b.draw.dormant = true;
        let bake = |a, b| Wall::new(&w, [a, b]).cubes(&Look::default(), |_| false);
        let leafy = |mut a: Input, mut b: Input| {
            a.draw.dormant = false;
            b.draw.dormant = false;
            bake(a, b)
        };
        let first_leafy = leafy(a, b);
        let got = bake(a, b);
        assert!(got.keys().any(|p| p[axis] == 255 && {
            let mut across = *p;
            across[axis] = 0;
            got.contains_key(&across)
        }));
        let shift = |f: &mut Face| if axis == 0 { f.x += 32 } else { f.z += 32 };
        shift(&mut a.draw.face);
        shift(&mut b.draw.face);
        shift(b.parent.as_mut().unwrap());
        assert_eq!(got, bake(a, b));
        a.draw.dormant = false;
        b.draw.dormant = false;
        let shifted = bake(a, b);
        assert_eq!(first_leafy, shifted);
        let wall = Wall::new(&w, [a, b]);
        assert!(shifted.values().any(|c| c.1.is_foliage()));
        for item in wall.faces.values() {
            assert!(item.draw.face.x < 32 && item.draw.face.z < 32);
        }
    }
}
#[test]
fn bare_is_only_wood_and_leaf_out_is_monotone_to_half() {
    let w = config();
    let inputs = line_wall();
    let mut previous = std::collections::BTreeSet::new();
    for leaf in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0] {
        let wall = Wall::new(
            &w,
            inputs.iter().copied().map(|mut i| {
                i.draw.leafiness = leaf;
                i
            }),
        );
        let c = wall.cubes(&Look::default(), |p| p[2] <= 5);
        let leaves = c
            .iter()
            .filter(|(_, v)| v.1.is_foliage())
            .map(|(p, _)| *p)
            .collect();
        if leaf == 0.0 {
            assert!(!c.is_empty());
            assert!(
                c.values()
                    .all(|v| matches!(v.1, Tone::OldRunner | Tone::Runner | Tone::Node))
            );
        }
        if leaf > 0.5 {
            assert_eq!(previous, leaves);
        }
        assert!(previous.is_subset(&leaves));
        previous = leaves;
    }
    assert!(!previous.is_empty());
}
#[test]
fn rock_is_excluded_and_bare_wall_spill_is_shallow() {
    let w = config();
    let f = face(8, 5, FaceDir::PosZ);
    let solid = |p: Cell| p[2] <= 5 || p == [9, 6, 6];
    for (p, _) in Wall::new(&w, [f]).cubes(&Look::default(), solid) {
        assert!(!solid(p.map(|v| v.div_euclid(8))));
        let (i, j, k) = (p[0] - 64, p[1] - 48, p[2] - 48);
        if !(0..8).contains(&i) || !(0..8).contains(&j) {
            assert!(
                (-2..10).contains(&i) && (-2..10).contains(&j) && k < 2,
                "{p:?}"
            );
        }
    }
}
#[test]
fn shared_front_voxel_is_the_existing_plain_cell_including_its_accent() {
    let w = config();
    let a = face(6, 5, FaceDir::PosZ);
    let mut b = face(5, 6, FaceDir::PosX);
    b.draw.spur = SpurPhase::Fruit;
    let plain = Wall::new(&w, [a, b]).plain(|_| None);
    assert_eq!(plain, vine::cells(&[a.draw, b.draw], &w, |_| None));
    assert_eq!(plain.len(), 1);
    assert_eq!(plain[0].accent, Accent::Fruit);
    assert_eq!([plain[0].x, plain[0].y, plain[0].z], [6, 6, 6]);
}

#[test]
fn the_ball_mask_preserves_undrawn_child_weights() {
    // FRUIT-BUNCH: a leaf cell (an accent is held to its fill: the test below).
    let [_, quarter, half] = levels([([0, 0, 0], Tone::Leaf)]);
    assert_eq!(quarter.grid.cover, vec![1.0 / 8.0]);
    assert_eq!(quarter.drawn, vec![true]);
    assert_eq!(half.grid.cover, vec![1.0 / 64.0]);
    assert_eq!(half.grid.colour, vec![Tone::Leaf as u16]);
    assert_eq!(half.drawn, vec![false]);
}

/// **FRUIT-BUNCH: a coarser level keeps a bead block about its size.** A 4 × 4 × 4 block of
/// beads one finest cell off the quarter grid spans 3 × 3 × 3 quarter cells, each filled
/// 1/2 or 1 along each axis: the ball rule alone draws all 27 (3.4 times its volume), held to
/// half full only the 7 with at most one half axis (56 finest cells of its 64). On the half
/// grid one finest cell off it fills one half cell 27/64 and the rest at most 9/64: one cell.
/// A lone bead is gone at both. A leaf block is drawn by the ball alone: all 27 quarter
/// cells, and the 4 half cells with at most one axis on the cell whose only finest row there
/// (4) is an outer one.
#[test]
fn a_coarse_level_keeps_a_bead_block_about_its_size() {
    let block = |tone: Tone| -> Vec<(Cell, Tone)> {
        (1..5).flat_map(|x| (1..5).flat_map(move |y| (1..5).map(move |z| ([x, y, z], tone)))).collect()
    };
    let drawn = |l: &VineLevel| l.drawn.iter().filter(|&&d| d).count();
    let [_, quarter, half] = levels(block(Tone::Bead));
    assert_eq!(drawn(&quarter), 7, "quarter level: the cells at least half full");
    assert_eq!(drawn(&half), 1, "half level: the one cell a quarter full");
    let [_, quarter, half] = levels(block(Tone::Leaf));
    assert_eq!((drawn(&quarter), drawn(&half)), (27, 4), "leaves keep the ball rule");
    let [_, quarter, half] = levels([([0, 0, 0], Tone::Bead)]);
    assert_eq!((drawn(&quarter), drawn(&half)), (0, 0), "a lone bead is too small for a coarse cell");
}

/// **FRUIT-BUNCH: a bunch is drawn on the face that holds one, and nowhere else.** A patch of
/// faces, one in fruit and one in flower, the rest bare: every bead is the fruiting face's and
/// every bell the flowering face's; with every face bare there are none.
#[test]
fn a_bunch_is_drawn_where_the_sim_holds_one() {
    let w = config();
    // A wall of 4 × 4 faces looking along +z at z = 5.
    let mut faces: Vec<_> = (4..8)
        .flat_map(|x| (3..7).map(move |y| {
            let mut f = face(x, 5, FaceDir::PosZ);
            f.draw.face = Face::new(x, y, 5, FaceDir::PosZ);
            f
        }))
        .collect();
    let solid = |p: Cell| p[2] <= 5;
    let bare = Wall::new(&w, faces.clone()).cubes(&Look::default(), solid);
    assert!(!bare.values().any(|v| v.1.is_accent()), "bare faces: no bunch");
    faces[5].draw.spur = SpurPhase::Fruit;
    faces[10].draw.spur = SpurPhase::Flower;
    let (fruit, flower) = (faces[5].draw.face, faces[10].draw.face);
    let cubes = Wall::new(&w, faces).cubes(&Look::default(), solid);
    assert!(cubes.values().any(|v| v.1 == Tone::Bead), "the fruiting face draws beads");
    assert!(cubes.values().any(|v| v.1 == Tone::Bell), "the flowering face draws bells");
    for (p, (f, tone)) in &cubes {
        match tone {
            Tone::Bead => assert_eq!(*f, fruit, "bead at {p:?} is the fruiting face's"),
            Tone::Bell => assert_eq!(*f, flower, "bell at {p:?} is the flowering face's"),
            _ => {}
        }
    }
}

#[test]
fn spurs_go_bare_except_for_retained_fruit() {
    let w = config();
    for (spur, dormant, expected) in [
        (SpurPhase::Bud, false, Some(Tone::Bell)),
        (SpurPhase::Flower, false, Some(Tone::Tip)),
        (SpurPhase::Fruit, true, Some(Tone::Bead)),
        (SpurPhase::Flower, true, None),
    ] {
        let mut f = face(8, 5, FaceDir::PosZ);
        f.draw.spur = spur;
        f.draw.dormant = dormant;
        f.draw.leafiness = 0.0;
        let c = Wall::new(&w, [f]).cubes(&Look::default(), |p| p[2] <= 5);
        if let Some(tone) = expected {
            assert!(c.values().any(|v| v.1 == tone));
        } else {
            assert!(
                c.values()
                    .all(|v| matches!(v.1, Tone::Node | Tone::Runner | Tone::OldRunner))
            );
        }
    }
}

#[test]
fn runner_nodes_connect_round_convex_and_concave_edges_and_over_a_tread() {
    let w = config();
    let a = face(5, 5, FaceDir::PosZ);
    for mut b in [face(5, 5, FaceDir::PosX), face(4, 6, FaceDir::PosX), {
        let mut upper = face(5, 4, FaceDir::PosZ);
        upper.draw.face.y += 1;
        upper
    }] {
        let mut a = a;
        a.draw.dormant = true;
        b.draw.dormant = true;
        b.distance = 1;
        b.parent = Some(a.draw.face);
        b.draw.rooted = false;
        let rock = [location(a.draw.face), location(b.draw.face)];
        let c = Wall::new(&w, [a, b]).cubes(&Look::default(), |p| rock.contains(&p));
        let nodes: Vec<_> = c
            .iter()
            .filter(|(_, (_, t))| *t == Tone::Node)
            .map(|(p, _)| *p)
            .collect();
        assert_eq!(nodes.len(), 2);
        let mut seen = std::collections::BTreeSet::from([nodes[0]]);
        let mut stack = vec![nodes[0]];
        while let Some(p) = stack.pop() {
            for axis in 0..3 {
                for d in [-1, 1] {
                    let mut q = p;
                    q[axis] += d;
                    if c.contains_key(&q) && seen.insert(q) {
                        stack.push(q);
                    }
                }
            }
        }
        assert!(
            seen.contains(&nodes[1]),
            "{:?} to {:?}",
            a.draw.face,
            b.draw.face
        );
        assert!(c.keys().all(|p| !rock.contains(&p.map(|x| x / 8))));
    }
}

#[test]
fn live_parent_and_private_cold_walk_agree_without_changing_saved_records() {
    use cubarium_voxel::{CellEdit, Material, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed, snapshot};
    let w = config();
    let mut world = World::empty(w.clone());
    world.apply_batch(&[
        CellEdit {
            x: 8,
            y: 3,
            z: 4,
            material: Material::Soil,
        },
        CellEdit {
            x: 8,
            y: 4,
            z: 5,
            material: Material::Rock,
        },
        CellEdit {
            x: 8,
            y: 5,
            z: 5,
            material: Material::Rock,
        },
    ]);
    let first = Face::new(8, 4, 5, FaceDir::NegZ);
    let child = Face::new(8, 5, 5, FaceDir::NegZ);
    let mut flora = Flora::new(FloraConfig::default());
    let id = flora
        .seed_vine(
            &world,
            VineSeed {
                root: Site { x: 8, y: 3, z: 4 },
                first,
                reserve: 1.0,
                lineage: None,
            },
        )
        .unwrap();
    assert!(flora.cover_face(&world, id, child, 0.5));
    let live = flora
        .view()
        .cover
        .runner_draws()
        .find(|(d, _)| d.face == child)
        .unwrap();
    assert_eq!(live.1, Some((Some(first), 1)));
    let picture = cubarium_voxel_flora::RenderCover::default().read(&flora);
    assert_eq!(
        picture.runner_draws().find(|(d, _)| d.face == child),
        Some(live)
    );
    let saved = snapshot::encode(&flora);
    let cold = snapshot::decode_in_world(&saved, &world).unwrap();
    let before = snapshot::encode(&cold);
    let restored = cold.view().cover.restored_runner_draws(&w, cold.config());
    assert!(restored.contains(&(live.0, Some(first), 1)));
    assert_eq!(before, snapshot::encode(&cold));
}

#[test]
fn rock_edits_and_moved_roots_invalidate_only_their_old_and_new_halos() {
    use cubarium_voxel::{CellEdit, Material, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed};
    let c = Config {
        width: 96,
        soil_hold_deg: 0.0,
        ..config()
    };
    let mut world = World::empty(c.clone());
    let mut flora = Flora::new(FloraConfig::default());
    let root = |x| Site { x, y: 3, z: 4 };
    let seed = |x| VineSeed {
        root: root(x),
        first: Face::new(x, 4, 5, FaceDir::NegZ),
        reserve: 1.,
        lineage: None,
    };
    for x in [8, 40, 72] {
        world.apply_batch(&[
            CellEdit {
                x,
                y: 3,
                z: 4,
                material: Material::Soil,
            },
            CellEdit {
                x,
                y: 4,
                z: 5,
                material: Material::Rock,
            },
        ]);
    }
    for x in [8, 40] {
        flora.seed_vine(&world, seed(x)).unwrap();
    }
    let mut feed = live::Publisher::default();
    feed.update(&world.view(), flora.view(), false, true, &[]);
    let old = feed.source.clone().unwrap();
    let near = [1, 0, 0];
    let far = [5, 0, 0];
    assert!(!old.bake(near, 0).is_empty());
    world.apply_batch(&[CellEdit {
        x: 9,
        y: 4,
        z: 4,
        material: Material::Rock,
    }]);
    feed.update(
        &world.view(),
        flora.view(),
        true,
        false,
        &[9 + c.width * (4 + c.height * 4)],
    );
    let edited = feed.source.clone().unwrap();
    assert_ne!(old.bricks[&near], edited.bricks[&near]);
    assert_eq!(old.bricks[&far], edited.bricks[&far]);
    assert_eq!(flora.clear_vines_at(root(8)), 1);
    flora.seed_vine(&world, seed(72)).unwrap();
    feed.update(&world.view(), flora.view(), false, false, &[]);
    let moved = feed.source.unwrap();
    assert!(!moved.bricks.contains_key(&near));
    assert!(moved.bake(near, 0).is_empty());
    assert!(!moved.bake([9, 0, 0], 0).is_empty());
    assert_eq!(old.bricks[&far], moved.bricks[&far]);
    assert_eq!(old.bake(far, 0), moved.bake(far, 0));
}

/// PACK-MARKS: the cover's records compared on a pool give the source a serial compare gives,
/// whatever the pool's thread count, through additions and swap removals; and a source kept
/// up version by version bakes what a fresh publisher bakes from the final cover.
#[test]
fn pooled_publisher_matches_serial_and_fresh_whatever_the_threads() {
    use cubarium_voxel::{CellEdit, Material, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed};
    let c = Config { width: 96, soil_hold_deg: 0.0, ..config() };
    let mut world = World::empty(c.clone());
    let mut flora = Flora::new(FloraConfig::default());
    let root = |x| Site { x, y: 3, z: 4 };
    let seed = |x| VineSeed { root: root(x), first: Face::new(x, 4, 5, FaceDir::NegZ), reserve: 1., lineage: None };
    let xs: Vec<u32> = (0..24).map(|k| 2 + 4 * k).collect();
    for &x in &xs {
        world.apply_batch(&[
            CellEdit { x: x.into(), y: 3, z: 4, material: Material::Soil },
            CellEdit { x: x.into(), y: 4, z: 5, material: Material::Rock },
        ]);
    }
    let pools: Vec<rayon::ThreadPool> =
        [1, 3].iter().map(|&n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap()).collect();
    let mut serial = live::Publisher::default();
    let mut pooled: Vec<live::Publisher> = pools.iter().map(|_| live::Publisher::default()).collect();
    let bakes = |s: &live::Source| -> Vec<(Cell, Vec<[u32; 2]>)> { s.bricks.keys().map(|&b| (b, s.bake(b, 0))).collect() };
    let publish = |flora: &Flora, world: &World, serial: &mut live::Publisher, pooled: &mut [live::Publisher]| {
        serial.update(&world.view(), flora.view(), false, false, &[]);
        let want = serial.source.clone().unwrap();
        for (p, pool) in pooled.iter_mut().zip(&pools) {
            p.update_on(&world.view(), flora.view(), false, false, &[], Some(pool), None);
            let got = p.source.clone().unwrap();
            assert_eq!(got.bricks, want.bricks, "brick revisions");
            assert_eq!(got.membership, want.membership, "membership revisions");
            assert_eq!(bakes(&got), bakes(&want), "baked quads");
        }
    };
    // Enough records for the pooled walk (more than the test's chunk threshold).
    for &x in &xs[..16] {
        flora.seed_vine(&world, seed(x)).unwrap();
    }
    assert!(flora.view().cover.face_count() >= 16);
    publish(&flora, &world, &mut serial, &mut pooled);
    // Removals swap the last records into the cleared slots; additions append.
    for &x in &[xs[1], xs[6], xs[9]] {
        assert_eq!(flora.clear_vines_at(root(x)), 1);
    }
    for &x in &xs[16..] {
        flora.seed_vine(&world, seed(x)).unwrap();
    }
    publish(&flora, &world, &mut serial, &mut pooled);
    for &x in &[xs[0], xs[20]] {
        assert_eq!(flora.clear_vines_at(root(x)), 1);
    }
    publish(&flora, &world, &mut serial, &mut pooled);
    // A publisher fresh on the final cover draws what the one kept up draws.
    let mut fresh = live::Publisher::default();
    fresh.update_on(&world.view(), flora.view(), false, true, &[], Some(&pools[1]), None);
    let (fresh, kept) = (fresh.source.unwrap(), serial.source.unwrap());
    assert_eq!(fresh.bricks.keys().collect::<Vec<_>>(), kept.bricks.keys().collect::<Vec<_>>());
    assert_eq!(bakes(&fresh), bakes(&kept));
}

/// PACK-MARKS: a publisher fed render pictures reads only the slots each lists as moved since
/// the one it read last, and its source bakes what a fresh publisher bakes from the same
/// picture, through additions, swap removals and a leaf crop, on pools of one and three
/// threads; a picture whose steps do not reach the publisher's last falls back to the compare.
#[test]
fn listed_slots_keep_the_source_a_fresh_build_whatever_the_threads() {
    use cubarium_voxel::{CellEdit, Material, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, RenderCover, Site, VineSeed};
    use std::sync::{Arc, Weak};
    let c = Config { width: 96, soil_hold_deg: 0.0, ..config() };
    let mut world = World::empty(c.clone());
    let mut flora = Flora::new(FloraConfig::default());
    let root = |x| Site { x, y: 3, z: 4 };
    let seed = |x| VineSeed { root: root(x), first: Face::new(x, 4, 5, FaceDir::NegZ), reserve: 1., lineage: None };
    let xs: Vec<u32> = (0..24).map(|k| 2 + 4 * k).collect();
    for &x in &xs {
        world.apply_batch(&[
            CellEdit { x: x.into(), y: 3, z: 4, material: Material::Soil },
            CellEdit { x: x.into(), y: 4, z: 5, material: Material::Rock },
        ]);
    }
    let pools: Vec<rayon::ThreadPool> =
        [1, 3].iter().map(|&n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap()).collect();
    let bakes = |s: &live::Source| -> Vec<(Cell, Vec<[u32; 2]>)> { s.bricks.keys().map(|&b| (b, s.bake(b, 0))).collect() };
    let mut publication = RenderCover::default();
    let mut kept: Vec<live::Publisher> = pools.iter().map(|_| live::Publisher::default()).collect();
    let mut last: Weak<cubarium_voxel_flora::Cover> = Weak::new();
    let mut listed_reads = 0;
    let mut publish = |flora: &Flora, world: &World, kept: &mut [live::Publisher], last: &mut Weak<_>, listed_reads: &mut usize| {
        let pic = publication.read(flora);
        let view = cubarium_voxel_flora::FloraView { cover: &pic, ..flora.view() };
        let drawn = pic.drawn_since(last);
        *listed_reads += usize::from(drawn.is_some());
        let mut fresh = live::Publisher::default();
        fresh.update(&world.view(), view, false, true, &[]);
        let want = fresh.source.unwrap();
        for (p, pool) in kept.iter_mut().zip(&pools) {
            p.update_on(&world.view(), view, false, false, &[], Some(pool), drawn.as_deref());
            let got = p.source.clone().unwrap();
            assert_eq!(got.bricks.keys().collect::<Vec<_>>(), want.bricks.keys().collect::<Vec<_>>(), "bricks");
            assert_eq!(bakes(&got), bakes(&want), "baked quads");
        }
        *last = Arc::downgrade(&pic);
        pic
    };
    for &x in &xs[..10] {
        flora.seed_vine(&world, seed(x)).unwrap();
    }
    let mut held = vec![publish(&flora, &world, &mut kept, &mut last, &mut listed_reads)];
    // Additions append; removals swap the last records into the cleared slots.
    for &x in &xs[10..16] {
        flora.seed_vine(&world, seed(x)).unwrap();
    }
    held.push(publish(&flora, &world, &mut kept, &mut last, &mut listed_reads));
    for &x in &[xs[1], xs[6], xs[9]] {
        assert_eq!(flora.clear_vines_at(root(x)), 1);
    }
    held.clear();
    publish(&flora, &world, &mut kept, &mut last, &mut listed_reads);
    for &x in &xs[16..] {
        flora.seed_vine(&world, seed(x)).unwrap();
    }
    assert_eq!(flora.clear_vines_at(root(xs[0])), 1);
    publish(&flora, &world, &mut kept, &mut last, &mut listed_reads);
    let leafy = flora.view().cover.iter().find(|c| c.leafiness > 0.).map(|c| c.face).unwrap();
    assert!(flora.crop(leafy, 1e-3).is_some());
    publish(&flora, &world, &mut kept, &mut last, &mut listed_reads);
    // A publisher whose last picture the steps do not reach reads every slot.
    last = Weak::new();
    assert_eq!(flora.clear_vines_at(root(xs[20])), 1);
    publish(&flora, &world, &mut kept, &mut last, &mut listed_reads);
    assert!(listed_reads >= 3, "the listed reads ran ({listed_reads})");
}

/// VINE-VARY (option 1): with no colour pull the leaves keep their three relief swatches;
/// with a full pull a leaf's step is the field's at its world position, the same for any
/// relief; the thickness factor is 1 with no density drift and spans 0..1 with a full one.
#[test]
fn drift_off_keeps_the_relief_swatches_and_full_follows_the_field() {
    let off = Drift { colour: 0.0, ..Drift::default() };
    for f in [0.0, 0.3, 0.77, 1.0] {
        assert_eq!([0.0, 0.5, 1.0].map(|r| off.tone(r, f)), [Tone::Rim, Tone::Leaf, Tone::Tip]);
        let full = Drift { colour: 1.0, ..Drift::default() };
        let want = Tone::foliage((f * 8.0).round() as usize);
        assert!([0.0, 0.5, 1.0].iter().all(|&r| full.tone(r, f) == want));
        assert_eq!(Drift { density: 0.0, ..off }.thickness(f), 1.0);
    }
    let thin = Drift { density: 1.0, ..off };
    assert_eq!((thin.thickness(0.0), thin.thickness(1.0)), (0.0, 1.0));
    assert!(thin.thickness(0.3) < thin.thickness(0.6));
    let look = Look::default();
    let p = look.palette();
    assert_eq!([p[0], p[4], p[8]], [look.rim, look.leaf, look.tip]);
    let w = config();
    let wall = Wall::new(&w, line_wall().into_iter().map(|mut i| { i.draw.leafiness = 1.0; i }));
    let cubes = wall.cubes(&Look { drift: off, ..Look::default() }, |p| p[2] <= 5);
    assert!(cubes.values().filter(|c| c.1.is_foliage()).all(|c| matches!(c.1, Tone::Rim | Tone::Leaf | Tone::Tip)));
}

/// VINE-VARY (options 1 and 3): a saturated face's leaves depend on where it is, not on
/// whose it is or how it is linked: the middle of a 3x3 patch under another owner, with
/// other parents and distances, grows the same leaves in the same tones.
#[test]
fn leaves_are_the_same_whichever_owner_grows_the_face() {
    let w = config();
    let middle = Face::new(9, 6, 5, FaceDir::PosZ);
    let grow = |owner: u64, distance: u32| {
        let patch = (8..11).flat_map(|x| (5..8).map(move |y| {
            let mut i = face(x, 5, FaceDir::PosZ);
            i.draw.face = Face::new(x, y, 5, FaceDir::PosZ);
            i.draw.leafiness = 1.0;
            i.draw.owner = owner;
            i.distance = distance + x;
            i.parent = (x > 8).then(|| Face::new(x - 1, y, 5, FaceDir::PosZ));
            i
        }));
        Wall::new(&w, patch).cubes(&Look::default(), |p| p[2] <= 5)
            .into_iter()
            .filter(|(p, c)| c.0 == middle && c.1.is_foliage() && (72..80).contains(&p[0]) && (48..56).contains(&p[1]))
            .map(|(p, c)| (p, c.1))
            .collect::<BTreeMap<_, _>>()
    };
    let first = grow(9, 0);
    assert!(first.len() > 64, "a saturated face is carpeted: {}", first.len());
    assert_eq!(first, grow(77_000_000_001, 5));
}

/// VINE-VARY (option 1): two faces on different planes of a stepped wall read one world
/// field: with a full colour pull, every leaf's step is the field's at its column's world
/// position, whichever face grew it (the field's continuity, across the seam too, is
/// `patch_field`'s test).
#[test]
fn faces_on_two_planes_read_one_world_field() {
    let w = config();
    let look = Look { drift: Drift { colour: 1.0, density: 0.0, ..Drift::default() }, ..Look::default() };
    let mut a = face(9, 5, FaceDir::PosZ);
    let mut b = face(10, 4, FaceDir::PosZ);
    for i in [&mut a, &mut b] {
        i.draw.leafiness = 1.0;
    }
    b.draw.owner = 31;
    let solid = |p: Cell| p[2] <= if p[0] >= 10 { 4 } else { 5 };
    let cubes = Wall::new(&w, [a, b]).cubes(&look, solid);
    let mut seen = [0; 2];
    let mut steps = std::collections::BTreeSet::new();
    for (p, (f, tone)) in &cubes {
        // The face's own rows (the strands hang below them, read at their own cells).
        if !tone.is_foliage() || !(48..56).contains(&p[1]) {
            continue;
        }
        let column = [p[0] >> 1, p[1] >> 1, 4 * f.z as i32 + 4];
        let want = look.drift.tone(0.0, look.drift.at(&w, centre(column, 4)));
        assert_eq!(*tone, want, "leaf {p:?} of {f:?}");
        seen[usize::from(*f == b.draw.face)] += 1;
        steps.insert(*tone);
    }
    assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
    assert!(steps.len() > 1, "the field drifts over two faces");
}

/// VINE-VARY (option 3): a lone face bevels its edges, but not the edge toward a stair
/// step (a vine face one plane back across that edge): there its carpet keeps full height.
#[test]
fn a_lone_face_does_not_bevel_toward_a_stair_step() {
    let w = config();
    let look = Look { drift: Drift { density: 0.0, ..Drift::default() }, ..Look::default() };
    let solid = |p: Cell| p[2] <= if p[0] % 4 == 3 { 4 } else { 5 };
    let lone: Vec<_> = (0..6).map(|k| {
        let mut a = face(2 + 4 * k, 5, FaceDir::PosZ);
        a.draw.leafiness = 1.0;
        a
    }).collect();
    let steps: Vec<_> = (0..6).map(|k| {
        let mut b = face(3 + 4 * k, 4, FaceDir::PosZ);
        b.draw.leafiness = 1.0;
        b.draw.owner = 10;
        b
    }).collect();
    // The deepest quarter layer a lone face's last quarter column reaches toward +x.
    let deepest = |inputs: Vec<Input>| {
        let cubes = Wall::new(&w, inputs).cubes(&look, solid);
        lone.iter().map(|a| {
            let f = a.draw.face;
            let x0 = 8 * f.x as i32 + 6;
            cubes.iter()
                .filter(|(p, c)| c.0 == f && c.1.is_foliage() && (x0..x0 + 2).contains(&p[0]))
                .map(|(p, _)| (p[2] - 48) / 2).max().unwrap_or(-1)
        }).max().unwrap()
    };
    assert!(deepest(lone.clone()) <= 1, "a lone edge is bevelled to at most two quarters");
    assert_eq!(deepest(lone.iter().chain(&steps).copied().collect()), 2, "toward a step: full height");
}

#[test]
fn a_stepped_side_leaves_the_other_corner_bevel_intact() {
    let w = config();
    let look = Look {
        full_at: 0.5,
        drift: Drift { density: 0.0, ..Drift::default() },
        ..Look::default()
    };
    // Only grow the centre face. Its upper-right quarter touches both steps,
    // so exposing either edge must still shave off the third layer there.
    let mut full_corners = 0;
    for x in 0..w.width {
        let a = face(x, 5, FaceDir::PosZ);
        let right = face((x + 1) % w.width, 4, FaceDir::PosZ);
        let mut above = face(x, 4, FaceDir::PosZ);
        above.draw.face.y += 1;
        let corner = cell(a.draw.face, 4, [3, 3], 2);
        let reaches = |sides: &[Input]| {
            let wall = Wall::new(&w, std::iter::once(a).chain(sides.iter().copied()));
            let mut leaves = Layer::default();
            wall.grow(a, &look, &|_| false, &mut Layer::default(), &mut leaves);
            leaves.contains_key(&corner)
        };
        if reaches(&[right, above]) {
            full_corners += 1;
            assert!(!reaches(&[right]), "bare top at {corner:?}");
            assert!(!reaches(&[above]), "bare right at {corner:?}");
        }
    }
    assert!(full_corners > 0, "two steps allow full height at the corner");
}

/// One vine faces the air cell at (4, 8, 4), in the second page of a
/// 64 × 64 plane stack. Filling that cell with rock must hide its fine voxels.
#[test]
fn fine_picture_rock_blocks_the_vine_only_in_the_snapshot_that_contains_it() {
    use cubarium_voxel::{CellEdit, Material, World};
    use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed};
    let c = Config { width: 64, depth: 64, height: 12, soil_hold_deg: 0.0, ..config() };
    let mut world = World::empty(c.clone());
    let mut flora = Flora::new(FloraConfig::default());
    world.apply_batch(&[
        CellEdit { x: 4, y: 7, z: 4, material: Material::Soil },
        CellEdit { x: 4, y: 8, z: 5, material: Material::Rock },
    ]);
    flora.seed_vine(&world, VineSeed {
        root: Site { x: 4, y: 7, z: 4 }, first: Face::new(4, 8, 5, FaceDir::NegZ),
        reserve: 1., lineage: None,
    }).unwrap();
    let mut feed = live::Publisher::default();
    feed.update(&world.view(), flora.view(), false, true, &[]);
    let before = feed.source.clone().unwrap();
    let mut edit = |material| {
        world.apply_batch(&[CellEdit { x: 4, y: 8, z: 4, material }]);
        feed.update(&world.view(), flora.view(), true, false, &[4 + c.width * (8 + c.height * 4)]);
        feed.source.clone().unwrap()
    };
    let blocked = edit(Material::Rock);
    let after = edit(Material::Air);
    let brick = [0, 1, 0];
    // Local coordinates are packed in eighths, six bits per axis.
    let paints_front = |s: &live::Source| s.bake(brick, 0).iter().any(|[word, _]| {
        [word >> 3 & 7, word >> 9 & 7, word >> 15 & 7] == [4, 0, 4]
    });
    assert!(paints_front(&before));
    assert!(!paints_front(&blocked));
    assert!(paints_front(&after));
    assert!(before.bricks[&brick] < blocked.bricks[&brick]);
    assert!(blocked.bricks[&brick] < after.bricks[&brick]);
}
