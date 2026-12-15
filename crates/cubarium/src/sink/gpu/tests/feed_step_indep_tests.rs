//! FEED-STEP-TESTS: **the independent pass over `[light] life_step`** ("plants change with the
//! world's ticks"). Each test names the requirement it protects (1-8 of the pass's brief).
//!
//! The oracles are the requirements, not the code's output:
//! - `picture` is today's feed: a twin built with the switch untouched is the reference, and
//!   its look follows every picture (the plant pass's clock moves by exactly the picture's step);
//! - under `tick`, the first picture of a new tick is `picture`'s at that same clock (a twin fed
//!   the same lists at the same clocks), and a picture between ticks with nothing arriving
//!   submits nothing and leaves every texture and the plant pass's draw as they were;
//! - what keeps the picture's clock (an animal's light, the breeze's sway, an edit, a load)
//!   moves in the picture it arrives in.
//!
//! The rig is RF-ENCODE's (seeded stands growing, a glowcap, a dig, a clearing whose stand
//! fades) on a 48 x 14 x 24 world; the clock is the sink's, set by hand (`at`). Read-backs wait
//! on the device, bounded by the helpers' own timeouts; no sleeps.
#![forbid(unsafe_code)]

use super::super::super::encode::Encoded;
use super::super::super::encode::tests::{Rig, config, script};
use super::super::super::*;
use super::super::{FeedWorld, TEST_LOAD_SLICE};
use cubarium_gpu::wgpu_backend::life_feed::{LifeRead, read_words};
use cubarium_voxel::config::Topology;
use cubarium_voxel::registry::LifeStep;
use cubarium_voxel::{Command, Material};
use std::sync::Arc;
use std::sync::atomic::Ordering;

type Sink = VoxelGpuSink<Offscreen>;

/// The rig after its first four scripted versions, and the world's whole packet then.
fn started() -> (Rig, Encoded) {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut r, t);
    }
    let whole = r.whole();
    (r, whole)
}

/// A lit offscreen sink over the rig's world, `whole` loaded and settled at the rig's clock.
/// `step`: the `[light] life_step` its config sets (`None`: the config's own, untouched).
/// `tweak`: any other config change. `None` without a device.
fn sink_of(r: &Rig, whole: &Encoded, step: Option<LifeStep>, tweak: impl FnOnce(&mut VoxelConfig)) -> Option<Sink> {
    let mut cfg = r.cfg().clone();
    cfg.px_per_voxel = 4;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    if let Some(step) = step {
        cfg.light.life_step = step;
    }
    tweak(&mut cfg);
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
    sink.stage_lists(Box::new(whole.clone()));
    let mut frames = 0;
    while sink.feed_withholds() {
        sink.feed_frame(false).expect("a load frame");
        frames += 1;
        assert!(frames < 64, "the load does not end");
    }
    at(&mut sink, r.now());
    let mut frames = 0;
    while sink.feed_owed() || feed(&sink).owed_compose() {
        sink.feed_frame(false).expect("a settling frame");
        frames += 1;
        assert!(frames < 4096, "the GPU world never settles");
    }
    Some(sink)
}

/// Calm breeze and steady candles: nothing on the picture's clock but the plants' change.
fn calm(cfg: &mut VoxelConfig) {
    cfg.plants.wind.period_s = 0.0;
    cfg.light.candle_min = 1.0;
}

fn feed(sink: &Sink) -> &FeedWorld {
    sink.feed_world.as_ref().expect("a GPU world")
}

fn feed_mut(sink: &mut Sink) -> &mut FeedWorld {
    sink.feed_world.as_mut().expect("a GPU world")
}

/// The sink's frame clock at `s` seconds.
fn at(sink: &mut Sink, s: f64) {
    let t = s * f64::from(cubarium_voxel::TICK_HZ);
    sink.set_clock(t.floor() as u64, t - t.floor());
}

