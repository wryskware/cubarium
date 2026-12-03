//! SUNMAP-STALE: the cached plant map's replacement projection under plants that keep growing.
//!
//! Requirement: when the sun has moved, the replacement projection lands even while casters in
//! view change every frame, and once the changes stop it settles to exactly what a map built
//! cold for the same sun holds. The growth is stood in for by queuing every caster page as an
//! edit each frame (the path a growth fade takes), which re-dirties more tiles per frame than
//! the rolling budget of 8 repays.
//!
//! The bound on the landing is worked by hand: indexing takes one frame (well under 512 pages),
//! and while it owes tiles the replacement is given at least half the 8-tile budget, so it
//! paints all 256 tiles of the map at least once within 256 / 4 = 64 frames; four frames slack.
use super::*;
use crate::wgpu_backend::render_core::TerrainChange;
use crate::wgpu_backend::render_core::skycut::CellBox;

const BOUND: u32 = 1 + 256 / 4 + 4;

struct Run {
    /// The frame after the turn whose update swapped the replacement in, if any.
    swapped_at: Option<u32>,
    /// Plant depths once the edits stop and the work settles, and the shown projection's x slope.
    settled: Vec<u8>,
    slope: f32,
    /// Plant depths of a map built cold under the same sun and casters.
    cold: Vec<u8>,
}

fn grow_through_a_turn(swap_painted: bool, frames: u32) -> Option<Run> {
    use crate::wgpu_backend::life_feed::{KeyLayout, LifeFeed, LifeWind, ShapeCell, ShapeLib};
    let motion = crate::plants::PlantMotion { feed_life: true, ..Default::default() };
    let mut rig = rig_with_params(VoxelParams { wrap_z: false, plants: Some(motion), ..params() })?;
    let dims = (W, H, D);
    let raw = Scene::empty().floor();
    rig.load(&raw);
    let sun = [0.6, 0.8, 0.];
    set_sun(&mut rig, sun);
    let view = CoreCamera::orthographic([W as f32 / 2., G, D as f32 / 2.], 0.0, PITCH_MAX, W as f32).view(PIC);
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let woody: Vec<_> = (0..8).map(|y| ShapeCell { offset: [0, y, 0], tag: 0, material: 1, rank: 0 }).collect();
    let shape = lib.push(&woody, 7, None).unwrap();
    let mut feed = LifeFeed::new(&rig.gpu, dims, false, &lib).unwrap();
    // A trunk in every 8-voxel brick column of the floor, so the edits reach tiles everywhere.
    let mut trunks = Vec::new();
    for (i, (x, z)) in (0..W / 8).flat_map(|bx| (0..D / 8).map(move |bz| (bx * 8 + 3, bz * 8 + 3))).enumerate() {
        trunks.push(super::super::life_feed::instance(i as u32, shape, (x, 2, z)));
    }
    feed.upsert(&trunks);
    let mut core = rig.core();
    let settle = CoreLook {
        sun: crate::wgpu_backend::render_core::SunPath::Cached { include_ground: false, filtered: false },
        shadow_tiles_per_frame: 255,
        shadow_swap_painted: swap_painted,
        ..CoreLook::four_samples()
    };
    let rolling = CoreLook { shadow_tiles_per_frame: 8, ..settle };
    let wind = LifeWind { breeze: Default::default(), seconds: 0., rain: [0.; 3] };
    let publish = |rig: &Rig, core: &mut RenderCore, feed: &mut LifeFeed| {
        let mut e = rig.gpu.encoder("publish swap fixture");
        feed.record_expand(&rig.gpu, &mut e, None).unwrap();
        let draw = feed.record_draw(&rig.gpu, &mut e, 0., &wind, &[1.; 20]).unwrap();
        rig.gpu.queue.submit([e.finish()]);
        core.set_life_draw(Some(draw));
        core.sync_shadow_feed(feed, settle);
    };
    publish(&rig, &mut core, &mut feed);
    for _ in 0..8 {
        shoot(&rig, &mut core, &raw, &view, settle);
        if !core.shadow_work_pending() {
            break;
        }
    }
    assert!(!core.shadow_work_pending(), "the first map settles with the whole budget");
    // The sun swings to the other side; the casters change every frame from now on.
    set_sun(&mut rig, [-sun[0], sun[1], sun[2]]);
    let everything = [CellBox { x: 0..W, y: 0..H, z: 0..D }];
    let mut swapped_at = None;
    for frame in 0..frames {
        core.shadow_cache.as_mut().unwrap().invalidate(TerrainChange::Cells(&everything), dims, false);
        shoot(&rig, &mut core, &raw, &view, rolling);
        let rebuild = core.shadow_rebuild();
        assert!(rebuild.in_progress || swapped_at.is_some(), "frame {frame}: the turn starts a replacement");
        if rebuild.swapped && swapped_at.is_none() {
            swapped_at = Some(frame);
        }
    }
    // The growth stops: whatever is owed is repaid.
    for _ in 0..400 {
        shoot(&rig, &mut core, &raw, &view, rolling);
        if !core.shadow_work_pending() {
            break;
        }
    }
    assert!(!core.shadow_work_pending(), "the work settles once the casters stop changing");
    let (map, slope) = core.shadow_cache.as_ref().unwrap().plant_depth();
    let settled = read_raw(&rig.gpu, map, 2);
    core.shadow_cache = None;
    publish(&rig, &mut core, &mut feed);
    for _ in 0..2 {
        shoot(&rig, &mut core, &raw, &view, settle);
    }
    let cold = read_raw(&rig.gpu, core.shadow_cache.as_ref().unwrap().plant_depth().0, 2);
    rig.no_errors();
    Some(Run { swapped_at, settled, slope, cold })
}

/// With the switch on, the replacement lands within the hand-worked bound while every caster
/// page changes each frame, and the settled map is the cold map's, under the new sun.
#[test]
fn a_replacement_lands_while_casters_keep_changing() {
    let Some(run) = grow_through_a_turn(true, BOUND + 1) else { return };
    let at = run.swapped_at.expect("the replacement swaps in while the casters keep changing");
    assert!(at <= BOUND, "landed on frame {at}, past the bound {BOUND}");
    assert!(run.slope < 0., "the shown projection is the turned sun's");
    assert!(run.settled.iter().any(|&v| v != 0), "the trunks cast into the map");
    assert!(run.settled == run.cold, "the settled replacement differs from a cold map");
}

/// With the switch off (today's rule), the same frames never land the replacement: the
/// mechanism the switch exists for. Both arms settle to the cold map once the edits stop.
#[test]
fn waiting_for_nothing_owed_holds_the_old_projection_while_casters_change() {
    let Some(run) = grow_through_a_turn(false, 2 * BOUND) else { return };
    assert_eq!(run.swapped_at, None, "today's rule landed a replacement under constant edits");
    assert!(run.slope < 0., "once the edits stop the replacement lands");
    assert!(run.settled == run.cold, "the settled replacement differs from a cold map");
}
