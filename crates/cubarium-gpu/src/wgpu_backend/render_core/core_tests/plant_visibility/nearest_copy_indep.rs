//! NEAREST-COPY-TESTS (independent pass): **a grown plant is drawn fine on its nearest copy round
//! the ring alone; every other copy shows its coarse cells, whole.** Requirements (Wrysk,
//! 2026-12-08, "yeah do the nearest copy thing too"; the NEAREST-COPY brief):
//! - its coarse cells are hidden on the copy drawn fine alone, and only once the hand-over is
//!   done; a crown across the seam (cells stored at the ring's other end) is hidden with it;
//! - the hand-over's dither applies on the fine copy alone; far copies show whole meanwhile;
//! - all three ways the plant pass draws (the cull's list, the vertex pass's overflow walk when
//!   the list is past its room, and the core's own plant list without the feed) obey that;
//! - a plant whose nearest copy is out of view is drawn fine nowhere (its other copies coarse);
//! - the chosen copy is held inside a band about the midpoint and switches past it.
//!
//! Oracle: the pick, as in `plant_cap_indep`. One stand (slot 0) of trunk cells beside the
//! seam (x 0 and 1) with a crown cell stored at x W - 3 (three voxels the other side of the
//! seam). A wide camera looks across the ring (along +z) so that its copies stand side by side
//! on screen: the crown's copy on lap -1 (x -3), the body on lap 0 (x 0..2), the crown on lap 0
//! (x 37: the far copy's), the body on lap 1 (x 40..42). With the fine pass off, the pixels
//! that show the stand split into those copies by the screen x of the gaps between them; with
//! it on, each copy either shows all of its pixels or none. The fine model stands four voxels
//! over the body, off every footprint, so a footprint shows only its coarse cells' fate. Which
//! copy is the fine one follows from the eye's distances alone (worked out per view below);
//! the hold band is set explicitly by the fine look's hysteresis (2^h, the levels' hysteresis
//! as a distance: the brief), and the views sit well inside or well past it.
//!
//! A child of `plant_visibility` (its audit fixture), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::plants::{PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// A picture large enough that a voxel 25 away is about five pixels across in a wide view.
const SIZE: (u32, u32) = (480, 320);
const FOV: f32 = 100.0;
/// The stand's body: x 0 and 1 (beside the seam), y 8 and 9, z 8.
const BODY: [[u32; 3]; 4] = [[0, 8, 8], [1, 8, 8], [0, 9, 8], [1, 9, 8]];
/// Its crown across the seam, at x -3: stored at W - 3.
const CROWN: [[u32; 3]; 2] = [[W - 3, 8, 8], [W - 3, 9, 8]];
/// The fine model's root: its anchor x 0.5, z 8.5 (lap 0's copy of the stand), four voxels
/// over the body's top.
const ROOT: [f32; 3] = [0.0, 14.0, 8.0];
/// Where the cuts between copies are projected: the cells' middle height and depth.
const MID_Y: f32 = 9.0;
const MID_Z: f32 = 8.5;
/// Seam fixture cuts (world x): lap -1's body | lap -1's crown (the near copy's crown, x -3) |
/// lap 0's body (the near copy) | lap 0's crown (x 37, the far copy's) | lap 1's body (the far
/// copy, x 40) | lap 1's crown.
const SEAM_CUTS: [f32; 5] = [-20.5, -1.0, 19.5, 39.0, 59.5];
/// The seam fixture's regions of the near copy (lap 0's stand: its crown on lap -1 and body).
const NEAR: [usize; 2] = [1, 2];
/// Body-only cuts: lap -1 | lap 0 | lap 1 | lap 2.
const BODY_CUTS: [f32; 3] = [-19.0, 21.0, 61.0];
/// The fewest pixels a copy's footprint must have for its count to mean anything.
const MIN_PX: usize = 20;

