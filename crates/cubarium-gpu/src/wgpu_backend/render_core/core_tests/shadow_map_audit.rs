//! Receiver-plane depths worked from the fixture geometry. The only reference for
//! an occupied ray is the intersection of that ray with the specified caster.
use super::super::life_feed::instance;
use super::*;
use crate::wgpu_backend::life_feed::{BIT_ALIVE, KeyLayout, LifeFeed, LifeTiming, LifeWind, SPECIES_SHIFT, ShapeCell, ShapeLib};
use crate::wgpu_backend::render_core::{SunPath, TerrainChange};

fn cached(filtered: bool) -> CoreLook {
    CoreLook { sun: SunPath::Cached { include_ground: false, filtered }, ..CoreLook::four_samples() }
}

struct Field {
    rig: Rig,
    core: RenderCore,
    feed: LifeFeed,
    shape: u32,
    empty: u32,
    lib: ShapeLib,
    floor: Scene,
    view: CoreView,
}

impl Field {
    fn new(torus: bool, cells: &[[i32; 3]]) -> Self {
        let p =
            VoxelParams { wrap_z: torus, plants: Some(crate::plants::PlantMotion { feed_life: true, ..Default::default() }), ..params() };
        let mut rig = rig_with_params(p).expect("device required for shadow depths");
        let floor = Scene::empty().floor();
        rig.load(&floor);
        let mut core = rig.core();
        core.sync_meshes(&rig.gpu, &rig.r, &floor.cells).unwrap();
        let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
        let cells: Vec<_> = cells.iter().map(|&offset| ShapeCell { offset, tag: 0, material: 1, rank: 0 }).collect();
        let shape = lib.push(&cells, 0, None).unwrap();
        let empty = lib.push(&[], 0, None).unwrap();
        let feed = LifeFeed::new(&rig.gpu, (W, H, D), torus, &lib).unwrap();
        let view = two_views([20., G, 12.], 40.)[0].1;
        Self { rig, core, feed, shape, empty, lib, floor, view }
    }

    fn publish(&mut self, look: CoreLook, clock: f32) {
        let mut enc = self.rig.gpu.encoder("plant publication");
        self.feed.record_expand(&self.rig.gpu, &mut enc, None).unwrap();
        let wind = LifeWind { breeze: Default::default(), seconds: f64::from(clock), rain: [0.; 3] };
        let draw = self.feed.record_draw(&self.rig.gpu, &mut enc, clock, &wind, &[1.; 20]).unwrap();
        self.rig.gpu.queue.submit([enc.finish()]);
        self.core.set_life_draw(Some(draw));
        self.core.sync_shadow_feed(&self.feed, look);
    }

    fn frame(&mut self, look: CoreLook) {
        self.rig.shot(&mut self.core, &self.view, look);
    }

    fn settle(&mut self, look: CoreLook, limit: usize) -> usize {
        for frame in 1..=limit {
            self.frame(look);
            if !self.core.shadow_work_pending() {
                return frame;
            }
        }
        panic!("still owes visible shadows after {limit} frames");
    }

    fn depths(&self, plants_only: bool) -> Depths {
        let tex = if plants_only { self.core.shadow_cache.as_ref().unwrap().plant_depth().0 } else { &self.core.fine_sun.map };
        Depths { side: tex.width() as usize, bytes: read_raw(&self.rig.gpu, tex, 2) }
    }

    fn rebuild_depths(&mut self, look: CoreLook) -> Depths {
        self.core.sync_shadow_feed(&self.feed, CoreLook { sun: SunPath::March, ..look });
        self.publish(look, 1.);
        let rebuild = CoreLook { shadow_tiles_per_frame: u32::MAX, shadow_index_pages_per_frame: u32::MAX, ..look };
        self.settle(rebuild, 3);
        self.depths(true)
    }
}

struct Depths {
    side: usize,
    bytes: Vec<u8>,
}

impl Depths {
    // All fixtures with nonzero z shear are tori. Ring fixtures use zero z shear.
    fn at(&self, x: f32, z: f32) -> f32 {
        let pixel = |q: f32, period: u32| (q.rem_euclid(period as f32) * self.side as f32 / period as f32) as usize;
        let i = 2 * (pixel(z, D) * self.side + pixel(x, W));
        f32::from(u16::from_le_bytes([self.bytes[i], self.bytes[i + 1]])) * H as f32 / 65535.
    }

    fn expect(&self, x: f32, z: f32, y: f32) {
        let got = self.at(x, z);
        assert!((got - y).abs() <= H as f32 / 65535., "ground-plane ({x}, {z}): expected height {y}, got {got}");
    }
}

