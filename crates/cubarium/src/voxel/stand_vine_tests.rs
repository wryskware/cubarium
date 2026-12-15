//! Plain-cell deltas against a fresh whole stamp, including the losing face at a corner.
use super::*;
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, SpurPhase, VineSeed};

fn plot() -> (World, Flora) {
    let mut world = World::empty(Config { width: 16, height: 10, depth: 6, soil_hold_deg: 0.0, ..Config::default() });
    for x in 0..16 {
        for z in 0..6 {
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    (world, Flora::new(FloraConfig::default()))
}

fn grid(incremental: bool) -> Stands {
    let mut s = Stands::empty(16, 10, 6);
    s.track_owners();
    s.set_emission(true);
    s.set_incremental(incremental);
    s
}

fn check(s: &mut Stands, world: &World, flora: &Flora, draws: Option<&[FaceDraw]>, restamped: usize, dirty: &[VinePos]) {
    let mut whole = grid(false);
    for g in [&mut *s, &mut whole] {
        g.set_cover_draws(draws.map(<[_]>::to_vec));
        g.rebuild(&world.view(), flora.view());
    }
    for i in 0..(16 * 10 * 6) {
        let (x, y, z) = s.xyz(i);
        let (p, q) = (s.at_index(i), whole.at_index(i));
        // Style slots are persistent in an incremental grid. The colour and emission
        // they name are observable. These fixtures keep their palette in allocation order
        // as well, so the raw parts (including the slot and heart) must agree.
        assert_eq!(p, q, "part at ({x},{y},{z})");
        assert_eq!((s.style(p), s.glow(p)), (whole.style(q), whole.glow(q)));
        assert_eq!(s.owner(x.into(), y, z), whole.owner(x.into(), y, z));
    }
    let mut stamps: Vec<_> = s.stamped().collect();
    stamps.sort_unstable();
    let mut expected: Vec<_> = whole.stamped().collect();
    expected.sort_unstable();
    assert_eq!(stamps, expected);
    assert_eq!(inc(s).vines.restamped_cells, restamped);
    let mut expected: Vec<_> = dirty.iter().map(|&(x, y, z)| s.index(x.into(), y, z) as u32).collect();
    expected.sort_unstable();
    assert_eq!(s.dirty(), expected);
}

fn draw(x: u32, y: u32, z: u32, dir: FaceDir, leafiness: f64, spur: SpurPhase) -> FaceDraw {
    FaceDraw { face: Face::new(x, y, z, dir), owner: 1, rooted: false, dormant: false, leafiness, spur }
}

#[test]
fn plain_vine_edits_dirty_only_the_changed_claim_and_keep_the_whole_stamps_winner() {
    use FaceDir::{NegZ, PosX};
    use SpurPhase::{Bare, Flower};
    let (world, mut flora) = plot();
    // Three permanent cells establish the palette before the contested air voxel.
    let mut d = vec![draw(1, 3, 2, NegZ, 0.0, Bare), draw(2, 3, 2, NegZ, 1.0, Bare),
        draw(3, 3, 2, NegZ, 1.0, Flower), draw(5, 3, 4, NegZ, 1.0, Bare),
        draw(4, 3, 3, PosX, 1.0, Bare)];
    let corner = (5, 3, 3);
    let mut s = grid(true);
    let species = Species::Springturf;
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 11, z: 2, species, wood }));
    s.rebuild(&world.view(), flora.view());
    let occupied = (11, 2, 2);
    assert!(s.owner(11, 2, 2).is_some());
    // Even when another claimant wins, keep the vine's claim in that air cell.
    d.push(draw(11, 2, 3, NegZ, 1.0, Bare));
    check(&mut s, &world, &flora, Some(&d), 5, &[(1, 3, 1), (2, 3, 1), (3, 3, 1), corner, occupied]);
    let order = s.stamped.clone();
    d[4].dormant = true; // losing side face
    d[3].rooted = true; // root arches are read only by tiles
    check(&mut s, &world, &flora, Some(&d), 0, &[]);
    d[3].rooted = false;
    d[3].spur = Flower;
    check(&mut s, &world, &flora, Some(&d), 1, &[corner]);
    d.remove(3); // the bare dormant side now wins
    check(&mut s, &world, &flora, Some(&d), 1, &[corner]);
    check(&mut s, &world, &flora, Some(&d), 0, &[]);
    assert_eq!(s.stamped, order, "versions that only replace a part preserve stamped order");
    d.remove(3);
    check(&mut s, &world, &flora, Some(&d), 0, &[corner]);
}

