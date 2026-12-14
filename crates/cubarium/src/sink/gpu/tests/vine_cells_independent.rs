//! Hand-placed cover through the hosted mesh primary and the live feed.
#![forbid(unsafe_code)]

use super::*;

const ROOT: Site = Site { x: 10, y: 2, z: 5 };
const LOWER: Face = Face { x: 10, y: 3, z: 6, dir: FaceDir::NegZ };
const UPPER: Face = Face { y: 4, ..LOWER };

// Straight along +z, 112 pixels over 14 voxels. The axes are +x right, +y up.
// x=10.5 is two voxels left of center (80-16); y=3.5 and 4.5 are
// one voxel below and at center (56+8 and 56).
const LOWER_PIXEL: (usize, usize) = (64, 64);
const UPPER_PIXEL: (usize, usize) = (64, 56);
const BARE_PIXEL: (usize, usize) = (80, 64);

fn camera() -> CoreCamera {
    CoreCamera::orthographic([12.5, 4.5, 5.5], 0.0, 0.0, 14.0)
}

fn mesh(tiles: bool) -> Driver {
    let d = driver_configured(false, false, true, tiles, Some(PlantDraw::Models), |cfg| {
        // Use constant ambient light in the lit tier required by the mesh core.
        cfg.light.ambient_floor = 1.0;
        cfg.light.ambient_tint = 0.0;
        cfg.light.ao = 0.0;
        cfg.light.sun = [0.0, -1.0, 0.0];
    });
    d.host.free_set_look(CoreLook { sun: SunPath::March, ..CoreLook::four_samples() });
    d
}

fn seed(live: &mut Live, root: Site, first: Face) -> u64 {
    live.flora.seed_vine(&live.world, VineSeed { root, first, reserve: 20.0, lineage: None })
        .expect("fixture: eligible cover and root")
}

fn offset((x, y): (usize, usize)) -> usize {
    y * SIZE.0 as usize + x
}

fn rgba(image: &[u8], pixel: (usize, usize)) -> &[u8] {
    let i = offset(pixel) * 4;
    &image[i..i + 4]
}

fn surface(d: &Driver) -> Vec<Option<SurfaceHit>> {
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    sink.core.as_ref().unwrap().0.read_surface(&sink.gpu).unwrap()
        .into_iter().map(SurfaceHit::decode).collect()
}

fn vine_at(d: &Driver, frame: &[u8], pixel: (usize, usize), cell: [u32; 3], what: &str) {
    let h = surface(d)[offset(pixel)].unwrap_or_else(|| panic!("{what}: no surface at {pixel:?}, expected {cell:?}"));
    assert_eq!((h.kind, h.cell), (2, cell), "{what} at {pixel:?}");
    let c = rgba(frame, pixel);
    // The full leaf swatch is blue with a cyan glint. Check hue, allowing lighting
    // and tonemapping to set its intensity.
    assert!(c[2] > c[1] && c[1] > c[0], "{what}: expected blue foliage at {pixel:?}, got {c:?}");
}

fn no_plant(d: &Driver, pixel: (usize, usize), what: &str) {
    assert!(
        !surface(d)[offset(pixel)].is_some_and(|h| h.kind == 2),
        "{what}: a plant appeared at {pixel:?}"
    );
}

