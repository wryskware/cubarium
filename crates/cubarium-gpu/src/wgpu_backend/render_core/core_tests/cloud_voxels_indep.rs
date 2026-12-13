//! CLOUD-VOXELS-TESTS (independent pass): the clouds as stored cloud cells drawn as cubes
//! (`render_core/cloud_cells.rs`, `cloud_layer.rs`, `shaders/rcore_cloud_cells.wgsl`,
//! `rcore_clouds.wgsl`'s shadows).
//!
//! Expectations come from the requirements (brief CLOUD-VOXELS-TESTS) and hand-worked cases:
//! face counts of hand-built grids counted by hand, a face set from the plain rule "a face
//! wherever a cloud cell meets a clear one, and between two stacked cloud cells" as an
//! independent reference for the greedy merge, a shadow's offset worked from the sun's slope,
//! a drift that must equal moving the camera the other way. Never from recorded pictures or
//! values; every number a test depends on is set here.
//!
//! `cells` needs no device; `frames` draws whole frames and skips without an adapter.
#![forbid(unsafe_code)]

/// The grid, its faces and its state, on the CPU.
mod cells {
    use crate::wgpu_backend::render_core::cloud_cells::{CloudCells, CloudGrid, Fill, Frame, Quad, Synced, mesh};
    use crate::wgpu_backend::render_core::clouds::CloudLook;
    use std::collections::HashMap;

    /// A unit face: its axis, its plane (a cell boundary), and the cell it spans on the
    /// plane's two other axes (axis 0: z, layer; 1: x, z; 2: x, layer).
    type Unit = (u8, i32, i32, i32);

    /// The merged faces cut back into unit faces, with their sign; a unit covered twice is
    /// kept twice (the caller checks it is not).
    fn units(quads: &[Quad]) -> Vec<(Unit, i8)> {
        let mut out = Vec::new();
        for q in quads {
            let at = q.at.map(i32::from);
            for du in 0..i32::from(q.size[0]) {
                for dv in 0..i32::from(q.size[1]) {
                    let u = match q.axis {
                        0 => (0, at[0], at[2] + du, at[1] + dv),
                        1 => (1, at[1], at[0] + du, at[2] + dv),
                        _ => (2, at[2], at[0] + du, at[1] + dv),
                    };
                    out.push((u, q.sign));
                }
            }
        }
        out
    }

    /// The faces the requirement asks for, from the plain rule, cell by cell: a face on each
    /// side of a cloud cell whose neighbour there is clear (sign: +1 when the cloud is on the
    /// plane's low side), and one face (sign 0) on the plane between two stacked cloud cells.
    /// x wraps; z wraps on a torus and ends at the strip's two planes on a ring.
    fn reference(g: &CloudGrid) -> HashMap<Unit, i8> {
        let [nx, layers, nz] = g.frame.n.map(|n| n as i32);
        let mut want = HashMap::new();
        let on = |i: i32, k: i32, j: i32| g.at(i, k, j) > 0;
        let zp = |j: i32| if g.wrap_z { j.rem_euclid(nz) } else { j };
        for k in 0..layers {
            for j in 0..nz {
                for i in 0..nx {
                    if !on(i, k, j) {
                        continue;
                    }
                    let mut put = |u: Unit, s: i8| {
                        assert!(want.insert(u, s).is_none(), "reference: {u:?} twice");
                    };
                    if !on(i - 1, k, j) { put((0, i, j, k), -1); }
                    if !on(i + 1, k, j) { put((0, (i + 1).rem_euclid(nx), j, k), 1); }
                    if !on(i, k, j - 1) { put((2, zp(j), i, k), -1); }
                    if !on(i, k, j + 1) { put((2, zp(j + 1), i, k), 1); }
                    if !on(i, k - 1, j) { put((1, k, i, j), -1); }
                    if on(i, k + 1, j) { put((1, k + 1, i, j), 0); } else { put((1, k + 1, i, j), 1); }
                }
            }
        }
        want
    }

    /// `quads` cover exactly the reference's unit faces, each once, each with its sign.
    pub(super) fn same_faces(g: &CloudGrid, quads: &[Quad], what: &str) {
        let want = reference(g);
        let mut got: HashMap<Unit, i8> = HashMap::new();
        for (u, s) in units(quads) {
            assert!(got.insert(u, s).is_none(), "{what}: unit face {u:?} drawn twice: {quads:?}");
        }
        for (u, s) in &want {
            assert_eq!(got.get(u), Some(s), "{what}: unit face {u:?} (sign {s}) missing or wrongly signed");
        }
        for (u, s) in &got {
            assert!(want.contains_key(u), "{what}: a face {u:?} (sign {s}) where the rule puts none");
        }
    }

    /// Unit areas: outside faces (cloud one side) and layer boundaries inside a cloud.
    fn areas(quads: &[Quad]) -> (u32, u32) {
        let a = |q: &Quad| u32::from(q.size[0]) * u32::from(q.size[1]);
        (quads.iter().filter(|q| q.sign != 0).map(a).sum(), quads.iter().filter(|q| q.sign == 0).map(a).sum())
    }

