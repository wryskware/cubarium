//! SKY-PLANES-TESTS: the packer's notes of what moved in the roof and the sky
//! (`Packer::plane_notes`, read by `SlowPlanes::note`).
//!
//! Contract: a note `(plane, from, to, boxes)` says the plane at key `to` is the plane at key
//! `from` but inside `boxes`; so the plane the packer held at the old key, with the notes'
//! boxes copied in from the new plane, is the new plane, every box inside the plane. A dig on
//! the patch path is noted (else nothing is saved), and its boxes are smaller than the plane. A
//! new world is either not noted (the uploads go whole) or noted truthfully.
//!
//! Oracles: the packer's own held planes before and after (its roof table and the landed sky
//! plane, each already held equal to a full pack and to the CPU bake by other tests), and an
//! independent walk of the notes from key to key. CPU only: the packer's sky worker is the CPU
//! one.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::voxel::PlaneBox;
use cubarium_voxel::{CellEdit, World};

fn lit_side(c: &Config) -> Side {
    let cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        lighting: Lighting::Lit,
        ..VoxelConfig::default()
    };
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
    let params = params_of(&cfg, proj, true);
    let mut packer = Packer::new(&params, None, false, SpeciesFaces::default(), Emission::of(&cfg));
    assert!(packer.light.is_some(), "a lit packer has its light planes");
    packer.terrain_patch = true;
    Side { packer, planes: Planes::junk(&params), owed: BrickOwed::new(c.width, c.height, c.depth), carried: Carried::default() }
}

/// Pack (the sky, canopy and glow images are not in the test planes), then pack again until
/// the sky plane for this terrain has landed, within a minute. Returns the first pack's terrain
/// report (the later packs see nothing move).
fn pack_until_lit(s: &mut Side, world: &World, plants: &Flora, beast: &Fauna, what: &str) -> TerrainPack {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut first = true;
    let mut report = None;
    loop {
        let view = world.view();
        let c = view.config;
        s.packer.prepare_with(&view, plants.view(), beast.view(), 0.0, Hint::default());
        report.get_or_insert(s.packer.last_terrain);
        if first {
            let mut write = [true; SLOW_PLANES];
            for k in [PLANE_SKY, PLANE_CANOPY, PLANE_GLOW] {
                write[k] = false;
            }
            let mut key = 0;
            let out = s.planes.staging(write, &mut s.owed, &mut s.carried, &mut key);
            s.packer.fill_with(&view, c.width, c.height, c.depth, out, Hint::default());
            first = false;
        }
        let l = s.packer.light.as_mut().unwrap();
        if l.current && l.sky_key > 0 {
            return report.expect("packed once");
        }
        assert!(std::time::Instant::now() < deadline, "{what}: the sky plane never landed");
        l.worker.wait(Duration::from_millis(50));
    }
}

/// The boxes the notes give from key `from` to key `to` of `plane`, walked note to note (each
/// note's `from` the last one's `to`), or `None` where they do not lead there.
fn walk(notes: &[(usize, u64, u64, Vec<PlaneBox>)], plane: usize, from: u64, to: u64) -> Option<Vec<PlaneBox>> {
    let mut at = from;
    let mut boxes = Vec::new();
    while at != to {
        let (_, _, next, b) = notes.iter().find(|n| n.0 == plane && n.1 == at)?;
        boxes.extend_from_slice(b);
        at = *next;
    }
    Some(boxes)
}

/// Hold the notes of `plane` to the planes: `old` (at `from`) with the noted boxes copied in
/// from `new` (at `to`) is `new`. Returns the boxes' texels, `None` where nothing leads there.
fn notes_take(c: &Config, notes: &[(usize, u64, u64, Vec<PlaneBox>)], plane: usize, (from, old): (u64, &[u8]), (to, new): (u64, &[u8]), what: &str) -> Option<usize> {
    let boxes = walk(notes, plane, from, to)?;
    let mut got = old.to_vec();
    for b in &boxes {
        assert!(b.x0 < b.x1 && b.y0 < b.y1 && b.z0 < b.z1, "{what}: an empty box {b:?}");
        assert!(b.x1 <= c.width && b.y1 <= c.height && b.z1 <= c.depth, "{what}: {b:?} outside the {}x{}x{} plane", c.width, c.height, c.depth);
        b.copy(c.width, c.height, &mut got, new);
    }
    if let Some(i) = (0..new.len()).find(|&i| got[i] != new[i]) {
        let (w, h) = (c.width as usize, c.height as usize);
        panic!("{what}: the noted boxes leave byte ({}, {}, {}) at its old value {} (now {})", i % w, i / w % h, i / (w * h), got[i], new[i]);
    }
    Some(boxes.iter().map(PlaneBox::texels).sum())
}