#[test]
fn vine_mesh_fed_cover_only_edits_and_world_install() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = mesh(true);
    let mut live = plot(true);
    let ground = live.world.save();
    let bare = first(&mut d, &live, camera());

    let id = seed(&mut live, ROOT, LOWER);
    let seeded = version(&mut d, &live, false, seconds(&live));
    vine_at(&d, &seeded, LOWER_PIXEL, [10, 3, 5], "first frame after seeding");
    no_plant(&d, UPPER_PIXEL, "the upper face has no cover");
    no_plant(&d, BARE_PIXEL, "a neighboring face has no cover");
    assert_eq!(rgba(&seeded, BARE_PIXEL), rgba(&bare, BARE_PIXEL));
    let (_, world, flora, fauna) = saved(&live);

    assert!(live.flora.cover_face(&live.world, id, UPPER, 1.0));
    let extra_root = Site { x: 11, ..ROOT };
    seed(&mut live, extra_root, Face::new(11, 3, 6, FaceDir::NegZ));
    let grown = version(&mut d, &live, false, seconds(&live));
    vine_at(&d, &grown, UPPER_PIXEL, [10, 4, 5], "first frame after growth");
    vine_at(&d, &grown, (72, 64), [11, 3, 5], "second root's only face");

    assert_eq!(live.flora.clear_vines_at(extra_root), 1);
    let lost = version(&mut d, &live, false, seconds(&live));
    no_plant(&d, (72, 64), "first frame after one face is lost");
    vine_at(&d, &lost, UPPER_PIXEL, [10, 4, 5], "the other vine is intact");

    assert_eq!(live.flora.clear_vines_at(ROOT), 1);
    assert!(live.world.save() == ground, "all edits changed only flora");
    let gone = version(&mut d, &live, false, seconds(&live));
    no_plant(&d, LOWER_PIXEL, "first frame after losing the two-face root");
    no_plant(&d, UPPER_PIXEL, "its upper face also disappears");
    assert_eq!(rgba(&gone, UPPER_PIXEL), rgba(&bare, UPPER_PIXEL));

    // Reuse the renderer and repopulate both cells before loading the earlier save.
    let id = seed(&mut live, ROOT, LOWER);
    assert!(live.flora.cover_face(&live.world, id, UPPER, 1.0));
    let grown = version(&mut d, &live, false, seconds(&live));
    vine_at(&d, &grown, UPPER_PIXEL, [10, 4, 5], "before the load");
    let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(&world, &flora, &fauna, &[]).unwrap();
    let loaded = first(&mut d, &Live { world, flora, fauna }, camera());
    vine_at(&d, &loaded, LOWER_PIXEL, [10, 3, 5], "first frame of the loaded save");
    no_plant(&d, UPPER_PIXEL, "the saved vine has only one face");

    let mut replacement = plot(true);
    seed(&mut replacement, extra_root, Face::new(11, 3, 6, FaceDir::NegZ));
    let replaced = first(&mut d, &replacement, camera());
    no_plant(&d, LOWER_PIXEL, "the replaced world's vine is gone");
    vine_at(&d, &replaced, (72, 64), [11, 3, 5], "first frame of the replacement world");
}

#[test]
fn vine_mesh_fed_stand_keeps_its_cell() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = mesh(true);
    let mut live = plot(true);
    let bare = first(&mut d, &live, camera());
    ripe(&mut live, 10);
    let stand = live.flora.view().stands[0].id;
    let plant = first(&mut d, &live, camera());
    assert!(d.expanded().iter().any(|&(cell, id, scale)| cell == [10, 3, 5] && id == stand && scale > 0.0),
        "fixture: the Bloomcrown's foot occupies [10, 3, 5]");
    // The stand's model need only cover part of the eight-pixel-square voxel.
    // A before/after control in its interior identifies pixels it actually draws.
    let pixels = (61..67).flat_map(|y| (61..67).map(move |x| (x, y)));
    let occupied: Vec<_> = pixels.filter(|&p| rgba(&plant, p) != rgba(&bare, p)).collect();
    assert!(!occupied.is_empty(), "fixture: the foot is visible in the overlap voxel");

    let root = Site { x: 11, ..ROOT };
    let id = seed(&mut live, root, Face::new(11, 3, 6, FaceDir::NegZ));
    assert!(live.flora.cover_face(&live.world, id, LOWER, 1.0));
    let both = version(&mut d, &live, false, seconds(&live));
    for p in occupied {
        assert_eq!(rgba(&both, p), rgba(&plant, p), "the stand keeps its pixel at {p:?}");
    }
    vine_at(&d, &both, (72, 64), [11, 3, 5], "the stand does not erase the neighboring cover");

    let _ = live.flora.excavate(ROOT);
    assert!(live.flora.view().stands.is_empty());
    let uncovered = version(&mut d, &live, false, seconds(&live));
    vine_at(&d, &uncovered, LOWER_PIXEL, [10, 3, 5], "unchanged cover shows when the stand goes");
}

/// Present until the fine vine presenter has nothing waiting or fading and the picture has
/// stopped changing, and return the newest free picture. A bake runs on worker threads, so the
/// first picture after an edit may still show the plain mark.
fn fine_settled(d: &Driver, mut picture: Vec<u8>) -> Vec<u8> {
    let generation = d.hook.generation;
    for _ in 0..60 {
        let ready = d.host.vine_counts()
            .is_some_and(|(_, c)| c.submitted_quads > 0 && c.waiting == 0 && c.fading == 0);
        match d.frame() {
            Some(f) if f.free && f.generation == generation => picture = f.rgba,
            Some(_) => {}
            None if ready => return picture,
            None => {}
        }
    }
    assert!(d.host.vine_counts().is_some_and(|(_, c)| c.submitted_quads > 0 && c.waiting == 0),
        "fine vine detail never settled: {:?}", d.host.vine_counts());
    picture
}

