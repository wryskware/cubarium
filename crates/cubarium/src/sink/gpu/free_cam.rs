//! **RC-GODOT: the app's free camera** (Wrysk, 2026-10-19, roadmap §8 Q9: a Timberborn-style
//! camera in our own renderer). The hosted renderer ([`super::Hosted`]) draws the world
//! through the render core (`cubarium_gpu::wgpu_backend::render_core`) instead of the slab
//! walk while it is on; today's view stays the default.
//!
//! - [`FreeRig`]: the camera the app steers (orbit, tilt, zoom, pan, the max visible level)
//!   and the one drawn, which eases toward it on the frame clock.
//! - [`today_framing`]: the free camera that starts where today's view is looking.
//! - [`Locked`]: the app's default camera (APP-LOCKED-ORTHO): orthographic, from one of four
//!   cardinal sides at the fixed view's elevation or straight down; pan and zoom stay free.
//! - [`VoxelGpuSink::free_frame`]: one free-camera frame, the volume kept current by an
//!   upload-only walk frame ([`cubarium_gpu::voxel::VoxelRenderer::set_upload_only`]).
//! - [`SurfaceHit`]: the render core's surface texel under the cursor, decoded (picking).
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use cubarium_gpu::wgpu_backend::TexelProbe;
use cubarium_gpu::wgpu_backend::finish_aside::{self, FinishAside, FinishMeter, PictureFinish};
use cubarium_gpu::wgpu_backend::memory::{FaultScope, GpuFault};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, Projection, RenderCore, TileBox, horizon::Bend};

use super::super::{SinkTarget, VoxelGpuSink, warm};

/// CAM-COLLIDE: the eye's clearance from the terrain ([`Collide::Clear`]).
#[path = "free_cam_clear.rs"]
pub mod clear;
use clear::{Clearance, EyeTerrain};

/// The free camera's vertical field of view, degrees: the FREE-CAM study's (study choice).
pub const FOV_Y_DEG: f32 = 35.0;
/// How long the drawn orbit camera takes to close most of the way to the asked one, seconds.
/// CAM-TRIAGE (Wrysk 2026-12-10, card 20261210-j9vhs: "Keep a glide but much shorter: everything
/// settles within about 0.2 seconds"): 0.03 s, so a pan, a turn or a wheel notch is within a
/// thousandth of its end 0.2 s after the input stops (it was 0.10 s, which glided 0.6 to 0.8 s).
pub const EASE_S: f32 = 0.03;
/// The drone view keeps the ease its flight was tuned with (DRONE-FEEL, Wrysk 2026-12-09).
pub const DRONE_EASE_S: f32 = 0.10;

/// The default free-camera picture, including the viewer config's sampling defaults and what
/// resolves Smooth's frames (FSR-ON: FSR, as the app draws them, at the default world's voxel
/// size), so a capture tool's picture is the app's.
pub fn app_look() -> CoreLook {
    let cfg = crate::voxel::VoxelConfig::default();
    let light = &cfg.light;
    let mut look = CoreLook::four_samples();
    light.apply_antialiasing(&mut look, light.antialiasing, light.taa_render_ratio);
    light.apply_smooth_resolve(&mut look, light.smooth_resolve, light.fsr_motion, cfg.sim.world.voxel_m as f32);
    look
}

/// Four samples and the hardware sun for the historical capture fixtures.
pub fn traced_four_samples() -> CoreLook {
    CoreLook { sun: sun_path(cubarium_voxel::registry::SunShadows::Traced), ..CoreLook::four_samples() }
}

pub fn sun_path(choice: cubarium_voxel::registry::SunShadows) -> cubarium_gpu::wgpu_backend::render_core::SunPath {
    use cubarium_gpu::wgpu_backend::render_core::SunPath;
    use cubarium_voxel::registry::SunShadows;
    match choice {
        SunShadows::Map => SunPath::FILTERED_MAP,
        SunShadows::Traced => SunPath::HardwarePlantMarch,
    }
}

/// **Study choice (APP-FRAME)**: how the drawn camera keeps its eye above the terrain under
/// it. A free camera can put its eye into a hill, which today's fixed view never could.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Collide {
    /// The eye goes wherever the camera puts it.
    Off,
    /// In perspective, the camera tilts up (focus, turn and distance kept) just far enough
    /// that the eye is `margin` voxels above the highest terrain within a voxel of the column
    /// under it (terrain above the slicer's cut does not count). The asked tilt is kept: the
    /// camera tilts back down by itself once the terrain allows. Orthographic is left alone
    /// (its eye is 600 voxels back, and nothing in front of it is hidden by it).
    Lift { margin: f32 },
    /// **CAM-COLLIDE** (Wrysk, 2026-12-02: "its possible to move the camera into mountains or
    /// mesas; theres no ground collision"): in perspective, the drawn eye stays `clearance`
    /// voxels clear of the terrain in every direction ([`clear`]: water and levels the slicer
    /// hides do not count), however the camera got there. Where the asked camera would put it
    /// nearer, the drawn camera rises straight up, keeping its turn, tilt and distance, just
    /// far enough; pushed sideways into a wall it climbs the wall and goes over the top rather
    /// than jumping, and it comes back down by itself, on the same ease, once the terrain
    /// allows. The asked camera is kept (a pan still holds the ground under the cursor, an
    /// orbit its pivot, while the rise stays the same). Orthographic is left alone.
    Clear { clearance: f32 },
}

/// The free camera's default [`Collide`]: CAM-COLLIDE's clearance, [`clear::EYE_CLEARANCE`]
/// (the wheel's closest zoom, 0.5 m) for every gesture alike. Before: APP-FRAME's lift (the
/// view tilted steeper to keep the eye a voxel over the columns under it).
pub const COLLIDE: Collide = Collide::Clear { clearance: clear::EYE_CLEARANCE };

/// HORIZON: where the torus's fade starts, in map widths, the horizon applied: the steep
/// views' zoom ceiling keeps the frame's ground corners short of it, as before.
fn haze_start_worlds(p: &cubarium_gpu::voxel::VoxelParams) -> f32 {
    let side = p.width.max(p.depth).max(1) as f32;
    let today = (p.torus_haze_start_worlds * side, (p.torus_haze_start_worlds + p.torus_haze_ramp_worlds) * side);
    p.horizon.haze_depths(today).0 / side
}

/// The tilt at or above `cam`'s that keeps its eye clear under `collide`, to about a
/// hundredth of a degree (`ground(x, z)`: the top of column `(x, z)`'s terrain, voxels).
pub fn lifted_pitch(cam: &CoreCamera, collide: Collide, ground: &impl Fn(i32, i32) -> Option<f32>) -> f32 {
    use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MAX;
    let Collide::Lift { margin } = collide else { return cam.pitch_deg };
    if !matches!(cam.projection, Projection::Perspective { .. }) {
        return cam.pitch_deg;
    }
    let cap = cam.slice.map(|l| (l + 1) as f32);
    let clear = |pitch: f32| {
        let mut c = *cam;
        c.pitch_deg = pitch;
        let e = c.eye();
        let (x, z) = (e[0].floor() as i32, e[2].floor() as i32);
        let top = (-1..=1)
            .flat_map(|dz| (-1..=1).map(move |dx| (dx, dz)))
            .filter_map(|(dx, dz)| ground(x + dx, z + dz))
            .map(|g| cap.map_or(g, |c| g.min(c)))
            .fold(None, |m: Option<f32>, g| Some(m.map_or(g, |m| m.max(g))));
        top.is_none_or(|g| e[1] >= g + margin)
    };
    let mut lo = cam.pitch_deg;
    if clear(lo) {
        return lo;
    }
    // Up a degree at a time to the first clear tilt, then halve the step between.
    let mut hi = None;
    while lo < PITCH_MAX {
        let p = (lo + 1.0).min(PITCH_MAX);
        if clear(p) {
            hi = Some(p);
            break;
        }
        lo = p;
    }
    let Some(mut hi) = hi else { return PITCH_MAX };
    for _ in 0..7 {
        let m = 0.5 * (lo + hi);
        if clear(m) { hi = m } else { lo = m }
    }
    hi
}

/// CLOUDS-R2: the furthest zoom keeping perspective camera `cam`'s eye under the cloud layer
/// whose floor is world y `floor`, drawn under `bend` (measured from `cam`'s focus); never
/// under the camera's closest zoom, so a focus already up against the layer keeps today's
/// zoom-in. See `render_core::clouds::under_zoom_max`.
pub fn under_clouds_zoom(cam: &CoreCamera, floor: f32, bend: &Bend) -> f32 {
    cubarium_gpu::wgpu_backend::render_core::clouds::under_zoom_max(cam, floor, bend)
}

/// HORIZON: the lowest the drawn eye of perspective camera `cam` may be. Down to today's lowest
/// tilt ([`PITCH_MIN`](cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN)) the camera
/// orbits its focus as before: `None`, no rule. Tilted further up, the eye stays as high over
/// the focus as it was at that tilt, `zoom sin(PITCH_MIN)`: the
/// view lifts its head instead of swinging the eye down behind and under the ground it orbits
/// (at -10 degrees and the opening's distance of 28 voxels, 4.8 voxels under the focus). The
/// whole camera rises straight up to it, as CAM-COLLIDE's clearance lifts it; the asked camera
/// is kept.
pub fn low_eye_floor(cam: &CoreCamera) -> Option<f32> {
    use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN;
    (cam.pitch_deg < PITCH_MIN).then(|| cam.focus[1] + cam.zoom * PITCH_MIN.to_radians().sin())
}

/// **APP-LOCKED-ORTHO** (Wrysk 2026-10-25: "fixed camera would be fine on square worlds tbh
/// just have to choose one of four cardinals to view from (or above)", "the point isnt just
/// that its fixed, its that its orthographic too"): the app's default camera. Orthographic,
/// turned to one of four cardinal sides at the fixed view's elevation, or looking straight
/// down; a side or top change eases on the frame clock like any other camera move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Locked {
    /// The side looked from: 0 is today's (yaw 0, looking toward +z); each step a quarter
    /// turn toward +x (yaw `90 * side`).
    pub side: u8,
    /// Straight down ([`PITCH_MAX`](cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MAX))
    /// instead of at `elevation_deg`.
    pub top: bool,
    /// The fixed view's elevation, degrees below the horizon (its ray falls `rise` px for each
    /// `s` px of depth: `atan2(rise, s)`).
    pub elevation_deg: f32,
}

impl Locked {
    /// The side nearest `yaw_deg`, at `elevation_deg`, not from the top.
    pub fn nearest(yaw_deg: f32, elevation_deg: f32) -> Locked {
        let side = (yaw_deg / 90.0).round() as i32;
        Locked { side: side.rem_euclid(4) as u8, top: false, elevation_deg }
    }

    pub fn yaw_deg(self) -> f32 {
        f32::from(self.side) * 90.0
    }

    pub fn pitch_deg(self) -> f32 {
        use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_MAX, PITCH_MIN};
        if self.top { PITCH_MAX } else { self.elevation_deg.clamp(PITCH_MIN, PITCH_MAX) }
    }

    /// [`Self::nearest`] of the two long sides only (0 and 2), for a ring
    /// ([`FreeRig::two_sided`]); a tie rounds away from yaw 0 (90 takes side 2, 270 side 0).
    pub fn nearest_long(yaw_deg: f32, elevation_deg: f32) -> Locked {
        let half = (yaw_deg / 180.0).round() as i32;
        Locked { side: (half * 2).rem_euclid(4) as u8, top: false, elevation_deg }
    }

    /// **APP-LOCKED-ORTHO-2**: the tallest picture (orthographic height, voxels) this view may
    /// frame of `world` on a `size` picture: never more than one world across (no lap repeated
    /// side by side), and on a torus, or looking down, never more than one world up the
    /// picture (the ground's run up the picture is the height over `sin(pitch)`). Looking
    /// down at a ring that is the strip's depth: its top fills the picture.
    pub fn zoom_max(self, world: LockedWorld, size: (u32, u32)) -> f32 {
        use cubarium_gpu::wgpu_backend::render_core::camera::{ZOOM_MAX, ZOOM_MIN};
        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let (across, along) = if self.side % 2 == 0 { (world.width, world.depth) } else { (world.depth, world.width) };
        let mut cap = across / aspect;
        if world.torus || self.top {
            cap = cap.min(along * self.pitch_deg().to_radians().sin().max(0.05));
        }
        cap.clamp(ZOOM_MIN, ZOOM_MAX)
    }

    /// The picture a view framed afresh opens at: on a ring its whole width (the fixed view's
    /// scale: the strip's width is the picture's); on a torus [`LOCKED_TORUS_SHARE`] of
    /// [`Self::zoom_max`], well under one world.
    pub fn default_zoom(self, world: LockedWorld, size: (u32, u32)) -> f32 {
        use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;
        let cap = self.zoom_max(world, size);
        if world.torus { (cap * LOCKED_TORUS_SHARE).max(ZOOM_MIN) } else { cap }
    }
}

/// APP-LOCKED-ORTHO-2 (a study choice): the share of the most a locked torus view may frame
/// ([`Locked::zoom_max`]) that it opens at, so the default view is well under one world wide
/// and deep (a 512 torus at 1920x1080: about 213 voxels tall, 5 px a voxel).
pub const LOCKED_TORUS_SHARE: f32 = 0.75;

/// The world a locked view frames, voxels (APP-LOCKED-ORTHO-2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LockedWorld {
    pub width: f32,
    pub height: f32,
    pub depth: f32,
    /// Wraps in z too; a ring's z has walls.
    pub torus: bool,
}

impl LockedWorld {
    pub fn of(p: &cubarium_gpu::voxel::VoxelParams) -> Self {
        Self { width: p.width as f32, height: p.height as f32, depth: p.depth as f32, torus: p.wrap_z }
    }
}

/// **APP-LOCKED-ORTHO-2**: hold an asked locked camera `cam` (looking as `l` says) inside what
/// the locked view may frame of `world`: its picture no taller than [`Locked::zoom_max`];
/// and on a ring, whose z has walls, the picture kept on the strip up and down the screen.
/// While the strip's box (floor to the top of its air, near edge to far) is taller on the
/// picture than the picture, the picture stays inside it; while it is shorter, the strip's
/// near floor edge sits on the picture's bottom edge, so nothing under the world is framed.
/// The focus moves across the view (along the picture's up), so nothing else shifts.
pub fn clamp_locked(cam: &mut CoreCamera, l: Locked, world: LockedWorld, size: (u32, u32)) {
    cam.zoom = cam.zoom.min(l.zoom_max(world, size));
    if world.torus {
        return;
    }
    let (_, _, up) = cubarium_gpu::wgpu_backend::render_core::camera::basis(l.yaw_deg(), l.pitch_deg());
    // Only facing along the ring's depth (sides 0 and 2, or down): x wraps and has no edge.
    if up[0].abs() > 1e-3 {
        return;
    }
    let f = cam.focus;
    let v = |y: f32, z: f32| (y - f[1]) * up[1] + (z - f[2]) * up[2];
    let corners = [v(0.0, 0.0), v(0.0, world.depth), v(world.height, 0.0), v(world.height, world.depth)];
    let lo = corners.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = corners.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let half = cam.zoom * 0.5;
    // How far up the picture to move everything drawn.
    let shift = if hi - lo >= 2.0 * half { 0.0f32.max(half - hi).min(-half - lo) } else { -half - lo };
    for i in 0..3 {
        cam.focus[i] -= shift * up[i];
    }
}

/// The camera the app steers (`target`) and the one drawn (`current`), easing toward it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeRig {
    pub target: CoreCamera,
    pub current: CoreCamera,
    /// Seconds to close `1 - 1/e` of the way; 0 snaps.
    pub ease_s: f32,
    /// The locked view ([`Locked`]), or `None` for the free camera (orbit and tilt free, in
    /// perspective unless asked otherwise).
    pub lock: Option<Locked>,
    /// APP-LOCKED-ORTHO-2: a ring's locked view has its two long sides only (0 and 2; looking
    /// along a ring shows its end, a thin slice); a torus has all four
    /// ([`Self::set_two_sided`]).
    pub two_sided: bool,
    /// The side's picture height while looking down, put back on the way back up.
    side_zoom: Option<f32>,
    /// ORBIT-PIVOT: the point an orbit drag turns about ([`Self::grab`]), on the asked focus's
    /// lap.
    pivot: Option<Pivot>,
    /// CAM: what a pan drag holds under the cursor ([`Self::pan_grab`]).
    pan: Option<PanHold>,
    /// CAM-COLLIDE ([`Collide::Clear`]): what the clearance added to the drawn camera's focus
    /// (and eye), voxels: `current` is the camera eased toward `target` as ever, moved by this.
    offset: [f32; 3],
    /// CAM-COLLIDE: the height the eye was held up to on the last frame, while it was held:
    /// kept while the asked eye stays within a voxel more than the clearance of what held it, so
    /// a camera sliding along a jagged cliff does not bob over and back at every corner.
    held: Option<f32>,
    /// CAM-COLLIDE: the drawn camera this rig last left; a `current` changed since (placed by a
    /// tool or the wheel) carries no offset.
    drawn: Option<CoreCamera>,
    /// HORIZON: the lowest tilt an orbit may ask, degrees below the horizon (negative: above
    /// it); the app's `[light] camera_pitch_min_deg`, taken on each framed frame
    /// ([`Self::advance_framed`]). [`PITCH_MIN`](cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN)
    /// until then, the limit before.
    pub pitch_min: f32,
    /// HORIZON: the bend the land is drawn under (its strength and play area; measured from
    /// whichever focus the camera has, [`Bend::centred`]), so a pan holds the point pressed on
    /// where it is DRAWN under the cursor and an orbit keeps its pivot's pixel. Flat until the
    /// app sets it (`Hosted`, from the frame shown).
    pub bend: Bend,
    /// CLOUDS-R2: the cloud layer's floor (world y) the eye stays under while clouds are drawn
    /// and `[render] clouds_view = "under"` (`Clouds::eye_limit`), and the bend the layer is
    /// drawn under (the frame shown's; [`Self::bend`] is only a gesture's); `None`: no limit.
    /// Set by the app each frame, taken on each framed frame ([`Self::advance_framed`]).
    pub cloud_floor: Option<(f32, Bend)>,
    /// DRONE (Wrysk 2026-12-09, card 20261209-66wk9 A): the camera is flown like a first-person
    /// drone. A turn, dragged or keyed, pivots on the eye, so the view turns in place and the
    /// eye stays put ([`Self::drone_turn`]); the keys fly the eye ([`Self::drone_fly`]); the
    /// focus is held [`DRONE_REACH`] ahead of the eye. Perspective and unlocked only.
    pub drone: bool,
    /// DRONE-THIRD (Wrysk, card 20261209-s5pmk): while flying, the view is the drone's from
    /// behind ([`Self::camera`] is the chase camera [`CHASE_BACK`] behind and [`CHASE_UP`] over
    /// the drone, which is where the first-person eye is: [`Self::drone_at`]). Flying and
    /// turning move the drone exactly as they move the eye in first person. Off: first person.
    pub third: bool,
    /// DRONE-THIRD: the chase camera of the last framed frame, and how far along its boom it
    /// stood (voxels; the terrain pulls it in at once and lets it out eased).
    chase: Option<(CoreCamera, f32)>,
    /// DRONE-ZOOM (Wrysk, card 20261210-xjpuf: entering the drone "changes how the scene is
    /// rendered"): the zooms the asked and the drawn camera had on entering the drone view.
    /// Flying, the world is drawn at the drawn one ([`Self::camera`]: the focus depth, the
    /// view's reach and the bend's centre are the orbit camera's), while the flight keeps its
    /// focus [`DRONE_REACH`] ahead; leaving gives both back ([`Self::set_drone`]).
    drone_from: Option<(f32, f32)>,
}

/// DRONE-THIRD: **the chase camera's place**: [`CHASE_BACK`] voxels behind the drone along its
/// look (2 m) and [`CHASE_UP`] voxels straight up from there (0.5 m), looking along the
/// drone's look tilted [`CHASE_TILT_DEG`] further down, so the whole drone sits a little under
/// the middle of the picture (level, it sat on the bottom edge of the 35° view). Terrain
/// between the drone and that place pulls the camera in along the line toward the drone (the
/// eye's clearance, [`clear::Clearance::reach`]); it never goes through.
pub const CHASE_BACK: f32 = 16.0;
pub const CHASE_UP: f32 = 4.0;
pub const CHASE_TILT_DEG: f32 = 8.0;

/// DRONE: how far ahead of the eye the flown focus is held, voxels. Short, so the focus the
/// flight's limits measure from (the torus's zoom limit, the clouds' and the clearance's) stays
/// with the drone and never reaches past a world's limit. The world is drawn at the zoom the
/// orbit camera had on entering (DRONE-ZOOM, [`FreeRig::camera`]), so the switch changes no
/// picture.
pub const DRONE_REACH: f32 = 48.0;

/// DRONE-ZOOM: `cam` with its eye and look kept and its focus `zoom` ahead of the eye.
fn at_zoom(mut cam: CoreCamera, zoom: f32) -> CoreCamera {
    if cam.zoom != zoom {
        let (eye, f) = (cam.eye(), cam.basis().0);
        cam.zoom = zoom;
        cam.focus = std::array::from_fn(|i| eye[i] + f[i] * zoom);
    }
    cam
}

/// DRONE-ZOOM: `cam` with its eye and look kept and, looking down, its focus no further than
/// where the look meets the world's floor (y = 0): the zoom given back on leaving the drone
/// view, flown low and looking steeply down, would otherwise put the orbit's focus far under
/// the world, and a torus's zoom limit then pulls the eye down to it.
fn at_floor(cam: CoreCamera) -> CoreCamera {
    use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;
    let (eye, f) = (cam.eye(), cam.basis().0);
    if f[1] < 0.0 && eye[1] > 0.0 {
        let reach = (eye[1] / -f[1]).max(ZOOM_MIN);
        if cam.zoom > reach {
            return at_zoom(cam, reach);
        }
    }
    cam
}

/// CAM: a pan drag's hold. `at`: the world point pressed on, kept under the cursor (on the
/// asked focus's lap); `None` when the press found no point (its ray never comes down to the
/// focus's level), and the drag moves the picture by the cursor's moves at the focus instead.
/// `last`: the cursor's picture point at the last move.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PanHold {
    at: Option<[f32; 3]>,
    last: [f32; 2],
}

/// ORBIT-PIVOT: the point an orbit drag turns the camera about, and whether the drag still
/// holds it (`false`: let go; the drawn camera still eases about it until it lands).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pivot {
    at: [f32; 3],
    held: bool,
    /// HORIZON: the world point `at` is the drawn place of (equal when flat).
    world: [f32; 3],
}

impl FreeRig {
    pub fn new(camera: CoreCamera) -> Self {
        Self {
            target: camera,
            current: camera,
            ease_s: EASE_S,
            lock: None,
            two_sided: false,
            side_zoom: None,
            pivot: None,
            pan: None,
            offset: [0.0; 3],
            pitch_min: cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN,
            held: None,
            drawn: None,
            bend: Bend::default(),
            cloud_floor: None,
            drone: false,
            third: false,
            chase: None,
            drone_from: None,
        }
    }

    /// DRONE: fly the camera like a drone (`true`) or orbit it as ever (`false`). Turned on,
    /// each camera keeps its eye and its look and brings its focus in to [`DRONE_REACH`] ahead
    /// of the eye (a nearer one stays); the world is still drawn at the zoom it had
    /// ([`Self::camera`]), so the picture does not change. Turned off, each camera keeps its
    /// eye and its look and takes back the zoom it had on entering, its focus that far out
    /// along the look (DRONE-ZOOM). Refused (returns `false`) while locked or orthographic.
    pub fn set_drone(&mut self, on: bool) -> bool {
        if on && (self.lock.is_some() || !matches!(self.target.projection, Projection::Perspective { .. })) {
            return false;
        }
        if on == self.drone {
            return true;
        }
        self.drone = on;
        // DRONE-THIRD: each flight starts in first person.
        self.set_third_unchecked(false);
        self.ease_s = if on { DRONE_EASE_S } else { EASE_S };
        self.pivot = None;
        self.pan = None;
        let was = self.current;
        if on {
            self.drone_from = Some((self.target.zoom, self.current.zoom));
            for cam in [&mut self.target, &mut self.current] {
                if cam.zoom > DRONE_REACH {
                    *cam = at_zoom(*cam, DRONE_REACH);
                }
            }
        } else if let Some((asked, drawn)) = self.drone_from.take() {
            self.target = at_zoom(self.target, asked);
            self.current = at_floor(at_zoom(self.current, drawn));
        }
        // CAM-COLLIDE: the clearance's offset still applies to the camera it was drawn on.
        if self.drawn == Some(was) {
            self.drawn = Some(self.current);
        }
        if !on {
            // Back to the orbit camera: a look above its lowest tilt comes down to it, turning
            // in place about the eye as the drone did.
            let (eye, lowest) = (self.target.eye(), self.lowest());
            if self.target.pitch_deg < lowest {
                self.target.orbit_about_within(eye, 0.0, 0.0, lowest);
                self.pivot = Some(Pivot { at: eye, held: false, world: eye });
            }
            self.target = at_floor(self.target);
        }
        true
    }

    /// DRONE-THIRD: see the drone from behind (`true`) or fly in first person. Refused (returns
    /// `false`) off drone mode; turning drone mode off goes back to first person.
    pub fn set_third(&mut self, on: bool) -> bool {
        if on && !self.drone {
            return false;
        }
        self.set_third_unchecked(on);
        true
    }

    fn set_third_unchecked(&mut self, on: bool) {
        self.third = on;
        if !on {
            self.chase = None;
        }
    }

    /// DRONE-THIRD: where the drone is drawn and which way it faces (its yaw, degrees), while
    /// the view is in third person: the drawn first-person eye and its look.
    pub fn drone_at(&self) -> Option<([f32; 3], f32)> {
        (self.drone && self.third).then(|| (self.current.eye(), self.current.yaw_deg))
    }

    /// DRONE-THIRD: the chase camera behind the drone drawn as `drone` (the first-person camera),
    /// at most `back` voxels along its boom (`None`: the whole boom), the terrain kept out by
    /// `rule`; and how far along the boom it stands. With no rule, or a drone itself in the
    /// terrain, the boom is not cut.
    pub fn chase_of(drone: &CoreCamera, rule: Option<&Clearance<'_>>, back: Option<f32>) -> (CoreCamera, f32) {
        let (f, _, _) = drone.basis();
        let boom = [-f[0] * CHASE_BACK, -f[1] * CHASE_BACK + CHASE_UP, -f[2] * CHASE_BACK];
        let len = boom.iter().map(|v| v * v).sum::<f32>().sqrt();
        let dir = boom.map(|v| v / len);
        let eye = drone.eye();
        let reach = match rule {
            Some(c) if c.clear(eye) => c.reach(eye, dir, len),
            _ => len,
        };
        let at = back.map_or(reach, |b| b.min(reach));
        let mut cam = *drone;
        for i in 0..3 {
            cam.focus[i] += dir[i] * at;
        }
        // Tilted down about its own eye.
        let eye = cam.eye();
        cam.pitch_deg = (cam.pitch_deg + CHASE_TILT_DEG).min(cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MAX);
        let (f, _, _) = cam.basis();
        cam.focus = std::array::from_fn(|i| eye[i] + f[i] * cam.zoom);
        (cam, at)
    }

    /// DRONE: turn by `dyaw` and tilt by `dpitch` degrees about the asked eye: it stays where it
    /// is and the view turns in place, up to [`PITCH_FLOOR`](cubarium_gpu::wgpu_backend::render_core::camera::PITCH_FLOOR)
    /// above the horizon. The drawn camera eases about the same point, so it turns in place too.
    /// `held`: a drag (kept until let go) rather than the keys' turn (let go once landed).
    pub fn drone_turn(&mut self, dyaw: f32, dpitch: f32, held: bool) {
        use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_FLOOR;
        let eye = self.target.eye();
        self.target.orbit_about_within(eye, dyaw, dpitch, PITCH_FLOOR);
        let held = held || self.pivot.is_some_and(|p| p.held);
        self.pivot = Some(Pivot { at: eye, held, world: eye });
    }