/// A wall under half a roof, all in the floor's chunk. Cutting at level 5 removes
/// the roof (including its underside on the plane) and exposes the wall at y=6.
/// With the sun 45 degrees up toward +x, the wall's shadow on y=2 reaches x=14,
/// while the roof at y=9 reaches x=11. Look straight down so both are in view.
#[test]
fn the_filtered_sun_sees_the_cut_wall_and_no_hidden_roof() {
    let mut params = params();
    params.effects.ao = false;
    let Some(mut rig) = rig_with_params(params) else { return };
    let mut wall = Scene::empty().floor();
    for x in 18..24 {
        for z in 12..16 {
            for y in 2..6 {
                wall.solid(x, y, z, 2);
            }
        }
    }
    let mut roof = wall.clone();
    for x in 18..24 {
        for z in 8..16 {
            for y in 6..9 {
                roof.solid(x, y, z, 2);
            }
        }
    }

    let down = CoreCamera::orthographic([18., G, 12.], 0., 90., 16.).view(PIC);
    let slice = sliced(&down, Some(5));
    let look = CoreLook {
        sun: SunPath::FILTERED_MAP, shadow_tiles_per_frame: u32::MAX, haze: false,
        ..CoreLook::four_samples()
    };
    let draw = |rig: &Rig, core: &mut RenderCore, view: &CoreView| {
        let shot = rig.shot(core, view, look);
        assert_eq!(core.ready_look(look).sun, SunPath::FILTERED_MAP);
        assert!(!core.shadow_work_pending());
        shot
    };
    rig.load(&roof);
    set_sun(&mut rig, [1., 1., 0.]);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &roof.cells).unwrap();
    let uncut = draw(&rig, &mut core, &down);
    let cut = draw(&rig, &mut core, &slice);
    let map = &core.fine_sun.map;
    let depths = Depths { side: map.width() as usize, bytes: read_raw(&rig.gpu, map, 2) };

    rig.load(&wall);
    set_sun(&mut rig, [1., 1., 0.]);
    core.rebuild_bricks(&rig.gpu).unwrap();
    core.sync_meshes(&rig.gpu, &rig.r, &wall.cells).unwrap();
    let open = draw(&rig, &mut core, &slice);
    rig.no_errors();

    // The overhang and the high part of the wall both lose their shadows.
    // Compare the same floor pixels with the roof physically gone, allowing
    // two sRGB steps per channel. The remaining low wall still casts shade.
    for (x, z, lit) in [(15.5, 9.5, true), (12.5, 14.5, true), (15.5, 14.5, false)] {
        let p = floor_at(&down, &uncut, x, z, "uncut");
        floor_at(&slice, &cut, x, z, "cut");
        floor_at(&slice, &open, x, z, "roof removed");
        let light = (lum(&uncut, p), lum(&cut, p), lum(&open, p));
        assert!(step(&cut.rgba, &open.rgba, p) <= 2, "floor ({x}, {z}) uncut, cut, removed: {light:?}");
        if lit {
            assert!(light.2 - light.0 > 6, "uncut roof must shade ({x}, {z}): {light:?}");
        } else {
            assert!(step(&uncut.rgba, &cut.rgba, p) <= 2, "lost the wall's shadow: {light:?}");
        }
    }

    // A wall side alone could keep the floor dark. The camera and the sun
    // must both see the cap at (19.5, 6, 14.5), projected to x=13.5 on y=0.
    let cap = pix(&slice, [19.5, 6., 14.5]).unwrap();
    assert_eq!(shows(&cut, cap), Some([19, 5, 14]));
    assert_eq!(face(cut.surface[cap]), 1);
    depths.expect(13.5, 14.5, 6.);
    depths.expect(13.5, 9.5, G);
    depths.expect(10.5, 14.5, G);
}

/// A tree on the far side of the seam shades the floor in view even after
/// its camera copy leaves the picture. The fine model owns its handover
/// fraction of the sun rays whether the camera can pick it or not.
#[test]
fn an_offscreen_grown_tree_keeps_its_shadow_share_across_the_seam() {
    use crate::wgpu_backend::render_core::fine::PlantMorph;

    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    set_sun(&mut rig, [3., 1., 0.]);
    let mut core = rig.core();
    let mut tree = block("tree", 2, 4, 1, GREY);
    for face in &mut tree.levels[0].faces {
        face[1] |= 1 << 28; // every voxel belongs to growth state zero
    }
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![tree], ..Default::default() })).unwrap();
    core.set_fine_shadow_plants(true);
    let look = CoreLook {
        sun: SunPath::Raster { terrain_ray: false, coarse: false, small: true, draw_only: false },
        ..CoreLook::four_samples()
    };
    // The quarter turn puts the top centre one voxel east and one back
    // from the anchor. Its ray moves three voxels west per voxel down.
    let x = W as f32 + 0.5;
    let top = G + 4.;
    let root = [x, G, 12.5];
    let floor = [x + 1. - 3. * (top - G), G, 11.5];
    let ground_x = x + 1. - 3. * top;
    for (focus, handover, expected) in [(root, 0.5, 8), (floor, 0.5, 8), (floor, 1., 16), (floor, 0., 0)] {
        let view = CoreCamera::orthographic(focus, 0., PITCH_MAX, 4.).view(PIC);
        let tree = FineInstance { key: 17, model: 0, place: FinePlace::Grown {
            root: [0., G, 12.], quarter: 1, plant: Some(0), exponent: 1., top: 4.,
            morph: PlantMorph { handover, ..PlantMorph::standing(0, [0; 4]) },
        } };
        core.set_fine_instances(vec![tree], look_now(), Some(0));
        shoot(&rig, &mut core, &scene, &view, look);
        if focus == root {
            let [pick] = core.fine_picks() else { panic!("expected one tree pick") };
            assert_eq!(pick.key, 17);
            // The wrapped anchor is at the centre, within half a pixel.
            assert!(pick.ndc[0].abs() < 1. / PIC.0 as f32 && pick.ndc[1].abs() < 1. / PIC.1 as f32);
        } else {
            assert!(core.fine_picks().is_empty(), "offscreen tree still picked");
        }
        // One complete 4x4 dither period well inside the projected top.
        // Count rays that hit the top, allowing one depth quantisation step.
        let map = &core.fine_sun.map;
        let depths = Depths { side: map.width() as usize, bytes: read_raw(&rig.gpu, map, 2) };
        let mut hits = 0;
        for i in 0..4 {
            for j in 0..4 {
                let dx = i as f32 * W as f32 / depths.side as f32;
                let dz = j as f32 * D as f32 / depths.side as f32;
                if (depths.at(ground_x + dx, floor[2] + dz) - top).abs() <= H as f32 / 65535. {
                    hits += 1;
                }
            }
        }
        assert_eq!(hits, expected, "focus {focus:?}, handover {handover}");
    }
    rig.no_errors();
}

