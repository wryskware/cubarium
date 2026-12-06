//! **The hosted capture's live side** (RF-SWITCH 4c): what the app runs, driven headless. A
//! [`Session`] runs the world; the [`Hosted`] renderer's hook copies it each period to the
//! pack thread, the presenter adopts its packets and flips them, and the free camera (the
//! render core, `set_core_only` as the app's view sets it) draws the frames this takes. No
//! window or surface is made: the presenter draws offscreen and hands frames over by
//! read-back.
//!
//! Shared by `hosted_capture`, `hosted_texel_diff` and the integration test
//! `tests/it/gpu_hosted_capture.rs`. It uses only the hosted API that main had before RF-SWITCH,
//! so the same file builds against both sides of a comparison.
#![allow(dead_code)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedFrame, HostedOptions};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Projection};
use cubarium_session::{HookClock, LoopHook, Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;

/// Ticks [`Live::pause_at`] takes by single steps at most.
pub const STEP_RUN: u64 = 400;

/// The free camera's field of view, degrees (`free_cam::FOV_Y_DEG`).
pub const FOV_Y_DEG: f32 = 35.0;

/// What the session's loop last told the hook, and a copy of the world when one is asked.
#[derive(Default)]
pub struct Tapped {
    pub installs: u64,
    pub clock: Option<HookClock>,
    /// Set by [`Live::copy_world`]; the next paused period fills `copy`.
    pub want_copy: bool,
    pub copy: Option<(World, Flora, Fauna)>,
}

/// The hosted hook, with a tap on the loop's clock (and a copy of the world on request).
struct Tap {
    inner: Box<dyn LoopHook>,
    state: Arc<Mutex<Tapped>>,
}

impl LoopHook for Tap {
    fn installed(&mut self, world: &World, flora: &Flora, fauna: &Fauna, clock: HookClock) {
        self.inner.installed(world, flora, fauna, clock);
        if let Ok(mut s) = self.state.lock() {
            s.installs += 1;
            s.clock = Some(clock);
        }
    }

    fn period(&mut self, world: &World, flora: &Flora, fauna: &Fauna, moved: bool, clock: HookClock) {
        self.inner.period(world, flora, fauna, moved, clock);
        if let Ok(mut s) = self.state.lock() {
            s.clock = Some(clock);
            if s.want_copy && clock.paused {
                s.want_copy = false;
                s.copy = Some((world.clone(), flora.clone(), fauna.clone()));
            }
        }
    }

    fn closed(&mut self) {
        self.inner.closed();
    }
}

/// A camera as the capture names it: what it looks at, from where, and how much it shows
/// (voxels across the picture at the focus).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Shot {
    pub focus: [f32; 3],
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub across: f32,
    #[serde(default)]
    pub perspective: bool,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum FigureSunArg {
    March,
    PerCube,
}

impl FigureSunArg {
    pub fn apply(self, live: &Live) {
        use cubarium_gpu::wgpu_backend::render_core::FigureSun;
        live.host.free_edit_look(|look| look.figure_sun = match self {
            Self::March => FigureSun::March,
            Self::PerCube => FigureSun::PerCube,
        });
    }
}

impl Shot {
    /// The camera this shot asks of a picture of `size`: as `feed_capture` frames it.
    pub fn camera(&self, size: (u32, u32)) -> CoreCamera {
        let mut c = if self.perspective {
            CoreCamera::framing(self.focus, self.yaw_deg, self.pitch_deg, FOV_Y_DEG, self.across, size)
        } else {
            CoreCamera::orthographic(self.focus, self.yaw_deg, self.pitch_deg, self.across * size.1 as f32 / size.0 as f32)
        };
        // HORIZON: a shot may look level or up (the constructors hold today's lowest tilt).
        c.pitch_deg = self.pitch_deg.max(cubarium_gpu::wgpu_backend::render_core::camera::PITCH_FLOOR);
        c
    }
}

/// The app's renderer and a session running one world, paused.
pub struct Live {
    pub session: Session,
    pub host: Hosted,
    pub tap: Arc<Mutex<Tapped>>,
    pub size: (u32, u32),
    /// The newest generation a free frame came from.
    pub generation: u64,
    /// The newest free frame taken ([`Self::drain`]).
    pub latest: Option<HostedFrame>,
}

impl Live {
    /// The app's renderer on presentation config `config` (relative asset paths from
    /// `root`), drawing `size` pictures through the core alone, and a session that installs
    /// `world` paused at its own tick. FRAME-REPRO: installed paused, not paused by a
    /// `p on` sent after the install: until that line reached the loop the presenter's frame
    /// clock ran on from the tick at the slowest speed, so a capture of the installed tick
    /// drew it at whatever fraction past it the frames drawn meanwhile had reached (0, 0.64,
    /// 0.65 and 0.75 of a tick in four runs of World 5; the clock never runs back), and what
    /// moves on the frame clock differed from run to run (plant surfaces by a hair in depth,
    /// their colours and the light on the terrain by up to 80 levels a channel).
    pub fn open(config: &Path, root: &Path, size: (u32, u32), world: World, flora: Flora, fauna: Fauna, warm: bool) -> Result<Live> {
        // The app's device: ray queries where the adapter has them (a build with `rtx`).
        cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
        let host = Hosted::new(HostedOptions { config: config.to_path_buf(), root: root.to_path_buf(), screen: size, fps: 60.0, highlight_mix: 0.4 })?;
        if warm {
            host.warm_pipelines();
        }
        // The app's view (APP-LOCKED-ORTHO): every world through the render core, free.
        host.set_core_only(true);
        host.free_set_size(size);
        host.free_set_locked(false);
        let session = Session::new(SessionOptions { speed: cubarium_session::MIN_SPEED, paused: true, ..SessionOptions::default() });
        let tap = Arc::new(Mutex::new(Tapped::default()));
        session.set_hook(Some(Box::new(Tap { inner: host.hook(), state: tap.clone() })));
        session.install(Prepared { world, flora, fauna, label: "hosted capture".into(), exec: SimParams::default() });
        session.console("p on");
        Ok(Live { session, host, tap, size, generation: 0, latest: None })
    }

    pub fn clock(&self) -> Option<HookClock> {
        self.tap.lock().ok().and_then(|s| s.clock)
    }

    fn check(&self) -> Result<()> {
        if let Some(e) = self.host.error() {
            bail!("the renderer failed: {e}");
        }
        Ok(())
    }

    /// Frames until (bounded) the world is installed and paused at `tick`, taking it there:
    /// a long way at speed 64 and paused short of it, the last [`STEP_RUN`] ticks or fewer by
    /// single steps (a paused step is one tick a loop period).
    pub fn pause_at(&mut self, tick: Option<u64>, timeout: Duration) -> Result<u64> {
        let deadline = Instant::now() + timeout;
        let (mut want, mut stepped, mut fast) = (None, false, false);
        loop {
            self.check()?;
            self.drain();
            let installed = self.tap.lock().map(|s| s.installs).unwrap_or(0) > 0;
            if let Some(c) = self.clock().filter(|_| installed) {
                if fast {
                    if c.tick + STEP_RUN >= want.unwrap_or(0) {
                        self.session.console("p on");
                        self.session.console(&format!("speed {}", cubarium_session::MIN_SPEED));
                        fast = false;
                    }
                } else if c.paused {
                    let w = *want.get_or_insert(tick.unwrap_or(c.tick));
                    ensure!(c.tick <= w, "the world is at tick {} past the tick asked ({w})", c.tick);
                    if c.tick == w {
                        return Ok(w);
                    }
                    if !stepped && w - c.tick > STEP_RUN {
                        self.session.console("speed 64");
                        self.session.console("p off");
                        fast = true;
                    } else if !stepped {
                        self.session.console(&format!("s {}", w - c.tick));
                        stepped = true;
                    }
                }
            }
            ensure!(Instant::now() < deadline, "the world did not pause at {tick:?} in {timeout:?} (clock {:?})", self.clock());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Take every frame waiting, keeping the newest free one of the newest generation.
    pub fn drain(&mut self) -> Option<HostedFrame> {
        let mut last = None;
        while let Some(f) = self.host.take_frame() {
            if f.free && f.generation >= self.generation && (f.width, f.height) == self.size && !f.rgba.is_empty() {
                self.generation = f.generation;
                last = Some(f);
            }
        }
        if let Some(f) = &last {
            self.latest = Some(f.clone());
        }
        last
    }

    /// Frames until (bounded) the first free frame of the world installed.
    pub fn first_frame(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        while self.generation == 0 {
            self.check()?;
            self.drain();
            ensure!(Instant::now() < deadline, "no free frame of the world in {timeout:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    /// Frames for `seconds` (the GPU world's load, its sky bake): returns how many came.
    pub fn run_for(&mut self, seconds: f64) -> Result<u64> {
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        let mut n = 0;
        while Instant::now() < until {
            self.check()?;
            n += u64::from(self.drain().is_some());
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(n)
    }

    /// **Aim the free camera at `want`** through the app's own controls (projection, orbit,
    /// tilt, zoom, focus), as many rounds as it takes the asked camera to match (bounded).
    pub fn aim(&self, want: &CoreCamera) -> Result<()> {
        let perspective = matches!(want.projection, Projection::Perspective { .. });
        self.host.free_set_locked(false);
        self.host.free_set_perspective(perspective);
        self.host.free_set_slice(want.slice);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.check()?;
            match self.host.free_camera() {
                Some(cur) => {
                    let dyaw = (want.yaw_deg - cur.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
                    let dpitch = want.pitch_deg - cur.pitch_deg;
                    if dyaw.abs() > 1e-3 || dpitch.abs() > 1e-3 {
                        self.host.free_orbit(dyaw, dpitch);
                    }
                    if (cur.zoom - want.zoom).abs() > 1e-3 * want.zoom {
                        self.host.free_zoom(want.zoom / cur.zoom);
                    }
                    if (0..3).any(|i| (cur.focus[i] - want.focus[i]).abs() > 1e-3) {
                        self.host.free_set_focus(want.focus);
                    }
                    if let Some(now) = self.host.free_camera()
                        && close(&now, want, 1e-2)
                    {
                        return Ok(());
                    }
                }
                // Framed by the presenter at its first free frame.
                None => std::thread::sleep(Duration::from_millis(5)),
            }
            ensure!(Instant::now() < deadline, "the free camera did not take {want:?} (asked {:?})", self.host.free_camera());
        }
    }

    /// **The settled picture** of the camera last aimed: frames until (bounded) at least
    /// `min` has passed and the presenter has drawn nothing new for `quiet` (a still world's
    /// frames stop once its camera stops), or its drawn camera has held for 30 frames (a world
    /// that keeps drawing); at `timeout`, the newest frame anyway (said on stderr).
    pub fn settled(&mut self, min: Duration, quiet: Duration, timeout: Duration) -> Result<HostedFrame> {
        let start = Instant::now();
        let mut fresh = Instant::now();
        let mut shown: Option<CoreCamera> = None;
        let mut held = 0;
        loop {
            self.check()?;
            if self.drain().is_some() {
                fresh = Instant::now();
                let cam = self.host.free_shown_camera();
                held = match (cam, shown) {
                    (Some(a), Some(b)) if close(&a, &b, 1e-3) => held + 1,
                    _ => 0,
                };
                shown = cam;
            }
            if start.elapsed() >= min && self.latest.is_some() && (fresh.elapsed() >= quiet || held >= 30) {
                return Ok(self.latest.clone().expect("a frame"));
            }
            if start.elapsed() >= timeout {
                // The drawn camera never held still (the eye kept clear of the ground moves
                // it by a hair each frame): the newest frame, said.
                let f = self.latest.clone().with_context(|| format!("no free frame in {timeout:?}"))?;
                eprintln!("hosted_capture: the drawn camera did not hold still in {timeout:?} (held {held}); the newest frame, at {shown:?}");
                return Ok(f);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A copy of the world as the paused loop holds it (bounded).
    pub fn copy_world(&self, timeout: Duration) -> Result<(World, Flora, Fauna)> {
        if let Ok(mut s) = self.tap.lock() {
            s.want_copy = true;
            s.copy = None;
        }
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(c) = self.tap.lock().ok().and_then(|mut s| s.copy.take()) {
                return Ok(c);
            }
            ensure!(Instant::now() < deadline, "no copy of the paused world in {timeout:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn close(self) {
        self.session.set_hook(None);
        self.session.close();
        drop(self.host);
    }
}

/// Two cameras alike within `eps` (angles in degrees, lengths relative to the zoom).
pub fn close(a: &CoreCamera, b: &CoreCamera, eps: f32) -> bool {
    let dyaw = ((a.yaw_deg - b.yaw_deg + 540.0).rem_euclid(360.0) - 180.0).abs();
    a.projection == b.projection
        && a.slice == b.slice
        && dyaw <= eps
        && (a.pitch_deg - b.pitch_deg).abs() <= eps
        && (a.zoom - b.zoom).abs() <= eps * b.zoom.max(1.0)
        && (0..3).all(|i| (a.focus[i] - b.focus[i]).abs() <= eps * b.zoom.max(1.0))
}