    /// 8 x 3 x 6 cells of 8 voxels.
    fn grid(wrap_z: bool) -> CloudGrid {
        CloudGrid::empty(Frame::of([64, 32, 48], 8.0, 24.0, 8.0), wrap_z)
    }

    /// Requirement 3 and the wrap of requirement 2, counted by hand: one cell has 6 outside
    /// faces; a 2x1x1 bar 10 (its two cells of different densities still hide the face
    /// between them); a 2x2x2 block 24 outside, plus the 4 unit faces of the boundary between
    /// its layers; two cells touching only at an edge 12. Across the torus's z seam two cells
    /// are a bar (10); on a ring the same two cells are at the strip's two ends (12, a face at
    /// each end plane).
    #[test]
    fn hand_built_grids_draw_their_hand_counted_faces() {
        let shapes: [(&str, &[(i32, i32, i32, u8)], (u32, u32)); 4] = [
            ("one cell", &[(3, 1, 2, 255)], (6, 0)),
            ("a 2x1x1 bar", &[(3, 1, 2, 40), (4, 1, 2, 250)], (10, 0)),
            ("a 2x2x2 block", &[(2, 0, 2, 200), (3, 0, 2, 200), (2, 0, 3, 200), (3, 0, 3, 200),
                (2, 1, 2, 200), (3, 1, 2, 200), (2, 1, 3, 200), (3, 1, 3, 200)], (24, 4)),
            ("two cells at an edge", &[(1, 0, 1, 255), (2, 1, 1, 255)], (12, 0)),
        ];
        for (name, cells, want) in shapes {
            for wrap_z in [true, false] {
                let mut g = grid(wrap_z);
                for &(i, k, j, d) in cells {
                    g.set(i, k, j, d);
                }
                let quads = mesh(&g);
                assert_eq!(areas(&quads), want, "{name} (torus {wrap_z}): outside and inner face area: {quads:?}");
                same_faces(&g, &quads, name);
            }
        }
        assert!(mesh(&grid(true)).is_empty(), "an empty grid draws nothing");
        // The z seam: cells at the strip's first and last row.
        let nz = grid(true).frame.n[2] as i32;
        for (wrap_z, want) in [(true, (10, 0)), (false, (12, 0))] {
            let mut g = grid(wrap_z);
            g.set(2, 1, 0, 255);
            g.set(2, 1, nz - 1, 255);
            let quads = mesh(&g);
            assert_eq!(areas(&quads), want, "torus {wrap_z}: the seam pair {quads:?}");
            same_faces(&g, &quads, "the seam pair");
            let ends = quads.iter().filter(|q| q.axis == 2 && (q.at[2] == 0 || i32::from(q.at[2]) == nz)).count();
            assert_eq!(ends, if wrap_z { 0 } else { 2 }, "torus {wrap_z}: faces on the strip's end planes {quads:?}");
        }
    }

    /// Requirement 3 over varied grids (bounded: 24 grids of 6 x 4 x 5 cells from a fixed
    /// LCG, a torus and a ring each): the merged faces cover exactly the plain rule's unit
    /// faces, each once, with the side the cloud is on.
    #[test]
    fn merged_faces_cover_exactly_the_faces_the_plain_rule_gives() {
        let mut seed = 0x9E37_79B9u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        for case in 0..24 {
            let wrap_z = case % 2 == 0;
            let mut g = CloudGrid::empty(Frame::of([48, 16, 40], 8.0, 32.0, 8.0), wrap_z);
            let [nx, layers, nz] = g.frame.n.map(|n| n as i32);
            assert_eq!((nx, layers, nz), (6, 4, 5));
            let share = 20 + case * 3; // percent of cells holding cloud, 20 to 89
            for k in 0..layers {
                for j in 0..nz {
                    for i in 0..nx {
                        if (next() % 100) < share as u32 {
                            // Two density classes far apart, so merging must stop between them.
                            g.set(i, k, j, if next() % 2 == 0 { 30 } else { 230 });
                        }
                    }
                }
            }
            same_faces(&g, &mesh(&g), &format!("case {case} of seed 0x9E3779B9 (torus {wrap_z})"));
        }
    }

    /// A small map with every number set: 16 x 6 x 16 cells.
    fn fill(cover: f32, storm: f32) -> Fill {
        Fill { look: CloudLook::Blocky, map: [128, 32, 128], wrap_z: true, base: 8.0, thickness: 48.0, size: 64.0, cell: 8.0, cover, storm }
    }

    fn toward(el_deg: f32) -> [f32; 3] {
        let e = el_deg.to_radians();
        [e.cos() * 0.6, e.sin(), e.cos() * 0.8]
    }