// A pair of top faces at heights 10 and 6 projects onto the same unit square
// for slope +1/2. One lies in the next vertical source page. The lower face
// must emerge after deletion, even if already indexed into the back map.
/// The parent's 2026-12-01 ruling replaced next-frame removal with uninterrupted
/// shadow coverage and removal within the tile budget.
#[test]
fn overlap_removed_during_turn_at_both_seams() {
    for torus in [false, true] {
        let mut f = Field::new(torus, &[[0; 3]]);
        let z = |v| if torus { v } else { 9 };
        let b = if torus { 0.5 } else { 0. };
        set_sun(&mut f.rig, [0.5, 1., b]);
        let budget = 1u32;
        let look = CoreLook { shadow_tiles_per_frame: budget, shadow_index_pages_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
        let lower = instance(0, f.shape, (1, 5, z(1)));
        let upper = instance(1, f.shape, (3, 9, z(3)));
        f.feed.upsert(&[lower, upper]);
        f.publish(look, 1.);
        // On the next lap the high face projects to (-1.5,-1.5) on the torus.
        let old_z = z(3) as f32 + 0.5 - 10. * b;
        f.settle(look, 18);
        f.depths(true).expect(-1.5, old_z, 10.);
        set_sun(&mut f.rig, [-0.5, 1., -b]);
        f.frame(look);
        assert!(f.core.shadow_work_pending(), "two pages cannot be indexed in one frame");
        f.feed.remove(&[1]);
        f.publish(look, 1.);
        // The removed page projects to x=-8..4 (two tiles). In z it projects to
        // -8..4 (three wrapped tiles), or to 8..16 (two ring tiles).
        let tiles_owed = 2 * if torus { 3u32 } else { 2u32 };
        let removal_deadline = tiles_owed.div_ceil(budget);
        let mut swapped = false;
        let mut revealed = false;
        for frame in 1..=19 {
            f.frame(look);
            let depth = f.depths(true);
            if f.core.shadow_cache.as_ref().unwrap().plant_depth().1 < 0. {
                depth.expect(4.5, z(1) as f32 + 0.5 + 6. * b, 6.);
                depth.expect(8.5, z(3) as f32 + 0.5 + 10. * b, 0.);
                depth.expect(-1.5, old_z, 0.);
                swapped = true;
                break;
            }
            revealed |= depth.at(-1.5, old_z) < 8.;
            let height = if revealed || frame >= removal_deadline { 6. } else { 10. };
            depth.expect(-1.5, old_z, height);
        }
        assert!(swapped, "new projection never became available");
        assert!(f.depths(true).bytes == f.rebuild_depths(look).bytes, "settled turn differs from a fresh map");
        // Same-size world at a different hour, with none of the old stands.
        f.feed = LifeFeed::new(&f.rig.gpu, (W, H, D), torus, &f.lib).unwrap();
        f.publish(look, 1.);
        set_sun(&mut f.rig, [0., 1., 0.]);
        f.settle(look, 18);
        assert!(f.depths(true).bytes.iter().all(|&b| b == 0));
        f.rig.no_errors();
    }
}

// The last sun supplied is the first one again. A paused presenter is entitled
// to stop the first time the renderer says it owes no more work.
#[test]
fn last_hour_wins_when_two_jumps_interrupt_a_reprojection() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = CoreLook { shadow_tiles_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.feed.upsert(&[instance(0, f.shape, (2, 9, 9))]);
    f.publish(look, 1.);
    f.settle(look, 17);
    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    f.frame(look);
    assert!(f.core.shadow_work_pending());
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.settle(look, 34);
    let last = f.depths(true);
    let a = last.at(-2.5, 9.5);
    let b = last.at(7.5, 9.5);
    assert!(
        (a - 10.).abs() <= H as f32 / 65535. && b == 0.,
        "host can stop: expected (10, 0) at final and obsolete positions, got ({a}, {b})"
    );
}

#[test]
fn mask_filters_individual_species_in_a_shared_page_and_cover_receives() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = CoreLook { shadow_ground_mask: 1 << 2, ..cached(false) };
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    // At y=3 the sun ray from the centre of the cover reaches the top
    // of the wood at y=9, three voxels east. Both anchors are distinct.
    let mut cover = instance(0, f.shape, (12, 2, 10));
    cover.bits = BIT_ALIVE | (2 << SPECIES_SHIFT);
    let witness = instance(1, f.shape, (15, 2, 12));
    let blocker = instance(2, f.shape, (15, 8, 10));
    f.feed.upsert(&[cover, witness]);
    f.publish(look, 1.);
    let grey = VoxelStyle::new(GREY, GREY, GREY);
    let keys = f.feed.read(&f.rig.gpu).unwrap().keys;
    f.feed.colour_rows(&keys.into_iter().map(|key| (key, grey)).collect::<Vec<_>>());
    f.publish(look, 1.);
    f.settle(look, 33);
    let depths = f.depths(true);
    depths.expect(11., 10.5, 0.);
    depths.expect(14., 12.5, 3.);
    f.view = two_views([12.5, 3., 10.5], 4.)[0].1;
    let px = pix(&f.view, [12.5, 3., 10.5]).unwrap();
    let bare = f.rig.shot(&mut f.core, &f.view, look);
    assert_eq!(kind(bare.surface[px]), 2, "test pixel must identify the plant");
    f.feed.upsert(&[blocker]);
    f.publish(look, 1.);
    f.settle(look, 33);
    let shaded = f.rig.shot(&mut f.core, &f.view, look);
    f.depths(true).expect(11., 10.5, 9.);
    assert!(
        lum(&shaded, px) < lum(&bare, px),
        "cover brightness {} with open sky and {} with the blocker",
        lum(&bare, px),
        lum(&shaded, px)
    );
    f.rig.no_errors();
}

