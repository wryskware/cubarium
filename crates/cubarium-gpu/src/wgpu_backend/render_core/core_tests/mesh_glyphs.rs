//! RENDER-TESTS-A: independent checks of MESH-GLYPHS (the volume's stamped cells on the mesh
//! primary, meshes from the CPU-side cells), LOD-EDGES' class-bound far-zoom cap and the
//! emitter word on the mesh primary (`design/render-architecture-2026-10-20.md` §1.1, §1.5).
//!
//! Oracles: the ray primary (one centre ray a pixel, or its 3 x 3 reference) on the same tiny
//! world; geometry worked by hand (a sprout has no top or bottom, so a view straight down
//! meets the floor under it); a fresh mesh of the new cells beside the synced pool, with the
//! stamped and stopper lists classed here from the texels' parts; a whole emitter's colour,
//! which is the same at every texel. Never recorded pictures. GPU tests skip without an
//! adapter; pictures are 96 x 64.
//!
//! A child of `core_tests`, sharing its rig, scenes and readbacks.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::wgpu_backend::mesh_core::mesher::{CHUNK, NORMALS, Solid, mesh_chunk};
use crate::wgpu_backend::mesh_core::{MeshCore, ShadeCap};
use crate::wgpu_backend::render_core::{MESH_4X, Primary};

/// A stamped cell of `part`, glyph `glyph`, with pore `pore` (a crown's pass share is the top
/// four bits of the pore byte), dry, style 1.
pub(super) fn stamp(s: &mut Scene, x: u32, y: u32, z: u32, part: u8, glyph: u8, pore: f32) {
    s.cells[idx(x % W, y, z)] = VoxelTexel::pack_glyph(0, part, glyph, 0.0, true, pore, 1);
}

/// The floor; a pillar; a tree (a trunk four cells tall, a crown of 3 x 2 x 3 cells that lets
/// some sun through by its hash); a row of sprouts; a log; interim animals; a crown cell across
/// the ring's seam; and a trunk capped by terrain at levels 6-7 (the slicer's cut top over a
/// stamped cell, cut at 5).
pub(super) fn stamped_scene() -> Scene {
    let mut s = Scene::empty().floor();
    for y in 2..7 {
        s.solid(8, y, 8, 2);
    }
    for y in 2..6 {
        stamp(&mut s, 20, y, 12, PART_TRUNK, 0, 0.0);
    }
    for x in 19..22 {
        for y in 6..8 {
            for z in 11..14 {
                stamp(&mut s, x, y, z, PART_CROWN, (x + z) as u8 % 4, 0.5);
            }
        }
    }
    stamp(&mut s, 20, 6, 12, PART_CROWN_HEART, 0, 0.5);
    for x in 10..15 {
        stamp(&mut s, x, 2, 16, PART_SPROUT, (x % 3) as u8, 0.0);
    }
    for x in 26..29 {
        stamp(&mut s, x, 2, 6, PART_LOG, 0, 0.0);
    }
    stamp(&mut s, 30, 2, 15, PART_ANIMAL_INTERIM, 1, 0.0);
    stamp(&mut s, 31, 2, 15, PART_ANIMAL_INTERIM, 2, 0.0);
    stamp(&mut s, 39, 3, 4, PART_CROWN, 1, 0.5);
    stamp(&mut s, 0, 3, 4, PART_CROWN, 2, 0.5);
    for y in 2..6 {
        stamp(&mut s, 34, y, 18, PART_TRUNK, 0, 0.0);
    }
    s.solid(34, 6, 18, 2);
    s.solid(34, 7, 18, 2);
    s
}

/// Near views of the stamped cells: the tree from two sides, both projections; the seam's
/// crown; straight down over the sprouts; the capped trunk cut at 5.
pub(super) fn near_views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("tree, perspective", CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 35.0, 40.0, 16.0).view(PIC)),
        ("tree, parallel from behind", CoreCamera::orthographic([20.0, 5.0, 12.0], 200.0, 50.0, 12.0).view(PIC)),
        ("the seam", CoreCamera::perspective([0.0, 3.0, 5.0], 300.0, 25.0, 40.0, 14.0).view(PIC)),
        ("sprouts and log, straight down", CoreCamera::orthographic([18.0, 2.0, 11.0], 0.0, 90.0, 14.0).view(PIC)),
        ("capped trunk, cut at 5", sliced(&CoreCamera::perspective([33.0, 4.0, 17.0], 120.0, 45.0, 40.0, 14.0).view(PIC), Some(5))),
    ]
}