/// One quarter-voxel cube: the fine model (as `plant_cap_indep`'s).
fn speck() -> Model {
    Model::build(
        &ModelSpec { name: "nearest-copy speck".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells([([0, 0, 0], 0, 0)]),
        vec![Colour { base: [0.1, 0.3, 0.9], emit: None }],
    )
    .unwrap()
}

/// Slot 0 as a grown plant at [`ROOT`], `handover` of the way to its fine model.
fn grown(key: u64, handover: f32) -> FineInstance {
    FineInstance {
        key,
        model: 0,
        place: FinePlace::Grown { root: ROOT, quarter: 0, plant: Some(0), exponent: 1.0, top: 1.0, morph: PlantMorph { handover, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

/// The fine scene: the speck at its one level, the copy held by `2^hysteresis`.
fn fine_scene(instances: Vec<FineInstance>, hysteresis: f32) -> FineScene {
    FineScene { models: vec![speck()], instances, look: LodLook { hysteresis, ..LodLook::default() }, level: Some(0), ..Default::default() }
}

fn camera(focus: Vec3, yaw: f32, zoom: f32) -> CoreView {
    CoreCamera { focus, yaw_deg: yaw, pitch_deg: 0.0, zoom, projection: Projection::Perspective { fov_y_deg: FOV }, slice: None }.view(SIZE)
}

/// Level with the stands, looking along +z from 25 voxels before them, the eye at x `x`.
fn across(x: f32) -> CoreView {
    let v = camera([x, MID_Y, MID_Z], 0.0, 25.0);
    assert!(v.forward[2] > 0.99, "fixture: yaw 0 looks along +z ({:?})", v.forward);
    v
}

/// Level with the stands, looking along +x from x `x`, three voxels to their -z side (so
/// copies a lap apart along the axis do not stand behind one another on screen).
fn along_x(x: f32) -> CoreView {
    let v = camera([x + 16.0, MID_Y, MID_Z - 3.0], 90.0, 16.0);
    assert!(v.forward[0] > 0.99, "fixture: yaw 90 looks along +x ({:?})", v.forward);
    assert!((v.eye[0] - x).abs() < 0.01, "fixture: the eye at x {x} ({:?})", v.eye);
    v
}

/// The eye's distance to the fine model's copy on lap `lap` (x only: this world wraps on x).
fn eye_to_copy(view: &CoreView, lap: i32) -> f32 {
    let p = [ROOT[0] + 0.5 + lap as f32 * W as f32, ROOT[1], ROOT[2] + 0.5];
    let e = view.eye;
    ((p[0] - e[0]).powi(2) + (p[1] - e[1]).powi(2) + (p[2] - e[2]).powi(2)).sqrt()
}

/// One core frame at [`SIZE`], its surface read back.
fn surface(rig: &Rig, core: &mut RenderCore, view: &CoreView) -> Vec<[u32; 4]> {
    core.reset_history();
    let look = CoreLook { life: true, water: false, haze: false, ..plain() };
    core.render(&rig.gpu, &rig.r, view, look, SIZE).expect("core frame");
    core.read_surface(&rig.gpu).expect("surface")
}

/// A pixel showing slot 0 (the feed's pick).
fn slot0(s: [u32; 4]) -> bool {
    plant_pick_slot(s) == Some(0)
}

/// A pixel showing a plant-pass cell (the core's own plant list, which picks no slot: slot 0
/// is the fixture's only plant).
fn plant_kind(s: [u32; 4]) -> bool {
    kind(s) == 2
}

/// The pixels of `off` that `shows` holds, split into regions between the screen x of the
/// world x `cuts` (each at the cells' middle height and depth), ascending by world x.
fn footprints(view: &CoreView, off: &[[u32; 4]], shows: fn([u32; 4]) -> bool, cuts: &[f32]) -> Vec<Vec<usize>> {
    let at = |x: f32| view.project([x, MID_Y, MID_Z], SIZE).expect("fixture: a cut in front of the eye")[0];
    let u: Vec<f32> = cuts.iter().map(|&x| at(x)).collect();
    // Whether the screen's x grows with the world's along the cells' line.
    let rising = at(cuts[0] + 1.0) > u[0];
    assert!(u.windows(2).all(|w| (w[0] < w[1]) == rising), "fixture: the cuts project in order ({u:?})");
    let mut regions = vec![Vec::new(); cuts.len() + 1];
    for (i, &s) in off.iter().enumerate() {
        if shows(s) {
            let px = (i as u32 % SIZE.0) as f32 + 0.5;
            let k = u.iter().filter(|&&c| if rising { c < px } else { c > px }).count();
            regions[k].push(i);
        }
    }
    regions
}

/// How many of each region's pixels show the stand in `frame`.
fn shown(regions: &[Vec<usize>], frame: &[[u32; 4]], shows: fn([u32; 4]) -> bool) -> Vec<usize> {
    regions.iter().map(|r| r.iter().filter(|&&i| shows(frame[i])).count()).collect()
}

/// Regions `fine` (the fine copy's) show none of the stand's coarse cells; every other region
/// shows all of them.
fn expect_fine_on(label: &str, regions: &[Vec<usize>], frame: &[[u32; 4]], shows: fn([u32; 4]) -> bool, fine: &[usize]) {
    let got = shown(regions, frame, shows);
    let wrong: Vec<String> = got.iter().zip(regions).enumerate()
        .filter_map(|(k, (&n, r))| {
            let want = if fine.contains(&k) { 0 } else { r.len() };
            (n != want).then(|| format!("region {k}: {n} of {} pixels show the coarse cells, want {want}", r.len()))
        })
        .collect();
    assert!(wrong.is_empty(), "{label} (fine copy's regions {fine:?}): {}", wrong.join("; "));
}

fn assert_footprints(label: &str, regions: &[Vec<usize>], want: &[usize]) {
    for &k in want {
        assert!(regions[k].len() >= MIN_PX, "fixture, {label}: region {k} has {} pixels of the stand (regions {:?})", regions[k].len(), regions.iter().map(Vec::len).collect::<Vec<_>>());
    }
}

/// The feed fixture: the seam stand (with `slab`, 14 more stands making a slab of 3360 cells
/// behind and below it, seen on two or three laps, which puts the cull past its list's room),
/// the cull on, the view across from x 14, its footprints with the fine pass off.
struct Seam {
    audit: Audit,
    view: CoreView,
    regions: Vec<Vec<usize>>,
    cells: u64,
    room: u64,
}

impl Seam {
    fn new(slab: bool) -> Option<Seam> {
        let mut audit = Audit::new()?;
        let mut plants = vec![Plant { cells: BODY.iter().chain(&CROWN).map(|&at| wood(at)).collect(), tip: 0.0 }];
        if slab {
            for z in 10..D {
                plants.push(Plant { cells: (0..W).flat_map(|x| (0..6).map(move |y| wood([x, y, z]))).collect(), tip: 0.0 });
            }
        }
        let cells = plants.iter().map(|p| p.cells.len() as u64).sum();
        let draw = audit.publish(&plants);
        let room = list_room((draw.out.cells.size() / 16) as u32);
        audit.core.set_cull_life(true);
        let view = across(14.0);
        // From x 14 at depth 25 the fine model's copies are about 29 (lap 0) and 37 (lap 1)
        // away: lap 0's is the nearest.
        assert!(eye_to_copy(&view, 0) < eye_to_copy(&view, 1) && eye_to_copy(&view, 0) < eye_to_copy(&view, -1), "fixture: lap 0's copy is the nearest");
        assert!(audit.core.culls_life(&view), "fixture: the plant pass culls this view (its hidden list is used)");
        let off = surface(&audit.rig, &mut audit.core, &view);
        let regions = footprints(&view, &off, slot0, &SEAM_CUTS);
        assert_footprints("seam", &regions, &[1, 2, 3, 4]);
        Some(Seam { audit, view, regions, cells, room })
    }

    /// A frame with slot 0 handing over `handover` (a fresh key: no copy held).
    fn frame(&mut self, key: u64, handover: f32) -> Vec<[u32; 4]> {
        let a = &mut self.audit;
        a.core.set_fine(&a.rig.gpu, &a.rig.r, Some(fine_scene(vec![grown(key, handover)], 0.25))).unwrap();
        let f = surface(&a.rig, &mut a.core, &self.view);
        let st = a.core.fine_stats().expect("a fine pass");
        assert_eq!(st.plants_drawn, 1, "fixture: slot 0 is drawn fine ({st:?})");
        f
    }

    /// The plant pass's listed cells over its laps (`Life::culled_cells`).
    fn listed(&self) -> u64 {
        self.audit.core.life.culled_cells(&self.audit.rig.gpu).expect("the cull ran")
    }
}

/// **Through the cull's list, a plant drawn fine hides its coarse cells on its fine copy alone,
/// and a crown across the seam goes with it; its one copy drawn fine takes one entry.** The
/// stand's lap 0 copy is the nearest: its body (lap 0) and its crown (stored at the ring's far
/// end, drawn on lap -1) show nothing; the far copy's crown (the same stored cells on lap 0)
/// and body (lap 1) show whole. Catches: hidden on every lap (the far copy vanishes), on no lap
/// (drawn twice), by lap rather than by copy (the far crown on lap 0 hidden, the near crown on
/// lap -1 drawn), and entries on every copy in view (the fine model's lap 1 copy is in view).
#[test]
fn nearest_copy_indep_the_cull_hides_a_plant_on_its_fine_copy_alone_seam_crown_included() {
    let Some(mut fx) = Seam::new(false) else { return };
    assert!(CULL_LAPS as u64 * fx.cells <= fx.room, "fixture: every lap's cells fit the list (the list path, not the overflow)");
    let f = fx.frame(1, 1.0);
    let entries = fx.audit.core.fine_plant_copies(0);
    expect_fine_on("handed over, the cull's list", &fx.regions, &f, slot0, &NEAR);
    assert_eq!(entries, Some(1), "one entry for the plant, its fine copy's, though its lap 1 copy is in view too");
    fx.audit.finish();
}

/// **The hand-over's dither applies on the fine copy alone.** Halfway handed over, the fine
/// copy's body shows some of its coarse pixels and not all (the dither), and so does its crown
/// across the seam (the same copy, drawn on lap -1); the far copy's crown and body show every
/// pixel. Catches the dither leaking to the far copies (keyed by slot alone), the fine copy
/// hidden before its hand-over completes, and the dither left off the fine copy.
#[test]
fn nearest_copy_indep_the_hand_over_dither_stays_on_the_fine_copy() {
    let Some(mut fx) = Seam::new(false) else { return };
    let f = fx.frame(2, 0.5);
    let n = shown(&fx.regions, &f, slot0);
    let len: Vec<usize> = fx.regions.iter().map(Vec::len).collect();
    assert!(n[2] > 0 && n[2] < len[2], "the fine copy's body is dithered, neither hidden nor whole: {} of {}", n[2], len[2]);
    assert!(n[1] < len[1], "the fine copy's crown across the seam is dithered with it: {} of {}", n[1], len[1]);
    for k in [0, 3, 4, 5] {
        assert_eq!(n[k], len[k], "region {k}, a far copy's cells, shows whole during the hand-over ({n:?} of {len:?})");
    }
    fx.audit.finish();
}

/// **Past the list's room the vertex pass's overflow walk hides the fine copy alone too.** A
/// slab of 3360 cells seen on two or three laps puts the cull past its room (every lap draws
/// every cell, each cell checked against the hidden list in the vertex pass); the stand handed
/// over shows as through the list: the near copy (body and crown across the seam) hidden, the
/// far copy whole. Catches the overflow walk hiding a listed slot on every lap or none.
#[test]
fn nearest_copy_indep_the_overflow_walk_hides_on_the_fine_copy_alone() {
    let Some(mut fx) = Seam::new(true) else { return };
    let f = fx.frame(3, 1.0);
    let listed = fx.listed();
    assert!(2 * fx.cells > fx.room, "fixture: two laps of every cell pass the room");
    assert!(listed >= 2 * fx.cells, "fixture: the cull fell back to every cell on every lap (listed {listed}, cells {}, room {})", fx.cells, fx.room);
    expect_fine_on("handed over, the overflow walk", &fx.regions, &f, slot0, &NEAR);
    fx.audit.finish();
}

/// **The core's own plant pass (no feed) cuts the fine copy's cells on its lap alone.** The
/// same stand through the core's plant list (stamped trunk cells, which the walk leaves to the
/// plant pass): handed over, the near copy (body on lap 0, crown across the seam on lap -1)
/// shows no plant pixel; the far copy's crown (lap 0) and body (lap 1) show whole. Catches the
/// per-lap cuts applied on every lap, on the wrong lap, or not at all.
#[test]
fn nearest_copy_indep_the_core_plant_list_cuts_the_fine_copy_alone() {
    let p = VoxelParams { plants: Some(PlantMotion { supersample: 2, feed_life: false, ..PlantMotion::default() }), ..params() };
    let Some(mut rig) = rig_with_params(p) else { return };
    let mut scene = Scene::empty();
    let cells: Vec<[u32; 3]> = BODY.iter().chain(&CROWN).copied().collect();
    for c in &cells {
        scene.part(c[0], c[1], c[2], PART_TRUNK);
    }
    rig.key += 1;
    let p = rig.r.params();
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]);
        let list = st.plants.expect("the plant pass's list");
        list.cells = cells.iter().map(|&c| pack_cell(c, 0, 0.0, false, SETTLED, 0)).collect();
        list.plants = vec![PlantRec::default()];
    }), "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    let mut core = rig.core();
    assert!(!core.feeds_life(), "fixture: the core draws its own plant list");
    let view = across(14.0);
    let off = surface(&rig, &mut core, &view);
    let regions = footprints(&view, &off, plant_kind, &SEAM_CUTS);
    assert_footprints("core list", &regions, &[1, 2, 3, 4]);
    core.set_fine(&rig.gpu, &rig.r, Some(fine_scene(vec![grown(4, 1.0)], 0.25))).unwrap();
    let f = surface(&rig, &mut core, &view);
    let st = core.fine_stats().expect("a fine pass");
    assert_eq!(st.plants_drawn, 1, "fixture: slot 0 is drawn fine ({st:?})");
    expect_fine_on("handed over, the core's plant list", &regions, &f, plant_kind, &NEAR);
    rig.no_errors();
}

/// **A plant whose nearest copy is out of view is drawn fine nowhere; its copies in view show
/// their coarse cells whole.** Looking along +x from x 14: the stand's lap 0 copy (x 0.5) is
/// 14 behind the eye and its nearest; its lap 1 copy (x 40.5, 27 ahead) and lap 2 copy are in
/// view. Control: from x 30 the lap 1 copy (10 ahead) is the nearest and in view, and is drawn
/// fine there (its coarse cells hidden), so the fine model can be drawn on that copy. Catches a
/// plant drawn fine on whatever copy is in view (the copy rule ignoring the nearest), and one
/// hidden while drawn fine nowhere (drawn by nothing).
#[test]
fn nearest_copy_indep_a_plant_whose_nearest_copy_is_out_of_view_is_not_drawn_fine() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[Plant { cells: BODY.iter().map(|&at| wood(at)).collect(), tip: 0.0 }]);
    audit.core.set_cull_life(true);
    let (near, far) = (along_x(30.0), along_x(14.0));
    assert!(eye_to_copy(&near, 1) < eye_to_copy(&near, 0), "fixture: from x 30 lap 1's copy is the nearest");
    assert!(eye_to_copy(&far, 0) < eye_to_copy(&far, 1), "fixture: from x 14 lap 0's copy (behind the eye) is the nearest");
    let mut regions = Vec::new();
    for view in [&near, &far] {
        assert!(audit.core.culls_life(view), "fixture: the plant pass culls the view");
        let off = surface(&audit.rig, &mut audit.core, view);
        regions.push(footprints(view, &off, slot0, &[61.0]));
        assert_footprints("along x", regions.last().unwrap(), &[0]);
    }

    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(fine_scene(vec![grown(5, 1.0)], 0.25))).unwrap();
    let f = surface(&audit.rig, &mut audit.core, &near);
    let st = audit.core.fine_stats().expect("a fine pass");
    assert_eq!(st.plants_drawn, 1, "control: its nearest copy in view, it is drawn fine ({st:?})");
    expect_fine_on("control, the nearest copy in view", &regions[0], &f, slot0, &[0]);

    // A fresh key: nothing held from the control frame.
    audit.core.set_fine_instances(vec![grown(6, 1.0)], LodLook { hysteresis: 0.25, ..LodLook::default() }, Some(0));
    let f = surface(&audit.rig, &mut audit.core, &far);
    let st = audit.core.fine_stats().expect("a fine pass");
    assert_eq!(st.plants_drawn, 0, "its nearest copy out of view: not drawn fine on a far copy ({st:?})");
    assert_eq!(audit.core.fine_plant_copies(0), None, "no fine entry on any copy");
    expect_fine_on("the nearest copy out of view", &regions[1], &f, slot0, &[]);
    audit.finish();
}

