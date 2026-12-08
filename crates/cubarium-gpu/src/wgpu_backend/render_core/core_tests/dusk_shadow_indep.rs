//! DUSK-SHADOW-TESTS: an independent pass over "shadows follow the setting sun to the horizon"
//! (DUSK-SHADOWS, main afd105049; Wrysk 2026-12-07: no floor on the shadow sun's height, the
//! shadows lengthen right down to the horizon, none once the disc has set, and at a low sun a
//! hill puts the valley in its shadow). Checked on the app's own sun path, the cached filtered
//! sun map (`CoreLook::four_samples`, the mesh primary), whose casters are the terrain's.
//!
//! Expectations come from geometry alone. A column `t` voxels tall standing on a flat floor,
//! under a sun `el` above the horizon whose way along the ground is `dir`, shades the floor
//! points whose ray toward the sun meets the column's footprint within `t / tan(el)` voxels,
//! on any copy of the map (the world is a ring in x, or a torus). Every floor cell is judged at
//! its centre in one straight-down picture of the whole map, against two sets worked out with
//! margins: surely shaded (the footprint shrunk by 0.4 voxels a side, the shadow 2 voxels
//! short) and surely lit (grown by 0.4, 2 voxels long); the cells between are not judged. The
//! length margin is the brief's "within a few voxels": a map's lift over its receivers (a few
//! hundredths of a voxel) times a 2-degree sun's slope (28.6) is already most of a voxel. A
//! cell counts as dark when its luminance is nearer the shaded set's median than the lit
//! set's, so no brightness is pinned; the two medians must also differ. The light's strength
//! is held at noon's (the fade at dusk has its own tests in `weather/tests.rs`), so a low
//! sun's shadow keeps its full contrast here. Haze and ambient occlusion are off: neither is
//! under test, and both vary over the floor. GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::SunPath;

/// The floor's top (`Scene::floor`: bedrock at y 0, soil at y 1).
const G: f32 = 2.0;
/// The picture: the whole 40 x 24 map straight down, 11.5 pixels a voxel.
const SIZE: (u32, u32) = (480, 288);

/// A solid column `side` x `side` cells from cell (x, z), `tall` cells over the floor.
#[derive(Clone, Copy, Debug)]
struct Column {
    x: u32,
    z: u32,
    side: u32,
    tall: u32,
}

fn world(cols: &[Column]) -> Scene {
    let mut s = Scene::empty().floor();
    for c in cols {
        for z in c.z..c.z + c.side {
            for x in c.x..c.x + c.side {
                for y in 2..2 + c.tall {
                    s.solid(x, y, z, 2);
                }
            }
        }
    }
    s
}

/// The unit vector toward a sun `el` degrees up, its way along the ground `az` degrees from
/// +x toward +z.
fn toward(el: f32, az: f32) -> [f32; 3] {
    let (e, a) = (el.to_radians(), az.to_radians());
    [e.cos() * a.cos(), e.sin(), e.cos() * a.sin()]
}

/// Whether the ray from floor point `p` toward the sun (along the ground `dir`, unit; the
/// tangent of its height `tan`) meets a column's footprint grown by `grow` voxels a side
/// within the column's shadow length plus `longer`, on any copy of the map; the copy
/// (x lap, z lap) it meets first.
fn shade_lap(cols: &[Column], torus: bool, p: [f32; 2], dir: [f32; 2], tan: f32, grow: f32, longer: f32) -> Option<(i32, i32)> {
    let (w, d) = (W as f32, D as f32);
    for c in cols {
        let reach = c.tall as f32 / tan + longer;
        if reach <= 0.0 {
            continue;
        }
        for i in -8..=8 {
            for j in if torus { -8..=8 } else { 0..=0 } {
                let lo = [c.x as f32 + i as f32 * w - grow, c.z as f32 + j as f32 * d - grow];
                let hi = [lo[0] + c.side as f32 + 2.0 * grow, lo[1] + c.side as f32 + 2.0 * grow];
                // The segment p + s dir, s in [0, reach], against the box (slabs).
                let (mut s0, mut s1) = (0.0f32, reach);
                for k in 0..2 {
                    if dir[k].abs() < 1e-9 {
                        if p[k] < lo[k] || p[k] > hi[k] {
                            s0 = f32::INFINITY;
                        }
                    } else {
                        let (a, b) = ((lo[k] - p[k]) / dir[k], (hi[k] - p[k]) / dir[k]);
                        s0 = s0.max(a.min(b));
                        s1 = s1.min(a.max(b));
                    }
                }
                if s0 <= s1 {
                    return Some((i, j));
                }
            }
        }
    }
    None
}

