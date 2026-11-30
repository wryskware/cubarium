//! VRAM-TESTS: independent checks of the VRAM package's three lazily sized items on the core:
//! the extra pass's job room, the motion switch and what the device holds by label.
//!
//! Contract (the package's words): a frame drawn past the job room draws the same picture,
//! byte for byte; the room never exceeds the old fixed room (1.5 jobs a pixel) and follows the
//! job count each frame reads back. The motion is drawn only when asked for; off, nothing
//! else changes; on, the motion is last frame's position minus this one's. Nothing else the
//! device holds moved.
//!
//! Oracles: a second core whose job room is held at the old fixed room (its floor set past
//! any picture's room, so every frame's room is `1.5 px`), drawn through the same frames; the
//! same core with the motion on; the motion's law (zero when still, minus the drag for a 1 px
//! pan); the allocator's own report by label. Never recorded pictures.
//!
//! The bound on a room below a frame's need: the count a frame asked for is copied out as it
//! is submitted and taken at the start of the next mesh frame (`MeshCore` `job_counts`); these
//! tests draw one frame at a time and wait for it, so the count is always back by then. A
//! frame's room is then at least what the previous frame asked (`job_room_independent`'s law),
//! so on a steady view only the first frame after a change (a jump, a resize, a world load, a
//! cap switch, or a shrink followed at once by any of them) may pass its room.
#![forbid(unsafe_code)]

use super::*;
use super::far_split::{BIG, big_world, same_picture};
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::{MESH_4X, Primary, WorkCounts};