#[test]
fn turning_emission_off_clears_retained_flower_styles() {
    let (world, flora) = plot();
    let mut s = grid(true);
    s.set_cover_draws(Some(vec![draw(3, 3, 2, FaceDir::NegZ, 1.0, SpurPhase::Flower)]));
    s.rebuild(&world.view(), flora.view());
    assert!(s.emission(s.at(3, 3, 1)).is_some());

    s.set_emission(false);
    s.rebuild(&world.view(), flora.view());
    let part = s.at(3, 3, 1);
    assert!(matches!(part, Part::Crown { heart: true, .. }));
    assert_eq!(s.emission(part), None);
    assert!(s.dirty().contains(&(s.index(3, 3, 1) as u32)));

    s.set_emission(false);
    s.rebuild(&world.view(), flora.view());
    assert!(s.dirty().is_empty());
}

#[test]
fn live_vine_growth_and_uprooting_match_a_fresh_world_version() {
    let (mut world, mut flora) = plot();
    let face = |x, y| Face::new(x, y, 4, FaceDir::NegZ);
    for x in [4, 8] {
        for y in [2, 3] {
            world.apply(cubarium_voxel::Command::SetMaterial { x, y, z: 4, material: Material::Rock });
        }
    }
    let root = |x| Site { x, y: 1, z: 3 };
    let mut seed = |x| flora.seed_vine(&world, VineSeed { root: root(x), first: face(x, 2), reserve: 1.0, lineage: None }).unwrap();
    let first = seed(4);
    seed(8);
    let mut s = grid(true);
    check(&mut s, &world, &flora, None, 2, &[(4, 2, 3), (8, 2, 3)]);
    assert!(flora.cover_face(&world, first, face(4, 3), 1.0));
    check(&mut s, &world, &flora, None, 1, &[(4, 3, 3)]);
    assert_eq!(flora.clear_vines_at(root(4)), 1);
    check(&mut s, &world, &flora, None, 0, &[(4, 2, 3), (4, 3, 3)]);
    check(&mut s, &world, &flora, None, 0, &[]);
}

#[test]
fn published_slots_keep_plain_marks_equal_to_scanning_every_face() {
    use cubarium_voxel_flora::RenderCover;
    use std::sync::Arc;

    let (mut world, mut flora) = plot();
    let face = |x| Face::new(x, 2, 4, FaceDir::NegZ);
    let root = |x| Site { x, y: 1, z: 3 };
    let seed = |x| VineSeed { root: root(x), first: face(x), reserve: 1.0, lineage: None };
    for x in [4, 8, 12] {
        world.apply(cubarium_voxel::Command::SetMaterial { x, y: 2, z: 4, material: Material::Rock });
        flora.seed_vine(&world, seed(x as u32)).unwrap();
    }
    let mut pictures = RenderCover::default();
    let mut kept = grid(true);
    let mut scan = grid(true);
    for s in [&mut kept, &mut scan] { s.set_marks_only(true); }
    let first = pictures.read(&flora);
    let mut last = Arc::downgrade(&first);
    for step in 0..8 {
        match step {
            0 => {} // The first stamp needs every face even for an empty list.
            1 => {
                assert!(flora.set_spur(face(8), SpurPhase::Flower, 1.0));
                pictures.read(&flora); // Skip a picture before the swap removal.
                assert_eq!(flora.clear_vines_at(root(4)), 1);
            }
            2 => { flora.seed_vine(&world, seed(4)).unwrap(); }
            3 | 4 => {
                let material = if step == 3 { Material::Rock } else { Material::Air };
                world.apply(cubarium_voxel::Command::SetMaterial { x: 8, y: 2, z: 3, material });
                for s in [&mut kept, &mut scan] { s.terrain_flipped([(8, 2, 3)]); }
            }
            5 => assert_eq!(flora.clear_vines_at(root(4)), 1), // Tail only.
            6 => { kept.reset_incremental(); scan.reset_incremental(); }
            _ => assert_eq!(flora.clear_vines_at(root(8)), 1),
        }
        let pic = pictures.read(&flora);
        let fv = FloraView { cover: &pic, ..flora.view() };
        let this = Arc::downgrade(&pic);
        let slots = if this.ptr_eq(&last) { Vec::new() } else { pic.drawn_since(&last).unwrap() };
        last = this;
        kept.rebuild_marks(&world.view(), fv, None, Some(&slots));
        scan.rebuild_marks(&world.view(), fv, None, None);
        assert_eq!(kept.dirty(), scan.dirty(), "step {step}");
        assert_eq!(kept.stamped, scan.stamped, "step {step}");
        for i in 0..(16 * 10 * 6) {
            let (p, q) = (kept.at_index(i), scan.at_index(i));
            assert_eq!((p, kept.style(p), kept.glow(p)), (q, scan.style(q), scan.glow(q)), "step {step}, cell {i}");
        }
    }
}