// Two complete sheets, at y=8 and 16. Removing the upper one in one
// publication dirties every tile. Every ray must eventually hit y=9.
/// The parent's 2026-12-01 ruling replaced next-frame removal with continuous
/// coverage and one budgeted sweep to reveal the entire surviving sheet.
#[test]
fn burst_recovers_the_lower_sheet_within_the_tile_budget() {
    let patch: Vec<_> = (0..8).flat_map(|z| (0..8).map(move |x| [x, 0, z])).collect();
    let mut f = Field::new(true, &patch);
    set_sun(&mut f.rig, [0., 1., 0.]);
    let mut records = Vec::new();
    for y in [8, 16] {
        for z in (0..D).step_by(8) {
            for x in (0..W).step_by(8) {
                records.push(instance(records.len() as u32, f.shape, (x, y, z)));
            }
        }
    }
    let upper = records.len() / 2;
    let removed: Vec<_> = records[upper..].iter().map(|r| r.slot).collect();
    for budget in [8, 1] {
        let look = CoreLook { shadow_tiles_per_frame: budget, shadow_tile_texels: 128, ..cached(false) };
        f.feed.upsert(&records);
        f.publish(look, 1.);
        let warm = CoreLook { shadow_tiles_per_frame: u32::MAX, ..look };
        f.settle(warm, 3);
        let sample = |depths: &Depths| {
            let row = depths.side / look.shadow_tile_texels as usize;
            (0..row)
                .flat_map(|z| {
                    (0..row).map(move |x| {
                        let q = |i, n| (i as f32 + 0.5) * n as f32 / row as f32;
                        depths.at(q(x, W), q(z, D))
                    })
                })
                .collect::<Vec<_>>()
        };
        let before = sample(&f.depths(true));
        assert!(before.iter().all(|h| (h - 17.).abs() < 0.001), "the upper sheet covers each tile");
        f.feed.remove(&removed);
        f.publish(look, 1.);
        let tiles_owed = before.len();
        let frames = tiles_owed.div_ceil(budget as usize);
        for i in 1..=frames {
            f.frame(look);
            let heights = sample(&f.depths(true));
            let painted = heights.iter().filter(|h| (*h - 9.).abs() < 0.001).count();
            assert!(heights.iter().all(|h| (h - 17.).abs() < 0.001 || (h - 9.).abs() < 0.001), "shadow hole after removal on frame {i}");
            assert_eq!(painted, tiles_owed.min(i * budget as usize), "visible restored tiles on frame {i}, budget {budget}");
        }
        assert!(!f.core.shadow_work_pending());
        assert!(f.depths(true).bytes == f.rebuild_depths(look).bytes, "settled burst differs from a fresh map");
        eprintln!("tile budget {budget}: all {tiles_owed} tiles reveal the lower sheet on frame {frames}");
    }
    f.rig.no_errors();
}