fn big_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { width: BIG.0, height: BIG.1, depth: BIG.2, raster_w: BIG.0 * 4, raster_h: 320, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// The big world's floor alone (no pillars): a world load that changes what frames ask for.
fn big_floor() -> Scene {
    let (w, h, d) = BIG;
    let n = (w * h * d) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    for z in 0..d {
        for x in 0..w {
            for (y, m) in [(0, 1u8), (1, 3)] {
                let i = VoxelStaging::index(w, h, x, y, z);
                s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
                s.sky[i] = 0;
            }
        }
    }
    s
}

/// One frame of `size` (the meshes synced first on the mesh primary), its picture and surface.
fn shot_at(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, size: (u32, u32), look: CoreLook) -> Shot {
    if matches!(look.primary, Primary::Mesh { .. }) {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    }
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    Shot { rgba, surface }
}

fn counted_at(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, size: (u32, u32), look: CoreLook) -> (Shot, WorkCounts) {
    core.set_counting(&rig.gpu, true);
    let shot = shot_at(rig, core, scene, view, size, look);
    let counts = core.work_counts(&rig.gpu).expect("work counts");
    core.set_counting(&rig.gpu, false);
    (shot, counts)
}

/// Today's (the old fixed) room for a picture of `size`: 1.5 jobs a pixel, at least 64.
fn fixed_room(size: (u32, u32)) -> u64 {
    (u64::from(size.0) * u64::from(size.1) * 3).div_ceil(2).max(64)
}

fn held(core: &RenderCore) -> u64 {
    core.mesh.as_ref().and_then(|m| m.job_room_held()).expect("the mesh's targets hold a job room")
}

/// The path's bookkeeping across both cores.
struct Path {
    test: RenderCore,
    fixed: RenderCore,
    frames: usize,
    /// Frames the test core drew past its room (it placed fewer jobs than the fixed room did).
    past: Vec<String>,
    /// Frames after a setup's first whose jobs all fit a room under the fixed room.
    fit_under: Vec<String>,
    rooms: Vec<u64>,
}

impl Path {
    /// Draw `n` frames of one setup on both cores. Each frame's picture and surface must be
    /// the fixed room's; the room never exceeds the fixed room; from the setup's second frame
    /// on the test core places every job the fixed room places (or holds the fixed room).
    /// `until_shrink`: draw until the room shrinks instead (at most `n` frames), and say
    /// whether it did.
    fn run(&mut self, rig: &Rig, what: &str, scene: &Scene, view: &CoreView, size: (u32, u32), look: CoreLook, n: usize, until_shrink: bool) -> bool {
        // The fixed room's frame is the same every time for one setup: draw it once.
        let (want, n_want) = counted_at(rig, &mut self.fixed, scene, view, size, look);
        assert_eq!(held(&self.fixed), fixed_room(size), "{what}: the reference's room is not the fixed room");
        for k in 0..n {
            let before = self.test.mesh.as_ref().and_then(|m| m.job_room_held());
            let (got, n_got) = counted_at(rig, &mut self.test, scene, view, size, look);
            self.frames += 1;
            let at = format!("{what}, frame {k}");
            same_picture(&got, &want, &at);
            let room = held(&self.test);
            self.rooms.push(room);
            assert!(room <= fixed_room(size), "{at}: room {room} past the fixed room {}", fixed_room(size));
            assert!(u64::from(n_got.jobs) <= room, "{at}: {} jobs placed in a room of {room}", n_got.jobs);
            let past = n_got.jobs < n_want.jobs && room < fixed_room(size);
            if past {
                self.past.push(format!("{at} (room {room}, {} of {} jobs)", n_got.jobs, n_want.jobs));
            }
            assert!(
                k == 0 || !past,
                "{at}: the room {room} still holds fewer jobs ({}) than the fixed room places ({}) a frame after the count was read back",
                n_got.jobs,
                n_want.jobs
            );
            if k > 0 && room < fixed_room(size) && n_got.jobs > 0 {
                self.fit_under.push(format!("{at} (room {room}, {} jobs)", n_got.jobs));
            }
            if until_shrink && before.is_some_and(|b| room < b) {
                return true;
            }
        }
        false
    }
}

/// **Every frame of a camera path that jumps the extra pass's job count draws the fixed-room
/// picture byte for byte, and only the first frame after a change may pass its room.** The
/// deep pillar world on the mesh primary at 4x, uncapped unless said, the room started at 16
/// jobs. Three views: near and far straight down (next to no jobs, and more than the fixed
/// room), and mid (chosen here among views looking across the world: the first whose
/// jobs fit well under the fixed room, so the room it grows to is under the fixed one). The
/// pictures are 192 x 128, 320 x 224 resized up and 47 x 31 resized down. The path: near; mid; far; near until the room
/// shrinks and at once mid; near until it shrinks and at once mid resized up; far resized down
/// to an odd size; a cap of two texels with classes on, then off, then uncapped; a world load
/// (the floor alone) and back. Each frame is compared with a core holding the old fixed room
/// through the same setups. The counts show the regimes are reached: frames past the room
/// (at the start, and after each shrink-then-jump), frames that fit a grown room under the
/// fixed one, and the room shrinking twice. Rejects a room that does not follow the read-back
/// count (a second frame past it: a count clamped to the room, a count never read, a growth
/// by steps), a regrown buffer the extra pass does not rebind (the picture or a validation
/// error), a shrink that strands a frame's jobs, a room above the old one, and a room kept
/// across a resize at the old picture's size.
#[test]
fn every_frame_of_a_jumping_path_draws_the_fixed_room_picture_and_passes_its_room_at_most_once_a_change() {
    let Some(mut rig) = big_rig() else { return };
    let pillars = big_world();
    let floor = big_floor();
    rig.load(&pillars);
    let down_at = |zoom: f32| move |size| CoreCamera::orthographic([32.0, 2.0, 32.0], 0.0, 90.0, zoom).view(size);
    let near = down_at(8.0);
    let far = down_at(56.0);
    let look = mesh_uncapped();
    // Pictures big enough that a view across the world asks for some jobs but not every pixel's.
    let (pic, up, down) = ((192, 128), (320, 224), (47, 31));
    let mut test = rig.core();
    let mut fixed = rig.core();
    for core in [&mut test, &mut fixed] {
        core.set_shade_cap(ShadeCap::OFF);
        core.set_split_extra(true);
        shot_at(&rig, core, &pillars, &near(pic), pic, look);
    }
    fixed.mesh.as_mut().unwrap().restart_job_room(u64::MAX);
    // The mid view: jobs (in the fixed room) over 64 and at most a third of the fixed room at
    // both picture sizes, so half again them, rounded up to a 4096-job grain, is under it. A
    // straight-down view's jobs go from none to past the fixed room within a few zoom steps
    // (every pixel lists once a texel is under a pixel), so the candidates look across the
    // world: big texels in front, small ones behind.
    let jobs_at = |fixed: &mut RenderCore, cam: &CoreCamera, size| {
        u64::from(counted_at(&rig, fixed, &pillars, &cam.view(size), size, look).1.jobs)
    };
    let mut tried = Vec::new();
    let mid_cam = [(35.0, 20.0), (25.0, 20.0), (45.0, 20.0), (35.0, 15.0), (25.0, 15.0), (35.0, 25.0), (25.0, 30.0), (35.0, 30.0)]
        .into_iter()
        .map(|(pitch, distance)| CoreCamera::perspective([32.0, 2.0, 32.0], 20.0, pitch, 40.0, distance))
        .find(|cam| {
            let (a, b) = (jobs_at(&mut fixed, cam, pic), jobs_at(&mut fixed, cam, up));
            tried.push((cam.pitch_deg, a, b));
            a > 64 && 3 * a + 3 * 4096 <= fixed_room(pic) && 3 * b + 3 * 4096 <= fixed_room(up)
        })
        .unwrap_or_else(|| panic!("no view between near and far: (pitch, jobs at {pic:?}, at {up:?}) {tried:?}"));
    eprintln!("mid view {mid_cam:?}; tried {tried:?}");
    let mid = |size| mid_cam.view(size);
    test.mesh.as_mut().unwrap().restart_job_room(16);
    let mut path = Path { test, fixed, frames: 0, past: Vec::new(), fit_under: Vec::new(), rooms: Vec::new() };
    // The stated quiet window is 120 read-backs; allow two windows and a few frames.
    let quiet = 2 * 120 + 4;

    path.run(&rig, "near, from a room of 16", &pillars, &near(pic), pic, look, 3, false);
    path.run(&rig, "mid", &pillars, &mid(pic), pic, look, 3, false);
    path.run(&rig, "far", &pillars, &far(pic), pic, look, 3, false);
    assert!(path.run(&rig, "near, until it shrinks", &pillars, &near(pic), pic, look, quiet, true), "the room never shrank on the near view");
    path.run(&rig, "mid at once after the shrink", &pillars, &mid(pic), pic, look, 3, false);
    assert!(path.run(&rig, "near again, until it shrinks", &pillars, &near(pic), pic, look, quiet, true), "the room never shrank a second time");
    path.run(&rig, "mid, resized up at once after the shrink", &pillars, &mid(up), up, look, 3, false);
    path.run(&rig, "far, resized up", &pillars, &far(up), up, look, 3, false);
    path.run(&rig, "far, resized down to an odd size", &pillars, &far(down), down, look, 3, false);
    for (what, cap) in [
        ("cap 2, classes on", ShadeCap { texels: 2, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: true }),
        ("cap 2, classes off", ShadeCap { texels: 2, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: false }),
        ("uncapped again", ShadeCap::OFF),
    ] {
        path.test.set_shade_cap(cap);
        path.fixed.set_shade_cap(cap);
        path.run(&rig, what, &pillars, &far(pic), pic, look, 3, false);
    }
    // A world load: the floor alone, then the pillars again (the cores are kept).
    rig.load(&floor);
    path.run(&rig, "the floor alone loaded, far", &floor, &far(pic), pic, look, 3, false);
    path.run(&rig, "the floor alone, mid", &floor, &mid(pic), pic, look, 3, false);
    rig.load(&pillars);
    path.run(&rig, "the pillars loaded again, mid", &pillars, &mid(pic), pic, look, 3, false);
    path.run(&rig, "the pillars, far", &pillars, &far(pic), pic, look, 3, false);

    eprintln!("{} frames; rooms {:?}; past the room: {:#?}; fit under the fixed room: {:#?}", path.frames, path.rooms, path.past, path.fit_under);
    for after in ["mid, frame 0", "mid at once after the shrink, frame 0", "mid, resized up at once after the shrink, frame 0"] {
        assert!(path.past.iter().any(|p| p.starts_with(after)), "{after} did not pass the room: the overflow is idle there");
    }
    for fits in ["mid, frame 1", "mid at once after the shrink, frame 1", "mid, resized up at once after the shrink, frame 1"] {
        assert!(path.fit_under.iter().any(|p| p.starts_with(fits)), "{fits} did not fit a room under the fixed one: the growth's size is not checked");
    }
    rig.no_errors();
}

fn mesh_uncapped() -> CoreLook {
    CoreLook { primary: MESH_4X, aa: Antialias::None, life: false, water: false, ..CoreLook::default() }
}

// --- the motion switch ---------------------------------------------------------------------

/// The motion image's size.
fn motion_size(core: &RenderCore) -> (u32, u32) {
    let t = &core.targets.as_ref().expect("targets").motion.texture;
    (t.width(), t.height())
}

fn motion_passes(core: &RenderCore) -> u64 {
    core.mesh.as_ref().map_or(0, |m| m.motion_passes)
}

/// The pixels a surface covers (kind != 0).
fn surfaced(shot: &Shot) -> Vec<usize> {
    (0..shot.surface.len()).filter(|&p| kind(shot.surface[p]) != 0).collect()
}

/// Every surfaced pixel's motion is `want` within `tol`, and most of the picture is surface.
fn motion_is(rig: &Rig, core: &RenderCore, shot: &Shot, want: [f32; 2], tol: f32, what: &str) {
    let m = motion(&rig.gpu, core);
    let s = surfaced(shot);
    assert!(s.len() * 2 > m.len(), "{what}: little surface in view");
    for p in s {
        assert!(
            (m[p][0] - want[0]).abs() <= tol && (m[p][1] - want[1]).abs() <= tol,
            "{what}: pixel {p} moves {:?}, not {want:?}",
            m[p]
        );
    }
}

/// **With the motion off, every picture size, the least (2 x 2) and odd sizes, draws the
/// picture and surface it draws with the motion on, on the ray and the mesh primary.** Off,
/// the motion image stays one texel at every size (the ray primary still writes through it:
/// its writes past that texel are skipped), the mesh records no motion pass, and no
/// validation error is raised; on, the image follows the picture's size. Rejects an off
/// switch that changes the picture (a pass that read the motion, or a write past the one
/// texel landing somewhere it is read), a motion image left at the picture's size, and a mesh
/// motion pass still recorded with nothing to write.
#[test]
fn with_the_motion_off_every_size_draws_the_picture_drawn_with_it_on() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let cam = CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 50.0, 30.0);
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        let mut off = rig.core();
        let mut on = rig.core();
        on.set_motion(true);
        // The smallest picture either primary draws is 4 pixels: under that its pixel list
        // (16 + 4 px bytes, unchanged by VRAM) is under the 32 bytes its shader binds, a
        // validation error with the motion on or off.
        for size in [(2, 2), (7, 5), (97, 61), PIC, (3, 64)] {
            let at = format!("{what} at {size:?}");
            let a = shot_at(&rig, &mut off, &scene, &cam.view(size), size, look);
            let b = shot_at(&rig, &mut on, &scene, &cam.view(size), size, look);
            same_picture(&a, &b, &at);
            assert_eq!(motion_size(&off), (1, 1), "{at}: off, the motion image is not one texel");
            assert!(off.outputs().expect("outputs").motion.is_none(), "{at}: off, a motion is offered");
            assert_eq!(motion_size(&on), size, "{at}: on, the motion image is not the picture's size");
            assert_eq!(motion_passes(&off), 0, "{at}: off, the mesh recorded a motion pass");
            rig.no_errors();
        }
        if primary != Primary::Ray {
            assert_eq!(motion_passes(&on), 5, "{what}: on, one motion pass a frame");
        }
    }
}

