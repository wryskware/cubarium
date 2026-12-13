//! FEED-PACE-TESTS (the independent pass over FEED-PACE, d6410dd81): **the presenter's paced
//! GPU world shows what a feed that ran every stage every picture shows.**
//!
//! Oracles, none read off the paced feed's own bookkeeping:
//! - **fresh**: the glow, emitter table and plant draw made again from nothing at the same
//!   clock ([`fresh_glow`]: the held glow, emitter clock and draw key dropped, one more frame
//!   at the same clock), which is what a feed that never skipped makes;
//! - **a fresh load**: a second sink loaded whole from the same final world at the same clock
//!   (a load composes, roofs and glows everything whole);
//! - **the image**: `assert_volume`'s compose rule over the rig's image, and the roof rule
//!   ([`roof_rule`]) over its material lane.
#![forbid(unsafe_code)]

use super::*;
use super::super::StageWork;
use super::super::super::encode::{BIT_ALIVE, life_timing};

const HZ: f64 = cubarium_voxel::TICK_HZ as f64;

/// The frame clock at `now` seconds.
fn set_now(sink: &mut VoxelGpuSink<Offscreen>, now: f64) {
    let ticks = now * HZ;
    sink.set_clock(ticks.floor() as u64, ticks.fract());
}

/// Frames at the clock already set until the load is done and the life owes no revision:
/// the first frame's work (the one that saw the clock move) and the last's.
fn frames_here(sink: &mut VoxelGpuSink<Offscreen>, what: &str) -> (StageWork, StageWork) {
    sink.feed_frame(false).expect("a frame");
    let first = feed(sink).last;
    let mut frames = 1;
    while sink.feed_withholds() || feed(sink).life().revisions_owed() {
        sink.feed_frame(false).expect("a frame");
        frames += 1;
        assert!(frames < 64, "{what}: the life or the load never settles at this clock");
    }
    (first, feed(sink).last)
}

/// A 3D texture read back whole, `texel` bytes a texel, rows packed (waits on the device).
fn read_3d(sink: &VoxelGpuSink<Offscreen>, t: &wgpu::Texture, texel: u32) -> Vec<u8> {
    let gpu = &sink.gpu;
    let (w, h, d) = (t.width(), t.height(), t.depth_or_array_layers());
    let row = (w * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pace test read-back"), size: u64::from(row * h * d),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut e = gpu.encoder("pace test read-back");
    e.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
    );
    let s = gpu.queue.submit([e.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(s), timeout: Some(std::time::Duration::from_secs(20)) }).expect("the read-back finished");
    let mapped = slice.get_mapped_range().expect("mapped");
    let mut out = Vec::with_capacity((w * h * d * texel) as usize);
    for r in 0..(h * d) as usize {
        out.extend_from_slice(&mapped[r * row as usize..r * row as usize + (w * texel) as usize]);
    }
    drop(mapped);
    buf.unmap();
    out
}

fn glow(sink: &VoxelGpuSink<Offscreen>) -> Vec<u8> {
    read_3d(sink, sink.renderer.glow_texture(), 4)
}

/// **The glow a feed that never skipped shows at this clock**: what the paced feed held is
/// dropped (its glow, the emitter table's clock and the plant draw's key) and one more frame
/// runs at the same clock. Returns the glow and that frame's work.
fn fresh_glow(sink: &mut VoxelGpuSink<Offscreen>) -> (Vec<u8>, StageWork) {
    let f = sink.feed_world.as_mut().expect("a GPU world");
    f.glow_from = None;
    f.emit_at = None;
    f.drawn = None;
    sink.feed_frame(false).expect("a fresh frame");
    (glow(sink), feed(sink).last)
}

/// The roof rule over the image's material lane: in each column, top down, a cell holds the
/// voxels up to the nearest solid cell above (clamped to 255), 0 under open sky.
fn roof_rule(image: &FeedImage, (w, h, d): (u32, u32, u32)) -> Vec<u8> {
    let mut out = vec![0u8; image.material.len()];
    for z in 0..d {
        for x in 0..w {
            let mut above: Option<u32> = None;
            for y in (0..h).rev() {
                let i = ((z * h + y) * w + x) as usize;
                out[i] = above.map_or(0, |a| (a - y).min(255) as u8);
                if image.material[i] != 0 {
                    above = Some(y);
                }
            }
        }
    }
    out
}

