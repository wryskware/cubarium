//! FEED-STEP: **`[light] life_step = "tick"` beside `"picture"`**, two lit offscreen sinks fed
//! the same lists (RF-ENCODE's rig: seeded stands growing, a glowcap, a dig, a clearing whose
//! stand fades) at the same clocks. Every texture the GPU world writes is read back: the
//! volume, the canopy, the glow, the plant light pages and their resolve, the roof and the
//! sky. Read-backs wait on the device; no sleeps.
#![forbid(unsafe_code)]

use super::super::super::encode::Encoded;
use super::super::super::encode::tests::{Rig, config, script};
use super::super::super::*;
use super::super::{FEED_PASS_NAMES, FeedWorld};
use cubarium_voxel::config::Topology;
use cubarium_voxel::registry::LifeStep;

/// A lit offscreen sink for the rig's world with a GPU world over it, `whole` staged and
/// loaded (the feed_world tests' `loaded`, given the packet); `None` without a device.
/// `calm`: the plants' breeze is still and the glowcaps' candles steady (the plant draw then
/// keys on no picture clock).
fn sink_of(r: &Rig, whole: Encoded, calm: bool) -> Option<VoxelGpuSink<Offscreen>> {
    let mut cfg = r.cfg().clone();
    if calm {
        cfg.plants.wind.period_s = 0.0;
        cfg.light.candle_min = 1.0;
    }
    cfg.px_per_voxel = 4;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    let c = cfg.sim.world.clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
    let mut sink = match VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return None;
        }
    };
    sink.open_feed(&cfg, &c).expect("the GPU world");
    sink.stage_lists(Box::new(whole));
    let mut frames = 0;
    while sink.feed_withholds() {
        sink.feed_frame(false).expect("a load frame");
        frames += 1;
        assert!(frames < 64, "the load does not end");
    }
    Some(sink)
}

fn feed(sink: &VoxelGpuSink<Offscreen>) -> &FeedWorld {
    sink.feed_world.as_ref().expect("a GPU world")
}

fn feed_mut(sink: &mut VoxelGpuSink<Offscreen>) -> &mut FeedWorld {
    sink.feed_world.as_mut().expect("a GPU world")
}

/// The sink's frame clock at `s` seconds.
fn at(sink: &mut VoxelGpuSink<Offscreen>, s: f64) {
    let t = s * f64::from(cubarium_voxel::TICK_HZ);
    sink.set_clock(t.floor() as u64, t - t.floor());
}

/// Frames at the standing clock until the GPU world owes nothing (the load's compose, its
/// sky bake, revisions).
fn settle(sink: &mut VoxelGpuSink<Offscreen>, what: &str) {
    let mut frames = 0;
    while sink.feed_owed() || feed(sink).owed_compose() {
        sink.feed_frame(false).expect("a frame");
        frames += 1;
        assert!(frames < 4096, "{what}: the GPU world never settles");
    }
}

/// Every texture the GPU world writes, read back. `atlas`: with the plant light pages
/// themselves (their slots are allocated in publishing order, so only one sink's history
/// compares with itself).
fn planes(sink: &VoxelGpuSink<Offscreen>, atlas: bool) -> Vec<(&'static str, Vec<u8>)> {
    let (f, gpu) = (feed(sink), &sink.gpu);
    let w = f.world();
    let read = |t: &wgpu::Texture| w.read_texels(gpu, t).expect("read back");
    let mut out = vec![
        ("volume", read(sink.renderer.volume_texture())),
        ("canopy", read(sink.renderer.canopy_texture())),
        ("glow", read(sink.renderer.glow_texture())),
        ("resolved light", resolved(sink)),
    ];
    if atlas {
        out.push(("light pages", read(f.occupancy.texture())));
    }
    if sink.renderer.feed_planes().roof {
        out.push(("roof", read(sink.renderer.roof_texture())));
    }
    if f.sky_resident() {
        out.push(("sky", read(sink.renderer.sky_texture())));
    }
    out
}