/// **Turned on after the camera moved and the picture was resized while it was off, the
/// first frame's motion is that frame's own (minus its 1 px drag), at the new size; then zero
/// when still and minus the drag again (a pan back reads +1).** On the ray and the mesh primary. The camera pans 4
/// px while the motion is off (3 at one size, then a resize and 1 more), then 1 px on the
/// frame the motion is turned on. Rejects a history kept from when the motion was last on
/// (-5 px or more), one dropped on turning it on (zero), a motion image or mesh group left at
/// the size it had before the resize, and a mesh pass not recorded again once on.
#[test]
fn turned_on_after_moves_and_a_resize_while_off_the_first_motion_is_that_frames_own() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let (a, b) = (PIC, (80, 56));
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        let mut cam = CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 50.0, 30.0);
        let mut core = rig.core();
        core.set_motion(true);
        shot_at(&rig, &mut core, &scene, &cam.view(a), a, look);
        cam.pan_pixels(1.0, 0.0, a);
        let s = shot_at(&rig, &mut core, &scene, &cam.view(a), a, look);
        motion_is(&rig, &core, &s, [-1.0, 0.0], 1e-2, &format!("{what}: on from the start, a 1 px pan"));

        core.set_motion(false);
        for _ in 0..3 {
            cam.pan_pixels(1.0, 0.0, a);
            shot_at(&rig, &mut core, &scene, &cam.view(a), a, look);
        }
        // Resized while off, and one more pan at the new size.
        shot_at(&rig, &mut core, &scene, &cam.view(b), b, look);
        cam.pan_pixels(1.0, 0.0, b);
        shot_at(&rig, &mut core, &scene, &cam.view(b), b, look);
        assert_eq!(motion_size(&core), (1, 1), "{what}: off, the motion image is not one texel");
        let passes = motion_passes(&core);

        core.set_motion(true);
        cam.pan_pixels(1.0, 0.0, b);
        let s = shot_at(&rig, &mut core, &scene, &cam.view(b), b, look);
        assert_eq!(motion_size(&core), b, "{what}: the motion turned on is not the picture's size");
        motion_is(&rig, &core, &s, [-1.0, 0.0], 1e-2, &format!("{what}: the first frame on, a 1 px pan"));
        let s = shot_at(&rig, &mut core, &scene, &cam.view(b), b, look);
        motion_is(&rig, &core, &s, [0.0, 0.0], 1e-3, &format!("{what}: the second frame on, still"));
        cam.pan_pixels(-1.0, 0.0, b);
        let s = shot_at(&rig, &mut core, &scene, &cam.view(b), b, look);
        motion_is(&rig, &core, &s, [1.0, 0.0], 1e-2, &format!("{what}: the third frame on, a 1 px pan back"));
        if primary != Primary::Ray {
            assert_eq!(motion_passes(&core) - passes, 3, "{what}: the mesh's motion pass is not recorded once a frame again");
        }
        rig.no_errors();
    }
}