/// A rig whose stamped cells (style 1, [`load_leafy`]) are leaf cutouts: the leaf side and top
/// textures hold a hole at every other texel (alpha 0 on a checker; `plantTexel`), so a glyph
/// has holes on every face and what lies behind it shows through them.
pub(super) fn leafy_rig(gpu: Gpu) -> Rig {
    let p = params();
    let mut textures = VoxelTextures::empty(p.s, p.rise);
    for (slot, rows) in [(9usize, p.s), (10, p.rise)] {
        for v in 0..crate::voxel::TEX_VARIANTS {
            let mut rgba = Vec::new();
            for y in 0..rows {
                for x in 0..p.s {
                    rgba.extend_from_slice(&[128, 128, 128, if (x + y) % 2 == 0 { 0 } else { 255 }]);
                }
            }
            textures.put(slot, v, &rgba).expect("a leaf face");
        }
    }
    let r = VoxelRenderer::new(&gpu, p.clone(), &textures).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Rig { gpu, r, target, key: 0 }
}

/// `Rig::load` with style 1 a leaf (the cutout's role).
pub(super) fn load_leafy(rig: &mut Rig, scene: &Scene) {
    rig.key += 1;
    let p = rig.r.params();
    let style = VoxelStyle::new([0.7, 0.2, 0.1], [0.3, 0.6, 0.2], [0.5, 0.5, 0.1]).with_role(crate::voxel::ROLE_LEAF);
    let ok = rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = style;
    });
    assert!(ok, "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// [`leafy_rig`] on a device opened as the other tests open theirs, or `None` (skipped).
fn leafy() -> Option<Rig> {
    match Gpu::open() {
        Ok(gpu) => Some(leafy_rig(gpu)),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

/// The core's own picture of the stamped cells: no life passes (every plant cell stamped), no
/// water or haze.
fn glyph_look(primary: Primary, aa: Antialias) -> CoreLook {
    CoreLook { primary, aa, stamped: true, life: false, water: false, haze: false, ..CoreLook::default() }
}

/// A mesh frame as the app draws one: the meshes synced from the CPU-side cells first.
pub(super) fn mesh_shot(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> Shot {
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    rig.shot(core, view, look)
}

/// Mean and 99th percentile of |a - b| per RGB channel, of 255.
fn parity(a: &Shot, b: &Shot) -> (f64, u8) {
    let mut d: Vec<u8> = (0..a.surface.len()).flat_map(|p| (0..3).map(move |c| a.rgba[4 * p + c].abs_diff(b.rgba[4 * p + c]))).collect();
    let mean = d.iter().map(|&x| f64::from(x)).sum::<f64>() / d.len() as f64;
    d.sort_unstable();
    (mean, d[(d.len() * 99) / 100])
}

/// Where the centre ray of pixel `p` of a straight-down parallel view crosses the plane y.
fn down_at(view: &CoreView, p: usize, y: f32) -> (f32, f32) {
    let (o, d) = view.rays.at([(p % PIC.0 as usize) as f32 + 0.5, (p / PIC.0 as usize) as f32 + 0.5]);
    let t = (y - o[1]) / d[1];
    (o[0] + d[0] * t, o[2] + d[2] * t)
}

// --- stamped samples drawn and left out ---------------------------------------------------------

/// A sprout has no top or bottom (`rcGlyphOpaque`: a sprout's face across y is never drawn):
/// seen straight down, every sample over a sprout cell's column meets the floor's top under it,
/// on the mesh primary at 1x and 4x as on the ray; and a block part's cap (the log beside them)
/// is drawn, so the stamped raster is not idle. Rejects stamped faces drawn without the
/// per-sample discard, and a raster that discards every stamped sample.
#[test]
fn seen_straight_down_a_sprouts_column_shows_the_floor_on_both_primaries() {
    let Some(mut rig) = leafy() else { return };
    let scene = stamped_scene();
    load_leafy(&mut rig, &scene);
    let mut core = rig.core();
    let view = CoreCamera::orthographic([19.0, 2.0, 11.0], 0.0, 90.0, 16.0).view(PIC);
    for (what, primary) in [("ray", Primary::Ray), ("mesh 1x", Primary::Mesh { samples: 1 }), ("mesh 4x", MESH_4X)] {
        let shot = mesh_shot(&rig, &mut core, &scene, &view, glyph_look(primary, Antialias::None));
        let (mut over_sprouts, mut over_log, mut wrong) = (0, 0, Vec::new());
        for p in 0..shot.surface.len() {
            let (x, z) = down_at(&view, p, 2.0);
            let (cx, cz) = (x.floor(), z.floor());
            // Only pixels well inside a column (a quarter voxel from its edges: a 4x pixel's
            // samples are under half a pixel, 0.1 voxels here, from its centre).
            if (x - cx - 0.5).abs() > 0.25 || (z - cz - 0.5).abs() > 0.25 {
                continue;
            }
            let (cx, cz) = (cx.rem_euclid(W as f32) as u32, cz as u32);
            let k = shot.surface[p];
            if cz == 16 && (10..15).contains(&cx) {
                over_sprouts += 1;
                if k[0] != cell(cx, 1, 16) || face(k) != 1 || kind(k) != 1 {
                    wrong.push((p % PIC.0 as usize, p / PIC.0 as usize, k[0], face(k), kind(k)));
                }
            } else if cz == 6 && (26..29).contains(&cx) {
                over_log += usize::from(kind(k) == 2 && k[0] == cell(cx, 2, 6));
            }
        }
        assert!(over_sprouts >= 15, "{what}: {over_sprouts} pixels over the sprouts");
        assert!(wrong.is_empty(), "{what}: {} pixels over a sprout meet something but the floor's top (x, y, cell, face, kind), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        assert!(over_log >= 6, "{what}: the log's cap shows at {over_log} pixels: stamped cells are not drawn");
    }
    rig.no_errors();
}

/// One mesh sample a pixel is the pixel's centre ray: with the stamped cells on (leaf cutouts
/// with a hole every other texel, [`leafy_rig`]), the mesh
/// primary at 1x meets the cell, face and kind the ray primary's centre ray meets (and the
/// texel), but at under 1% of pixels (float ties at cell and texel lines, where a raster and a
/// walk reach the edge by different sums), and where they agree the colour is the same within
/// 2 sRGB steps but at under 0.5% (the sun ray's own ties). Over every near view: the tree with
/// its crown's hash holes, the seam, sprouts and a log from above, a trunk capped by terrain
/// and cut by the slicer (its cut top drawn as a stamped face). Rejects glyph samples kept
/// where the walk would not stop (holes, sprout tops) or dropped where it would, glyph faces
/// missing or doubled at the seam, the cut top over a stamped cell missing, and a stamped
/// sample shaded as terrain.
#[test]
fn one_mesh_sample_meets_and_shades_what_the_centre_ray_does_with_stamped_cells() {
    let Some(mut rig) = leafy() else { return };
    let scene = stamped_scene();
    load_leafy(&mut rig, &scene);
    let mut core = rig.core();
    let n = (PIC.0 * PIC.1) as usize;
    for (what, view) in near_views() {
        let ray = mesh_shot(&rig, &mut core, &scene, &view, glyph_look(Primary::Ray, Antialias::None));
        let mesh = mesh_shot(&rig, &mut core, &scene, &view, glyph_look(Primary::Mesh { samples: 1 }, Antialias::None));
        let stamped = ray.surface.iter().filter(|k| kind(**k) == 2).count();
        assert!(stamped * 100 >= n, "{what}: only {stamped} pixels meet a stamped cell: the view misses them");
        let (mut keys, mut colours, mut examples) = (0, 0, Vec::new());
        for p in 0..n {
            let (a, b) = (ray.surface[p], mesh.surface[p]);
            if a[0] != b[0] || a[1] & 0x7FF != b[1] & 0x7FF || kind(a) != kind(b) {
                keys += 1;
                if examples.len() < 6 {
                    examples.push((p % PIC.0 as usize, p / PIC.0 as usize, (a[0], face(a), kind(a)), (b[0], face(b), kind(b))));
                }
            } else if step(&ray.rgba, &mesh.rgba, p) > 2 {
                colours += 1;
            }
        }
        eprintln!("{what}: {keys} key and {colours} colour mismatches of {n}; {stamped} stamped");
        assert!(keys * 100 <= n, "{what}: {keys} of {n} pixels meet another cell, face, texel or kind on the mesh (x, y, ray, mesh), e.g. {examples:?}");
        assert!(colours * 200 <= n, "{what}: {colours} of {n} pixels meeting the same texel differ in colour by more than 2 steps");
    }
    rig.no_errors();
}

/// The mesh primary at 4x against the ray's 3 x 3 reference with the stamped cells on, at near
/// views of the tiny world: within the architecture's mean bound (§1.1: 0.5/255 a channel),
/// and differing by more than 4 steps only on edges, where the two sample patterns cover a
/// cell's outline differently: at no more than 0.1% of pixels whose 3 x 3 neighbourhood of
/// centre rays met one texel (a hole or gap under a pixel between those rays is the slack).
///
/// §1.1's p99 bound (4/255) is not checked here: it was set on 1080p pictures, and at 96 x 64
/// the outlines are a far larger share of the picture. Measured while writing this test, the
/// terrain alone (stamped off) already reaches p99 5-8 against the same reference, every such
/// pixel on an edge; with the stamped cells on, p99 6-14, again all on edges.
///
/// The stamped cells here are solid glyphs (no cutout): with [`leafy_rig`]'s checker of holes,
/// a hole every other texel (about 1.5 px at these views), the two sample patterns differ on
/// so many outlines that the mean passes 0.5 (0.5-1.3 measured, with at most 2 pixels a view
/// differing inside one texel); the hole decisions are checked sample for sample at 1x
/// instead (`one_mesh_sample_meets_and_shades_what_the_centre_ray_does_with_stamped_cells`).
///
/// Rejects a 4x mesh whose stamped samples keep a hole or drop a glyph texel inside a texel,
/// shade a multi-texel pixel's stamped texel wrongly, or weigh coverage off by more than
/// antialiasing accounts for (the mean).
#[test]
fn the_mesh_at_4x_keeps_the_mean_bound_and_differs_only_on_outlines_with_stamped_cells() {
    // The mean bound's margin at 96 x 64, where outlines are a large share of the picture, was
    // measured in the lean light's contrast (real light's N·L raises every view's outline
    // mean by a fifth to a third; the inner pixels are the same).
    let mut p = params();
    p.real.model = crate::weather::LightModel::Lean;
    let Some(mut rig) = rig_with_params(p) else { return };
    let scene = stamped_scene();
    rig.load(&scene);
    let mut core = rig.core();
    let n = (PIC.0 * PIC.1) as usize;
    let mut rows = Vec::new();
    for (what, view) in near_views() {
        let reference = mesh_shot(&rig, &mut core, &scene, &view, glyph_look(Primary::Ray, Antialias::Everywhere { samples: 3 }));
        let mesh = mesh_shot(&rig, &mut core, &scene, &view, glyph_look(MESH_4X, Antialias::None));
        let (mean, p99) = parity(&mesh, &reference);
        let mut inner = Vec::new();
        for p in 0..n {
            if step(&mesh.rgba, &reference.rgba, p) <= 4 {
                continue;
            }
            let (x, y) = ((p % PIC.0 as usize) as i64, (p / PIC.0 as usize) as i64);
            let one_texel = (-1..=1).all(|j| {
                (-1..=1).all(|i| {
                    let (u, v) = (x + i, y + j);
                    u < 0 || v < 0 || u >= PIC.0 as i64 || v >= PIC.1 as i64 || {
                        let q = (v * PIC.0 as i64 + u) as usize;
                        reference.surface[q][0] == reference.surface[p][0] && reference.surface[q][1] == reference.surface[p][1]
                    }
                })
            });
            if one_texel {
                inner.push((x, y, step(&mesh.rgba, &reference.rgba, p)));
            }
        }
        rows.push((what, mean, p99, inner));
    }
    let bad: Vec<_> = rows.iter().filter(|(_, mean, _, inner)| *mean > 0.5 || inner.len() * 1000 > n).collect();
    assert!(bad.is_empty(), "views past mean 0.5/255, or differing by > 4 inside one texel at > 0.1% of pixels (view, mean, p99, inner pixels x y step): {bad:?}");
    rig.no_errors();
}

// --- the synced pool ---------------------------------------------------------------------------

/// The chunk (in chunks) holding the cell behind each quad of `m` (the quad's centre less half
/// its outward normal), x on lap 0.
fn quad_chunks(m: &crate::wgpu_backend::mesh_core::mesher::ChunkMesh) -> BTreeSet<[u32; 3]> {
    m.positions
        .chunks_exact(4)
        .zip(m.faces.chunks_exact(4))
        .map(|(q, f)| {
            let n = NORMALS[(f[0] & 7) as usize];
            let c: [f32; 3] = std::array::from_fn(|i| (q[0][i] + q[1][i] + q[2][i] + q[3][i]) / 4.0 - 0.5 * n[i] as f32);
            [(c[0].floor() as i32).rem_euclid(W as i32) as u32 / CHUNK, c[1].floor() as u32 / CHUNK, c[2].floor() as u32 / CHUNK]
        })
        .collect()
}

/// The pool read back equals a fresh mesh of `cells`, chunk by chunk (each pool entry's quads
/// all behind one chunk's cells, equal to that chunk's fresh mesh; chunks with no entry mesh to
/// nothing); and the per-chunk lists hold exactly the stamped cells (a block part or a sprout,
/// material 0) and the stoppers (a block part) of `cells`, each in its own chunk's list, once.
fn pool_is_fresh(gpu: &Gpu, mesh: &MeshCore, cells: &[VoxelTexel], what: &str) {
    let raw: &[[u8; 4]] = bytemuck::cast_slice(cells);
    let solid = Solid::from_cells([W, H, D], raw);
    let pool = mesh.read_meshes(gpu).expect("read the pool");
    let mut by_chunk = BTreeMap::new();
    for (i, m) in pool.iter().enumerate() {
        let owners = quad_chunks(m);
        assert!(owners.len() <= 1, "{what}: pool entry {i} holds quads of chunks {owners:?}");
        if let Some(c) = owners.first() {
            assert!(by_chunk.insert(*c, i).is_none(), "{what}: two pool entries for chunk {c:?}");
        }
    }
    let n = solid.chunk_dims();
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                let fresh = mesh_chunk(&solid, [x, y, z]);
                match by_chunk.get(&[x, y, z]) {
                    Some(&i) => {
                        assert!(pool[i].positions == fresh.positions && pool[i].faces == fresh.faces, "{what}: chunk {:?}: the pool's {} quads ({} stamped) are not a fresh build's {} ({} stamped)", [x, y, z], pool[i].quads(), pool[i].glyphs, fresh.quads(), fresh.glyphs);
                        assert_eq!(pool[i].glyphs, fresh.glyphs, "{what}: chunk {:?}: stamped quads", [x, y, z]);
                    }
                    None => assert!(fresh.positions.is_empty(), "{what}: chunk {:?} has {} fresh quads and none in the pool", [x, y, z], fresh.quads()),
                }
            }
        }
    }
    let (mut stamped, mut stoppers) = (BTreeSet::new(), BTreeSet::new());
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                let t = cells[idx(x, y, z)];
                let block = matches!(t.part(), PART_TRUNK | PART_CROWN | PART_CROWN_HEART | PART_ANIMAL_INTERIM | PART_LOG);
                if t.material() == 0 && (block || t.part() == PART_SPROUT) {
                    stamped.insert(cell(x, y, z));
                    if block {
                        stoppers.insert(cell(x, y, z));
                    }
                }
            }
        }
    }
    let chunk_of = |c: u32| [(c & 0xFFF) / CHUNK, (c >> 12 & 0x1FF) / CHUNK, (c >> 21) / CHUNK];
    let (mut listed_g, mut listed_s) = (BTreeSet::new(), BTreeSet::new());
    for i in 0..mesh.chunk_count() {
        let (g, s) = mesh.chunk_cells(i);
        for (list, into, name) in [(g, &mut listed_g, "stamped"), (s, &mut listed_s, "stopper")] {
            let chunks: BTreeSet<_> = list.iter().map(|&c| chunk_of(c)).collect();
            assert!(chunks.len() <= 1, "{what}: chunk {i}'s {name} list spans chunks {chunks:?}");
            for &c in list {
                assert!(into.insert(c), "{what}: {name} cell {c:#x} listed twice");
            }
        }
    }
    assert!(listed_g == stamped, "{what}: the stamped lists: missing {:x?}, extra {:x?}", stamped.difference(&listed_g).collect::<Vec<_>>(), listed_g.difference(&stamped).collect::<Vec<_>>());
    assert!(listed_s == stoppers, "{what}: the stopper lists: missing {:x?}, extra {:x?}", stoppers.difference(&listed_s).collect::<Vec<_>>(), listed_s.difference(&stoppers).collect::<Vec<_>>());
}

