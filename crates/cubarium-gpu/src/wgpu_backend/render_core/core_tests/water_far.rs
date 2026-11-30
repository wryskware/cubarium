//! WATER-FAR-TESTS: independent checks of WATER-FAR's switches and counters (`RenderCore::
//! set_water_floors`, `set_water_own_terms`, `set_water_borrowed_floors`,
//! `set_cull_water_chunks`; `mesh_shade.wgsl` msLendFloors, `rcore_water_pass.wgsl` mwCount,
//! `mesh_core/water.rs` chunk_runs and `WaterCounts`).
//!
//! Contract (WATER-FAR's own words): lent floors and chunk culling leave the picture unchanged
//! (exact); the shade's lent floors and the own terms stay within the parity rule; a sample the
//! far-zoom cap borrowed a colour for, or the sky, is never lent; a full floor buffer falls back
//! to shading. Oracles: the same switch off on the same tiny hand-built world and view (byte for
//! byte, or the parity rule the hardware mirror is held to: mean at most 0.3 of 255 and p99 at
//! most 5 over the water's pixels), the frame drawn twice (the oracle's own determinism), and the
//! counters' documented meanings (every listed pixel is the extra pass's; every work unit is a
//! term, a trace or a hit shade; every mirror share is taken, skipped to the sky or traced).
//! Never recorded pictures, never tuned defaults: the tests set every switch they rely on.
//!
//! A child of `core_tests::water::raster`, sharing its rig, scenes and readbacks. GPU tests skip
//! without an adapter (`cargo nextest run -p cubarium-gpu --features rtx water_far`). Pictures
//! 96 x 64 on the mesh primary at 4 samples, where at these zooms a pixel's samples sit on up to
//! four floor texels (a texel a quarter of a cell, a cell 1.6 pixels).
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::WorkCounts;

/// A lake over the whole ring (x 0..40, across the seam) from the strip's near end (z 0, where
/// the void is behind its side) to z 18, two cells deep (y 2..4, surface at y 4), on a floor
/// whose top cells alternate bedrock (dark) and rock (pale) by cell, so a floor texel's colour
/// differs from its neighbour cell's. Pillars of rock stand out of it, two by the seam. Under
/// x 24..27, z 6..9 the floor is cut away to the bottom of the world: looking down through the
/// water there meets nothing (sky floors beside floor texels at the hole's rim).
fn lake() -> Scene {
    lake_over(0..W, 0..18)
}

/// [`lake`]'s floor, hole and pillars with its water only over columns `xs` x `zs`.
fn lake_over(xs: std::ops::Range<u32>, zs: std::ops::Range<u32>) -> Scene {
    let mut s = Scene::empty();
    for z in 0..D {
        for x in 0..W {
            let hole = (24..27).contains(&x) && (6..9).contains(&z);
            if !hole {
                s.solid(x, 0, z, DARK);
                s.solid(x, 1, z, if (x + z) % 2 == 0 { DARK } else { PALE });
            }
        }
    }
    for z in zs {
        for x in xs.clone() {
            for y in 2..4 {
                wet(&mut s, x, y, z, 255);
            }
        }
    }
    for (x, z) in [(39, 8), (0, 9), (20, 5), (10, 14), (30, 12)] {
        for y in 2..7 {
            s.solid(x, y, z, PALE);
        }
    }
    s
}

fn far_look() -> CoreLook {
    CoreLook { primary: MESH_4X, ..wlook(true) }
}

/// A rig with `lake` loaded; its core, with the far-zoom cap `cap`.
fn lake_rig(reflections: bool, cap: ShadeCap) -> Option<(Rig, RenderCore, Scene)> {
    scene_rig(lake(), reflections, cap)
}

fn scene_rig(scene: Scene, reflections: bool, cap: ShadeCap) -> Option<(Rig, RenderCore, Scene)> {
    let mut rig = wrig(wparams(reflections))?;
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    core.set_shade_cap(cap);
    Some((rig, core, scene))
}

/// Far views of the lake (a cell 1.6 px or less): straight down over the whole strip (the ring
/// repeats in x: the seam in view twice), oblique across the seam toward the near end's void,
/// a nearer one (a cell 3.2 px), and one of the far shore, a sixth of it water (its lenders
/// fit in WATER-FAR's floor room, a quarter of the pixels' samples; the others' do not).
fn far_views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("far, straight down", CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 40.0).view(PIC)),
        ("far, oblique across the seam", CoreCamera::orthographic([0.5, 3.0, 9.0], 160.0, 40.0, 34.0).view(PIC)),
        ("nearer, straight down", CoreCamera::orthographic([26.0, 3.0, 8.0], 0.0, 90.0, 20.0).view(PIC)),
        ("the lake's far shore", CoreCamera::orthographic([20.0, 3.0, 22.0], 0.0, 90.0, 12.0).view(PIC)),
    ]
}

/// Cap two texels everywhere, borrowing from any face and any class: past two texels a pixel's
/// others take the nearest coloured texel's colour (often the other floor material's).
const BORROW_ANY: ShadeCap = ShadeCap { texels: 2, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: false };