    /// DRONE: fly the asked eye `right` (level, as the camera faces), `up` (straight up) and
    /// `forward` (along the look) voxels. `clear` (CAM-COLLIDE's rule) keeps it out of the
    /// terrain, sliding along what it meets; while clouds are drawn it rises no higher than
    /// a voxel under their floor. Returns how far the eye went, voxels: less than asked where
    /// the ground or the clouds stopped it.
    pub fn drone_fly(&mut self, right: f32, up: f32, forward: f32, clear: Option<&Clearance<'_>>) -> f32 {
        if ![right, up, forward].iter().all(|v| v.is_finite()) {
            return 0.0;
        }
        let (f, r, _) = self.target.basis();
        let from = self.target.eye();
        let mut to: [f32; 3] = std::array::from_fn(|i| from[i] + r[i] * right + f[i] * forward);
        to[1] += up;
        if let Some((floor, _)) = self.cloud_floor {
            to[1] = to[1].min((floor - 1.0).max(from[1]));
        }
        if let Some(c) = clear {
            to = c.sweep(from, to);
        }
        let d: [f32; 3] = std::array::from_fn(|i| to[i] - from[i]);
        for i in 0..3 {
            self.target.focus[i] += d[i];
        }
        if let Some(p) = &mut self.pivot {
            for i in 0..3 {
                p.at[i] += d[i];
                p.world[i] += d[i];
            }
        }
        d.iter().map(|v| v * v).sum::<f32>().sqrt()
    }

    /// A ring's locked view turns between its two long sides only (`true`), a torus's
    /// between all four. Locked on a short side when it becomes two-sided, it turns to the
    /// nearer long one.
    pub fn set_two_sided(&mut self, two: bool) {
        if self.two_sided == two {
            return;
        }
        self.two_sided = two;
        let yaw = self.target.yaw_deg;
        if two && let Some(l) = &mut self.lock && l.side % 2 == 1 {
            l.side = Locked::nearest_long(yaw, l.elevation_deg).side;
        }
        self.aim_lock();
    }

    /// Frame a locked view afresh (APP-LOCKED-ORTHO-2): its default picture
    /// ([`Locked::default_zoom`]), held to the world ([`clamp_locked`]), drawn at once.
    pub fn frame_locked(&mut self, world: LockedWorld, size: (u32, u32)) {
        if let Some(l) = self.lock {
            self.target.zoom = l.default_zoom(world, size);
            clamp_locked(&mut self.target, l, world, size);
            self.current = self.target;
            self.side_zoom = None;
        }
    }

    /// Turn by `dyaw` and tilt by `dpitch` degrees (the core camera holds the tilt in range),
    /// about the focus (the keys' turn). Locked, the camera keeps its side and tilt
    /// ([`Self::turn_side`], [`Self::set_top`]).
    pub fn orbit(&mut self, dyaw: f32, dpitch: f32) {
        if self.drone {
            self.drone_turn(dyaw, dpitch, false);
        } else if self.lock.is_none() {
            let lowest = self.lowest();
            self.target.orbit_within(dyaw, dpitch, lowest);
        }
    }

    /// HORIZON: the lowest tilt an orbit may ask now: [`Self::pitch_min`] in perspective; an
    /// orthographic view keeps today's [`PITCH_MIN`](cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN)
    /// (parallel rays have no horizon: tilted level they see the land side on, from under it
    /// past level).
    pub fn lowest(&self) -> f32 {
        use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN;
        match self.target.projection {
            Projection::Perspective { .. } => self.pitch_min,
            Projection::Orthographic => self.pitch_min.max(PITCH_MIN),
        }
    }

    /// ORBIT-PIVOT: an orbit drag begins about `pivot` (the surface under the cursor as
    /// DRAWN, voxels: HORIZON's bend lowers far land; `None`, sky: about the focus), taken on
    /// the lap nearest the asked focus. Locked: no orbit, no pivot.
    pub fn grab(&mut self, pivot: Option<[f32; 3]>, wraps: impl Into<Wraps>) {
        if self.drone {
            // DRONE: a drag turns about the eye ([`Self::drone_turn`]), never a point pressed on.
            return;
        }
        let wraps = wraps.into();
        let bend = self.bend.centred([self.target.focus[0], self.target.focus[2]]);
        self.pivot = pivot
            .filter(|p| self.lock.is_none() && p.iter().all(|v| v.is_finite()))
            .map(|p| wraps.nearest(self.target.focus, p))
            // CAM-COLLIDE: the eased camera turns about the point that, moved by the clearance's
            // offset, is the one pressed on, so the pressed point holds its pixel in the picture.
            .map(|p| Pivot { at: std::array::from_fn(|i| p[i] - self.clearance_offset()[i]), held: true, world: bend.unbent(p) });
    }

    /// ORBIT-PIVOT: the drag is let go. The drawn camera keeps easing about the pivot until it
    /// lands, so the point stays put on the picture through the last of the ease.
    pub fn let_go(&mut self) {
        if let Some(p) = &mut self.pivot {
            p.held = false;
        }
    }

    /// CAM-COLLIDE: what the clearance adds to the camera eased toward the asked one, voxels
    /// (zero once something else placed the drawn camera).
    pub fn clearance_offset(&self) -> [f32; 3] {
        if self.drawn == Some(self.current) { self.offset } else { [0.0; 3] }
    }

    /// The point the drag holds (`None`: none held, the drag turns about the focus).
    pub fn pivot(&self) -> Option<[f32; 3]> {
        self.pivot.filter(|p| p.held).map(|p| p.at)
    }

    /// ORBIT-PIVOT: an orbit drag's turn, about the pivot it holds ([`Self::grab`]), else as
    /// [`Self::orbit`].
    pub fn drag_orbit(&mut self, dyaw: f32, dpitch: f32) {
        if self.lock.is_some() {
            return;
        }
        if self.drone {
            self.drone_turn(dyaw, dpitch, true);
            return;
        }
        let lowest = self.lowest();
        match self.pivot() {
            Some(p) => {
                let before = self.target.focus;
                self.target.orbit_about_within(p, dyaw, dpitch, lowest);
                // HORIZON: the turn about the drawn pivot moved the focus the bend is measured
                // from, so the pivot's world point is now drawn at another height (a tilt
                // changes its ground distance from the focus; a turn about the upright through
                // it does not). The whole camera follows that height, so the point keeps its
                // pixel; the pivot is where it is now drawn.
                if !self.bend.is_flat()
                    && let Some(pv) = self.pivot.as_mut()
                {
                    let sunk = |f: [f32; 3]| self.bend.centred([f[0], f[2]]).drop_at(pv.world);
                    let lift = sunk(before) - sunk(self.target.focus);
                    if lift.is_finite() {
                        self.target.focus[1] += lift;
                        pv.at[1] += lift;
                    }
                }
            }
            None => self.target.orbit_within(dyaw, dpitch, lowest),
        }
    }

    /// Lock the view (APP-LOCKED-ORTHO): orthographic at once (the picture's height at the
    /// focus kept), then easing to the cardinal side nearest the asked turn, at
    /// `elevation_deg`. Already locked, only the elevation is taken.
    pub fn lock(&mut self, elevation_deg: f32) {
        match &mut self.lock {
            Some(l) => l.elevation_deg = elevation_deg,
            None => {
                // DRONE-ZOOM: leaving the drone view as V does, its zoom given back.
                self.set_drone(false);
                self.pivot = None;
                self.set_perspective(false);
                let near = if self.two_sided { Locked::nearest_long } else { Locked::nearest };
                self.lock = Some(near(self.target.yaw_deg, elevation_deg));
                self.side_zoom = None;
            }
        }
        self.aim_lock();
    }

    /// Free the camera where it is looking: orbit and tilt free again, in perspective when
    /// `perspective` (the picture's height at the focus kept).
    pub fn unlock(&mut self, perspective: bool) {
        if self.lock.take().is_some() {
            self.side_zoom = None;
            self.set_perspective(perspective);
        }
    }

    /// Locked: turn to the side `steps` quarter turns on (positive toward +x), easing the
    /// short way; [`Self::two_sided`], `steps` half turns (the other long side). Free: nothing.
    pub fn turn_side(&mut self, steps: i32) {
        let per = if self.two_sided { 2 } else { 1 };
        if let Some(l) = &mut self.lock {
            l.side = (i32::from(l.side) + steps * per).rem_euclid(4) as u8;
        }
        self.aim_lock();
    }

    /// Locked: look straight down (`true`) or from the side at the fixed view's elevation.
    /// The side's picture height is kept while looking down and put back on the way up (the
    /// view from above may be held smaller: [`Locked::zoom_max`]). Free: nothing.
    pub fn set_top(&mut self, top: bool) {
        if let Some(l) = &mut self.lock {
            match (l.top, top) {
                (false, true) => self.side_zoom = Some(self.target.zoom),
                (true, false) => {
                    if let Some(z) = self.side_zoom.take() {
                        self.target.zoom = z;
                    }
                }
                _ => {}
            }
            l.top = top;
        }
        self.aim_lock();
    }

    /// Point the asked camera where the lock says (the drawn one eases there).
    fn aim_lock(&mut self) {
        if let Some(l) = self.lock {
            self.target.yaw_deg = l.yaw_deg();
            self.target.pitch_deg = l.pitch_deg();
            self.target.projection = Projection::Orthographic;
        }
    }

    /// Zoom by `factor` (under 1 moves in) toward the focus.
    pub fn zoom_by(&mut self, factor: f32) {
        self.target.zoom_by(factor);
    }

    /// A wheel gesture takes over the displayed view, including an unfinished pan
    /// or orbit. Start both ends of the zoom ease on the same ground point. If
    /// several wheel events reach the same picture, accumulate them on the goal.
    #[cfg(test)]
    pub(super) fn zoom_to_ground(&mut self, shown: CoreCamera, depth: f32, factor: f32, wraps: Wraps) {
        use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;
        self.zoom_to_ground_near(shown, depth, factor, wraps, ZOOM_MIN);
    }

    /// [`Self::zoom_to_ground`], zooming in no nearer than `nearest` voxels from the ground
    /// point (CAM-COLLIDE: where the clearance stops the eye on the way in, or
    /// [`ZOOM_MIN`](cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN) from what the
    /// middle shows). Already nearer (the eye in foliage), zooming in leaves it where it is.
    pub(super) fn zoom_to_ground_near(&mut self, mut shown: CoreCamera, depth: f32, factor: f32, wraps: Wraps, nearest: f32) {
        shown.focus = wraps.nearest(self.current.focus, shown.focus);
        let bend = self.bend.centred([shown.focus[0], shown.focus[2]]);
        shown.refocus(depth);
        // HORIZON: the ground the middle shows is DRAWN at the new focus; the focus is the world
        // point it is of. The bend is measured from the focus, so that point is drawn at its own
        // height from now on, and the camera rises with it: it keeps its pixel (the middle).
        let lift = bend.drop_at(shown.focus);
        if lift.is_finite() {
            shown.focus[1] += lift;
        }
        let on_ground = |c: CoreCamera| {
            let p = wraps.nearest(c.focus, shown.focus);
            (0..3).all(|i| (p[i] - c.focus[i]).abs() < 1e-3)
                && (c.yaw_deg - shown.yaw_deg).abs() < 1e-3
                && (c.pitch_deg - shown.pitch_deg).abs() < 1e-3
        };
        // CAM-COLLIDE: a camera the clearance holds up is taken as shown: the picture stays.
        if self.clearance_offset() != [0.0; 3] || !on_ground(self.target) || !on_ground(self.current) {
            self.current = shown;
            self.target = CoreCamera { slice: self.target.slice, ..shown };
            self.offset = [0.0; 3];
            self.held = None;
            self.drawn = Some(shown);
        }
        self.zoom_held(factor, nearest);
    }

    /// ZOOM-LATCH: zoom by `factor` about the focus as it is, coming in no nearer than
    /// `nearest` (a camera already nearer stays where it is): the zoom of a wheel notch whose
    /// anchor an earlier notch of the gesture picked and made the focus
    /// ([`Self::zoom_to_ground_near`]).
    pub(super) fn zoom_held(&mut self, factor: f32, nearest: f32) {
        if factor < 1.0 {
            let floor = nearest.min(self.target.zoom);
            self.target.zoom = (self.target.zoom * factor).max(floor);
        } else {
            self.zoom_by(factor);
        }
    }

    /// A drag of `(dx, dy)` pixels on a `size` picture: the ground at the focus follows the
    /// cursor (a drag with no press point: [`Self::pan_grab`] holds the point pressed on).
    pub fn pan_pixels(&mut self, dx: f32, dy: f32, size: (u32, u32)) {
        self.target.pan_pixels(dx, dy, size);
    }

    /// CAM (Wrysk, 2026-12-01: "panning should feel 1:1 with the mouse movement at all zoom
    /// levels"): a pan drag is pressed at picture point `q` of a `size` picture, over world
    /// point `surface` (what the cursor is over, unbent: HORIZON's [`Bend::unbent`] of the
    /// point drawn there; `None`, sky: where the press's ray meets the level of the drawn
    /// focus as drawn). [`Self::pan_to`] keeps that point under the cursor, at every
    /// zoom and tilt, perspective or orthographic, locked or free.
    pub fn pan_grab(&mut self, q: [f32; 2], surface: Option<[f32; 3]>, size: (u32, u32), wraps: impl Into<Wraps>) {
        self.pan_grab_from(self.camera(), q, surface, size, wraps);
    }

    /// Begin a drag using the camera of the picture handed over to the player.
    pub(super) fn pan_grab_from(&mut self, shown: CoreCamera, q: [f32; 2], surface: Option<[f32; 3]>, size: (u32, u32), wraps: impl Into<Wraps>) {
        let wraps = wraps.into();
        // HORIZON: a sky press holds the point of the focus's level drawn under it.
        let bend = self.bend.centred([shown.focus[0], shown.focus[2]]);
        let at = surface
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .map(|p| wraps.nearest(self.target.focus, p))
            .or_else(|| shown.level_point_bent(q, size, shown.focus[1], bend));
        self.pan = Some(PanHold { at, last: q });
    }

    /// CAM: the pan drag's cursor is at picture point `q` of a `size` picture: the asked focus
    /// moves over its level so the point pressed on is under `q` (the drawn camera eases
    /// there). Where no level move can put it there (the cursor past the horizon), the camera
    /// stays until the cursor comes back. Not grabbed, this grabs at `q` (sky) first.
    pub fn pan_to(&mut self, q: [f32; 2], size: (u32, u32)) {
        if self.pan.is_none() {
            self.pan_grab_from(self.target, q, None, size, Wraps::default());
        }
        let Some(hold) = &mut self.pan else { return };
        let last = std::mem::replace(&mut hold.last, q);
        match hold.at {
            Some(p) => {
                // CAM-COLLIDE: held under the cursor in the picture drawn, which the clearance
                // may hold up off the asked camera.
                let off = self.clearance_offset();
                let mut drawn = self.target;
                drawn.focus = std::array::from_fn(|i| drawn.focus[i] + off[i]);
                if drawn.hold_under_bent(p, q, size, self.bend) {
                    self.target.focus[0] = drawn.focus[0] - off[0];
                    self.target.focus[2] = drawn.focus[2] - off[2];
                }
            }
            None => self.target.pan_pixels(q[0] - last[0], q[1] - last[1], size),
        }
    }

    /// CAM: the ray through the middle of the asked camera's `size` picture (start, unit
    /// direction, reach): where the keys' pan reads the surface it scales by.
    pub fn middle_ray(&self, size: (u32, u32)) -> ([f32; 3], [f32; 3], f32) {
        self.target.ray([size.0 as f32 * 0.5, size.1 as f32 * 0.5], size)
    }

    /// CAM: the pan drag is let go.
    pub fn pan_let_go(&mut self) {
        self.pan = None;
    }

    /// The point a pan drag holds under the cursor (`None`: no drag, or one moving by the
    /// cursor's moves).
    pub fn pan_point(&self) -> Option<[f32; 3]> {
        self.pan.and_then(|h| h.at)
    }

    /// Move the focus `right` and `forward` picture heights (at the focus) over the ground,
    /// as the camera faces.
    pub fn pan_views(&mut self, right: f32, forward: f32) {
        self.pan_views_at(right, forward, None);
    }

    /// Move the focus `right` and `forward` picture heights over the ground, as the camera
    /// faces: the keys' and the screen edge's pan. CAM: a picture height is taken `depth`
    /// voxels in front of the eye (the surface seen at the picture's middle,
    /// [`Self::middle_ray`]), so that ground crosses the picture at the same rate at every
    /// zoom; `None` takes it at the focus.
    pub fn pan_views_at(&mut self, right: f32, forward: f32, depth: Option<f32>) {
        let h = depth.filter(|d| d.is_finite() && *d > 0.0).map_or(self.target.picture_height(), |d| self.target.picture_height_at(d));
        self.target.pan(right * h, forward * h);
    }

    /// Hide everything above `level` (`None`: show all), at once on both cameras.
    pub fn set_slice(&mut self, level: Option<i32>) {
        self.target.set_slice(level);
        self.current.set_slice(level);
    }

    /// CAM-POSE: the orbit camera's pose to keep with a save: the asked camera, as it would be
    /// on leaving the drone view (flying, the drone's look and focus held as [`Self::set_drone`]
    /// leaves them). `None` while locked or orthographic (the locked view is a setting, and its
    /// zoom is a picture height, not an orbit's distance).
    pub fn orbit_pose(&self) -> Option<OrbitPose> {
        let mut rig = *self;
        rig.set_drone(false);
        let c = rig.target;
        if rig.lock.is_some() || !matches!(c.projection, Projection::Perspective { .. }) {
            return None;
        }
        Some(OrbitPose { focus: c.focus, yaw_deg: c.yaw_deg, pitch_deg: c.pitch_deg, zoom: c.zoom, slice: c.slice })
    }
}

/// CAM-POSE (Wrysk 2026-12-10, card 20261210-55wqs: "Open where you left it"): the regular
/// (orbit) camera's pose as a save keeps it beside itself, and a loaded world opens at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitPose {
    /// The point orbited, voxels.
    pub focus: [f32; 3],
    /// Turn and tilt, degrees ([`CoreCamera`]'s).
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    /// The eye's distance from the focus, voxels.
    pub zoom: f32,
    /// The max visible level (`None`: all).
    pub slice: Option<i32>,
}

impl OrbitPose {
    /// The perspective camera this pose asks for in world `p`, or `None` when it does not fit
    /// it: a value not finite, a zoom of zero or less or beyond [`ZOOM_MAX`], a tilt past
    /// straight up or down, or a focus further from the world than the furthest zoom reaches
    /// (under its floor, over its top, or off a ring's walls in z). Every view the game leaves
    /// fits: the wheel may leave the zoom under [`ZOOM_MIN`] (the eye in foliage), and the
    /// focus may hang outside the world's box (the drone view keeps it ahead of the eye, a
    /// pan may carry it past a ring's wall). Where an axis wraps (x always; z on a torus) the
    /// focus is taken to its first lap. The tilt is kept as saved (the rig holds it to its
    /// lowest on the next frame, as for any asked camera); a slice outside the world shows all.
    ///
    /// [`ZOOM_MIN`]: cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN
    /// [`ZOOM_MAX`]: cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MAX
    pub fn camera_in(&self, p: &cubarium_gpu::voxel::VoxelParams) -> Option<CoreCamera> {
        use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_MAX, ZOOM_MAX};
        let finite = self.focus.iter().chain([&self.yaw_deg, &self.pitch_deg, &self.zoom]).all(|v| v.is_finite());
        if !finite || self.zoom <= 0.0 || self.zoom > ZOOM_MAX || !(-PITCH_MAX..=PITCH_MAX).contains(&self.pitch_deg) {
            return None;
        }
        let (w, h, d) = (p.width.max(1) as f32, p.height as f32, p.depth.max(1) as f32);
        let [x, y, z] = self.focus;
        if !(-ZOOM_MAX..=h + ZOOM_MAX).contains(&y) || (!p.wrap_z && !(-ZOOM_MAX..=d + ZOOM_MAX).contains(&z)) {
            return None;
        }
        let focus = [x.rem_euclid(w), y, if p.wrap_z { z.rem_euclid(d) } else { z }];
        let mut c = CoreCamera::perspective(focus, self.yaw_deg.rem_euclid(360.0), self.pitch_deg, FOV_Y_DEG, self.zoom);
        // `perspective` holds the tilt to today's range; a horizon setting may allow lower.
        c.pitch_deg = self.pitch_deg;
        c.zoom = self.zoom;
        c.set_slice(self.slice.filter(|&s| s >= 0 && (s as f32) < h));
        Some(c)
    }
}

impl FreeRig {

    /// Move the asked focus to `focus` (following an animal): x is taken the short way round
    /// a ring `wraps.x` voxels wide, and z the short way too on a torus (`wraps.z`; a bare
    /// width is a ring's).
    pub fn look_at(&mut self, focus: [f32; 3], wraps: impl Into<Wraps>) {
        let wraps = wraps.into();
        // Following holds the focus on the animal: an orbit turns about it, not a pivot.
        self.pivot = None;
        let (dx, dz) = wraps.short(self.target.focus, focus);
        // A ring's z is taken as asked (no lap to choose).
        let z = if wraps.z > 0 { self.target.focus[2] + dz } else { focus[2] };
        self.target.focus = [self.target.focus[0] + dx, focus[1], z];
    }

    /// Ease the drawn camera `dt` seconds toward the asked one, both kept on the world's first
    /// lap (`wraps`: x `width` voxels round, and z on a torus). Returns whether the drawn camera
    /// moved.
    pub fn advance(&mut self, dt: f32, wraps: impl Into<Wraps>) -> bool {
        self.advance_over(dt, wraps, Collide::Off, |_, _| None)
    }

    /// [`Self::advance`] over terrain whose column `(x, z)` tops out at `ground(x, z)`
    /// voxels: the drawn camera eases toward the asked one lifted clear under `collide`, and
    /// is itself kept clear on the way. The asked camera keeps its own tilt.
    /// Under [`Collide::Clear`] every cell under a column's top is terrain ([`clear::Columns`]).
    pub fn advance_over(&mut self, dt: f32, wraps: impl Into<Wraps>, collide: Collide, ground: impl Fn(i32, i32) -> Option<f32>) -> bool {
        let terrain = clear::Columns(&ground);
        self.advance_over_with_limit(dt, wraps.into(), collide, &ground, Some(&terrain), None)
    }

    /// [`Self::advance_over`] over `terrain`'s cells ([`Collide::Clear`]; `ground` is the
    /// column tops for [`Collide::Lift`]).
    pub fn advance_in(&mut self, dt: f32, wraps: impl Into<Wraps>, collide: Collide, ground: impl Fn(i32, i32) -> Option<f32>,
        terrain: Option<&dyn EyeTerrain>) -> bool {
        self.advance_over_with_limit(dt, wraps.into(), collide, &ground, terrain, None)
    }

    /// App framing with the configured torus zoom ceiling, and a locked view held to the
    /// world ([`clamp_locked`], APP-LOCKED-ORTHO-2). Pitch and zoom both ease toward the
    /// limited goal; a pitch input never clamps the drawn zoom at once.
    pub fn advance_over_torus(&mut self, dt: f32, wraps: Wraps, collide: Collide,
        ground: impl Fn(i32, i32) -> Option<f32>, size: (u32, u32), p: &cubarium_gpu::voxel::VoxelParams) -> bool {
        let terrain = clear::Columns(&ground);
        self.advance_over_with_limit(dt, wraps, collide, &ground, Some(&terrain), Some((size, p)))
    }

    /// [`Self::advance_over_torus`] over `terrain`'s cells: the app's frame.
    pub fn advance_framed(&mut self, dt: f32, wraps: Wraps, collide: Collide, ground: impl Fn(i32, i32) -> Option<f32>,
        terrain: Option<&dyn EyeTerrain>, size: (u32, u32), p: &cubarium_gpu::voxel::VoxelParams) -> bool {
        self.advance_over_with_limit(dt, wraps, collide, &ground, terrain, Some((size, p)))
    }

