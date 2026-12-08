//! RF-SWITCH checkpoint 1: **the hosted pack thread's lists, as the presenter adopts them,
//! build the live world.** The session's side is driven by hand through the real
//! [`LiveHook`] (its producer, the copier, the snapshots); the pack thread, the encoder and
//! the presenter's adoptions are the hosted renderer's own. The image is the one the
//! presenter's sink builds from the install's whole lists and every adopted packet's
//! ([`super::super::prepared::Split::feed_image`]); the oracle is RF-ENCODE's
//! ([`assert_live`]): lanes against a fresh quantisation, marks and instances against a
//! fresh encoder's whole packet of the same world.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::warm::Deadline;
use super::super::encode::tests::{Rig, assert_live, config, script};
use cubarium_voxel::config::Topology;

#[path = "rf_switch_independent.rs"]
mod independent;

// WARM-KEY-TESTS: the warm-up with the feed off (here because `NO_FEED` is the host's).
#[path = "warm_key_unfed_independent.rs"]
mod warm_key_unfed;

/// A hosted renderer on a small lit presentation config of its own.
fn host(name: &str) -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    host_lit(name, "")
}

/// [`host`] drawing the dev-mode glyphs (no baked models).
fn host_glyphs(name: &str) -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    host_with(name, "organisms = \"glyphs\"\n", "")
}

/// [`host`] with `light` more lines of its `[light]` table (RF-SWITCH 4a: a low sun).
fn host_lit(name: &str, light: &str) -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    host_with(name, "", light)
}

/// [`host`] with `top` more top-level lines and `light` more `[light]` lines.
fn host_with(name: &str, top: &str, light: &str) -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    let dir = std::env::temp_dir().join(format!("cubarium-hosted-feed-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("feed.toml");
    std::fs::write(&config, format!("tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n{top}\n[light]\nsky_fade_s = 0.2\n{light}")).unwrap();
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions { config, root, screen: (160, 96), fps: 120.0, highlight_mix: 0.4 });
    let _ = std::fs::remove_dir_all(&dir);
    host.expect("a hosted renderer").into()
}

fn clock(r: &Rig, stepped: u64) -> HookClock {
    HookClock { tick: r.world.tick(), stepped, speed: 1.0, paused: false }
}