fn counted(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> (Wet, WorkCounts) {
    core.set_counting(&rig.gpu, true);
    let shot = frame(rig, core, view, look, PIC);
    let n = core.work_counts(&rig.gpu).expect("work counts");
    core.set_counting(&rig.gpu, false);
    (shot, n)
}

fn water_px(a: &Wet) -> Vec<usize> {
    (0..a.depth.len()).filter(|&p| a.depth[p] < NONE).collect()
}

/// Byte-equal pictures and the same water depth everywhere.
fn same_water(a: &Wet, b: &Wet, what: &str) {
    let px = (0..a.depth.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count();
    assert!(a.rgba == b.rgba, "{what}: the pictures differ at {px} pixels");
    let dp = (0..a.depth.len()).filter(|&p| a.depth[p].to_bits() != b.depth[p].to_bits()).count();
    assert_eq!(dp, 0, "{what}: the water depth differs at {dp} pixels");
}

/// Mean and 99th percentile of |a - b| per RGB channel over the pixels with water in either.
fn parity(a: &Wet, b: &Wet) -> (f64, u8, usize) {
    let px: Vec<usize> = (0..a.depth.len()).filter(|&p| a.depth[p] < NONE || b.depth[p] < NONE).collect();
    let mut d: Vec<u8> = px.iter().flat_map(|&p| (0..3).map(move |c| a.rgba[4 * p + c].abs_diff(b.rgba[4 * p + c]))).collect();
    let mean = d.iter().map(|&x| f64::from(x)).sum::<f64>() / d.len().max(1) as f64;
    d.sort_unstable();
    (mean, d.get((d.len() * 99) / 100).copied().unwrap_or(0), px.len())
}

fn listed(n: &WorkCounts) -> u32 {
    let w = &n.water;
    w.listed_keys + w.listed_floor + w.listed_life + w.listed_terms + w.listed_hits
}

// --- 1. floors lent by the mesh to the water's extra pass ------------------------------------

/// **The water's extra pass draws the same picture with the mesh's floors lent as shading them
/// itself, byte for byte, and every lender has room (WATER-FAR-2), also where it asks past
/// WATER-FAR's room of a quarter of the pixels' samples.** The lake
/// at three far views, uncapped and under a cap of two texels borrowing across materials, with
/// the shade taking no lent floors (so the extra pass gets the same pixels either way) and its
/// own terms off and on. The counters show the switch is not idle: the same pixels, walks and
/// mirror rays in the extra pass, but fewer floor shades there in some view; every view's
/// lenders within the room (`floor_want <= floor_room`), some past a quarter of it. Rejects a
/// lent colour other than the one the extra pass would shade (a wrong sample's entry, another
/// pixel's, a cap-borrowed colour lent as shaded), a lender without room, and a lent floor
/// that changes what the extra pass is given.
#[test]
fn lent_floors_draw_the_extra_pass_picture_exactly_with_and_past_their_room() {
    let Some((rig, mut core, _)) = lake_rig(false, ShadeCap::OFF) else { return };
    let look = far_look();
    let (mut fits, mut overflows, mut fewer) = (Vec::new(), Vec::new(), Vec::new());
    for (what, view) in far_views() {
        for (cap_name, cap) in [("uncapped", ShadeCap::OFF), ("cap 2, any class", BORROW_ANY)] {
            for own in [false, true] {
                let at = format!("{what}, {cap_name}, own terms {own}");
                core.set_shade_cap(cap);
                core.set_water_own_terms(own);
                core.set_water_floors(false, false);
                let off = frame(&rig, &mut core, &view, look, PIC);
                let again = frame(&rig, &mut core, &view, look, PIC);
                same_water(&again, &off, &format!("{at}: the same frame twice (the oracle)"));
                let (_, n_off) = counted(&rig, &mut core, &view, look);
                core.set_water_floors(true, false);
                let lent = frame(&rig, &mut core, &view, look, PIC);
                let (_, n_on) = counted(&rig, &mut core, &view, look);
                same_water(&lent, &off, &at);
                let (a, b) = (&n_off.water, &n_on.water);
                assert!(water_px(&off).len() > 1000, "{at}: water at only {} pixels", water_px(&off).len());
                assert_eq!((a.x_pixels, a.x_walks, a.x_traces), (b.x_pixels, b.x_walks, b.x_traces), "{at}: lending changed what the extra pass was given ({a:?} / {b:?})");
                assert_eq!(a.floor_want, 0, "{at}: the mesh lent floors with the switch off ({a:?})");
                assert!(b.x_floors <= a.x_floors, "{at}: more floor shades with floors lent: {} > {}", b.x_floors, a.x_floors);
                if b.x_floors < a.x_floors {
                    fewer.push(at.clone());
                }
                assert!(b.floor_want <= b.floor_room, "{at}: the lenders asked past the room: {b:?}");
                if b.floor_want > 0 && 4 * b.floor_want <= b.floor_room {
                    fits.push(at.clone());
                } else if 4 * b.floor_want > b.floor_room {
                    overflows.push(at.clone());
                }
                eprintln!("{at}: extra px {}, floors {} -> {}, lent {}/{}", a.x_pixels, a.x_floors, b.x_floors, b.floor_want, b.floor_room);
            }
        }
    }
    assert!(!fewer.is_empty(), "no view took a lent floor in place of a shade: the switch is idle");
    assert!(!fits.is_empty(), "no view's lenders fit a quarter of the floor room: the small case is idle");
    assert!(!overflows.is_empty(), "no view's lenders passed a quarter of the floor room (WATER-FAR's room): the large case is idle");
    core.set_water_floors(true, true);
    core.set_water_own_terms(true);
    rig.no_errors();
}

// --- 2. cap-borrowed and sky samples are never lent ------------------------------------------

/// **A floor sample the far-zoom cap borrowed a colour for, or the sky, is never lent; the
/// borrowed-floor study is off by default.** A pond (the lake's water over x 20..32, z 3..12
/// only, so its lenders fit the floor room and which pixels are lent does not hang on the
/// order the GPU runs them) far and straight down over its hole (sky
/// floors beside floor texels at its rim, checked on the surface output: sky behind water
/// beside floor behind water) under a cap of two texels borrowing across materials (checked:
/// the mesh's extra pass borrowed). The water's extra pass with floors lent draws exactly what
/// it draws shading them itself, so no borrowed colour reached it as a shaded one. A core with
/// every water switch at its default draws exactly what it draws with the study set off, and
/// the study on draws something else (so the default-off check is not idle). Rejects a lent
/// borrowed colour (the extra pass or the shade then takes the other material's colour for a
/// floor) and a study switched on by default.
#[test]
fn cap_borrowed_and_sky_floors_are_never_lent_and_the_borrowed_study_is_off_by_default() {
    let Some((rig, mut core, _)) = scene_rig(lake_over(20..32, 3..12), false, BORROW_ANY) else { return };
    let look = far_look();
    let view = CoreCamera::orthographic([25.5, 3.0, 7.5], 0.0, 90.0, 24.0).view(PIC);
    let default = frame(&rig, &mut core, &view, look, PIC);
    let (_, n) = counted(&rig, &mut core, &view, look);
    assert!(n.borrowed > 0, "the cap borrowed nothing: the fixture is idle ({n:?})");
    assert!(n.water.floor_want > 0 && n.water.floor_want <= n.water.floor_room, "the pond's lenders should fit the room: {:?}", n.water);
    let wet = water_px(&default);
    let sky_behind = |p: usize| default.surface[p][1] & 7 == 7;
    let rim = wet.iter().filter(|&&p| sky_behind(p) && [p.wrapping_sub(1), p + 1].iter().any(|&q| q < default.depth.len() && default.depth[q] < NONE && !sky_behind(q))).count();
    assert!(rim > 0, "no water pixel with the sky behind it beside one with a floor behind it");

    core.set_water_own_terms(false);
    core.set_water_floors(false, false);
    let off = frame(&rig, &mut core, &view, look, PIC);
    core.set_water_floors(true, false);
    let lent = frame(&rig, &mut core, &view, look, PIC);
    same_water(&lent, &off, "cap 2 borrowing across materials, floors lent to the extra pass");

    core.set_water_own_terms(true);
    core.set_water_floors(true, true);
    core.set_water_borrowed_floors(false);
    let study_off = frame(&rig, &mut core, &view, look, PIC);
    same_water(&study_off, &default, "every switch at its default against the borrowed-floor study set off");
    core.set_water_borrowed_floors(true);
    let study_on = frame(&rig, &mut core, &view, look, PIC);
    assert!(study_on.rgba != default.rgba, "the borrowed-floor study on draws the default picture: the default-off check is idle");
    core.set_water_borrowed_floors(false);
    rig.no_errors();
}

// --- 3. water chunks culled per lap ----------------------------------------------------------

/// A straight-down view `height` tall whose picture's least world x is `left` (found from the
/// view's own corner rays, so the test does not assume which screen axis x runs along).
fn edge_view(left: f32, z: f32, height: f32) -> CoreView {
    let xmin = |v: &CoreView| {
        [[0.0, 0.0], [PIC.0 as f32, 0.0], [0.0, PIC.1 as f32], [PIC.0 as f32, PIC.1 as f32]].iter().map(|&q| v.rays.at(q).0[0]).fold(f32::MAX, f32::min)
    };
    let probe = CoreCamera::orthographic([0.0, 3.0, z], 0.0, 90.0, height).view(PIC);
    let fx = left - xmin(&probe);
    let v = CoreCamera::orthographic([fx, 3.0, z], 0.0, 90.0, height).view(PIC);
    assert!((xmin(&v) - left).abs() < 1e-3, "the view's left edge is at {}, not {left}", xmin(&v));
    v
}

/// **Culling the water's chunks per lap never drops a chunk in view.** The lake (water in every
/// chunk of the 3 x 2: x 0..16, 16..32, 32..40; z 0..16, 16..18) drawn with the chunks culled
/// and without, byte for byte and water depth for water depth, at views whose edge cuts a chunk
/// to its last half cell: half a cell left of the seam (lap -1's last chunk, x -8..0, in view
/// only at -0.5..0) and half a cell left of a chunk boundary (x 15.5..16 of chunk 0), both
/// across the z chunk boundary; a far view where the seam is in view twice; a perspective view
/// low across the seam. Culling is not idle: it issues fewer chunk draws than chunks x laps in
/// some view, and without it every lap draws every chunk. Rejects a chunk box short by a cell
/// at its far x or at the ring's end, a lap's offset taken the wrong way, runs that skip a
/// chunk or start one late.
#[test]
fn culled_water_chunks_never_drop_a_chunk_in_view() {
    let Some((rig, mut core, _)) = lake_rig(false, ShadeCap::OFF) else { return };
    let look = far_look();
    core.set_water_floors(true, true);
    let views = [
        ("half a cell left of the seam", edge_view(-0.5, 16.0, 16.0)),
        ("half a cell left of a chunk boundary", edge_view(15.5, 16.0, 16.0)),
        ("far, the seam in view twice", CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 40.0).view(PIC)),
        ("low across the seam", CoreCamera::perspective([0.0, 3.0, 10.0], 75.0, 20.0, 45.0, 16.0).view(PIC)),
    ];
    let mut culled_some = false;
    for (what, view) in &views {
        core.set_cull_water_chunks(false);
        let (all, n_all) = counted(&rig, &mut core, view, look);
        core.set_cull_water_chunks(true);
        let (culled, n_cull) = counted(&rig, &mut core, view, look);
        same_water(&culled, &all, what);
        let (a, c) = (&n_all.water, &n_cull.water);
        assert!(a.laps > 0 && a.chunks == 6, "{what}: {} laps, {} chunks", a.laps, a.chunks);
        assert_eq!(a.chunk_draws, a.chunks * a.laps, "{what}: unculled, every lap draws every chunk");
        assert_eq!(c.laps, a.laps, "{what}: culling changed the laps");
        assert!(c.chunk_draws <= a.chunk_draws, "{what}: culled {} draws, unculled {}", c.chunk_draws, a.chunk_draws);
        culled_some |= c.chunk_draws < a.chunk_draws;
        assert!(water_px(&all).len() > 500, "{what}: water at only {} pixels", water_px(&all).len());
        eprintln!("{what}: {} laps, chunk draws {} -> {}", a.laps, a.chunk_draws, c.chunk_draws);
    }
    assert!(culled_some, "no view culled a chunk: the culling is idle");
    rig.no_errors();
}

// --- 4. own terms for a pixel's third and fourth entry texels ---------------------------------

/// **A pixel working its third and fourth entry texels' terms itself draws within the parity
/// rule of listing it for the extra pass, and is no longer listed for them.** The lake with
/// reflections on at the far views, floors lent to the extra pass only: own terms on against
/// off, mean at most 0.3 of 255 and p99 at most 5 over the water's pixels (the rule the water's
/// hardware mirror is held to; the shade takes one walk from the pixel's first entry for all its
/// entries where the extra pass walks each, so pixels whose entries' paths differ, at shores and
/// pillars, may differ a little). Straight down over flat water away from any edge (no
/// reflections, every entry's path the same two cells), byte for byte. Off, pixels are listed
/// for their terms; on, none is, and the shade works terms for itself. Rejects a third or fourth
/// texel given another texel's terms (a wrong `mwTermsOf` slot or own bit), terms worked from
/// the wrong sample's ray, and a pixel still listed for its terms.
#[test]
fn own_terms_draw_within_parity_of_the_extra_pass_and_list_no_pixel_for_terms() {
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let look = far_look();
    // The shade's lent floors off, so the comparison is own terms alone (with them on too the
    // picture leaves the rule: the second DEFECT test below).
    core.set_water_floors(true, false);
    let mut rows = Vec::new();
    let mut listed_off = 0;
    for (what, view) in far_views().into_iter().take(2) {
        core.set_water_own_terms(false);
        let (off, n_off) = counted(&rig, &mut core, &view, look);
        core.set_water_own_terms(true);
        let (on, n_on) = counted(&rig, &mut core, &view, look);
        let (mean, p99, n) = parity(&on, &off);
        assert!(n > 1000, "{what}: water at only {n} pixels");
        assert_eq!(n_on.water.listed_terms, 0, "{what}: own terms on, yet {} pixels listed for their terms", n_on.water.listed_terms);
        assert!(n_on.water.terms_own > n_off.water.terms_own, "{what}: own terms on worked no more terms in the shade ({} vs {})", n_on.water.terms_own, n_off.water.terms_own);
        listed_off += n_off.water.listed_terms;
        rows.push((what, mean, p99, n_off.water.listed_terms));
    }
    eprintln!("own terms on vs off (mean, p99, listed for terms off): {rows:?}");
    assert!(listed_off > 0, "own terms off listed no pixel for its terms: the comparison is idle");
    let bad: Vec<_> = rows.iter().filter(|(_, mean, p99, _)| *mean > 0.3 || *p99 > 5).collect();
    assert!(bad.is_empty(), "own terms vs listed outside the rule: {bad:?}");
    rig.no_errors();

    // Flat water, no edge: straight down, no reflections, pixels whose whole 3 x 3 neighbourhood
    // sees the lake's surface over the floor's top (the surface's cell at y 1, its face up).
    // The shade's lent floors off (byte for byte: see the DEFECT test below).
    let Some((rig, mut core, _)) = lake_rig(false, ShadeCap::OFF) else { return };
    core.set_water_floors(true, false);
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 40.0).view(PIC);
    core.set_water_own_terms(false);
    let (off, n_off) = counted(&rig, &mut core, &view, look);
    core.set_water_own_terms(true);
    let on = frame(&rig, &mut core, &view, look, PIC);
    assert!(n_off.water.listed_terms > 0, "the flat view listed no pixel for its terms: idle");
    let (w, h) = (PIC.0 as usize, PIC.1 as usize);
    let surf_depth = off.depth[water_px(&off)[0]];
    let flat = |p: usize| off.depth[p] == surf_depth && face(off.surface[p]) == 1 && (off.surface[p][0] >> 12) & 0x1FF == 1;
    let interior: Vec<usize> = (0..w * h)
        .filter(|&p| {
            let (x, y) = (p % w, p / w);
            x > 0 && y > 0 && x + 1 < w && y + 1 < h && (0..9).all(|k| flat((y + k / 3 - 1) * w + x + k % 3 - 1))
        })
        .collect();
    assert!(interior.len() > 500, "only {} interior flat-water pixels", interior.len());
    let differ: Vec<usize> = interior.iter().copied().filter(|&p| step(&on.rgba, &off.rgba, p) > 0).collect();
    assert!(differ.is_empty(), "own terms changed {} of {} interior flat-water pixels (first {:?}, by {})", differ.len(), interior.len(), differ.first(), differ.first().map_or(0, |&p| step(&on.rgba, &off.rgba, p)));
    rig.no_errors();
}