#[test]
fn visible_depths_switch_together_under_page_and_tile_pressure() {
    let mut f = Field::new(true, &[[0; 3]]);
    let look = CoreLook { shadow_index_pages_per_frame: 1, shadow_tiles_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
    let anchors = [(2, 9, 2), (12, 9, 9), (24, 9, 16), (34, 9, 22)];
    let records: Vec<_> = anchors.iter().enumerate().map(|(i, &p)| instance(i as u32, f.shape, p)).collect();
    f.feed.upsert(&records);
    f.publish(look, 1.);
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.settle(look, 20);
    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    let mut new = false;
    for frame in 1..=20 {
        f.frame(look);
        let d = f.depths(false);
        let forward = d.at(7.5, 2.5) > 9.;
        for &(x, _, z) in &anchors {
            // The top at y=10 shifts five voxels left or right, the floor
            // remains at y=2 at every other ground-plane coordinate.
            for sign in [-1, 1] {
                let foreground = (sign == 1) == forward;
                d.expect(x as f32 + 0.5 + 5. * sign as f32, z as f32 + 0.5, if foreground { 10. } else { G });
            }
        }
        if forward {
            assert!(frame >= anchors.len(), "four different source pages indexed in {frame} frame(s)");
            new = true;
            break;
        }
    }
    assert!(new);
    f.rig.no_errors();
}

#[test]
fn fractional_seedling_grows_and_recedes_at_fixed_cell_centres() {
    let patch: Vec<_> = (0..6).flat_map(|z| (0..6).map(move |x| [x, 0, z])).collect();
    let mut f = Field::new(false, &patch);
    set_sun(&mut f.rig, [0., 1., 0.]);
    f.feed.set_timing(LifeTiming { grow_s: 1., fade_s: 1., jitter: 0., colour_fade_s: 1. });
    let look = cached(true);
    let mut stand = instance(0, f.shape, (12, 8, 8));
    stand.prev_shape = f.empty;
    f.feed.upsert(&[stand]);
    let coverage = |f: &mut Field, clock| {
        f.publish(look, clock);
        f.settle(look, 33);
        let d = f.depths(true);
        patch
            .iter()
            .map(|p| {
                let v = d.at(12.5 + p[0] as f32, 8.5 + p[2] as f32);
                assert!(v == 0. || (v - 9.).abs() < 0.001);
                v > 0.
            })
            .collect::<Vec<_>>()
    };
    let zero = coverage(&mut f, 0.);
    let half = coverage(&mut f, 0.5);
    let whole = coverage(&mut f, 1.);
    assert!(zero.iter().all(|&v| !v) && whole.iter().all(|&v| v));
    assert!(half.contains(&true) && half.contains(&false));
    stand.prev_shape = f.shape;
    stand.shape = f.empty;
    stand.t0 = 2.;
    f.feed.upsert(&[stand]);
    let shrinking = coverage(&mut f, 2.5);
    assert!(shrinking.contains(&true) && shrinking.contains(&false));
    assert!(coverage(&mut f, 3.).iter().all(|&v| !v));
    f.rig.no_errors();
}

// Feed columns and the core's conventional terrain patch are both public
// notifications. Neither requires the plant to publish again after a dig.
fn buried(torus: bool, feed_columns: bool) {
    let mut f = Field::new(torus, &[[0; 3]]);
    let sun = [0.5, 1., if torus { 0.5 } else { 0. }];
    let look = CoreLook { shadow_tiles_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
    let z = if torus { 1 } else { 10 };
    f.feed.upsert(&[instance(0, f.shape, (1, 7, z))]);
    f.publish(look, 1.);
    let mut filled = f.floor.clone();
    filled.solid(1, 7, z, 2);
    for (scene, expected) in [(filled.clone(), 0.), (f.floor.clone(), 8.), (filled, 0.)] {
        f.rig.load(&scene);
        set_sun(&mut f.rig, sun);
        let boxes = [crate::wgpu_backend::render_core::skycut::CellBox { x: 1..2, y: 7..8, z: z..z + 1 }];
        let terrain = TerrainChange::Cells(&boxes);
        if feed_columns {
            f.core.feed_columns(Some(&[]), terrain);
            // The feed presenter also installs the changed terrain mesh.
            f.core.mesh_stale_under(None);
        } else {
            let mut enc = f.rig.gpu.encoder("terrain patch");
            f.core.record_tiles_with(&f.rig.gpu, &mut enc, None, terrain);
            f.rig.gpu.queue.submit([enc.finish()]);
        }
        f.core.sync_meshes(&f.rig.gpu, &f.rig.r, &scene.cells).unwrap();
        let qz = z as f32 + 0.5 - 8. * sun[2];
        // Move from the original side of the seam to its periodic image.
        f.view = two_views([(-2.5f32).rem_euclid(W as f32), G, qz.rem_euclid(D as f32)], 8.)[0].1;
        f.settle(look, 17);
        if !feed_columns && expected > 0. {
            // An entire extra sweep is no remedy for a tile that is never dirtied.
            for _ in 0..16 {
                f.frame(look);
            }
        }
        f.depths(true).expect(-2.5, qz, expected);
        f.depths(false).expect(-2.5, qz, 8.);
    }
    f.rig.no_errors();
}
#[test]
fn feed_buries_and_uncovers_offscreen_plants_across_seams() {
    for torus in [false, true] {
        buried(torus, true);
    }
}
#[test]
fn terrain_patch_buries_and_uncovers_without_plant_publication() {
    buried(false, false);
}

#[test]
fn grazing_wall_keeps_contact_and_its_top_sees_open_sky() {
    let mut f = Field::new(false, &[[0; 3]]);
    let mut wall = f.floor.clone();
    for z in 8..15 {
        for y in 2..5 {
            wall.solid(20, y, z, 2);
        }
    }
    f.rig.load(&wall);
    f.core.mesh_stale_under(None);
    f.core.sync_meshes(&f.rig.gpu, &f.rig.r, &wall.cells).unwrap();
    f.view = two_views([19.5, G, 11.5], 6.)[0].1;
    let filtered = cached(true);
    let hard = cached(false);
    let lit = CoreLook { sun: SunPath::Raster { terrain_ray: false, coarse: true, small: false, draw_only: true }, ..filtered };
    for sy in [0.18f32, 0.12, 0.065] {
        set_sun(&mut f.rig, [(1. - sy * sy).sqrt(), sy, 0.]);
        f.publish(filtered, 1.);
        let light = f.rig.shot(&mut f.core, &f.view, lit);
        let exact = f.rig.shot(&mut f.core, &f.view, hard);
        let soft = f.rig.shot(&mut f.core, &f.view, filtered);
        let roof = pix(&f.view, [20.5, 5., 11.5]).unwrap();
        assert_eq!(shows(&soft, roof), Some([20, 4, 11]));
        assert_eq!(lum(&soft, roof), lum(&light, roof), "self-shadow on wall top at sun Y={sy}");
        // At x=19 the ray crosses the wall foot about 0.07..0.19 voxels above
        // the receiver. At x=17 the clearance is three times this.
        for x in [19., 17.] {
            let at = floor_at(&f.view, &soft, x, 11.5, "down-sun of the wall");
            let full = lum(&light, at) - lum(&exact, at);
            let faded = lum(&light, at) - lum(&soft, at);
            // DUSK-SHADOWS (Wrysk, 2026-12-07): no cut-off and no fade of the map's own at a low
            // sun: the shadow keeps its contact at every height (the light dims it, not the map).
            assert!(full > 0 && faded == full, "contact leak at x={x}, sun Y={sy}: filtered {faded}, hard {full}");
        }
    }
    f.rig.no_errors();
}

#[test]
fn moving_regular_and_fine_animals_replace_their_depths_on_the_next_frame() {
    use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
    let mut f = Field::new(false, &[[0; 3]]);
    assert!(f.rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    f.core
        .set_fine(&f.rig.gpu, &f.rig.r, Some(FineScene { models: vec![block("posed box", 2, 4, 1, GREY)], ..Default::default() }))
        .unwrap();
    let look = cached(false);
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.publish(look, 1.);
    f.core.set_fine_poses(vec![[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]]]);
    for new_z in [6., 16.] {
        let tile = FigureTile {
            first: 0,
            count: 1,
            pos: [14.5, 8., new_z + 0.5],
            axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            centre: [0., 0.5, 0.],
            radius: 1.,
            pose: [0.; 4],
            palette: 0,
            bones: None,
        };
        f.rig.r.set_figures(FigureFrame {
            figures: vec![FigureInstance { id: 42, a: tile, b: None, weight_b: 0., alpha: 1., highlight: 0. }],
            palette: vec![PaletteEntry { base: GREY, emit: None }],
            ..Default::default()
        });
        let animal = FineInstance {
            key: 70,
            model: 0,
            place: FinePlace::Posed { pos: [25., G, new_z], heading: std::f32::consts::FRAC_PI_2, first: 0, count: 1 },
        };
        f.core.set_fine_instances(vec![animal], look_now(), Some(0));
        f.frame(look);
        let depths = f.depths(false);
        // Unit animal has its top at 9; the fine box spans y=2..6.
        for z in [6., 16.] {
            depths.expect(10., z + 0.5, if z == new_z { 9. } else { G });
            depths.expect(23., z + 1., if z == new_z { 6. } else { G });
        }
    }
    f.rig.r.set_figures(FigureFrame::default());
    f.core.set_fine_instances(vec![], look_now(), Some(0));
    f.frame(look);
    let gone = f.depths(false);
    gone.expect(10., 16.5, G);
    gone.expect(23., 17., G);
    f.rig.no_errors();
}

#[test]
fn night_ends_pending_daylight_work_on_a_paused_view() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = CoreLook { shadow_tiles_per_frame: 1, ..cached(true) };
    f.feed.upsert(&[instance(0, f.shape, (1, 7, 10))]);
    f.publish(look, 1.);
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.frame(look);
    assert!(f.core.shadow_work_pending());
    // DUSK-SHADOWS: night is a sun set (on the horizon or under it); one a hair up still casts.
    set_sun(&mut f.rig, [1., 0., 0.]);
    f.frame(look);
    assert!(!f.core.shadow_work_pending(), "the hosted presenter would keep submitting a night frame for disabled shadows");
}

#[test]
fn offscreen_posed_fine_box_casts_to_the_same_receiver_after_resize() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = cached(true);
    set_sun(&mut f.rig, [4., 1., 0.]);
    f.core.set_fine(&f.rig.gpu, &f.rig.r, Some(FineScene { models: vec![block("animal", 2, 4, 1, GREY)], ..Default::default() })).unwrap();
    f.core.set_fine_poses(vec![[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]]]);
    f.core.set_fine_instances(
        vec![FineInstance {
            key: 1,
            model: 0,
            place: FinePlace::Posed { pos: [33., G, 11.], heading: std::f32::consts::FRAC_PI_2, first: 0, count: 1 },
        }],
        look_now(),
        Some(0),
    );
    f.publish(look, 1.);
    // At the top y=6, x=34 casts to x=18 on the floor (q.x=10).
    // Zooming around that receiver keeps the animal beyond the visible edge.
    for (height, size) in [(36., PIC), (3., (63, 47))] {
        let view = CoreCamera::orthographic([18., G, 12.], 0., PITCH_MAX, height).view(size);
        f.core.render(&f.rig.gpu, &f.rig.r, &view, look, size).unwrap();
        let stats = f.core.fine_stats().unwrap();
        if height < 4. {
            assert_eq!(stats.instances, 0, "the narrow camera must exclude the animal");
        }
        let y = f.depths(false).at(10., 12.);
        assert!(
            (y - 6.).abs() <= H as f32 / 65535.,
            "receiver under top of box, view height {height}, {size:?}, expected 6, got {y}, {} on screen, {} casting",
            stats.instances,
            stats.casters
        );
    }
    f.rig.no_errors();
}