/// The animal fixture: a frondgrazer whose front reaches the air voxel [10, 3, 4] beside a
/// rock at [9, 3, 4]. Without the animal, the same world and vine.
fn animal_fixture(with_animal: bool) -> (Live, Option<u64>) {
    use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};

    let mut live = plot(false);
    // The front of the frondgrazer model reaches the voxel at z=4.
    // A rock to its left has a +x face whose air voxel is [10, 3, 4].
    live.world.apply(Command::SetMaterial { x: 9, y: 3, z: 4, material: Material::Rock });
    if !with_animal {
        return (live, None);
    }
    assert!(live.fauna.apply(&live.world, AnimalCommand::IntroduceFounder {
        x: 10,
        z: 5,
        founder: Founder::Browser,
        stores: StartingStores::FULL,
        heading_rad: 0.0,
    }));
    let animal = live.fauna.view().animals[0].id;
    live.fauna.body_mut(animal).pose.z = 5.75 * live.world.config().voxel_m;
    (live, Some(animal))
}

fn animal_vine() -> (Site, Face) {
    (Site { z: 4, ..ROOT }, Face::new(9, 3, 4, FaceDir::PosX))
}

/// The pixels where the frondgrazer's surface lies inside the vine's air voxel [10, 3, 4].
fn animal_in_cell(d: &Driver, animal: u64) -> Vec<((usize, usize), f32)> {
    let hits = surface(d);
    let figures = d.host.figure_pick().expect("the installed world's figures");
    let rays = d.host.free_shown_camera().unwrap().view(SIZE).rays;
    (61..67).flat_map(|y| (61..67).map(move |x| (x, y)))
        .filter_map(|(x, y)| {
            let hit = hits[offset((x, y))]?;
            if !hit.figure().is_some_and(|index| figures.figures[index].id == animal) {
                return None;
            }
            // A parallel ray's depth is its distance along the viewing axis. A
            // silhouette projected here from another voxel would not test overlap.
            let (origin, direction) = rays.at([x as f32 + 0.5, y as f32 + 0.5]);
            [10.0, 3.0, 4.0].into_iter().enumerate().all(|(axis, lo)| {
                let at = origin[axis] + hit.depth * direction[axis];
                (lo..lo + 1.0).contains(&at)
            }).then_some(((x, y), hit.depth))
        })
        .collect()
}

/// Plain vine marks: a figure standing in the covered air voxel keeps every pixel there.
#[test]
fn vine_mesh_fed_animal_keeps_its_cell() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = mesh(true);
    d.host.set_vine_fine(false);
    let (mut live, animal) = animal_fixture(true);
    let animal = animal.unwrap();
    first(&mut d, &live, camera());
    let before = version(&mut d, &live, false, seconds(&live));
    let occupied = animal_in_cell(&d, animal);
    assert!(!occupied.is_empty(), "fixture: the frondgrazer is visible in the overlap voxel");

    let (root, face) = animal_vine();
    seed(&mut live, root, face);
    let covered = version(&mut d, &live, false, seconds(&live));
    let hits = surface(&d);
    let figures = d.host.figure_pick().expect("the same world's figures");
    for (p, _) in occupied {
        let hit = hits[offset(p)];
        let owner = hit.and_then(|h| h.figure()).map(|index| figures.figures[index].id);
        assert_eq!(owner, Some(animal), "the frondgrazer keeps its pixel at {p:?}, got {hit:?}");
        assert_eq!(rgba(&covered, p), rgba(&before, p), "the figure's pixel is unchanged at {p:?}");
    }
    dump("plain-animal-at-vine", &[("plain", &covered)]);
}