// --- 5. the water's counters -------------------------------------------------------------------

/// **The water's counters read nothing before counting is on, and on they add up without
/// changing the picture.** The lake with reflections at the far oblique view. A core that never
/// counted reads every water counter 0. Counted: the same picture byte for byte; every pixel the
/// shade had water at either drawn there or listed for exactly one reason; every listed pixel
/// handled by the extra pass (with no life and the list sized for every pixel, none dropped);
/// every work unit a slot's or a thread's terms, a mirror ray or a hit shade; every mirror share
/// taken from a face texel, skipped to the sky or traced, and the traces that met the sky among
/// the traces; terms worked at most the texels asked for; each workgroup's busiest thread at
/// least its share. Work is seen in each pass (pixels, terms, mirrors, walk steps, extra pixels).
/// Rejects a counter added twice (once a thread and once a workgroup), a reason left out of the
/// listing tally, a unit or mirror path not tallied, and counting that changes the picture.
#[test]
fn water_counters_read_nothing_off_and_add_up_on_without_changing_the_picture() {
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let look = far_look();
    let (_, view) = far_views().swap_remove(1);
    core.set_water_own_terms(false);
    core.set_water_floors(true, true);
    let plain = frame(&rig, &mut core, &view, look, PIC);
    let off = core.work_counts(&rig.gpu).expect("work counts").water;
    let counters_off = [off.pixels, off.shaded, off.no_water, off.asks, off.terms_slot, off.terms_own, off.mirrors, off.traces, off.units, off.walk_steps, off.suns, off.x_pixels, off.x_walks, off.x_floors, off.floor_want, off.floor_room];
    assert_eq!(counters_off, [0; 16], "counting never on, yet the water counted: {off:?}");

    let (shot, n) = counted(&rig, &mut core, &view, look);
    same_water(&shot, &plain, "counted against uncounted");
    let w = n.water;
    for (name, v) in [("pixels", w.pixels), ("shaded", w.shaded), ("asks", w.asks), ("terms_slot", w.terms_slot), ("mirrors", w.mirrors), ("traces", w.traces), ("walk_steps", w.walk_steps), ("x_pixels", w.x_pixels), ("x_walks", w.x_walks)] {
        assert!(v > 0, "{name} is 0 in a counted far frame of a mirrored lake: {w:?}");
    }
    assert_eq!(w.pixels, w.shaded + listed(&n), "pixels with water = drawn + listed for each reason: {w:?}");
    assert_eq!(w.listed_life, 0, "life is off, yet pixels were listed for it: {w:?}");
    assert_eq!(listed(&n), w.x_pixels, "listed pixels = the extra pass's pixels: {w:?}");
    assert!(w.pixels <= PIC.0 * PIC.1, "{w:?}");
    assert_eq!(w.units, w.terms_slot + w.terms_own + w.traces + w.hit_slot + w.hit_own, "units = terms + traces + hit shades: {w:?}");
    assert_eq!(w.mirrors, w.same_texel + w.sky_skips + w.traces, "every mirror share taken, skipped or traced: {w:?}");
    assert!(w.trace_sky <= w.traces, "{w:?}");
    assert!(w.terms_slot + w.terms_own <= w.asks, "terms worked past the texels asked for: {w:?}");
    assert!(w.wg_max_units >= w.units && w.units_max > 0, "a workgroup's busiest thread x its size under its units: {w:?}");
    assert!(w.x_walks >= w.x_pixels, "an extra pixel walks its water at least once: {w:?}");
    rig.no_errors();
}