#[test]
fn a_flora_burst_respects_the_building_projections_page_limit() {
    let mut f = Field::new(true, &[[0; 3]]);
    let look = CoreLook { shadow_index_pages_per_frame: 1, shadow_tiles_per_frame: 1, ..cached(false) };
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.feed.upsert(&[instance(0, f.shape, (2, 9, 2))]);
    f.publish(look, 1.);
    f.settle(look, 257);
    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    f.frame(look);
    let before = f.core.shadow_cache.as_ref().unwrap().building_indexed_pages();
    // Two births in separate 8³ pages, both new to the building projection.
    f.feed.upsert(&[instance(1, f.shape, (12, 9, 2)), instance(2, f.shape, (20, 9, 2))]);
    f.publish(look, 1.);
    f.frame(look);
    let after = f.core.shadow_cache.as_ref().unwrap().building_indexed_pages();
    assert!(after <= before + 1, "one-page budget, {} distinct new source pages indexed this frame ({before} -> {after})", after - before);
}

#[test]
fn a_single_solid_plant_cell_shadows_the_ray_through_its_side() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = cached(false);
    set_sun(&mut f.rig, [0.875, 1., 0.]);
    f.feed.upsert(&[instance(0, f.shape, (12, 8, 10))]);
    f.publish(look, 1.);
    f.settle(look, 33);
    // x=13 is the sunward face, y=8.5 is halfway up. Its q=5.5625
    // lies 0.4375 voxel (>22 map texels) beyond the projected top edge.
    // The top-centre ray is a positive control for the very same cell.
    let d = f.depths(true);
    d.expect(12.5 - 9. * 0.875, 10.5, 9.);
    let q = 13. - 8.5 * 0.875;
    let got = d.at(q, 10.5);
    let texel = W as f32 / d.side as f32;
    assert!((got - 8.5).abs() < texel / 0.875 + 0.001, "ray enters solid trunk at y=8.5, retained height {got}");
}