fn edit(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// **A patched dig's roof and sky notes take the old planes to the new ones, inside the plane,
/// in less than the whole plane; a new world's notes, if any, are true too.** The small world
/// (32 x 14 x 5), lit, patch on. One batch digs soil either side of the ring's seam (x 31 and
/// x 0) and at both z edges (x 5 z 0, x 25 z 4): two of the world's eight 8^3 bricks, a quarter,
/// so the pack patches;
/// the roof notes lead from the old roof key to the new and cover every moved roof byte; once
/// the new sky plane lands, the sky notes lead from the old sky key to the new and cover every
/// moved sky byte. Then another world (the same size, a pit at x 20 through the ground, a roof
/// over x 2..6) is packed by the same packer: wherever notes lead from the old keys to the new,
/// they are true. Rejects a roof note that misses a column (the seam, an edge slab), keys off by
/// one, a sky diff against the wrong plane, and a new world noted with an edit's boxes only.
#[test]
fn a_digs_roof_and_sky_notes_take_the_old_planes_to_the_new_ones() {
    let c = config();
    let mut world = world(&c);
    let plants = flora(&world, &[]);
    let beast = grazer(&world, 20, 1);
    let mut side = lit_side(&c);
    pack_until_lit(&mut side, &world, &plants, &beast, "before");
    let p = &mut side.packer;
    let (roof0, rk0) = (p.roof.clone(), p.roof_key);
    let l = p.light.as_ref().unwrap();
    let (sky0, sk0) = (l.sky.clone(), l.sky_key);
    p.plane_notes.clear();

    world.apply_batch(&[
        edit(31, 2, 2, Material::Air),
        edit(0, 2, 2, Material::Air),
        edit(5, 2, 0, Material::Air),
        edit(25, 2, 4, Material::Air),
    ]);
    let dig = pack_until_lit(&mut side, &world, &plants, &beast, "after the dig");
    let p = &side.packer;
    assert!(dig.moved && dig.patched, "the dig was not patched ({dig:?})");
    let l = p.light.as_ref().unwrap();
    assert!(p.roof_key > rk0 && l.sky_key > sk0, "the dig moved neither key: roof {rk0} -> {}, sky {sk0} -> {}", p.roof_key, l.sky_key);
    assert!(roof0 != p.roof && sky0 != l.sky, "the fixture: the dig moves both planes");
    let notes = &p.plane_notes;
    let roof_texels = notes_take(&c, notes, PLANE_ROOF, (rk0, &roof0), (p.roof_key, &p.roof), "the dig's roof");
    let sky_texels = notes_take(&c, notes, PLANE_SKY, (sk0, &sky0), (l.sky_key, &l.sky), "the dig's sky");
    let n = c.cells();
    let t = roof_texels.expect("a patched dig's roof change is noted");
    assert!(t < n, "the dig's roof notes box {t} of {n} texels");
    let t = sky_texels.expect("a landed sky plane's change is noted");
    assert!(t < n, "the dig's sky notes box {t} of {n} texels");

    // Another world of the same size, by the same packer.
    let p = &mut side.packer;
    let (roof1, rk1) = (p.roof.clone(), p.roof_key);
    let l = p.light.as_ref().unwrap();
    let (sky1, sk1) = (l.sky.clone(), l.sky_key);
    p.plane_notes.clear();
    let mut other = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            other.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            if x != 20 {
                other.apply(Command::SetMaterial { x, y: 1, z, material: Material::Rock });
            }
        }
        for x in 2..6i64 {
            other.apply(Command::SetMaterial { x, y: 9, z, material: Material::Rock });
        }
    }
    pack_until_lit(&mut side, &other, &plants, &beast, "another world");
    let p = &side.packer;
    let l = p.light.as_ref().unwrap();
    assert!(p.roof_key > rk1 && l.sky_key > sk1, "another world moved neither key");
    assert!(roof1 != p.roof && sky1 != l.sky, "the fixture: the other world's planes differ");
    notes_take(&c, &p.plane_notes, PLANE_ROOF, (rk1, &roof1), (p.roof_key, &p.roof), "another world's roof");
    notes_take(&c, &p.plane_notes, PLANE_SKY, (sk1, &sky1), (l.sky_key, &l.sky), "another world's sky");
}