/// The seconds after which every record of the image has landed: its newest `t0` from the
/// feed's epoch, plus the fade window, the grow-in and a margin.
fn all_landed(sink: &VoxelGpuSink<Offscreen>, r: &Rig) -> f64 {
    let t = life_timing(r.cfg());
    let newest = r.image().instances.values().filter(|i| i.alive()).map(|i| f64::from(i.t0)).fold(0.0, f64::max);
    feed(sink).epoch + newest + f64::from(t.window() + t.grow_s) + 3.0
}

/// FEED-PACE-TESTS: **the glow shown is the glow of its clock, while a plant grows in and
/// after, across a renderer change.** The scripted world's records land first; then one
/// version brings births (every stand of the world drawn again twelve voxels along x as a
/// new stand, so the glowing ones grow in), and after it no version arrives (the sim
/// paused): only the frame clock moves, with the candle gains held so the grow-in is all
/// that moves the glow. At every step of the clock, from before the births' `t0` to past
/// their landing, the glow texture the paced feed shows is the one made afresh at that
/// clock, byte for byte; while a record changes, the frame that sees the clock move redoes
/// the plant draw, and the emitter table whenever the table made afresh holds entries; once
/// every record has landed, a moved clock redoes no glow. Half way, a new renderer takes the
/// world with the clock held: its frames set the emitter table and the plant draw again, its
/// volume is the image's, and the glow is again the fresh one. At the end a candle gain
/// change with the clock held redoes the plant draw and the glow. Rejects a glow reused while
/// a record grows in (the light freezes part-grown), an emitter table or draw kept across a
/// clock move while cells change size, and held tables kept across a rebind.
#[test]
fn the_glow_shown_is_the_glow_of_its_clock_while_plants_change_and_after() {
    use super::super::super::encode::{Encoded, Instance, BIT_LEAVING, BIT_SETTLED, LAYERS, NO_SHAPE};
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 16, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut r, t);
    }
    let Some(mut sink) = loaded(&mut r) else { return };
    sink.feed_world.as_mut().unwrap().life.set_glow(super::super::GlowParams { gain: 1.0, reach: 2 });
    let timing = life_timing(r.cfg());
    let epoch = feed(&sink).epoch;
    // The script's own records land first, so the birth is the only change.
    let born = (all_landed(&sink, &r) - epoch) as f32;
    set_now(&mut sink, epoch + f64::from(born) - 0.5);
    frames_here(&mut sink, "before the birth");
    // Every stand of the world born again as a new stand twelve voxels along x (the ground is
    // level), so whichever of them emits grows in.
    let w = r.cfg().sim.world.width;
    let mut stands: Vec<Instance> = r.image().instances.values().filter(|i| i.bits & BIT_ALIVE != 0).cloned().collect();
    stands.sort_by_key(|i| i.slot);
    assert!(!stands.is_empty(), "fixture: the world holds stands");
    let births: Vec<Instance> = stands.iter().enumerate().map(|(k, s)| Instance {
        slot: 60 + k as u32, id: [9001 + k as u32, 0],
        anchor: s.anchor & !4095 | ((s.anchor & 4095) + 12) % w,
        prev_shape: NO_SHAPE, prev_fill: [0; LAYERS], prev_accent: 0,
        look: (s.look & 0xFF) * 0x101, emit: (s.emit & 0xFFFF) * 0x1_0001,
        bits: s.bits & !(BIT_SETTLED | BIT_LEAVING), t0: born,
        ..s.clone()
    }).collect();
    let slots = births.iter().map(|b| (b.slot, b.stand_id())).collect();
    sink.stage_lists(Box::new(Encoded {
        tick: 1000, shapes_from: feed(&sink).shapes_held(), upserts: births, slots, epoch, ..Default::default()
    }));
    sink.feed_frame(true).expect("the births' flip");
    // The candle curves' gains held: the clock's own effect on the glow (the grow-in) is
    // then the only thing that moves it.
    let pinned = sink.renderer.emit_gains();
    let from = epoch + f64::from(born) - 0.25;
    let to = epoch + f64::from(born + timing.window() + timing.grow_s) + 2.0;
    let steps = 24;
    let (mut moved, mut changing_steps, mut quiet_skips, mut emit_steps, mut settled_steps) = (0, 0, 0, 0, 0);
    let mut last_glow: Option<Vec<u8>> = None;
    for k in 0..=steps {
        let now = from + (to - from) * f64::from(k) / f64::from(steps);
        set_now(&mut sink, now);
        sink.renderer.set_emit_gains(&pinned);
        let changing_before = feed(&sink).life().changing();
        let (first, _) = frames_here(&mut sink, &format!("step {k}"));
        let shown = glow(&sink);
        let (fresh, fw) = fresh_glow(&mut sink);
        let differ = shown.chunks_exact(4).zip(fresh.chunks_exact(4)).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "step {k} (clock {now:.3} s, {changing_before} records changing): {differ} glow cells unlike the glow made afresh at this clock");
        if changing_before > 0 && k > 0 {
            changing_steps += 1;
            assert!(first.draw, "step {k}: the clock moved while {changing_before} records change and the plant draw was kept: {first:?}");
            // The table made afresh at this clock holds entries: the paced frame made one too.
            assert!(fw.emit_cap == 0 || first.ran[7], "step {k}: the clock moved while {changing_before} records change and the emitter table ({} entries afresh) was kept: {first:?}", fw.emit_cap);
            emit_steps += usize::from(fw.emit_cap > 0);
        }
        if changing_before == 0 && k > 0 {
            settled_steps += 1;
            quiet_skips += usize::from(!first.glow);
        }
        moved += usize::from(last_glow.as_ref().is_some_and(|g| *g != fresh));
        last_glow = Some(fresh);

        if k == steps / 2 {
            // A zoom: a new renderer takes the world with the clock held.
            assert!(feed(&sink).life().changing() > 0, "fixture: a record still changes half way");
            let mut cfg = r.cfg().clone();
            cfg.px_per_voxel = 8;
            cfg.textures = false;
            cfg.vine_tiles = false;
            cfg.light.volumetric = false;
            let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world).unwrap();
            let next = sink.projected_renderer(&cfg, proj).unwrap();
            sink.replace_renderer(next);
            set_now(&mut sink, now);
            sink.renderer.set_emit_gains(&pinned);
            let (mut draw, mut emit, mut frames) = (false, false, 0);
            loop {
                sink.feed_frame(false).expect("a frame after the zoom");
                let w = feed(&sink).last;
                (draw, emit) = (draw | w.draw, emit | w.ran[7]);
                frames += 1;
                if !sink.feed_withholds() && !feed(&sink).life().revisions_owed() {
                    break;
                }
                assert!(frames < 64, "the zoom's load never ends");
            }
            assert_volume(&sink, r.image(), &r.world.config().materials, "after the zoom");
            let shown = glow(&sink);
            let (fresh, fw) = fresh_glow(&mut sink);
            assert!(fw.emit_cap > 0, "fixture: the emitter table holds entries half way");
            assert!(draw && emit, "the frames after a new renderer did not set the plant draw ({draw}) and the emitter table ({emit}) again");
            assert!(shown == fresh, "after the zoom: the glow is unlike the glow made afresh at the same clock");
        }
    }
    eprintln!("pace glow: {steps} steps over {from:.2}..{to:.2} s, {changing_steps} with records changing ({emit_steps} with emitter entries), the glow moved on {moved}, {quiet_skips} of {settled_steps} settled steps skipped the glow");
    assert!(changing_steps >= 3 && emit_steps >= 3, "fixture: records changed on only {changing_steps} steps, {emit_steps} with emitter entries");
    assert!(moved >= 2, "fixture: the glow moved with the clock on only {moved} steps (nothing to freeze)");
    assert_eq!(feed(&sink).life().changing(), 0, "fixture: every record has landed by {to:.2} s");
    // Nothing else moves the glow here (no mark or animal emitters, the gains held).
    assert!(settled_steps >= 3 && quiet_skips == settled_steps, "a moved clock over landed records redid the glow on {} of {settled_steps} steps", settled_steps - quiet_skips);
    assert!(timing.window() > 0.0, "fixture: records fade");

    // A candle gain change with the clock held: the draw and the glow follow it.
    let mut gains = sink.renderer.emit_gains();
    gains.resize(21, 1.0);
    for (i, g) in gains.iter_mut().enumerate().skip(1) {
        *g = 0.25 + 0.03 * i as f32;
    }
    sink.renderer.set_emit_gains(&gains);
    sink.feed_frame(false).expect("a frame with new gains");
    let w = feed(&sink).last;
    assert!(w.draw, "a candle gain change kept the plant draw: {w:?}");
    let shown = glow(&sink);
    let (fresh, _) = fresh_glow(&mut sink);
    assert!(shown == fresh, "after a candle gain change: the glow is unlike the glow made afresh");
}