    fn advance_over_with_limit(&mut self, dt: f32, wraps: Wraps, collide: Collide,
        ground: &dyn Fn(i32, i32) -> Option<f32>, terrain: Option<&dyn EyeTerrain>,
        limit: Option<((u32, u32), &cubarium_gpu::voxel::VoxelParams)>) -> bool {
        let before = self.current;
        let k = if self.ease_s <= 0.0 { 1.0 } else { 1.0 - (-dt.max(0.0) / self.ease_s).exp() };
        // CAM-COLLIDE: ease the camera the clearance has not moved, exactly as before; the
        // clearance is put back on after.
        let offset = self.clearance_offset();
        self.held = self.held.filter(|_| self.drawn == Some(self.current));
        self.current.focus = std::array::from_fn(|i| self.current.focus[i] - offset[i]);
        if let Some((_, p)) = limit {
            self.pitch_min = p.camera_pitch_min_deg;
        }
        let mut goal = self.target;
        goal.pitch_deg = lifted_pitch(&goal, collide, &ground);
        if let Some((size, p)) = limit {
            if p.wrap_z {
                goal.clamp_torus_zoom(size, p.width.max(p.depth) as f32, haze_start_worlds(p),
                    p.torus_zoom_low_pitch_deg, p.torus_zoom_steep_pitch_deg, p.torus_zoom_haze_fraction);
                self.target.zoom = goal.zoom;
            }
            if let Some(l) = self.lock {
                clamp_locked(&mut goal, l, LockedWorld::of(p), size);
                self.target.zoom = goal.zoom;
                self.target.focus = goal.focus;
            }
            // CLOUDS-R2: the asked zoom stops where the eye would reach the cloud layer.
            if let Some((floor, bend)) = self.cloud_floor {
                goal.zoom = goal.zoom.min(under_clouds_zoom(&goal, floor, &bend));
                self.target.zoom = goal.zoom;
            }
        }
        // ORBIT-PIVOT: about a pivot, the focus eases as seen from the pivot in the camera's
        // own frame, so a turn about the pivot is drawn as one too (the pivot holds its pixel
        // all through the ease); with nothing else asked this is the plain ease.
        let pivot = self.pivot.filter(|_| self.lock.is_none()).map(|p| p.at);
        let rel = pivot.map(|p| {
            let (t, c) = (goal.focus_from(p), self.current.focus_from(p));
            std::array::from_fn::<f32, 3, _>(|i| c[i] + (t[i] - c[i]) * k)
        });
        let (t, c) = (&goal, &mut self.current);
        for i in 0..3 {
            c.focus[i] += (t.focus[i] - c.focus[i]) * k;
        }
        let dyaw = (t.yaw_deg - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
        c.yaw_deg = (c.yaw_deg + dyaw * k).rem_euclid(360.0);
        c.pitch_deg += (t.pitch_deg - c.pitch_deg) * k;
        if k > 0.0 {
            c.zoom = (c.zoom.ln() + (t.zoom.ln() - c.zoom.ln()) * k).exp();
        }
        if (t.zoom / c.zoom - 1.0).abs() < 1e-4 {
            c.zoom = t.zoom;
        }
        c.projection = t.projection;
        c.slice = t.slice;
        if let Some((size, p)) = limit.filter(|(_, p)| p.wrap_z) {
            let ceiling = |camera: &CoreCamera| camera.torus_zoom_max(size, p.width.max(p.depth) as f32,
                haze_start_worlds(p), p.torus_zoom_low_pitch_deg, p.torus_zoom_steep_pitch_deg,
                p.torus_zoom_haze_fraction);
            // A steepening pitch waits for the eased zoom to fit. Merely easing the
            // two independently can reach a steep view while still far outside its
            // ceiling. Search only between the previous and eased pitches: no jump.
            if c.pitch_deg > before.pitch_deg && c.zoom > ceiling(c) {
                let mut lo = before.pitch_deg;
                let mut hi = c.pitch_deg;
                for _ in 0..24 {
                    let mid = (lo + hi) * 0.5;
                    let trial = CoreCamera { pitch_deg: mid, ..*c };
                    if c.zoom <= ceiling(&trial) { lo = mid } else { hi = mid }
                }
                c.pitch_deg = lo;
            }
        }
        if let (Some(p), Some(rel)) = (pivot, rel) {
            c.set_focus_from(p, rel);
        }
        // CLOUDS-R2: and the drawn camera on the way (a tilt steeper than the eased zoom fits
        // pulls it in at once, as the eye would otherwise rise into the clouds).
        if let (Some((floor, bend)), Some(_)) = (self.cloud_floor, limit) {
            c.zoom = c.zoom.min(under_clouds_zoom(c, floor, &bend).max(cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN));
        }
        // Close enough to land: under a hundredth of a voxel or degree, and of the zoom.
        let near = (0..3).all(|i| (t.focus[i] - c.focus[i]).abs() < 0.01)
            && dyaw.abs() * (1.0 - k) < 0.01
            && (t.pitch_deg - c.pitch_deg).abs() < 0.01
            && (t.zoom / c.zoom - 1.0).abs() < 1e-4;
        if near {
            *c = *t;
            if self.pivot.is_some_and(|p| !p.held) {
                self.pivot = None;
            }
        }
        let c = &mut self.current;
        c.pitch_deg = lifted_pitch(c, collide, &ground);
        self.offset = self.clear_offset(before, offset, k, collide, terrain);
        self.current.focus = std::array::from_fn(|i| self.current.focus[i] + self.offset[i]);
        let mut moved = self.current != before;
        let before_chase = self.chase.map(|(c, _)| c);
        // The drawn focus stays on the first lap and the asked one moves with it, so the
        // ease never runs the long way round (in z too on a torus).
        let shift = self.current.wrap(wraps.x);
        self.target.focus[0] -= shift;
        if let Some(p) = &mut self.pivot {
            p.at[0] -= shift;
        }
        if let Some(p) = self.pan.as_mut().and_then(|h| h.at.as_mut()) {
            p[0] -= shift;
        }
        if wraps.z > 0 {
            let shift = self.current.wrap_depth(wraps.z);
            self.target.focus[2] -= shift;
            if let Some(p) = &mut self.pivot {
                p.at[2] -= shift;
            }
            if let Some(p) = self.pan.as_mut().and_then(|h| h.at.as_mut()) {
                p[2] -= shift;
            }
        }
        self.drawn = Some(self.current);
        // DRONE-THIRD: the chase camera behind the drone drawn now: pulled in at once by terrain
        // in the way, let out eased as the drawn camera is.
        if self.drone && self.third {
            let rule = match collide {
                Collide::Clear { clearance } if clearance > 0.0 => {
                    let top = cubarium_gpu::wgpu_backend::render_core::camera::visible_top(self.current.slice, u32::MAX >> 1);
                    Some(Clearance::new(terrain, clearance, top))
                }
                _ => None,
            };
            let (_, reach) = Self::chase_of(&self.current, rule.as_ref(), None);
            let back = match self.chase {
                Some((_, was)) if was < reach => was + (reach - was) * k,
                _ => reach,
            };
            let chase = Self::chase_of(&self.current, rule.as_ref(), Some(back));
            self.chase = Some(chase);
            moved |= before_chase != Some(chase.0);
        }
        moved
    }

    /// CAM-COLLIDE: what the clearance adds to the eased camera `self.current` this frame, the
    /// drawn camera having been `before` with `offset` added. The offset eases toward the
    /// straight rise the eased eye needs ([`Clearance::rise`]; the height held last frame kept
    /// while the eye stays within a voxel more than the clearance of what held it), and the
    /// drawn eye goes there from where it was by [`Clearance::sweep`]: never into terrain,
    /// climbing what it is pushed against. Not [`Collide::Clear`], or orthographic, or locked:
    /// the offset eases away, no rule.
    fn clear_offset(&mut self, before: CoreCamera, offset: [f32; 3], k: f32, collide: Collide, terrain: Option<&dyn EyeTerrain>) -> [f32; 3] {
        let eased = self.current;
        let perspective = matches!(eased.projection, Projection::Perspective { .. });
        let half = match collide {
            Collide::Clear { clearance } if perspective && self.lock.is_none() && clearance > 0.0 => clearance,
            _ => {
                self.held = None;
                let o = offset.map(|v| v * (1.0 - k));
                return if o.iter().all(|v| v.abs() < 1e-3) { [0.0; 3] } else { o };
            }
        };
        let top = cubarium_gpu::wgpu_backend::render_core::camera::visible_top(eased.slice, u32::MAX >> 1);
        let rule = Clearance::new(terrain, half, top);
        let base = eased.eye();
        // Where the eased eye must be lifted to; a voxel's more room across keeps last frame's.
        let wide = Clearance { across: half + 1.0, ..rule };
        let need = rule.rise(base);
        let height = match self.held {
            Some(h) => need.max(wide.rise(base).min(h)),
            None => need,
        };
        self.held = (height > base[1] + 1e-4).then_some(height);
        // HORIZON's floor keeps an orbit's eye from swinging down behind its focus; a drone's
        // eye stays where it was flown, whatever it looks at (DRONE).
        let floor = if self.drone { None } else { low_eye_floor(&eased) };
        let height = floor.map_or(height, |floor| height.max(floor));
        let want = [offset[0] * (1.0 - k), offset[1] + (height - base[1] - offset[1]) * k, offset[2] * (1.0 - k)];
        let to = std::array::from_fn(|i| base[i] + want[i]);
        let at = rule.sweep(before.eye(), to);
        let o: [f32; 3] = std::array::from_fn(|i| at[i] - base[i]);
        // Under a thousandth of a voxel is none (the box's own touch tolerance): far from the
        // origin an `f32` eye cannot hold a smaller offset, and would keep a rounding's worth.
        if o.iter().all(|v| v.abs() < 1e-3) { [0.0; 3] } else { o }
    }

    /// Draw in perspective (the FREE-CAM study's, at [`FOV_Y_DEG`]) or orthographic, the
    /// picture at the focus kept the same height.
    pub fn set_perspective(&mut self, perspective: bool) {
        if !perspective {
            self.set_drone(false);
        }
        for c in [&mut self.target, &mut self.current] {
            let h = c.picture_height();
            let th = (FOV_Y_DEG.to_radians() * 0.5).tan();
            match (c.projection, perspective) {
                (Projection::Orthographic, true) => {
                    c.projection = Projection::Perspective { fov_y_deg: FOV_Y_DEG };
                    c.zoom = h / (2.0 * th);
                }
                (Projection::Perspective { .. }, false) => {
                    c.projection = Projection::Orthographic;
                    c.zoom = h;
                    // HORIZON: no orthographic view looks above today's lowest tilt.
                    c.pitch_deg = c.pitch_deg.max(cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN);
                }
                _ => {}
            }
            c.zoom_by(1.0);
        }
    }

    /// The camera drawn: DRONE-THIRD's chase camera while the drone is seen from behind (once
    /// a framed frame has placed it), else the eased camera. Flying, its focus is the drawn
    /// zoom the drone view was entered at ahead of its eye (DRONE-ZOOM), so the world is drawn
    /// as the orbit camera drew it: the same focus depth (the haze, the glow's size, the clouds'
    /// rows, the fine models' and meadow's view), the same reach and the same bend.
    pub fn camera(&self) -> CoreCamera {
        let cam = match self.chase {
            Some((c, _)) if self.drone && self.third => c,
            _ => self.current,
        };
        match self.drone_from {
            Some((_, drawn)) if self.drone => at_zoom(cam, drawn),
            _ => cam,
        }
    }
}

/// The next max visible level from `slice` by `steps` (positive shows more), in a world
/// whose highest solid level is `top`: a first step down from showing everything cuts the
/// highest solid level, and stepping up past it shows everything again.
pub fn step_slice(slice: Option<i32>, steps: i32, top: i32) -> Option<i32> {
    // A cut above the top (set directly, or the world's top fell) steps from the top.
    let from = slice.unwrap_or(top).min(top);
    let next = from + steps;
    if next >= top { None } else { Some(next.max(0)) }
}

/// The free camera that starts where today's view looks: at the ground under the middle of
/// the picture (`centre`, baseline raster pixels of a renderer at `s` px a voxel, `rise` a
/// voxel of depth, rows from `base`), turned as today's camera (yaw 0), tilted `tilt_deg`,
/// with `across` voxels across a `size` picture at the focus. `ground_z` is the depth at
/// which today's ray through the middle meets the terrain (`None`: the strip's middle,
/// `depth / 2`).
#[allow(clippy::too_many_arguments)]
pub fn today_framing(
    s: u32,
    rise: u32,
    base: i32,
    centre: [f32; 2],
    ground_z: Option<f32>,
    depth: u32,
    tilt_deg: f32,
    across: f32,
    size: (u32, u32),
) -> CoreCamera {
    let s_f = s.max(1) as f32;
    let x = centre[0] / s_f;
    let y0 = (base as f32 - centre[1]) / s_f;
    let z = ground_z.filter(|z| z.is_finite()).unwrap_or(depth as f32 * 0.5);
    let focus = [x, (y0 - rise as f32 / s_f * z).max(0.0), z];
    CoreCamera::framing(focus, 0.0, tilt_deg, FOV_Y_DEG, across.max(1.0), size)
}

/// **Which ways the world repeats, voxels** (WRAP-APP): `x` round on every world, `z` round on
/// a torus and 0 on a ring (its z has walls). A bare `u32` is a ring that wide, as the free
/// camera took before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wraps {
    pub x: u32,
    pub z: u32,
}

impl From<u32> for Wraps {
    fn from(width: u32) -> Wraps {
        Wraps { x: width, z: 0 }
    }
}

impl Wraps {
    /// A world `width × depth` that wraps in z when `wrap_z` (a torus).
    pub fn of(width: u32, depth: u32, wrap_z: bool) -> Wraps {
        Wraps { x: width, z: if wrap_z { depth } else { 0 } }
    }

    /// `to - from` in x and z, voxels, each the short way round where its axis repeats (the
    /// nearest lap of `to` as seen from `from`).
    pub fn short(self, from: [f32; 3], to: [f32; 3]) -> (f32, f32) {
        let fold = |d: f32, n: u32| {
            if n == 0 {
                return d;
            }
            let n = n as f32;
            d - n * (d / n).round()
        };
        (fold(to[0] - from[0], self.x.max(1)), fold(to[2] - from[2], self.z))
    }

    /// `p` moved by whole laps to the copy nearest `near` (x always, z on a torus). On a ring
    /// this is the free camera's old `near + dx - w · round(dx / w)` in x, term for term, and `p`'s
    /// own z.
    pub fn nearest(self, near: [f32; 3], p: [f32; 3]) -> [f32; 3] {
        let lap = |a: f32, b: f32, n: u32| {
            let (n, d) = (n as f32, b - a);
            a + d - n * (d / n).round()
        };
        [lap(near[0], p[0], self.x.max(1)), p[1], if self.z > 0 { lap(near[2], p[2], self.z) } else { p[2] }]
    }
}

/// ORBIT-PIVOT: how far, picture pixels (each axis), the newest pick may be from an orbit
/// drag's press pixel and still name its pivot (a routine choice: the cursor at rest reads
/// its own pixel; a pixel or two of drift moves the pivot by as little on the picture).
pub const PIVOT_SLOP_PX: u32 = 2;

/// ORBIT-PIVOT: how long, seconds, an orbit drag holds its turn back for a pick at its press
/// pixel before it turns about the focus instead (a routine choice: a pick lands a frame or
/// two after the cursor's move, well inside this at 20 fps or better).
pub const PIVOT_WAIT_S: f32 = 0.25;

/// ORBIT-PIVOT: the surface point a pick read: along pixel `at`'s ray (through its centre) of
/// `cam` drawn at `size`, at view depth `depth` voxels (from the eye in perspective, the ray
/// plane orthographic: `shaders/rcore.wgsl`'s depth). `None` for a depth no surface has.
pub fn surface_point(cam: &CoreCamera, size: (u32, u32), at: (u32, u32), depth: f32) -> Option<[f32; 3]> {
    if !depth.is_finite() || depth <= 0.0 {
        return None;
    }
    let view = cam.view(size);
    let (o, d) = view.rays.at([at.0 as f32 + 0.5, at.1 as f32 + 0.5]);
    let along: f32 = (0..3).map(|i| d[i] * view.forward[i]).sum();
    if along <= 1e-6 {
        return None;
    }
    let t = depth / along;
    let p = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
    p.iter().all(|v| v.is_finite()).then_some(p)
}

/// The render core's surface texel (`shaders/rcore.wgsl` documents it), decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHit {
    /// The cell, voxels (x on the ring's first lap).
    pub cell: [u32; 3],
    /// 0 −z front, 1 +y top, 2 +z back, 3 −x, 4 +x, 5 −y bottom.
    pub face: u32,
    /// 1 terrain, 2 a stamped plant or animal cell, 3 an animal the figure pass drew
    /// (`cell` then holds its index in the frame's figures: [`Self::figure`]).
    pub kind: u32,
    /// The terrain material (kind 1; 0 for kind 2, whose bits there hold the slot).
    pub material: u32,
    /// View depth, voxels.
    pub depth: f32,
    /// RF-SWITCH 3: a plant cell the plant pass drew from the GPU instances (kind 2): its
    /// instance slot (`life_feed::plant_pick_slot`), which the GPU world's slot table names
    /// the stand of.
    pub plant_slot: Option<u32>,
}

impl SurfaceHit {
    /// `None` for sky.
    pub fn decode(t: [u32; 4]) -> Option<Self> {
        let kind = (t[1] >> 11) & 3;
        let face = t[1] & 7;
        if kind == 0 || face == 7 {
            return None;
        }
        Some(Self {
            cell: [t[0] & 0xFFF, (t[0] >> 12) & 0x1FF, t[0] >> 21],
            face,
            kind,
            material: if kind == 2 { 0 } else { (t[1] >> 13) & 3 },
            depth: f32::from_bits(t[2]),
            plant_slot: cubarium_gpu::wgpu_backend::life_feed::plant_pick_slot(t),
        })
    }

    /// FIGURE-PICK: for a texel the figure pass wrote (kind 3: the figure nearest the camera
    /// that covers at least half the pixel, terrain and plants in front of it hiding it),
    /// the figure's index in its frame's `FigureFrame::figures` (the texel's x word).
    pub fn figure(&self) -> Option<usize> {
        (self.kind == 3).then(|| (self.cell[0] | self.cell[1] << 12 | self.cell[2] << 21) as usize)
    }
}

/// One free-camera frame.
pub struct FreeFrame {
    /// `size.0 · size.1 · 4` sRGB RGBA bytes.
    pub rgba: Vec<u8>,
    pub size: (u32, u32),
    /// The core's passes, GPU ms.
    pub times: Option<CoreTimes>,
    /// Whether an upload-only walk frame ran first (the world changed).
    pub uploaded: bool,
    /// Wall time on the calling thread: upload, core, read-back, ms.
    pub wall_ms: f64,
    /// LIVE-WARM-2: where that wall went: the submit's parts, and the wait for the frame and
    /// its read-back (ms), and the device waits counted in it ([`cubarium_gpu::Gpu::waits`]).
    pub cpu: FreeCpu,
    pub poll_ms: f64,
    pub waits: u64,
}

/// **LIVE-WARM-2: a free frame's submit on the CPU**, ms (`Instant` timers on the calling
/// thread): the upload-only walk frame, the fine pass's instances and poses
/// (`prepare_fine`), the core's recording (the fine pass's prepare inside it, [`Self::fine`]),
/// the submission, and the whole submit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeCpu {
    pub uploads_ms: f64,
    /// PIC-SHAPES: within `uploads_ms`, the walk renderer's upload-only record, and the GPU
    /// world's frame (its own submission included).
    pub upload_record_ms: f64,
    pub feed_ms: f64,
    pub prepare_fine_ms: f64,
    /// PIC-FINE: time in the fine models (instances, poses, cover puts). A helper's vine
    /// selection can overlap it. The rest of `prepare_fine_ms` includes only uncovered vine work.
    pub fine_models_ms: f64,
    pub record_ms: f64,
    /// TRACED-PACE: within `record_ms`, the mesh inputs (remeshes queued, hidden cells) before
    /// the core records, and the core's hardware sun step (its structures' sync) inside it.
    pub inputs_ms: f64,
    pub sun_ms: f64,
    pub submit_ms: f64,
    pub total_ms: f64,
    pub fine: Option<cubarium_gpu::wgpu_backend::render_core::FineCpu>,
    /// VINE-ASIDE (the vines chosen on the lister; zero on this thread's path): within
    /// `prepare_fine_ms`, applying the lister's picks (records, writes, copies set), the
    /// drawn pick's age, and the wait for a pick this picture could not draw without.
    pub vine_apply_ms: f64,
    pub vine_plan_age_ms: f64,
    pub vine_wait_ms: f64,
    /// FINE-ASIDE: the fine models' static list made on the lister: its age, this picture's
    /// install, dynamic list and wait (`None`: made on this thread).
    pub fine_aside: Option<cubarium_gpu::wgpu_backend::render_core::fine::aside::AsideMeter>,
    /// FINISH-ASIDE: the picture's encoders finished by the helpers and by this thread, this
    /// thread's waits for the helpers, and each helper finish's duration.
    pub finish: FinishMeter,
}

/// Free-camera frames read back at once (APP-FRAME): frame N maps while N+1 draws, one
/// frame of latency.
pub const FREE_RING: usize = 2;

/// One cursor and one centre texel per frame, plus two between-frame cursor picks.
const PROBE_SLOTS: usize = 2 * FREE_RING + 2;

enum ProbeKind {
    Cursor(u64, ProbeAt),
    Middle,
}

/// What a free frame's pick reads (ASTRA D4): the picture pixel under the cursor, the pick
/// radius, and the camera and picture size the frame is drawn with, handed back with the
/// surface texel ([`VoxelGpuSink::free_picks`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeAt {
    pub at: (u32, u32),
    pub radius: f32,
    pub cam: CoreCamera,
    pub size: (u32, u32),
}

/// The free camera's frames in flight (APP-FRAME): an asynchronous read-back ring at the
/// picture's size, each frame's `M` (what the caller hands over with it), and the GPU
/// work of the last upload-only walk frame.
pub struct FreeFlight<M> {
    ring: Option<(cubarium_gpu::wgpu_backend::ReadbackRing, (u32, u32), wgpu::TextureFormat)>,
    /// Each frame's tag, submit time, whether it drew the mesh primary, and its `M`.
    flight: VecDeque<(u64, Instant, bool, M)>,
    next: u64,
    /// Set when the last upload-only walk frame's work has finished on the GPU: its
    /// upload slot is free again for the next one.
    upload_done: Option<Arc<AtomicBool>>,
    /// The content version the render core's bricks were brought to by this flight's
    /// uploads (`None`: unknown, the next upload rebuilds them whole).
    bricks_at: Option<u64>,
    /// RB-UNTANGLE-4: an upload went up with no frame drawn after it (the frame was withheld):
    /// the core's bricks are rebuilt whole at the next frame drawn.
    bricks_owed: bool,
    /// ASTRA D4: where each frame submitted from now on reads its surface texel (the pick
    /// under the cursor), in the frame's own submission; the probes in flight (each with its
    /// frame's tag), those read back whose frame is not handed over yet, and the newest tag
    /// handed over. Each probe also carries its serial: those below `pick_floor` were
    /// forgotten ([`FreeFlight::forget_picks`]) and hand nothing back.
    probe: Option<ProbeAt>,
    probes: Option<TexelProbe<(u64, ProbeKind)>>,
    /// The hosted perspective view also reads its centre, independently of the cursor.
    pub(super) probe_middle: bool,
    middle_hits: VecDeque<(u64, Option<SurfaceHit>)>,
    picked: VecDeque<(u64, ProbeAt, Option<SurfaceHit>)>,
    delivered: Option<u64>,
    probe_serial: u64,
    pick_floor: u64,
    /// FREE-CAM-OOM: how its frames fit the device's memory.
    pub fit: FreeFit,
    /// FRAME-HANDOFF: where its frames go instead of being read back.
    handoff: Option<Arc<dyn cubarium_gpu::handoff::FrameHandoff>>,
    /// FINISH-ASIDE: the helpers its pictures' encoders are finished on.
    aside: Aside,
}

/// FINISH-ASIDE: a flight's finish helpers: none (`CUBARIUM_FINISH_ASIDE=0`, every finish on
/// the picture thread as before), wanted (started by its next picture, on the picture thread,
/// whose CPUs they keep), or running (stopped and joined when the flight is dropped).
enum Aside {
    Off,
    Wanted,
    On(FinishAside),
}

impl<M> Default for FreeFlight<M> {
    fn default() -> Self {
        Self {
            ring: None,
            flight: VecDeque::new(),
            next: 0,
            upload_done: None,
            bricks_at: None,
            bricks_owed: false,
            probe: None,
            probes: None,
            probe_middle: false,
            middle_hits: VecDeque::new(),
            picked: VecDeque::new(),
            delivered: None,
            probe_serial: 0,
            pick_floor: 0,
            fit: FreeFit::default(),
            handoff: None,
            aside: if finish_aside::switched_on() { Aside::Wanted } else { Aside::Off },
        }
    }
}

impl<M> FreeFlight<M> {
    pub(super) fn next_tag(&self) -> u64 {
        self.next
    }

    /// FINISH-ASIDE: finish this flight's pictures' encoders on helpers (started by the next
    /// picture) or all on the picture thread (helpers running are stopped and joined).
    pub fn set_finish_aside(&mut self, on: bool) {
        self.aside = if on { Aside::Wanted } else { Aside::Off };
    }

    /// FINISH-ASIDE: the helpers running for this flight (tests).
    pub fn finish_helpers(&self) -> usize {
        match &self.aside {
            Aside::On(a) => a.helpers(),
            _ => 0,
        }
    }

    /// FINISH-ASIDE: stop this flight's helpers and join them, keeping it finishing aside:
    /// its pictures then finish on the picture thread (as with a helper gone; tests).
    pub fn stop_finish_helpers(&self) {
        if let Aside::On(a) = &self.aside {
            a.stop();
        }
    }

    /// FINISH-ASIDE: the picture's finishing (its helpers started here, by the picture thread).
    fn picture_finish(&mut self, gpu: &cubarium_gpu::Gpu) -> PictureFinish {
        if matches!(self.aside, Aside::Wanted) {
            self.aside = Aside::On(FinishAside::spawn(&gpu.device, finish_aside::HELPERS));
        }
        PictureFinish::new(match &self.aside {
            Aside::On(a) => Some(a.clone()),
            _ => None,
        })
    }

    /// Frames submitted and not yet handed back.
    pub fn in_flight(&self) -> usize {
        self.flight.len()
    }

    /// PRESENT-PACE: the oldest frame in flight, its tag and submission (`None`: none).
    pub fn oldest(&self) -> Option<(u64, wgpu::SubmissionIndex)> {
        self.ring.as_ref()?.0.oldest()
    }

    /// Whether the last upload-only walk frame has finished (or there was none).
    fn upload_free(&self) -> bool {
        self.upload_done.as_ref().is_none_or(|d| d.load(Ordering::Acquire))
    }

    /// Tests: the last upload still running on the GPU (`true`) or done (`false`): a busy
    /// upload slot refuses the next upload.
    #[cfg(test)]
    pub(crate) fn hold_upload(&mut self, busy: bool) {
        self.upload_done = Some(Arc::new(AtomicBool::new(!busy)));
    }

    /// Forget which version the bricks are at: the next upload rebuilds them whole (the walk
    /// drew in between, or the world was replaced).
    pub fn forget_uploads(&mut self) {
        self.bricks_at = None;
    }

    /// Where the frames submitted from now on read their pick (`None`: no pick).
    pub fn set_probe(&mut self, probe: Option<ProbeAt>) {
        self.probe = probe;
    }

    /// Whether the surface buffer actually contains geometry at the middle of the
    /// last delivered frame. A ray can meet a lap that the renderer culled.
    pub(super) fn middle_visible(&self) -> bool {
        self.middle_hit().is_some()
    }

    /// CAM-COLLIDE: what the middle of the last delivered frame shows (`None`: nothing, or
    /// not read back).
    pub(super) fn middle_hit(&self) -> Option<SurfaceHit> {
        self.middle_hits.iter().find(|&&(tag, _)| self.delivered == Some(tag)).and_then(|&(_, hit)| hit)
    }

    /// FRAME-HANDOFF: hand the frames submitted from now on over through `handoff`.
    pub fn set_handoff(&mut self, handoff: Option<Arc<dyn cubarium_gpu::handoff::FrameHandoff>>) {
        self.handoff = handoff;
    }

    /// Forget every pick taken so far, in flight or read back: none of them is handed back
    /// (the pointer left the picture or was cleared, so their positions are stale).
    pub fn forget_picks(&mut self) {
        self.pick_floor = self.probe_serial;
        self.picked.clear();
    }
}

/// FREE-CAM-OOM: the picture scales tried after an allocation failure, largest first (each
/// side times this; the app stretches the picture over the view).
pub const FIT_SCALES: [f32; 4] = [0.75, 0.5, 1.0 / 3.0, 0.25];

/// The steps of [`FreeFit`]: full settings, the plants' job room halved, plants without
/// supersampling, each of [`FIT_SCALES`] (plants without supersampling too), then nothing.
pub const FIT_STEPS: usize = 3 + FIT_SCALES.len() + 1;

/// The last step of [`FreeFit`]: nothing drawn.
const FIT_NOTHING: usize = FIT_STEPS - 1;

pub use crate::voxel::FitSchedule;

/// VRAM-FIT: what the player is told of the fit's step (the app shows a notice for all but
/// [`FitNotice::Full`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitNotice {
    /// Full settings, or the halved plant job room (the same picture).
    Full = 0,
    /// The plants without supersampling, at the full size.
    LowerQuality = 1,
    /// A smaller picture stretched over the view.
    LowerResolution = 2,
    /// Nothing drawn: the last picture stays while the fit retries.
    Nothing = 3,
}

/// **FREE-CAM-OOM / VRAM-FIT: how the free camera fits the device's memory.** A frame whose
/// allocations fail (out of memory, or anything else its recording raised) is not submitted:
/// the core's targets made for it are dropped, the frames in flight are let finish so those
/// images are really freed, and the next frame tries again. A step down is earned:
/// [`FitSchedule::strikes`] faults at one step, each tried again after the freeing (a
/// burst of faults inside one frame is one fault), before the next step is tried:
///
/// 1. the configured settings at the asked size (the normal case: the picture unchanged);
/// 2. the plants' job room halved (two jobs a pixel, same picture and supersampling,
///    slower where dense plants overflow the pool);
/// 3. the plants' visibility without supersampling (their edges stepped at the picture's
///    pixels instead of antialiased 2x2);
/// 4. the picture drawn at 3/4, 1/2, 1/3, then 1/4 of each side, plants as in 3 (softer:
///    the app stretches it over the view);
/// 5. nothing: no frame is drawn and the last one shown stays.
///
/// **No step is final.** After a step down the fit tries one step back up after
/// [`FitSchedule::retry_s`], first asking the device for the room the step adds (a cheap
/// allocation, no frame lost when there is none); a try that fails doubles the wait up to
/// [`FitSchedule::retry_max_s`], one that draws is kept and the next try up follows, so
/// the picture comes back, smallest first, and climbs to full quality as memory frees.
/// A new size starts again at step 1, skipping the steps that failed at as many pixels or
/// fewer within [`FitSchedule::forget_s`]. [`FreeFit::reset`] (the free camera put away)
/// forgets what failed. RESOLVE-FIT: so does a change of sampling ([`FreeFit::set_sampling`]:
/// the antialiasing choice or the render scale): what was learned under one says nothing of
/// the memory another needs, so the fit starts afresh at full quality for the new one. Under
/// single-sample plants the two plant steps change nothing ([`FreeFit::pointless`]): a step
/// down passes over them in one move and a climb back skips them; they are never remembered
/// as failing, and one drawn before the plants became single-sample is the full picture
/// (step 1). Its log lines ([`FreeFit::take_notes`]): the first fault of an
/// episode, each step change and each recovery.
#[derive(Clone, Debug, Default)]
pub struct FreeFit {
    asked: Option<(u32, u32)>,
    /// The step earned: drawing, or [`FIT_NOTHING`].
    step: usize,
    /// Faults at `step` since it last drew.
    strikes: u32,
    /// A step above `step` being tried back up.
    attempt: Option<usize>,
    /// Per step, the fewest pixels it failed to draw at, and when.
    failed_at: [Option<(u64, Instant)>; FIT_STEPS],
    /// Since when the fit waits to try back up, and how many tries failed in a row (each
    /// doubles the wait): the wait is worked out from the schedule when asked, so a changed
    /// schedule applies at once.
    since: Option<Instant>,
    backoffs: u32,
    sched: FitSchedule,
    /// The picture's bytes a pixel, measured after a fault (the allocator's bytes with the
    /// pictures freed, `base`, against those once a frame drew again).
    bpp: Option<f64>,
    base: Option<u64>,
    /// When the episode's first fault came (`None`: at full quality).
    episode: Option<Instant>,
    /// The step last announced in the log.
    told: usize,
    faults: u64,
    tries: u64,
    notes: Vec<String>,
    /// RESOLVE-FIT: the sampling the steps were learned under ([`FreeFit::set_sampling`]).
    sampling: Option<FitSampling>,
    /// RESOLVE-FIT: the plants' supersample last handed to [`FreeFit::plan`] (0 never kept:
    /// it means not known yet).
    plants: Option<u32>,
    /// RESOLVE-FIT: the step a frame last drew at, while the fit still stands there.
    drew_at: Option<usize>,
}