/// **The fine copy is held inside a band about the midpoint and switches past it.** Hold
/// `2^0.5` (an explicit hysteresis of half a level, about 1.41). The eye walks across the ring
/// at depth 25: from x 12 lap 0's copy is the nearest (drawn fine); at x 23 lap 1's is nearer,
/// by under the hold (about 1.1): lap 0's stays; at x 36 lap 1's is nearer by over the hold
/// (about 1.7): it switches; back at x 18 lap 0's is nearer by under the hold: lap 1's stays.
/// Each frame hides exactly the held copy's coarse cells. Catches a flip at the midpoint (no
/// hold), a copy that never switches, and a hold that ignores which copy was drawn.
#[test]
fn nearest_copy_indep_the_fine_copy_is_held_inside_the_band_and_switches_past_it() {
    const HYST: f32 = 0.5;
    let hold = 2f32.powf(HYST);
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[Plant { cells: BODY.iter().map(|&at| wood(at)).collect(), tip: 0.0 }]);
    audit.core.set_cull_life(true);
    // (eye x, the lap drawn fine: lap 0's copy is region 1, lap 1's region 2).
    let walk: [(f32, usize); 4] = [(12.0, 0), (23.0, 0), (36.0, 1), (18.0, 1)];
    let views: Vec<CoreView> = walk.iter().map(|&(x, _)| across(x)).collect();
    let ratio = |v: &CoreView| eye_to_copy(v, 0) / eye_to_copy(v, 1);
    assert!(ratio(&views[0]) < 1.0, "fixture: from x 12 lap 0's copy is the nearest");
    assert!(ratio(&views[1]) > 1.0 && ratio(&views[1]) < hold, "fixture: from x 23 lap 1's is nearer, inside the band ({})", ratio(&views[1]));
    assert!(ratio(&views[2]) > hold, "fixture: from x 36 lap 1's is nearer past the band ({})", ratio(&views[2]));
    assert!(ratio(&views[3]) < 1.0 && 1.0 / ratio(&views[3]) < hold, "fixture: from x 18 lap 0's is nearer, inside the band ({})", 1.0 / ratio(&views[3]));
    let mut regions = Vec::new();
    for v in &views {
        assert!(audit.core.culls_life(v), "fixture: the plant pass culls the view");
        let off = surface(&audit.rig, &mut audit.core, v);
        regions.push(footprints(v, &off, slot0, &BODY_CUTS));
        assert_footprints("walk", regions.last().unwrap(), &[1, 2]);
    }
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(fine_scene(vec![grown(7, 1.0)], HYST))).unwrap();
    for (i, (v, &(x, lap))) in views.iter().zip(&walk).enumerate() {
        let f = surface(&audit.rig, &mut audit.core, v);
        let st = audit.core.fine_stats().expect("a fine pass");
        assert_eq!(st.plants_drawn, 1, "frame {i} (eye x {x}): drawn fine ({st:?})");
        expect_fine_on(&format!("frame {i}, eye x {x}: the copy on lap {lap}"), &regions[i], &f, slot0, &[1 + lap]);
    }
    audit.finish();
}