// --- defects ----------------------------------------------------------------------------------

/// **A still view draws the same water twice.** The whole-ring lake far and oblique across the
/// seam, its lenders asking past WATER-FAR's room (a quarter of the pixels' samples), with the
/// shade's lent floors off and on (on by default since WATER-FAR-2), drawn five times each:
/// each frame byte for byte the last.
///
/// DEFECT (WATER-FAR-TESTS, 2026-10-20): consecutive frames differ at tens of pixels (14 to 118
/// seen), by up to 23 of 255. The mesh lends floors to the first lenders that `atomicAdd` into `msFloors` (room
/// for a quarter of the pixels' samples); here the lenders want 8,800 samples, room 6,144, so
/// which pixels get an entry depends on the order the GPU ran the mesh's extra pass. With the
/// shade's floors on (`set_water_floors(_, true)`) a pixel with an entry is drawn by the shade
/// and one without is listed for the extra pass: the two differ within the parity rule, so the
/// picture changes frame to frame on a still camera (shimmer at far zoom). Evidence: with
/// `set_water_floors(true, false)` the frames are identical; with the room made one entry a
/// sample per pixel (`mesh_core.rs` extra_jobs, a diagnostic edit, reverted) they are identical
/// too; own terms on makes it worse (226 px at once with both on, 14-35 px with the shade's
/// floors alone). Fixed (WATER-FAR-FIX): the shade takes no lent floor in a frame whose room ran
/// out, and its lent floors are off by default. WATER-FAR-2: room for every listed pixel (its
/// entry its place in the mesh's list), so none runs out, and the shade's floors on again.
#[test]
fn a_still_view_draws_the_same_water_twice_when_the_floor_room_overflows() {
    let Some((rig, mut core, _)) = lake_rig(false, ShadeCap::OFF) else { return };
    let look = far_look();
    let (_, view) = far_views().swap_remove(1);
    for shade_floors in [false, true] {
        core.set_water_floors(true, shade_floors);
        let (mut last, n) = counted(&rig, &mut core, &view, look);
        assert!(4 * n.water.floor_want > n.water.floor_room, "the repro needs the lenders past WATER-FAR's room (a quarter of the samples): {:?}", n.water);
        assert!(n.water.floor_want <= n.water.floor_room, "the lenders asked past the room: {:?}", n.water);
        for i in 0..4 {
            let next = frame(&rig, &mut core, &view, look, PIC);
            let px = (0..next.depth.len()).filter(|&p| step(&next.rgba, &last.rgba, p) > 0).count();
            assert_eq!(px, 0, "shade floors {shade_floors}: frame {} of a still view differs from the one before at {px} pixels", i + 2);
            last = next;
        }
    }
    rig.no_errors();
}


/// **The water's every-pixel shade with both levers (its own terms and its lent floors, the
/// defaults since WATER-FAR-2) draws within the parity rule of neither lever.** The whole-ring
/// lake with reflections, far and oblique across the seam; floors lent to the extra pass in
/// both (exact); four frames of both levers each against one with the shade's floors and own
/// terms off.
///
/// DEFECT (WATER-FAR-TESTS, 2026-10-20): mean 0.76, p99 12, max 33 of 255 (rule: mean 0.3,
/// p99 5). Each lever alone stays near the rule here (shade floors alone: mean 0.07-0.09, p99 2,
/// max 19-32 from the overflow shimmer of the first DEFECT test; own terms alone: mean 0.20,
/// p99 5-6, max 7), and straight down neither alone changes a pixel while both together change
/// some by up to 9: the two together send pixels to the shade that each alone leaves listed
/// (a pixel with both a floor no mesh pass shaded nearby and a third or fourth texel without a
/// slot), and there the shade's single walk from the first entry (or a fault in how the lent
/// floor and the own terms meet) is far from the extra pass's per-entry walks. Minimal repro:
/// this test. WATER-FAR-FIX turned the shade's lent floors off by default. Cause (WATER-FAR-2):
/// the shade composed every sample with its first entry's walk (`rcore_water_pass.wgsl`
/// waterShade, `rcWaterCompose(w, ..)`): the pixels the two levers together keep there are the
/// ones whose entries' paths differ (side faces, where the path hangs on the entry's height;
/// shores, pillars, the hole and the cut face at the near end). Fixed: such a pixel walks each
/// entry itself, as the extra pass did (with the per-entry walks this view measured mean 0.016,
/// p99 0, max 8, 14 px).
#[test]
fn the_shade_with_lent_floors_and_own_terms_draws_within_parity_of_neither() {
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let look = far_look();
    let (_, view) = far_views().swap_remove(1);
    core.set_water_floors(true, false);
    core.set_water_own_terms(false);
    let neither = frame(&rig, &mut core, &view, look, PIC);
    core.set_water_own_terms(true);
    core.set_water_floors(true, true);
    let rows: Vec<_> = (0..4).map(|_| parity(&frame(&rig, &mut core, &view, look, PIC), &neither)).collect();
    assert!(rows.iter().all(|&(mean, p99, n)| n > 1000 && mean <= 0.3 && p99 <= 5), "both levers vs neither (mean, p99, water px) over four frames: {rows:?}");
    rig.no_errors();
}

// --- WATER-FAR-2-TESTS ---------------------------------------------------------------------------
//
// Independent checks of WATER-FAR-2: a listed pixel's floor entry is its place in the mesh's
// list (so a still view at the defaults draws the same frames, also with more lenders than
// WATER-FAR's quarter room); the defaults are every lever on (extra pass's floors, shade's
// floors, own terms) with the borrowed-floor study off; a pixel only the levers keep in the
// shade walks each entry's water (both levers within the parity rule of neither, beside side
// faces, the slicer's cut and pillars); pixels no lever can touch are byte for byte the same.
// Oracles: the levers off on the same hand-built world and view, the frame drawn again, and the
// counters' documented meanings. `floor_bytes` is checked on the CPU (`mesh_core/class_tests.rs`).

/// The lake's floor, hole and pillars (no water of [`lake`]'s), with water over the whole strip
/// to z 18 two cells deep except a shallow bay (x 6..16, z 4..14, one cell, surface at y 3):
/// the deep water's side faces stand a cell over the bay along its four edges.
fn stepped() -> Scene {
    let mut s = lake_over(0..0, 0..0);
    for z in 0..18 {
        for x in 0..W {
            let bay = (6..16).contains(&x) && (4..14).contains(&z);
            for y in if bay { 2..3 } else { 2..4 } {
                wet(&mut s, x, y, z, 255);
            }
        }
    }
    s
}

/// Water over the whole strip to z 18 with its surface at y 4 everywhere; under x 0..20 no floor
/// at all (nothing under the water but the void, so no floor there for the mesh to lend) and
/// the columns a cell or two deep by cell (y 3..4 or 2..4, checkered), so a pixel across two
/// cells there has entries whose walks differ; under x 20..40 the lake's floor and two pillars.
fn void_slab() -> Scene {
    let mut s = Scene::empty();
    for z in 0..D {
        for x in 20..W {
            s.solid(x, 0, z, DARK);
            s.solid(x, 1, z, if (x + z) % 2 == 0 { DARK } else { PALE });
        }
    }
    for z in 0..18 {
        for x in 0..W {
            let low = if x < 20 && (x + z) % 2 == 1 { 3 } else { 2 };
            for y in low..4 {
                wet(&mut s, x, y, z, 255);
            }
        }
    }
    for (x, z) in [(30, 12), (24, 5)] {
        for y in 2..7 {
            s.solid(x, y, z, PALE);
        }
    }
    s
}

/// `s` with the lake's hole floored again (the slicer's cut over the hole is the air-beneath
/// test below).
fn hole_filled(mut s: Scene) -> Scene {
    for z in 6..9 {
        for x in 24..27 {
            s.solid(x, 0, z, DARK);
            s.solid(x, 1, z, if (x + z) % 2 == 0 { DARK } else { PALE });
        }
    }
    s
}

/// Neither lever in the every-pixel shade (the extra pass's floors on: exact).
fn neither_lever(core: &mut RenderCore) {
    core.set_water_floors(true, false);
    core.set_water_own_terms(false);
}