/// RESOLVE-FIT: the viewer's sampling choice the fit learns under: the antialiasing and the
/// render scale, which applies under every antialiasing choice (AA-SETTINGS).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitSampling {
    antialiasing: cubarium_voxel::registry::Antialiasing,
    ratio: f32,
}

impl FitSampling {
    pub fn new(antialiasing: cubarium_voxel::registry::Antialiasing, render_ratio: f32) -> Self {
        Self { antialiasing, ratio: render_ratio }
    }
}

/// What a [`FreeFit`] step draws: size, plant supersample cap and job room (None: configured).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FitStep {
    pub size: (u32, u32),
    pub plant_cap: Option<u32>,
    pub plant_room: Option<u64>,
}

impl FreeFit {
    fn scale_of(step: usize) -> f32 {
        if step < 3 { 1.0 } else { FIT_SCALES[(step - 3).min(FIT_SCALES.len() - 1)] }
    }

    fn step_size(asked: (u32, u32), step: usize) -> (u32, u32) {
        let k = Self::scale_of(step);
        (((asked.0 as f32 * k).round() as u32).max(1), ((asked.1 as f32 * k).round() as u32).max(1))
    }

    fn pixels(size: (u32, u32)) -> u64 {
        u64::from(size.0) * u64::from(size.1)
    }

    /// Neither a smaller job room nor removing supersampling helps single-sample plants.
    fn pointless(step: usize, plants_full: u32) -> bool {
        (step == 1 || step == 2) && plants_full <= 1
    }

    /// Whether `step` failed at as many pixels or fewer within [`FitSchedule::forget_s`] (a
    /// pointless step is passed over by the caller, never counted as failing).
    fn known_failing(&self, asked: (u32, u32), step: usize, now: Instant) -> bool {
        let px = Self::pixels(Self::step_size(asked, step));
        let forget = std::time::Duration::from_secs_f64(self.sched.forget_s.max(0.0));
        self.failed_at[step].is_some_and(|(at_px, at)| px >= at_px && now.saturating_duration_since(at) < forget)
    }

    fn remember(&mut self, step: usize, px: u64, now: Instant) {
        let at = &mut self.failed_at[step.min(FIT_NOTHING)];
        *at = Some((at.map_or(px, |(p, _)| p.min(px)), now));
    }

    /// The wait before the next try back up, seconds.
    fn wait_s(&self) -> f64 {
        let first = self.sched.retry_s.max(0.0);
        (first * 2f64.powi(self.backoffs.min(30) as i32)).min(self.sched.retry_max_s.max(first))
    }

    fn due(&self, now: Instant) -> bool {
        self.since.is_some_and(|s| now.saturating_duration_since(s).as_secs_f64() >= self.wait_s())
    }

    fn back_off(&mut self, now: Instant) {
        self.since = Some(now);
        self.backoffs += 1;
    }

    fn wait_afresh(&mut self, now: Instant) {
        self.since = Some(now);
        self.backoffs = 0;
    }

    /// The bytes trying `up` needs free, from the measured bytes a pixel (`None`: unknown).
    fn room_needed(&self, asked: (u32, u32), up: usize) -> Option<u64> {
        let bpp = self.bpp?;
        let now_px = if self.step >= FIT_NOTHING { 0 } else { Self::pixels(Self::step_size(asked, self.step)) };
        let up_px = Self::pixels(Self::step_size(asked, up));
        Some((bpp * (self.sched.room_margin.max(1.0) * up_px as f64 - now_px as f64)).max(0.0) as u64)
    }

    /// The schedule its retries keep ([`FitSchedule`]); the owner sets it from the config.
    pub fn set_schedule(&mut self, sched: FitSchedule) {
        self.sched = sched;
    }

    /// What to draw `asked` with (`None`: nothing fits, the last picture stays), the plants
    /// supersampled `plants_full` as configured (0: not known yet), at `now`. When a try
    /// back up is due, `room` is asked whether the device has the bytes it adds free (not
    /// asked while the bytes a pixel are unknown).
    pub fn plan(&mut self, asked: (u32, u32), plants_full: u32, now: Instant, room: impl FnOnce(u64) -> bool) -> Option<FitStep> {
        // RESOLVE-FIT: 0 is "not known yet" (no core, or one dropped after a fault): the last
        // supersample known stands.
        let plants_full = if plants_full == 0 {
            self.plants.unwrap_or(0)
        } else {
            self.plants = Some(plants_full);
            plants_full
        };
        if self.asked != Some(asked) {
            self.asked = Some(asked);
            self.step = 0;
            self.strikes = 0;
            self.attempt = None;
            self.drew_at = None;
        }
        // RESOLVE-FIT: a plant step that drew, its plants since single-sample: it draws the
        // full picture (the plant steps change nothing now), which has so drawn; no step down.
        if self.attempt.is_none() && Self::pointless(self.step, plants_full) && self.drew_at == Some(self.step) {
            self.failed_at[..=self.step].fill(None);
            self.step = 0;
            self.drew_at = Some(0);
            self.since = None;
            self.backoffs = 0;
        }
        // A step down passes over the pointless plant steps in the same move as the steps
        // known to fail.
        while self.step < FIT_NOTHING && (Self::pointless(self.step, plants_full) || self.known_failing(asked, self.step, now)) {
            self.step += 1;
            self.strikes = 0;
        }
        if self.step > 0 && self.since.is_none() && self.attempt.is_none() {
            self.wait_afresh(now);
        }
        if self.attempt.is_none() && self.step > 0 && self.due(now) {
            let up = (0..self.step).rev().find(|&s| !Self::pointless(s, plants_full)).unwrap_or(0);
            self.tries += 1;
            if self.room_needed(asked, up).is_none_or(room) {
                self.attempt = Some(up);
                self.since = None;
            } else {
                self.back_off(now);
            }
        }
        self.announce(now);
        let s = self.drawing();
        (s < FIT_NOTHING).then(|| FitStep { size: Self::step_size(asked, s), plant_cap: self.plant_cap(), plant_room: self.plant_room() })
    }

    /// The step the next frame draws: a try back up, or the step earned.
    pub fn drawing(&self) -> usize {
        self.attempt.unwrap_or(self.step)
    }