/// Until (bounded) the presenter has adopted the version of `tick` of the world installed
/// as `generation`, frames taken meanwhile.
fn adopted(host: &Hosted, generation: u64, tick: u64, what: &str) {
    let mut deadline = Deadline::after(Duration::from_secs(90));
    loop {
        if let Some(e) = host.error() {
            panic!("{what}: the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let at = host.shared.sink.lock().ok().and_then(|g| g.as_ref().filter(|st| st.generation == generation).map(|st| st.sink.staged_tick));
        if at == Some(Some(tick)) {
            return;
        }
        assert!(!deadline.passed(), "{what}: tick {tick} of world {generation} not adopted (at {at:?})");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// RF-SWITCH checkpoint 2: **the presenter's GPU world holds what it adopted.** Once (bounded)
/// every version staged has been flipped and composed, the GPU lanes are the presenter's
/// image of world `generation` and the composed volume holds its terrain, water and marks
/// (`feed_world`'s oracles). Returns the marks drawn in air (REMAINS-MODEL: a dead body is a
/// figure, no mark, [`assert_figures`]; the script's marks are now its fallen logs).
fn assert_gpu(host: &Hosted, generation: u64, materials: &cubarium_voxel::material::Materials, what: &str) -> usize {
    let mut deadline = Deadline::after(Duration::from_secs(90));
    loop {
        if let Some(e) = host.error() {
            panic!("{what}: the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        {
            let g = host.shared.sink.lock().unwrap();
            let st = g.as_ref().expect("a world installed");
            assert_eq!(st.generation, generation, "{what}: the world installed");
            let feed = st.sink.feed_world.as_ref().expect("a hosted live world composes on the GPU");
            if feed.settled() {
                let image = &st.sink.split().expect("split").feed_image;
                super::super::feed_world::tests::assert_lanes(&st.sink, image, what);
                let marked = super::super::feed_world::tests::assert_volume(&st.sink, image, materials, what);
                return marked;
            }
        }
        assert!(!deadline.passed(), "{what}: the GPU world did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// REMAINS-MODEL: **the presenter draws world `generation`'s animals and dead bodies as
/// figures, and nothing else.** Once (bounded) the presenter's figure track draws a figure for
/// every dead body of `rig` with a lineage (its key [`REMAINS_KEY`] with the body's id), every
/// figure it draws at `rig`'s tick is a living animal of `rig` or the figure of a dead body
/// `rig` holds, and each body's figure lies on its side (its own side axis straight down, its
/// forward and back level) over the place its record holds, on the face it lies on. The
/// figures' models: the pose worker's on a fed world, the packer's on a packed one. Returns
/// the bodies drawn.
fn assert_figures(host: &Hosted, generation: u64, rig: &Rig, what: &str) -> usize {
    use crate::voxel::figure::REMAINS_KEY;
    use cubarium_voxel_fauna::Founder;
    let fauna = rig.fauna.view();
    let living: std::collections::BTreeSet<u64> = fauna.animals.iter().map(|a| a.id).collect();
    let bodies: std::collections::BTreeMap<u64, &cubarium_voxel_fauna::Remains> = fauna
        .remains
        .iter()
        .filter(|r| r.lineage.is_some_and(|f| f != Founder::Colony))
        .map(|r| (REMAINS_KEY | r.id, r))
        .collect();
    let (voxel_m, width) = (rig.world.config().voxel_m, rig.world.config().width as f32);
    let mut deadline = Deadline::after(Duration::from_secs(90));
    loop {
        if let Some(e) = host.error() {
            panic!("{what}: the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        {
            let g = host.shared.sink.lock().unwrap();
            let st = g.as_ref().expect("a world installed");
            assert_eq!(st.generation, generation, "{what}: the world installed");
            let mut track = st.sink.figure_track.clone().expect("animals drawn as figures");
            let models = st.sink.feed_figures.as_ref().map_or(&st.sink.packer.figure_models, |(m, _)| m.as_ref());
            let (_, drawn) = track.frame(rig.world.tick() as f64, None, models);
            let ids: std::collections::BTreeSet<u64> = drawn.iter().map(|f| f.id).collect();
            if bodies.keys().all(|k| ids.contains(k)) || deadline.passed() {
                for f in &drawn {
                    assert!(
                        living.contains(&f.id) || bodies.contains_key(&f.id),
                        "{what}: every figure drawn is a living animal or a dead body of this version ({ids:?} against living {living:?}, bodies {:?})",
                        bodies.keys().collect::<Vec<_>>()
                    );
                }
                for (key, r) in &bodies {
                    let f = drawn.iter().find(|f| f.id == *key).unwrap_or_else(|| panic!("{what}: dead body {} drawn as its figure ({ids:?})", r.id));
                    let a = f.axes;
                    let level = [a[0][1], a[1][1], a[2][0], a[2][2]].iter().all(|v| v.abs() < 1e-4);
                    assert!(level && a[2][1] < 0.0, "{what}: dead body {} lies on its side: axes {a:?}", r.id);
                    // Its anchor within its own cells' reach of its record's place, round the ring.
                    let reach = f.radius + f.centre.iter().map(|c| c * c).sum::<f32>().sqrt() + 1.0;
                    let d = f.pos[0] - (r.pose.x / voxel_m) as f32;
                    let (dx, dz) = (d - width * (d / width).round(), f.pos[2] - (r.pose.z / voxel_m) as f32);
                    assert!((dx * dx + dz * dz).sqrt() <= reach, "{what}: dead body {} drawn at {:?}, its place ({}, {}) voxels", r.id, f.pos, r.pose.x / voxel_m, r.pose.z / voxel_m);
                    let ground = r.site.y as f32 + 1.0;
                    assert!(f.pos[1] >= ground - 1e-3 && f.pos[1] <= ground + reach, "{what}: dead body {} drawn at y {}, on the face of {ground}", r.id, f.pos[1]);
                }
                return bodies.len();
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The installed world's generation.
fn generation(host: &Hosted) -> u64 {
    host.shared.sink.lock().unwrap().as_ref().map(|st| st.generation).expect("a world installed")
}

/// The presenter's image, how many lists it staged, the models and config the hosted
/// encoder draws with, and the clock it last encoded at.
fn image(host: &Hosted) -> (super::super::encode::FeedImage, u64, Arc<crate::voxel::model::ModelLibrary>, f64) {
    let now = host.shared.pack_side.lock().unwrap().as_ref().map(|s| s.feed_now()).expect("a pack side");
    let g = host.shared.sink.lock().unwrap();
    let st = g.as_ref().expect("a world installed");
    let split = st.sink.split().expect("split");
    let lib = st.sink.packer.models.clone().expect("the baked models");
    (split.feed_image.clone(), split.lists_staged, lib, now)
}

/// **After N adoptions the adopted lists are the live world; a new world resyncs whole.**
/// A ring world is installed (its whole lists staged at once) and moved through RF-ENCODE's
/// script (births, deaths, a carcass, digs, a build, showers, ten-tick steps), each version
/// posted through the live hook and adopted before the next; the presenter's image then
/// equals the live world. Then a version of it is posted and, before it can be adopted, a
/// second world is installed (a generation reset): the old world's packets in flight are
/// dropped, the new renderer starts from the new world's whole lists, and after its own
/// adoptions its image is that world. Each world's dead body arrives as its figure, and after
/// the resync the figures are the new world's alone ([`assert_figures`]). Rejects a hook that
/// posts no records (lanes stale), an encoder whose packets are not carried or not adopted, a
/// packet that waited for the light and lost its lists, an old world's lists or figures
/// landing on the new one, and a dead body left out of the figures.
#[test]
fn the_adopted_lists_build_the_live_world_and_a_new_world_resyncs() {
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let host = host("live");
    let mut hook = host.hook();
    let mut first = Rig::new(&config(Topology::Ring));
    hook.installed(&first.world, &first.flora, &first.fauna, clock(&first, 0));
    let g1 = generation(&host);
    let (_, staged, _, _) = image(&host);
    assert_eq!(staged, 1, "the install stages the whole lists");
    for t in 0..16 {
        let before = first.world.tick();
        script(&mut first, t);
        hook.period(&first.world, &first.flora, &first.fauna, true, clock(&first, first.world.tick() - before));
        adopted(&host, g1, first.world.tick(), &format!("first world, version {t}"));
    }
    let (img, staged, lib, now) = image(&host);
    assert!(staged > 8, "packets carried lists ({staged} staged)");
    assert!(img.instances.values().any(|r| r.alive() && !r.leaving()) && img.instances.values().any(|r| r.leaving()), "fixture: stands drawn as instances, cleared ones leaving");
    assert_live(&img, &host.shared.cfg, &lib, &first.world, &first.flora, &first.fauna, now, "after the first world's adoptions");
    let marked = assert_gpu(&host, g1, &first.world.config().materials, "the first world on the GPU");
    assert!(marked > 0, "fixture: marks drawn (the first world's fallen logs)");
    assert!(assert_figures(&host, g1, &first, "the first world's figures") > 0, "fixture: a dead body in the first world");

    // A version posted, and a new world installed before it is adopted.
    script(&mut first, 16);
    hook.period(&first.world, &first.flora, &first.fauna, true, clock(&first, 1));
    let mut second = Rig::new(&cubarium_voxel::Config { width: 40, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut second, t);
    }
    hook.installed(&second.world, &second.flora, &second.fauna, clock(&second, 0));
    let g2 = generation(&host);
    assert!(g2 > g1, "a new generation");
    for t in 4..10 {
        let before = second.world.tick();
        script(&mut second, t);
        hook.period(&second.world, &second.flora, &second.fauna, true, clock(&second, second.world.tick() - before));
        adopted(&host, g2, second.world.tick(), &format!("second world, version {t}"));
    }
    let (img, _, lib, now) = image(&host);
    assert_live(&img, &host.shared.cfg, &lib, &second.world, &second.flora, &second.fauna, now, "after the new world's adoptions");
    assert_gpu(&host, g2, &second.world.config().materials, "the new world on the GPU");
    assert!(assert_figures(&host, g2, &second, "the new world's figures") > 0, "fixture: a dead body in the new world");
}

/// RF-SWITCH checkpoint 2's look: **a still of the hosted app's free camera on a small world,
/// today's CPU texels beside the GPU world**, the same world, tick and camera (the free
/// camera's own framing at 960 x 540). RF-ENCODE's scripted ring world, widened, after its
/// births, a carcass, digs and showers. PNGs into `RF_SWITCH_STILL_DIR` (default the main
/// tree's `runs/render-feed/switch-2/`). A look, not a gate: run by name.
#[test]
#[ignore = "a capture: run by name"]
fn rf_switch_2_still() {
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let dir = std::env::var_os("RF_SWITCH_STILL_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/home/wrysk/wryskware/cubarium/runs/render-feed/switch-2"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = Rig::new(&cubarium_voxel::Config { width: 48, depth: 16, ..config(Topology::Ring) });
    for t in 0..16 {
        script(&mut world, t);
    }
    // RF-SWITCH 4a: and the same at a low sun, so the plants' shadows lie long on the ground
    // (the feed's under the app's HardwarePlantMarch; today's from the stop geometry).
    for (name, feed, light) in [
        ("main-cpu-texels", false, ""),
        ("feed-gpu-world", true, ""),
        ("main-cpu-texels-low-sun", false, "sun = [-2.0, 0.6, -1.0]\n"),
        ("feed-gpu-world-low-sun", true, "sun = [-2.0, 0.6, -1.0]\n"),
    ] {
        NO_FEED.with(|c| c.set(!feed));
        let host = host_lit(name, light);
        host.set_core_only(true);
        host.set_sun_shadows(cubarium_voxel::registry::SunShadows::Traced);
        if !feed {
            // Today's app traced the sun in full (its plants in the stop geometry).
            host.free_edit_look(|l| l.sun = cubarium_gpu::wgpu_backend::render_core::SunPath::Hardware);
        }
        let mut hook = host.hook();
        hook.installed(&world.world, &world.flora, &world.fauna, clock(&world, 0));
        let g = generation(&host);
        let mut seen = Vec::new();
        let mut deadline = Deadline::after(Duration::from_secs(60));
        let mut last: Option<HostedFrame> = None;
        let mut quiet = Instant::now();
        loop {
            host.free_set_size((960, 540));
            // The session's period: an install still owed (its sky plane coming) posts again.
            hook.period(&world.world, &world.flora, &world.fauna, false, clock(&world, 0));
            while let Some(f) = host.take_frame() {
                seen.push((f.free, f.generation, f.width, f.settled));
                if f.free && f.generation == g && f.width == 960 && f.settled {
                    last = Some(f);
                    quiet = Instant::now();
                }
            }
            if let Some(e) = host.error() {
                panic!("{name}: the renderer failed: {e}");
            }
            let settled = host.shared.sink.lock().unwrap().as_ref().is_some_and(|st| !st.sink.feed_owed());
            if last.is_some() && settled && quiet.elapsed() > Duration::from_millis(1500) {
                break;
            }
            seen.dedup();
            assert!(!deadline.passed(), "{name}: no settled free frame (free, generation, width, settled): {seen:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        let f = last.expect("a frame");
        let path = dir.join(format!("{name}.png"));
        let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut enc = png::Encoder::new(file, f.width, f.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&f.rgba).unwrap();
        println!("rf-switch-2 still: {}", path.display());
    }
    NO_FEED.with(|c| c.set(false));
}

/// RF-SWITCH 3: **a hosted pick through a real plant pixel names its stand.** RF-ENCODE's
/// scripted ring world installed in the hosted app and moved a few versions (its stands
/// drawn as GPU instances), seen through the free camera aimed at a live stand. A pixel the
/// plant pass drew (the surface output's kind 2, with an instance slot) gets the pointer; the pick there carries that slot and names the stand the
/// presenter's own image holds in that slot (the encoder's slot table, not the GPU world's).
/// Rejects a pick that reads the packer's grid by cell, or a slot table out of step.
#[test]
fn a_hosted_pick_through_a_plant_pixel_names_its_stand() {
    use cubarium_gpu::wgpu_backend::life_feed::plant_pick_slot;
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let host = host("pick");
    let mut hook = host.hook();
    let mut r = Rig::new(&config(Topology::Ring));
    hook.installed(&r.world, &r.flora, &r.fauna, clock(&r, 0));
    let g = generation(&host);
    for t in 0..4 {
        let before = r.world.tick();
        script(&mut r, t);
        hook.period(&r.world, &r.flora, &r.fauna, true, clock(&r, r.world.tick() - before));
        adopted(&host, g, r.world.tick(), &format!("version {t}"));
    }
    let (img, ..) = image(&host);
    let (&slot0, rec) = img.instances.iter().filter(|(_, r)| r.alive() && !r.leaving()).max_by_key(|(_, r)| r.anchor >> 12 & 1023).expect("fixture: a live stand");
    let a = rec.anchor;
    let anchor = [(a & 4095) as f32 + 0.5, (a >> 12 & 1023) as f32 + 2.0, (a >> 22) as f32 + 0.5];
    host.set_free(true);
    host.free_edit_look(|l| l.sun = cubarium_gpu::wgpu_backend::render_core::SunPath::March);
    host.free_set_focus(anchor);
    // The newest free frame's surface, until a plant pixel sits inside a block of its slot.
    let mut deadline = Deadline::after(Duration::from_secs(60));
    let (px, slot) = loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let size = *host.shared.free_shown.lock().unwrap();
        let found = {
            let guard = host.shared.sink.lock().unwrap();
            let st = guard.as_ref().expect("a world installed");
            st.sink.core.as_ref().and_then(|(core, _)| {
                let (w, h) = size.map(|s| s.1)?;
                let surface = core.read_surface(&st.sink.gpu).ok()?;
                if surface.len() != (w * h) as usize {
                    return None;
                }
                let at = |x: u32, y: u32| plant_pick_slot(surface[(y * w + x) as usize]);
                (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).find_map(|(x, y)| at(x, y).map(|s| ((x, y), s)))
            })
        };
        if let Some(f) = found {
            break f;
        }
        if deadline.passed() {
            let guard = host.shared.sink.lock().unwrap();
            let st = guard.as_ref().unwrap();
            let (core, _) = st.sink.core.as_ref().unwrap();
            let surface = core.read_surface(&st.sink.gpu).unwrap();
            let kind2 = surface.iter().filter(|t| (t[1] >> 11) & 3 == 2).count();
            let slots = surface.iter().filter(|t| plant_pick_slot(**t).is_some()).count();
            panic!("no plant pixel with a slot on screen (stand slot {slot0}): size {size:?}, {} px, kind 2 {kind2}, slotted {slots}, feeds {} feeds_life {}", surface.len(), st.sink.feeds(), core.feeds_life());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let want = img.instances.get(&slot).map(|r| r.stand_id()).expect("the slot holds a stand in the presenter's image");
    host.free_set_pointer(Some(px), 0.0);
    let mut deadline = Deadline::after(Duration::from_secs(30));
    let pick = loop {
        while host.take_frame().is_some() {}
        if let Some(p) = host.free_pick().filter(|p| p.at == px && p.hit.is_some()) {
            break p;
        }
        assert!(!deadline.passed(), "no pick at {px:?}: {:?}", host.free_pick());
        std::thread::sleep(Duration::from_millis(2));
    };
    let hit = pick.hit.unwrap();
    assert_eq!((hit.kind, hit.plant_slot), (2, Some(slot)), "the pick is the plant pixel's slot: {pick:?}");
    assert_eq!(pick.stand, Some(want), "the pick names the stand in slot {slot}: {pick:?}");
    host.set_free(false);
}

/// RF-SWITCH 4b: **a fed world's pack packs nothing, and its figures keep their pose track.**
/// A ring world installed through the live hook and moved through RF-ENCODE's script, each
/// version adopted: the pack side is fed and holds no texels, the presenter keeps no texels
/// and no plant tracker, every version went up as lists (no texel upload, the encoder counted
/// with its records), and the figure track, fed by the lists alone, draws the world's living
/// animals and its dead body (REMAINS-MODEL) at the last version, none of another
/// ([`assert_figures`]). The same world packed (the feed off) draws its dead body as a figure
/// too, from the packer's figures.
#[test]
fn a_fed_world_packs_nothing_and_its_figures_keep_their_track() {
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let host = host("fed");
    let mut hook = host.hook();
    let mut rig = Rig::new(&config(Topology::Ring));
    hook.installed(&rig.world, &rig.flora, &rig.fauna, clock(&rig, 0));
    let g = generation(&host);
    for t in 0..8 {
        let before = rig.world.tick();
        script(&mut rig, t);
        hook.period(&rig.world, &rig.flora, &rig.fauna, true, clock(&rig, rig.world.tick() - before));
        adopted(&host, g, rig.world.tick(), &format!("version {t}"));
    }
    {
        let side = host.shared.pack_side.lock().unwrap();
        let side = side.as_ref().expect("a pack side");
        assert!(side.fed(), "the world is fed: an encoder makes its lists");
        assert!(side.master().len() <= 1, "the pack side keeps no texels (a one-cell holder: {} texels)", side.master().len());
    }
    let s = host.stats();
    assert!(s.encodes >= 8, "every version encoded ({} encodes)", s.encodes);
    assert!(s.list_records > 0 && s.list_bytes > s.list_records, "the lists carried records ({} records, {} bytes)", s.list_records, s.list_bytes);
    assert_eq!(s.full_uploads, 0, "no packet carried a whole volume");
    let g2 = host.shared.sink.lock().unwrap();
    let st = g2.as_ref().expect("a world installed");
    assert!(st.sink.packer.delta.master.len() <= 1, "the presenter keeps no texels (a one-cell twin: {} texels)", st.sink.packer.delta.master.len());
    assert!(st.sink.packer.plants.is_none(), "the presenter keeps no plant tracker");
    assert_eq!(st.sink.split().expect("split").feed_image.material.len(), (rig.world.config().width * rig.world.config().height * rig.world.config().depth) as usize, "fixture: the lists built the world");
    let living: std::collections::BTreeSet<u64> = rig.fauna.view().animals.iter().map(|a| a.id).collect();
    assert!(!living.is_empty(), "fixture: living animals");
    assert!(st.sink.feed_figures.is_some(), "the figure models came with the lists");
    let mut track = st.sink.figure_track.clone().expect("animals drawn as figures");
    let (models, _) = st.sink.feed_figures.as_ref().unwrap();
    let (_, drawn) = track.frame(rig.world.tick() as f64, None, models);
    assert!(drawn.iter().any(|f| living.contains(&f.id)), "the track draws living animals from the lists");
    drop(g2);
    assert_eq!(assert_figures(&host, g, &rig, "fed"), 1, "fixture: the script's dead body");
    // The same world packed: the packer's figures draw the body.
    NO_FEED.with(|c| c.set(true));
    let packed = host_lit("packed", "");
    let mut hook = packed.hook();
    let mut rig = Rig::new(&config(Topology::Ring));
    hook.installed(&rig.world, &rig.flora, &rig.fauna, clock(&rig, 0));
    NO_FEED.with(|c| c.set(false));
    let g = generation(&packed);
    for t in 0..8 {
        let before = rig.world.tick();
        script(&mut rig, t);
        hook.period(&rig.world, &rig.flora, &rig.fauna, true, clock(&rig, rig.world.tick() - before));
        adopted(&packed, g, rig.world.tick(), &format!("packed, version {t}"));
    }
    assert!(!packed.shared.pack_side.lock().unwrap().as_ref().expect("a pack side").fed(), "fixture: the world is packed");
    assert_eq!(assert_figures(&packed, g, &rig, "packed"), 1, "fixture: the script's dead body");
}

/// RF-SWITCH 4b: **a dev glyph draws on the GPU.** With no baked models every stand is a dev
/// glyph instance (RF-SWITCH 4a); installed live, the GPU expansion writes cells for every
/// live instance's slot, and only for slots the lists hold.
#[test]
fn dev_glyphs_expand_on_the_gpu() {
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let host = host_glyphs("glyphs");
    let mut hook = host.hook();
    let mut rig = Rig::new(&config(Topology::Ring));
    hook.installed(&rig.world, &rig.flora, &rig.fauna, clock(&rig, 0));
    let g = generation(&host);
    for t in 0..3 {
        let before = rig.world.tick();
        script(&mut rig, t);
        hook.period(&rig.world, &rig.flora, &rig.fauna, true, clock(&rig, rig.world.tick() - before));
        adopted(&host, g, rig.world.tick(), &format!("version {t}"));
    }
    let mut deadline = Deadline::after(Duration::from_secs(90));
    loop {
        while host.take_frame().is_some() {}
        {
            let guard = host.shared.sink.lock().unwrap();
            let st = guard.as_ref().expect("a world installed");
            assert!(st.sink.packer.models.is_none(), "fixture: no baked models");
            let feed = st.sink.feed_world.as_ref().expect("a GPU world");
            if feed.settled() {
                let image = &st.sink.split().expect("split").feed_image;
                let live: std::collections::BTreeSet<u32> = image.instances.iter().filter(|(_, r)| r.alive()).map(|(&s, _)| s).collect();
                assert!(!live.is_empty(), "fixture: glyph stands as instances");
                let slots = feed.expanded_slots(&st.sink.gpu).expect("the expansion read back");
                let drawn: std::collections::BTreeSet<u32> = slots.iter().copied().collect();
                for s in &live {
                    assert!(drawn.contains(s), "live glyph instance in slot {s} expanded no cell");
                }
                assert!(drawn.iter().all(|s| image.instances.contains_key(s)), "every cell is of a slot the lists hold");
                return;
            }
        }
        assert!(!deadline.passed(), "the GPU world did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// RF-SWITCH 4c: **a fed install packs nothing on the CPU.** The install of a world the GPU
/// world takes whole (`feeds_all`) runs no CPU pack ([`super::super::Stager::stage`]): the
/// renderer takes the glyph and style planes, the weather and the column tops alone, the GPU
/// world the whole lists. The same install with the render feed off packs once, so the count
/// is the pack's. Rejects an install that still runs `stage_world` before the split.
#[test]
fn a_fed_install_runs_no_cpu_pack() {
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let rig = Rig::new(&config(Topology::Ring));
    for (name, feed) in [("install-fed", true), ("install-today", false)] {
        NO_FEED.with(|c| c.set(!feed));
        let host = host(name);
        let mut hook = host.hook();
        let before = super::super::CPU_PACKS.with(|c| c.get());
        hook.installed(&rig.world, &rig.flora, &rig.fauna, clock(&rig, 0));
        let packs = super::super::CPU_PACKS.with(|c| c.get()) - before;
        let fed = host.shared.sink.lock().unwrap().as_ref().expect("a world installed").sink.feeds_all();
        assert_eq!(fed, feed, "{name}: fixture: the GPU world takes the world only with the render feed on");
        assert_eq!(packs, u64::from(!feed), "{name}: CPU packs at install");
    }
    NO_FEED.with(|c| c.set(false));
}

/// The share of pixels whose largest channel difference passes `threshold`, and how many
/// distinct colours `a` holds.
fn picture_diff(a: &HostedFrame, b: &HostedFrame, threshold: u8) -> (f64, usize) {
    assert_eq!((a.width, a.height), (b.width, b.height), "frames of one size");
    let px = |f: &HostedFrame| f.rgba.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>();
    let (pa, pb) = (px(a), px(b));
    let off = pa.iter().zip(&pb).filter(|(x, y)| (0..3).any(|i| x[i].abs_diff(y[i]) > threshold)).count();
    let colours: std::collections::HashSet<[u8; 3]> = pa.iter().copied().collect();
    (off as f64 / pa.len() as f64, colours.len())
}

/// RF-SWITCH 4c: **the first frame after a fed install draws the whole world.** No CPU pack
/// went up, so the first free frame handed over is drawn from the GPU world's load: it must
/// show the same picture as a frame drawn once everything settled (every version applied,
/// the compose done, the sky baked), within the plants' wind and the water's motion (a share
/// of pixels below [`FIRST_FRAME_OFF`]). Rejects a first frame drawn before the load and the
/// compose finished (terrain missing), or without the style plane (marks in slot 0's colour).
#[test]
fn the_first_frame_after_a_fed_install_draws_the_whole_world() {
    /// Pixels allowed to differ by more than 24 per channel: wind and water on a tiny world.
    const FIRST_FRAME_OFF: f64 = 0.05;
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let mut rig = Rig::new(&cubarium_voxel::Config { width: 48, depth: 16, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut rig, t);
    }
    // The load spans frames (about 40 here), as a large world's does.
    super::super::feed_world::TEST_LOAD_SLICE.store(1024, std::sync::atomic::Ordering::Relaxed);
    let host = host("first-frame");
    host.set_core_only(true);
    host.free_set_size((320, 180));
    let mut hook = host.hook();
    hook.installed(&rig.world, &rig.flora, &rig.fauna, clock(&rig, 0));
    let g = generation(&host);
    assert!(host.shared.pack_side.lock().unwrap().as_ref().is_some_and(|s| s.fed()), "fixture: the world is fed");
    let mut deadline = Deadline::after(Duration::from_secs(60));
    let first = loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        if let Some(f) = std::iter::from_fn(|| host.take_frame()).find(|f| f.free && f.generation == g && f.width == 320) {
            break f;
        }
        assert!(!deadline.passed(), "no free frame of the installed world");
        std::thread::sleep(Duration::from_millis(1));
    };
    // The session's periods go on (paused: the install's own tick posts once), until settled.
    let mut last = None;
    let mut quiet = Instant::now();
    let mut deadline = Deadline::after(Duration::from_secs(60));
    loop {
        hook.period(&rig.world, &rig.flora, &rig.fauna, false, clock(&rig, 0));
        while let Some(f) = host.take_frame() {
            if f.free && f.generation == g && f.width == 320 {
                last = Some(f);
            }
        }
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        let settled = host.shared.sink.lock().unwrap().as_ref().is_some_and(|st| !st.sink.feed_owed() && st.sink.feed_world.as_ref().is_some_and(|f| f.settled()));
        if !settled {
            quiet = Instant::now();
        }
        if last.is_some() && settled && quiet.elapsed() > Duration::from_millis(1000) {
            break;
        }
        assert!(!deadline.passed(), "the GPU world did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
    let last = last.expect("a settled frame");
    let (off, colours) = picture_diff(&first, &last, 24);
    assert!(colours > 16, "fixture: the settled frame draws a world ({colours} colours)");
    assert!(off < FIRST_FRAME_OFF, "the first frame differs from the settled one in {:.1} % of its pixels", off * 100.0);
}

/// POSE-DIFF: **a capture waits out the hardware sun.** A paused still made on a cold shader
/// cache was the sun march's picture, on a warm one the traced sun's (865 pixels of the game
/// view apart), because a capture's warm-up ran out before the hardware sun's pipelines were
/// compiled. [`Hosted::hardware_sun_pending`] is what hosted_pace waits on: with the map
/// shadows asked it is never pending; with the traced sun asked on a device with ray queries
/// it clears within a bounded wait, and once clear the last mesh frame traced its sun in
/// hardware (the picture is the traced one) and it stays clear on a still camera. Rejects an
/// answer that clears while frames still march the sun, or that never clears.
#[test]
fn a_capture_waits_until_the_traced_sun_is_drawn() {
    // As the app and hosted_pace ask (nextest runs each test in its own process).
    #[cfg(feature = "rtx")]
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let _queues = super::super::super::light::preview_queues();
    let gpu = match crate::sink::gpu::open_device() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return;
        }
    };
    let mut world = Rig::new(&cubarium_voxel::Config { width: 32, depth: 16, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut world, t);
    }
    let traced_drawn = |host: &Hosted| {
        host.shared.sink.lock().unwrap().as_ref().is_some_and(|st| st.sink.core.as_ref().is_some_and(|(c, _)| c.hardware_sun_drawn()))
    };
    for (name, shadows) in [("map", cubarium_voxel::registry::SunShadows::Map), ("traced", cubarium_voxel::registry::SunShadows::Traced)] {
        let host = host(&format!("sun-wait-{name}"));
        host.set_core_only(true);
        host.set_sun_shadows(shadows);
        assert!(!host.hardware_sun_pending(), "{name}: pending before any world or camera");
        let mut hook = host.hook();
        hook.installed(&world.world, &world.flora, &world.fauna, clock(&world, 0));
        let traces = shadows == cubarium_voxel::registry::SunShadows::Traced
            && gpu.ray_queries()
            && cubarium_gpu::wgpu_backend::ray_queries_allowed();
        let mut deadline = Deadline::after(Duration::from_secs(240));
        let mut frames = 0u32;
        let mut clear_frames = 0u32;
        loop {
            host.free_set_size((160, 96));
            hook.period(&world.world, &world.flora, &world.fauna, false, clock(&world, 0));
            while let Some(f) = host.take_frame() {
                frames += u32::from(f.free);
            }
            if let Some(e) = host.error() {
                panic!("{name}: the renderer failed: {e}");
            }
            let pending = host.hardware_sun_pending();
            if !traces {
                assert!(!pending, "{name}: pending with no hardware sun asked or possible");
            }
            if frames > 0 && !pending {
                // Clear: the last mesh frame traced the sun when it is asked and possible.
                assert_eq!(traced_drawn(&host), traces, "{name}: clear, but the last frame's sun is not the one asked");
                clear_frames += 1;
                if clear_frames >= 30 {
                    break;
                }
            } else if clear_frames > 0 {
                panic!("{name}: pending again on a still camera over a paused world after {clear_frames} clear looks");
            }
            assert!(!deadline.passed(), "{name}: the sun asked not drawn in 240 s ({frames} free frames)");
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!("{name}: clear after {frames} free frames (hardware sun traced: {traces})");
        #[cfg(feature = "rtx")]
        if shadows == cubarium_voxel::registry::SunShadows::Traced {
            assert!(traces || !gpu.ray_queries(), "the fixture: a ray-query device traces the sun asked");
        }
    }
}