/// The geometric reference itself against cases worked by hand (CPU). A 1-voxel column at
/// x 30..31 under a 45-degree sun along +x shades the floor half a voxel off (29.5) and not
/// 1.5 off (28.5); under a 2-degree sun (1 / tan 2 = 28.64) it shades 27.5 off (2.5) and not
/// 29.5 off (0.5); on the 40-wide ring a 2-voxel column (57.3 long) shades 39.5 from its next
/// copy (x 70, 30.5 away) and a sun from -x shades 31.5, not 29.5.
#[test]
fn the_reference_shade_matches_hand_worked_cases() {
    let one = [Column { x: 30, z: 5, side: 1, tall: 1 }];
    let two = [Column { x: 30, z: 5, side: 1, tall: 2 }];
    let east = [1.0, 0.0];
    let at = |x: f32| [x, 5.5];
    let t45 = 45f32.to_radians().tan();
    let t2 = 2f32.to_radians().tan();
    assert_eq!(shade_lap(&one, false, at(29.5), east, t45, 0.0, 0.0), Some((0, 0)));
    assert_eq!(shade_lap(&one, false, at(28.5), east, t45, 0.0, 0.0), None);
    assert_eq!(shade_lap(&one, false, at(2.5), east, t2, 0.0, 0.0), Some((0, 0)));
    assert_eq!(shade_lap(&one, false, at(0.5), east, t2, 0.0, 0.0), None);
    assert_eq!(shade_lap(&two, false, at(39.5), east, t2, 0.0, 0.0), Some((1, 0)));
    assert_eq!(shade_lap(&one, false, at(31.5), [-1.0, 0.0], t45, 0.0, 0.0), Some((0, 0)));
    assert_eq!(shade_lap(&one, false, at(29.5), [-1.0, 0.0], t45, 0.0, 0.0), None);
    // A row off the column's: no shade however low the sun.
    assert_eq!(shade_lap(&two, false, [20.5, 6.5], east, t2, 0.0, 0.0), None);
    // The margins: half a voxel off is surely shaded, 27.5 off at 2 degrees is not (2 short).
    assert!(shade_lap(&one, false, at(29.5), east, t45, -0.4, -2.0).is_none());
    assert!(shade_lap(&one, false, at(2.5), east, t2, -0.4, -2.0).is_none());
    assert!(shade_lap(&one, false, at(4.5), east, t2, -0.4, -2.0).is_some());
}

struct Fixture {
    rig: Rig,
    core: RenderCore,
    cols: Vec<Column>,
    torus: bool,
    view: CoreView,
    look: CoreLook,
}

impl Fixture {
    fn new(torus: bool, cols: &[Column]) -> Option<Self> {
        let base = params();
        let p = VoxelParams { wrap_z: torus, effects: crate::sunvis::Effects { ao: false, ..base.effects }, ..base };
        let mut rig = rig_with_params(p)?;
        let scene = world(cols);
        rig.load(&scene);
        let mut core = rig.core();
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
        let view = CoreCamera::orthographic([W as f32 / 2.0, G, D as f32 / 2.0], 0.0, PITCH_MAX, 25.0).view(SIZE);
        let look = CoreLook { haze: false, ..CoreLook::four_samples() };
        assert_eq!(core.ready_look(look).sun, SunPath::FILTERED_MAP, "the app's sun map is not what this core draws with");
        Some(Self { rig, core, cols: cols.to_vec(), torus, view, look })
    }

    /// The renderer's sun set `el` degrees up toward `az`, everything else the fixture's clear
    /// noon (its light's strength included), uploaded by a walk frame as the app's would be.
    fn set_sun(&mut self, el: f32, az: f32) {
        let mut look = crate::weather::noon(&self.rig.r.params());
        look.sun = toward(el, az);
        self.rig.r.force_look_for_test(look);
        self.rig.target.draw(&self.rig.gpu, &mut self.rig.r, ()).expect("walk frame");
    }

    fn shot(&mut self) -> Shot {
        let (rgba, _) = self.core.render(&self.rig.gpu, &self.rig.r, &self.view, self.look, SIZE).expect("core frame");
        let surface = self.core.read_surface(&self.rig.gpu).expect("surface");
        Shot { rgba, surface }
    }

    /// Frames of a still camera until the map owes nothing (as the app's still camera draws).
    fn settle(&mut self, what: &str) -> Shot {
        for _ in 0..128 {
            let shot = self.shot();
            if !self.core.shadow_work_pending() {
                assert_eq!(self.core.ready_look(self.look).sun, SunPath::FILTERED_MAP, "{what}: the sun map was given up");
                return shot;
            }
        }
        panic!("{what}: the sun map still owes work after 128 frames of a still camera");
    }