/// Both levers in the every-pixel shade: its lent floors and its own terms.
fn both_levers(core: &mut RenderCore) {
    core.set_water_floors(true, true);
    core.set_water_own_terms(true);
}

/// **A still view at the defaults draws the same water frame after frame, with the lenders
/// asking past WATER-FAR's room (a quarter of the pixels' samples).** A core whose water
/// switches were never set, the whole-ring lake with reflections, far straight down and far
/// oblique across the seam: the lenders ask more than a quarter of the room and no more than
/// all of it, and three more frames each equal the first, colour and water depth, byte for byte.
/// Rejects a floor entry handed out in the mesh threads' order where the room runs short (which
/// pixels the shade draws then changes frame to frame: WATER-FAR-TESTS' shimmer), and a
/// default whose shade takes floors only some frames.
#[test]
fn a_still_view_at_the_defaults_draws_the_same_frames_with_lenders_past_the_old_room() {
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let look = far_look();
    for (what, view) in far_views().into_iter().take(2) {
        let (first, n) = counted(&rig, &mut core, &view, look);
        let w = &n.water;
        assert!(4 * w.floor_want > w.floor_room && w.floor_want <= w.floor_room, "{what}: the lenders should ask past a quarter of the room and within it: {w:?}");
        assert!(water_px(&first).len() > 1000, "{what}: water at only {} pixels", water_px(&first).len());
        for i in 0..3 {
            let next = frame(&rig, &mut core, &view, look, PIC);
            same_water(&next, &first, &format!("{what}: frame {} against the first", i + 2));
        }
    }
    rig.no_errors();
}

/// **The water's switches default to every lever on (the extra pass's lent floors, the shade's
/// lent floors, the shade's own terms) and the borrowed-floor study off.** The whole-ring lake
/// far and oblique across the seam: a core whose switches were never set draws, byte for byte
/// and counter for counter, what one with exactly those switches set draws; turning each lever
/// off shows it was on (the shade's floors off lists more pixels for their floors; own terms off
/// lists pixels for their terms, none listed so at the defaults; the extra pass's floors off
/// shades more floors there). Rejects a default with any lever off or the study on (the study
/// on is checked to change the picture in the cap-borrowed test above). No tuned number.
#[test]
fn the_water_switches_default_to_every_lever_on_and_the_borrowed_study_off() {
    let Some((rig, mut core, _)) = lake_rig(false, ShadeCap::OFF) else { return };
    let look = far_look();
    let (_, view) = far_views().swap_remove(1);
    let (default, d) = counted(&rig, &mut core, &view, look);
    both_levers(&mut core);
    core.set_water_borrowed_floors(false);
    let (set, s) = counted(&rig, &mut core, &view, look);
    same_water(&set, &default, "the defaults against every lever set on and the study set off");
    let lists = |n: &WorkCounts| (n.water.listed_keys, n.water.listed_floor, n.water.listed_terms, n.water.x_floors, n.water.floor_want);
    assert_eq!(lists(&s), lists(&d), "the defaults' counters against the switches set");
    core.set_water_floors(true, false);
    let (_, no_shade) = counted(&rig, &mut core, &view, look);
    assert!(no_shade.water.listed_floor > d.water.listed_floor, "the shade's floors off listed no more pixels for their floors ({} vs {}): off by default?", no_shade.water.listed_floor, d.water.listed_floor);
    both_levers(&mut core);
    core.set_water_own_terms(false);
    let (_, no_own) = counted(&rig, &mut core, &view, look);
    assert_eq!(d.water.listed_terms, 0, "the defaults listed pixels for their terms: own terms off by default? {:?}", d.water);
    assert!(no_own.water.listed_terms > 0, "own terms off listed no pixel for its terms: the check is idle");
    core.set_water_own_terms(true);
    core.set_water_floors(false, true);
    let (_, no_extra) = counted(&rig, &mut core, &view, look);
    assert!(no_extra.water.x_floors > d.water.x_floors, "the extra pass's floors off shaded no more floors there ({} vs {}): off by default?", no_extra.water.x_floors, d.water.x_floors);
    rig.no_errors();
}

/// **Both levers together draw within the parity rule of neither, by the deep water's side
/// faces, the slicer's cut face and pillars.** With reflections: the stepped lake far and
/// oblique over its bay (side faces a cell tall), low in perspective over the bay's corner and a
/// pillar, and the whole-ring lake, its hole floored, far and oblique cut at level 2 (the
/// slicer's cut through the water and the pillars, the near end's cut face at the void; the cut
/// over the hole is the air-beneath test below). Rule: mean at most 0.3 of 255
/// and p99 at most 4 over the water's pixels (the file's parity rule for the mean, the brief's
/// tighter p99; the levers move pixels from the extra pass to the shade, which walks each entry
/// as the extra pass does but takes the shade's own mirrors and its sums' order, so not exact).
/// Not idle: the levers take at least one water pixel in a hundred out of the list in each
/// view. Rejects a lever pixel composed with its first entry's walk for every sample (D2: mean
/// 0.92, p99 13 on the far lake before WATER-FAR-2), an entry walked from the wrong sample's
/// ray or to the wrong end, and a lever pixel whose entry walk met no water drawn by the shade.
#[test]
fn both_levers_draw_within_parity_of_neither_by_side_faces_cut_faces_and_pillars() {
    let cut = CoreView { slice: Some(2), ..CoreCamera::orthographic([0.5, 3.0, 9.0], 160.0, 40.0, 34.0).view(PIC) };
    let scenes: [(Scene, Vec<(&str, CoreView)>); 2] = [
        (stepped(), vec![
            ("stepped, far oblique over the bay", CoreCamera::orthographic([11.0, 3.0, 9.0], 160.0, 40.0, 30.0).view(PIC)),
            ("stepped, low over the bay's corner", CoreCamera::perspective([16.0, 3.0, 13.0], 220.0, 25.0, 45.0, 22.0).view(PIC)),
        ]),
        (hole_filled(lake()), vec![("lake (hole filled) cut at level 2, far oblique", cut)]),
    ];
    let look = far_look();
    let mut rows = Vec::new();
    for (scene, views) in scenes {
        let Some((rig, mut core, _)) = scene_rig(scene, true, ShadeCap::OFF) else { return };
        for (what, view) in views {
            neither_lever(&mut core);
            let (neither, n0) = counted(&rig, &mut core, &view, look);
            both_levers(&mut core);
            let (both, n1) = counted(&rig, &mut core, &view, look);
            let (mean, p99, n) = parity(&both, &neither);
            let moved = listed(&n0).saturating_sub(listed(&n1));
            eprintln!("{what}: mean {mean:.3}, p99 {p99}, water px {n}, listed {} -> {}, floor_want {}", listed(&n0), listed(&n1), n1.water.floor_want);
            assert!(n > 500, "{what}: water at only {n} pixels");
            assert!(100 * moved as usize >= n, "{what}: the levers took only {moved} of {n} water pixels out of the list: idle");
            assert_eq!(n1.water.pixels, n1.water.shaded + listed(&n1), "{what}: both levers, the counters do not add up: {:?}", n1.water);
            assert_eq!(listed(&n1), n1.water.x_pixels, "{what}: listed pixels = the extra pass's: {:?}", n1.water);
            rows.push((what, mean, p99));
        }
        rig.no_errors();
    }
    let bad: Vec<_> = rows.iter().filter(|(_, mean, p99)| *mean > 0.3 || *p99 > 4).collect();
    assert!(bad.is_empty(), "both levers vs neither outside the rule (mean <= 0.3, p99 <= 4): {bad:?} (all: {rows:?})");
}