/// At x 23 the two plants' nearest roots are on lap 1 (40.5 and 41.5).
/// From 25 voxels back the first root on lap 0 is only 1.10 times as far
/// as its nearest copy, inside the explicit 2^0.25 hold. A new key takes
/// lap 1 immediately, even if it occupies the first plant's old list index.
#[test]
fn nearest_copy_indep_a_grown_plants_fade_follows_its_key_until_it_leaves() {
    use crate::wgpu_backend::render_core::fine::ENTRY_BYTES;

    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood(BODY[0]), 0.0), stand(wood(BODY[1]), 0.0)]);
    let model = Model::build(
        &ModelSpec { name: "two levels".into(), finest: 0.25, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..8).map(|i| ([i & 1, i >> 1 & 1, i >> 2], 0, 0))),
        vec![Colour { base: [0.1, 0.3, 0.9], emit: None }],
    ).unwrap();
    let a = grown(8, 0.5);
    let b = FineInstance { key: 9, model: 0, place: FinePlace::Grown {
        root: [1.0, ROOT[1], ROOT[2]], quarter: 0, plant: Some(1), exponent: 1.0, top: 1.0,
        morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) },
    } };
    let fine = LodLook { target_px: 0.01, hysteresis: 0.25, fade_s: 2.0 };
    let coarse = LodLook { target_px: 100.0, ..fine };
    let core = &mut audit.core;
    core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(FineScene { models: vec![model], ..Default::default() })).unwrap();
    core.set_fine_shadows(true);
    let frame = |core: &mut RenderCore, t, x, list, look, shadows| {
        core.set_fine_clock(t);
        core.set_fine_instances(list, look, None);
        core.set_fine_shadow_plants(shadows);
        core.render(&audit.rig.gpu, &audit.rig.r, &across(x), CoreLook { life: true, ..plain() }, PIC).unwrap();
        let pass = core.fine.as_ref().unwrap();
        // The plant entries precede the sun's. Read pos.x, pos.w (voxel
        // size) and cast.zw (the interval of dither samples this level owns).
        let mut spans: Vec<_> = pass.entry_bytes().chunks_exact(ENTRY_BYTES as usize)
            .take(pass.stats.plant_entries as usize).map(|bytes| {
                let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
                [f(0), f(3), f(30), f(31)]
            }).collect();
        spans.sort_by(|a, b| a.partial_cmp(b).unwrap());
        spans
    };
    let start = [0.5, 0.25, 0.0, 0.5];
    let new = [41.5, 0.5, 0.0, 1.0];
    assert_eq!(frame(core, 0.0, 12.0, vec![a], fine, false), [start]);
    assert_eq!(frame(core, 1.0, 23.0, vec![a, b], coarse, false), [start, new]);

    // At the midpoint A's two levels split its half of the pixel equally.
    // Switching on fine shadows adds casters without a second camera copy.
    for shadows in [false, true] {
        let spans = frame(core, 2.0, 23.0, vec![b, a], coarse, shadows);
        assert_eq!(spans, [[0.5, 0.25, 0.25, 0.5], [0.5, 0.5, 0.0, 0.25], new]);
        assert_eq!(core.fine_plant_copies(0), Some(1));
        let stats = core.fine_stats().unwrap();
        assert_eq!(stats.casters, if shadows { 2 } else { 0 });
        assert_eq!(stats.cast_faces > 0, shadows);
    }

    // A leaves and returns before its old fade would end. It must start
    // coarse on lap 1, with neither the old level nor the old lap held.
    assert_eq!(frame(core, 2.25, 23.0, vec![b], coarse, false), [new]);
    assert_eq!(frame(core, 2.5, 23.0, vec![a, b], coarse, false), [[40.5, 0.5, 0.0, 0.5], new]);
    audit.finish();
}