    /// Each floor cell's luminance (RGB summed) at its top's centre, where the picture shows
    /// that cell's top there.
    fn floor_cells(&self, shot: &Shot) -> Vec<((u32, u32), i32)> {
        let mut out = Vec::new();
        for z in 0..D {
            for x in 0..W {
                let Some(q) = self.view.project([x as f32 + 0.5, G, z as f32 + 0.5], SIZE) else { continue };
                if q[0] < 0.0 || q[1] < 0.0 || q[0] >= SIZE.0 as f32 || q[1] >= SIZE.1 as f32 {
                    continue;
                }
                let p = q[1] as usize * SIZE.0 as usize + q[0] as usize;
                let s = shot.surface[p];
                let cell = [(s[0] & 0xFFF) % W, (s[0] >> 12) & 0x1FF, (s[0] >> 21) % D];
                if face(s) != 1 || kind(s) == 3 || cell != [x, 1, z] {
                    continue;
                }
                out.push(((x, z), shot.rgba[4 * p..4 * p + 3].iter().map(|&c| i32::from(c)).sum()));
            }
        }
        out
    }

    /// The floor cells surely shaded under every sun of `els` (degrees up, toward `az`) and
    /// those surely lit under every one, each with its luminance and (shaded) the map copy
    /// its shade comes from.
    fn sure_sets(&self, shot: &Shot, els: &[f32], az: f32) -> (Vec<((u32, u32), i32, (i32, i32))>, Vec<((u32, u32), i32)>) {
        let dir = [az.to_radians().cos(), az.to_radians().sin()];
        let (mut dark, mut lit) = (Vec::new(), Vec::new());
        for ((x, z), l) in self.floor_cells(shot) {
            let p = [x as f32 + 0.5, z as f32 + 0.5];
            let tan = |e: &f32| e.to_radians().tan();
            let hits: Vec<_> = els.iter().map(|e| shade_lap(&self.cols, self.torus, p, dir, tan(e), -0.4, -2.0)).collect();
            if hits.iter().all(Option::is_some) {
                dark.push(((x, z), l, hits[0].unwrap()));
            } else if els.iter().all(|e| shade_lap(&self.cols, self.torus, p, dir, tan(e), 0.4, 2.0).is_none()) {
                lit.push(((x, z), l));
            }
        }
        (dark, lit)
    }

    /// Every floor cell surely shaded under all of `els` is dark and every one surely lit
    /// under all of them is lit. Returns the map copies the judged shaded cells' shade
    /// comes from.
    fn judge(&self, shot: &Shot, els: &[f32], az: f32, what: &str) -> Vec<(i32, i32)> {
        let (dark, lit) = self.sure_sets(shot, els, az);
        assert!(dark.len() >= 8 && lit.len() >= 8, "{what}: only {} surely shaded and {} surely lit floor cells in view", dark.len(), lit.len());
        let median = |mut v: Vec<i32>| {
            v.sort_unstable();
            v[v.len() / 2]
        };
        let md = median(dark.iter().map(|c| c.1).collect());
        let ml = median(lit.iter().map(|c| c.1).collect());
        // Two sRGB steps on each channel: a shadow at all.
        assert!(ml - md >= 6, "{what}: no shadow to see: the shaded cells' median luminance {md}, the lit cells' {ml}");
        let lit_shaded: Vec<_> = dark.iter().filter(|c| 2 * c.1 >= md + ml).map(|c| (c.0, c.1)).collect();
        let dark_lit: Vec<_> = lit.iter().filter(|c| 2 * c.1 <= md + ml).collect();
        assert!(
            lit_shaded.is_empty(),
            "{what}: {} of {} floor cells that the columns shade are lit (medians: shaded {md}, lit {ml}), e.g. {:?}",
            lit_shaded.len(), dark.len(), &lit_shaded[..lit_shaded.len().min(8)]
        );
        assert!(
            dark_lit.is_empty(),
            "{what}: {} of {} floor cells no column shades are dark (medians: shaded {md}, lit {ml}), e.g. {:?}",
            dark_lit.len(), lit.len(), &dark_lit[..dark_lit.len().min(8)]
        );
        dark.iter().map(|c| c.2).collect()
    }
}

/// Three 1 x 1 columns on a ring, 4, 2 and 1 voxels tall, each in its own row, the sun along
/// +x (so every shadow stays in its row and runs toward -x).
fn ring_columns() -> Vec<Column> {
    vec![
        Column { x: 30, z: 3, side: 1, tall: 4 },
        Column { x: 30, z: 11, side: 1, tall: 2 },
        Column { x: 30, z: 19, side: 1, tall: 1 },
    ]
}