/// **The shade's lent floors leave every pixel with nothing to lend byte for byte the same.**
/// The void slab (no floor under half of it, so a pixel there whose whole 3 x 3 neighbourhood
/// sees the void behind its water has no floor the mesh could lend, and its two depths of
/// column make a pixel across two cells walk differently per entry) far straight down, own
/// terms off and on (the same in both arms): the shade's floors on against off.
/// Every such pixel is byte-identical and keeps its water depth; the lever is not idle (it
/// lists fewer pixels for their floors on the floored half). Rejects per-entry walks keyed to
/// the switch rather than to the pixel (every pixel across two cells walking each entry once
/// the lever is on), and a lent floor read for a pixel with the void behind it.
#[test]
fn the_shade_floors_leave_pixels_with_nothing_to_lend_byte_identical() {
    let Some((rig, mut core, _)) = scene_rig(void_slab(), false, ShadeCap::OFF) else { return };
    let look = far_look();
    let (w, h) = (PIC.0 as usize, PIC.1 as usize);
    // Straight down: every sample of a pixel over the void sees the void (oblique, a sample may
    // see the floored half through the water while the pixel's centre sees the void).
    let views = [("far, straight down", CoreCamera::orthographic([20.0, 3.0, 9.0], 0.0, 90.0, 40.0).view(PIC))];
    let mut fewer = false;
    for (what, view) in &views {
        for own in [false, true] {
            core.set_water_own_terms(own);
            core.set_water_floors(true, false);
            let (off, n_off) = counted(&rig, &mut core, view, look);
            core.set_water_floors(true, true);
            let (on, n_on) = counted(&rig, &mut core, view, look);
            fewer |= n_on.water.listed_floor < n_off.water.listed_floor;
            let void = |a: &Wet, p: usize| face(a.surface[p]) == 7;
            let lone: Vec<usize> = (0..w * h)
                .filter(|&p| {
                    let (x, y) = (p % w, p / w);
                    x > 0 && y > 0 && x + 1 < w && y + 1 < h && off.depth[p] < NONE && on.depth[p] < NONE
                        && (0..9).all(|k| { let q = (y + k / 3 - 1) * w + x + k % 3 - 1; void(&off, q) && void(&on, q) })
                })
                .collect();
            let differ: Vec<usize> = lone.iter().copied().filter(|&p| step(&on.rgba, &off.rgba, p) > 0 || on.depth[p].to_bits() != off.depth[p].to_bits()).collect();
            eprintln!("{what}, own terms {own}: {} void pixels, {} differ; listed floor {} -> {}", lone.len(), differ.len(), n_off.water.listed_floor, n_on.water.listed_floor);
            assert!(lone.len() > 300, "{what}, own terms {own}: only {} water pixels with the void behind", lone.len());
            assert!(differ.is_empty(), "{what}, own terms {own}: the shade's floors changed {} of {} pixels with nothing to lend (first {:?}, by {})", differ.len(), lone.len(), differ.first(), differ.first().map_or(0, |&p| step(&on.rgba, &off.rgba, p)));
        }
    }
    assert!(fewer, "the shade's floors listed no fewer pixels for their floors in any view: the lever is idle");
    rig.no_errors();
}

/// **The shade's levers draw within the parity rule of neither over water with air or the void
/// beneath it.** Two cases, no reflections: a pond (the lake's water over x 20..32, z 3..12
/// only, round the hole at x 24..27, z 6..9) far and oblique, cut at level 2 (the water one cell
/// deep, its cut surface at y 3 over the hole's empty cells), both levers; and the void slab
/// (water over the void under x 0..20, a cell or two deep by cell, so its shallow cells hang
/// over air) far and oblique, own terms alone and both levers. Rule as above (mean <= 0.3,
/// p99 <= 4 of 255 over the water's pixels).
///
/// Was a DEFECT (WATER-FAR-2-TESTS, 2026-10-20: void slab own terms mean 17.3, p99 171; pond
/// cut over the hole, both levers, mean 3.2, p99 98). WATER-FAR-3 found two causes: the
/// water's terms (`rcWaterTerms`) lost fields where they returned early from a non-lit entry's
/// branch (a falling entry's light ratio read 0 in a set of pixels that changed frame to frame
/// with the extra pass's list order, so neither arm drew a still view twice alike: void slab,
/// neither lever, frame against frame mean 3.4, p99 79), and a lever pixel's other entries took
/// a slot's lit terms or the first walk's mode where their own walk fell or was cut.
#[test]
fn the_shade_levers_draw_within_parity_of_neither_over_water_with_air_beneath() {
    let look = far_look();
    let cut = CoreView { slice: Some(2), ..CoreCamera::orthographic([0.5, 3.0, 9.0], 160.0, 40.0, 34.0).view(PIC) };
    let oblique = CoreCamera::orthographic([12.0, 3.0, 9.0], 160.0, 40.0, 30.0).view(PIC);
    let cases = [
        ("pond cut at 2 over the hole, both levers", lake_over(20..32, 3..12), cut, true),
        ("void slab oblique, own terms alone", void_slab(), oblique, false),
        ("void slab oblique, both levers", void_slab(), oblique, true),
    ];
    let mut rows = Vec::new();
    for (what, scene, view, floors) in cases {
        let Some((rig, mut core, _)) = scene_rig(scene, false, ShadeCap::OFF) else { return };
        neither_lever(&mut core);
        let neither = frame(&rig, &mut core, &view, look, PIC);
        core.set_water_floors(true, floors);
        core.set_water_own_terms(true);
        let lever = frame(&rig, &mut core, &view, look, PIC);
        let (mean, p99, n) = parity(&lever, &neither);
        let worst = (0..lever.depth.len()).map(|p| step(&lever.rgba, &neither.rgba, p)).max().unwrap_or(0);
        assert!(n > 300, "{what}: water at only {n} pixels");
        rows.push((what, mean, p99, worst, n));
        rig.no_errors();
    }
    eprintln!("lever vs neither (mean, p99, worst, water px): {rows:?}");
    let bad: Vec<_> = rows.iter().filter(|r| r.1 > 0.3 || r.2 > 4).collect();
    assert!(bad.is_empty(), "outside the rule: {bad:?}");
}

/// **Past the floor room no pixel lends, so a still view draws the same frame twice and the
/// picture is the one with no floors lent; the ask is counted whether or not it fits.**
/// (WATER-FAR-3: a device whose storage binding is smaller than `floor_bytes` wants; here
/// the room is capped at half the samples the lake's lenders ask for.) The whole-ring lake
/// with reflections, far and oblique across the seam, at the defaults. Rejects entries handed
/// out up to the room in the list's order (which pixels lend then follows the threads' order:
/// frames differ, and the shade's lent floors are within parity, not exact, of none), an ask
/// counted only where it fit (the counter would never pass the room), and a cap that left the
/// room where it was.
#[test]
fn past_the_floor_room_no_pixel_lends_and_a_still_view_draws_the_same_frames() {
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let look = far_look();
    let (_, view) = far_views().swap_remove(1);
    let (_, full) = counted(&rig, &mut core, &view, look);
    let want = full.water.floor_want;
    assert!(want >= 64 && want <= full.water.floor_room, "the lenders should fit the device's room: {:?}", full.water);
    core.set_water_floor_room_cap(16 * u64::from(want / 2));
    let (first, n) = counted(&rig, &mut core, &view, look);
    assert!(n.water.floor_room < full.water.floor_room, "the cap left the room as it was: {:?}", n.water);
    assert_eq!(n.water.floor_want, want, "the ask past the room should be counted as before: {:?}", n.water);
    assert!(n.water.floor_want > n.water.floor_room, "the counters should show the ask past the room: {:?}", n.water);
    for i in 0..2 {
        let next = frame(&rig, &mut core, &view, look, PIC);
        same_water(&next, &first, &format!("past the room: frame {} against the first", i + 2));
    }
    core.set_water_floors(false, false);
    let none = frame(&rig, &mut core, &view, look, PIC);
    same_water(&first, &none, "past the room against no floors lent");
    rig.no_errors();
}

// --- WATER-FAR-3-TESTS ---------------------------------------------------------------------------
//
// Independent checks of WATER-FAR-3: the water's terms come back whole for every walk mode (a
// falling entry, the slicer's cut face, a smooth stream), so a still view of falling water draws
// the same frame after frame in both lever arms and on both primaries; a lever pixel mixing a lit
// entry with a falling one stays within the parity rule of neither lever; past the floor room no
// pixel lends (a whole-frame decision, never a per-pixel one), the ask counted room or not; and
// every device takes the adapter's buffer sizes. Oracles: the same frame drawn again, the levers
// off on the same hand-built world and view, the counters' documented meanings, and the
// adapter's own limits. No recorded picture, no GPU-specific number.

/// A shelf of rock (y 2..6) along the strip's near half (z 0..8) holding a full pool on its top
/// (y 6); off its far edge (z 8) a sheet of falling water (x 4..36, y 3..7, each cell 96 of 255
/// over the open cell under it, so y 4..7 fall) into a full pool below (y 2, z 8..16). From
/// behind the sheet (looking toward -z) the shelf pool's lit top meets the sheet's face at the lip.
fn ledge_falls() -> Scene {
    let mut s = ground(DARK);
    for z in 0..8 {
        for x in 0..W {
            for y in 2..6 {
                s.solid(x, y, z, if (x + y) % 2 == 0 { DARK } else { PALE });
            }
            wet(&mut s, x, 6, z, 255);
        }
    }
    for x in 4..36 {
        for y in 3..7 {
            wet(&mut s, x, y, 8, 96);
        }
    }
    for z in 8..16 {
        for x in 0..W {
            wet(&mut s, x, 2, z, 255);
        }
    }
    s
}