/// The resolved light texture, every texel (it has no copy usage: a probe loads each).
fn resolved(sink: &VoxelGpuSink<Offscreen>) -> Vec<u8> {
    let gpu = &sink.gpu;
    let view = feed(sink).occupancy.resolved();
    let t = view.texture();
    let n = (t.width() * t.height() * t.depth_or_array_layers()) as u64;
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("resolved light probe"),
        source: wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var t: texture_3d<u32>;
@group(0) @binding(1) var<storage, read_write> o: array<vec4<u32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
    let s = textureDimensions(t);
    if (g.x >= s.x * s.y * s.z) { return; }
    o[g.x] = textureLoad(t, vec3(g.x % s.x, (g.x / s.x) % s.y, g.x / (s.x * s.y)), 0);
}
"#.into()),
    });
    let pipe = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("resolved light probe"), layout: None, module: &module, entry_point: Some("main"),
        compilation_options: Default::default(), cache: None,
    });
    let buf = |usage| gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("resolved light probe"), size: n * 16, usage, mapped_at_creation: false });
    let probed = buf(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buf(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("resolved light probe"), layout: &pipe.get_bind_group_layout(0), entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: probed.as_entire_binding() },
        ],
    });
    let mut e = gpu.encoder("resolved light probe");
    {
        let mut pass = e.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((n as u32).div_ceil(64), 1, 1);
    }
    e.copy_buffer_to_buffer(&probed, 0, &read, 0, n * 16);
    let s = gpu.queue.submit([e.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(s), timeout: Some(std::time::Duration::from_secs(20)) }).expect("the probe finished");
    let got = slice.get_mapped_range().expect("mapped").to_vec();
    read.unmap();
    got
}

/// The planes whose bytes differ between `a` and `b`, with how many bytes.
fn differ(a: &[(&'static str, Vec<u8>)], b: &[(&'static str, Vec<u8>)]) -> Vec<(&'static str, usize)> {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter_map(|((name, x), (_, y))| {
        assert_eq!(x.len(), y.len(), "{name}: sizes");
        let n = x.iter().zip(y).filter(|(p, q)| p != q).count();
        (n > 0).then_some((*name, n))
    }).collect()
}

/// **Under `tick`, a picture between two ticks records nothing, and the picture that shows a
/// new tick is `picture`'s at the same clock.** The breeze is calm and the candles steady (the
/// sway and the caps' flicker, on the picture's clock, are the next test's). Versions of the rig's script land one a tick;
/// each tick's picture is followed by three pictures 50 ms apart with nothing staged.
///
/// - The tick's picture: every texture equals the `picture` sink's at the same clock (the
///   same code path, the same clock handed to the changing records).
/// - Each picture between: the `tick` sink records no stage and submits nothing
///   (`FeedWorld::idle`, `last.ran`, `submits`), and every texture, the light pages too, is
///   byte for byte what its tick's picture left. Across the run the `picture` sink changed
///   some texture on such pictures (fixture: a record changing on the picture clock).
/// - A skipped stage leaves what running it would: one picture between is run again with the
///   canopy and plant bytes rebuilt whole and the glow, the emitter table and the plant draw
///   recorded again at the held clock, and every texture is the same bytes.
/// - The world paused (no version) for six seconds of pictures, past every change's window:
///   the `tick` sink holds every changing record (its changing count and textures stay),
///   while the `picture` sink's records land (its changing count falls).
#[test]
fn between_ticks_nothing_is_recorded_and_each_tick_is_the_picture_clocks() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut r, t);
    }
    let whole = r.whole();
    let Some(mut pic) = sink_of(&r, whole.clone(), true) else { return };
    let Some(mut tick) = sink_of(&r, whole, true) else { return };
    feed_mut(&mut tick).set_life_step(LifeStep::Tick);
    for (s, what) in [(&mut pic, "picture"), (&mut tick, "tick")] {
        at(s, r.now());
        settle(s, what);
    }
    let quiet = [false; FEED_PASS_NAMES.len()];
    let (mut pic_moved, mut changing, mut redone) = (0, 0, false);
    for t in 4..15 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        for s in [&mut pic, &mut tick] {
            s.stage_lists(Box::new(e.clone()));
            at(s, now);
            s.feed_frame(true).expect("the tick's picture");
        }
        assert!(!feed(&tick).idle, "version {t}: the tick's picture did not run");
        let shown = planes(&tick, true);
        let bad = differ(&planes(&pic, false), &planes(&tick, false));
        assert!(bad.is_empty(), "version {t}: the tick's picture differs from picture's at its clock: {bad:?}");
        changing = changing.max(feed(&tick).life().changing());
        let mut submits = feed(&tick).submits;
        let mut last = planes(&pic, false);
        for k in 1..=3 {
            let s = now + 0.05 * f64::from(k);
            for sink in [&mut pic, &mut tick] {
                at(sink, s);
                sink.feed_frame(false).expect("a picture between ticks");
            }
            let f = feed(&tick);
            assert!(f.idle && f.last.ran == quiet, "version {t}, picture {k} between: busy with {}: {:?}", f.busy, f.last);
            assert_eq!(f.submits, submits, "version {t}, picture {k} between: the feed submitted");
            let bad = differ(&shown, &planes(&tick, true));
            assert!(bad.is_empty(), "version {t}, picture {k} between: textures moved: {bad:?}");
            let p = planes(&pic, false);
            pic_moved += usize::from(!differ(&last, &p).is_empty());
            last = p;
            if k == 2 && feed(&tick).life().changing() > 0 && !redone {
                // The stages a picture between skipped, run at the held clock.
                feed_mut(&mut tick).redo_held();
                tick.feed_frame(false).expect("the picture run again");
                let f = feed(&tick);
                assert!(!f.idle && f.last.canopy > 0 && f.last.glow, "the run again ran nothing: {:?}", f.last);
                let bad = differ(&shown, &planes(&tick, true));
                assert!(bad.is_empty(), "version {t}: the stages run again at the held clock wrote other bytes: {bad:?}");
                redone = true;
                submits = feed(&tick).submits;
            }
        }
    }
    assert!(changing > 0, "fixture: no plant record was changing on a tick's picture");
    assert!(pic_moved > 0, "fixture: under picture no picture between ticks moved a texture");
    assert!(redone, "fixture: no picture between ticks was run again");

    // Paused: six seconds of pictures with no version.
    let (held, before) = (planes(&tick, true), feed(&tick).life().changing());
    let landed = feed(&pic).life().changing();
    let now = r.now();
    for k in 1..=60 {
        for s in [&mut pic, &mut tick] {
            at(s, now + 0.1 * f64::from(k));
            s.feed_frame(false).expect("a paused picture");
        }
        assert!(feed(&tick).idle, "paused picture {k}: busy with {}: {:?}", feed(&tick).busy, feed(&tick).last);
    }
    assert!(before > 0, "fixture: nothing was changing when the world paused");
    assert_eq!(feed(&tick).life().changing(), before, "paused: a changing record moved under tick");
    let bad = differ(&held, &planes(&tick, true));
    assert!(bad.is_empty(), "paused: textures moved under tick: {bad:?}");
    assert!(feed(&pic).life().changing() < landed, "fixture: under picture no change landed in six paused seconds");
}