/// The parent's 2026-12-01 ruling replaced next-frame death clearing with
/// continuous coverage for the surviving caster and budgeted removal.
#[test]
fn crossing_to_a_seam_receiver_restores_an_offscreen_trunk_and_its_death_clears_it() {
    let mut f = Field::new(true, &[[0; 3]]);
    let budget = 1u32;
    let look = CoreLook { shadow_tiles_per_frame: budget, shadow_index_pages_per_frame: 1, shadow_tile_texels: 128, ..cached(false) };
    set_sun(&mut f.rig, [2., 1., 1.]);
    let mut plant = instance(0, f.shape, (1, 9, 1));
    let survivor = instance(1, f.shape, (1, 9, 2));
    f.feed.upsert(&[plant, survivor]);
    f.publish(look, 1.);
    f.view = two_views([10., G, 4.], 2.)[0].1;
    f.settle(look, 257);
    // Sunward x face x=2, at height 9.5 and z=1.5: the floor is
    // (2 - 2*7.5, 1.5 - 7.5) = (-13,-6), on the far side of both seams.
    f.view = two_views([27., G, 18.], 2.)[0].1;
    assert!(pix(&f.view, [1.5, 9.5, 1.5]).is_none());
    f.settle(look, 257);
    let q = [-17., -8.];
    let depth = f.depths(true).at(q[0], q[1]);
    assert!((depth - 9.5).abs() < 0.02, "off-screen face expected at 9.5, got {depth}");
    let survivor_q = [q[0], q[1] + 1.];
    plant.bits &= !BIT_ALIVE;
    f.feed.upsert(&[plant]);
    f.publish(look, 1.);
    // The edited page projects to x=-32..-8, z=-16..0, owing at most
    // 10 × 11 tiles (each 2.5 × 1.5 world units) before view culling.
    let tiles_owed = 10 * 11u32;
    let deadline = tiles_owed.div_ceil(budget);
    let mut cleared = false;
    for frame in 1..=deadline {
        f.frame(look);
        let depths = f.depths(true);
        let remaining = depths.at(q[0], q[1]);
        cleared |= remaining == 0.;
        if cleared || frame == deadline {
            depths.expect(q[0], q[1], 0.);
        } else {
            assert_eq!(remaining, depth, "held shadow changed before repaint on frame {frame}");
        }
        assert!((depths.at(survivor_q[0], survivor_q[1]) - 9.5).abs() < 0.02, "survivor lost its shadow on frame {frame}");
        if !f.core.shadow_work_pending() {
            break;
        }
    }
    assert!(cleared && !f.core.shadow_work_pending());
    let settled = f.depths(true);
    settled.expect(q[0], q[1], 0.);
    let rebuilt = f.rebuild_depths(look);
    for p in [q, survivor_q] {
        assert_eq!(settled.at(p[0], p[1]), rebuilt.at(p[0], p[1]));
    }
}

#[test]
fn terrain_top_projects_at_high_low_and_multi_lap_sun_angles() {
    for torus in [false, true] {
        let mut f = Field::new(torus, &[[0; 3]]);
        let mut scene = f.floor.clone();
        for x in 2..5 {
            for z in 2..5 {
                scene.solid(x, 9, z, 2);
            }
        }
        f.rig.load(&scene);
        f.core.mesh_stale_under(None);
        f.core.sync_meshes(&f.rig.gpu, &f.rig.r, &scene.cells).unwrap();
        let look = cached(true);
        f.publish(look, 1.);
        // Elevation endpoints and interiors, including just above the cutoff,
        // both sides of the 45-degree face change and straight overhead.
        for elevation in [4.6f32, 6., 9.3, 24., 44.9, 45.1, 66., 89.9, 90.] {
            for (dx, dz) in [(0.8, 0.6), (-0.6, -0.8)] {
                let (sy, flat) = elevation.to_radians().sin_cos();
                let (a, b) = (dx * flat / sy, dz * flat / sy);
                set_sun(&mut f.rig, [dx * flat, sy, dz * flat]);
                f.settle(look, 2);
                let map = f.depths(false);
                // A ray from the centre of the y=10 horizontal face. On
                // the ring z has ends, so the projected slab includes all
                // caster heights and only x is periodic.
                let qx = (3.5 - 10. * a).rem_euclid(W as f32);
                let qz = 3.5 - 10. * b;
                let z_fraction = if torus {
                    qz.rem_euclid(D as f32) / D as f32
                } else {
                    (qz - (-b * H as f32).min(0.)) / (D as f32 + b.abs() * H as f32)
                };
                let height = map.at(qx, z_fraction * D as f32);
                assert!(
                    (height - 10.).abs() <= H as f32 / 65535.,
                    "torus={torus}, elevation {elevation}, azimuth ({dx},{dz}), top ray height {height}"
                );
            }
        }
        f.rig.no_errors();
    }
}