/// A roof of rock (y 9, x 6..34, z 6..14) with water clinging under it (y 8, 128 of 255, over
/// open air: falling, out of the sky), a thin sheet hanging from it (x 10..30, z 10, y 3..8, 64
/// of 255) and a full pool on the ground under it all (y 2, z 4..16).
fn overhang_drip() -> Scene {
    let mut s = ground(PALE);
    for z in 6..14 {
        for x in 6..34 {
            s.solid(x, 9, z, PALE);
            wet(&mut s, x, 8, z, 128);
        }
    }
    for x in 10..30 {
        for y in 3..8 {
            wet(&mut s, x, y, 10, 64);
        }
    }
    for z in 4..16 {
        for x in 0..W {
            wet(&mut s, x, 2, z, 255);
        }
    }
    s
}

/// Far oblique from behind the ledge's falls (a cell 1.8 px).
fn ledge_view() -> CoreView {
    CoreCamera::orthographic([20.0, 4.0, 9.0], 200.0, 35.0, 36.0).view(PIC)
}

/// The still-view cases: (name, scene, view, stream look, whether falling water is in it).
fn still_cases() -> Vec<(&'static str, Scene, CoreView, StreamLook, bool)> {
    let cut = CoreView { slice: Some(2), ..CoreCamera::orthographic([0.5, 3.0, 9.0], 160.0, 40.0, 34.0).view(PIC) };
    vec![
        ("falls off a ledge (sheet look)", ledge_falls(), ledge_view(), StreamLook::Sheet, true),
        ("pond cut at 2 over the hole", lake_over(20..32, 3..12), cut, StreamLook::Sheet, false),
        ("water under an overhang", overhang_drip(), CoreCamera::orthographic([20.0, 5.0, 10.0], 195.0, 20.0, 36.0).view(PIC), StreamLook::Sheet, true),
        ("smooth stream off a ledge", ledge_falls(), ledge_view(), StreamLook::Smooth, true),
        ("water over the void (void slab)", void_slab(), CoreCamera::orthographic([12.0, 3.0, 9.0], 160.0, 40.0, 30.0).view(PIC), StreamLook::Sheet, true),
    ]
}

/// **A still view of falling water, the slicer's cut face over a hole, water under an overhang,
/// a smooth stream and water over the void draws the same frame after frame, with neither lever
/// and with both, on the mesh primary and the ray primary, reflections off and on.** Each case's
/// first frame against three more, colour and water depth byte for byte. Not idle: water at 300+ pixels, and where falling water is
/// claimed the flat stream rule draws the view differently (it changes falling water only).
/// Rejects terms that come back with fields lost for some walk modes in a set of pixels that
/// changes frame to frame (main before WATER-FAR-3: void slab, neither lever, frame vs frame
/// mean 3.4, p99 79), and any lever path whose picture follows the GPU's thread order.
/// Note (WATER-FAR-3-TESTS, 2026-10-20): on the RTX 5080 here, `rcore_water.wgsl` put back to
/// a4f2c3c2 (reflections off and on), and both water shaders put back (reflections off), still
/// drew every case byte-stable frame to frame; the
/// shimmer the commit reports did not reproduce at 96 x 64, so this guards the property and
/// the lever-parity tests are what reject the early return.
#[test]
fn still_views_of_falling_and_cut_water_draw_the_same_frames_in_both_lever_arms_and_primaries() {
    let mut bad = Vec::new();
    for (reflections, (what, scene, view, stream, falls)) in [false, true].into_iter().flat_map(|r| still_cases().into_iter().map(move |c| (r, c))) {
        let Some((rig, mut core, _)) = scene_rig(scene, reflections, ShadeCap::OFF) else { return };
        for primary in [MESH_4X, Primary::Ray] {
            let look = CoreLook { primary, stream, ..wlook(true) };
            for (arm, levers) in [("neither lever", false), ("both levers", true)] {
                if levers { both_levers(&mut core) } else { neither_lever(&mut core) }
                let at = format!("{what}, reflections {reflections}, {primary:?}, {arm}");
                let first = frame(&rig, &mut core, &view, look, PIC);
                assert!(water_px(&first).len() > 300, "{at}: water at only {} pixels", water_px(&first).len());
                if falls {
                    let flat = frame(&rig, &mut core, &view, CoreLook { stream: StreamLook::Flat, ..look }, PIC);
                    assert!(flat.rgba != first.rgba, "{at}: the flat stream rule draws the same: no falling water in view");
                }
                for i in 0..3 {
                    let next = frame(&rig, &mut core, &view, look, PIC);
                    let px = (0..next.depth.len()).filter(|&p| step(&next.rgba, &first.rgba, p) > 0).count();
                    let dp = (0..next.depth.len()).filter(|&p| next.depth[p].to_bits() != first.depth[p].to_bits()).count();
                    if px + dp > 0 {
                        bad.push(format!("{at}: frame {} differs from the first at {px} px (depth at {dp})", i + 2));
                    }
                }
            }
        }
        rig.no_errors();
    }
    assert!(bad.is_empty(), "still views that change frame to frame: {bad:#?}");
}

/// **A lever pixel whose entries mix the shelf pool's lit top and the falls' face draws within
/// the parity rule of neither lever** (mean at most 0.3, p99 at most 4 of 255 over the water's
/// pixels, the file's rule), with reflections (a lit entry's mirror) under the sheet and smooth
/// looks, on the mesh primary at 4 samples, far and oblique over the lip. Not idle: the levers
/// take at least one water pixel in a hundred out of the extra pass's list, and the counters add
/// up. Rejects a lever pixel's other entries taking the first entry's walk mode or a slot's lit
/// terms where their own walk falls (the falls' face drawn lit, or the lit top drawn as falls).
#[test]
fn a_lever_pixel_mixing_a_lit_top_and_falling_water_draws_within_parity_of_neither() {
    let Some((rig, mut core, _)) = scene_rig(ledge_falls(), true, ShadeCap::OFF) else { return };
    let view = ledge_view();
    let mut rows = Vec::new();
    for stream in [StreamLook::Sheet, StreamLook::Smooth] {
        let look = CoreLook { stream, ..far_look() };
        neither_lever(&mut core);
        let (neither, n0) = counted(&rig, &mut core, &view, look);
        both_levers(&mut core);
        let (both, n1) = counted(&rig, &mut core, &view, look);
        let (mean, p99, n) = parity(&both, &neither);
        let worst = (0..both.depth.len()).map(|p| step(&both.rgba, &neither.rgba, p)).max().unwrap_or(0);
        let moved = listed(&n0).saturating_sub(listed(&n1));
        eprintln!("{stream:?}: mean {mean:.3}, p99 {p99}, worst {worst}, water px {n}, listed {} -> {}", listed(&n0), listed(&n1));
        assert!(n > 500, "{stream:?}: water at only {n} pixels");
        assert!(100 * moved as usize >= n, "{stream:?}: the levers took only {moved} of {n} water pixels out of the list: idle");
        assert_eq!(n1.water.pixels, n1.water.shaded + listed(&n1), "{stream:?}: the counters do not add up: {:?}", n1.water);
        rows.push((stream, mean, p99, worst));
    }
    rig.no_errors();
    let bad: Vec<_> = rows.iter().filter(|r| r.1 > 0.3 || r.2 > 4).collect();
    assert!(bad.is_empty(), "both levers vs neither outside the rule: {bad:?} (all: {rows:?})");
}