/// Fine vine detail has real depth: the leaf mat stands off the rock face by up to a quarter
/// voxel, with spill of at most another quarter. The plain expectation above (every animal
/// pixel in the covered voxel survives) held because a plain mark has no depth for an animal
/// to be behind. What it checked still holds: where the animal's body is nearer the camera
/// than the vine, the animal is drawn and picked with its colour unchanged. Where a leaf cube
/// lies between the eye and the body (the body pressed into the mat), the leaf is drawn and
/// picked as the vine cell. The vine's own depth comes from the same world without the animal.
#[test]
fn vine_mesh_fed_fine_animal_keeps_its_cell_where_it_is_in_front() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (root, face) = animal_vine();

    // The vine alone, drawn fine.
    let mut d = mesh(true);
    d.host.set_vine_fine(true);
    let (mut bare, _) = animal_fixture(false);
    first(&mut d, &bare, camera());
    seed(&mut bare, root, face);
    let frame = version(&mut d, &bare, false, seconds(&bare));
    let vine_only = fine_settled(&d, frame);
    let leaf = surface(&d);
    let rays = d.host.free_shown_camera().unwrap().view(SIZE).rays;
    let mut leaves = 0;
    for (i, h) in leaf.iter().enumerate() {
        let Some(h) = h.filter(|h| h.kind == 2) else { continue };
        leaves += 1;
        assert_eq!(h.cell, [10, 3, 4], "only the seeded vine cell at pixel {i}");
        // A plain mark fills the voxel to x = 11; fine detail stays within half a voxel of
        // the face at x = 10 (mat and spill). The ray's x is exact for this camera.
        let (o, _) = rays.at([(i % SIZE.0 as usize) as f32 + 0.5, (i / SIZE.0 as usize) as f32 + 0.5]);
        assert!(o[0] > 10.0 - 0.25 && o[0] < 10.5, "fine vine at x={} (pixel {i}) is not fine detail", o[0]);
    }
    assert!(leaves > 0, "fixture: the fine vine is drawn");
    drop(d);

    let mut d = mesh(true);
    d.host.set_vine_fine(true);
    let (mut live, animal) = animal_fixture(true);
    let animal = animal.unwrap();
    first(&mut d, &live, camera());
    let before = version(&mut d, &live, false, seconds(&live));
    let occupied = animal_in_cell(&d, animal);
    assert!(!occupied.is_empty(), "fixture: the frondgrazer is visible in the overlap voxel");
    let body: usize = surface(&d).iter()
        .filter(|h| h.is_some_and(|h| h.kind == 3)).count();

    seed(&mut live, root, face);
    let frame = version(&mut d, &live, false, seconds(&live));
    let covered = fine_settled(&d, frame);
    let hits = surface(&d);
    let figures = d.host.figure_pick().expect("the same world's figures");
    // A leaf nearer than the body by more than depth precision (1/64 voxel) is in front.
    let leaf_in_front = |p: (usize, usize), animal_depth: f32| leaf[offset(p)]
        .is_some_and(|h| h.kind == 2 && h.depth < animal_depth - 1.0 / 64.0);
    let mut hidden = 0;
    for &(p, depth) in &occupied {
        let hit = hits[offset(p)];
        if leaf_in_front(p, depth) {
            hidden += 1;
            let h = hit.unwrap_or_else(|| panic!("a leaf in front of the frondgrazer at {p:?}"));
            assert_eq!((h.kind, h.cell), (2, [10, 3, 4]), "the leaf in front of the body at {p:?}");
            assert!((h.depth - leaf[offset(p)].unwrap().depth).abs() < 1.0 / 64.0,
                "the leaf in front is the vine's own surface at {p:?}: {h:?}");
            continue;
        }
        let owner = hit.and_then(|h| h.figure()).map(|index| figures.figures[index].id);
        assert_eq!(owner, Some(animal), "the frondgrazer is in front of the vine and keeps its pixel at {p:?}, got {hit:?}");
        // A pixel beside a leaf edge may blend that leaf's samples.
        let (x, y) = p;
        let beside_leaf = (y - 1..=y + 1).any(|v| (x - 1..=x + 1)
            .any(|u| leaf[offset((u, v))].is_some_and(|h| h.kind == 2)));
        if !beside_leaf {
            assert_eq!(rgba(&covered, p), rgba(&before, p), "the figure's pixel is unchanged at {p:?}");
        }
    }
    assert!(hidden < occupied.len(), "the frondgrazer still reads in the vine's voxel");
    let shown: usize = hits.iter().filter(|h| h.is_some_and(|h| h.kind == 3)).count();
    eprintln!("fine vine over the frondgrazer: {hidden} of {} pixels in the covered voxel hidden; \
        {shown} of {body} animal pixels in the frame still show", occupied.len());
    dump("fine-animal-at-vine", &[("plain-before", &before), ("fine", &covered), ("vine-only", &vine_only)]);
}

#[test]
fn vine_mesh_core_ignores_tile_switch() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut live = plot(true);
    seed(&mut live, ROOT, LOWER);
    for fed in [true, false] {
        let _cpu = (!fed).then(CpuVinePack::enter);
        let tiles_on = {
            let mut d = mesh(true);
            // A live feed is dedicated automatically. An unfed capture opts in.
            if !fed { d.host.set_core_only(true); }
            let frame = first_with_feed(&mut d, &live, camera(), fed, |_| {});
            vine_at(&d, &frame, LOWER_PIXEL, [10, 3, 5], "core-only sink with tiles on");
            frame
        };
        let mut d = mesh(false);
        if !fed { d.host.set_core_only(true); }
        let tiles_off = first_with_feed(&mut d, &live, camera(), fed, |_| {});
        vine_at(&d, &tiles_off, LOWER_PIXEL, [10, 3, 5], "core-only sink with tiles off");
        same(&tiles_on, &tiles_off, &format!("core-only free picture ignores the tile switch (fed={fed})"));
    }
}