    /// Requirements 1 and 10: many frames with nothing but the drift and a sun moving within
    /// one of its steps fill nothing and make no faces; a storm change of a few 256ths, a new
    /// cell size or thickness each fill the grid again. The cells hold no history: after any
    /// sequence of weathers the grid and faces are those a fresh store makes from the last one
    /// alone (so a world saved and loaded, which keeps no cells, draws the same clouds).
    #[test]
    fn the_cells_change_only_with_the_weather_or_a_setting_and_keep_no_history() {
        let f = fill(0.5, 0.0);
        let mut c = CloudCells::default();
        assert_eq!(c.sync(Some(&f), Some(toward(40.0))), Synced::Faces);
        let (fills, meshes) = (c.fills, c.meshes);
        assert!(c.grid().unwrap().filled() > 0, "cover 0.5 holds cloud");
        for frame in 0..300 {
            let sun = toward(40.0 + 0.4 * ((frame as f32) * 0.1).sin());
            assert_eq!(c.sync(Some(&f), Some(sun)), Synced::Same, "frame {frame}");
        }
        assert_eq!((c.fills, c.meshes), (fills, meshes), "300 frames of drift filled or meshed");
        // A storm change below the weather's step (a 256th) is the same grid.
        assert_eq!(c.sync(Some(&Fill { storm: 0.3 / 256.0, ..f }), Some(toward(40.0))), Synced::Same);
        assert_eq!(c.fills, fills);
        let stormy = Fill { storm: 3.0 / 256.0, ..f };
        c.sync(Some(&stormy), Some(toward(40.0)));
        assert_eq!(c.fills, fills + 1, "a storm change of three 256ths fills the grid again");
        let fine = Fill { cell: 4.0, ..stormy };
        assert_eq!(c.sync(Some(&fine), Some(toward(40.0))), Synced::Faces);
        assert_eq!(c.fills, fills + 2, "a new cell size fills the grid again");
        assert_eq!(c.grid().unwrap().frame.n, [32, 12, 32], "in cells of the new size");
        let thin = Fill { thickness: 24.0, ..fine };
        assert_eq!(c.sync(Some(&thin), Some(toward(40.0))), Synced::Faces);
        assert_eq!((c.fills, c.grid().unwrap().frame.n[1]), (fills + 3, 6), "a new thickness: refilled, half the layers");
        // No history: a fresh store given only the last weather and sun.
        let mut fresh = CloudCells::default();
        fresh.sync(Some(&thin), Some(toward(40.0)));
        assert_eq!(c.grid(), fresh.grid(), "the grid depends on its history");
        assert_eq!(c.quads(), fresh.quads(), "the faces depend on their history");
    }

    /// Requirement 5: more cover never gives fewer cloud cells (cover 0: none; cover 1: at
    /// least nine tenths of some layer), and a storm never leaves fewer cloud cells than the
    /// same cover without one.
    #[test]
    fn more_cover_gives_more_cells_and_a_storm_never_thins_them() {
        let filled = |cover: f32, storm: f32| CloudGrid::fill(&fill(cover, storm)).filled();
        assert_eq!(filled(0.0, 0.0), 0, "cover 0 holds no cloud");
        assert_eq!(filled(0.0, 1.0), 0, "cover 0 holds no cloud in a storm either");
        let sweep: Vec<(f32, usize)> = (0..=32).map(|s| s as f32 / 32.0).map(|c| (c, filled(c, 0.0))).collect();
        for w in sweep.windows(2) {
            assert!(w[1].1 >= w[0].1, "cover {} holds {} cells, fewer than cover {}'s {}: {sweep:?}", w[1].0, w[1].1, w[0].0, w[0].1);
        }
        assert!(sweep[32].1 > sweep[8].1, "{sweep:?}");
        let g = CloudGrid::fill(&fill(1.0, 0.0));
        let [nx, layers, nz] = g.frame.n.map(|n| n as i32);
        let fullest = (0..layers)
            .map(|k| (0..nz).flat_map(|j| (0..nx).map(move |i| (i, j))).filter(|&(i, j)| g.at(i, k, j) > 0).count())
            .max()
            .unwrap();
        assert!(fullest * 10 >= (nx * nz) as usize * 9, "cover 1: the fullest layer holds {fullest} of {} cells", nx * nz);
        for cover in [0.3, 0.6, 0.9] {
            let by_storm: Vec<usize> = [0.0, 0.5, 1.0].iter().map(|&s| filled(cover, s)).collect();
            // For the failure message: the columns holding cloud and their summed field.
            let columns = |s: f32| {
                let g = CloudGrid::fill(&fill(cover, s));
                (g.columns().iter().filter(|c| c[1] > 0.0).count(), g.columns().iter().map(|c| c[0]).sum::<f32>())
            };
            assert!(by_storm.windows(2).all(|w| w[1] >= w[0]), "cover {cover}: cloud cells at storm 0, 0.5, 1: {by_storm:?} \
                (columns with cloud and summed field at storm 0 {:?}, at storm 1 {:?})", columns(0.0), columns(1.0));
        }
    }
}

/// Whole frames through the render core.
mod frames {
    use super::super::*;
    use crate::wgpu_backend::render_core::cloud_cells::CloudGrid;
    use crate::wgpu_backend::render_core::clouds::{CloudLook, CloudView, Clouds, ShadowFrom};
    use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
    use crate::wgpu_backend::render_core::Primary;
    use crate::weather::{Look, Weather, WeatherEase};