/// One picture at clock `s`, carrying `versions` (staged first) when there are any.
fn show(sink: &mut Sink, versions: &[&Encoded], s: f64) {
    for e in versions {
        sink.stage_lists(Box::new((*e).clone()));
    }
    at(sink, s);
    sink.feed_frame(!versions.is_empty()).expect("a picture");
}

/// Every texture the GPU world writes, read back; `atlas`: the plant light pages too (their
/// slots follow publishing order, so they compare only between feeds of one history).
fn planes(sink: &Sink, atlas: bool) -> Vec<(&'static str, Vec<u8>)> {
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

fn plane<'a>(p: &'a [(&'static str, Vec<u8>)], name: &str) -> &'a [u8] {
    &p.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no {name} plane")).1
}

/// The resolved light texture, every texel (no copy usage: a probe loads each).
fn resolved(sink: &Sink) -> Vec<u8> {
    let gpu = &sink.gpu;
    let view = feed(sink).occupancy.resolved();
    let t = view.texture();
    let n = u64::from(t.width() * t.height() * t.depth_or_array_layers());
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
    assert_eq!(a.len(), b.len(), "the same planes");
    a.iter().zip(b).filter_map(|((name, x), (_, y))| {
        assert_eq!(x.len(), y.len(), "{name}: sizes");
        let n = x.iter().zip(y).filter(|(p, q)| p != q).count();
        (n > 0).then_some((*name, n))
    }).collect()
}

/// **What the feed hands the plant pass** (`FeedWorld::life_draw`): which draw it is, the clock
/// its cells' times count on, the cells and bins it draws, and its indirect arguments.
#[derive(Debug, PartialEq)]
struct Handed {
    serial: u64,
    clock: f32,
    cells: Drawn,
    args: Vec<u32>,
}

/// A draw's cells as sets: per slot its cells (with their keys), per brick its bin entries
/// (each with the cell it names, not that cell's index). The expansion appends cells with
/// atomics, so the order within a slot or a brick is the device's, not part of the look.
#[derive(Debug, PartialEq)]
struct Drawn {
    slots: Vec<Vec<([u32; 4], u32, u32)>>,
    bricks: Vec<Vec<([u32; 2], [u32; 4], u32)>>,
}

fn drawn_of(r: &LifeRead) -> Drawn {
    let slots = r.offsets.windows(2).map(|w| {
        let mut v: Vec<_> = (w[0] as usize..w[1] as usize).map(|i| (r.cells[i], r.keys[i], r.prev_keys[i])).collect();
        v.sort_unstable();
        v
    }).collect();
    let bricks = r.bin_offsets.windows(2).map(|w| {
        let mut v: Vec<_> = r.bin_cells[w[0] as usize..w[1] as usize].iter()
            .map(|e| ([e[0], e[1]], r.cells.get(e[2] as usize).copied().unwrap_or([u32::MAX; 4]), e[3])).collect();
        v.sort_unstable();
        v
    }).collect();
    Drawn { slots, bricks }
}

fn handed(sink: &Sink) -> Handed {
    let d = feed(sink).life_draw().expect("fixture: the feed hands the plant pass a draw");
    Handed {
        serial: d.serial,
        clock: d.clock,
        cells: drawn_of(&d.out.read(&sink.gpu).expect("read the draw's cells")),
        args: read_words(&sink.gpu, &d.args, 16).expect("read the draw's arguments"),
    }
}

/// The parts of two draws' looks that differ (the clock, the cells, the arguments; not which
/// draw it is, which counts each feed's own recordings).
fn look_differs(a: &Handed, b: &Handed) -> Vec<String> {
    let mut out = Vec::new();
    if a.clock.to_bits() != b.clock.to_bits() {
        out.push(format!("clock {} vs {}", a.clock, b.clock));
    }
    if a.cells != b.cells {
        let n = |d: &Drawn| d.slots.iter().map(Vec::len).sum::<usize>();
        out.push(format!("cells ({} vs {})", n(&a.cells), n(&b.cells)));
    }
    if a.args != b.args {
        out.push(format!("args {:?} vs {:?}", a.args, b.args));
    }
    out
}

/// Uneven pictures for version `t`: the offset of the first picture that shows it from the
/// version's own clock, then the offsets of the pictures between it and the next version
/// (each version is at least 0.25 s after the last, so every offset stays below that).
fn schedule(t: u32) -> (f64, &'static [f64]) {
    match t % 4 {
        0 => (0.0, &[0.007, 0.048, 0.067, 0.18]),
        1 => (0.013, &[]),
        2 => (0.071, &[0.072, 0.2]),
        _ => (0.002, &[0.11, 0.113, 0.119, 0.23, 0.2401]),
    }
}

/// **Requirement 1: `[light] life_step` is `picture` when unset, takes `tick`, and any other
/// value is refused by the config's load with a message that names the key.** Through
/// `load_config`, the path the app reads its voxel config by.
#[test]
fn life_step_unset_is_picture_and_another_value_is_refused_naming_the_key() {
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = Scratch(std::env::temp_dir().join(format!("feed-step-indep-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).expect("a scratch folder");
    let path = dir.0.join("voxel.toml");
    let load = |text: &str| {
        std::fs::write(&path, text).expect("write the config");
        crate::voxel::load_config(&path)
    };
    assert_eq!(VoxelConfig::default().light.life_step, LifeStep::Picture, "the built-in default");
    assert_eq!(load("").expect("an empty config").light.life_step, LifeStep::Picture, "nothing set");
    assert_eq!(load("[light]\n").expect("an empty [light]").light.life_step, LifeStep::Picture, "[light] without the key");
    assert_eq!(load("[light]\nlife_step = \"picture\"\n").expect("picture").light.life_step, LifeStep::Picture);
    assert_eq!(load("[light]\nlife_step = \"tick\"\n").expect("tick").light.life_step, LifeStep::Tick);
    for bad in ["\"frame\"", "\"Tick\"", "\"\"", "\"tick \"", "1", "true"] {
        let err = load(&format!("[light]\nlife_step = {bad}\n")).err().unwrap_or_else(|| panic!("life_step = {bad} was taken"));
        let msg = format!("{err:#}");
        assert!(msg.contains("life_step"), "life_step = {bad}: the refusal does not name the key: {msg}");
    }
}

/// **Requirement 2: under `picture` the feed is today's.** A feed whose config sets `picture`
/// against a twin whose config leaves the switch untouched, through versions with a dig, a
/// clearing, births and changing plants, with uneven pictures between them: every picture both
/// run their stages and submit, every texture (light pages too: one history) and the draw
/// handed to the plant pass are the same, and the draw's clock moves by exactly each picture's
/// step (the plants' look follows every picture, not the tick).
#[test]
fn picture_mode_is_the_untouched_feed_and_its_plants_follow_every_picture() {
    let (mut r, whole) = started();
    let Some(mut main) = sink_of(&r, &whole, None, calm) else { return };
    let Some(mut pic) = sink_of(&r, &whole, Some(LifeStep::Picture), calm) else { return };
    let (mut between, mut moved) = (0, 0);
    for t in 4..13 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        let (first, rest) = schedule(t);
        let mut last: Option<(f64, f32, Vec<(&'static str, Vec<u8>)>)> = None;
        for (k, c) in std::iter::once(first).chain(rest.iter().copied()).enumerate() {
            let what = format!("version {t}, picture {k} at +{c}");
            let versions: &[&Encoded] = if k == 0 { &[&e] } else { &[] };
            let submits = feed(&pic).submits;
            show(&mut main, versions, now + c);
            show(&mut pic, versions, now + c);
            assert!(!feed(&pic).idle, "{what}: picture mode left a picture idle");
            assert_eq!(feed(&pic).submits, submits + 1, "{what}: picture mode did not submit");
            let p = planes(&pic, true);
            let bad = differ(&planes(&main, true), &p);
            assert!(bad.is_empty(), "{what}: the textures differ from the untouched feed's: {bad:?}");
            let (hm, hp) = (handed(&main), handed(&pic));
            assert!(hm == hp, "{what}: the plant pass's draw differs from the untouched feed's: {:?} (serial {} vs {})",
                look_differs(&hm, &hp), hm.serial, hp.serial);
            if let Some((lc, lclock, lp)) = &last {
                let step = c - lc;
                let moved_by = f64::from(hp.clock - lclock);
                assert!((moved_by - step).abs() < 1e-4, "{what}: the plants' clock moved {moved_by} s on a {step} s picture");
                between += 1;
                if feed(&pic).life().changing() > 0 && !differ(lp, &p).is_empty() {
                    moved += 1;
                }
            }
            last = Some((c, hp.clock, p));
        }
    }
    assert!(between > 0, "fixture: no picture between ticks");
    assert!(moved > 0, "fixture: no picture between ticks moved a texture while a plant was changing");
}

/// **Requirements 3 and 4 under `tick`, at uneven pictures.** Against a `picture` twin (switch
/// untouched) fed the same versions at the same clocks, the first picture of each new tick
/// sometimes coming late and a varying number of pictures between ticks:
/// - each new tick's first picture: every texture and the plant pass's draw (its clock, cells and
///   arguments) are `picture`'s at that clock, over eleven versions (nothing drifts);
/// - each picture between: no stage runs, nothing is submitted, every texture (light pages
///   too) reads back as the tick's picture left it, and the plant pass is handed the very same
///   draw (serial, clock, cells, arguments).
#[test]
fn under_tick_each_new_tick_is_picture_modes_look_and_pictures_between_hold_everything() {
    let (mut r, whole) = started();
    let Some(mut main) = sink_of(&r, &whole, None, calm) else { return };
    let Some(mut tick) = sink_of(&r, &whole, Some(LifeStep::Tick), calm) else { return };
    let (mut changing, mut between, mut main_moved) = (0, 0, 0);
    for t in 4..15 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        let (first, rest) = schedule(t);
        show(&mut main, &[&e], now + first);
        show(&mut tick, &[&e], now + first);
        let what = format!("version {t}, its first picture at +{first}");
        assert!(!feed(&tick).idle, "{what}: the new tick's picture did not run");
        let bad = differ(&planes(&main, false), &planes(&tick, false));
        assert!(bad.is_empty(), "{what}: the textures differ from picture mode's at the same clock: {bad:?}");
        let held = handed(&tick);
        let bad = look_differs(&handed(&main), &held);
        assert!(bad.is_empty(), "{what}: the plant pass's draw differs from picture mode's: {bad:?}");
        changing = changing.max(feed(&tick).life().changing());
        let shown = planes(&tick, true);
        let mut main_last = planes(&main, false);
        for (k, c) in rest.iter().enumerate() {
            let what = format!("version {t}, picture {} between at +{c}", k + 1);
            let submits = feed(&tick).submits;
            show(&mut main, &[], now + c);
            show(&mut tick, &[], now + c);
            let f = feed(&tick);
            assert!(f.idle && !f.last.ran.iter().any(|&r| r), "{what}: busy with {}: {:?}", f.busy, f.last);
            assert_eq!(f.submits, submits, "{what}: the feed submitted");
            let bad = differ(&shown, &planes(&tick, true));
            assert!(bad.is_empty(), "{what}: textures moved: {bad:?}");
            let now_handed = handed(&tick);
            assert!(now_handed == held, "{what}: the plant pass is handed another draw: {:?} (serial {} then {})",
                look_differs(&held, &now_handed), held.serial, now_handed.serial);
            let p = planes(&main, false);
            main_moved += usize::from(!differ(&main_last, &p).is_empty());
            main_last = p;
            between += 1;
        }
    }
    assert!(changing > 0, "fixture: no plant was changing on a new tick's picture");
    assert!(between > 0, "fixture: no picture between ticks");
    assert!(main_moved > 0, "fixture: under picture no picture between ticks moved a texture");
}

/// **Requirement 5a: under `tick`, an animal that moved since the last picture moves the light
/// it casts in this picture, between ticks.** Two `tick` feeds see the same versions at the
/// same clocks; at each tick's picture feed A's animal stands at one place and feed B's at
/// another. On the next picture A's animal has moved to B's place: A records that picture, its
/// glow is no longer what the tick's picture left, and every texture is B's (the animal's light
/// at its new place over the plants still at the tick's clock); the plant pass's clock stays
/// the tick's. The picture after, with nothing new, records nothing.
#[test]
fn under_tick_an_animal_that_moved_between_ticks_moves_its_light_in_that_picture() {
    let (mut r, whole) = started();
    let Some(mut a) = sink_of(&r, &whole, Some(LifeStep::Tick), calm) else { return };
    let Some(mut b) = sink_of(&r, &whole, Some(LifeStep::Tick), calm) else { return };
    // In the air over the soil floor (y 2, the bank y 3), far apart.
    let here = ([6u32, 6, 6], [1.0f32, 0.6, 0.2]);
    let there = ([36u32, 6, 18], [1.0f32, 0.6, 0.2]);
    for t in 4..8 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        // A new pose sample each tick (a new list, as the presenter hands it).
        feed_mut(&mut a).animal_emitters = Arc::from(vec![here]);
        feed_mut(&mut b).animal_emitters = Arc::from(vec![there]);
        show(&mut a, &[&e], now);
        show(&mut b, &[&e], now);
        let before = planes(&a, false);
        let clock = handed(&a).clock;
        let what = format!("version {t}, the picture the animal moved in");
        feed_mut(&mut a).animal_emitters = Arc::from(vec![there]);
        let submits = feed(&a).submits;
        show(&mut a, &[], now + 0.06);
        show(&mut b, &[], now + 0.06);
        assert!(!feed(&a).idle && feed(&a).submits == submits + 1, "{what}: the feed recorded nothing");
        let after = planes(&a, false);
        assert_ne!(plane(&before, "glow"), plane(&after, "glow"), "{what}: the animal's light did not move");
        let bad = differ(&planes(&b, false), &after);
        assert!(bad.is_empty(), "{what}: the textures are not those of the animal at its new place: {bad:?}");
        assert_eq!(handed(&a).clock.to_bits(), clock.to_bits(), "{what}: the plants left the tick's clock");
        let submits = feed(&a).submits;
        show(&mut a, &[], now + 0.12);
        show(&mut b, &[], now + 0.12);
        assert!(feed(&a).idle && feed(&a).submits == submits, "version {t}, the picture after: busy with {}", feed(&a).busy);
    }
}

/// **Requirement 5b: under `tick`, the breeze keeps the plants swaying every picture.** With the
/// breeze blowing (candles steady), every picture between two ticks records a new plant draw
/// whose breeze is this picture's (the renderer's wind now, which moves picture to picture),
/// while the plants' colour clock in that draw stays the tick's.
#[test]
fn under_tick_the_breeze_sways_the_plants_on_every_picture_between_ticks() {
    let (mut r, whole) = started();
    let Some(mut tick) = sink_of(&r, &whole, Some(LifeStep::Tick), |cfg| cfg.light.candle_min = 1.0) else { return };
    let wind = tick.renderer.life_wind().expect("fixture: a plant pass");
    assert!(wind.breeze.period_s > 0.0, "fixture: the breeze is still");
    let mut swayed = 0;
    for t in 4..8 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        show(&mut tick, &[&e], now);
        let held = handed(&tick);
        let mut last_seconds = tick.renderer.life_wind().expect("a plant pass").seconds;
        let mut serial = held.serial;
        for (k, c) in [0.03, 0.09, 0.17].into_iter().enumerate() {
            let what = format!("version {t}, picture {} between at +{c}", k + 1);
            show(&mut tick, &[], now + c);
            let wind = tick.renderer.life_wind().expect("a plant pass");
            assert_ne!(wind.seconds, last_seconds, "fixture: {what}: the renderer's breeze clock did not move");
            let h = handed(&tick);
            assert!(h.serial > serial, "{what}: no new plant draw: the plants did not sway");
            let (_, drawn_wind, _) = feed(&tick).drawn.as_ref().expect("a draw's inputs");
            assert_eq!(drawn_wind.seconds.to_bits(), wind.seconds.to_bits(), "{what}: the draw swayed at another picture's breeze");
            assert_eq!(h.clock.to_bits(), held.clock.to_bits(), "{what}: the plants' colour clock left the tick's");
            (last_seconds, serial) = (wind.seconds, h.serial);
            swayed += 1;
        }
    }
    assert!(swayed > 0, "fixture: no picture between ticks");
}

/// **Requirement 5c: under `tick`, a terrain edit (a version at the same world tick) and a
/// load arriving between ticks are applied in the picture they arrive in.** Against a
/// `picture` twin: the edit's picture runs, applies the version, and its volume (where the dig
/// shows) is the twin's; a whole reload staged between ticks, in small slices, goes up in the
/// same pictures as the twin's (every one of them recorded and submitted) and ends with the
/// twin's volume.
#[test]
fn under_tick_an_edit_or_a_load_arriving_between_ticks_is_applied_in_that_picture() {
    let (mut r, whole) = started();
    let Some(mut main) = sink_of(&r, &whole, None, calm) else { return };
    let Some(mut tick) = sink_of(&r, &whole, Some(LifeStep::Tick), calm) else { return };
    script(&mut r, 4);
    let e = r.next_checked("version 4");
    let now = r.now();
    for s in [&mut main, &mut tick] {
        show(s, &[&e], now);
        show(s, &[], now + 0.05);
    }
    assert!(feed(&tick).idle, "fixture: the picture between ticks before the edit was busy with {}", feed(&tick).busy);

    // The edit: the world does not step; its version shows the same tick.
    r.world.apply(Command::SetMaterial { x: 30, y: 2, z: 12, material: Material::Air });
    let edit = r.next_checked("the edit");
    assert_eq!(edit.tick, feed(&tick).shown_tick, "fixture: the edit's version is at the tick shown");
    let before = planes(&tick, false);
    let (applied, submits) = (feed(&tick).applied, feed(&tick).submits);
    show(&mut main, &[&edit], now + 0.1);
    show(&mut tick, &[&edit], now + 0.1);
    let f = feed(&tick);
    assert!(!f.idle && f.submits == submits + 1, "the edit's picture recorded nothing");
    assert_eq!(f.applied, applied + 1, "the edit's version was not applied in its picture");
    let after = planes(&tick, false);
    assert_ne!(plane(&before, "volume"), plane(&after, "volume"), "the dig does not show in the edit's picture");
    assert_eq!(plane(&planes(&main, false), "volume"), plane(&after, "volume"), "the edit's volume is not picture mode's");

    // A reload, in slices small enough to take several pictures.
    TEST_LOAD_SLICE.store(2048, Ordering::Relaxed);
    let reload = r.whole();
    for s in [&mut main, &mut tick] {
        s.stage_lists(Box::new(reload.clone()));
    }
    let (mut frames, mut c) = ([0u32; 2], now + 0.1);
    while main.feed_withholds() || tick.feed_withholds() {
        c += 0.004;
        for (i, s) in [&mut main, &mut tick].into_iter().enumerate() {
            if s.feed_withholds() {
                let submits = feed(s).submits;
                at(s, c);
                s.feed_frame(false).expect("a load picture");
                frames[i] += 1;
                if i == 1 {
                    assert!(!feed(s).idle && feed(s).submits == submits + 1, "load picture {}: the feed recorded nothing", frames[i]);
                }
            }
        }
        assert!(frames.iter().all(|&n| n < 2048), "the reload does not end: {frames:?}");
    }
    TEST_LOAD_SLICE.store(0, Ordering::Relaxed);
    assert!(frames[0] > 1, "fixture: the reload went up in one picture");
    assert_eq!(frames[1], frames[0], "under tick the reload took other pictures than picture mode's");
    assert_eq!(plane(&planes(&main, false), "volume"), plane(&planes(&tick, false), "volume"), "after the reload the volume is not picture mode's");
}

/// **Requirement 6: under `tick`, a paused world's changing plants hold their look for any
/// number of pictures, and the next tick's picture takes the look `picture` has at its clock.**
/// Twenty pictures over two seconds with no version: the `tick` feed records nothing, its
/// textures and its plant draw stay as the last tick left them while the `picture` twin's move;
/// then the world goes on, and each new tick's picture is the twin's (textures and draw).
#[test]
fn under_tick_a_paused_world_holds_its_plants_and_the_next_tick_takes_picture_modes_look() {
    let (mut r, whole) = started();
    let Some(mut main) = sink_of(&r, &whole, None, calm) else { return };
    let Some(mut tick) = sink_of(&r, &whole, Some(LifeStep::Tick), calm) else { return };
    for t in 4..14 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        show(&mut main, &[&e], r.now());
        show(&mut tick, &[&e], r.now());
    }
    // Paused (the glowcap born at version 12 growing in): version 14 steps ten ticks (2.5 s),
    // so these pictures all come before its clock.
    let paused = r.now();
    let (held, drawn) = (planes(&tick, true), handed(&tick));
    let changing = feed(&tick).life().changing();
    assert!(changing > 0, "fixture: nothing was changing when the world paused");
    let main_before = planes(&main, false);
    for k in 1..=20 {
        let what = format!("paused picture {k}");
        let submits = feed(&tick).submits;
        show(&mut main, &[], paused + 0.1 * f64::from(k));
        show(&mut tick, &[], paused + 0.1 * f64::from(k));
        assert!(feed(&tick).idle && feed(&tick).submits == submits, "{what}: busy with {}", feed(&tick).busy);
        assert_eq!(feed(&tick).life().changing(), changing, "{what}: a changing plant moved on");
        let bad = differ(&held, &planes(&tick, true));
        assert!(bad.is_empty(), "{what}: textures moved: {bad:?}");
        assert!(handed(&tick) == drawn, "{what}: the plant pass is handed another draw");
    }
    assert!(!differ(&main_before, &planes(&main, false)).is_empty(), "fixture: under picture nothing moved while paused");
    for t in 14..17 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let c = r.now() + 0.031;
        show(&mut main, &[&e], c);
        show(&mut tick, &[&e], c);
        let what = format!("version {t} after the pause");
        let bad = differ(&planes(&main, false), &planes(&tick, false));
        assert!(bad.is_empty(), "{what}: the textures differ from picture mode's: {bad:?}");
        let bad = look_differs(&handed(&main), &handed(&tick));
        assert!(bad.is_empty(), "{what}: the plant pass's draw differs from picture mode's: {bad:?}");
    }
}

/// **Requirement 7: with more ticks than pictures (2x, 3x speed), every picture shows a new tick
/// and `tick` gives `picture`'s state on every picture.** Two or three versions are carried by
/// each picture; every picture of the `tick` feed runs, and its textures and plant draw are the
/// `picture` twin's.
#[test]
fn with_more_ticks_than_pictures_tick_and_picture_agree_on_every_picture() {
    let (mut r, whole) = started();
    let Some(mut main) = sink_of(&r, &whole, None, calm) else { return };
    let Some(mut tick) = sink_of(&r, &whole, Some(LifeStep::Tick), calm) else { return };
    for group in [4..6, 6..9, 9..11, 11..14, 14..16] {
        let what = format!("versions {group:?} in one picture");
        let versions: Vec<Encoded> = group.map(|t| {
            script(&mut r, t);
            r.next_checked(&format!("version {t}"))
        }).collect();
        let refs: Vec<&Encoded> = versions.iter().collect();
        let c = r.now() + 0.017;
        show(&mut main, &refs, c);
        show(&mut tick, &refs, c);
        assert!(!feed(&tick).idle, "{what}: the picture did not run");
        let bad = differ(&planes(&main, false), &planes(&tick, false));
        assert!(bad.is_empty(), "{what}: the textures differ from picture mode's: {bad:?}");
        let bad = look_differs(&handed(&main), &handed(&tick));
        assert!(bad.is_empty(), "{what}: the plant pass's draw differs from picture mode's: {bad:?}");
    }
}

/// **Requirement 8: changing the switch at run time takes effect at the next picture, both
/// ways, with nothing left over.** A feed starts at `picture` beside an untouched `picture` twin.
/// Switched to `tick` on a picture between ticks: from the picture after, pictures between ticks
/// record nothing and hold every texture and the draw, and each new tick's picture is the
/// twin's. Switched back to `picture` on a picture between ticks: from that picture on, every
/// picture runs and its textures and draw are the twin's.
///
/// Not asserted: the picture the switch to `tick` is made on (whether it takes that picture's
/// clock or holds the last one is not settled by the requirement).
#[test]
fn switching_life_step_at_run_time_takes_effect_from_the_next_picture_both_ways() {
    let (mut r, whole) = started();
    let Some(mut main) = sink_of(&r, &whole, None, calm) else { return };
    let Some(mut s) = sink_of(&r, &whole, None, calm) else { return };
    let between = [0.04, 0.1, 0.19];
    for t in 4..13 {
        script(&mut r, t);
        let e = r.next_checked(&format!("version {t}"));
        let now = r.now();
        let c0 = now + 0.011;
        show(&mut main, &[&e], c0);
        show(&mut s, &[&e], c0);
        // `s` is at `tick` from version 6's first picture between to version 9's first.
        let what = format!("version {t} ({})", if (7..=9).contains(&t) { "tick" } else { "picture" });
        let bad = differ(&planes(&main, false), &planes(&s, false));
        assert!(bad.is_empty(), "{what}, its first picture: the textures differ from the twin's: {bad:?}");
        let bad = look_differs(&handed(&main), &handed(&s));
        assert!(bad.is_empty(), "{what}, its first picture: the draw differs from the twin's: {bad:?}");
        // What a picture between ticks under `tick` must leave as it stands.
        let mut held = (7..=8).contains(&t).then(|| (planes(&s, true), handed(&s)));
        for (k, c) in between.iter().enumerate() {
            let what = format!("{what}, picture {} between", k + 1);
            match (t, k) {
                (6, 0) => feed_mut(&mut s).set_life_step(LifeStep::Tick),
                (9, 0) => feed_mut(&mut s).set_life_step(LifeStep::Picture),
                _ => {}
            }
            let submits = feed(&s).submits;
            show(&mut main, &[], now + c);
            show(&mut s, &[], now + c);
            if (t, k) == (6, 0) {
                // The picture the switch to `tick` is made on: not asserted (see the doc).
                held = Some((planes(&s, true), handed(&s)));
                continue;
            }
            let f = feed(&s);
            if t == 6 || (7..=8).contains(&t) {
                assert!(f.idle && f.submits == submits, "{what}: under tick the feed was busy with {}", f.busy);
                let shown = held.as_ref().expect("what the last picture left");
                let bad = differ(&shown.0, &planes(&s, true));
                assert!(bad.is_empty(), "{what}: under tick textures moved: {bad:?}");
                assert!(handed(&s) == shown.1, "{what}: under tick the plant pass is handed another draw");
            } else {
                assert!(!f.idle && f.submits == submits + 1, "{what}: under picture the feed did not run");
                let bad = differ(&planes(&main, false), &planes(&s, false));
                assert!(bad.is_empty(), "{what}: the textures differ from the twin's: {bad:?}");
                let bad = look_differs(&handed(&main), &handed(&s));
                assert!(bad.is_empty(), "{what}: the draw differs from the twin's: {bad:?}");
            }
        }
    }
}