/// A shared sink's free camera skips the fixed view's vine tile: the free picture of a world
/// with a vine equals the bare wall's. The fixture's look is set on the first free camera
/// only, and the second (after the fixed view) takes the viewer's sampling choice: four
/// samples, asked for by name, as the free camera drew before Smooth was the default. Smooth's
/// arm then: at 67 % and 50 % the first free picture of each fresh install is the same for
/// the two worlds (nothing of one install's history or jitter reaches the next).
#[test]
fn vine_mesh_shared_keeps_the_fixed_strip() {
    use cubarium_voxel::registry::Antialiasing;
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut live = plot(true);
    let bare = plot(true);
    seed(&mut live, ROOT, LOWER);
    let _cpu = CpuVinePack::enter();
    let mut d = mesh(true);
    d.host.set_antialiasing(Antialiasing::FourSamples);
    let mut shared = |live: &Live| {
        d.host.set_free(true);
        let free = first_with_feed(&mut d, live, camera(), false, |_| {});
        no_plant(&d, LOWER_PIXEL, "the shared free camera skips the fixed-view tile");
        d.host.set_free(false);
        let fixed = (0..12).find_map(|_| d.frame().filter(|f| !f.free && f.generation == d.hook.generation))
            .expect("the same shared sink draws the fixed strip");
        let proj = d.host.shared.sink.lock().unwrap().as_ref().unwrap().proj;
        (free, fixed, proj)
    };
    let (base_free, base_fixed, _) = shared(&bare);
    let (free, fixed, proj) = shared(&live);
    same(&base_free, &free, "the shared sink's free picture is the bare wall");
    assert_eq!((base_fixed.width, base_fixed.height), (fixed.width, fixed.height));
    // The strip projects x directly, and raises the row by depth. Allow the
    // tile either on the wall or in the air voxel directly in front.
    let width = fixed.width as usize;
    let top = (proj.base - (4 * proj.s + 6 * proj.rise) as i32).max(0) as usize;
    let bottom = (proj.base - (3 * proj.s + 5 * proj.rise) as i32) as usize;
    let left = (10 * proj.s) as usize;
    let right = (11 * proj.s) as usize;
    assert!((top..bottom).any(|y| (left..right).any(|x| {
        let i = (y * width + x) * 4;
        base_fixed.rgba[i..i + 4] != fixed.rgba[i..i + 4]
    })), "the fixed picture shows the tile on the projected wall face");
    if let Some(dir) = std::env::var_os("CUBARIUM_VANISH_DUMP") {
        let dir = std::path::Path::new(&dir);
        std::fs::write(dir.join("independent-shared-free.rgba"), &free).unwrap();
        std::fs::write(dir.join("independent-shared-fixed.rgba"), &fixed.rgba).unwrap();
    }
    for ratio in [1.5f32, 2.0] {
        d.host.set_antialiasing(Antialiasing::Smooth);
        d.host.set_render_ratio(ratio);
        let mut smooth = |live: &Live| {
            d.host.set_free(true);
            assert_eq!(d.host.free_look().and_then(|l| l.temporal).map(|t| t.render_ratio), Some(ratio), "fixture: Smooth asked");
            let free = first_with_feed(&mut d, live, camera(), false, |_| {});
            d.host.set_free(false);
            free
        };
        let base = smooth(&bare);
        let free = smooth(&live);
        same(&base, &free, &format!("Smooth at ratio {ratio}: the shared sink's first free picture is the bare wall"));
    }
}