// --- what the device holds by label --------------------------------------------------------

/// **Nothing the device holds moved but the motion image and the extra pass's jobs.** The
/// old allocation is emulated on the new code with its switches at the old values (the motion
/// on, the job room held at the old fixed room), each configuration on its own device drawing
/// the same frames (the pillar world near, on the mesh 4x and the ray primary, at 640 x 400,
/// where the old room of 384,000 jobs is above the new floor). By the allocator's own report,
/// every label but those two holds the same number of allocations and the same bytes (within
/// an allocation's alignment, 64 KiB); the
/// motion image is the picture's size (8 bytes a texel) in the old and smaller in the new; the
/// old job buffer holds the old room (16 bytes a job) and the new a smaller one. Rejects a
/// change that moved any other allocation (a target remade at another size or format, a
/// buffer leaked a frame). The read-back ring, the third item, is counted in
/// `readback_independent_tests`.
#[test]
fn only_the_motion_image_and_the_job_buffer_differ_from_the_old_allocation() {
    const SIZE: (u32, u32) = (640, 400);
    let report = |old: bool| -> Option<crate::wgpu_backend::memory::MemoryReport> {
        let mut rig = big_rig()?;
        let pillars = big_world();
        rig.load(&pillars);
        let mut core = rig.core();
        core.set_motion(old);
        core.set_shade_cap(ShadeCap::OFF);
        let view = CoreCamera::orthographic([20.0, 4.0, 30.0], 0.0, 90.0, 8.0).view(SIZE);
        let ray = CoreLook { primary: Primary::Ray, ..plain() };
        shot_at(&rig, &mut core, &pillars, &view, SIZE, ray);
        shot_at(&rig, &mut core, &pillars, &view, SIZE, mesh_uncapped());
        if old {
            core.mesh.as_mut().unwrap().restart_job_room(u64::MAX);
        }
        for _ in 0..3 {
            shot_at(&rig, &mut core, &pillars, &view, SIZE, mesh_uncapped());
        }
        rig.no_errors();
        rig.gpu.wait(None, std::time::Duration::from_secs(10)).expect("idle");
        let r = rig.gpu.memory_report().expect("the allocator keeps a report on this backend");
        drop(core);
        Some(r)
    };
    let Some(old) = report(true) else { return };
    let new = report(false).expect("a second device");
    let moved = ["core motion", "mesh extra jobs"];
    let labels: std::collections::BTreeSet<&str> = old.labels.iter().chain(&new.labels).map(|l| l.label.as_str()).collect();
    let mut others = Vec::new();
    for label in labels {
        if moved.contains(&label) {
            continue;
        }
        // The allocator reports each allocation with its alignment within its block, which
        // can move by a few hundred bytes with its neighbours' sizes; a target made at another
        // size or format moves by far more than 64 KiB here (each is over 1 MiB at 640 x 400),
        // and a leaked or missing allocation changes the count.
        let (o, n) = ((old.bytes_of(label), old.count_of(label)), (new.bytes_of(label), new.count_of(label)));
        if o.1 != n.1 || o.0.abs_diff(n.0) > 64 << 10 {
            others.push(format!("{label}: {o:?} -> {n:?}"));
        }
    }
    eprintln!("old:\n{}\nnew:\n{}", old.table(40), new.table(40));
    assert!(others.is_empty(), "other labels moved: {others:#?}");
    let px = u64::from(SIZE.0) * u64::from(SIZE.1);
    assert!(old.bytes_of("core motion") >= 8 * px, "the old motion image is under the picture's size");
    assert!(new.bytes_of("core motion") < old.bytes_of("core motion"), "the motion image did not shrink");
    assert_eq!((old.count_of("core motion"), new.count_of("core motion")), (1, 1));
    assert!(old.bytes_of("mesh extra jobs") >= 16 + 16 * fixed_room(SIZE), "the old job buffer is under the old room");
    assert!(new.bytes_of("mesh extra jobs") < old.bytes_of("mesh extra jobs"), "the job buffer did not shrink");
}