// Preserve World 5's four texels per horizontal voxel without its full
// volume. At a grazing sun the filtered lift can exceed the height reached
// by a ray crossing the full thickness of a one-voxel wall.
#[test]
fn filtered_grazing_contact_at_world_five_texel_density() {
    let width = 512;
    let mut rig = rig_with_params(VoxelParams { width, ..params() }).expect("device required");
    let mut scene = Scene { cells: vec![VoxelTexel::default(); (width * H * D) as usize], sky: vec![255; (width * H * D) as usize] };
    for z in 0..D {
        for x in 0..width {
            let height = if x == 20 && (8..16).contains(&z) { 5 } else { 2 };
            for y in 0..height {
                let i = VoxelStaging::index(width, H, x, y, z);
                scene.cells[i] = VoxelTexel::pack(if y == 1 { 3 } else { 2 }, 0, 0., true, 0., 0);
                scene.sky[i] = 0;
            }
        }
    }
    rig.load(&scene);
    set_sun(&mut rig, [0.9836666, 0.18, 0.]);
    let mut core = rig.core();
    let view = two_views([18., G, 11.5], 6.)[0].1;
    let lit = CoreLook { sun: SunPath::Raster { terrain_ray: false, coarse: true, small: false, draw_only: true }, ..cached(false) };
    let open = shoot(&rig, &mut core, &scene, &view, lit);
    let hard = shoot(&rig, &mut core, &scene, &view, cached(false));
    let soft = shoot(&rig, &mut core, &scene, &view, cached(true));
    let darkness = |x| {
        let at = floor_at(&view, &open, x, 11.5, "floor down-sun of wall");
        (lum(&open, at) - lum(&hard, at), lum(&open, at) - lum(&soft, at))
    };
    let far = darkness(16.);
    let foot = darkness(19.5);
    // Every tap at either probe enters x=20..21 well below the y=5
    // wall top. The sun is above the end of the horizon fade.
    assert!(far.0 > 0 && far.0 == far.1, "interior shadow must be visible: {far:?}");
    assert!(
        foot.0 > 0 && foot.1 > 0,
        "full sunlight half a voxel behind a solid wall: hard/filtered darkness {foot:?}, four voxels back {far:?}"
    );
    rig.no_errors();
}

#[test]
fn flooding_every_column_leaves_settled_plant_depths_current() {
    let mut f = Field::new(true, &[[0; 3]]);
    let look = CoreLook { shadow_tiles_per_frame: 1, shadow_index_pages_per_frame: 1, ..cached(false) };
    let sites = [(2, 7, 2), (20, 9, 10), (34, 8, 20)];
    let records: Vec<_> = sites.iter().enumerate().map(|(i, &at)| instance(i as u32, f.shape, at)).collect();
    f.feed.upsert(&records);
    f.publish(look, 1.);
    set_sun(&mut f.rig, [0., 1., 0.]);
    f.settle(look, 260);
    let mut flood = f.floor.clone();
    for z in 0..D {
        for x in 0..W {
            flood.cells[idx(x, 2, z)] = VoxelTexel::pack(0, 0, 1., false, 0., 0);
        }
    }
    f.rig.load(&flood);
    set_sun(&mut f.rig, [0., 1., 0.]);
    // Water in every column, no change to solid terrain or any stand. An
    // overhead ray still intersects precisely the upper face at anchor.y+1.
    f.core.feed_columns(None, TerrainChange::None);
    f.frame(look);
    assert!(!f.core.shadow_work_pending(), "a water-only update queued a plant rebuild");
    let map = f.depths(true);
    for (x, y, z) in sites {
        map.expect(x as f32 + 0.5, z as f32 + 0.5, (y + 1) as f32);
    }
    map.expect(10.5, 10.5, 0.);
    f.rig.no_errors();
}

#[path = "shadow_hold.rs"]
mod shadow_hold;

#[test]
fn dirty_shadow_pages_are_reused_without_overwriting_the_shown_projection() {
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let mut f = Field::new(false, &[[0; 3]]);
    let look = CoreLook {
        shadow_tile_texels: 512,
        shadow_tiles_per_frame: 6,
        shadow_index_pages_per_frame: 8,
        shadow_drift_texels: 0.,
        ..cached(false)
    };
    f.view = CoreCamera::orthographic([20., G, 12.], 0., PITCH_MAX, 40.).view(PIC);
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.feed.upsert(&[instance(0, f.shape, (1, 7, 9)), instance(1, f.shape, (38, 7, 9))]);
    f.publish(look, 1.);
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    f.rig.gpu.set_fail_hook(Some(Arc::new(move |_, label, _| {
        if label == "dirty shadow pages" { count.fetch_add(1, Ordering::Relaxed); }
        false
    })));
    f.settle(look, 2);
    // Each projection touches three tile columns in two rows. On a turn the
    // first frame repaints one row of each, with opposite copies at the seam.
    for slope in [-0.5, 0.5] {
        f.core.feed_columns(None, TerrainChange::Unknown);
        set_sun(&mut f.rig, [slope, 1., 0.]);
        for shown in [-slope, slope] {
            f.frame(look);
            let depths = f.depths(true);
            for x in [1.5, 38.5] {
                depths.expect(x - shown * 8., 9.5, 8.);
            }
        }
        assert!(!f.core.shadow_work_pending());
    }
    f.rig.gpu.set_fail_hook(None);
    assert_eq!(calls.load(Ordering::Relaxed), 2, "one allocation per pass across both turns");
    f.rig.no_errors();
}

#[test]
fn map_default_allocation_failure_draws_the_traced_picture_once() {
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let mut rig = rig().expect("GPU for allocation fallback");
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::framing([16., 3., 12.], 210., 60., 35., 22., PIC).view(PIC);
    let map = CoreLook::four_samples();
    let traced = CoreLook { sun: SunPath::HardwarePlantMarch, ..map };
    let reference = rig.shot(&mut core, &view, traced);
    assert!(reference.rgba.chunks_exact(4).any(|p| p != &reference.rgba[..4]));
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    rig.gpu.set_fail_hook(Some(Arc::new(move |_, label, _| {
        if label != "retained plant depths" { return false; }
        count.fetch_add(1, Ordering::Relaxed);
        true
    })));
    for _ in 0..2 {
        let fallback = rig.shot(&mut core, &view, map);
        assert!(fallback.rgba == reference.rgba && fallback.surface == reference.surface);
        assert_eq!(core.ready_look(map).sun, traced.sun);
    }
    rig.gpu.set_fail_hook(None);
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    rig.no_errors();
}

#[path = "map_default_transitions.rs"]
mod map_default_transitions;

#[path = "shadow_swap_independent.rs"]
mod shadow_swap_independent;