/// **The shadow is `h / tan(el)` long at 10, 5 and 2 degrees, and none once the sun is
/// down.** The 1-voxel column's shadow is 5.7, 11.4 and 28.6 voxels long (the same column's
/// lengthening as the sun sinks), the 2-voxel's 11.3 and 22.9, the 4-voxel's 22.7 at 10
/// degrees; under the lower suns the taller ones' shadows run round the ring onto their own
/// row's far side, which the copies cover. Rejects a floor on the shadow sun's height (at the
/// old 12 degrees the 1-voxel column's shadow stays 4.7 long), a map that casts nothing under
/// some low height (the old 0.08 cut-off is 4.6 degrees), a map laid out for one sun and read
/// for another, and a shadow cut short of the ring's copies. Then, the sun 1 degree under the
/// horizon: the cells the 2-degree sun shades are as bright as those it lights (no cast shadow
/// once the disc has set).
#[test]
fn a_columns_shadow_on_the_floor_is_its_height_over_the_tangent_of_the_sun_down_to_the_horizon() {
    let Some(mut f) = Fixture::new(false, &ring_columns()) else { return };
    for el in [10.0f32, 5.0, 2.0] {
        f.set_sun(el, 0.0);
        let what = format!("ring, sun {el} degrees up");
        let shot = f.settle(&what);
        f.judge(&shot, &[el], 0.0, &what);
    }
    f.set_sun(-1.0, 0.0);
    let shot = f.settle("ring, sun set 1 degree under the horizon");
    let (dark, lit) = f.sure_sets(&shot, &[2.0], 0.0);
    let median = |mut v: Vec<i32>| {
        v.sort_unstable();
        v[v.len() / 2]
    };
    let (md, ml) = (median(dark.iter().map(|c| c.1).collect()), median(lit.iter().map(|c| c.1).collect()));
    // One sRGB step on each channel: the floor's grain, not a shadow.
    assert!((ml - md).abs() <= 3, "a set sun casts: the would-be shaded cells' median luminance {md}, the rest's {ml}");
    f.rig.no_errors();
}

/// **At a low sun a hill shades the far valley, across copies of a torus map.** One 2 x 2
/// column 3 voxels tall on a 40 x 24 torus; the sun 2 degrees up, 23 degrees round from +x:
/// the shadow is 85.9 voxels long and runs 79 voxels in x and 34 in z, over the x seam twice
/// and the z seam at least once. Every floor cell along it is dark, every cell well off it
/// lit, and the dark cells judged take their shade from at least three different copies of
/// the column. Rejects a map that draws the casters on fewer copies than the shadow crosses
/// (`raster_sun::sun_laps` dropping a copy), a z offset of the copies off by a period, and a
/// shadow cut at some reach short of the hill's.
#[test]
fn on_a_torus_a_low_suns_hill_shadow_crosses_several_copies_of_the_map() {
    let cols = [Column { x: 30, z: 10, side: 2, tall: 3 }];
    let Some(mut f) = Fixture::new(true, &cols) else { return };
    f.set_sun(2.0, 23.0);
    let what = "torus, sun 2 degrees up";
    let shot = f.settle(what);
    let mut laps = f.judge(&shot, &[2.0], 23.0, what);
    laps.sort_unstable();
    laps.dedup();
    assert!(laps.len() >= 3, "{what}: the judged shade comes from only {laps:?}: the fixture does not cross the map's copies");
    f.rig.no_errors();
}

/// **A low sun stepping down keeps its shadow every frame.** The ring's columns, settled under
/// a sun 3 degrees up; then the sun sinks a tenth of a degree a frame to 2 degrees, one frame
/// at each, as the app's still camera would draw it. In every frame the cells shaded under
/// every sun of the walk are dark and those lit under every one are lit (the map may lag the
/// sun, but never shows no shadow, a half-drawn one, or one laid for a sun it is not read
/// with); settled, the shadow is the 2-degree sun's. Rejects a projection swapped in before
/// its tiles are drawn, a map cleared while the new one is drawn, and one never caught up.
#[test]
fn a_low_sun_sinking_frame_by_frame_never_drops_or_misplaces_the_shadow() {
    let Some(mut f) = Fixture::new(false, &ring_columns()) else { return };
    f.set_sun(3.0, 0.0);
    let shot = f.settle("ring, sun 3 degrees up");
    f.judge(&shot, &[3.0], 0.0, "ring, sun 3 degrees up");
    for k in 1..=10 {
        let el = 3.0 - 0.1 * k as f32;
        f.set_sun(el, 0.0);
        let shot = f.shot();
        f.judge(&shot, &[3.0, el], 0.0, &format!("ring, frame {k} of the sun sinking, {el:.1} degrees up"));
    }
    let shot = f.settle("ring, sun settled at 2 degrees");
    f.judge(&shot, &[2.0], 0.0, "ring, sun settled at 2 degrees");
    f.rig.no_errors();
}