/// **With the breeze blowing and the candles flickering, only the plant draw runs between
/// ticks under `tick`.** The draw (each slot's sway tip and each cap's candle gain, on the
/// picture's clock) is recorded on pictures between ticks, with the reason `sway` or `gains`;
/// no other stage runs, and every texture the GPU world writes (the glow, whose candle gains
/// are the tick's, among them) is what the tick's picture left.
#[test]
fn with_a_breeze_only_the_sway_is_drawn_between_ticks() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut r, t);
    }
    let whole = r.whole();
    let Some(mut tick) = sink_of(&r, whole, false) else { return };
    feed_mut(&mut tick).set_life_step(LifeStep::Tick);
    at(&mut tick, r.now());
    settle(&mut tick, "tick");
    let mut swayed = 0;
    for t in 4..8 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        tick.stage_lists(Box::new(e));
        at(&mut tick, now);
        tick.feed_frame(true).expect("the tick's picture");
        let shown = planes(&tick, true);
        for k in 1..=3 {
            at(&mut tick, now + 0.05 * f64::from(k));
            tick.feed_frame(false).expect("a picture between ticks");
            let last = feed(&tick).last;
            let others = last.ran[..FEED_PASS_NAMES.len() - 1].iter().any(|&r| r);
            assert!(!others, "version {t}, picture {k} between: a stage other than the draw ran: {last:?}");
            if last.ran[FEED_PASS_NAMES.len() - 1] {
                assert!(["sway", "gains"].contains(&last.why[FEED_PASS_NAMES.len() - 1]), "version {t}, picture {k}: {last:?}");
                swayed += 1;
            }
            let bad = differ(&shown, &planes(&tick, true));
            assert!(bad.is_empty(), "version {t}, picture {k} between: textures moved: {bad:?}");
        }
    }
    assert!(swayed > 0, "fixture: the breeze never moved the draw between ticks");
}