/// **The floor room's edge is a whole-frame decision and the ask is the ask.** The whole-ring lake
/// with reflections, far and oblique across the seam, at the defaults. With the room capped at
/// exactly the samples the lenders ask for (16 B a sample past the 16 B head: the cap means the
/// device's binding), the room reads the ask, the ask reads as with the device's room, and the
/// picture and the extra pass's floor shades are either those with every floor lent or those
/// with none, the same next frame.
/// One sample short: the ask still reads the same and past the room, the extra pass shades as
/// many floors as with no floors lent (nothing lent to it) and draws the no-floors picture, the
/// same next frame. Rejects a per-pixel room check (some pixels lend: neither picture, and the
/// extra pass shades fewer floors), an ask counted only where it fits (it would read 0), and a
/// cap that does not map bytes to samples.
#[test]
fn at_the_floor_room_edge_lending_is_all_or_none_and_the_ask_is_counted_room_or_not() {
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let look = far_look();
    let (_, view) = far_views().swap_remove(1);
    let (lent, full) = counted(&rig, &mut core, &view, look);
    let want = full.water.floor_want;
    assert!(want >= 64 && want <= full.water.floor_room, "the lenders should fit the device's room: {:?}", full.water);
    core.set_water_floors(false, false);
    let (none, off) = counted(&rig, &mut core, &view, look);
    both_levers(&mut core);
    assert!(lent.rgba != none.rgba, "lending changes nothing here: the all-or-none check is idle");

    core.set_water_floor_room_cap(16 + 16 * u64::from(want));
    let (edge, e) = counted(&rig, &mut core, &view, look);
    assert_eq!(e.water.floor_room, want, "a cap of the head and `want` samples should leave room for `want`: {:?}", e.water);
    assert_eq!(e.water.floor_want, want, "the ask at the room's edge: {:?}", e.water);
    let all = edge.rgba == lent.rgba && edge.depth == lent.depth;
    let nothing = edge.rgba == none.rgba && edge.depth == none.depth;
    eprintln!("room = ask ({want}): drew {}; extra floors {} (lent {}, none {})", if all { "every floor lent" } else if nothing { "no floor lent" } else { "neither" }, e.water.x_floors, full.water.x_floors, off.water.x_floors);
    assert!(all || nothing, "room = ask: the picture is neither every floor lent nor none (some pixels lent)");
    // The extra pass's lent floors draw exactly what it shades, so a partial lend can leave the
    // picture at the all-lent one; its floor shades cannot hide it.
    assert!(e.water.x_floors == full.water.x_floors || e.water.x_floors == off.water.x_floors, "room = ask: the extra pass shaded {} floors, neither every floor lent ({}) nor none ({}): some pixels lent", e.water.x_floors, full.water.x_floors, off.water.x_floors);
    same_water(&frame(&rig, &mut core, &view, look, PIC), &edge, "room = ask: the next frame");

    core.set_water_floor_room_cap(16 * u64::from(want));
    let (short, s) = counted(&rig, &mut core, &view, look);
    assert_eq!(s.water.floor_room, want - 1, "a sample short: {:?}", s.water);
    assert_eq!(s.water.floor_want, want, "the ask a sample past the room should read as before: {:?}", s.water);
    assert_eq!(s.water.x_floors, off.water.x_floors, "a sample past the room the extra pass shaded fewer floors than with none lent: something was lent");
    same_water(&short, &none, "a sample past the room against no floors lent");
    same_water(&frame(&rig, &mut core, &view, look, PIC), &short, "a sample past the room: the next frame");
    core.set_water_floor_room_cap(0);
    rig.no_errors();
}

/// **Every device takes the adapter's buffer sizes, so a 4K picture on 4 samples gets its floor
/// room where the adapter has it.** The room is 16 B a sample of every pixel past a 16 B head
/// (WATER-FAR-2's documented size): 16 + 16 x 4 x 3840 x 2160 bytes. The app's device
/// (`Gpu::open`) and, with `rtx`, the trial's: the device's storage binding and buffer limits
/// equal the adapter's; where the adapter holds the room the device does, otherwise the device
/// has all the adapter has (the documented fallback: the room clamped, past it no pixel lends).
/// Rejects the app's device on wgpu's portable defaults (128 MiB binding, 256 MiB buffer). No
/// GPU-specific number.
#[test]
fn every_device_takes_the_adapters_buffer_sizes_and_holds_a_4k_floor_room_where_it_can() {
    let room = 16 + 16 * 4 * 3840u64 * 2160;
    let check = |what: &str, gpu: &Gpu| {
        let (a, d) = (gpu.adapter.limits(), gpu.device.limits());
        assert_eq!(d.max_storage_buffer_binding_size, a.max_storage_buffer_binding_size, "{what}: the storage binding limit is not the adapter's");
        assert_eq!(d.max_buffer_size, a.max_buffer_size, "{what}: the buffer size limit is not the adapter's");
        let device = u64::from(d.max_storage_buffer_binding_size).min(d.max_buffer_size);
        let adapter = u64::from(a.max_storage_buffer_binding_size).min(a.max_buffer_size);
        eprintln!("{what}: adapter {adapter} B, device {device} B, 4K room {room} B");
        if adapter >= room {
            assert!(device >= room, "{what}: the adapter holds a 4K floor room ({room} B) but the device only {device} B");
        } else {
            assert_eq!(device, adapter, "{what}: the adapter cannot hold a 4K room; the device should have all it has");
        }
    };
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => return eprintln!("skipped: no GPU device ({e})"),
    };
    check("the app's device", &gpu);
    #[cfg(feature = "rtx")]
    match Gpu::open_ray_query_trial() {
        Ok(trial) => check("the trial's device", &trial),
        Err(e) => eprintln!("the trial's device: not opened ({e})"),
    }
}


#[test]
fn screen_water_keeps_small_buffers_and_switching_to_traced_grows_before_drawing() {
    use crate::wgpu_backend::render_core::screen_water::{ScreenWater, WeatherInputs, WeatherWater};
    let Some((rig, mut core, _)) = lake_rig(true, ShadeCap::OFF) else { return };
    let (_, view) = far_views().swap_remove(1);
    let traced = far_look();
    let screen = CoreLook { water_screen: Some(ScreenWater::lake()), ..traced };
    let px = u64::from(PIC.0) * u64::from(PIC.1);
    let mesh_bytes = |core: &RenderCore| {
        let m = core.meshes().unwrap().water_inputs().unwrap();
        (m.floors.size(), m.floor_at.size())
    };
    frame(&rig, &mut core, &view, screen, PIC);
    assert_eq!(mesh_bytes(&core), (32, 4));
    assert_eq!(core.water_layer.extra_list_bytes(), Some(20));
    let weather = CoreLook {
        water_weather: Some(WeatherWater {
            inputs: WeatherInputs {
                wind_calm: 0.0, wind_lake: 1.0, wind_lively: 2.0, wind_gain: 1.0,
                wind_ease_s: 1.0, rain_ease_s: 1.0, rain_roughness: 0.0, ring_gain: 1.0,
            },
            presets: [ScreenWater::calm(), ScreenWater::lake(), ScreenWater::lively()],
        }),
        ..traced
    };
    frame(&rig, &mut core, &view, weather, PIC);
    assert_eq!(mesh_bytes(&core), (32, 4));
    assert_eq!(core.water_layer.extra_list_bytes(), Some(20));
    let (first, counts) = counted(&rig, &mut core, &view, traced);
    assert_eq!(mesh_bytes(&core), (16 + 16 * 4 * px, 4 * px));
    assert_eq!(core.water_layer.extra_list_bytes(), Some(16 + 4 * px));
    assert!(counts.water.floor_want > 0);
    assert!(counts.water.floor_want <= counts.water.floor_room);
    let mut fresh = rig.core();
    fresh.set_shade_cap(ShadeCap::OFF);
    let reference = frame(&rig, &mut fresh, &view, traced, PIC);
    same_water(&first, &reference, "first traced frame after screen water");
    frame(&rig, &mut core, &view, screen, PIC);
    assert_eq!(mesh_bytes(&core), (32, 4));
    assert_eq!(core.water_layer.extra_list_bytes(), Some(20));
    // Ray primaries have no mesh attachment epoch: the look itself must invalidate the list.
    for water_screen in [None, Some(ScreenWater::lake()), None] {
        frame(&rig, &mut core, &view, CoreLook { primary: Primary::Ray, water_screen, ..traced }, PIC);
        assert_eq!(core.water_layer.extra_list_bytes(), Some(if water_screen.is_none() { 16 + 4 * px } else { 20 }));
    }
    frame(&rig, &mut core, &view, CoreLook { water: false, ..traced }, PIC);
    assert_eq!(mesh_bytes(&core), (32, 4));
    assert_eq!(core.water_layer.extra_list_bytes(), None);
    rig.no_errors();
}

// TERRAIN-GROUPS-TESTS: lent floors with the saved sample groups against the regrouping reference.
#[path = "terrain_groups_water.rs"]
mod terrain_groups_water;