#[test]
fn vine_mesh_fed_wrap_draws_one_cell_on_the_air_side() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    for fine in [false, true] {
        let mut d = mesh(true);
        d.host.set_vine_fine(fine);
        for (topology, support, dir, cell, camera) in [
            (Topology::Ring, [31, 3, 6], FaceDir::PosX, [0, 3, 6],
                CoreCamera::orthographic([0.5, 3.5, 6.5], 0.0, 0.0, 5.6)),
            // A near perspective eye looks straight into the +z seam, from z=4.75.
            (Topology::Torus, [10, 3, 0], FaceDir::NegZ, [10, 3, 11],
                CoreCamera::perspective([10.5, 3.5, 11.5], 0.0, 0.0, 45.0, 6.75)),
        ] {
            let mut live = Live::new(topology);
            let [x, y, z] = support;
            live.world.apply(Command::SetMaterial { x: x.into(), y, z, material: Material::Rock });
            let [x, y, z] = cell;
            seed(&mut live, Site { x, y: y - 1, z }, Face::new(support[0], support[1], support[2], dir));
            let frame = first(&mut d, &live, camera);
            if fine {
                fine_seam(&d, fine_settled(&d, frame), topology, cell);
                continue;
            }
            // Both views center the wrapped air cell. Its half-width is 10 px
            // in the ring and 56 / (2 * 6.25 * tan(22.5°)) ≈ 10.82 px in the
            // torus. Allow one pixel at the outline for subpixel edge samples.
            vine_at(&d, &frame, (80, 56), cell, &format!("{topology:?}: the wrapped air cell is centered"));
            let hits = surface(&d);
            if topology == Topology::Torus {
                assert!(hits[offset((80, 56))].unwrap().depth < 12.0, "the near seam is visible");
            }
            for (i, h) in hits.into_iter().enumerate() {
                // A perspective torus shows farther laps of the whole world. The seam in
                // this lap is 6.25 voxels from the eye; the next copy is 12 voxels farther.
                if let Some(h) = h.filter(|h| h.kind == 2 && (topology == Topology::Ring || h.depth < 12.0)) {
                    assert_eq!(h.cell, cell, "{topology:?}: another vine cell at pixel {i}");
                    let (x, y) = (i % SIZE.0 as usize, i / SIZE.0 as usize);
                    assert!((68..92).contains(&x) && (44..68).contains(&y),
                        "{topology:?}: duplicated or misplaced vine at {x},{y}; camera {:?}",
                        d.host.free_shown_camera());
                }
            }
        }
    }
}

/// The seam case with fine vine detail. The plain mark fills the whole air cell, so the plain
/// case can ask for the cell's centre pixel; fine detail stands at most half a voxel off the
/// face (a mat up to a quarter voxel deep and spill of at most another quarter), so a view
/// along the face (the ring) does not reach the cell's centre. What the plain case checks
/// still holds and is checked from each vine pixel's surface point: the wrapped copy in view
/// draws the vine on the air side of the seam, inside its air cell widened by the spill, never
/// in the rock and never as the plain cell, and every pixel (and a pick) names that vine cell.
fn fine_seam(d: &Driver, frame: Vec<u8>, topology: Topology, cell: [u32; 3]) {
    let hits = surface(d);
    let rays = d.host.free_shown_camera().unwrap().view(SIZE).rays;
    // The face plane, the axis it is normal to, and which way the air lies, in this lap's
    // coordinates: the ring's rock [31, 3, 6] shows at x = -1 with its +x face at x = 0; the
    // torus's rock [10, 3, 0] shows at z = 12 with its -z face at z = 12.
    let (axis, plane, out) = match topology {
        Topology::Ring => (0, 0.0, 1.0),
        _ => (2, 12.0, -1.0),
    };
    let lo = std::array::from_fn::<f32, 3, _>(|a| if a == axis {
        if out > 0.0 { plane } else { plane - 1.0 }
    } else {
        cell[a] as f32 - 0.25
    });
    let hi = std::array::from_fn::<f32, 3, _>(|a| if a == axis { lo[a] + 1.0 } else { cell[a] as f32 + 1.25 });
    // Surface points come from one pixel's sample; allow 1/16 voxel.
    let tol = 1.0 / 16.0;
    let mut drawn = Vec::new();
    for (i, h) in hits.iter().enumerate() {
        // The perspective torus's next lap is 12 voxels farther than this seam.
        let Some(h) = h.filter(|h| h.kind == 2 && (topology == Topology::Ring || h.depth < 12.0)) else { continue };
        let (x, y) = (i % SIZE.0 as usize, i / SIZE.0 as usize);
        assert_eq!(h.cell, cell, "{topology:?} fine: another vine cell at {x},{y}");
        let (o, dir) = rays.at([x as f32 + 0.5, y as f32 + 0.5]);
        let p = std::array::from_fn::<f32, 3, _>(|a| o[a] + h.depth * dir[a]);
        assert!((0..3).all(|a| p[a] > lo[a] - tol && p[a] < hi[a] + tol),
            "{topology:?} fine: vine at {x},{y} lies at {p:?}, outside the air cell {lo:?}..{hi:?}");
        // On the air side, within mat and spill of the face: a plain cell would reach the far
        // side of the air cell.
        let off = (p[axis] - plane) * out;
        assert!(off > -tol && off < 0.5 + tol,
            "{topology:?} fine: vine at {x},{y} stands {off} voxels off the seam's face, at {p:?}");
        drawn.push((x, y));
    }
    assert!(!drawn.is_empty(), "{topology:?} fine: the wrapped copy draws the vine");
    let counts = d.host.vine_counts().map(|(_, c)| c);
    assert!(counts.is_some_and(|c| c.submitted_quads > 0), "{topology:?}: fine quads submitted: {counts:?}");
    // The drawn pixel nearest the picture's centre picks the same cell.
    let &at = drawn.iter().min_by_key(|(x, y)| (*x as i64 - 80).pow(2) + (*y as i64 - 56).pow(2)).unwrap();
    let pick = vine_pixel_pick(d, at);
    assert_eq!(pick.hit.map(|h| (h.kind, h.cell)), Some((2, cell)), "{topology:?} fine: pick at {at:?}: {pick:?}");
    dump(&format!("fine-seam-{topology:?}"), &[("fine", &frame)]);
}