    /// The plan's step failed to draw `drawn` (its size) at `now`: a try back up is given up
    /// (the wait doubles); otherwise the step earns a strike, and steps down once it has
    /// [`FitSchedule::strikes`]. The episode's first fault is logged with `detail` (what
    /// failed, the memory on the device and the card).
    pub fn failed(&mut self, drawn: (u32, u32), fault: &cubarium_gpu::wgpu_backend::memory::GpuFault, now: Instant, detail: impl FnOnce() -> String) {
        self.faults += 1;
        if self.episode.is_none() {
            self.episode = Some(now);
            // One line: wgpu's error text spans several ("Caused by:", the call and label).
            let line = format!(
                "cubarium video memory: a free-camera frame at {}x{} failed (step {}, {}): {fault}; {}",
                drawn.0,
                drawn.1,
                self.drawing() + 1,
                self.describe(self.drawing(), drawn),
                detail()
            );
            self.notes.push(line.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        let px = Self::pixels(drawn);
        if let Some(up) = self.attempt.take() {
            self.remember(up, px, now);
            self.back_off(now);
            return;
        }
        self.strikes += 1;
        if self.strikes < self.sched.strikes.max(1) {
            return;
        }
        self.strikes = 0;
        self.remember(self.step, px, now);
        self.step = (self.step + 1).min(FIT_NOTHING);
        self.drew_at = None;
        self.wait_afresh(now);
    }

    /// A frame drew at the plan's step: a try back up is kept (the next try follows after
    /// [`FitSchedule::retry_s`]), and the step's strikes are cleared.
    pub fn drew(&mut self, now: Instant) {
        self.strikes = 0;
        if let Some(up) = self.attempt.take() {
            self.step = up;
            self.failed_at[up] = None;
            if up > 0 {
                self.wait_afresh(now);
            } else {
                self.since = None;
                self.backoffs = 0;
            }
        }
        self.drew_at = Some(self.step);
        self.announce(now);
    }

    fn describe(&self, step: usize, at: (u32, u32)) -> String {
        match step {
            0 => "full quality".to_string(),
            1 => "the plants' job room halved, the same picture".to_string(),
            2 => "the plants without supersampling".to_string(),
            s if s < FIT_NOTHING => {
                let (w, h) = self.asked.map_or(at, |a| Self::step_size(a, s));
                format!("the picture at {w}x{h}, stretched over the view")
            }
            _ => "nothing (the last picture stays)".to_string(),
        }
    }

    /// One line a step change: down, back up, and back to full quality (the episode's end).
    fn announce(&mut self, now: Instant) {
        if self.step == self.told {
            return;
        }
        let at = self.asked.unwrap_or((0, 0));
        let line = if self.step > self.told {
            let retry = self.wait_s();
            format!(
                "cubarium video memory: drawing {} from now on (step {}, {} faults); trying back up in {retry:.0} s",
                self.describe(self.step, at),
                self.step + 1,
                self.faults
            )
        } else if self.step > 0 {
            format!("cubarium video memory: back up to {} (step {}, {} tries)", self.describe(self.step, at), self.step + 1, self.tries)
        } else {
            let took = self.episode.map_or(0.0, |e| now.saturating_duration_since(e).as_secs_f64());
            self.episode = None;
            format!("cubarium video memory: full quality again after {took:.0} s ({} faults, {} tries)", self.faults, self.tries)
        };
        self.told = self.step;
        self.notes.push(line);
    }

    /// The log lines since the last call (the first fault of an episode, step changes,
    /// recoveries): a few an episode, never one a frame.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// VRAM-FIT: the pictures were freed after a fault, with the device's allocator at
    /// `bytes`: the next frame drawn measures the picture's bytes a pixel against it.
    pub fn freed(&mut self, bytes: Option<u64>) {
        self.base = bytes;
    }

    /// Whether a measure is owed ([`Self::freed`], then [`Self::measured`]).
    pub fn measuring(&self) -> bool {
        self.base.is_some()
    }

    /// A frame of `drawn` drew with the allocator at `bytes` after [`Self::freed`].
    pub fn measured(&mut self, drawn: (u32, u32), bytes: u64) {
        if let Some(base) = self.base.take()
            && bytes > base
        {
            self.bpp = Some((bytes - base) as f64 / Self::pixels(drawn).max(1) as f64);
        }
    }

    /// RESOLVE-FIT: the sampling the next frames draw with (the viewer's antialiasing choice
    /// and render scale, [`FitSampling::new`]). The first one is only noted; a change
    /// starts the fit afresh ([`Self::start_afresh`]). True when the fit had stepped down,
    /// tried back up or was in an episode: the owner then lets the frames in flight finish
    /// and frees the old targets before the new ones are made, as after a fault.
    pub fn set_sampling(&mut self, sampling: FitSampling) -> bool {
        match self.sampling.replace(sampling) {
            Some(was) if was != sampling => {
                self.plants = None;
                self.start_afresh("the antialiasing or render scale changed")
            }
            _ => false,
        }
    }

    /// Start afresh at full quality for a new sampling: what failed, the bytes a pixel, the
    /// retry schedule's wait, the strikes and the episode are forgotten (a fault from here is
    /// a new episode's first). True when there was anything to forget; one log line then.
    fn start_afresh(&mut self, why: &str) -> bool {
        let stepped = self.step != 0 || self.attempt.is_some() || self.episode.is_some() || self.strikes != 0;
        if stepped {
            self.notes.push(format!("cubarium video memory: {why}; the fit starts again at full quality"));
        }
        self.step = 0;
        self.told = 0;
        self.strikes = 0;
        self.attempt = None;
        self.failed_at = Default::default();
        self.since = None;
        self.backoffs = 0;
        self.bpp = None;
        self.base = None;
        self.episode = None;
        self.drew_at = None;
        stepped
    }

    /// Forget what failed (the free camera put away: memory may have been freed since).
    pub fn reset(&mut self) {
        let (faults, tries, sched, bpp) = (self.faults, self.tries, self.sched, self.bpp);
        let mut notes = std::mem::take(&mut self.notes);
        if self.step != 0 {
            notes.push("cubarium video memory: the free camera was put away; it starts again at full quality".to_string());
        }
        *self = Self { faults, tries, sched, bpp, notes, ..Self::default() };
    }

    /// The plants' supersample cap of the step drawn (`None`: as configured).
    pub fn plant_cap(&self) -> Option<u32> {
        (self.drawing() > 1).then_some(1)
    }

    /// The plants' job room drawn with (`None`: one job per sample, up to four).
    pub fn plant_room(&self) -> Option<u64> {
        (self.drawing() == 1).then_some(2)
    }

    /// Allocation faults so far.
    pub fn faults(&self) -> u64 {
        self.faults
    }

    /// Tries back up so far (those refused for want of room included).
    pub fn tries(&self) -> u64 {
        self.tries
    }

    /// The step earned (0: full settings, the last: nothing drawn).
    pub fn step(&self) -> usize {
        self.step
    }

    /// VRAM-FIT: what the player is told of the step earned.
    pub fn notice(&self) -> FitNotice {
        match self.step {
            0 | 1 => FitNotice::Full,
            2 => FitNotice::LowerQuality,
            s if s < FIT_NOTHING => FitNotice::LowerResolution,
            _ => FitNotice::Nothing,
        }
    }
}

/// What [`VoxelGpuSink::free_submit`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeSubmit {
    /// A frame went to the GPU (false: the ring was full; try again on a later pass).
    pub submitted: bool,
    /// PRESENT-PACE: refused before any work for want of room: both frames in flight, or no
    /// handoff slot free. Nothing was uploaded or drawn; the frame may begin once a frame is
    /// handed back or a slot comes free.
    pub refused: bool,
    /// An upload-only walk frame went first.
    pub uploaded: bool,
    /// The world's upload was asked for but held back (the last one is still on the GPU):
    /// the frame drew the volume as it stands, and the upload is still owed.
    pub upload_owed: bool,
    /// The bricks the core rebuilt: `Some(tiles)` patched, `None` the whole world, or no
    /// rebuild (`Some(0)`).
    pub tiles: Option<usize>,
    /// The mesh sync consumed MeshStale::All.
    pub mesh_all: bool,
    /// The mesh primary's remesh this frame (queued, not waited on), if it drew one.
    pub remesh: Option<cubarium_gpu::wgpu_backend::mesh_core::Remesh>,
    /// This frame's hardware acceleration-structure work (CPU counters).
    #[cfg(feature = "rtx")]
    pub rtx: Option<cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxBuild>,
    /// DIG-PATH: what the patch told the core the terrain did (0: nothing, 1: boxes, 2:
    /// unknown, recast whole), and the boxes.
    pub terrain: (u8, usize),
    /// The frame carries the pick at [`FreeFlight::set_probe`]'s pixel (ASTRA D4).
    pub probed: bool,
    /// The submitted frame's tag (FIGURE-PICK: its picks are handed back with it).
    pub tag: u64,
    /// FREE-CAM-OOM: the frame's allocations failed (or something else it raised): nothing
    /// was submitted, the core's targets were dropped and [`FreeFlight::fit`] stepped down;
    /// and whether it was out of memory.
    pub faulted: bool,
    pub out_of_memory: bool,
    /// RB-UNTANGLE: the tiles whose mesh classes the core brought up here (shape changes
    /// of a sink packing for itself), and the meshes the pack thread made, written here.
    pub shape_tiles: usize,
    pub installed: Option<cubarium_gpu::wgpu_backend::mesh_core::Remesh>,
    /// RB-UNTANGLE-3: quads an install going in over frames wrote, not shown yet.
    pub staged_quads: u64,
    /// RB-UNTANGLE-4: no frame was drawn because none would be whole: the volume of a fresh
    /// renderer is not complete yet, or the core's meshes are behind its texels (whole meshes
    /// owed), or (RB-UNTANGLE-5) the core's first meshes would be made from cells newer than
    /// the volume shows. The last frame stays shown; the work (uploads, staging) went on.
    pub withheld: bool,
    /// RB-UNTANGLE-4: the free camera holds the world's newest pack back (its meshes are still
    /// being staged); it goes up with them.
    pub held: bool,
    /// Wall time on the calling thread, ms.
    pub wall_ms: f64,
    /// LIVE-WARM-2: its parts on the CPU.
    pub cpu: FreeCpu,
    /// PIC-SHAPES: the world tick of the version a submitted picture shows (under the GPU
    /// world; `None` without one).
    pub world_tick: Option<u64>,
}

/// The render core's tiles under the walk's 8³ bricks `bricks` (the walk's numbering: x
/// fastest, then y, then z) of a `size` world: one box per run of brick columns along x in
/// a row of z, every level.
pub fn brick_tiles(bricks: &[u32], size: (u32, u32, u32)) -> Vec<TileBox> {
    use cubarium_gpu::voxel::BRICK;
    let (w, h, d) = size;
    let (bw, bh) = (w.div_ceil(BRICK).max(1), h.div_ceil(BRICK).max(1));
    let mut cols: Vec<(u32, u32)> = bricks.iter().map(|&b| (b / (bw * bh), b % bw)).collect();
    cols.sort_unstable();
    cols.dedup();
    let mut tiles = Vec::new();
    let mut i = 0;
    while i < cols.len() {
        let (bz, bx0) = cols[i];
        let mut bx1 = bx0;
        while i + 1 < cols.len() && cols[i + 1] == (bz, bx1 + 1) {
            i += 1;
            bx1 += 1;
        }
        i += 1;
        tiles.push(TileBox { x: bx0 * BRICK..((bx1 + 1) * BRICK).min(w), z: bz * BRICK..((bz + 1) * BRICK).min(d) });
    }
    tiles
}

/// VRAM-FIT: the first fault of an episode, for the log: which allocation (wgpu names its
/// label; its bytes as last asked through the device's helpers), the app's own VRAM when the
/// frame failed (`held`) and the card's free memory where the driver reports it.
fn fault_detail(gpu: &cubarium_gpu::Gpu, fault: &cubarium_gpu::wgpu_backend::memory::GpuFault, held: Option<u64>) -> String {
    let mib = |b: u64| b as f64 / (1u64 << 20) as f64;
    let what = match fault.label() {
        Some(l) => match gpu.bytes_asked(l) {
            Some(b) => format!("allocation '{l}' of {:.1} MiB", mib(b)),
            None => format!("allocation '{l}' (its size not recorded)"),
        },
        None => "the allocation not named by the driver".to_string(),
    };
    let app = held.map_or("the app's VRAM not reported".to_string(), |b| format!("the app's VRAM {:.0} MiB", mib(b)));
    let card = gpu.card_free_bytes().map_or("the card's free memory not reported".to_string(), |b| format!("the card {:.0} MiB free", mib(b)));
    format!("{what}; {app}; {card}")
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// Draw `view` at `size` through the render core and read it back synchronously: a
    /// [`Self::free_submit`] waited for. The tools' path, and the app's fallback
    /// ([`super::Hosted::free_set_sync`]).
    pub fn free_frame(&mut self, view: &CoreView, look: CoreLook, size: (u32, u32), upload: bool) -> Result<FreeFrame> {
        let at = Instant::now();
        let waits = self.gpu.waits();
        let mut flight = FreeFlight::<()>::default();
        // FINISH-ASIDE: one picture waited for: no helpers started for it.
        flight.set_finish_aside(false);
        let sub = self.free_submit(&mut flight, view, look, size, upload, ())?;
        let polled = Instant::now();
        let mut out = None;
        self.free_poll(&mut flight, true, |_, rows, times, _| {
            let mut rgba = Vec::new();
            rows.copy_into(&mut rgba);
            out = Some((rgba, times));
        })?;
        let (rgba, times) = out.with_context(|| format!("the free frame was not read back ({sub:?})"))?;
        Ok(FreeFrame {
            rgba,
            size,
            times,
            uploaded: sub.uploaded,
            wall_ms: at.elapsed().as_secs_f64() * 1e3,
            cpu: sub.cpu,
            poll_ms: polled.elapsed().as_secs_f64() * 1e3,
            waits: self.gpu.waits() - waits,
        })
    }

    /// Submit one free-camera frame of `view` at `size` into `flight`, waiting on nothing:
    /// when `upload` (the world's content changed since the last frame drawn here), an
    /// upload-only walk frame advances the waiting upload. While meshes are staged, a split
    /// sink holds its last slice or brick pack until they are ready, then flips them with
    /// the classes.
    /// The core's bricks under the uploaded 8³ bricks are rebuilt before the core draws.
    /// The walk's raster is left as it was. [`Self::free_poll`] hands the frame back.
    /// The free camera's core, made for the renderer's current content. Pipelines compiled
    /// ahead (`warm`, RCG-WARM) when there are some for this world; otherwise compiled here.
    /// Its bricks are built whole, after the uploads in queue order.
    fn make_core(&mut self) -> Result<()> {
        let mut core = match warm::core_for(&self.renderer) {
            warm::CoreWarm::Ready(pipes) => RenderCore::with_pipelines(&self.gpu, &self.renderer, &pipes)?,
            _ => warm::compiling(|| RenderCore::new(&self.gpu, &self.renderer))?,
        };
        core.sky_cut().set_cell_steps(self.sky_cut_cell_steps);
        // RF-SWITCH 3: the plants the GPU world last expanded, from its first frame.
        if let Some(f) = self.feed_world.as_ref() {
            core.set_life_draw(f.life_draw());
        }
        self.plan_cells.apply(&mut core);
        // COUNT-LOAD: asked before the core existed (a new world's first frame): this frame counts.
        core.set_census_counts(self.free_census);
        if self.free_counting {
            core.set_counting(&self.gpu, true);
        }
        self.core = Some((core, Some(self.renderer.content_version())));
        Ok(())
    }

    /// VRAM-FIT-3: **`step` run in a fault scope of its own**, for the free camera's steps
    /// before its frame's scope opens (the core made, its first meshes built, meshes staged,
    /// the fine models prepared): what it raised, rather than the device's handler printing it
    /// and later work tripping over invalid objects (a failed submit waited on, a core kept
    /// with buffers that never were). Some fault: the step's own error is its consequence and
    /// dropped; the caller discards what the step made and charges the fit
    /// ([`Self::free_fault`]). No fault: the step's result.
    fn guarded(&mut self, step: impl FnOnce(&mut Self) -> Result<()>) -> Result<Option<cubarium_gpu::wgpu_backend::memory::GpuFault>> {
        let gpu = self.gpu.clone();
        let scope = gpu.fault_scope();
        let done = step(self);
        match scope.end() {
            Some(fault) => Ok(Some(fault)),
            None => done.map(|()| None),
        }
    }

    /// VRAM-FIT-3: a step that may have made the core's world-sized objects (the core
    /// itself, its meshes or their pool) faulted: the whole core is dropped, so none of it is
    /// kept or drawn with, and the next try makes it again as a world's first frame does.
    pub(super) fn free_core_fault<M>(&mut self, flight: &mut FreeFlight<M>, size: (u32, u32), fault: cubarium_gpu::wgpu_backend::memory::GpuFault, at: Instant) -> FreeSubmit {
        let out = self.free_fault(flight, size, fault, at);
        self.core = None;
        // VINE-VRAM: the fine vine's meshes went with the core: forgotten by its presenter at
        // once (nothing of them is charged or awaited; the frames go on until they are asked
        // for again, so the core is made again with no input).
        self.forget_vines();
        out
    }

    pub fn free_submit<M>(
        &mut self,
        flight: &mut FreeFlight<M>,
        view: &CoreView,
        look: CoreLook,
        size: (u32, u32),
        upload: bool,
        meta: M,
    ) -> Result<FreeSubmit> {
        self.free_submit_with_delivery(flight, view, look, size, upload, meta, None, |_, _| Ok(()))
    }

    /// Let the hosted presenter retire a previous GPU handoff after model preparation
    /// and again after recording if still in flight. Neither check waits for a frame.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn free_submit_with_delivery<M>(
        &mut self,
        flight: &mut FreeFlight<M>,
        view: &CoreView,
        look: CoreLook,
        size: (u32, u32),
        upload: bool,
        meta: M,
        submit_cpu_us: Option<&mut [u32; 8]>,
        mut deliver: impl FnMut(&mut Self, &mut FreeFlight<M>) -> Result<()>,
    ) -> Result<FreeSubmit> {
        let at = Instant::now();
        let mut out = FreeSubmit::default();
        let look = super::super::sun_allowed(look);
        let target_format = look.hdr.target_format();
        if flight.ring.as_ref().is_some_and(|(_, s, f)| *s != size || *f != target_format) {
            // A new size or SDR/HDR format: the frames of the old one are dropped (their timings retired).
            let (mut ring, _, _) = flight.ring.take().unwrap();
            let mut core = self.core.as_mut().map(|(c, _)| c);
            let mut old = flight.flight.iter().map(|f| f.2).collect::<VecDeque<_>>();
            ring.drain_rows(&self.gpu, |_, _| {
                if let Some(c) = core.as_deref_mut() {
                    c.timed_retired(&self.gpu, old.pop_front().unwrap_or(false));
                }
            })?;
            flight.flight.clear();
        }
        if flight.ring.is_none() {
            // FREE-CAM-OOM: its buffers made in a fault scope too (a refused one is never mapped).
            let (ring, fault) = self.gpu.scoped(|| cubarium_gpu::wgpu_backend::ReadbackRing::new_for_format(&self.gpu, size, FREE_RING, target_format));
            if let Some(fault) = fault {
                return Ok(self.free_fault(flight, size, fault, at));
            }
            flight.ring = Some((ring?, size, target_format));
        }
        flight.ring.as_mut().unwrap().0.set_handoff(flight.handoff.clone());
        if !flight.ring.as_ref().unwrap().0.can_submit() {
            out.refused = true;
            out.wall_ms = at.elapsed().as_secs_f64() * 1e3;
            return Ok(out);
        }
        let uploads_at = Instant::now();
        // FINISH-ASIDE: this picture's encoders finished on the helpers (today's path without).
        let mut pf = flight.picture_finish(&self.gpu);
        let first = self.renderer.world_inputs().is_none();
        let want = upload || first;
        let split = self.split().is_some();
        // RB-UNTANGLE-4: **one version at a time, shown whole.** A split sink's core with meshes
        // stages the next version's meshes and classes (never shown) while its texels wait in
        // the renderer, held; the frame that carries the texels up flips the staged meshes and
        // classes too, so a frame draws texels, classes, slice caps and meshes of one version.
        let mesh_look = matches!(look.primary, cubarium_gpu::wgpu_backend::render_core::Primary::Mesh { .. });
        // RF-SWITCH 4a: under the render feed the core's meshes come from the pack alone (the
        // encoder's classes; the packer's texels are never read): the core is made here, its
        // first meshes owed whole from the pack and built from them, frames withheld until.
        let feeds = split && self.feeds();
        if feeds && mesh_look && self.core.is_none() && !first {
            if let Some(fault) = self.guarded(Self::make_core)? {
                return Ok(self.free_core_fault(flight, size, fault, at));
            }
            flight.bricks_at = Some(self.renderer.content_version());
            flight.bricks_owed = false;
            if let Some(s) = self.split.as_mut() {
                s.meshes.drop_for_whole();
                s.ask_owed();
            }
        }
        let mut first_built = false;
        if feeds && mesh_look && !self.core_has_meshes() && self.core.is_some() {
            if let Some(w) = self.take_mesh_batch(false).and_then(|b| b.whole) {
                // VRAM-FIT-3: a fault drops the core; the next try makes it again and asks
                // for whole meshes afresh (above).
                let fault = self.guarded(|s| match s.core.as_mut() {
                    Some((core, _)) => core.build_meshes_from(&s.gpu, &s.renderer, *w),
                    None => Ok(()),
                })?;
                if let Some(fault) = fault {
                    return Ok(self.free_core_fault(flight, size, fault, at));
                }
                first_built = true;
            }
        }
        let core_meshes = split && self.pack_meshes();
        let mut staged = cubarium_gpu::wgpu_backend::render_core::MeshInstalled::default();
        if core_meshes && self.split.as_ref().is_some_and(|s| s.meshes.owed) {
            // Whole meshes are coming: what was staged is superseded.
            if let Some((c, _)) = self.core.as_mut() {
                c.abandon_meshes();
            }
        } else if core_meshes {
            let staging = self.core.as_ref().is_some_and(|(c, _)| c.mesh_staging());
            let budget = self.install_budget();
            if let Some(b) = self.take_mesh_batch(false).filter(|b| !b.is_empty() || staging) {
                // VRAM-FIT-3: staging grows the mesh pool; a fault drops the core (its pool
                // may hold a buffer that never was), made again with its meshes whole.
                let mut installed = None;
                let fault = self.guarded(|s| {
                    if let Some((core, _)) = s.core.as_mut() {
                        installed = core.install_meshes(&s.gpu, if feeds { &[] } else { &s.packer.delta.master }, b.into_work(budget))?;
                    }
                    Ok(())
                })?;
                if let Some(fault) = fault {
                    return Ok(self.free_core_fault(flight, size, fault, at));
                }
                if let Some(r) = installed
                    && let Some((core, _)) = self.core.as_mut()
                {
                    staged = r;
                    if r.no_room
                        && let Some(s) = self.split.as_mut()
                    {
                        // RB-UNTANGLE-3: no room in the pool (past the device's limit): whole
                        // meshes, a pool laid out afresh, instead of meshing the world here.
                        s.meshes.drop_for_whole();
                        s.ask_owed();
                        core.abandon_meshes();
                    }
                }
            }
        }
        out.staged_quads = staged.staged_quads;
        let owed = self.split.as_ref().is_some_and(|s| s.meshes.owed);
        // Everything of the pending version written (nothing waiting, nothing to write).
        let ready = !owed
            && !self.split.as_ref().is_some_and(|s| s.meshes.pending())
            && self.core.as_ref().is_none_or(|(c, _)| !c.mesh_staging() || c.meshes_ready());
        let hold = core_meshes && !owed && !ready;
        let had_pack = self.renderer.waiting_carried().is_some();
        // RENDER-FEED: this frame's upload carried the waiting pack (the flip of its version).
        let mut took_pack = false;
        let mut uploads = None;
        let mut tiles: Option<Vec<TileBox>> = Some(Vec::new());
        // VRAM-FIT-3: the uploads and the GPU world's frame (which may grow its own and the
        // core's buffers) in a fault scope, closed once they are submitted: what they raised
        // drops the core (made again whole) and charges the fit, never the device's handler.
        let upload_scope = self.gpu.fault_scope();
        if want && !first && !flight.upload_free() {
            out.upload_owed = true;
        } else if want && hold && had_pack && !self.renderer.held_frame_carries() {
            // The pack waits for its meshes; nothing of it can go up yet.
            out.upload_owed = true;
            out.held = true;
        } else if want {
            let p = self.renderer.params();
            tiles = match self.renderer.waiting_carried() {
                // RF-SWITCH 4c: the GPU world keeps the core's bricks (its hierarchy pass): a
                // pack carries no bricks to tile.
                _ if self.feed_world.is_some() => Some(Vec::new()),
                None => Some(Vec::new()),
                Some(c) if c.full => None,
                Some(c) => Some(brick_tiles(&c.bricks, (p.width, p.height, p.depth))),
            };
            if let Some(sv) = &mut self.sunvis {
                sv.frame(self.clock_s, self.renderer.params().sun, &mut self.renderer);
            }
            self.renderer.set_upload_only(true);
            self.renderer.set_hold(hold);
            let mut encoder = self.gpu.encoder("free camera uploads");
            let record_at = Instant::now();
            let recorded = self.renderer.record(&self.gpu, &mut encoder, None);
            out.cpu.upload_record_ms = record_at.elapsed().as_secs_f64() * 1e3;
            self.renderer.set_hold(false);
            self.renderer.set_upload_only(false);
            if let Err(e) = recorded {
                return match upload_scope.end() {
                    Some(fault) => Ok(self.free_core_fault(flight, size, fault, at)),
                    None => Err(e),
                };
            }
            took_pack = had_pack && self.renderer.waiting_carried().is_none();
            let done = Arc::new(AtomicBool::new(false));
            let flag = done.clone();
            encoder.on_submitted_work_done(move || flag.store(true, Ordering::Release));
            // FINISH-ASIDE: finished on a helper while the feed records.
            uploads = Some(pf.finish(encoder));
            flight.upload_done = Some(done);
            // Retired at once, not waited for: the queue runs the uploads before the core's
            // frame, and the next upload-only frame waits for this one's work
            // (`upload_done`), so its upload slot is never reused early. The walk's raster is
            // now behind the world; the upload-only frame left it marked stale.
            self.renderer.retire_frame();
            if self.renderer.waiting_carried().is_some() {
                // RB-UNTANGLE-3: a slice of a whole volume went up (or the pack is held); the
                // pack waits for the frame carrying its last (the volume flips there): owed,
                // drawn again.
                out.upload_owed = true;
                out.held = hold;
            } else {
                out.uploaded = true;
            }
        }
        // Submit the carried upload and the feed in order. A missing feed, a skipped
        // frame or an error before the feed can record still submits the upload.
        let feed_at = Instant::now();
        let fed = if self.feeds() { self.feed_frame_after(took_pack, &mut uploads, Some((view, size)), &mut pf) } else { Ok(None) };
        out.cpu.feed_ms = feed_at.elapsed().as_secs_f64() * 1e3;
        if let Some(upload) = uploads {
            let upload = pf.join(upload);
            if pf.aside.is_some() {
                // Its own scope: its fault comes after the helper's (as raised in order).
                let scope = FaultScope::open(&self.gpu.device);
                self.gpu.queue.submit([upload]);
                pf.note(scope.end());
            } else {
                self.gpu.queue.submit([upload]);
            }
        }
        // FINISH-ASIDE: what the helpers' finishes raised is this scope's too.
        if let Some(fault) = GpuFault::first_of([upload_scope.end(), pf.take_fault()]) {
            return Ok(self.free_core_fault(flight, size, fault, at));
        }
        let mut plant_scan = fed?;
        out.cpu.uploads_ms = uploads_at.elapsed().as_secs_f64() * 1e3;
        // RB-UNTANGLE-4: the flip: everything staged, once written, shown in the frame whose
        // upload carried the version's texels (or with no pack waiting: its texels are up).
        let texels_in = self.renderer.waiting_carried().is_none();
        if core_meshes && ready && texels_in {
            if let Some((core, _)) = self.core.as_mut() {
                out.installed = core.commit_meshes();
            }
            if let Some(s) = self.split.as_mut() {
                s.texels_ahead = false;
            }
        } else if core_meshes
            && had_pack
            && texels_in
            && let Some(s) = self.split.as_mut()
        {
            // Texels went up with their meshes still owed whole: the core is behind them.
            s.texels_ahead = true;
        }
        let behind = core_meshes && self.split.as_ref().is_some_and(|s| s.texels_ahead);
        let fresh = split && if self.feeds() { self.feed_withholds() } else { !self.renderer.front_complete() };
        // RB-UNTANGLE-5 (Astra P1): the core's first meshes are made from the pack's CPU cells
        // (`packer.delta.master`), which hold the version last adopted; while that version's
        // texels still wait (a whole volume going up in slices, or a pack not yet carried) the
        // GPU volume shows an older one. No first meshes, nor a frame of them, until the two
        // match; the uploads above go on meanwhile.
        // RF-SWITCH 4a: under the render feed no frame until the pack's whole meshes are in, nor
        // one where they were built ahead of their version's lists.
        let first_meshes_ahead = split
            && mesh_look
            && if feeds {
                !self.core_has_meshes() || (first_built && !texels_in)
            } else {
                !self.core_has_meshes() && self.renderer.waiting_carried().is_some()
            };
        if behind || fresh || first_meshes_ahead {
            // No frame of mixed versions, nor of an incomplete volume: the last one stays.
            out.withheld = true;
            if out.uploaded {
                flight.bricks_owed = true;
                // Its terrain notes are moot: the bricks are rebuilt whole.
                let _ = self.packer.take_core_terrain();
            }
            out.cpu.finish = pf.meter;
            out.wall_ms = at.elapsed().as_secs_f64() * 1e3;
            return Ok(out);
        }
        let version = Some(self.renderer.content_version());
        let mut patch = None;
        let mut known_base = true;
        // The terrain changes packed since the core last took them (DIG-PATH): taken with the
        // upload that carries them.
        let terrain = if out.uploaded { self.packer.take_core_terrain() } else { super::super::CoreTerrain::Nothing };
        // RB-UNTANGLE (Astra flaw 4): where mesh classes changed, taken with the same upload.
        // A split sink's meshes come made by the pack thread (RB-UNTANGLE-2: this frame's
        // share of them, every frame, the rest waiting while the old meshes draw); a sink
        // packing for itself (tools) makes its own here, under the shape bricks alone.
        let shape = if out.uploaded { self.packer.take_core_shape() } else { super::super::prepared::CoreShape::Nothing };
        match &mut self.core {
            None => {
                if let Some(fault) = self.guarded(Self::make_core)? {
                    return Ok(self.free_core_fault(flight, size, fault, at));
                }
                flight.bricks_at = version;
                // Its bricks are built whole: nothing owed from a frame withheld before it.
                flight.bricks_owed = false;
            }
            // RENDER-FEED: the GPU world keeps the core's bricks (its hierarchy pass) and its
            // water and sky-cut (`RenderCore::feed_columns`): no patch here.
            Some(_) if self.feed_world.is_some() => {
                let _ = std::mem::take(&mut flight.bricks_owed);
            }
            Some((_, built)) if out.uploaded || flight.bricks_owed => {
                // Patched under the carried bricks when the bricks were at this flight's last
                // upload; otherwise (the walk or a tool drew in between, or RB-UNTANGLE-4 an
                // upload's frame was withheld) rebuilt whole.
                let owed = std::mem::take(&mut flight.bricks_owed);
                let known = flight.bricks_at.is_some() && *built == flight.bricks_at && !owed;
                known_base = known;
                patch = Some(if known { tiles } else { None });
                *built = version;
                flight.bricks_at = version;
            }
            Some(_) => {}
        }
        let prepare_at = Instant::now();
        // FINE-HOLD (a timing probe, never a look): a held picture makes no fine lists and no
        // vine frame; the core draws the last ones again.
        let held = cubarium_gpu::wgpu_backend::render_core::fine_hold::begin_picture();
        // VINE-ASIDE: with the lister, the newest pick applied and the next asked, before the
        // fine models (the lister chooses while this picture records); a fault charges the fit
        // as the vines' own do below.
        let aside = self.vine_aside.is_some();
        if aside && !held {
            if let Some(fault) = self.vines_aside(view, size, look, false) {
                return Ok(self.free_fault(flight, size, fault, at));
            }
            if let Some((m, _, _)) = self.vine_aside_meter() {
                (out.cpu.vine_apply_ms, out.cpu.vine_plan_age_ms, out.cpu.vine_wait_ms) = (m.apply_ms, m.plan_age_ms, m.wait_ms);
            }
        }
        let vines = if held || aside { None } else { self.vine_frame(view, size, look) };
        // VRAM-FIT-3: the fine models' buffers made in a scope of their own; a fault turns the
        // fine pass off (made again whole on the next try) and charges the fit.
        let mut models = |sink: &mut Self| {
            let start = Instant::now();
            let result = sink.guarded(|s| s.prepare_fine_with_scan(size, view, plant_scan.take()));
            out.cpu.fine_models_ms = start.elapsed().as_secs_f64() * 1e3;
            result
        };
        // Only send a substantial watch to a helper. The previous visible count is
        // cheap, and leaves first frames and small scenes on the serial path.
        let mut planned = None;
        let fine = if held {
            Ok(None)
        } else if self.vine_presenter.counts.active >= 256
            && let Some(frame) = &vines
            && let (Some(source), Some(limits)) = (&frame.source, frame.limits)
            && let Some(pool) = self.pose_pool.clone().filter(|p| p.current_num_threads() > 1)
            && let Some(mut uploads) = self.core.as_mut().and_then(|(core, _)| core.plan_vine_uploads(limits.1))
        {
            // in_place_scope keeps the scope body (and every GPU call) on this thread.
            // prepare_fine never touches vine meshes. The helper can admit against
            // their CPU records and return an ordered list of writes after the join.
            let mut presenter = std::mem::take(&mut self.vine_presenter);
            let result = pool.in_place_scope(|scope| {
                scope.spawn(|_| {
                    let start = Instant::now();
                    let scan = presenter.scan(source, &frame.view, size, frame.lod, frame.now, limits);
                    let picked = presenter.finish(scan, |faces, budget| uploads.upload(faces, budget));
                    planned = Some(super::super::PlannedVines { picked, uploads, elapsed: start.elapsed() });
                });
                models(self)
            });
            self.vine_presenter = presenter;
            if !matches!(result, Ok(None)) { self.discard_vines(); }
            result
        } else {
            models(self)
        };
        if let Some(fault) = fine? {
            if let Some((core, _)) = self.core.as_mut() {
                core.set_fine(&self.gpu, &self.renderer, None)?;
            }
            return Ok(self.free_fault(flight, size, fault, at));
        }
        // VINE-VRAM: the fine latticevine's meshes, uploads and copy table in a fault scope of
        // their own; a fault forgets every vine mesh (plain marks meanwhile, made again from the
        // next frame) and charges the fit like the fine models'.
        if let Some(fault) = vines.as_ref().and_then(|frame| self.upload_vines(frame, planned)) {
            return Ok(self.free_fault(flight, size, fault, at));
        }
        out.cpu.prepare_fine_ms = prepare_at.elapsed().as_secs_f64() * 1e3;
        if flight.in_flight() > 0 && flight.handoff.is_some() {
            deliver(self, flight)?;
        }
        let record_at = Instant::now();
        let (core, _) = self.core.as_mut().unwrap();
        if let Some(feed) = &self.feed_world { core.sync_shadow_feed(feed.shadow_feed(),look); }
        let now = self.presenter_now.unwrap_or(record_at);
        core.set_presentation_seconds(Some(now.saturating_duration_since(self.opened).as_secs_f64()));
        // RF-ROOM-FIT: this flight's plant supersample and shared job pool.
        core.cap_plant_supersample(flight.fit.plant_cap());
        core.set_plant_job_room(flight.fit.plant_room());
        // FREE-CAM-OOM: the frame is recorded in a fault scope, closed before anything is
        // submitted: a failed allocation (or anything else it raised) leaves the frame
        // unsubmitted instead of handing invalid objects on (`free_fault`).
        let scope = self.gpu.fault_scope();
        let mut encoder = self.gpu.encoder("free camera");
        if let Some(tiles) = &patch {
            use cubarium_gpu::wgpu_backend::render_core::TerrainChange;
            out.tiles = tiles.as_ref().map(|t| t.len());
            // A whole rebuild (the walk or a tool drew in between) takes the terrain as moved
            // anywhere; a patch, at the packs' word.
            let change = match (&terrain, tiles) {
                (_, None) | (super::super::CoreTerrain::Whole, _) => TerrainChange::Unknown,
                (super::super::CoreTerrain::Nothing, _) => TerrainChange::None,
                (super::super::CoreTerrain::Boxes(b), _) => TerrainChange::Cells(b),
            };
            out.terrain = match change {
                TerrainChange::None => (0, 0),
                TerrainChange::Cells(b) => (1, b.len()),
                TerrainChange::Unknown => (2, 0),
            };
            use cubarium_gpu::wgpu_backend::render_core::MeshMark;
            use super::super::prepared::CoreShape;
            // A split sink: never (its classes and meshes come only from the pack thread, the
            // batch below, whoever uploaded the cells). Otherwise a whole rebuild with no known
            // base (the walk or a tool drew in between) owes every mesh, as before; else only
            // where classes changed.
            let p = self.renderer.params();
            let shape_tiles = match &shape {
                CoreShape::Bricks(b) if !split => brick_tiles(b, (p.width, p.height, p.depth)),
                _ => Vec::new(),
            };
            let mesh = match &shape {
                _ if split => MeshMark::Nothing,
                _ if tiles.is_none() && !known_base => MeshMark::All,
                CoreShape::Whole => MeshMark::All,
                CoreShape::Bricks(_) => MeshMark::Tiles(&shape_tiles),
                CoreShape::Nothing => MeshMark::Nothing,
            };
            out.shape_tiles = shape_tiles.len();
            if tiles.as_ref().is_none_or(|t| !t.is_empty()) {
                core.record_tiles_typed(&self.gpu, &mut encoder, tiles.as_deref(), change, mesh);
            }
        } else {
            out.tiles = Some(0);
        }
        // MESH-GLYPHS' meshes from the pack's own cells, after the patch marked them stale, so
        // the async frame reads nothing back (the core's own bring-up would read the volume
        // back and wait); RTX-APP's hardware sun handed in once compiled. As the sink's
        // render_core.
        out.mesh_all = core.mesh_all_stale();
        // RF-SWITCH 4a: under the render feed the core never meshes the packer's texels.
        let cells: &[cubarium_gpu::voxel::VoxelTexel] = if feeds { &[] } else { &self.packer.delta.master };
        let remesh = super::super::mesh_frame_inputs(core, &self.gpu, &self.renderer, cells, look);
        // MODELS-WORLD/MODELS-SHADOW: the cells the drawn building models stand in for leave
        // the meshes, the ray primary's walk and the sun, on the app's path as on the sink's.
        let remesh = remesh.and_then(|r| core.set_hidden_cells(&self.gpu, &self.buildings.hidden).map(|()| r));
        out.cpu.inputs_ms = record_at.elapsed().as_secs_f64() * 1e3;
        // FINISH-ASIDE: the core's passes recorded in parts ([`RenderCore::begin_cut`]), each
        // finished on a helper while the next is recorded; `encoder` is the last.
        if let Some(a) = &pf.aside {
            core.begin_cut(a, "free camera");
        }
        let recorded = remesh.and_then(|r| {
            out.remesh = r;
            core.record_timed(&self.gpu, &mut encoder, &self.renderer, view, look, size)
        });
        let parts = core.end_cut();
        out.cpu.record_ms = record_at.elapsed().as_secs_f64() * 1e3;
        #[cfg(feature = "rtx")]
        { out.cpu.sun_ms = core.hardware_sun_frame_ms(); }
        out.cpu.fine = core.fine_cpu();
        // FINE-ASIDE: the static list's meter (made on the lister; `None` on this thread's).
        out.cpu.fine_aside = core.fine_aside_meter();
        // A copy can finish during recording. Check before the new picks and
        // encoder finish. The older timing retires from the front, while this
        // recording owns the back even if delivery fails.
        let timed = recorded.is_ok();
        let recorded = if timed && flight.in_flight() > 0 && flight.handoff.is_some() {
            deliver(self, flight)
        } else {
            recorded
        };
        let (core, _) = self.core.as_mut().unwrap();
        let submit_at = Instant::now();
        let mut stamps = submit_cpu_us.as_ref().map(|_| [submit_at; 7]);
        let tag = flight.next;
        let mut scope = Some(scope);
        let mut fault = None;
        let mut probed = false;
        let sent = match recorded.and_then(|()| core.resolved().context("the render core resolved nothing")) {
            Err(e) => Err(e),
            Ok(texture) => {
                // PICK-GROUND: each pick reads the texel `record_pick` answers (the ground under a
                // fine model that follows no figure).
                if flight.probe_middle
                    && let Some((surface, at)) = core.record_pick(&self.gpu, &mut encoder, &self.renderer, (size.0 / 2, size.1 / 2))
                {
                    let probes = flight.probes.get_or_insert_with(|| TexelProbe::new(&self.gpu, PROBE_SLOTS));
                    probes.record(&mut encoder, surface, at, (tag, ProbeKind::Middle));
                }
                // ASTRA D4: the pick under the cursor read in this frame's own submission.
                probed = match flight.probe {
                    Some(p) if p.size == size => {
                        let probes = flight.probes.get_or_insert_with(|| TexelProbe::new(&self.gpu, PROBE_SLOTS));
                        flight.probe_serial += 1;
                        core.record_pick(&self.gpu, &mut encoder, &self.renderer, p.at).is_some_and(|(s, at)| probes.record(&mut encoder, s, at, (tag, ProbeKind::Cursor(flight.probe_serial - 1, p))))
                    }
                    _ => false,
                };
                // FINISH-ASIDE: the helpers' parts joined and submitted ahead of this one; their
                // faults (and the last part's) are the frame scope's, after its own.
                flight.ring.as_mut().unwrap().0.submit_parts_timed(&self.gpu, encoder, parts, Some(&mut pf.meter), texture, tag, stamps.as_mut(), |aside| {
                    fault = GpuFault::first_of([scope.take().and_then(|s| s.end()), aside]);
                    match &fault {
                        Some(f) => Err(anyhow::anyhow!("{f}")),
                        None => Ok(()),
                    }
                })
            }
        };
        if let Some(s) = scope.take() {
            fault = fault.or(s.end());
        }
        if let Some(probes) = &mut flight.probes {
            if matches!(sent, Ok(true)) { probes.arm() } else { probes.discard_recorded() }
        }
        if timed && !matches!(sent, Ok(true)) {
            core.timed_discarded();
        }
        if let Some(fault) = fault {
            return Ok(self.free_fault(flight, size, fault, at));
        }
        if !sent? {
            anyhow::bail!("the free camera's read-back ring refused a frame it had room for");
        }
        let submit_end = Instant::now();
        out.cpu.submit_ms = submit_end.duration_since(submit_at).as_secs_f64() * 1e3;
        if let (Some(us), Some(stamps)) = (submit_cpu_us, stamps) {
            // Difference the elapsed microseconds so the parts sum to submit_ms
            // with only one rounding, even for sub-microsecond steps.
            let mut prev = 0;
            for (part, end) in us.iter_mut().zip(stamps.into_iter().chain([submit_end])) {
                let elapsed = end.duration_since(submit_at).as_micros() as u32;
                *part = elapsed.saturating_sub(prev);
                prev = elapsed;
            }
        }
        #[cfg(feature = "rtx")]
        { out.rtx = core.hardware_sun_drawn().then(|| core.hardware_sun_build()).flatten(); }
        out.probed = probed;
        out.cpu.finish = pf.meter;
        out.tag = tag;
        out.world_tick = self.feed_world.as_ref().map(|f| f.shown_tick);
        flight.next += 1;
        let mesh = matches!(look.primary, cubarium_gpu::wgpu_backend::render_core::Primary::Mesh { .. });
        flight.flight.push_back((tag, at, mesh, meta));
        out.submitted = true;
        // VRAM-FIT: a frame drawn after a fault measures the picture's bytes a pixel, and
        // keeps the fit's step (a try back up included).
        if flight.fit.measuring()
            && let Some(bytes) = self.gpu.allocated_bytes()
        {
            flight.fit.measured(size, bytes);
        }
        flight.fit.drew(Instant::now());
        // APP-CACHE: the core this frame may have compiled reaches the disk even on a kill.
        warm::save_soon(&self.gpu, "a free-camera frame");
        out.wall_ms = at.elapsed().as_secs_f64() * 1e3;
        out.cpu.total_ms = out.wall_ms;
        Ok(out)
    }

    /// Hand back the free frames that have finished, oldest first (all of them, waiting,
    /// when `wait`): each one's `M`, its rows, the core's GPU times, and ms from its submit.
    pub fn free_poll<M>(
        &mut self,
        flight: &mut FreeFlight<M>,
        wait: bool,
        mut done: impl FnMut(M, cubarium_gpu::wgpu_backend::ReadbackRows<'_>, Option<CoreTimes>, f64),
    ) -> Result<usize> {
        let Some((ring, _, _)) = flight.ring.as_mut() else { return Ok(0) };
        let gpu = self.gpu.clone();
        let mut core = self.core.as_mut().map(|(c, _)| c);
        let pending = &mut flight.flight;
        let delivered = &mut flight.delivered;
        let mut each = |tag: u64, rows: cubarium_gpu::wgpu_backend::ReadbackRows<'_>| {
            *delivered = Some(tag);
            let mesh = pending.front().is_some_and(|f| f.2);
            let times = core.as_deref_mut().and_then(|c| c.timed_retired(&gpu, mesh));
            while let Some((t, at, _, meta)) = pending.pop_front() {
                if t == tag {
                    done(meta, rows, times, at.elapsed().as_secs_f64() * 1e3);
                    break;
                }
            }
        };
        let n = if wait { ring.drain_rows(&gpu, &mut each)? } else { ring.poll_rows(&gpu, &mut each)? };
        Ok(n)
    }

    /// FREE-CAM-OOM: a free frame at `size` raised `fault` while it was made: nothing of it
    /// was submitted. Everything the core sized by the picture is dropped (nothing made then
    /// is drawn with), the bricks are rebuilt whole with the next upload (a patch recorded
    /// into the frame was lost with it), and the flight's fit takes the fault
    /// ([`FreeFit::failed`]). VRAM-FIT: the frames in flight are let finish and dropped, so
    /// the images just released are really freed before the next frame tries again (they
    /// were still the GPU's until its work on them was done), and the allocator's bytes then
    /// are what the next frame drawn measures the picture against.
    fn free_fault<M>(&mut self, flight: &mut FreeFlight<M>, size: (u32, u32), fault: cubarium_gpu::wgpu_backend::memory::GpuFault, at: Instant) -> FreeSubmit {
        let held = self.gpu.allocated_bytes();
        if let Some((core, _)) = self.core.as_mut() {
            core.release_targets();
        }
        flight.bricks_at = None;
        if let Err(e) = self.free_drop(flight) {
            eprintln!("cubarium free camera: the frames in flight were not finished after a fault: {e:#}");
        }
        // VRAM-FIT-3: the pick probes too (made in the frame's scope, they may be what failed).
        flight.probes = None;
        flight.fit.freed(self.gpu.allocated_bytes());
        let gpu = &self.gpu;
        flight.fit.failed(size, &fault, Instant::now(), || fault_detail(gpu, &fault, held));
        FreeSubmit { faulted: true, out_of_memory: fault.out_of_memory(), wall_ms: at.elapsed().as_secs_f64() * 1e3, ..FreeSubmit::default() }
    }

    /// The render core's plants' supersample as configured (0: no core yet).
    pub fn free_plant_supersample(&self) -> u32 {
        self.core.as_ref().map_or(0, |(c, _)| c.plant_supersample().1)
    }