/// FEED-PACE-TESTS: **after any run of versions and pictures, the paced feed holds what a fresh
/// load of the final world holds.** Sink A is loaded, then takes the rig's scripted versions
/// (births, a carcass, digs and a build, showers, a stand cleared), one to three a flip with 0
/// to 2 frames between at a moving clock, then settles with the clock past every record's
/// landing. Sink B is loaded whole from the same final world and settles at the same clock.
/// A's volume is the image's (the compose rule), A's roof is the roof rule over the image's
/// material, both equal B's, and A's glow equals B's and the glow made afresh on A. Rejects
/// any stage whose skip loses an edit for good: a compose, roof or glow left behind the
/// world.
#[test]
fn paced_frames_end_with_the_planes_of_a_fresh_load() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 16, ..config(Topology::Ring) });
    let Some(mut a) = loaded(&mut r) else { return };
    let mut now = 0.0;
    let mut step = 0;
    for (t, together) in [1u32, 2, 1, 3, 1, 1, 2].iter().enumerate() {
        for k in 0..*together {
            script(&mut r, step);
            step += 1;
            a.stage_lists(Box::new(r.next_checked(&format!("version {t}.{k}"))));
        }
        set_now(&mut a, now);
        a.feed_frame(true).expect("the flip");
        for _ in 0..t % 3 {
            now += 0.15;
            set_now(&mut a, now);
            a.feed_frame(false).expect("a frame");
        }
        now += 0.15;
    }
    assert!(step >= 10, "fixture: the script's digs and clear ran");
    let end = all_landed(&a, &r);
    set_now(&mut a, end);
    let mut frames = 0;
    while frames < 12 || a.feed_owed() || feed(&a).last.ran != [false; super::super::FEED_PASS_NAMES.len()] {
        a.feed_frame(false).expect("a settling frame");
        frames += 1;
        assert!(frames < 400, "A never settles: {:?}", feed(&a).last);
    }
    let image = r.image().clone();
    let materials = r.world.config().materials.clone();
    let dims = feed(&a).world().dims();
    assert_lanes(&a, &image, "A");
    assert_volume(&a, &image, &materials, "A");

    let Some(mut b) = loaded(&mut r) else { return };
    set_now(&mut b, end);
    let mut frames = 0;
    while frames < 12 || b.feed_owed() || feed(&b).last.ran != [false; super::super::FEED_PASS_NAMES.len()] {
        b.feed_frame(false).expect("a settling frame");
        frames += 1;
        assert!(frames < 400, "B never settles: {:?}", feed(&b).last);
    }
    assert_volume(&b, &image, &materials, "B, loaded fresh");
    let (va, vb) = (feed(&a).world().read_volume(&a.gpu, a.renderer.volume_texture()).unwrap(),
        feed(&b).world().read_volume(&b.gpu, b.renderer.volume_texture()).unwrap());
    assert!(va == vb, "A's volume is unlike the fresh load's");
    if a.renderer.feed_planes().roof {
        let want = roof_rule(&image, dims);
        let (ra, rb) = (read_3d(&a, a.renderer.roof_texture(), 1), read_3d(&b, b.renderer.roof_texture(), 1));
        let bad = ra.iter().zip(&want).filter(|(x, y)| x != y).count();
        assert_eq!(bad, 0, "A: {bad} roof texels unlike the roof rule over the final material");
        assert!(rb == want, "fixture: the fresh load's roof is the roof rule");
    } else {
        eprintln!("pace: no GPU roof on this device; the roof was not compared");
    }
    let (ga, gb) = (glow(&a), glow(&b));
    let lit = ga.chunks_exact(4).filter(|c| c[..3] != [0, 0, 0]).count();
    let differ = ga.chunks_exact(4).zip(gb.chunks_exact(4)).filter(|(x, y)| x != y).count();
    let (fresh, _) = fresh_glow(&mut a);
    let stale = ga.chunks_exact(4).zip(fresh.chunks_exact(4)).filter(|(x, y)| x != y).count();
    eprintln!("pace fresh load: {lit} lit glow cells on A, {differ} unlike the fresh load's, {stale} unlike A's own glow made afresh");
    assert_eq!(stale, 0, "A shows {stale} glow cells unlike the glow made afresh at its clock");
    assert_eq!(differ, 0, "A shows {differ} glow cells unlike the fresh load's");
}