fn vine_pixel_pick(d: &Driver, (x, y): (usize, usize)) -> FreePick {
    let at = (x as u32, y as u32);
    d.host.free_set_pointer(Some(at), 0.0);
    for _ in 0..12 {
        let _ = d.frame();
        if let Some(pick) = d.host.free_pick().filter(|pick| pick.at == at) {
            return pick;
        }
    }
    panic!("no hosted pick at {at:?}");
}

#[test]
fn vine_cells_coarse_figure_straddles_cover_and_picks() {
    figure_straddles_vine(false);
}

#[test]
fn one_sample_vine_depth_keeps_the_coarse_figure_and_pick() {
    figure_straddles_vine(true);
}

fn figure_straddles_vine(one_sample: bool) {
    use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};

    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = mesh(true);
    if one_sample {
        use cubarium_gpu::wgpu_backend::render_core::{Antialias, Primary};
        d.host.free_edit_look(|l| { l.primary = Primary::Mesh { samples: 1 }; l.aa = Antialias::None; });
    }
    let mut live = plot(false);
    // The wall runs beside the animal. Only one +x face will be covered.
    for z in 2..=8 {
        live.world.apply(Command::SetMaterial { x: 9, y: 3, z, material: Material::Rock });
    }
    assert!(live.fauna.apply(&live.world, AnimalCommand::IntroduceFounder {
        x: 10,
        z: 5,
        founder: Founder::Browser,
        stores: StartingStores::FULL,
        heading_rad: 0.0,
    }));
    let animal = live.fauna.view().animals[0].id;
    live.fauna.body_mut(animal).pose.z = 5.75 * live.world.config().voxel_m;
    let cam = CoreCamera::orthographic([10.5, 3.75, 5.5], 0.0, 0.0, 7.0);
    first(&mut d, &live, cam);
    let before = version(&mut d, &live, false, seconds(&live));

    let hits = surface(&d);
    let figures = d.host.figure_pick().unwrap();
    let rays = d.host.free_shown_camera().unwrap().view(SIZE).rays;
    let point = |p: (usize, usize)| {
        let hit = hits[offset(p)]?;
        let i = hit.figure()?;
        if figures.figures[i].id != animal { return None; }
        let (o, d) = rays.at([p.0 as f32 + 0.5, p.1 as f32 + 0.5]);
        Some(std::array::from_fn::<_, 3, _>(|axis| o[axis] + hit.depth * d[axis]))
    };
    // Use interior samples for exact colour comparisons. At an antialiased edge the
    // uncovered samples can legitimately change from sky or rock to vine.
    let body: Vec<_> = (1..SIZE.1 as usize - 1).flat_map(|y| (1..SIZE.0 as usize - 1).map(move |x| (x, y)))
        .filter_map(|p @ (x, y)| {
            let at = point(p)?;
            let interior = (y - 1..=y + 1).all(|v| (x - 1..=x + 1).all(|u| point((u, v)).is_some()));
            interior.then_some((p, at))
        })
        .collect();
    let &(inside, at) = body.iter().find(|(_, [x, y, z])| {
        (10.1..10.9).contains(x) && (3.1..3.9).contains(y) && (2.05..8.95).contains(z)
            && z.fract() > 0.05 && z.fract() < 0.95
    }).expect("fixture: a visible interior animal pixel in a coverable air voxel");
    let z = at[2].floor() as u32;
    let air = [10, 3, z];
    let &(outside, _) = body.iter().find(|(_, [x, y, _])| {
        *x < 9.9 || *x > 11.1 || *y > 4.1 || *y < 2.9
    }).expect("fixture: another interior pixel projects clear of the vine");

    seed(&mut live, Site { x: 10, y: 2, z }, Face::new(9, 3, z, FaceDir::PosX));
    let covered = version(&mut d, &live, false, seconds(&live));
    let covered_hits = surface(&d);
    for p in [inside, outside] {
        assert_eq!(rgba(&covered, p), rgba(&before, p), "the figure keeps its colour at {p:?}");
        let hit = covered_hits[offset(p)].expect("the figure has a surface");
        assert!(hit.figure().is_some(), "expected a figure at {p:?}, got {hit:?}");
        assert_eq!(hit.depth.to_bits(), hits[offset(p)].unwrap().depth.to_bits(), "figure depth at {p:?}");
    }
    let pick = vine_pixel_pick(&d, inside);
    assert_eq!((pick.animal, pick.hit.map(|h| h.kind)), (Some(animal), Some(3)), "animal over {air:?}: {pick:?}");
}