    /// RESOLVE-FIT: the free frames from now on draw with `sampling` ([`FreeFit::set_sampling`]).
    /// A change while the fit had stepped down starts it afresh at full quality, and first,
    /// in the order a fault frees them ([`Self::free_fault`]), the core's picture-sized images
    /// are released and the frames in flight let finish and dropped: the new sampling's
    /// targets are not made while the old ones are still the GPU's. True when that happened.
    pub fn free_resample<M>(&mut self, flight: &mut FreeFlight<M>, sampling: FitSampling) -> Result<bool> {
        if !flight.fit.set_sampling(sampling) {
            return Ok(false);
        }
        if let Some((core, _)) = self.core.as_mut() {
            core.release_targets();
        }
        self.free_drop(flight)?;
        Ok(true)
    }

    /// FREE-CAM-OOM: the free camera put away: its frames in flight dropped (as
    /// [`Self::free_drop`]), and everything the core sized by the picture freed, so today's
    /// view does not keep it; what its fit learned is forgotten. The next free frame makes
    /// them again.
    pub fn free_release<M>(&mut self, flight: &mut FreeFlight<M>) -> Result<()> {
        self.free_drop(flight)?;
        if let Some((core, _)) = self.core.as_mut() {
            core.release_targets();
        }
        flight.fit.reset();
        Ok(())
    }

    /// Drop every free frame in flight (waiting for the GPU to finish them), and the ring.
    pub fn free_drop<M>(&mut self, flight: &mut FreeFlight<M>) -> Result<()> {
        self.free_poll(flight, true, |_, _, _, _| {})?;
        flight.flight.clear();
        flight.ring = None;
        flight.bricks_at = None;
        if let Some(p) = &mut flight.probes {
            p.clear();
        }
        flight.picked.clear();
        flight.middle_hits.clear();
        Ok(())
    }

    /// RESOLVE-LEVELS: each fine instance's pick on the free core's last frame (diagnostics).
    pub fn free_fine_picks(&self) -> Vec<cubarium_gpu::wgpu_backend::render_core::FinePick> {
        self.core.as_ref().map(|(c, _)| c.fine_picks().to_vec()).unwrap_or_default()
    }

    /// Whether the last free mesh frame traced its sun in hardware (RTX-APP), and the slicer
    /// sky fan's last rebuild: cells cast, and partial rebuilds so far (DIG-PATH).
    pub fn free_core_state(&self) -> Option<(bool, (u64, u64))> {
        self.core.as_ref().map(|(c, _)| (c.hardware_sun_drawn(), c.sky_cut().last_rebuild_cells()))
    }

    /// STEP4-MEASURE: count the free core's work from its next frame on, or stop
    /// ([`RenderCore::set_counting`]). Asked while there is no core yet (a new world before its
    /// first frame), the core that frame makes counts it (COUNT-LOAD).
    /// TRI-WHY: whether the free core's counted frames also take the fine lists' census
    /// ([`RenderCore::set_census_counts`]); off unless asked. Set before
    /// [`Self::free_set_counting`], which reads it.
    pub fn free_set_census(&mut self, on: bool) {
        self.free_census = on;
        if let Some((c, _)) = self.core.as_mut() {
            c.set_census_counts(on);
        }
    }

    pub fn free_set_counting(&mut self, on: bool) {
        self.free_counting = on;
        let gpu = &self.gpu;
        if let Some((c, _)) = self.core.as_mut() {
            c.set_counting(gpu, on);
        }
    }

    /// STEP4-MEASURE: the free core's last counted frame ([`Self::free_set_counting`]); waits
    /// on the GPU, so a tool's call only.
    pub fn free_work_counts(&self) -> Result<Option<cubarium_gpu::wgpu_backend::render_core::WorkCounts>> {
        self.core.as_ref().map(|(c, _)| c.work_counts(&self.gpu)).transpose()
    }

    /// ASTRA D4: read the pick at `p` from the last free frame submitted (its camera and size
    /// must be `p`'s), between frames, waiting on nothing; [`Self::free_picks`] hands it back
    /// once that frame is handed over. False when nothing was read (no frame of `p.size`
    /// submitted yet, or every probe slot in flight).
    pub fn free_probe<M>(&mut self, flight: &mut FreeFlight<M>, p: ProbeAt) -> Result<bool> {
        let Some(tag) = flight.next.checked_sub(1) else { return Ok(false) };
        if flight.ring.as_ref().is_none_or(|(_, s, _)| *s != p.size) {
            return Ok(false);
        }
        let Some((core, _)) = self.core.as_ref() else { return Ok(false) };
        if core.surface_texel(p.at).is_none() {
            return Ok(false);
        }
        // VRAM-FIT-3: the probes made and the pick recorded in a fault scope: a fault drops
        // the probes (made again on a later pick), submits nothing and reads nothing.
        let scope = self.gpu.fault_scope();
        let probes = flight.probes.get_or_insert_with(|| TexelProbe::new(&self.gpu, PROBE_SLOTS));
        let mut encoder = self.gpu.encoder("free camera pick");
        // PICK-GROUND: the texel the pick answers (the ground under a fine model that follows
        // no figure), recorded in the same encoder.
        let Some((surface, at)) = core.record_pick(&self.gpu, &mut encoder, &self.renderer, p.at) else {
            drop(scope.end());
            return Ok(false);
        };
        flight.probe_serial += 1;
        let recorded = probes.record(&mut encoder, surface, at, (tag, ProbeKind::Cursor(flight.probe_serial - 1, p)));
        // Closed before the submit, as the frame's: nothing invalid is submitted.
        let commands = recorded.then(|| encoder.finish());
        if scope.end().is_some() {
            flight.probes = None;
            return Ok(false);
        }
        let Some(commands) = commands else { return Ok(false) };
        self.gpu.queue.submit([commands]);
        probes.arm();
        Ok(true)
    }

    /// ASTRA D4: hand back the picks read whose frame has been handed over by
    /// [`Self::free_poll`], oldest first: the frame's tag, what was read, the surface there
    /// (`None`: sky). Never waits.
    pub fn free_picks<M>(&mut self, flight: &mut FreeFlight<M>, mut done: impl FnMut(u64, ProbeAt, Option<SurfaceHit>)) -> Result<usize> {
        if let Some(probes) = &mut flight.probes {
            let (picked, floor) = (&mut flight.picked, flight.pick_floor);
            probes.poll(&self.gpu, |(tag, kind), b| {
                let word = |i: usize| u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
                let hit = SurfaceHit::decode([word(0), word(1), word(2), word(3)]);
                match kind {
                    ProbeKind::Cursor(serial, p) if serial >= floor => picked.push_back((tag, p, hit)),
                    ProbeKind::Cursor(_, _) => {}
                    ProbeKind::Middle => {
                        if flight.middle_hits.len() == FREE_RING + 1 { flight.middle_hits.pop_front(); }
                        flight.middle_hits.push_back((tag, hit));
                    }
                }
            })?;
        }
        let mut n = 0;
        while flight.picked.front().is_some_and(|f| flight.delivered.is_some_and(|d| f.0 <= d)) {
            let (tag, p, hit) = flight.picked.pop_front().unwrap();
            done(tag, p, hit);
            n += 1;
        }
        Ok(n)
    }