    const WORLD: (u32, u32, u32) = (64, 16, 64);
    const SIZE: (u32, u32) = (160, 96);
    /// The floor's top (bedrock at y 0, its top layer at y 1).
    const GROUND: f32 = 2.0;

    fn torus_rig() -> Option<Rig> {
        let gpu = match Gpu::open() {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return None;
            }
        };
        let p = VoxelParams { width: WORLD.0, height: WORLD.1, depth: WORLD.2, raster_w: WORLD.0 * 4, raster_h: 320, wrap_z: true, ..params() };
        let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
        let target = Headless::new(&gpu, &r).expect("headless target");
        Some(Rig { gpu, r, target, key: 0 })
    }

    /// Bedrock at y 0 and material `top` at y 1 everywhere (`None`: an empty world).
    fn scene(top: Option<u8>) -> Scene {
        let (w, h, d) = WORLD;
        let n = (w * h * d) as usize;
        let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
        if let Some(top) = top {
            for z in 0..d {
                for x in 0..w {
                    for (y, m) in [(0, 1u8), (1, top)] {
                        let i = VoxelStaging::index(w, h, x, y, z);
                        s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
                        s.sky[i] = 0;
                    }
                }
            }
        }
        s
    }

    fn noon(p: &VoxelParams, cover: f32) -> Look {
        let w = Weather { cloud_cover: cover, ..Weather::CLEAR_NOON };
        Look { drift: 0.0, ..crate::weather::look(&WeatherEase::default().advance(&w, 0.0, p.width, 0.0), p) }
    }

    fn sky_core(rig: &Rig) -> RenderCore {
        let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
        core.set_sky(SkyLook { weather: false, bloom: false, ..SkyLook::default() });
        core
    }

    fn shot(rig: &mut Rig, core: &mut RenderCore, cam: &CoreCamera, look: Look, clouds: Clouds) -> Vec<u8> {
        shot_under(rig, core, cam, look, clouds, Horizon::TODAY)
    }

    /// [`shot`] with the land ending as `horizon` says (VIEW-DISTANCE: the clouds' reach is its
    /// full haze distance).
    fn shot_under(rig: &mut Rig, core: &mut RenderCore, cam: &CoreCamera, look: Look, clouds: Clouds, horizon: Horizon) -> Vec<u8> {
        rig.r.force_look_for_test(look);
        rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
        let core_look = CoreLook { primary: Primary::Ray, aa: Antialias::None, life: false, water: false, clouds, horizon, ..CoreLook::default() };
        core.render(&rig.gpu, &rig.r, &cam.view(SIZE), core_look, SIZE).expect("core frame").0
    }

    fn differ(a: &[u8], b: &[u8]) -> usize {
        a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| (0..3).any(|c| x[c].abs_diff(y[c]) > 1)).count()
    }

    fn luma(p: &[u8]) -> f32 {
        0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
    }

    /// Straight down with parallel rays over the map's middle, 64 voxels tall (x across):
    /// every ray goes straight through one column of cells.
    fn down(x: f32) -> CoreCamera {
        CoreCamera::orthographic([x, GROUND, 32.0], 0.0, 90.0, 64.0)
    }

    /// Each pixel's (index, ground x, ground z) where its ray meets the floor's top.
    fn ground(cam: &CoreCamera) -> Vec<(usize, f32, f32)> {
        let view = cam.view(SIZE);
        let mut out = Vec::new();
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
                if d[1] < -1e-3 {
                    let t = (GROUND - o[1]) / d[1];
                    out.push(((y * SIZE.0 + x) as usize, o[0] + t * d[0], o[2] + t * d[2]));
                }
            }
        }
        out
    }

    /// The column over ground point (x, z) (wrapped), if it is at least `margin` voxels
    /// inside it, and how many of its cells hold cloud.
    fn column(g: &CloudGrid, x: f32, z: f32, margin: f32) -> Option<(i32, i32, usize)> {
        let cs = g.frame.cs;
        let (fx, fz) = (x / cs[0], z / cs[2]);
        let inside = |f: f32, c: f32| (f - f.floor()).min(f.floor() + 1.0 - f) * c >= margin;
        if !inside(fx, cs[0]) || !inside(fz, cs[2]) {
            return None;
        }
        let (i, j) = (fx.floor() as i32, fz.floor() as i32);
        Some((i, j, (0..g.frame.n[1] as i32).filter(|&k| g.at(i, k, j) > 0).count()))
    }

    /// Requirements 2, 1 and 8 through whole frames: the clouds' drift moves the drawn cells
    /// as one piece. Seen straight down over an empty world, a drift of `d` voxels with the
    /// camera moved `d` the same way draws the picture of no drift (for a fraction of a cell
    /// and for exactly one cell: smooth, no jump, no reshuffle), while the same drift under a
    /// still camera moves the clouds. Every frame after the first fills nothing, makes no
    /// faces and uploads nothing. `off` draws no cubes yet keeps the cells (for the shadows);
    /// `sky` keeps none and draws none.
    #[test]
    fn drift_moves_the_drawn_cells_as_one_piece_and_rebuilds_nothing() {
        let Some(mut rig) = torus_rig() else { return };
        rig.load(&scene(None));
        let mut core = sky_core(&rig);
        let p = rig.r.params();
        let look = noon(&p, 0.6);
        let clouds = Clouds { look: CloudLook::Blocky, base: 8.0, thickness: 24.0, size: 32.0, cell: 8.0, opacity: 0.5, glow: 0.0,
            shadow: 0.0, view: CloudView::Solid, far: false, ..Clouds::SKY };
        let still = shot(&mut rig, &mut core, &down(32.0), look, clouds);
        let first = core.cloud_layer.stats;
        assert!(first.faces > 0 && first.laps > 0, "the cells are drawn: {first:?}");
        let n = still.len() / 4;
        let blank = shot(&mut rig, &mut core, &down(32.0), look, Clouds { view: CloudView::Off, ..clouds });
        assert!(differ(&still, &blank) * 5 > n, "the clouds show from above ({} pixels)", differ(&still, &blank));
        let after_off = core.cloud_layer.stats;
        assert_eq!(after_off.laps, 0, "off draws no cubes: {after_off:?}");
        assert!(after_off.faces > 0 && core.cloud_layer.cells().grid().is_some(), "off keeps the cells for the shadows");
        // Drifts: a fraction of a cell, exactly one cell (8), and more than a cell.
        for d in [3.0f32, 8.0, 13.5] {
            let drifted = Look { drift: d, ..look };
            let followed = shot(&mut rig, &mut core, &down(32.0 + d), drifted, clouds);
            let s = core.cloud_layer.stats;
            assert_eq!((s.fills, s.meshes, s.upload_bytes), (first.fills, first.meshes, 0), "drift {d}: {s:?}");
            let off = differ(&still, &followed);
            assert!(off * 200 <= n, "drift {d} with the camera moved {d}: {off} of {n} pixels differ from no drift");
            let left = shot(&mut rig, &mut core, &down(32.0), drifted, clouds);
            let moved = differ(&still, &left);
            assert!(moved * 20 > n, "drift {d} under a still camera moved only {moved} of {n} pixels");
        }
        let s = core.cloud_layer.stats;
        assert_eq!((s.fills, s.meshes), (first.fills, first.meshes), "{s:?}");
        shot(&mut rig, &mut core, &down(32.0), look, Clouds::SKY);
        let s = core.cloud_layer.stats;
        assert!(core.cloud_layer.cells().grid().is_none() && s.faces == 0 && s.laps == 0, "sky keeps and draws no cells: {s:?}");
        rig.no_errors();
    }

    /// Requirements 4 and 3: looking straight down, the share of the floor seen through a
    /// column falls with every cloud cell stacked in it, toward solid, and a clear column
    /// hides nothing. The share is measured with two floors of different colour under the same
    /// clouds: (A - B) with clouds over (A - B) without is what the clouds let through (each
    /// face lays its colour over a share of what is behind it). In a storm the floors of the
    /// columns hang in lumps, so columns of one density hold different counts: there, within
    /// one density class, a column one cell deeper still lets less through (the layer
    /// boundaries count, not only the density).
    #[test]
    fn straight_down_each_stacked_cell_lets_less_through() {
        let Some(mut rig) = torus_rig() else { return };
        rig.load(&scene(Some(1)));
        let mut core = sky_core(&rig);
        let p = rig.r.params();
        let cam = down(32.0);
        let px = ground(&cam);
        assert!(px.len() == (SIZE.0 * SIZE.1) as usize, "every ray goes down");
        // Six layers of 4-voxel cells; each face covers at least 1 - 0.4^0.5 = 0.37 of what
        // is behind it at this opacity, so six cells (seven faces) let through under 0.04.
        let clouds = Clouds { look: CloudLook::Blocky, base: 8.0, thickness: 24.0, size: 32.0, cell: 4.0, opacity: 0.6, glow: 0.0,
            shadow: 0.0, view: CloudView::Solid, far: false, ..Clouds::SKY };
        // Storm runs pooled over three covers, per (density class, count): a column's share
        // seen through depends on its density and count only (the opacity is fixed).
        let mut pooled: std::collections::BTreeMap<(u8, usize), (f32, u32)> = Default::default();
        for (storm, cover) in [(0.0f32, 0.75f32), (1.0, 0.6), (1.0, 0.75), (1.0, 0.9)] {
            let look = Look { storm, ..noon(&p, cover) };
            let mut pics = Vec::new();
            for top in [1u8, 2] {
                rig.load(&scene(Some(top)));
                let clear = shot(&mut rig, &mut core, &cam, look, Clouds { view: CloudView::Off, ..clouds });
                let cloudy = shot(&mut rig, &mut core, &cam, look, clouds);
                pics.push((clear, cloudy));
            }
            let g = core.cloud_layer.cells().grid().expect("cells").clone();
            let layers = g.frame.n[1] as usize;
            assert_eq!(layers, 6);
            // Per (density class, count): the summed share seen through and the pixels.
            let mut by: std::collections::BTreeMap<(u8, usize), (f32, u32)> = Default::default();
            for &(i, x, z) in &px {
                let Some((ci, cj, count)) = column(&g, x, z, 0.75) else { continue };
                let (a, b) = (&pics[0], &pics[1]);
                let base = luma(&a.0[4 * i..4 * i + 4]) - luma(&b.0[4 * i..4 * i + 4]);
                if base.abs() < 12.0 {
                    continue;
                }
                let seen = (luma(&a.1[4 * i..4 * i + 4]) - luma(&b.1[4 * i..4 * i + 4])) / base;
                let class = if count == 0 { 0 } else { (0..layers as i32).map(|k| g.at(ci, k, cj)).max().unwrap() >> 5 };
                let e = by.entry((class, count)).or_default();
                e.0 += seen;
                e.1 += 1;
                if storm > 0.0 {
                    let e = pooled.entry((class, count)).or_default();
                    e.0 += seen;
                    e.1 += 1;
                }
            }
            // All classes together, by count.
            let mut by_count: Vec<Option<f32>> = vec![None; layers + 1];
            for (n, slot) in by_count.iter_mut().enumerate() {
                let (s, c) = by.iter().filter(|(k, _)| k.1 == n).fold((0.0, 0u32), |a, (_, e)| (a.0 + e.0, a.1 + e.1));
                if c >= 20 {
                    *slot = Some(s / c as f32);
                }
            }
            let what = format!("storm {storm} cover {cover}");
            // (a storm over a high cover may leave no clear column in view)
            if let Some(clear) = by_count[0] {
                assert!(clear > 0.95, "{what}: a clear column hides {:.3} of the floor: {by_count:?}", 1.0 - clear);
            } else {
                assert!(storm > 0.0, "{what}: no clear column in view: {by_count:?}");
            }
            let seen: Vec<(usize, f32)> = by_count.iter().enumerate().filter_map(|(n, s)| s.map(|s| (n, s))).collect();
            assert!(seen.len() >= 3, "{what}: too few counts in view to compare: {by_count:?}");
            for w in seen.windows(2) {
                if w[0].1 > 0.05 {
                    assert!(w[1].1 < 0.9 * w[0].1, "{what}: {} cells let through {:.3}, {} cells {:.3}: {by_count:?}",
                        w[1].0, w[1].1, w[0].0, w[0].1);
                }
            }
            if let Some(full) = by_count[layers] {
                assert!(full < 0.12, "{what}: a full column of {layers} cells still lets through {full:.3}: {by_count:?}");
            }
        }
        let mean = |key: (u8, usize)| pooled.get(&key).filter(|e| e.1 >= 20).map(|e| e.0 / e.1 as f32);
        let mut deeper_in_class = 0;
        for class in 1..8u8 {
            for n in 1..6 {
                if let (Some(a), Some(b)) = (mean((class, n)), mean((class, n + 1))) {
                    if a > 0.05 {
                        assert!(b < 0.9 * a, "storm: density class {class}: {} cells let through {b:.3}, {n} cells {a:.3}: {pooled:?}", n + 1);
                        deeper_in_class += 1;
                    }
                }
            }
        }
        assert!(deeper_in_class >= 2, "too few same-density pairs to tell layers from density ({deeper_in_class})");
        rig.no_errors();
    }

    /// Requirement 6: a cloud's shadow lies where the sun puts it. The sun toward
    /// (0.6, 1, -0.8) is 45 degrees up, so a shadow lies from its cloud by the height above
    /// the floor times (-0.6, 0.8): the slab from y 24 to 32 over the floor's top at 2 puts it
    /// between 22 and 30 voxels along that line. Seen straight down with `off` (no cubes, the
    /// shadows only), the floor's darkening is matched against the stored columns moved by
    /// every whole offset; the offset that matches best lies on that stretch, a full column's
    /// ground is darker than an empty one's there, straight below matches far worse, and the
    /// smooth and the cell shadows find the same place.
    #[test]
    fn a_shadow_lies_where_the_sun_puts_it_for_smooth_and_cells_alike() {
        let Some(mut rig) = torus_rig() else { return };
        rig.load(&scene(Some(3)));
        let mut core = sky_core(&rig);
        let p = rig.r.params();
        let l = [0.6f32, 1.0, -0.8];
        let len = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        let look = Look { sun: l.map(|c| c / len), ..noon(&p, 0.6) };
        let cam = down(32.0);
        let px = ground(&cam);
        let clouds = Clouds { look: CloudLook::Blocky, base: 8.0, thickness: 8.0, size: 32.0, cell: 4.0, opacity: 0.5, glow: 0.0,
            shadow: 0.8, view: CloudView::Off, far: false, ..Clouds::SKY };
        let lit = shot(&mut rig, &mut core, &cam, look, Clouds { shadow: 0.0, ..clouds });
        let mut found = Vec::new();
        for from in [ShadowFrom::Cells, ShadowFrom::Smooth] {
            let shaded = shot(&mut rig, &mut core, &cam, look, Clouds { shadow_from: from, ..clouds });
            let g = core.cloud_layer.cells().grid().expect("cells").clone();
            let layers = g.frame.n[1] as usize;
            let dark: Vec<(f32, f32, f32)> = px.iter().filter(|&&(i, ..)| luma(&lit[4 * i..4 * i + 4]) > 20.0)
                .map(|&(i, x, z)| (x, z, luma(&shaded[4 * i..4 * i + 4]) / luma(&lit[4 * i..4 * i + 4]))).collect();
            assert!(dark.len() > 5000, "{from:?}: floor pixels {}", dark.len());
            // Mean brightness share under empty columns minus under full ones, for the
            // columns moved by (dx, dz) from each ground point.
            let contrast = |dx: f32, dz: f32| -> f32 {
                let (mut e, mut ne, mut f, mut nf) = (0.0, 0u32, 0.0, 0u32);
                for &(x, z, r) in &dark {
                    match column(&g, x + dx, z + dz, 0.5) {
                        Some((.., 0)) => { e += r; ne += 1; }
                        Some((.., n)) if n == layers => { f += r; nf += 1; }
                        _ => {}
                    }
                }
                if ne < 50 || nf < 50 { f32::NAN } else { e / ne as f32 - f / nf as f32 }
            };
            let mut best = (f32::MIN, 0.0, 0.0);
            for dz in -32..32 {
                for dx in -32..32 {
                    let c = contrast(dx as f32, dz as f32);
                    if c > best.0 {
                        best = (c, dx as f32, dz as f32);
                    }
                }
            }
            let (c, dx, dz) = best;
            // Distance from (dx, dz) to the stretch 22..30 along (0.6, -0.8), wrapped.
            let wrap = |v: f32| (v + 32.0).rem_euclid(64.0) - 32.0;
            let off = (22..=30).map(|h| {
                let (ex, ez) = (wrap(dx - 0.6 * h as f32), wrap(dz + 0.8 * h as f32));
                (ex * ex + ez * ez).sqrt()
            }).fold(f32::MAX, f32::min);
            assert!(off <= 1.5, "{from:?}: the shadow matches best moved ({dx}, {dz}), {off:.1} voxels off the sun's line 22..30 (contrast {c:.3})");
            assert!(c > 0.1, "{from:?}: under a full column the floor is only {c:.3} darker than under an empty one");
            let below = contrast(0.0, 0.0);
            assert!(!(below > 0.5 * c), "{from:?}: straight below matches {below:.3}, near the best {c:.3}");
            found.push((dx, dz));
        }
        let (a, b) = (found[0], found[1]);
        assert!((a.0 - b.0).hypot(a.1 - b.1) <= 2.0, "smooth and cells put the cloud in different places: {found:?}");
        rig.no_errors();
    }

    /// Clouds over a downward-looking eye still shade the floor. Change the cover,
    /// then move the sun while hidden, so only turning the camera can trigger the reveal.
    #[test]
    fn offscreen_weather_updates_shade_then_reveals_current_clouds() {
        let Some(mut rig) = torus_rig() else { return };
        rig.load(&scene(Some(3)));
        let mut core = sky_core(&rig);
        let clouds = Clouds {
            look: CloudLook::Blocky, view: CloudView::Solid, far: false,
            base: 8.0, thickness: 24.0, size: 32.0, cell: 4.0, opacity: 0.6,
            shadow_from: ShadowFrom::Cells, shadow: 0.8, ..Clouds::SKY
        };
        // Flat horizon. Eye at y=20 below the layer at y=24, all rays point down.
        let floor = CoreCamera::perspective([32.0, GROUND, 32.0], 0.0, 90.0, 75.0, 18.0);
        let sky = CoreCamera { pitch_deg: -30.0, ..CoreCamera::perspective([32.0, 12.0, 32.0], 0.0, 10.0, 45.0, 10.0) };
        let high = Look { sun: [0.0, 1.0, 0.0], ..noon(&rig.r.params(), 0.6) };
        let el = 16f32.to_radians();
        let low = Look { sun: [0.0, el.sin(), el.cos()], ..high };

        // The same cloudy sky drawn directly under the final sun, without a hidden interval.
        let direct = shot(&mut rig, &mut core, &sky, low, clouds);
        let expected = core.cloud_cells().0.grid().unwrap().clone();
        shot(&mut rig, &mut core, &sky, Look { cloud_cover: 0.25, ..high }, clouds);
        let (cells, before) = core.cloud_cells();
        let sparse = cells.grid().unwrap().clone();
        assert!(before.drawn_faces > 0 && sparse.filled() < expected.filled(), "start with fewer clouds");

        let shaded = shot(&mut rig, &mut core, &floor, high, clouds);
        let (cells, hidden) = core.cloud_cells();
        let grid = cells.grid().unwrap();
        assert_eq!(grid.columns(), expected.columns(), "new columns while hidden");
        assert_eq!((hidden.draws, hidden.drawn_faces), (0, 0));
        assert_eq!((hidden.walks, hidden.meshes), (before.walks, before.meshes), "{hidden:?}");
        assert!(hidden.upload_bytes <= std::mem::size_of_val(grid.columns()) as u64, "only columns: {hidden:?}");

        // With a vertical sun, pixels well inside newly covered columns should darken.
        let lit = shot(&mut rig, &mut core, &floor, high, Clouds { shadow: 0.0, ..clouds });
        let mut covered = 0;
        let mut darker = 0;
        for (i, x, z) in ground(&floor) {
            if matches!(column(&sparse, x, z, 0.5), Some((.., 0)))
                && matches!(column(&expected, x, z, 0.5), Some((.., n)) if n > 0)
            {
                covered += 1;
                if luma(&shaded[4 * i..4 * i + 4]) + 1.0 < luma(&lit[4 * i..4 * i + 4]) {
                    darker += 1;
                }
            }
        }
        assert!(darker * 2 > covered, "new shadows darkened {darker} of {covered} newly covered pixels");

        shot(&mut rig, &mut core, &floor, low, clouds);
        let (_, moved) = core.cloud_cells();
        assert_eq!((moved.walks, moved.meshes), (before.walks, before.meshes), "{moved:?}");
        assert_eq!((moved.draws, moved.upload_bytes), (0, 0), "sun moved out of view");

        let revealed = shot(&mut rig, &mut core, &sky, low, clouds);
        let (cells, shown) = core.cloud_cells();
        assert!(shown.drawn_faces > 0 && shown.upload_bytes > 0, "first frame back: {shown:?}");
        super::cells::same_faces(&expected, cells.quads(), "first frame back");
        // As for drift, allow a level of rounding and a few pixels along face boundaries.
        let changed = differ(&direct, &revealed);
        assert!(changed * 200 <= direct.len() / 4, "{changed} pixels differ from the directly lit sky");
        rig.no_errors();
    }

    /// Requirement 7: the glow's reach lets the low sun's colour deeper into a cloud: at an
    /// overcast dusk, seen from the floor tilted up, the clouds with the reach at its largest
    /// (31) are nowhere cooler and in many places warmer than with a reach of one cell (a cell
    /// deep in a cloud gets less than one at its sun-side edge, unless the reach is at its
    /// largest). With the glow's strength 0 the reach changes nothing, at dusk or dawn: there
    /// is no glow to reach anywhere.
    #[test]
    fn the_glow_reach_brings_the_low_sun_deeper_and_strength_zero_has_none() {
        let Some(mut rig) = torus_rig() else { return };
        rig.load(&scene(Some(3)));
        let mut core = sky_core(&rig);
        let p = rig.r.params();
        let at = |phase: f32| {
            let w = Weather { cloud_cover: 0.95, day_phase: phase, sun_elevation: 6f32.to_radians(), ..Weather::CLEAR_NOON };
            crate::weather::look(&WeatherEase::default().advance(&w, 0.0, p.width, 0.0), &p)
        };
        let (dusk, dawn) = (at(0.72), at(0.28));
        let cam = CoreCamera { pitch_deg: -10.0, ..CoreCamera::perspective([32.0, 6.0, 32.0], 20.0, 10.0, 35.0, 10.0) };
        let clouds = Clouds { look: CloudLook::Blocky, base: 8.0, thickness: 48.0, size: 32.0, cell: 8.0, opacity: 0.5,
            shadow: 0.0, view: CloudView::Solid, far: false, ..Clouds::SKY };
        // The clouds out to five map widths, as this test was written for (VIEW-DISTANCE: the
        // reach is the land's full haze distance).
        let land = Horizon { end: LandEnd::Haze, distance_vox: 5.0 * WORLD.0 as f32, band_vox: 16.0, ..Horizon::TODAY };
        for (name, look) in [("dusk", dusk), ("dawn", dawn)] {
            let near = shot_under(&mut rig, &mut core, &cam, look, Clouds { glow: 0.0, glow_reach: 0.5, ..clouds }, land);
            let far = shot_under(&mut rig, &mut core, &cam, look, Clouds { glow: 0.0, glow_reach: 31.0, ..clouds }, land);
            assert_eq!(differ(&near, &far), 0, "{name}: with no glow the reach changed the picture");
        }
        let one = shot_under(&mut rig, &mut core, &cam, dusk, Clouds { glow: 1.0, glow_reach: 1.0, ..clouds }, land);
        let all = shot_under(&mut rig, &mut core, &cam, dusk, Clouds { glow: 1.0, glow_reach: 31.0, ..clouds }, land);
        let warm = |p: &[u8]| i32::from(p[0]) - i32::from(p[2]);
        let warmer = one.chunks_exact(4).zip(all.chunks_exact(4)).filter(|(a, b)| warm(b) > warm(a) + 4).count();
        let cooler = one.chunks_exact(4).zip(all.chunks_exact(4)).filter(|(a, b)| warm(b) + 4 < warm(a)).count();
        assert!(warmer > 300, "the deep cells take no more of the low sun with the reach at its largest ({warmer} pixels warmer)");
        assert!(cooler * 50 <= warmer, "a larger reach cooled {cooler} pixels (warmed {warmer})");
        rig.no_errors();
    }
}