#[test]
fn vine_cells_unoccupied_cover_draws_and_picks() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = mesh(true);
    let mut live = plot(true);
    let before = first(&mut d, &live, camera());
    seed(&mut live, ROOT, LOWER);
    let covered = version(&mut d, &live, false, seconds(&live));
    assert_ne!(rgba(&covered, LOWER_PIXEL), rgba(&before, LOWER_PIXEL));
    vine_at(&d, &covered, LOWER_PIXEL, [10, 3, 5], "plain vine");
    let pick = vine_pixel_pick(&d, LOWER_PIXEL);
    assert_eq!((pick.animal, pick.stand, pick.hit.map(|h| (h.kind, h.cell))),
        (None, None, Some((2, [10, 3, 5]))), "{pick:?}");
}

#[test]
fn vine_stamp_picks_match_fresh_installs_across_fine_detail_and_reload() {
    use crate::voxel::FineDetail;

    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = mesh(true);
    d.host.set_fine_enabled(true);
    d.host.set_fine_detail(FineDetail::Normal);
    let mut live = plot(true);
    // Leave a baked plant in view as the vine revisions and the fine level change.
    ripe(&mut live, 15);
    let id = seed(&mut live, ROOT, LOWER);
    let picks = |d: &Driver| [LOWER_PIXEL, UPPER_PIXEL].map(|pixel| {
        let p = vine_pixel_pick(d, pixel);
        (p.hit, p.stand, p.animal)
    });
    let mut versions = Vec::new();
    for (step, detail) in [FineDetail::Normal, FineDetail::Fine, FineDetail::Fine, FineDetail::Normal]
        .into_iter().enumerate()
    {
        d.host.set_fine_detail(detail);
        match step {
            0 => { first(&mut d, &live, camera()); }
            1 => {
                assert!(live.flora.cover_face(&live.world, id, UPPER, 1.0));
                assert!(live.flora.set_spur(LOWER, SpurPhase::Flower, 1.0));
                version(&mut d, &live, false, seconds(&live));
            }
            2 => {
                // Clip just the upper cell. The lower one changes accent on the same post.
                live.world.apply(Command::SetMaterial { x: 10, y: 4, z: 5, material: Material::Rock });
                assert!(live.flora.set_spur(LOWER, SpurPhase::Fruit, 1.0));
                version(&mut d, &live, false, seconds(&live));
            }
            3 => {
                let (_, world, flora, _) = saved(&live);
                live.world = cubarium_voxel::World::load(&world).unwrap();
                live.flora = cubarium_voxel_flora::snapshot::decode_in_world(&flora, &live.world).unwrap();
                first(&mut d, &live, camera());
            }
            _ => unreachable!(),
        }
        let observed = picks(&d);
        assert_eq!((observed[0].0.map(|h| (h.kind, h.cell)), observed[0].1, observed[0].2),
            (Some((2, [10, 3, 5])), None, None), "lower vine at step {step}");
        if step == 1 {
            assert_eq!((observed[1].0.map(|h| (h.kind, h.cell)), observed[1].1, observed[1].2),
                (Some((2, [10, 4, 5])), None, None), "new upper vine");
        }
        let (_, world, flora, _) = saved(&live);
        versions.push((detail, world, flora, observed));
    }

    for (step, (detail, world, flora, expected)) in versions.into_iter().enumerate() {
        live.world = cubarium_voxel::World::load(&world).unwrap();
        live.flora = cubarium_voxel_flora::snapshot::decode_in_world(&flora, &live.world).unwrap();
        d.host.set_fine_detail(detail);
        first(&mut d, &live, camera());
        assert_eq!(picks(&d), expected, "freshly installed picks at step {step}");
    }
}

/// VINE-VRAM: the fine vine under the free camera's video-memory fit.
#[path = "vine_fit.rs"]
mod vine_fit;

/// VINE-ASIDE: the independent pass on the vines chosen on the lister thread.
#[path = "vine_aside_indep_tests.rs"]
mod vine_aside_indep;