    /// The render core's pick at picture pixel `(x, y)` of the last free frame submitted
    /// (its surface texel, or PICK-GROUND's ground under a fine model that follows no figure:
    /// `RenderCore::record_pick`), decoded (`None`: sky, off the picture, or no free frame
    /// drawn yet). Waits for the GPU: the tools' path; the app picks through
    /// [`FreeFlight::set_probe`] (ASTRA D4).
    pub fn free_surface_at(&self, x: u32, y: u32) -> Result<Option<SurfaceHit>> {
        let Some((core, _)) = &self.core else { return Ok(None) };
        Ok(core.read_pick_at(&self.gpu, &self.renderer, x, y)?.and_then(SurfaceHit::decode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oom() -> cubarium_gpu::wgpu_backend::memory::GpuFault {
        cubarium_gpu::wgpu_backend::memory::GpuFault::OutOfMemory("Out of Memory".into())
    }

    fn secs(t0: Instant, s: f64) -> Instant {
        t0 + std::time::Duration::from_secs_f64(s)
    }

    /// A fit stepping down at every fault (one strike), never retrying within the test.
    fn one_strike() -> FreeFit {
        let mut fit = FreeFit::default();
        fit.set_schedule(FitSchedule { strikes: 1, retry_s: 1e6, retry_max_s: 1e6, forget_s: 1e6, room_margin: 1.0 });
        fit
    }

    /// FREE-CAM-OOM: with one strike, each failure steps down once: halved plant room,
    /// plants without supersampling, then smaller pictures with aspect kept, and finally
    /// nothing.
    #[test]
    fn the_fit_steps_down_once_a_failure_and_ends_drawing_nothing() {
        let t0 = Instant::now();
        let mut fit = one_strike();
        let asked = (1000, 600);
        let full = FitStep { size: asked, plant_cap: None, plant_room: None };
        assert_eq!(fit.plan(asked, 2, t0, |_| true), Some(full), "nothing failed: as configured");
        assert_eq!(fit.plan(asked, 2, t0, |_| true), Some(full), "a step that draws is kept");
        let mut seen = vec![];
        while let Some(step) = fit.plan(asked, 2, t0, |_| true) {
            seen.push(step);
            fit.failed(step.size, &oom(), t0, String::new);
        }
        let want: Vec<FitStep> = std::iter::once(full)
            .chain(std::iter::once(FitStep { size: asked, plant_cap: None, plant_room: Some(2) }))
            .chain(std::iter::once(FitStep { size: asked, plant_cap: Some(1), plant_room: None }))
            .chain(FIT_SCALES.iter().map(|k| FitStep {
                size: (((1000.0 * k) as f32).round() as u32, ((600.0 * k) as f32).round() as u32),
                plant_cap: Some(1),
                plant_room: None,
            }))
            .collect();
        assert_eq!(seen, want);
        assert_eq!(fit.plan(asked, 2, t0, |_| true), None, "past the smallest picture nothing is drawn");
        assert_eq!(fit.faults(), want.len() as u64);
        assert_eq!(fit.notice(), FitNotice::Nothing);
    }

    /// VRAM-FIT: a step down is earned: with two strikes the first fault tries the same step
    /// again, the second steps down; a frame drawn in between clears the strike.
    #[test]
    fn a_step_down_takes_the_configured_strikes_and_a_draw_clears_them() {
        let t0 = Instant::now();
        let mut fit = FreeFit::default();
        fit.set_schedule(FitSchedule { strikes: 2, retry_s: 1e6, ..FitSchedule::default() });
        let asked = (400, 300);
        let full = fit.plan(asked, 2, t0, |_| true).unwrap();
        fit.failed(asked, &oom(), t0, String::new);
        assert_eq!(fit.plan(asked, 2, t0, |_| true), Some(full), "one fault: the same step again");
        fit.drew(t0);
        fit.failed(asked, &oom(), t0, String::new);
        assert_eq!(fit.plan(asked, 2, t0, |_| true), Some(full), "the draw cleared the first strike");
        fit.failed(asked, &oom(), t0, String::new);
        assert_eq!(fit.step(), 1, "two faults in a row: one step down");
    }

    /// A new size starts from full settings again, but skips a step already failing at as
    /// many pixels or fewer; a reset forgets that; unsupersampled plants skip their step.
    #[test]
    fn a_new_size_retries_what_may_fit_and_a_reset_forgets() {
        let t0 = Instant::now();
        let mut fit = one_strike();
        fit.plan((1000, 1000), 2, t0, |_| true);
        fit.failed((1000, 1000), &oom(), t0, String::new);
        assert_eq!(fit.plan((1000, 1000), 2, t0, |_| true).map(|s| s.plant_room), Some(Some(2)));
        let bigger = fit.plan((1200, 1000), 2, t0, |_| true).unwrap();
        assert_eq!(bigger, FitStep { size: (1200, 1000), plant_cap: None, plant_room: Some(2) }, "full failed at fewer pixels: skipped");
        let smaller = fit.plan((800, 600), 2, t0, |_| true).unwrap();
        assert_eq!(smaller, FitStep { size: (800, 600), plant_cap: None, plant_room: None }, "full may fit a smaller picture");
        fit.plan((1000, 1000), 2, t0, |_| true);
        fit.reset();
        assert_eq!(fit.plan((1000, 1000), 2, t0, |_| true).unwrap().plant_cap, None, "a reset forgets what failed");
        fit.failed((1000, 1000), &oom(), t0, String::new);
        assert_eq!(fit.plan((1000, 1000), 1, t0, |_| true).unwrap(), FitStep { size: (750, 750), plant_cap: Some(1), plant_room: None }, "no supersampled plants: their step is skipped");
    }

    /// VRAM-FIT: a remembered failure expires: after `forget_s` a new size tries the step
    /// that failed again.
    #[test]
    fn a_remembered_failure_expires() {
        let t0 = Instant::now();
        let mut fit = FreeFit::default();
        fit.set_schedule(FitSchedule { strikes: 1, retry_s: 1e6, retry_max_s: 1e6, forget_s: 10.0, room_margin: 1.0 });
        fit.plan((1000, 1000), 2, t0, |_| true);
        fit.failed((1000, 1000), &oom(), t0, String::new);
        assert_eq!(fit.plan((1100, 1000), 2, secs(t0, 9.0), |_| true).unwrap().plant_room, Some(2), "still remembered");
        assert_eq!(fit.plan((1200, 1000), 2, secs(t0, 11.0), |_| true).unwrap().plant_room, None, "forgotten: full settings tried again");
    }

    /// VRAM-FIT: **no step is final.** From nothing the fit tries one step up after the wait,
    /// smallest picture first, and climbs back to full quality one step a try once frames
    /// draw again, with no new size asked.
    #[test]
    fn from_nothing_the_fit_climbs_back_to_full_quality_by_itself() {
        let t0 = Instant::now();
        let mut fit = FreeFit::default();
        fit.set_schedule(FitSchedule { strikes: 1, retry_s: 1.0, retry_max_s: 8.0, forget_s: 1e6, room_margin: 1.0 });
        let asked = (800, 600);
        while let Some(s) = fit.plan(asked, 2, t0, |_| true) {
            fit.failed(s.size, &oom(), t0, String::new);
        }
        assert_eq!(fit.plan(asked, 2, secs(t0, 0.5), |_| true), None, "no try before the wait");
        let mut t = 1.0;
        let mut sizes = vec![];
        while fit.step() > 0 {
            let step = fit.plan(asked, 2, secs(t0, t), |_| true).expect("a due try draws");
            sizes.push(step.size);
            fit.drew(secs(t0, t));
            t += 1.0;
            assert!(t < 30.0, "never climbed back");
        }
        assert_eq!(sizes.first(), Some(&(200, 150)), "the smallest picture first");
        assert_eq!(sizes.last(), Some(&asked), "full quality last");
        assert_eq!(sizes.len(), FIT_STEPS - 1, "one step a try");
        assert_eq!(fit.notice(), FitNotice::Full);
    }

    /// VRAM-FIT: a try that fails (no room, or the frame faults) keeps the step earned and
    /// doubles the wait, up to the longest; tries go on for as long as the failure lasts.
    #[test]
    fn failed_tries_back_off_to_the_longest_wait_and_keep_going() {
        let t0 = Instant::now();
        let mut fit = FreeFit::default();
        fit.set_schedule(FitSchedule { strikes: 1, retry_s: 1.0, retry_max_s: 8.0, forget_s: 1e6, room_margin: 1.0 });
        let asked = (800, 600);
        let s = fit.plan(asked, 2, t0, |_| true).unwrap();
        fit.failed(s.size, &oom(), t0, String::new);
        fit.drew(t0);
        // The bytes a pixel known: tries ask for room first, and there is none.
        fit.freed(Some(1000));
        fit.measured(asked, 1000 + 4 * 800 * 600);
        let mut tries_at = vec![];
        let mut t = 0.0;
        while t < 60.0 {
            let before = fit.tries();
            let step = fit.plan(asked, 2, secs(t0, t), |_| false).unwrap();
            assert_eq!(step.plant_room, Some(2), "every frame meanwhile draws at the step earned");
            if fit.tries() > before {
                tries_at.push(t);
            }
            t += 0.25;
        }
        let gaps: Vec<f64> = tries_at.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.len() >= 4, "tries go on: {tries_at:?}");
        assert!(gaps.windows(2).all(|g| g[1] >= g[0] - 0.25), "the wait never shrinks while tries fail: {gaps:?}");
        assert!(gaps.iter().all(|&g| g <= 8.0 + 0.25), "never longer than the longest wait: {gaps:?}");
        assert!(gaps.last().unwrap() >= &7.75, "the wait reaches the longest: {gaps:?}");
        // A frame that faults on a try counts as a failed try, not a step down.
        let step = fit.step();
        let t = secs(t0, 200.0);
        let tried = fit.plan(asked, 2, t, |_| true).unwrap();
        assert_eq!(tried.plant_room, None, "a try back up to full settings");
        fit.failed(tried.size, &oom(), t, String::new);
        assert_eq!(fit.step(), step, "a failed try keeps the step earned");
        assert_eq!(fit.plan(asked, 2, t, |_| true).unwrap().plant_room, Some(2));
    }

    /// VRAM-FIT: the log: one line for the episode's first fault (with the detail), one a
    /// step change and one at full quality again; none for a strike or a failed try.
    #[test]
    fn the_log_has_the_first_fault_each_step_change_and_the_recovery_only() {
        let t0 = Instant::now();
        let mut fit = FreeFit::default();
        fit.set_schedule(FitSchedule { strikes: 2, retry_s: 1.0, retry_max_s: 4.0, forget_s: 1e6, room_margin: 1.0 });
        let asked = (100, 100);
        fit.plan(asked, 2, t0, |_| true);
        fit.failed(asked, &oom(), t0, || "DETAIL".to_string());
        let first = fit.take_notes();
        assert_eq!(first.len(), 1);
        assert!(first[0].contains("100x100") && first[0].contains("Out of Memory") && first[0].contains("DETAIL"), "{first:?}");
        fit.plan(asked, 2, t0, |_| true);
        fit.failed(asked, &oom(), t0, || panic!("the detail is asked once an episode"));
        fit.plan(asked, 2, t0, |_| true);
        let down = fit.take_notes();
        assert_eq!(down.len(), 1, "{down:?}");
        assert!(down[0].contains("job room halved"));
        for i in 0..20 {
            fit.plan(asked, 2, t0, |_| true);
            fit.drew(t0);
            assert!(fit.take_notes().is_empty(), "frame {i} logged");
        }
        let t = secs(t0, 1.0);
        let tried = fit.plan(asked, 2, t, |_| true).unwrap();
        fit.failed(tried.size, &oom(), t, String::new);
        fit.plan(asked, 2, t, |_| true);
        assert!(fit.take_notes().is_empty(), "a failed try is not a step change");
        let t = secs(t0, 10.0);
        fit.plan(asked, 2, t, |_| true);
        fit.drew(t);
        let back = fit.take_notes();
        assert!(back.len() == 1 && back[0].contains("full quality again"), "{back:?}");
    }

    /// VRAM-FIT: the first fault's log entry is one line, though wgpu's error text (and so the
    /// fault's) spans several; the call and label in it are kept.
    #[test]
    fn the_first_fault_is_logged_on_one_line() {
        let t0 = Instant::now();
        let mut fit = FreeFit::default();
        let asked = (100, 100);
        fit.plan(asked, 2, t0, |_| true);
        let fault = cubarium_gpu::wgpu_backend::memory::GpuFault::Validation(
            "Validation Error\n\nCaused by:\n  In Device::create_texture, label = 'core colour'\n    Not enough memory left".into(),
        );
        fit.failed(asked, &fault, t0, || "the app's VRAM 5 MiB;\nthe card 1 MiB free".to_string());
        let notes = fit.take_notes();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(!notes[0].contains('\n') && !notes[0].contains('\r'), "{:?}", notes[0]);
        assert!(notes[0].contains("label = 'core colour'") && notes[0].contains("the card 1 MiB free"), "{:?}", notes[0]);
    }

    /// VRAM-FIT: the notice follows the step earned (a try in flight does not change it).
    #[test]
    fn the_notice_follows_the_step_earned() {
        let t0 = Instant::now();
        let mut fit = one_strike();
        let asked = (400, 400);
        let mut seen = vec![fit.notice()];
        while let Some(s) = fit.plan(asked, 2, t0, |_| true) {
            fit.failed(s.size, &oom(), t0, String::new);
            fit.plan(asked, 2, t0, |_| true);
            seen.push(fit.notice());
        }
        seen.dedup();
        assert_eq!(seen, vec![FitNotice::Full, FitNotice::LowerQuality, FitNotice::LowerResolution, FitNotice::Nothing]);
        let later = secs(t0, 2e6);
        fit.plan(asked, 2, later, |_| true).expect("a try");
        assert_eq!(fit.notice(), FitNotice::Nothing, "a try is not yet earned");
        fit.drew(later);
        assert_eq!(fit.notice(), FitNotice::LowerResolution);
    }

    fn rig() -> FreeRig {
        FreeRig::new(CoreCamera::perspective([100.0, 20.0, 30.0], 0.0, 30.0, FOV_Y_DEG, 80.0))
    }

    /// CLOUDS-R2: with a cloud floor set, the app's framed camera never takes its eye up into
    /// the layer: a zoom asked far past it stops under the floor (drawn under the bend), the
    /// drawn camera too while a tilt steepens, and with no floor the zoom is as before.
    #[test]
    fn under_the_clouds_the_framed_eye_stays_below_the_floor() {
        use cubarium_gpu::wgpu_backend::render_core::clouds::EYE_HEADROOM;
        let cfg = crate::voxel::VoxelConfig::default();
        let projection = crate::voxel::project::Projection {
            s: 1, rise: 1, width: 512, height: 256, depth: 512,
            raster_w: 512, raster_h: 768, base: 768, cropped: false,
        };
        let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
        p.wrap_z = true;
        let size = (1280, 720);
        let floor = 264.0;
        let bend = Bend { at: [0.0, 0.0], k: 1.0 / 2048.0, flat: 128.0 };
        let wraps = Wraps::of(512, 512, true);
        // The eye as the app draws it: tilted under PITCH_MIN, the low-eye floor holds it up.
        let below = |_: &FreeRig, c: CoreCamera| {
            let pitch = c.pitch_deg.max(cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN);
            let e = CoreCamera { pitch_deg: pitch, ..c }.eye();
            floor - bend.centred([c.focus[0], c.focus[2]]).drop_at(e) - e[1]
        };
        for (pitch, steepen) in [(26.565, 0.0), (20.0, 50.0), (2.0, 0.0)] {
            let mut r = FreeRig::new(CoreCamera::perspective([256.0, 63.0, 386.0], 0.0, 30.0, FOV_Y_DEG, 28.0));
            r.target.pitch_deg = pitch;
            r.current.pitch_deg = pitch;
            r.cloud_floor = Some((floor, bend));
            r.zoom_by(200.0);
            for i in 0..240 {
                if i == 60 {
                    r.orbit(0.0, steepen);
                }
                r.advance_over_torus(1.0 / 60.0, wraps, Collide::Off, |_, _| None, size, &p);
                assert!(below(&r, r.current) >= EYE_HEADROOM - 0.05,
                    "pitch {pitch} frame {i}: the drawn eye is {} under the floor", below(&r, r.current));
            }
            assert!(below(&r, r.target) < EYE_HEADROOM + 0.5, "pitch {pitch}: the asked zoom stops at the layer, not short of it");
            // No floor: the same ask is not held to it.
            let mut free = FreeRig::new(CoreCamera { pitch_deg: pitch, ..CoreCamera::perspective([256.0, 63.0, 386.0], 0.0, 30.0, FOV_Y_DEG, 28.0) });
            free.zoom_by(200.0);
            free.advance_over_torus(1.0 / 60.0, wraps, Collide::Off, |_, _| None, size, &p);
            assert!(free.target.zoom > r.target.zoom, "pitch {pitch}: without clouds the camera zooms further");
        }
    }

    #[test]
    fn torus_pitch_cap_eases_zoom_on_the_frame_clock_and_leaves_rings_alone() {
        let cfg = crate::voxel::VoxelConfig::default();
        let projection = crate::voxel::project::Projection {
            s: 1, rise: 1, width: 640, height: 128, depth: 640,
            raster_w: 640, raster_h: 768, base: 768, cropped: false,
        };
        let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
        p.wrap_z = true;
        // The torus haze's own start (today's land's end, by name: the others move the fade).
        p.horizon.end = cubarium_gpu::wgpu_backend::render_core::horizon::LandEnd::Today;
        p.torus_haze_start_worlds = 1.1;
        p.torus_zoom_low_pitch_deg = 32.0;
        p.torus_zoom_steep_pitch_deg = 73.0;
        p.torus_zoom_haze_fraction = 0.84;
        let size = (1600, 900);
        let mut r = FreeRig::new(CoreCamera::perspective([100.0, 20.0, 30.0], 0.0, 20.0, FOV_Y_DEG,
            cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MAX));
        r.ease_s = 0.13;
        r.orbit(0.0, 70.0);
        let before = r.current;
        r.advance_over_torus(0.0, Wraps::of(640, 640, true), Collide::Off, |_, _| None, size, &p);
        assert_eq!(r.current, before, "zero frame time cannot pop zoom or pitch");
        let cap = r.target.zoom;
        assert!(cap < before.zoom);
        let mut ring = r;
        ring.target.zoom = before.zoom;
        p.wrap_z = false;
        ring.advance_over_torus(0.02, Wraps::of(640, 640, false), Collide::Off, |_, _| None, size, &p);
        assert!((ring.current.zoom - before.zoom).abs() < 0.01);
        p.wrap_z = true;
        r.advance_over_torus(0.02, Wraps::of(640, 640, true), Collide::Off, |_, _| None, size, &p);
        assert!(r.current.zoom < before.zoom && r.current.zoom > cap);
        let mut split = FreeRig { current: before, ..r };
        for _ in 0..2 {
            split.advance_over_torus(0.01, Wraps::of(640, 640, true), Collide::Off, |_, _| None, size, &p);
        }
        assert!((r.current.zoom - split.current.zoom).abs() < 0.01, "frame-rate independent zoom ease");
        for _ in 0..160 {
            r.advance_over_torus(0.02, Wraps::of(640, 640, true), Collide::Off, |_, _| None, size, &p);
            let ceiling = r.current.torus_zoom_max(size, p.width.max(p.depth) as f32,
                p.torus_haze_start_worlds, p.torus_zoom_low_pitch_deg, p.torus_zoom_steep_pitch_deg,
                p.torus_zoom_haze_fraction);
            assert!(r.current.zoom <= ceiling + 0.01, "tilt must wait for zoom to fit: {:?}", r.current);
        }
        assert_eq!(r.current, r.target);
        assert_eq!(r.current.zoom, cap);
    }

    #[test]
    fn wheel_uses_the_shown_ray_through_an_ease_and_compounds_before_the_next_frame() {
        let wraps = Wraps::of(128, 64, true);
        let shown = CoreCamera::perspective([120.0, 32.0, 55.0], 0.0, 30.0, 50.0, 100.0);
        let mut rig = FreeRig::new(shown);
        rig.orbit(25.0, 10.0);
        rig.pan_views(0.1, 0.1);
        rig.advance(0.02, wraps); // presenter is already ahead of the delivered frame
        let depth = 100.0 + 32.0 / 0.5;
        rig.zoom_to_ground(shown, depth, 0.5, wraps);
        for (a, b) in rig.current.eye().into_iter().zip(shown.eye()) {
            assert!((a - b).abs() < 1e-4);
        }
        rig.zoom_to_ground(shown, depth, 0.5, wraps);
        assert_eq!(rig.target.zoom, depth / 4.0);
        let ground = rig.target.focus;
        for _ in 0..60 {
            rig.advance(1.0 / 60.0, wraps);
            let cam = rig.camera();
            assert!(cam.focus[1].abs() < 1e-4);
            let p = wraps.nearest(cam.focus, ground);
            let q = cam.view((800, 600)).project(p, (800, 600)).unwrap();
            assert!((q[0] - 400.0).hypot(q[1] - 300.0) < 0.01);
        }
    }

    /// ZOOM-LATCH: a wheel gesture's later notches zoom about the anchor its first notch moved
    /// the focus onto, mid-ease too, compounding, and stop at the first notch's floor. By hand:
    /// the shown camera's middle ray meets the ground `164` voxels out, so the first notch
    /// (0.5) asks 82; three held notches ask 41, 20.5 and 10.25; the floor is 10.
    #[test]
    fn held_wheel_notches_keep_the_first_notchs_anchor_and_its_floor() {
        let wraps = Wraps::of(128, 64, true);
        let shown = CoreCamera::perspective([120.0, 32.0, 55.0], 0.0, 30.0, 50.0, 100.0);
        let mut rig = FreeRig::new(shown);
        let depth = 100.0 + 32.0 / 0.5;
        rig.zoom_to_ground_near(shown, depth, 0.5, wraps, 10.0);
        let anchor = rig.target.focus;
        assert!(anchor[1].abs() < 1e-4, "fixture: the first notch's anchor is on the ground: {anchor:?}");
        assert!((rig.target.zoom - 82.0).abs() < 1e-3, "{}", rig.target.zoom);
        // The same point of the torus (the ease may hand the focus back wrapped).
        let same = |r: &FreeRig| {
            let p = wraps.nearest(r.target.focus, anchor);
            (0..3).all(|i| (r.target.focus[i] - p[i]).abs() < 1e-4)
        };
        for want in [41.0, 20.5, 10.25] {
            rig.advance(0.02, wraps); // the next notch lands mid-ease
            rig.zoom_held(0.5, 10.0);
            assert!(same(&rig), "the anchor held: {:?} vs {anchor:?}", rig.target.focus);
            assert!((rig.target.zoom - want).abs() < 1e-3, "zoom {} vs {want}", rig.target.zoom);
        }
        for _ in 0..5 {
            rig.zoom_held(0.5, 10.0);
        }
        assert_eq!(rig.target.zoom, 10.0, "no nearer than the first notch's floor");
        rig.zoom_held(2.0, 10.0);
        assert!((rig.target.zoom - 20.0).abs() < 1e-3 && same(&rig), "and out again about the same point");
    }

    #[test]
    fn the_drawn_camera_eases_to_the_asked_one_and_lands() {
        let mut r = rig();
        r.orbit(90.0, 20.0);
        r.zoom_by(0.5);
        r.pan_views(0.25, 0.0);
        assert!(r.advance(1.0 / 60.0, 1000));
        let mid = r.current;
        assert!(mid.yaw_deg > 0.0 && mid.yaw_deg < 90.0, "yaw part way: {}", mid.yaw_deg);
        assert!(mid.zoom < 80.0 && mid.zoom > 40.0, "zoom part way: {}", mid.zoom);
        for _ in 0..240 {
            r.advance(1.0 / 60.0, 1000);
        }
        assert_eq!(r.current, r.target);
        assert!(!r.advance(1.0 / 60.0, 1000), "a landed camera does not move");
    }

    #[test]
    fn yaw_eases_the_short_way_round() {
        let mut r = rig();
        r.orbit(-30.0, 0.0); // asked 330
        r.advance(1.0 / 60.0, 1000);
        assert!(r.current.yaw_deg > 300.0, "turned back through 0, not forward: {}", r.current.yaw_deg);
    }

    #[test]
    fn panning_past_the_seam_keeps_both_cameras_on_the_first_lap_together() {
        let mut r = rig();
        r.ease_s = 0.0;
        r.target.focus[0] = 990.0;
        r.advance(0.0, 1000);
        r.ease_s = EASE_S;
        r.target.pan(20.0, 0.0); // asked 1010: wraps to 10
        r.advance(1.0 / 60.0, 1000);
        for _ in 0..240 {
            r.advance(1.0 / 60.0, 1000);
            assert!((0.0..1000.0).contains(&r.current.focus[0]), "drawn focus on the first lap: {}", r.current.focus[0]);
            let gap = r.target.focus[0] - r.current.focus[0];
            assert!((0.0..=20.0).contains(&gap), "eased forward across the seam, never round: {gap}");
        }
        assert!((r.current.focus[0] - 10.0).abs() < 1e-3, "landed at 10: {}", r.current.focus[0]);
    }

    #[test]
    fn following_takes_the_short_way_round_the_ring() {
        let mut r = rig();
        r.look_at([990.0, 5.0, 40.0], 1000);
        assert_eq!(r.target.focus, [-10.0, 5.0, 40.0]);
    }

    /// WRAP-APP: on a torus the follow takes the short way across the z seam too, the ease
    /// never runs the long way round, and the drawn focus stays on the first lap in z.
    #[test]
    fn following_takes_the_short_way_across_the_z_seam_on_a_torus() {
        let torus = Wraps { x: 1000, z: 64 };
        let mut r = FreeRig::new(CoreCamera::perspective([100.0, 20.0, 2.0], 0.0, 30.0, FOV_Y_DEG, 80.0));
        r.look_at([990.0, 5.0, 60.0], torus);
        assert_eq!(r.target.focus, [-10.0, 5.0, -4.0], "x and z the short way");
        for _ in 0..600 {
            r.advance(1.0 / 60.0, torus);
            let z = r.camera().focus[2];
            assert!((0.0..64.0).contains(&z), "the drawn focus on the first lap: {z}");
            assert!(!(3.0..59.0).contains(&z), "never the long way round: {z}");
        }
        let f = r.camera().focus;
        assert!((f[0] - 990.0).abs() < 0.02 && (f[2] - 60.0).abs() < 0.02, "landed on the animal's own lap: {f:?}");
        // On a ring z is taken as asked, the long way being the only way.
        let mut ring = FreeRig::new(CoreCamera::perspective([100.0, 20.0, 2.0], 0.0, 30.0, FOV_Y_DEG, 80.0));
        ring.look_at([990.0, 5.0, 60.0], 1000);
        assert_eq!(ring.target.focus, [-10.0, 5.0, 60.0]);
    }

    /// WRAP-APP: a point's nearest copy is within half a lap of the focus each way that repeats,
    /// and the same point; a ring's z is left alone.
    #[test]
    fn the_nearest_lap_is_within_half_a_lap_each_way_that_repeats() {
        let torus = Wraps::of(64, 48, true);
        for near in [[1.0, 0.0, 1.0], [63.0, 0.0, 47.5], [-30.0, 0.0, 100.0]] {
            for p in [[0.5, 3.0, 0.5], [63.5, 3.0, 47.5], [200.0, 3.0, -70.0]] {
                let q = torus.nearest(near, p);
                assert!((q[0] - near[0]).abs() <= 32.0 + 1e-3 && (q[2] - near[2]).abs() <= 24.0 + 1e-3, "{near:?} {p:?} -> {q:?}");
                assert!(((q[0] - p[0]) / 64.0).fract().abs() < 1e-4 && ((q[2] - p[2]) / 48.0).fract().abs() < 1e-4, "whole laps: {p:?} -> {q:?}");
                assert_eq!(q[1], p[1]);
            }
        }
        let ring = Wraps::of(64, 48, false);
        assert_eq!(ring.nearest([1.0, 0.0, 1.0], [63.5, 3.0, 47.5]), [-0.5, 3.0, 47.5]);
    }

    #[test]
    fn switching_projection_keeps_the_picture_height_at_the_focus() {
        let mut r = rig();
        let h = r.target.picture_height();
        r.set_perspective(false);
        assert_eq!(r.target.projection, Projection::Orthographic);
        assert!((r.target.picture_height() - h).abs() < 1e-3);
        r.set_perspective(true);
        assert!((r.target.zoom - 80.0).abs() < 1e-3, "back to the same distance: {}", r.target.zoom);
    }

    #[test]
    fn the_slicer_steps_from_the_highest_solid_level() {
        assert_eq!(step_slice(None, -1, 50), Some(49));
        assert_eq!(step_slice(Some(49), -3, 50), Some(46));
        assert_eq!(step_slice(Some(49), 1, 50), None);
        assert_eq!(step_slice(Some(1), -5, 50), Some(0));
        assert_eq!(step_slice(None, 2, 50), None);
    }

    #[test]
    fn todays_framing_focuses_on_the_ground_under_the_middle() {
        // s 4, rise 2, base 400: the ray through (40, 300) meets the ground at z 10.
        let c = today_framing(4, 2, 400, [40.0, 300.0], Some(10.0), 64, 30.0, 100.0, (1920, 1080));
        assert_eq!(c.focus, [10.0, 25.0 - 0.5 * 10.0, 10.0]);
        assert_eq!(c.yaw_deg, 0.0);
        assert_eq!(c.pitch_deg, 30.0);
        let v = c.view((1920, 1080));
        let p = v.project(c.focus, (1920, 1080)).unwrap();
        assert!((p[0] - 960.0).abs() < 0.5 && (p[1] - 540.0).abs() < 0.5, "focus at the middle: {p:?}");
    }

    #[test]
    fn brick_tiles_merge_runs_of_columns_and_clip_at_the_edge() {
        // 20×16×20 world: 3×2×3 bricks of 8. Bricks (x, y, z): (0,0,0), (1,1,0) same row,
        // (2,0,0) runs on, (1,0,2) another row.
        let id = |x: u32, y: u32, z: u32| x + 3 * (y + 2 * z);
        let tiles = brick_tiles(&[id(0, 0, 0), id(1, 1, 0), id(2, 0, 0), id(1, 0, 2), id(0, 1, 0)], (20, 16, 20));
        assert_eq!(tiles, vec![TileBox { x: 0..20, z: 0..8 }, TileBox { x: 8..16, z: 16..20 }]);
        assert!(brick_tiles(&[], (20, 16, 20)).is_empty());
    }

    /// A hill 30 voxels high everywhere off z 40..60 (the focus's ground is 0).
    fn hill(_x: i32, z: i32) -> Option<f32> {
        Some(if (40..60).contains(&z) { 0.0 } else { 30.0 })
    }

    #[test]
    fn the_lift_tilts_up_just_enough_and_off_or_orthographic_leave_the_tilt() {
        // Looking +z from 80 back at 10°: the eye is at z ≈ -29, y ≈ 14, under the hill.
        let cam = CoreCamera::perspective([100.0, 0.0, 50.0], 0.0, 10.0, FOV_Y_DEG, 80.0);
        assert!(cam.eye()[1] < 30.0);
        let c = Collide::Lift { margin: 1.0 };
        let p = lifted_pitch(&cam, c, &hill);
        let mut lifted = cam;
        lifted.pitch_deg = p;
        assert!(lifted.eye()[1] >= 31.0 - 1e-3, "clear: {:?}", lifted.eye());
        lifted.pitch_deg = p - 0.05;
        assert!(lifted.eye()[1] < 31.0, "and no higher than needed: {p}");
        assert_eq!(lifted_pitch(&cam, Collide::Off, &hill), 10.0);
        let mut ortho = cam;
        ortho.projection = Projection::Orthographic;
        assert_eq!(lifted_pitch(&ortho, c, &hill), 10.0);
        // Cut at level 4: the hill shows 5 high, and the eye at y ≈ 14 is clear.
        let mut cut = cam;
        cut.slice = Some(4);
        assert_eq!(lifted_pitch(&cut, c, &hill), 10.0);
    }

    #[test]
    fn the_drawn_camera_lands_lifted_keeps_the_asked_tilt_and_comes_back_down() {
        let mut r = FreeRig::new(CoreCamera::perspective([100.0, 0.0, 50.0], 0.0, 40.0, FOV_Y_DEG, 80.0));
        r.orbit(0.0, -30.0); // asked 10°: under the hill
        let c = Collide::Lift { margin: 1.0 };
        for _ in 0..240 {
            r.advance_over(1.0 / 60.0, 1000, c, hill);
            assert!(r.current.eye()[1] >= 31.0 - 1e-3, "the drawn eye stays clear: {:?}", r.current.eye());
        }
        assert_eq!(r.target.pitch_deg, 10.0, "the asked tilt is kept");
        let landed = r.current;
        assert!(landed.pitch_deg > 10.0 && landed.pitch_deg < 40.0);
        assert!(!r.advance_over(1.0 / 60.0, 1000, c, hill), "a lifted camera that landed does not move");
        assert_eq!(r.current, landed);
        for _ in 0..240 {
            r.advance_over(1.0 / 60.0, 1000, c, |_, _| Some(0.0));
        }
        assert_eq!(r.current, r.target, "flat ground: down to the asked tilt");
    }

    #[test]
    fn a_surface_texel_decodes_and_sky_is_none() {
        let cell = 5 | 7 << 12 | 9 << 21;
        let info = 1 | 1 << 11 | 2 << 13;
        let hit = SurfaceHit::decode([cell, info, 12.5f32.to_bits(), 0]).unwrap();
        assert_eq!(hit, SurfaceHit { cell: [5, 7, 9], face: 1, kind: 1, material: 2, depth: 12.5, plant_slot: None });
        assert_eq!(SurfaceHit::decode([0, 7, 0, 0]), None);
        assert_eq!(hit.figure(), None, "terrain names no figure");
    }

    /// FIGURE-PICK: the figure pass's texel (`rcore_figure.wgsl`'s composite: x the frame
    /// index, y kind 3 alone) gives back the whole index, past the cell's 12-bit x.
    #[test]
    fn a_figure_texel_names_its_frame_index() {
        for index in [0u32, 1, 4095, 4096, 1 << 21 | 77] {
            let hit = SurfaceHit::decode([index, 3 << 11, 2.5f32.to_bits(), 0]).expect("a figure texel is a hit");
            assert_eq!((hit.kind, hit.figure(), hit.depth), (3, Some(index as usize), 2.5));
        }
    }

    // --- APP-LOCKED-ORTHO: the locked view ---------------------------------------------

    /// Ease `r` for `secs` seconds at 60 frames a second, on a ring 4096 wide.
    fn run(r: &mut FreeRig, secs: f32) {
        for _ in 0..(secs * 60.0).round() as usize {
            r.advance(1.0 / 60.0, 4096);
        }
    }

    #[test]
    fn locking_goes_orthographic_from_the_nearest_side_at_the_elevation_keeping_the_picture() {
        let mut r = rig();
        r.orbit(100.0, 20.0);
        run(&mut r, 2.0);
        let tall = r.current.picture_height();
        r.lock(26.5);
        assert_eq!(r.lock.map(|l| (l.side, l.top)), Some((1, false)), "yaw 100 is nearest side 1");
        assert_eq!(r.target.projection, Projection::Orthographic);
        assert_eq!(r.current.projection, Projection::Orthographic, "the projection changes at once");
        assert!((r.current.picture_height() - tall).abs() < 1e-3 * tall, "the picture's height is kept");
        run(&mut r, 2.0);
        assert!((r.current.yaw_deg - 90.0).abs() < 0.01 && (r.current.pitch_deg - 26.5).abs() < 0.01,
            "it settles on the side at the elevation: {:?}", r.current);
    }

    #[test]
    fn locked_orbit_does_nothing_and_a_side_snap_eases_the_short_way() {
        let mut r = rig();
        r.lock(30.0);
        run(&mut r, 1.0);
        let before = r.target;
        r.orbit(45.0, 20.0);
        assert_eq!(r.target, before, "orbit and tilt are ignored while locked");
        r.turn_side(-1);
        assert_eq!(r.target.yaw_deg, 270.0);
        // Each frame moves the drawn camera part of the way, never past the goal, always
        // through the quarter between 0 and 270 (the short way), never by 90 or 180.
        let mut last = 0.0f32;
        for _ in 0..90 {
            r.advance(1.0 / 60.0, 4096);
            let back = (360.0 - r.current.yaw_deg).rem_euclid(360.0);
            assert!(back >= last - 1e-3 && back <= 90.0 + 1e-3, "short way, monotonic: {back} after {last}");
            assert!(back - last < 45.0, "no frame jumps half the turn: {last} -> {back}");
            last = back;
        }
        assert!((r.current.yaw_deg - 270.0).abs() < 0.01, "lands on the side");
        r.turn_side(5);
        assert_eq!(r.lock.map(|l| l.side), Some(0), "sides wrap round four");
    }

    #[test]
    fn top_down_and_back_keep_the_side_and_unlocking_frees_the_camera() {
        let mut r = rig();
        r.lock(30.0);
        r.turn_side(2);
        r.set_top(true);
        run(&mut r, 2.0);
        assert!((r.current.pitch_deg - 90.0).abs() < 0.01 && (r.current.yaw_deg - 180.0).abs() < 0.01);
        r.set_top(false);
        run(&mut r, 2.0);
        assert!((r.current.pitch_deg - 30.0).abs() < 0.01, "back at the elevation");
        let tall = r.current.picture_height();
        r.unlock(true);
        assert!(r.lock.is_none() && matches!(r.current.projection, Projection::Perspective { .. }));
        assert!((r.current.picture_height() - tall).abs() < 1e-3 * tall, "the picture's height is kept");
        r.orbit(10.0, 5.0);
        assert!((r.target.yaw_deg - 190.0).abs() < 1e-3 && (r.target.pitch_deg - 35.0).abs() < 1e-3, "free again");
        // Free, the side keys do nothing.
        let before = r.target;
        r.turn_side(1);
        r.set_top(true);
        assert_eq!(r.target, before);
    }

    #[test]
    fn a_locked_pan_moves_the_focus_across_the_side_looked_from() {
        let mut r = rig();
        r.lock(30.0);
        r.turn_side(1);
        let f = r.target.focus;
        r.pan_views(1.0, 0.0);
        let h = r.target.picture_height();
        // Side 1 looks toward +x; its right is -z.
        assert!((r.target.focus[2] - (f[2] - h)).abs() < 1e-3 && (r.target.focus[0] - f[0]).abs() < 1e-3,
            "{:?} from {:?}", r.target.focus, f);
        let z = r.target.zoom;
        r.zoom_by(0.5);
        assert!((r.target.zoom - z * 0.5).abs() < 1e-3, "the wheel's zoom works locked");
    }

    // --- APP-LOCKED-ORTHO-2: framing, the zoom-out cap, a ring's two sides ---------------

    /// Params of a `width x height x depth` world, a torus when `torus`.
    fn world_params(width: u32, height: u32, depth: u32, torus: bool) -> cubarium_gpu::voxel::VoxelParams {
        world_params_at(width, height, depth, torus, crate::voxel::VoxelConfig::default().sim.world.voxel_m)
    }

    /// [`world_params`] on a world of `voxel_m` metre voxels (VIEW-DISTANCE: the horizon, and
    /// so the torus zoom ceiling read from its fade start, is in metres).
    fn world_params_at(width: u32, height: u32, depth: u32, torus: bool, voxel_m: f64) -> cubarium_gpu::voxel::VoxelParams {
        let mut cfg = crate::voxel::VoxelConfig::default();
        cfg.sim.world.voxel_m = voxel_m;
        let projection = crate::voxel::project::Projection {
            s: 1, rise: 1, width, height, depth,
            raster_w: width as u16, raster_h: (height + depth) as u16, base: (height + depth) as i32, cropped: false,
        };
        let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
        p.wrap_z = torus;
        p
    }

    /// HORIZON: the app's free camera tilts up to its configured lowest tilt (above the
    /// horizon by default) and no further; set to today's 5 degrees it stops there as before.
    #[test]
    fn the_free_camera_tilts_to_the_configured_limit_and_no_further() {
        use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN;
        let size = (1920, 1080);
        let mut p = world_params(64, 32, 64, true);
        assert!(p.camera_pitch_min_deg < 0.0, "the app's default looks above the horizon");
        for limit in [p.camera_pitch_min_deg, PITCH_MIN, -20.0] {
            p.camera_pitch_min_deg = limit;
            let mut r = FreeRig::new(CoreCamera::perspective([32.0, 10.0, 32.0], 0.0, 45.0, FOV_Y_DEG, 40.0));
            step(&mut r, &p, size, 1);
            r.orbit(0.0, -200.0);
            assert_eq!(r.target.pitch_deg, limit, "a key turn stops at {limit}");
            r.orbit(0.0, 100.0);
            r.grab(Some([32.0, 0.0, 40.0]), Wraps::of(p.width, p.depth, p.wrap_z));
            r.drag_orbit(0.0, -200.0);
            assert!((r.target.pitch_deg - limit).abs() < 1e-4, "a drag about a pivot stops at {limit}");
            step(&mut r, &p, size, 600);
            assert!((r.current.pitch_deg - limit).abs() < 0.02, "the drawn camera lands at {limit}: {}", r.current.pitch_deg);
        }
        // A rig the app never framed keeps today's limit.
        let mut bare = FreeRig::new(CoreCamera::perspective([0.0; 3], 0.0, 45.0, FOV_Y_DEG, 40.0));
        bare.orbit(0.0, -200.0);
        assert_eq!(bare.target.pitch_deg, PITCH_MIN);
    }

    /// HORIZON: across the tilts from today's lowest (5 degrees down) to the limit (10 up), over
    /// flat ground with CAM-COLLIDE on, the drawn eye never goes into the ground or below the
    /// height it had at 5 degrees over the focus; at and above 5 degrees nothing is lifted (the
    /// camera orbits its focus as before); the asked camera keeps its tilt and focus. An
    /// orthographic view stops at today's 5 degrees.
    #[test]
    fn a_low_tilt_lifts_its_head_instead_of_putting_the_eye_under_the_ground() {
        use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN;
        let size = (1920, 1080);
        let p = world_params(64, 32, 64, true);
        let ground = |_: i32, _: i32| Some(10.0f32);
        let terrain = clear::Columns(ground);
        let wraps = Wraps::of(p.width, p.depth, p.wrap_z);
        let focus = [32.0, 10.0, 32.0];
        let zoom = 28.0;
        // At the opening's 28 voxels a 5-degree eye is 2.4 voxels over this ground, inside
        // CAM-COLLIDE's clearance, which lifts it as it did before the horizon; at 80 voxels
        // nothing but the orbit places it.
        for (zoom, pitch) in [28.0, 80.0].into_iter().flat_map(|z| [45.0, 5.0, 0.0, -5.0, -10.0].map(|p| (z, p))) {
            let mut r = FreeRig::new(CoreCamera::perspective(focus, 0.0, 45.0, FOV_Y_DEG, zoom));
            r.advance_framed(1.0 / 60.0, wraps, COLLIDE, ground, Some(&terrain), size, &p);
            r.orbit(0.0, pitch - 45.0);
            for _ in 0..600 {
                r.advance_framed(1.0 / 60.0, wraps, COLLIDE, ground, Some(&terrain), size, &p);
            }
            assert!((r.target.pitch_deg - pitch).abs() < 1e-4, "asked {pitch}: {}", r.target.pitch_deg);
            assert_eq!(r.target.focus, focus, "the asked focus is kept at {pitch}");
            let eye = r.current.eye();
            // (the zoom as the torus's ceiling left it)
            // Where the camera stood before the horizon: on its orbit, lifted clear of the ground.
            let rest = (focus[1] + r.current.zoom * pitch.max(PITCH_MIN).to_radians().sin()).max(10.0 + clear::EYE_CLEARANCE);
            assert!(eye[1] >= 10.0 + clear::EYE_CLEARANCE - 1e-3, "{zoom} {pitch}: the eye at {} is in the ground", eye[1]);
            if pitch >= PITCH_MIN {
                assert!((eye[1] - rest).abs() < 0.01, "{zoom} {pitch}: the eye orbits the focus as before ({} vs {rest})", eye[1]);
                assert!(low_eye_floor(&r.current).is_none(), "{zoom} {pitch}: no horizon floor at today's tilts");
            } else {
                assert!(eye[1] >= rest - 0.01, "{zoom} {pitch}: the eye at {} dropped below its height at {PITCH_MIN} ({rest})", eye[1]);
                assert!((r.current.pitch_deg - pitch).abs() < 0.02, "{pitch}: the drawn view keeps the asked tilt");
            }
        }
        let mut ortho = FreeRig::new(CoreCamera::orthographic(focus, 0.0, 45.0, 60.0));
        step(&mut ortho, &p, size, 1);
        ortho.orbit(0.0, -60.0);
        assert_eq!(ortho.target.pitch_deg, PITCH_MIN, "orthographic has no horizon to look at");
        let mut flip = FreeRig::new(CoreCamera::perspective(focus, 0.0, 45.0, FOV_Y_DEG, zoom));
        step(&mut flip, &p, size, 1);
        flip.orbit(0.0, -55.0);
        flip.set_perspective(false);
        assert_eq!(flip.target.pitch_deg, PITCH_MIN, "turned orthographic, it comes back to today's lowest tilt");
    }

    /// A locked rig framed afresh on `p` at `size` as the app frames one.
    fn framed(p: &cubarium_gpu::voxel::VoxelParams, size: (u32, u32), focus: [f32; 3]) -> FreeRig {
        let mut r = FreeRig::new(CoreCamera::orthographic(focus, 0.0, 33.7, 400.0));
        r.set_two_sided(!p.wrap_z);
        r.lock(33.7);
        r.frame_locked(LockedWorld::of(p), size);
        r
    }

    fn step(r: &mut FreeRig, p: &cubarium_gpu::voxel::VoxelParams, size: (u32, u32), frames: usize) {
        let wraps = Wraps::of(p.width, p.depth, p.wrap_z);
        for _ in 0..frames {
            r.advance_over_torus(1.0 / 60.0, wraps, Collide::Off, |_, _| None, size, p);
        }
    }

    /// The picture rows (y down) of the strip's box corners, drawn by the asked camera.
    fn box_rows(r: &FreeRig, p: &cubarium_gpu::voxel::VoxelParams, size: (u32, u32)) -> (f32, f32) {
        let view = r.target.view(size);
        let x = r.target.focus[0];
        let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
        for y in [0.0, p.height as f32] {
            for z in [0.0, p.depth as f32] {
                let s = view.project([x, y, z], size).expect("in front");
                top = top.min(s[1]);
                bottom = bottom.max(s[1]);
            }
        }
        (top, bottom)
    }

    #[test]
    fn a_ring_turns_between_its_two_long_sides_and_a_torus_between_four() {
        let size = (1920, 1080);
        let ring = world_params(640, 128, 96, false);
        let mut r = framed(&ring, size, [320.0, 50.0, 48.0]);
        let mut seen = vec![r.lock.unwrap().side];
        for steps in [1, 1, -1, 3] {
            r.turn_side(steps);
            seen.push(r.lock.unwrap().side);
        }
        assert_eq!(seen, vec![0, 2, 0, 2, 0], "Q/E flip between the long sides");
        // Re-locked from a free camera looking along the ring, it takes a long side.
        for (yaw, side) in [(80.0, 0), (100.0, 2), (260.0, 2), (280.0, 0)] {
            r.unlock(true);
            r.orbit(yaw - r.target.yaw_deg, 0.0);
            r.lock(33.7);
            assert_eq!(r.lock.unwrap().side, side, "re-locked from yaw {yaw}");
        }
        // A view locked on a short side that comes onto a ring turns to a long one.
        let mut four = framed(&world_params(512, 128, 512, true), size, [256.0, 50.0, 256.0]);
        four.turn_side(1);
        assert_eq!(four.lock.unwrap().side, 1, "a torus has all four sides");
        four.set_two_sided(true);
        assert_eq!(four.lock.unwrap().side % 2, 0);
        assert_eq!(four.target.yaw_deg, four.lock.unwrap().yaw_deg());
    }

    #[test]
    fn a_locked_torus_opens_and_stays_under_one_world() {
        for size in [(1920, 1080), (3840, 2160), (1080, 1920)] {
            let aspect = size.0 as f32 / size.1 as f32;
            // World 5's map: 512 voxels of 0.125 m. The ceiling follows the horizon's fade start,
            // in metres since VIEW-DISTANCE (86.4 m: 1.35 widths here, as before); a coarser
            // voxel on the same 512 voxels is a smaller map and closes it nearer.
            let p = world_params_at(512, 128, 512, true, 0.125);
            let mut r = framed(&p, size, [256.0, 60.0, 256.0]);
            for side in 0..4 {
                for top in [false, true] {
                    r.set_top(top);
                    step(&mut r, &p, size, 120);
                    let (h, s) = (r.target.zoom, r.target.pitch_deg.to_radians().sin());
                    let open = h * aspect < 512.0 * 0.9 && h / s < 512.0 * 0.9;
                    if side == 0 && !top {
                        assert!(open, "{size:?}: opens well under one world: {h} tall at pitch {}", r.target.pitch_deg);
                    }
                    // Zoomed far out: held at most one world across and up the picture.
                    r.zoom_by(50.0);
                    step(&mut r, &p, size, 240);
                    let h = r.current.zoom;
                    assert!(h * aspect <= 512.0 + 0.5 && h / s <= 512.0 + 0.5,
                        "{size:?} side {side} top {top}: {h} tall frames more than a world");
                    assert!(h * aspect > 400.0 || h / s > 400.0, "{size:?}: the cap is not far under a world ({h})");
                    r.zoom_by(0.2);
                    step(&mut r, &p, size, 240);
                }
                r.turn_side(1);
            }
        }
    }

    #[test]
    fn a_locked_ring_side_shows_its_whole_width_sitting_on_the_bottom_edge() {
        let size = (1920, 1080);
        let p = world_params(640, 128, 96, false);
        for side in [0, 2] {
            let mut r = framed(&p, size, [320.0, 57.0, 58.0]);
            r.turn_side(side / 2);
            step(&mut r, &p, size, 240);
            assert!((r.target.zoom * 16.0 / 9.0 - 640.0).abs() < 0.5, "side {side}: the ring's width is the picture's");
            let (top, bottom) = box_rows(&r, &p, size);
            assert!((bottom - 1080.0).abs() < 0.5, "side {side}: the strip's floor sits on the bottom edge ({bottom})");
            assert!(top > 0.0, "side {side}: the whole strip is in the picture ({top})");
            // Panning down or up does not move it off the bottom edge while it is shorter than
            // the picture.
            for forward in [-0.5, 0.5] {
                r.pan_views(0.0, forward);
                step(&mut r, &p, size, 240);
                let (_, bottom) = box_rows(&r, &p, size);
                assert!((bottom - 1080.0).abs() < 0.5, "side {side}: panned {forward}: floor at {bottom}");
            }
            // Zoomed in, the picture pans within the strip, never past its floor or top.
            r.zoom_by(0.25);
            for forward in [-2.0, 2.0] {
                r.pan_views(0.0, forward);
                step(&mut r, &p, size, 240);
                let (top, bottom) = box_rows(&r, &p, size);
                assert!(bottom >= 1080.0 - 0.5 && top <= 0.5, "side {side}: zoomed in, the strip covers the picture ({top}, {bottom})");
            }
        }
    }

    #[test]
    fn a_locked_ring_from_above_fills_the_picture_and_comes_back_to_its_side_framing() {
        let size = (1920, 1080);
        let p = world_params(640, 128, 96, false);
        let mut r = framed(&p, size, [320.0, 57.0, 58.0]);
        step(&mut r, &p, size, 240);
        let side = r.target;
        r.set_top(true);
        step(&mut r, &p, size, 300);
        assert!(r.current.zoom <= 96.0 + 0.01, "from above the strip's depth is the picture's height or less");
        let (top, bottom) = box_rows(&r, &p, size);
        assert!(top <= 0.5 && bottom >= 1080.0 - 0.5, "the strip's top covers the picture ({top}, {bottom})");
        r.pan_views(0.0, 3.0);
        step(&mut r, &p, size, 240);
        let (top, bottom) = box_rows(&r, &p, size);
        assert!(top <= 0.5 && bottom >= 1080.0 - 0.5, "a pan keeps it covered ({top}, {bottom})");
        r.set_top(false);
        step(&mut r, &p, size, 300);
        assert!((r.target.zoom - side.zoom).abs() < 1e-3, "back from above, the side's picture height");
        let (_, bottom) = box_rows(&r, &p, size);
        assert!((bottom - 1080.0).abs() < 0.5, "and its floor on the bottom edge ({bottom})");
    }
}

/// APP-LOCKED-ORTHO, the independent pass: the locked view checked against Wrysk's decision
/// (four cardinal sides or straight down, orthographic; Q/E a quarter turn the short way;
/// pan and zoom keep the orientation; V frees and re-locks to the nearest side), with the
/// picture itself ([`CoreCamera::view`]'s projection) as the oracle where one is needed. The
/// elevation and ease rate are explicit inputs; nothing tuned is pinned.
///
/// APP-LOCKED-ORTHO-2: four sides are a torus's (the rig's `two_sided` off, as the app sets it
/// for a torus); a ring's view turns between its two long sides only, checked in
/// `tests::a_ring_turns_between_its_two_long_sides_and_a_torus_between_four`. `RING` below is
/// only the wide lap the ease keeps its focus on; the sides do not depend on it.
#[cfg(test)]
mod locked_indep {
    use super::*;

    const SIZE: (u32, u32) = (800, 600);
    const ELEV: f32 = 30.0;
    const RING: u32 = 1 << 14;

    fn free_rig() -> FreeRig {
        FreeRig::new(CoreCamera::perspective([500.0, 20.0, 300.0], 0.0, 40.0, FOV_Y_DEG, 120.0))
    }

    fn locked(side: i32) -> FreeRig {
        let mut r = free_rig();
        r.set_two_sided(false); // a torus: four sides
        r.lock(ELEV);
        r.turn_side(side);
        settle(&mut r);
        r
    }

    /// Ease until the drawn camera lands (bounded: 20 s of 60 Hz frames).
    fn settle(r: &mut FreeRig) {
        for _ in 0..1200 {
            if !r.advance(1.0 / 60.0, RING) {
                return;
            }
        }
        panic!("the drawn camera never landed: {:?} -> {:?}", r.current, r.target);
    }

    /// Circular distance between two yaws, degrees in [0, 180].
    fn yaw_gap(a: f32, b: f32) -> f32 {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    }

    fn assert_ortho(r: &FreeRig, when: &str) {
        assert_eq!(r.target.projection, Projection::Orthographic, "asked camera {when}");
        assert_eq!(r.current.projection, Projection::Orthographic, "drawn camera {when}");
    }

    #[test]
    fn four_quarter_turns_come_back_and_a_turn_then_its_inverse_is_the_identity() {
        for start in 0..4 {
            let mut r = locked(start);
            let (side, asked) = (r.lock.unwrap().side, r.target);
            for _ in 0..4 {
                r.turn_side(-1); // Q
            }
            assert_eq!((r.lock.unwrap().side, r.target), (side, asked), "four Q from side {side}");
            for _ in 0..4 {
                r.turn_side(1); // E
            }
            assert_eq!((r.lock.unwrap().side, r.target), (side, asked), "four E from side {side}");
            r.turn_side(-1);
            r.turn_side(1);
            assert_eq!((r.lock.unwrap().side, r.target), (side, asked), "Q then E from side {side}");
            assert!(!r.advance(1.0 / 60.0, RING), "Q then E before a frame moves nothing (side {side})");
            // Q, a few frames of the ease, then E: back on the start side, never the long way.
            r.turn_side(-1);
            for _ in 0..3 {
                r.advance(1.0 / 60.0, RING);
            }
            let away = yaw_gap(r.current.yaw_deg, asked.yaw_deg);
            assert!(away > 0.0 && away < 90.0, "part way after 3 frames: {away}");
            r.turn_side(1);
            for _ in 0..600 {
                r.advance(1.0 / 60.0, RING);
                assert!(yaw_gap(r.current.yaw_deg, asked.yaw_deg) <= away + 1e-3, "E eases straight back");
            }
            assert!(yaw_gap(r.current.yaw_deg, asked.yaw_deg) < 0.01, "back on side {side}");
        }
    }

    #[test]
    fn every_quarter_turn_eases_the_short_way_including_across_north() {
        // Each side, each way: the drawn yaw moves monotonically through the 90 degrees between
        // the two sides (so across 0/360 from side 3 to 0 and from 0 to 3), part way per frame.
        for start in 0..4 {
            for step in [1, -1, 3, -3] {
                let mut r = locked(start);
                let from = r.current.yaw_deg;
                r.turn_side(step);
                let to = r.target.yaw_deg;
                assert!((yaw_gap(from, to) - 90.0).abs() < 1e-3, "{start}{step:+}: a quarter turn apart");
                // Signed progress along the short way, 0 at `from` and 90 at `to`.
                let dir = ((to - from + 540.0).rem_euclid(360.0) - 180.0).signum();
                let progress = |yaw: f32| ((yaw - from) * dir).rem_euclid(360.0);
                r.advance(1.0 / 60.0, RING);
                let first = progress(r.current.yaw_deg);
                assert!(first > 0.0 && first < 90.0 - 1e-3, "{start}{step:+}: no pop, part way: {first}");
                let mut last = first;
                for _ in 0..600 {
                    r.advance(1.0 / 60.0, RING);
                    let p = progress(r.current.yaw_deg);
                    let p = if p > 270.0 { p - 360.0 } else { p }; // landing exactly on `from`'s side of 0
                    assert!(p >= last - 1e-3 && p <= 90.0 + 1e-3, "{start}{step:+}: short way, monotonic: {last} -> {p}");
                    last = p;
                }
                assert!(yaw_gap(r.current.yaw_deg, to) < 0.01, "{start}{step:+}: lands on the side");
            }
        }
    }

    #[test]
    fn the_locked_view_stays_orthographic_and_oriented_through_snaps_pans_zooms_and_top() {
        let mut r = locked(0);
        assert_ortho(&r, "after locking");
        let inputs: [&dyn Fn(&mut FreeRig); 9] = [
            &|r| r.turn_side(1),
            &|r| r.pan_views(0.3, -0.2),
            &|r| r.zoom_by(0.5),
            &|r| r.pan_pixels(40.0, -25.0, SIZE),
            &|r| r.set_top(true),
            &|r| r.zoom_by(3.0),
            &|r| r.orbit(30.0, -15.0),
            &|r| r.set_top(false),
            &|r| r.turn_side(-3),
        ];
        for (i, input) in inputs.iter().enumerate() {
            let lock = r.lock.unwrap();
            input(&mut r);
            assert_ortho(&r, &format!("on input {i}"));
            for _ in 0..30 {
                r.advance(1.0 / 60.0, RING);
                assert_ortho(&r, &format!("easing after input {i}"));
            }
            settle(&mut r);
            let now = r.lock.unwrap();
            // Pans, zooms and orbits keep the side and the tilt; only Q/E and T change them.
            if !matches!(i, 0 | 4 | 7 | 8) {
                assert_eq!(now, lock, "input {i} kept the lock");
            }
            assert!(yaw_gap(r.current.yaw_deg, now.yaw_deg()) < 0.01, "input {i}: drawn yaw on the side");
            let pitch = if now.top { 90.0 } else { ELEV };
            assert!((r.current.pitch_deg - pitch).abs() < 0.01, "input {i}: drawn pitch {}", r.current.pitch_deg);
        }
        assert_eq!(r.lock.map(|l| (l.side, l.top)), Some((2, false)), "+1 then -3 is two sides on");
    }

    #[test]
    fn locking_an_already_locked_view_keeps_its_side_and_top() {
        // The app asks for the lock again whenever the free camera is re-applied (colony mode,
        // the map editor): that must not drop the side or the top-down view.
        let mut r = locked(2);
        r.set_top(true);
        settle(&mut r);
        r.lock(ELEV);
        assert_eq!(r.lock.map(|l| (l.side, l.top)), Some((2, true)));
        r.lock(40.0); // a new world's elevation
        assert_eq!(r.lock.map(|l| (l.side, l.top)), Some((2, true)), "a new elevation keeps side and top");
        r.set_top(false);
        settle(&mut r);
        assert!((r.current.pitch_deg - 40.0).abs() < 0.01 && yaw_gap(r.current.yaw_deg, 180.0) < 0.01);
    }

    #[test]
    fn top_down_and_back_restores_each_side_and_its_elevation() {
        for side in 0..4 {
            let mut r = locked(side);
            let (yaw, focus, zoom) = (r.current.yaw_deg, r.current.focus, r.current.zoom);
            r.set_top(true);
            settle(&mut r);
            assert!((r.current.pitch_deg - 90.0).abs() < 0.01, "side {side}: straight down");
            assert_ortho(&r, "from the top");
            let f = r.camera().view(SIZE).forward;
            assert!(f[0].abs() < 1e-4 && f[2].abs() < 1e-4 && f[1] < -0.9999, "side {side}: looking down {f:?}");
            r.set_top(false);
            settle(&mut r);
            assert!(yaw_gap(r.current.yaw_deg, yaw) < 0.01, "side {side}: back on the same side");
            assert!((r.current.pitch_deg - ELEV).abs() < 0.01, "side {side}: back at the elevation");
            assert_eq!((r.current.focus, r.current.zoom), (focus, zoom), "side {side}: the framing kept");
        }
    }

    #[test]
    fn re_locking_takes_the_nearest_side_from_any_free_yaw_and_ties_break_one_way() {
        // From a free camera at yaw y (tilted and zoomed freely), locking again turns at most
        // 45 degrees, to a side whose yaw is a multiple of 90, back at the elevation.
        // A sweep, plus each side of each tie by a quarter degree.
        let mut yaws: Vec<f32> = (0..97).map(|i| i as f32 * 3.7).collect();
        for k in 0..4 {
            let tie = 45.0 + 90.0 * k as f32;
            yaws.extend([tie - 0.25, tie + 0.25]);
        }
        for y in yaws {
            let mut r = locked(0);
            r.unlock(true);
            r.orbit(y, 25.0);
            r.zoom_by(0.7);
            settle(&mut r);
            let asked = r.target.yaw_deg;
            r.lock(ELEV);
            let l = r.lock.unwrap();
            assert!(!l.top, "re-locks to a side");
            let gap = yaw_gap(l.yaw_deg(), asked);
            if (asked.rem_euclid(90.0) - 45.0).abs() > 1e-2 {
                assert!(gap < 45.0, "yaw {asked}: side {} is {gap} away, not the nearest", l.side);
            }
            settle(&mut r);
            assert_ortho(&r, "re-locked");
            assert!(yaw_gap(r.current.yaw_deg, l.yaw_deg()) < 0.01 && (r.current.pitch_deg - ELEV).abs() < 0.01,
                "yaw {asked}: drawn on side {} at the elevation: {:?}", l.side, r.current);
        }
        let mut ties = Vec::new();
        // Exact ties, each of the four, all broken toward the same rotational neighbour.
        for k in 0..4 {
            let mut r = locked(0);
            r.unlock(true);
            r.orbit(45.0 + 90.0 * k as f32, 0.0);
            let asked = r.target.yaw_deg;
            r.lock(ELEV);
            let l = r.lock.unwrap();
            assert!((yaw_gap(l.yaw_deg(), asked) - 45.0).abs() < 1e-3, "tie {asked}: a neighbour, side {}", l.side);
            ties.push((asked, ((l.yaw_deg() - asked).rem_euclid(360.0) - 45.0).abs() < 1e-3));
        }
        assert!(ties.iter().all(|t| t.1 == ties[0].1), "ties all break the same way round: {ties:?}");
    }

    /// Screen position of world point `p` drawn by `r`'s asked camera.
    fn on_screen(r: &FreeRig, p: [f32; 3]) -> [f32; 2] {
        let s = r.target.view(SIZE).project(p, SIZE).expect("in front");
        [s[0], s[1]]
    }

    #[test]
    fn a_locked_pan_moves_along_the_ground_as_the_picture_faces_on_every_side() {
        // Side 0 is today's view (looking toward +z, screen right +x: CoreView::oblique). The
        // sides are quarter turns of that camera, not mirror images, so screen right is always
        // up x forward: forward +z -> +x, +x -> -z, -z -> -x, -x -> +z.
        let mut forwards = Vec::new();
        for side in 0..4 {
            for top in [false, true] {
                let mut r = locked(side);
                r.set_top(top);
                settle(&mut r);
                let (f, _, _) = r.target.basis();
                let fh = { let n = (f[0] * f[0] + f[2] * f[2]).sqrt(); [f[0] / n, f[2] / n] };
                let fh = if top {
                    // Straight down, the picture's up is the side's forward.
                    let (_, _, u) = r.target.basis();
                    let n = (u[0] * u[0] + u[2] * u[2]).sqrt();
                    [u[0] / n, u[2] / n]
                } else { fh };
                assert!(fh[0].abs() < 1e-4 || fh[1].abs() < 1e-4, "side {side}: a cardinal direction {fh:?}");
                if !top {
                    forwards.push([fh[0].round() as i32, fh[1].round() as i32]);
                }
                let right = [fh[1], -fh[0]]; // (x, z) of up x forward
                let h = r.target.picture_height();
                let (y0, focus) = (r.target.yaw_deg, r.target.focus);
                let centre = on_screen(&r, focus);
                assert!((centre[0] - 400.0).abs() < 1e-2 && (centre[1] - 300.0).abs() < 1e-2);

                // Screen right: the focus moves one picture height along `right`, level, and the
                // point that was centred is now one picture height (600 px) left, same row.
                r.pan_views(1.0, 0.0);
                let d = [r.target.focus[0] - focus[0], r.target.focus[1] - focus[1], r.target.focus[2] - focus[2]];
                assert!((d[0] - right[0] * h).abs() < 1e-2 && d[1].abs() < 1e-6 && (d[2] - right[1] * h).abs() < 1e-2,
                    "side {side} top {top}: pan right moved the focus {d:?}, expected {right:?} x {h}");
                let was = on_screen(&r, focus);
                assert!((was[0] - (400.0 - 600.0)).abs() < 0.5 && (was[1] - 300.0).abs() < 0.5,
                    "side {side} top {top}: the old centre is at {was:?}");

                // Screen up (W): the old centre slides straight down the picture.
                let at = r.target.focus;
                r.pan_views(0.0, 0.5);
                let was = on_screen(&r, at);
                assert!((was[0] - 400.0).abs() < 0.5 && was[1] > 300.0 + 1.0, "side {side} top {top}: W gives {was:?}");

                // A drag: the ground at the focus follows the cursor, pixel for pixel.
                let at = r.target.focus;
                r.pan_pixels(37.0, -21.0, SIZE);
                let was = on_screen(&r, at);
                assert!((was[0] - 437.0).abs() < 0.05 && (was[1] - 279.0).abs() < 0.05,
                    "side {side} top {top}: dragged ground at {was:?}");

                assert_eq!(r.target.yaw_deg, y0, "pans keep the orientation");
                assert_ortho(&r, "after pans");
            }
        }
        forwards.sort();
        assert_eq!(forwards, vec![[-1, 0], [0, -1], [0, 1], [1, 0]], "the four sides face the four cardinals");
    }
}

/// ORBIT-PIVOT: an orbit drag turns about the surface under its press.
#[cfg(test)]
#[path = "free_cam_orbit_tests.rs"]
mod orbit_tests;

/// CAM: a pan drag holds the point pressed on under the cursor.
#[cfg(test)]
#[path = "free_cam_pan_tests.rs"]
mod pan_tests;

/// CAM-COLLIDE: the eye's clearance and the rig held to it.
#[cfg(test)]
#[path = "free_cam_clear_tests.rs"]
mod clear_tests;

/// HORIZON-CURVE: pan, sky press, pivot tilt and wheel anchor under the bend.
#[cfg(test)]
#[path = "free_cam_bend_tests.rs"]
mod bend_tests;

/// HORIZON-TESTS: the free camera across the new tilt range over rising land (independent pass).
#[cfg(test)]
#[path = "free_cam_horizon_indep_tests.rs"]
mod horizon_indep_tests;

/// CLOUDS-TESTS: the camera under the cloud layer and the clouds' settings (independent pass).
#[cfg(test)]
#[path = "free_cam_clouds_indep_tests.rs"]
mod clouds_indep_tests;

/// CLOUD-VOXELS: the cloud cells' settings through the config.
#[cfg(test)]
#[path = "cloud_voxels_config_tests.rs"]
mod cloud_voxels_config_tests;

/// DRONE-TESTS: the camera flown like a first-person drone (independent pass).
#[cfg(test)]
#[path = "free_cam_drone_indep_tests.rs"]
mod drone_indep_tests;

/// DRONE-THIRD: the drone seen from behind (the chase camera).
#[cfg(test)]
#[path = "free_cam_third_tests.rs"]
mod third_tests;

/// DRONE-THIRD: the independent pass over the chase camera.
#[cfg(test)]
#[path = "free_cam_third_indep_tests.rs"]
mod third_indep_tests;

/// CAM-POSE-TESTS: a loaded world opens where its save left the camera (independent pass).
#[cfg(test)]
#[path = "free_cam_pose_indep_tests.rs"]
mod pose_indep_tests;

/// DRONE-ZOOM: drone mode draws the world as the orbit camera did and gives its zoom back.
#[cfg(test)]
#[path = "free_cam_drone_zoom_tests.rs"]
mod drone_zoom_tests;

/// DRONE-ZOOM: the independent pass (third person, repeated switches, saves, the torus limit).
#[cfg(test)]
#[path = "free_cam_drone_zoom_indep_tests.rs"]
mod drone_zoom_indep_tests;

/// CAM-POSE: the orbit pose a save keeps, and the camera a loaded world opens at.
#[cfg(test)]
mod orbit_pose_tests {
    use super::*;
    use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_MIN, ZOOM_MAX, ZOOM_MIN};

    /// A `width x height x depth` world's params (a torus when `torus`).
    fn world(width: u32, height: u32, depth: u32, torus: bool) -> cubarium_gpu::voxel::VoxelParams {
        let cfg = crate::voxel::VoxelConfig::default();
        let projection = crate::voxel::project::Projection {
            s: 1, rise: 1, width, height, depth,
            raster_w: width as u16, raster_h: (height + depth) as u16, base: (height + depth) as i32, cropped: false,
        };
        let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
        p.wrap_z = torus;
        p
    }

    fn pose(focus: [f32; 3], yaw: f32, pitch: f32, zoom: f32, slice: Option<i32>) -> OrbitPose {
        OrbitPose { focus, yaw_deg: yaw, pitch_deg: pitch, zoom, slice }
    }

    fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
    }