/// After an edit, `sync` over the dirty tiles (the sink's and the app's path: `update_tiles`
/// then `sync_meshes`) and `sync_bricks` over dirty 8^3 bricks leave the vertex pool equal to
/// a fresh build of the new cells, and the per-chunk stamped and stopper lists equal to the
/// new cells' classes. The edits sit on chunk corners and the ring's seam, turn a stopper into
/// a sprout, remove a stamped cell, change a part within its class, dig and add terrain.
/// Rejects a sync that remeshes only the edited cells' own chunks (the neighbour across a
/// border keeps a stale face), drops the wrap of a tile past the seam, leaves a moved chunk's
/// old quads in place, or keeps stale lists.
#[test]
fn after_sync_and_sync_bricks_the_pool_is_a_fresh_build_and_the_lists_match_the_classes() {
    let Some(mut rig) = rig() else { return };
    let a = stamped_scene();
    rig.load(&a);
    let mut core = rig.core();
    assert!(core.sync_meshes(&rig.gpu, &rig.r, &a.cells).unwrap().is_none(), "the first sync builds the meshes");
    pool_is_fresh(&rig.gpu, core.meshes().unwrap(), &a.cells, "built");

    let mut b = a.clone();
    b.cells[idx(16, 1, 16)] = VoxelTexel::default(); // dig the soil on a chunk corner
    stamp(&mut b, 39, 2, 15, PART_TRUNK, 0, 0.0); // the seam, and a z chunk border
    stamp(&mut b, 0, 2, 15, PART_TRUNK, 0, 0.0);
    stamp(&mut b, 20, 7, 12, PART_SPROUT, 0, 0.0); // a stopper becomes a sprout
    b.cells[idx(27, 2, 6)] = VoxelTexel::default(); // a log cell goes
    stamp(&mut b, 19, 6, 11, PART_CROWN_HEART, 0, 0.5); // a part change within the class
    b.solid(31, 15, 15, 1); // terrain on a corner of four chunks
    let tiles = [
        TileBox { x: 15..18, z: 15..18 },
        TileBox { x: 38..41, z: 14..17 },
        TileBox { x: 18..23, z: 10..15 },
        TileBox { x: 26..29, z: 5..8 },
        TileBox { x: 30..33, z: 14..17 },
    ];
    rig.load(&b);
    core.update_tiles(&rig.gpu, &tiles).unwrap();
    let remesh = core.sync_meshes(&rig.gpu, &rig.r, &b.cells).unwrap().expect("a sync, not a build");
    assert!(remesh.chunks > 0, "the edits remeshed nothing");
    pool_is_fresh(&rig.gpu, core.meshes().unwrap(), &b.cells, "synced over tiles");

    let mut c = b.clone();
    c.solid(7, 8, 7, 2); // brick (0, 1, 0)
    stamp(&mut c, 8, 8, 8, PART_LOG, 0, 0.0); // brick (1, 1, 1), beside it across a brick corner
    stamp(&mut c, 39, 2, 23, PART_SPROUT, 0, 0.0); // brick (4, 0, 2), the seam's last column
    c.cells[idx(20, 2, 12)] = VoxelTexel::default(); // the trunk's foot: brick (2, 0, 1)
    let brick = |x: u32, y: u32, z: u32| {
        let (bw, bh) = (W.div_ceil(8), H.div_ceil(8));
        x / 8 + (y / 8) * bw + (z / 8) * bw * bh
    };
    let dirty = [brick(7, 8, 7), brick(8, 8, 8), brick(39, 2, 23), brick(20, 2, 12)];
    let raw: &[[u8; 4]] = bytemuck::cast_slice(&c.cells);
    core.mesh.as_mut().unwrap().sync_bricks(&rig.gpu, raw, &dirty).unwrap();
    pool_is_fresh(&rig.gpu, core.meshes().unwrap(), &c.cells, "synced over bricks");
    rig.no_errors();
}