    #[test]
    fn a_pose_set_reads_back_the_same() {
        let ring = world(128, 64, 48, false);
        for asked in [
            pose([40.0, 20.0, 30.0], 75.0, 30.0, 50.0, None),
            pose([127.5, 0.0, 0.0], 359.0, 89.0, ZOOM_MIN, Some(20)),
            pose([0.0, 64.0, 48.0], 0.0, PITCH_MIN, 900.0, Some(0)),
        ] {
            let cam = asked.camera_in(&ring).expect("a pose inside the world opens");
            let rig = FreeRig::new(cam);
            assert_eq!(rig.target, rig.current, "opened at once, no ease");
            assert_eq!(rig.orbit_pose(), Some(asked), "read back as set");
        }
    }

    #[test]
    fn a_tilt_under_todays_lowest_is_kept() {
        // HORIZON: the app's lowest tilt may be under PITCH_MIN; the saved one stands.
        let cam = pose([40.0, 20.0, 30.0], 10.0, -12.0, 60.0, None).camera_in(&world(128, 64, 48, false)).unwrap();
        assert_eq!(cam.pitch_deg, -12.0);
        assert_eq!(cam.zoom, 60.0);
    }

    #[test]
    fn a_wrapping_axis_takes_the_focus_to_its_first_lap() {
        let ring = world(128, 64, 48, false);
        let torus = world(64, 32, 64, true);
        let f = |p: OrbitPose, w| p.camera_in(w).map(|c| c.focus);
        // x wraps on every world: 138 is 10, -6 is 122.
        assert!(close(f(pose([138.0, 10.0, 5.0], 0.0, 30.0, 40.0, None), &ring).unwrap(), [10.0, 10.0, 5.0], 1e-4));
        assert!(close(f(pose([-6.0, 10.0, 5.0], 0.0, 30.0, 40.0, None), &ring).unwrap(), [122.0, 10.0, 5.0], 1e-4));
        // z wraps on a torus: 70 is 6, -4 is 60.
        assert!(close(f(pose([5.0, 10.0, 70.0], 0.0, 30.0, 40.0, None), &torus).unwrap(), [5.0, 10.0, 6.0], 1e-4));
        assert!(close(f(pose([5.0, 10.0, -4.0], 0.0, 30.0, 40.0, None), &torus).unwrap(), [5.0, 10.0, 60.0], 1e-4));
        // A yaw past a turn is the same look.
        assert_eq!(pose([5.0, 10.0, 5.0], 400.0, 30.0, 40.0, None).camera_in(&ring).unwrap().yaw_deg, 40.0);
    }

    #[test]
    fn a_pose_outside_the_world_is_refused() {
        let ring = world(128, 64, 48, false);
        let ok = pose([40.0, 20.0, 30.0], 0.0, 30.0, 50.0, None);
        assert!(ok.camera_in(&ring).is_some());
        let refused = [
            ("further past a ring's far wall than any zoom", OrbitPose { focus: [40.0, 20.0, 48.0 + ZOOM_MAX + 1.0], ..ok }),
            ("further before a ring's near wall than any zoom", OrbitPose { focus: [40.0, 20.0, -ZOOM_MAX - 1.0], ..ok }),
            ("further under the floor than any zoom", OrbitPose { focus: [40.0, -ZOOM_MAX - 1.0, 30.0], ..ok }),
            ("further over the top than any zoom", OrbitPose { focus: [40.0, 64.0 + ZOOM_MAX + 1.0, 30.0], ..ok }),
            ("no zoom at all", OrbitPose { zoom: 0.0, ..ok }),
            ("a zoom further than the furthest", OrbitPose { zoom: ZOOM_MAX + 1.0, ..ok }),
            ("a tilt past straight down", OrbitPose { pitch_deg: 91.0, ..ok }),
            ("a tilt past straight up", OrbitPose { pitch_deg: -91.0, ..ok }),
            ("a focus not a number", OrbitPose { focus: [f32::NAN, 20.0, 30.0], ..ok }),
            ("a turn not finite", OrbitPose { yaw_deg: f32::INFINITY, ..ok }),
        ];
        for (why, p) in refused {
            assert_eq!(p.camera_in(&ring), None, "{why}");
        }
    }

    #[test]
    fn a_slice_outside_the_world_shows_all() {
        let ring = world(128, 64, 48, false);
        let at = |s| pose([40.0, 20.0, 30.0], 0.0, 30.0, 50.0, s).camera_in(&ring).unwrap().slice;
        assert_eq!(at(Some(63)), Some(63));
        assert_eq!(at(Some(64)), None);
        assert_eq!(at(Some(-1)), None);
    }

    #[test]
    fn the_drone_keeps_the_orbit_pose_it_would_leave_at() {
        // Flying, the focus is held DRONE_REACH ahead of the eye; leaving keeps the eye and
        // the look and gives back the zoom the drone view was entered at (DRONE-ZOOM), so the
        // pose kept is the eye's, that zoom out.
        let mut rig = FreeRig::new(CoreCamera::perspective([60.0, 10.0, 150.0], 30.0, 35.0, FOV_Y_DEG, 120.0));
        let eye = rig.target.eye();
        assert!(rig.set_drone(true));
        let kept = rig.orbit_pose().expect("the drone keeps an orbit pose");
        assert!(rig.drone, "reading the pose does not leave the drone view");
        assert!((kept.zoom - 120.0).abs() < 1e-3, "the zoom entered at: {}", kept.zoom);
        assert_eq!((kept.yaw_deg, kept.pitch_deg), (30.0, 35.0));
        let back = kept.camera_in(&world(128, 64, 256, false)).expect("a focus inside the world");
        assert!(close(back.eye(), eye, 1e-3), "the same eye: {:?} vs {eye:?}", back.eye());
        let mut left = rig;
        left.set_drone(false);
        assert_eq!(Some(kept), left.orbit_pose(), "what leaving the drone view gives");
    }

    #[test]
    fn the_locked_or_orthographic_view_keeps_no_pose() {
        let mut locked = FreeRig::new(CoreCamera::orthographic([60.0, 10.0, 20.0], 0.0, 33.7, 400.0));
        locked.lock(33.7);
        assert_eq!(locked.orbit_pose(), None);
        let mut ortho = FreeRig::new(CoreCamera::perspective([60.0, 10.0, 20.0], 0.0, 33.7, FOV_Y_DEG, 80.0));
        ortho.set_perspective(false);
        assert_eq!(ortho.orbit_pose(), None);
    }
}