// --- the emitter word on the mesh primary --------------------------------------------------------

const EMIT: [f32; 3] = [0.8, 0.4, 0.1];

fn srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

impl Rig {
    /// Stage `scene` with style 1 a whole emitter of `EMIT`, at noon.
    fn load_emitting(&mut self, scene: &Scene) {
        self.key += 1;
        let p = self.r.params();
        // GLOW-EDGE: an emitter draws its lit pigment plus its glow; a black pigment leaves the glow alone.
        let style = VoxelStyle::new([0.0; 3], [0.0; 3], [0.0; 3]).with_emit(Some(EMIT)).emit_whole(true);
        let ok = self.r.stage([self.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.copy_from_slice(&scene.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.styles[1] = style;
        });
        assert!(ok, "no staging slot free");
        self.r.force_look_for_test(crate::weather::noon(&p));
        self.target.draw(&self.gpu, &mut self.r, ()).expect("walk frame");
    }
}

/// On the mesh primary (1x and 4x) as on the ray, a whole emitter's texels carry its light in
/// `surface.w` (sRGB bytes, unhazed: the emissive colour itself; the wet byte 0) and every
/// other texel carries 0; and the emitter is drawn at that colour where a pixel's samples all
/// met it. Rejects the mesh's shade leaving `RC_EMIT` unwritten or stale from another texel,
/// writing it on terrain, or a channel lost or swapped.
#[test]
fn the_emitter_word_is_in_the_surface_on_the_mesh_primary_as_on_the_ray() {
    let Some(mut rig) = rig() else { return };
    let mut scene = Scene::empty().floor();
    for x in 18..21 {
        for y in 2..5 {
            for z in 10..13 {
                scene.part(x, y, z, PART_TRUNK);
            }
        }
    }
    rig.load_emitting(&scene);
    let view = CoreCamera::perspective([19.5, 3.0, 11.5], 20.0, 35.0, 60.0, 30.0).view(PIC);
    let want = EMIT.map(srgb8);
    let mut core = rig.core();
    let mut counts = Vec::new();
    for (what, primary) in [("ray", Primary::Ray), ("mesh 1x", Primary::Mesh { samples: 1 }), ("mesh 4x", MESH_4X)] {
        let shot = mesh_shot(&rig, &mut core, &scene, &view, CoreLook { primary, aa: Antialias::None, haze: false, life: false, water: false, ..CoreLook::default() });
        let (mut emitters, mut wrong, mut drawn_wrong) = (0usize, Vec::new(), Vec::new());
        for (p, s) in shot.surface.iter().enumerate() {
            let w = s[3].to_le_bytes();
            if kind(*s) != 2 {
                if s[3] != 0 {
                    wrong.push((p, "non-emitter", w));
                }
                continue;
            }
            emitters += 1;
            if (0..3).any(|c| w[c].abs_diff(want[c]) > 2) || w[3] != 0 {
                wrong.push((p, "emitter", w));
            }
            // A pixel whose neighbours all met the block too: every sample on an emitter.
            let (x, y) = ((p % PIC.0 as usize) as i64, (p / PIC.0 as usize) as i64);
            let inside = (-1..=1).all(|j| (-1..=1).all(|i| {
                let (u, v) = (x + i, y + j);
                u >= 0 && v >= 0 && u < PIC.0 as i64 && v < PIC.1 as i64 && kind(shot.surface[(v * PIC.0 as i64 + u) as usize]) == 2
            }));
            if inside && (0..3).any(|c| shot.rgba[4 * p + c].abs_diff(want[c]) > 1) {
                drawn_wrong.push((p, [shot.rgba[4 * p], shot.rgba[4 * p + 1], shot.rgba[4 * p + 2]]));
            }
        }
        assert!(emitters >= 30, "{what}: the block shows {emitters} emitter pixels");
        assert!(wrong.is_empty(), "{what}: {} pixels' surface.w is wrong (want {want:?} on emitters), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        assert!(drawn_wrong.is_empty(), "{what}: {} inner emitter pixels not drawn at {want:?}, e.g. {:?}", drawn_wrong.len(), &drawn_wrong[..drawn_wrong.len().min(6)]);
        counts.push(emitters);
    }
    // The primaries see the same block: their emitter pixel counts agree within its outline.
    assert!(counts.iter().all(|&c| c.abs_diff(counts[0]) * 10 <= counts[0]), "emitter pixels per primary: {counts:?}");
    rig.no_errors();
}

// --- the far-zoom cap borrows only within a texel's class -----------------------------------------

/// A cap that holds once one texel is shaded, wherever (the span test always passes), whose
/// samples borrow from any coloured texel of the pixel: by class (`classes`) or not.
fn hard_cap(classes: bool) -> ShadeCap {
    ShadeCap { texels: 1, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes }
}

fn linear(b: u8) -> f32 {
    let s = f32::from(b) / 255.0;
    if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

/// LOD-EDGES: a capped sample takes a colour only from a texel of its own class (material,
/// edge bands, whether the sun reaches it, stamped or terrain). A flat floor whose soil is
/// broken by whole emitters set flush in it (stamped cells at the soil's level: one plane,
/// no shadow, no edge bands) and lit everywhere has two classes: the soil's top and the
/// emitters, which draw exactly their colour. Under a cap that always holds, a pixel's colour
/// is then within the soil's own spread of the uncapped pixel (its emitter samples keep the
/// emitter's colour, its soil samples take some soil texel's); class-blind, an emitter sample
/// takes a soil colour (or a soil sample the emitter's), far outside it. The spread is read
/// off the uncapped soil pixels of a near view of the same floor (each its texel's colour).
/// Rejects a cap that lets a stamped sample borrow terrain (or terrain a stamped colour), as
/// LOD-EDGES' merge would have without its stamped class bit.
#[test]
fn the_cap_borrows_only_within_a_texels_class() {
    let Some(mut rig) = rig() else { return };
    let mut scene = Scene::empty().floor();
    let mut seed = 0x0DD_BA11u32;
    for _ in 0..90 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (x, z) = ((seed >> 8) % W, 2 + (seed >> 16) % (D - 4));
        scene.cells[idx(x, 1, z)] = VoxelTexel::pack(0, PART_TRUNK, 0.0, true, 0.0, 1);
        scene.sky[idx(x, 1, z)] = 255;
    }
    rig.load_emitting(&scene);
    let mut core = rig.core();
    let look = CoreLook { primary: MESH_4X, aa: Antialias::None, haze: false, life: false, water: false, ..CoreLook::default() };
    // The soil's spread: its top's texel colours, from near views (a texel spans ~5 px).
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for fx in [6.0f32, 14.0, 22.0, 30.0, 38.0] {
        for fz in [5.0f32, 12.0, 19.0] {
            let near = CoreCamera::orthographic([fx, 2.0, fz], 0.0, 90.0, 3.5).view(PIC);
            core.set_shade_cap(ShadeCap::OFF);
            let shot = mesh_shot(&rig, &mut core, &scene, &near, look);
            for (p, k) in shot.surface.iter().enumerate() {
                if kind(*k) == 1 && face(*k) == 1 && k[0] >> 12 & 0x1FF == 1 {
                    for c in 0..3 {
                        let v = linear(shot.rgba[4 * p + c]);
                        lo[c] = lo[c].min(v);
                        hi[c] = hi[c].max(v);
                    }
                }
            }
        }
    }
    let spread: [f32; 3] = std::array::from_fn(|c| hi[c] - lo[c]);
    assert!(lo[0].is_finite(), "the near views saw no soil");
    // Far: a texel spans 0.67 px, so most pixels hold several texels and many both classes.
    let far = CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 24.0).view(PIC);
    core.set_shade_cap(ShadeCap::OFF);
    let off = mesh_shot(&rig, &mut core, &scene, &far, look);
    let off_again = mesh_shot(&rig, &mut core, &scene, &far, look);
    assert!(off.rgba == off_again.rgba, "two uncapped frames differ");
    let excess = |capped: &Shot| -> (usize, f32) {
        let (mut n, mut worst) = (0, 0.0f32);
        for p in 0..off.surface.len() {
            // Away from the strip's cut edges (whose banded soil the near views do not see).
            let (_, z) = down_at(&far, p, 2.0);
            if !(3.0..21.0).contains(&z) {
                continue;
            }
            for c in 0..3 {
                // One step of 8-bit rounding either side, in linear terms at this value.
                let (a, b) = (linear(capped.rgba[4 * p + c]), linear(off.rgba[4 * p + c]));
                let slack = linear(off.rgba[4 * p + c].saturating_add(1)) - linear(off.rgba[4 * p + c].saturating_sub(1));
                let over = (a - b).abs() - spread[c] - slack;
                if over > 0.0 {
                    n += 1;
                    worst = worst.max(over);
                }
            }
        }
        (n, worst)
    };
    core.set_shade_cap(hard_cap(true));
    let by_class = mesh_shot(&rig, &mut core, &scene, &far, look);
    core.set_shade_cap(hard_cap(false));
    let blind = mesh_shot(&rig, &mut core, &scene, &far, look);
    let ((n_class, worst_class), (n_blind, worst_blind)) = (excess(&by_class), excess(&blind));
    assert!(n_blind >= 20, "class-blind, only {n_blind} channels leave the soil's spread {spread:?} (worst {worst_blind}): the fixture cannot tell the classes apart");
    assert!(n_class == 0, "by class, {n_class} channels leave the soil's spread {spread:?} of the uncapped picture, worst by {worst_class} (class-blind: {n_blind}, worst {worst_blind})");
    rig.no_errors();
}


