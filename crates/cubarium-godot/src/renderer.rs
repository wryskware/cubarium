//! **`WorldRenderer`**: the Rust renderer (`cubarium-gpu` and its pack, D-0005) drawing a
//! session's world into frames the world view shows. A thin class over
//! [`cubarium::sink::gpu::voxel::hosted::Hosted`]: the session's loop copies snapshots, a
//! pack thread prepares packets for a one-slot hand-over, and the presenter alone owns GPU
//! state. Godot takes the newest frame when it likes; the live game needs no view feed.

use std::path::PathBuf;
use std::sync::Arc;

use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedFrame, HostedOptions, StillLighting};
use cubarium::voxel::figure::{FigureMotion, Movement};
use cubarium::voxel::effects::ParticleLevel;
#[cfg(unix)]
use cubarium_gpu::handoff::{FrameHandoff, Show};
#[cfg(unix)]
use cubarium_gpu::handoff_pool::HandoffPool;
#[cfg(unix)]
use cubarium_gpu::handoff_vk::{GodotDevice, Probe};
/// FRAME-HANDOFF shares memory through opaque fds, so it is Unix only: elsewhere (Windows)
/// the handoff methods are not registered, the view sees no `handoff_enable`, and frames come
/// as bytes.
#[cfg(not(unix))]
type HandoffPool = ();
use godot::classes::RenderingServer;
use godot::prelude::*;

use crate::CubariumSession;

/// How far a highlighted animal leans toward white: the mesh view's overlay (white at 0.4).
const HIGHLIGHT_MIX: f32 = 0.4;

/// A byte buffer slot for [`FrameBridge`]: [`PackedByteArray`] in the extension, [`Vec<u8>`] in
/// unit tests without the Godot runtime.
trait ByteSlot: Default {
    fn len(&self) -> usize;
    fn resize(&mut self, len: usize);
    fn as_slice(&self) -> &[u8];
    fn as_mut_slice(&mut self) -> &mut [u8];
}

impl ByteSlot for PackedByteArray {
    fn len(&self) -> usize {
        PackedByteArray::len(self)
    }
    fn resize(&mut self, len: usize) {
        PackedByteArray::resize(self, len);
    }
    fn as_slice(&self) -> &[u8] {
        PackedByteArray::as_slice(self)
    }
    fn as_mut_slice(&mut self) -> &mut [u8] {
        PackedByteArray::as_mut_slice(self)
    }
}

/// S1 BRIDGE-REUSE: two reused byte slots so `WorldRenderer::take_frame` copies each frame on the
/// main thread (`PackedByteArray` is `!Send`/`!Sync` in gdext without `unsafe`) into the slot the
/// view's reused `Image` is not holding. When `WorldView._take_frame` calls `_image.set_data` on
/// frame `n`, `_image` drops its CoW reference to slot `(n - 1) & 1`, leaving that slot with
/// `refcount == 1` so frame `n + 1`'s `as_mut_slice` writes in-place with no 33 MB allocation or
/// page faults and without mutating the buffer currently inside `_image`.
#[derive(Default)]
struct FrameBridge<B = PackedByteArray> {
    slots: [B; 2],
    next: usize,
    resizes: u64,
    in_place: u64,
}

impl<B: ByteSlot + Clone> FrameBridge<B> {
    /// Only a frame accepted for display reaches here. An empty payload means the shared
    /// GPU image took over. Let go of both self-check buffers once. An image, capture or
    /// pending check still using either keeps its own copy-on-write reference.
    fn frame_bytes(&mut self, src: &[u8]) -> Option<B> {
        if src.is_empty() {
            if self.next != 0 {
                self.slots = Default::default();
                self.next = 0;
            }
            return None;
        }
        Some(self.write(src))
    }

    fn write(&mut self, src: &[u8]) -> B {
        let i = self.next & 1;
        self.next = self.next.wrapping_add(1);
        let slot = &mut self.slots[i];
        let resized = slot.len() != src.len();
        if resized {
            slot.resize(src.len());
            self.resizes += 1;
        }
        let before = slot.as_slice().as_ptr();
        let dst = slot.as_mut_slice();
        if !resized && !src.is_empty() && dst.as_ptr() == before {
            self.in_place += 1;
        }
        dst.copy_from_slice(src);
        slot.clone()
    }
}

/// The world's renderer for one view. `start` it, then `attach` a session or
/// `show_candidate` one of its candidates, and `take_frame` each frame.
#[derive(GodotClass)]
#[class(base = RefCounted, init)]
pub struct WorldRenderer {
    hosted: Option<Hosted>,
    /// The session this renderer is hooked into, so `detach` and a drop unhook it.
    attached: Option<Gd<CubariumSession>>,
    /// FRAME-HANDOFF: the shared slots frames come in instead of bytes ([`Self::handoff_enable`]),
    /// and the negative control that gives each slot back the moment it is taken (before
    /// Godot's GPU copied it: the verify mode should see torn frames).
    #[cfg_attr(not(unix), allow(dead_code))]
    handoff: Option<Arc<HandoffPool>>,
    #[cfg_attr(not(unix), allow(dead_code))]
    early_release: bool,
    bridge: FrameBridge,
    test_frame: Option<HostedFrame>,
}

#[godot_api]
impl WorldRenderer {
    /// Start the renderer: `config` is the presentation config (a `cubarium voxel` config
    /// file), `root` what its relative asset paths are relative to (the repository), `screen`
    /// the size it draws for (`px_per_voxel = "auto"` covers it), `fps` the most frames a
    /// second. Pass `loading` only if a live save is already opening. Returns "" or why not.
    #[func]
    fn start(&mut self, config: GString, root: GString, screen: Vector2i, fps: f64, #[opt(default = false)] loading: bool) -> GString {
        // Draw on the GPU Godot draws on, so a frame never crosses between GPUs on its way
        // to the screen (`CUBARIUM_GPU` still overrides).
        let adapter = RenderingServer::singleton().get_video_adapter_name().to_string();
        if !adapter.is_empty() {
            cubarium_gpu::wgpu_backend::prefer_device(&adapter);
        }
        let options = HostedOptions {
            config: PathBuf::from(config.to_string()),
            root: PathBuf::from(root.to_string()),
            screen: (screen.x.max(1) as u32, screen.y.max(1) as u32),
            fps,
            highlight_mix: HIGHLIGHT_MIX,
        };
        let user = godot::classes::Os::singleton().get_user_data_dir().to_string();
        if !user.is_empty() {
            cubarium_gpu::pipeline_cache::use_dir(Some(PathBuf::from(user).join("pipeline-cache")));
        }
        // Hosted renderers share the warm-up's device and resident pipelines.
        match Hosted::new(options) {
            Ok(h) => {
                h.warm_for_view(loading);
                // VINE-ASIDE: the free camera's vine copies chosen on the lister thread.
                h.free_set_vine_lists(true);
                // FINE-ASIDE: the fine models' static list made there too.
                h.free_set_fine_lists(true);
                crate::teardown::renderer(h.stopper());
                self.hosted = Some(h);
                GString::new()
            }
            Err(e) => GString::from(format!("{e:#}").as_str()),
        }
    }

    /// QUIT-COMPILE: whether pipelines are compiling now (the warm-up, or any creation in the
    /// driver). Unloading the extension waits for them, a minute or more cold, so the app
    /// asked to quit meanwhile ends its process instead.
    #[func]
    fn compiling() -> bool {
        cubarium::sink::gpu::voxel::warm::busy()
    }

    /// Progress toward the current world's first frame; safe to poll every frame.
    #[func]
    fn warm_progress(&self) -> VarDictionary {
        let p = self.hosted.as_ref().map(|h| h.warm_progress()).unwrap_or_default();
        let mut d = VarDictionary::new();
        d.set("done", i64::from(p.done));
        d.set("total", i64::from(p.total));
        d.set("phase", &GString::from(p.phase).to_variant());
        d.set("ready", p.ready);
        d
    }

    /// RTX-APP (Wrysk, 2026-10-20: "yes enable in app"): let the free camera trace its sun in
    /// hardware where the GPU has ray queries (`true`, the app's default setting) or keep it
    /// marched (`false`); the picture is the same. Process-wide: the device the first renderer
    /// opens asks for ray queries only if they are allowed then (`CUBARIUM_RTX=0` refuses them
    /// whatever this says); turning it off later marches from the next frame.
    #[func]
    fn set_ray_queries(on: bool) {
        cubarium_gpu::wgpu_backend::allow_ray_queries(on);
    }

    /// Draw `session`'s running world (and every world it runs from now on).
    #[func]
    fn attach(&mut self, session: Gd<CubariumSession>) {
        self.detach();
        let Some(h) = &self.hosted else { return };
        session.bind().session.set_hook(Some(h.hook()));
        self.attached = Some(session);
    }

    /// Stop drawing the session; the last frame stays.
    #[func]
    fn detach(&mut self) {
        if let Some(s) = self.attached.take() {
            s.bind().session.set_hook(None);
        }
    }

    /// Draw candidate `index` of `session`, once (its clock stands still), starting now: a
    /// candidate opened large.
    #[func]
    fn show_candidate(&mut self, session: Gd<CubariumSession>, index: i64) {
        self.show_static(session, index, false);
    }

    /// `show_candidate` for a thumbnail: staged in its turn, two at a time across the app,
    /// first asked first drawn; each gives its turn up once its first picture is up.
    #[func]
    fn show_thumbnail(&mut self, session: Gd<CubariumSession>, index: i64) {
        self.show_static(session, index, true);
    }

    /// How candidates shown from now on are lit: "fast" (the fast tier's first picture is
    /// the last) or "refined" (the default: the exact sky shading follows and eases in).
    /// Returns "" or why not.
    #[func]
    fn set_still_lighting(&self, lighting: GString) -> GString {
        let l = match lighting.to_string().as_str() {
            "fast" => StillLighting::Fast,
            "refined" => StillLighting::Refined,
            other => return GString::from(format!("no still lighting \"{other}\" (fast, refined)").as_str()),
        };
        if let Some(h) = &self.hosted {
            h.set_still_lighting(l);
        }
        GString::new()
    }

    /// The newest frame since the last take: `rgba` (the raster, sRGB RGBA8 bytes for
    /// `Image.create_from_data` / `Image.set_data`), `width`, `height`, `view_x` (the raster
    /// columns it is turned round the ring), `tick`, `generation`, `lighting_ready` (the final
    /// lighting, eased in), `settled` (a still world: nothing more is coming); or null.
    ///
    /// FRAME-HANDOFF: a frame handed over in a shared slot has `slot`, `slot_gen` and
    /// `slot_serial` instead of `rgba` (`rgba` as well while the handoff checks or verifies):
    /// the caller copies that slot of that generation into its texture this frame and calls
    /// `handoff_release` once that frame has finished on its GPU.
    #[func]
    fn take_frame(&mut self) -> Variant {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut frame = if let Some(h) = &self.hosted {
            let Some(f) = h.take_frame() else { return Variant::nil() };
            f
        } else if let Some(f) = self.test_frame.take() {
            f
        } else {
            return Variant::nil();
        };
        let mut d = VarDictionary::new();
        #[cfg(unix)]
        if let Some(t) = frame.handoff.take()
            && let Some(p) = &self.handoff
            && t.show() == Show::Shown
        {
            // The slot is acquired on Godot's queue before the view records its copy (this is
            // Godot's render thread under the "safe" thread model, checked again here: the
            // acquire is submitted only from it). If it cannot be, or the handoff is off (a
            // failed self-check, a failure the view reported), nothing is acquired: the slot
            // goes straight back and the frame comes as bytes (a self-check frame has them)
            // or not at all.
            let on_render_thread = RenderingServer::singleton().is_on_render_thread();
            if !on_render_thread {
                p.disable("a frame was taken off Godot's render thread");
            }
            if on_render_thread && p.acquire(t.generation, t.slot, t.serial) {
                d.set("slot", t.slot as i64);
                d.set("slot_gen", t.generation as i64);
                d.set("slot_serial", t.serial as i64);
                // A self-check frame: shown from its bytes, the slot compared with them.
                d.set("check", p.checking() && !frame.rgba.is_empty());
                if self.early_release {
                    p.release(t.generation, t.slot, t.serial);
                }
            } else {
                p.release(t.generation, t.slot, t.serial);
            }
        }
        if frame.rgba.is_empty() && !d.contains_key("slot") {
            // Neither a slot to copy nor bytes (a slot refused): no frame this time.
            if let Some(h) = &self.hosted {
                h.recycle(frame);
            }
            return Variant::nil();
        }
        if let Some(bytes) = self.bridge.frame_bytes(&frame.rgba) {
            d.set("rgba", &bytes.to_variant());
        }
        d.set("width", &(frame.width as i64).to_variant());
        d.set("height", &(frame.height as i64).to_variant());
        d.set("view_x", &(frame.view_x as i64).to_variant());
        d.set("view_y", frame.view_y as i64);
        d.set("s", frame.s as i64); d.set("rise", frame.rise as i64);
        d.set("base_s", frame.base_s as i64); d.set("base_rise", frame.base_rise as i64);
        d.set("ring_width", frame.ring_width as i64); d.set("full_height", frame.full_height as i64);
        d.set("tick", &(frame.tick as i64).to_variant());
        d.set("generation", &(frame.generation as i64).to_variant());
        d.set("lighting_ready", frame.lighting_ready);
        d.set("settled", frame.settled);
        d.set("free", frame.free);
        d.set("hdr", frame.hdr);
        if let Some(h) = &self.hosted {
            h.recycle(frame);
        }
        d.to_variant()
    }

    /// Stage one synthetic frame for a headless test; the next `take_frame` hands it through
    /// the double-buffered bridge just as a GPU frame is handed out.
    #[func]
    fn stage_test_frame(&mut self, width: i64, height: i64, rgba: PackedByteArray, generation: i64, tick: i64) {
        let w = width.max(1) as u32;
        let h = height.max(1) as u32;
        self.test_frame = Some(HostedFrame {
            rgba: rgba.to_vec(),
            width: w,
            height: h,
            s: 1,
            rise: 1,
            base_s: 1,
            base_rise: 1,
            ring_width: w,
            full_height: h,
            lighting_ready: true,
            settled: true,
            tick: tick.max(0) as u64,
            generation: generation.max(0) as u64,
            ..HostedFrame::default()
        });
    }

    /// Turn the picture round the ring by `x` raster columns (whole pixels).
    #[func]
    fn set_view_x(&self, x: i64) {
        if let Some(h) = &self.hosted {
            h.set_view_x(x as i32);
        }
    }

    #[func]
    fn set_camera(&self, zoom: f64, center: Vector2, screen: Vector2i) {
        if let Some(h) = &self.hosted {
            h.set_camera(zoom as f32, [center.x, center.y], (screen.x.max(1) as u32, screen.y.max(1) as u32));
        }
    }

    // --- the free camera (RC-GODOT): the render core from a camera the app steers ---------

    /// Draw through the free camera (`true`) or today's view (`false`, the default). The free
    /// camera starts where today's view is looking; its frames come at `free_set_size`'s
    /// size, `take_frame`'s `free` true, shown one to one.
    #[func]
    fn set_free(&self, on: bool) {
        if let Some(h) = &self.hosted {
            h.set_free(on);
        }
    }

    #[func]
    fn free_on(&self) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.free_on())
    }

    /// Whether the world shown is drawn through the free camera only (a torus world, WRAP-APP):
    /// it opens in the free camera, `set_free(false)` does nothing, and the app hides the
    /// fixed view's toggle.
    #[func]
    fn free_only(&self) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.free_only())
    }

    /// APP-LOCKED-ORTHO (Wrysk 2026-10-25): draw every world through the render core (the
    /// app's live view; the cube, the panel and the CLI keep the fixed view). On, the world
    /// opens in the free camera, `set_free(false)` does nothing and `free_only()` is true, and
    /// no frame of a world comes before the core's first of it.
    #[func]
    fn set_core_only(&self, on: bool) {
        if let Some(h) = &self.hosted {
            h.set_core_only(on);
        }
    }

    /// Lock the view (`true`: orthographic, from the cardinal side nearest where it looks, at
    /// the fixed view's elevation) or free it where it looks (`false`: orbit and tilt free).
    /// Kept for a camera framed afresh.
    #[func]
    fn free_set_locked(&self, locked: bool) {
        if let Some(h) = &self.hosted {
            h.free_set_locked(locked);
        }
    }

    /// Locked: turn `steps` quarter turns to the next side (positive toward +x), easing.
    #[func]
    fn free_turn_side(&self, steps: i64) {
        if let Some(h) = &self.hosted {
            h.free_turn_side(steps.clamp(-4, 4) as i32);
        }
    }

    /// Locked: look straight down (`true`) or from the side (`false`), easing.
    #[func]
    fn free_set_top(&self, top: bool) {
        if let Some(h) = &self.hosted {
            h.free_set_top(top);
        }
    }

    /// Frame the free camera from today's view again.
    #[func]
    fn free_reset(&self) {
        if let Some(h) = &self.hosted {
            h.free_reset();
        }
    }

    /// The free camera's picture size, pixels.
    #[func]
    fn free_set_size(&self, size: Vector2i) {
        if let Some(h) = &self.hosted {
            h.free_set_size((size.x.max(1) as u32, size.y.max(1) as u32));
        }
    }

    /// Turn by `dyaw` and tilt by `dpitch` degrees (tilt held in 5–90).
    #[func]
    fn free_orbit(&self, dyaw: f64, dpitch: f64) {
        if let Some(h) = &self.hosted {
            h.free_orbit(dyaw as f32, dpitch as f32);
        }
    }

    /// ORBIT-PIVOT: an orbit drag is pressed at picture pixel `at` (negative: off the
    /// picture); it turns about the surface the cursor is over (sky: about the focus).
    #[func]
    fn free_orbit_begin(&self, at: Vector2) {
        if let Some(h) = &self.hosted {
            let p = (at.x >= 0.0 && at.y >= 0.0).then(|| (at.x as u32, at.y as u32));
            h.free_orbit_begin(p);
        }
    }

    /// ORBIT-PIVOT: an orbit drag's turn by `dyaw` and tilt by `dpitch` degrees, about the
    /// point its press found.
    #[func]
    fn free_orbit_drag(&self, dyaw: f64, dpitch: f64) {
        if let Some(h) = &self.hosted {
            h.free_orbit_drag(dyaw as f32, dpitch as f32);
        }
    }

    /// DRONE: fly the free camera like a first-person drone (turns pivot on the eye; `free_fly`
    /// moves it) or orbit it as ever. Whether it is now as asked (not while locked or
    /// orthographic).
    #[func]
    fn free_set_drone(&self, on: bool) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.free_set_drone(on))
    }

    /// DRONE: whether the free camera is flown like a drone (a camera framed afresh is not).
    #[func]
    fn free_drone(&self) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.free_drone())
    }

    /// DRONE-THIRD: see the drone from behind (`true`) or fly in first person. Whether it is now
    /// as asked (not off drone mode; each flight starts in first person).
    #[func]
    fn free_set_third(&self, on: bool) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.free_set_third(on))
    }

    /// DRONE-THIRD: whether the drone is seen from behind.
    #[func]
    fn free_third(&self) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.free_third())
    }

    /// DRONE-THIRD: the drone's face image's size, pixels (each a voxel of its screen).
    #[func]
    fn drone_face_size(&self) -> Vector2i {
        Vector2i::new(cubarium::voxel::drone::FACE_W as i32, cubarium::voxel::drone::FACE_H as i32)
    }

    /// DRONE-THIRD: draw `image` on the drone's screen from the next frame: `drone_face_size()`
    /// pixels, RGBA8, as one faces the drone (row 0 at the top). A pixel at least half opaque
    /// glows its colour; the rest shows the dark glass. `null` clears it. Whether it was taken
    /// (not another size or format).
    #[func]
    fn set_drone_face(&self, image: Variant) -> bool {
        // Image's class is not in this build's bindings (no full codegen): read it by its methods.
        const RGBA8: i64 = 5; // Image.FORMAT_RGBA8
        let Some(h) = &self.hosted else { return false };
        let rgba = if image.is_nil() {
            None
        } else {
            let Ok(mut i) = image.try_to::<Gd<Object>>() else { return false };
            if !i.is_class("Image") {
                return false;
            }
            let mut int = |m: &str| i.call(m, &[]).try_to::<i64>().ok();
            let (w, ht, format) = (int("get_width"), int("get_height"), int("get_format"));
            if (w, ht, format) != (Some(i64::from(cubarium::voxel::drone::FACE_W)), Some(i64::from(cubarium::voxel::drone::FACE_H)), Some(RGBA8)) {
                return false;
            }
            let Ok(data) = i.call("get_data", &[]).try_to::<PackedByteArray>() else { return false };
            Some(data.to_vec())
        };
        h.set_drone_face(rgba)
    }

    /// DRONE: fly the eye `right` (level), `up` and `forward` (along the look) voxels. Returns
    /// how far it went, voxels: less than asked where the ground or the clouds stopped it.
    #[func]
    fn free_fly(&self, right: f64, up: f64, forward: f64) -> f64 {
        self.hosted.as_ref().map_or(0.0, |h| f64::from(h.free_fly(right as f32, up as f32, forward as f32)))
    }

    /// DRONE-FEEL: the eye's height above the ground straight under it, voxels (above the
    /// world's floor with no map yet; 0 with no framed camera). The drone flies faster higher up.
    #[func]
    fn free_drone_height(&self) -> f64 {
        self.hosted.as_ref().map_or(0.0, |h| f64::from(h.free_drone_height()))
    }

    /// ORBIT-PIVOT: the orbit drag is let go.
    #[func]
    fn free_orbit_end(&self) {
        if let Some(h) = &self.hosted {
            h.free_orbit_end();
        }
    }

    /// Zoom by `factor` toward the focus (under 1 moves in).
    #[func]
    fn free_zoom(&self, factor: f64) {
        if let Some(h) = &self.hosted {
            h.free_zoom(factor as f32);
        }
    }

    /// Wheel zoom toward the ground seen at the middle of the picture: a gesture's first notch,
    /// which picks the anchor.
    #[func]
    fn free_wheel_zoom(&self, factor: f64) {
        if let Some(h) = &self.hosted {
            h.free_wheel_zoom(factor as f32);
        }
    }

    /// ZOOM-LATCH: a later notch of the same wheel gesture, about the anchor the first picked.
    #[func]
    fn free_wheel_zoom_held(&self, factor: f64) {
        if let Some(h) = &self.hosted {
            h.free_wheel_zoom_held(factor as f32);
        }
    }

    /// CAM: a pan drag is pressed at picture point `at` (pixels): the surface under it (sky:
    /// the focus's level) is held under the cursor while it drags ([`Self::free_pan_to`]).
    #[func]
    fn free_pan_begin(&self, at: Vector2) {
        if let Some(h) = &self.hosted {
            h.free_pan_begin((at.x, at.y));
        }
    }

    /// CAM: the pan drag's cursor is at picture point `at` (pixels; it may be off the
    /// picture): the point its press holds goes under it. Stops following.
    #[func]
    fn free_pan_to(&self, at: Vector2) {
        if let Some(h) = &self.hosted {
            h.free_pan_to((at.x, at.y));
        }
    }

    /// CAM: the pan drag is let go.
    #[func]
    fn free_pan_end(&self) {
        if let Some(h) = &self.hosted {
            h.free_pan_end();
        }
    }

    /// A drag of `delta` picture pixels: the ground at the focus follows the cursor.
    #[func]
    fn free_pan_pixels(&self, delta: Vector2) {
        if let Some(h) = &self.hosted {
            h.free_pan_pixels(delta.x, delta.y);
        }
    }

    /// Move `right` and `forward` picture heights over the ground, as the camera faces.
    #[func]
    fn free_pan_views(&self, right: f64, forward: f64) {
        if let Some(h) = &self.hosted {
            h.free_pan_views(right as f32, forward as f32);
        }
    }

    /// Step the max visible level by `steps` (positive shows more). Returns the level shown,
    /// −1 for all.
    #[func]
    fn free_step_slice(&self, steps: i64) -> i64 {
        self.hosted.as_ref().and_then(|h| h.free_step_slice(steps as i32)).map_or(-1, i64::from)
    }

    /// Hide everything above `level` (−1: show all).
    #[func]
    fn free_set_slice(&self, level: i64) {
        if let Some(h) = &self.hosted {
            h.free_set_slice((level >= 0).then_some(level as i32));
        }
    }

    /// Perspective (the default) or orthographic.
    #[func]
    fn free_set_perspective(&self, perspective: bool) {
        if let Some(h) = &self.hosted {
            h.free_set_perspective(perspective);
        }
    }

    /// Ease between the normal world and the plan, in either app camera.
    #[func]
    fn set_plan_mode(&self, enabled: bool) {
        if let Some(h) = &self.hosted {
            h.set_plan_mode(enabled);
        }
    }

    /// Select "minimal", "volumetric" or "solid" (A, B or C). Returns "" on success.
    #[func]
    fn set_plan_treatment(&self, treatment: GString) -> GString {
        use cubarium_gpu::wgpu_backend::render_core::plan::PlanTreatment;
        let treatment = match treatment.to_string().as_str() {
            "minimal" | "A" => PlanTreatment::Minimal,
            "volumetric" | "B" => PlanTreatment::Volumetric,
            "solid" | "C" => PlanTreatment::Solid,
            other => return GString::from(format!("unknown plan treatment {other:?} (minimal, volumetric, solid)").as_str()),
        };
        if let Some(h) = &self.hosted {
            h.set_plan_treatment(treatment);
        }
        GString::new()
    }

    /// SHADE-LIVE: the solid treatment's share of the volumetric shading, 0 to 1 (clamped),
    /// for this session; the next frame draws with it. Not saved: the lasting value is
    /// `[plan.solid] volumetric_shading` or the preset.
    #[func]
    fn set_plan_solid_shading(&self, share: f64) {
        if let Some(h) = &self.hosted {
            h.set_plan_solid_shading(share as f32);
        }
    }

    /// The solid treatment's share in use (set, configured or the preset's); -1 before the
    /// renderer is hosted.
    #[func]
    fn get_plan_solid_shading(&self) -> f64 {
        self.hosted.as_ref().map_or(-1.0, |h| h.plan_solid_shading() as f64)
    }

    /// Replace the set of white plan-highlight cells in world voxel coordinates.
    /// Pass an empty array to clear it.
    #[func]
    fn set_plan_highlight(&self, cells: Array<Vector3i>) {
        if let Some(h) = &self.hosted {
            h.set_plan_highlight(cells.iter_shared().filter_map(|v| {
                Some([u32::try_from(v.x).ok()?, u32::try_from(v.y).ok()?, u32::try_from(v.z).ok()?])
            }).collect());
        }
    }

    /// The core's edge rules: "fixed" (today's, the default), "facing" or "off". Returns ""
    /// or why not.
    #[func]
    fn free_set_edges(&self, edges: GString) -> GString {
        use cubarium_gpu::wgpu_backend::render_core::{CoreLook, EdgeRules};
        let e = match edges.to_string().as_str() {
            "fixed" => EdgeRules::Fixed,
            "facing" => EdgeRules::Facing,
            "off" => EdgeRules::Off,
            other => return GString::from(format!("no edge rules \"{other}\" (fixed, facing, off)").as_str()),
        };
        if let Some(h) = &self.hosted {
            h.free_edit_look(|l| *l = CoreLook { edges: e, ..*l });
        }
        GString::new()
    }

    /// What finds each pixel's surface: "mesh" (the chunk meshes at 4x MSAA, the default),
    /// "mesh8" (at 8x) or "ray" (the ray core, the reference). Returns "" or why not.
    #[func]
    fn free_set_primary(&self, primary: GString) -> GString {
        use cubarium_gpu::wgpu_backend::render_core::{MESH_4X, Primary};
        let p = match primary.to_string().as_str() {
            "mesh" => MESH_4X,
            "mesh8" => Primary::Mesh { samples: 8 },
            "ray" => Primary::Ray,
            other => return GString::from(format!("no primary \"{other}\" (mesh, mesh8, ray)").as_str()),
        };
        if let Some(h) = &self.hosted {
            h.free_edit_look(|l| l.primary = p);
        }
        GString::new()
    }

    /// The falling water's look (a study choice): "sheet" (RC-STREAM's C, the app's
    /// default), "flat" (RC-WATER's rule), "noedges" (A) or "smooth" (B). Returns "" or why
    /// not.
    #[func]
    fn free_set_stream(&self, stream: GString) -> GString {
        use cubarium_gpu::wgpu_backend::render_core::{CoreLook, StreamLook};
        let s = match stream.to_string().as_str() {
            "sheet" => StreamLook::Sheet,
            "flat" => StreamLook::Flat,
            "noedges" => StreamLook::NoEdges,
            "smooth" => StreamLook::Smooth,
            other => return GString::from(format!("no stream look \"{other}\" (sheet, flat, noedges, smooth)").as_str()),
        };
        if let Some(h) = &self.hosted {
            let look = h.free_look().unwrap_or_else(cubarium::sink::gpu::voxel::hosted::free_cam::app_look);
            h.free_set_look(CoreLook { stream: s, ..look });
        }
        GString::new()
    }

    /// WATER-V2: the free camera's water (a look for Wrysk to pick): "today" (today's traced
    /// water), weather-driven screen water (the default), or a fixed screen preset.
    /// Runtime selections use default knobs. Returns "" or why not.
    #[func]
    fn free_set_water(&self, look: GString) -> GString {
        let name = look.to_string();
        let mut config = cubarium::voxel::WaterConfig::default();
        config.look = match name.as_str() {
            "weather" => cubarium::voxel::WaterLook::Weather,
            "today" => cubarium::voxel::WaterLook::Today,
            "calm" => cubarium::voxel::WaterLook::Calm,
            "lake" => cubarium::voxel::WaterLook::Lake,
            "lively" => cubarium::voxel::WaterLook::Lively,
            other => return GString::from(format!("no water {other:?} (weather, today, calm, lake, lively)").as_str()),
        };
        let mut look = cubarium_gpu::wgpu_backend::render_core::CoreLook::default();
        if let Err(e) = config.apply(&mut look) { return GString::from(e.to_string().as_str()); }
        if let Some(h) = &self.hosted {
            h.free_edit_look(|l| { l.water_screen = look.water_screen; l.water_weather = look.water_weather; });
        }
        GString::new()
    }

    /// DEV-ROWS: set presentation option `key` (its dotted path in the config file, such as
    /// "render.rock_look", "light.horizon" or "render.meadow.sheen") to `value` (a bool, a
    /// number or a name), checked as the file's value would be. The free camera's rock,
    /// meadow, horizon and torus haze take it from the next picture; any other option the
    /// config has, the next world opened and every renderer started afterwards in this run.
    /// Nothing is written to the file. Returns "" or why not.
    #[func]
    fn set_render_option(&self, key: GString, value: Variant) -> GString {
        let Some(value) = toml_of(&value) else {
            return GString::from(format!("{key}: a bool, a number or a name, not {value}").as_str());
        };
        let key = key.to_string();
        let done = match &self.hosted {
            Some(h) => h.set_option(&key, value).map(drop),
            None => {
                // No renderer yet: checked against the defaults, kept for the next one.
                cubarium::voxel::live_option::set(&Default::default(), &key, value.clone())
                    .map(|_| cubarium::voxel::live_option::remember(&key, value))
            }
        };
        match done {
            Ok(()) => GString::new(),
            Err(e) => GString::from(format!("{e:#}").as_str()),
        }
    }

    /// DEV-ROWS: presentation option `key`'s value in force (a bool, a number or a name);
    /// null without a renderer or for a key the config does not have.
    #[func]
    fn render_option(&self, key: GString) -> Variant {
        self.hosted.as_ref().and_then(|h| h.option(&key.to_string())).map_or(Variant::nil(), |v| variant_of(&v))
    }

    /// DEV-ROWS: draw at most `fps` pictures a second (1..=1000) from now on, in place of the
    /// rate `start` was given.
    #[func]
    fn set_frame_cap(&self, fps: f64) {
        if let Some(h) = &self.hosted {
            h.set_fps_cap(fps);
        }
    }

    /// DEV-ROWS: the most pictures a second the renderer draws (0 without one).
    #[func]
    fn frame_cap(&self) -> f64 {
        self.hosted.as_ref().map_or(0.0, |h| h.fps_cap())
    }

    /// Study choice (APP-FRAME): the free camera tilts up to keep its eye `margin` voxels
    /// above the terrain under it (1, the default); a negative margin turns that off.
    #[func]
    fn free_set_collide(&self, margin: f64) {
        use cubarium::sink::gpu::voxel::hosted::free_cam::Collide;
        if let Some(h) = &self.hosted {
            h.free_set_collide(if margin < 0.0 { Collide::Off } else { Collide::Lift { margin: margin as f32 } });
        }
    }

    /// Read the free camera's frames back synchronously (`true`, the fallback) or through
    /// the asynchronous ring (`false`, the default).
    #[func]
    fn free_set_sync(&self, sync: bool) {
        if let Some(h) = &self.hosted {
            h.free_set_sync(sync);
        }
    }

    /// Keep animal `id` at the free camera's focus (−1: stop).
    #[func]
    fn free_follow(&self, id: i64) {
        if let Some(h) = &self.hosted {
            h.free_follow(u64::try_from(id).ok());
        }
    }

    /// SENSOR: the animal picked on the drone's screen (−1: none), which the drone's sensor
    /// view looks for at any range.
    #[func]
    fn free_sensor_pick(&self, id: i64) {
        if let Some(h) = &self.hosted {
            h.free_sensor_pick(u64::try_from(id).ok());
        }
    }

    /// The cursor in picture pixels (negative: off the view) and the pick radius round it.
    #[func]
    fn free_set_pointer(&self, at: Vector2, radius: f64) {
        if let Some(h) = &self.hosted {
            let p = (at.x >= 0.0 && at.y >= 0.0).then(|| (at.x as u32, at.y as u32));
            h.free_set_pointer(p, radius as f32);
        }
    }

    /// What the cursor is over (the newest frame's pick, a frame behind the cursor): `at`
    /// (Vector2i), `animal` (−1 for none), `stand` (the plant stand id whose drawn cell is
    /// under it, −1 for none: PICK-STAND), `sky`, and over a surface `cell` (Vector3i, voxels),
    /// `face` (0 −z front, 1 +y top, 2 +z back, 3 −x, 4 +x, 5 −y bottom), `kind` (1 terrain,
    /// 2 a stamped plant or animal cell), `material`, `depth` (voxels); {} before a pick.
    /// A tuft also carries `groundcover` with its support `cell` and `species`.
    #[func]
    fn free_pick(&self) -> VarDictionary {
        let mut d = VarDictionary::new();
        let Some(p) = self.hosted.as_ref().and_then(|h| h.free_pick()) else { return d };
        d.set("at", Vector2i::new(p.at.0 as i32, p.at.1 as i32));
        d.set("animal", p.animal.map_or(-1, |id| id as i64));
        if let Some((site, species)) = p.groundcover() {
            let mut cover = VarDictionary::new();
            cover.set("cell", Vector3i::new(site.x as i32, site.y as i32, site.z as i32));
            cover.set("species", &GString::from(species.name()));
            d.set("groundcover", &cover);
            d.set("stand", -1i64);
        } else {
            d.set("stand", p.stand.map_or(-1, |id| id as i64));
        }
        d.set("sky", p.hit.is_none());
        if let Some(h) = p.hit {
            d.set("cell", Vector3i::new(h.cell[0] as i32, h.cell[1] as i32, h.cell[2] as i32));
            d.set("face", h.face as i64);
            d.set("kind", h.kind as i64);
            d.set("material", h.material as i64);
            d.set("depth", f64::from(h.depth));
        }
        d
    }

    /// The camera asked for: `focus` (Vector3, voxels), `yaw`, `pitch` (degrees), `zoom`
    /// (voxels: the eye's distance, or the picture's height orthographic), `perspective`,
    /// `slice` (−1: all), `locked`, `side` (0–3; −1 free) and `top`, and the newest frame's
    /// `drawn_zoom`, `drawn_yaw`, `drawn_pitch`, `drawn_focus`; {} while off or before its first
    /// frame.
    #[func]
    fn free_camera(&self) -> VarDictionary {
        use cubarium_gpu::wgpu_backend::render_core::Projection;
        let mut d = VarDictionary::new();
        let Some(c) = self.hosted.as_ref().and_then(|h| h.free_camera()) else { return d };
        d.set("focus", Vector3::new(c.focus[0], c.focus[1], c.focus[2]));
        d.set("yaw", f64::from(c.yaw_deg));
        d.set("pitch", f64::from(c.pitch_deg));
        d.set("zoom", f64::from(c.zoom));
        d.set("perspective", matches!(c.projection, Projection::Perspective { .. }));
        d.set("slice", c.slice.map_or(-1, i64::from));
        // APP-LOCKED-ORTHO: whether the view is locked, its side (0–3, −1 free) and top.
        let lock = self.hosted.as_ref().and_then(|h| h.free_lock());
        d.set("locked", lock.is_some());
        d.set("side", lock.map_or(-1, |l| i64::from(l.side)));
        d.set("top", lock.is_some_and(|l| l.top));
        d.set("drone", self.hosted.as_ref().is_some_and(|h| h.free_drone()));
        // DRONE-THIRD: the view from behind, where the drone is, whether the newest frame drew
        // it, and whether that frame's eye is clear of the terrain.
        d.set("third", self.hosted.as_ref().is_some_and(|h| h.free_third()));
        if let Some(p) = self.hosted.as_ref().and_then(|h| h.free_drone_at()) {
            d.set("drone_at", Vector3::new(p[0], p[1], p[2]));
        }
        d.set("drone_shown", self.hosted.as_ref().is_some_and(|h| h.free_drone_shown()));
        if let Some(clear) = self.hosted.as_ref().and_then(|h| h.free_shown_clear()) {
            d.set("drawn_clear", clear);
        }
        if let Some(shown) = self.hosted.as_ref().and_then(|h| h.free_shown_camera()) {
            d.set("drawn_zoom", f64::from(shown.zoom));
            d.set("drawn_yaw", f64::from(shown.yaw_deg));
            d.set("drawn_pitch", f64::from(shown.pitch_deg));
            d.set("drawn_focus", Vector3::new(shown.focus[0], shown.focus[1], shown.focus[2]));
        }
        d
    }

    /// CAM-POSE: the regular (orbit) camera's pose to keep with a save: `focus` (Vector3,
    /// voxels), `yaw`, `pitch` (degrees), `zoom` (voxels, the eye's distance) and `slice` (−1:
    /// all); in the drone view, the orbit camera's as it would be on leaving it. {} while off,
    /// before its first frame, or in the locked or orthographic view.
    #[func]
    fn free_orbit_pose(&self) -> VarDictionary {
        let mut d = VarDictionary::new();
        let Some(p) = self.hosted.as_ref().and_then(|h| h.free_orbit_pose()) else { return d };
        d.set("focus", Vector3::new(p.focus[0], p.focus[1], p.focus[2]));
        d.set("yaw", f64::from(p.yaw_deg));
        d.set("pitch", f64::from(p.pitch_deg));
        d.set("zoom", f64::from(p.zoom));
        d.set("slice", p.slice.map_or(-1, i64::from));
        d
    }

    /// CAM-POSE: open the next world installed at `pose` (`free_orbit_pose`'s keys; `slice`
    /// may be left out): its first frame is drawn there, with no ease from the framed view. A
    /// pose that does not fit that world, or a locked or orthographic view, frames it as
    /// ever. Call it before the load is sent. Whether the pose was taken: {} or a malformed
    /// one (a key missing or not a number) is not, and drops any pose not yet used.
    #[func]
    fn free_open_at(&self, pose: VarDictionary) -> bool {
        let pose = orbit_pose_of(&pose);
        if let Some(h) = &self.hosted {
            h.free_open_at(pose);
        }
        pose.is_some()
    }

    /// Where animal `id` is in the free camera's newest frame, picture pixels; (−1, −1) when
    /// it is not known.
    #[func]
    fn free_animal_screen(&self, id: i64) -> Vector2 {
        u64::try_from(id)
            .ok()
            .and_then(|id| self.hosted.as_ref()?.free_animal_screen(id))
            .map_or(Vector2::new(-1.0, -1.0), |(x, y)| Vector2::new(x, y))
    }

    /// The picked body's bounds in picture pixels, empty when no body projects.
    #[func]
    fn free_animal_bounds(&self, id: i64) -> Rect2 {
        let Some([x, y, right, bottom]) = u64::try_from(id).ok()
            .and_then(|id| self.hosted.as_ref()?.free_animal_bounds(id)) else { return Rect2::default() };
        Rect2::new(Vector2::new(x, y), Vector2::new(right - x, bottom - y))
    }

    /// Where world point `p` (voxels) is in the free camera's newest frame, picture pixels;
    /// (−1, −1) behind the camera or before its first frame.
    #[func]
    fn free_world_screen(&self, p: Vector3) -> Vector2 {
        self.hosted
            .as_ref()
            .and_then(|h| h.free_world_screen([p.x, p.y, p.z]))
            .map_or(Vector2::new(-1.0, -1.0), |(x, y)| Vector2::new(x, y))
    }

    /// Move the free camera's focus to `p` (voxels), keeping yaw, pitch and zoom.
    #[func]
    fn free_set_focus(&self, p: Vector3) {
        if let Some(h) = &self.hosted {
            h.free_set_focus([p.x, p.y, p.z]);
        }
    }

    /// Draw animal `id` highlighted (−1: none).
    #[func]
    fn set_highlight(&self, id: i64) {
        if let Some(h) = &self.hosted {
            h.set_highlight(u64::try_from(id).ok());
        }
    }

    /// Draw the animals with `movement` ("smooth" or "stepped") and `subpixel` placement
    /// (smooth only), from the renderer's next frame on, in this world and every one after.
    /// `startup`: a viewer's stored settings as the renderer starts, under what the
    /// environment named (`CUBARIUM_ANIMALS`, `CUBARIUM_ANIMAL_SUBPIXEL`), which keeps its
    /// value; otherwise a viewer's change while it runs, which applies whole. Returns "" or
    /// why not.
    #[func]
    fn set_animal_motion(&self, movement: GString, subpixel: bool, startup: bool) -> GString {
        let name = movement.to_string();
        let Some(movement) = Movement::parse(&name) else {
            return GString::from(format!("unknown movement {name:?}; valid values: smooth, stepped").as_str());
        };
        let Some(h) = &self.hosted else { return GString::from("the renderer has not started") };
        let m = FigureMotion { movement, subpixel };
        if startup {
            h.set_stored_figure_motion(m);
        } else {
            h.set_figure_motion(m);
        }
        GString::new()
    }

    /// The Settings tab's "Particle effects": `level` "off", "low", "medium" or "high", from
    /// the renderer's next frame on, in this world and every one after, over the config's
    /// `[particles]`. Kinds it turns off fade out, kinds it turns on ease in. Returns "" or
    /// why not.
    #[func]
    fn set_particle_level(&self, level: GString) -> GString {
        let name = level.to_string();
        let Some(level) = ParticleLevel::parse(&name) else {
            return GString::from(format!("unknown particle level {name:?}; valid values: off, low, medium, high").as_str());
        };
        let Some(h) = &self.hosted else { return GString::from("the renderer has not started") };
        h.set_particle_level(level);
        GString::new()
    }

    /// The particle level in force: the viewer's, else what the config's `[particles]` read
    /// as; "" before the renderer starts.
    #[func]
    fn particle_level(&self) -> GString {
        self.hosted.as_ref().map_or_else(GString::new, |h| GString::from(h.particle_level().name()))
    }

    /// Fine-model trial in the free camera; the Settings checkbox.
    #[func]
    fn set_fine_enabled(&self, enabled: bool) {
        if let Some(h) = &self.hosted { h.set_fine_enabled(enabled); }
    }

    #[func]
    fn fine_enabled(&self) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.fine_enabled())
    }

    /// The fine models' detail, "normal" or "fine" (a fine voxel's size on screen in
    /// 1080-row pixels); the Settings choice. Anything else is ignored.
    #[func]
    fn set_fine_detail(&self, detail: GString) {
        let Some(d) = cubarium::voxel::FineDetail::from_name(&detail.to_string()) else { return };
        if let Some(h) = &self.hosted { h.set_fine_detail(d); }
    }

    #[func]
    fn fine_detail(&self) -> GString {
        self.hosted.as_ref().map_or_else(GString::new, |h| GString::from(h.fine_detail().name()))
    }

    #[func]
    fn set_antialiasing(&self, choice: GString) {
        if let Some(host) = &self.hosted && let Ok(mode) = choice.to_string().parse() {
            host.set_antialiasing(mode);
        }
    }

    #[func]
    fn antialiasing(&self) -> GString {
        GString::from(self.hosted.as_ref().map_or("smooth", |h| h.sampling().0.name()))
    }

    #[func]
    fn set_render_scale(&self, percent: i64) {
        let ratio = match percent { 100 => 1., 67 => 1.5, 50 => 2., _ => return };
        if let Some(host) = &self.hosted { host.set_render_ratio(ratio); }
    }

    #[func]
    fn render_scale(&self) -> i64 {
        let ratio = self.hosted.as_ref().map_or(1.0, |h| h.sampling().1);
        (100.0 / ratio).round() as i64
    }

    #[func]
    fn set_vine_fine(&self, enabled: bool) {
        if let Some(h) = &self.hosted { h.set_vine_fine(enabled); }
    }

    #[func]
    fn vine_fine(&self) -> bool { self.hosted.as_ref().is_none_or(|h| h.vine_fine()) }

    #[func]
    fn set_sun_shadows(&self, choice: GString) {
        if let Some(host) = &self.hosted && let Ok(choice) = choice.to_string().parse() {
            host.set_sun_shadows(choice);
        }
    }

    #[func]
    fn sun_shadows(&self) -> GString {
        GString::from(self.hosted.as_ref().map_or("map", |h| h.sun_shadows().name()))
    }

    /// HDR-OUTPUT: enable or disable HDR `Rgba16Float` display output with paper-white and peak
    /// luminance knobs (nits). Off by default; SDR stays identical when false.
    #[func]
    fn set_hdr_output(&self, enabled: bool, paper_white_nits: f64, peak_nits: f64) {
        if let Some(h) = &self.hosted {
            h.set_hdr_output(cubarium_gpu::wgpu_backend::render_core::hdr::HdrOutput {
                enabled,
                paper_white_nits: paper_white_nits as f32,
                peak_nits: peak_nits as f32,
            });
        }
    }

    /// HDR-OUTPUT: current HDR settings (`enabled`, `paper_white_nits`, `peak_nits`, `peak_linear`).
    #[func]
    fn hdr_output(&self) -> VarDictionary {
        let h = self.hosted.as_ref().map_or_else(Default::default, |h| h.hdr_output());
        let mut d = VarDictionary::new();
        d.set("enabled", h.enabled);
        d.set("paper_white_nits", f64::from(h.safe_paper_white_nits()));
        d.set("peak_nits", f64::from(h.safe_peak_nits()));
        d.set("peak_linear", f64::from(h.peak_linear()));
        d
    }

    /// How rigged fine animals draw, "skin" (bending voxels) or "live" (the posed mesh
    /// voxelised each frame); the Settings choice. Anything else is ignored.
    #[func]
    fn set_fine_animal_draw(&self, draw: GString) {
        let Some(d) = cubarium::voxel::FineAnimalDraw::from_name(&draw.to_string()) else { return };
        if let Some(h) = &self.hosted { h.set_fine_animal_draw(d); }
    }

    #[func]
    fn fine_animal_draw(&self) -> GString {
        self.hosted.as_ref().map_or_else(GString::new, |h| GString::from(h.fine_animal_draw().name()))
    }

    /// MODELS-WORLD: subject `subject` ("store", "workbench", "rack", "latrine", "beacon") draws
    /// candidate `name` (one of `building_candidates(subject)`) from the next frame on, each of
    /// its buildings in view cross-fading; the dev menu's row. "" when taken, else why not (an
    /// unknown subject, or no renderer yet).
    #[func]
    fn set_building_model(&self, subject: GString, name: GString) -> GString {
        let Some(h) = &self.hosted else { return GString::from("the renderer has not started") };
        match h.set_building_model(&subject.to_string(), &name.to_string()) {
            Ok(()) => GString::new(),
            Err(e) => GString::from(e.as_str()),
        }
    }

    /// MODELS-WORLD: the candidate subject `subject` draws ("" before the renderer starts, or
    /// for an unknown subject).
    #[func]
    fn building_model(&self, subject: GString) -> GString {
        self.hosted.as_ref().map_or_else(GString::new, |h| GString::from(h.building_model(&subject.to_string()).as_str()))
    }

    /// MODELS-WORLD: subject `subject`'s candidates in order (empty before the renderer starts,
    /// for an unknown subject, or with no model files).
    #[func]
    fn building_candidates(&self, subject: GString) -> PackedStringArray {
        let mut out = PackedStringArray::new();
        if let Some(h) = &self.hosted {
            for n in h.building_candidates(&subject.to_string()) {
                out.push(n.as_str());
            }
        }
        out
    }

    /// MODELS-WORLD: draw the colony's buildings as models (true) or keep today's picture.
    #[func]
    fn set_buildings_enabled(&self, on: bool) {
        if let Some(h) = &self.hosted { h.set_buildings_enabled(on); }
    }

    #[func]
    fn buildings_enabled(&self) -> bool {
        self.hosted.as_ref().is_some_and(|h| h.buildings_config().enabled)
    }

    /// The animals' live settings: `models` (false: stamped animals, which they do not
    /// apply to), `movement` and `subpixel` asked for, `drawn_movement` and `drawn_subpixel`
    /// those the newest frame was drawn with (absent before one), and `env_movement`,
    /// `env_subpixel`: whether the environment named them at startup.
    #[func]
    fn animal_motion(&self) -> VarDictionary {
        let mut d = VarDictionary::new();
        let Some(h) = &self.hosted else { return d };
        let (asked, drawn) = h.figure_motion();
        d.set("models", &asked.is_some().to_variant());
        if let Some(m) = asked {
            d.set("movement", &GString::from(m.movement.name()).to_variant());
            d.set("subpixel", &m.subpixel.to_variant());
        }
        if let Some(m) = drawn {
            d.set("drawn_movement", &GString::from(m.movement.name()).to_variant());
            d.set("drawn_subpixel", &m.subpixel.to_variant());
        }
        let pins = h.figure_env_pins();
        d.set("env_movement", &pins.movement.to_variant());
        d.set("env_subpixel", &pins.subpixel.to_variant());
        d
    }

    /// The animal under world raster pixel `(px, py)`, or nearest within `radius` raster
    /// pixels; −1 for none.
    #[func]
    fn pick(&self, px: i64, py: i64, radius: f64) -> i64 {
        self.hosted
            .as_ref()
            .and_then(|h| h.pick(px as i32, py as i32, radius as f32))
            .map_or(-1, |id| id as i64)
    }

    /// Where animal `id` is drawn, world raster pixels; `(-1, -1)` when it is not.
    #[func]
    fn animal_at(&self, id: i64) -> Vector2 {
        u64::try_from(id)
            .ok()
            .and_then(|id| self.hosted.as_ref()?.animal_at(id))
            .map_or(Vector2::new(-1.0, -1.0), |(x, y)| Vector2::new(x, y))
    }

    /// VRAM-FIT: what the player is told of the free camera's fit to video memory: 0 full
    /// quality, 1 drawn at lower quality (plants without supersampling), 2 at a lower
    /// resolution, 3 nothing drawn (video memory full; it retries by itself).
    #[func]
    fn video_memory_state(&self) -> i64 {
        self.hosted.as_ref().map_or(0, |h| i64::from(h.stats().free_fit_notice))
    }

    /// VRAM-FIT: the fit's log lines since the last call (an episode's first fault with what
    /// failed, each step change, each recovery), for the app's log. BLANK-START: with them
    /// the render core's (a build begun, finished, failed or discarded; a long wait for it).
    #[func]
    fn take_video_memory_notes(&self) -> PackedStringArray {
        let mut out = PackedStringArray::new();
        if let Some(h) = &self.hosted {
            for n in h.take_fit_notes() {
                out.push(n.as_str());
            }
        }
        out
    }

    /// What the presenter has spent: `frames`, and cumulative milliseconds `record_ms` (CPU),
    /// `gpu_ms`, `copy_ms` (the read-back copy), `pack_ms` over `packs` (on the pack thread),
    /// `snapshot_ms` over `snapshots` (the loop's copy for the pack); `packs_refused`,
    /// `displaced` (frames posted over an untaken one), `unlit` (the picture shown before its
    /// sky shading has been baked and eased in); `upload_bytes` and `uploads` (the current world's recorded image
    /// bytes and staged batches, including empty batches).
    #[func]
    fn stats(&self) -> VarDictionary {
        let mut d = VarDictionary::new();
        if let Some(h) = &self.hosted {
            let s = h.stats();
            d.set("frames", &(s.frames as i64).to_variant());
            d.set("record_ms", &s.record_ms.to_variant());
            d.set("gpu_ms", &s.gpu_ms.to_variant());
            d.set("copy_ms", &s.copy_ms.to_variant());
            d.set("pack_ms", &s.pack_ms.to_variant());
            d.set("packs", &(s.packs as i64).to_variant());
            d.set("present_wait_ms", s.present_wait_ms);
            d.set("present_wait_max_ms", s.present_wait_max_ms);
            d.set("present_calls", s.present_calls as i64);
            d.set("pack_hold_ms", s.pack_hold_ms);
            d.set("pack_hold_max_ms", s.pack_hold_max_ms);
            d.set("pack_max_ms", s.pack_max_ms);
            d.set("whole_paths", s.whole_paths as i64);
            d.set("remeshed_chunks", s.remeshed_chunks as i64);
            d.set("mesh_all_reclasses", s.mesh_all_reclasses as i64);
            d.set("full_uploads", s.full_uploads as i64);
            // RB-PACK: world packets the presenter adopted (world versions shown) and the
            // chunks it installed from them (`remeshed_chunks` counts its own remeshes only).
            d.set("adoptions", s.adoptions as i64);
            d.set("installed_chunks", s.installed_chunks as i64);
            // RB-PACK: each pack phase's cumulative ms (`CUBARIUM_PACK_LAPS=1`).
            for (name, ms) in s.pack_laps.iter() {
                d.set(format!("lap_{name}").as_str(), ms);
            }

            d.set("upload_bytes", &(s.upload_bytes as i64).to_variant());
            d.set("uploads", &(s.uploads as i64).to_variant());
            d.set("snapshot_ms", &s.snapshot_ms.to_variant());
            d.set("snapshots", &(s.snapshots as i64).to_variant());
            d.set("packs_refused", &(s.packs_refused as i64).to_variant());
            d.set("displaced", &(s.displaced as i64).to_variant());
            d.set("unlit", &s.unlit.to_variant());
            d.set("free_frames", s.free_frames as i64);
            d.set("free_gpu_ms", s.free_gpu_ms);
            d.set("free_wall_ms", s.free_wall_ms);
            d.set("free_uploads", s.free_uploads as i64);
            d.set("free_latency_ms", s.free_latency_ms);
            d.set("free_uploads_owed", s.free_uploads_owed as i64);
            d.set("rtx_wall_ms", s.rtx_wall_ms);
            d.set("rtx_builds", s.rtx_builds as i64);
            d.set("rtx_slots_written", s.rtx_slots_written as i64);
            d.set("rtx_blas_built", s.rtx_blas_built as i64);
            d.set("rtx_instances", s.rtx_instances as i64);
            d.set("rtx_slots_total", s.rtx_slots_total as i64);
            // APP-PERF-AB: cumulative GPU ms per pass and their sample counts.
            for (name, ms) in cubarium::sink::gpu::voxel::hosted::PASS_NAMES.iter().zip(s.passes) {
                d.set(format!("pass_{name}_ms").as_str(), ms);
            }
            d.set("pass_fixed_n", s.pass_fixed_n as i64);
            d.set("pass_free_n", s.pass_free_n as i64);
            d.set("free_water_listed", s.free_water_listed as i64);
            d.set("free_water_tiles", s.free_water_tiles as i64);
            if let Some(wd) = s.walk_diag {
                d.set("walk_steps_mean", wd.mean_steps);
                d.set("walk_steps_p50", i64::from(wd.p50_steps));
                d.set("walk_steps_p95", i64::from(wd.p95_steps));
                d.set("walk_steps_p99", i64::from(wd.p99_steps));
                d.set("walk_empty_prefix_mean", wd.mean_empty_prefix);
                d.set("walk_unskipped_steps_mean", wd.unskipped_mean_steps);
                d.set("walk_unskipped_steps_p99", i64::from(wd.unskipped_p99_steps));
            }
            d.set("handoff_frames", s.handoff_frames as i64);
            // PRESENT-LAPS: the presenter's call in laps, cumulative ms (measurement only; the
            // probe's `whole.present_laps_ms` reads the same sums).
            for (name, ms) in ["call", "intake", "deliver", "post", "free", "free_prep", "free_submit"].iter().zip(s.present_laps_ms) {
                d.set(format!("present_lap_{name}_ms").as_str(), ms);
            }
            // RF-SWITCH 4b (the render feed's bench keys, plan §7): the session post and its
            // producer as cumulative means with their counts; the encoder's mean and max;
            // list records and bytes, the scrub's fixed texels (running totals); the plant
            // cells expanded; the GPU world's stages per timed frame; RSS and VRAM.
            let mean = |ms: f64, n: u64| if n > 0 { ms / n as f64 } else { 0.0 };
            d.set("post_ms", mean(s.snapshot_ms, s.snapshots));
            d.set("post_updates", s.snapshots as i64);
            d.set("producer_ms", mean(s.producer_ms, s.producers));
            d.set("producer_updates", s.producers as i64);
            d.set("encoder_ms", mean(s.encode_ms, s.encodes));
            d.set("encoder_max_ms", s.encode_max_ms);
            d.set("encodes", s.encodes as i64);
            d.set("list_records", s.list_records as i64);
            d.set("list_bytes", s.list_bytes as i64);
            d.set("scrub_fixed_texels", s.scrub_fixed_texels as i64);
            d.set("plant_cell_count", s.plant_cells as i64);
            for (name, ms) in cubarium::sink::gpu::voxel::hosted::FEED_PASS_NAMES.iter().zip(s.feed_passes) {
                d.set(format!("pass_{name}_ms").as_str(), ms);
            }
            d.set("feed_pass_n", s.feed_pass_n as i64);
            d.set("vram_mib", s.vram_bytes as f64 / (1u64 << 20) as f64);
            d.set("vram_peak_mib", s.vram_peak_bytes as f64 / (1u64 << 20) as f64);
            d.set("free_fit_step", s.free_fit_step as i64);
            d.set("free_faults", s.free_faults as i64);
            d.set("free_fit_notice", i64::from(s.free_fit_notice));
            if let Some(rss) = cubarium::render_meter::rss_bytes() {
                d.set("rss_mib", rss as f64 / (1u64 << 20) as f64);
            }
        }
        #[cfg(unix)]
        if let Some(p) = &self.handoff {
            let hs = p.stats();
            d.set("handoff_gpu_frames", hs.gpu_frames as i64);
            d.set("handoff_cpu_frames", hs.cpu_frames as i64);
            d.set("handoff_full", hs.full as i64);
            d.set("handoff_generations", hs.generations as i64);
            d.set("handoff_checked", hs.checked as i64);
        }
        d.set("bridge_resizes", self.bridge.resizes as i64);
        d.set("bridge_in_place", self.bridge.in_place as i64);
        d
    }

    // --- FRAME-HANDOFF: frames into a texture Godot draws, without the CPU ----------------

    /// Hand frames over in images shared with Godot's GPU device: `instance`, `physical`,
    /// `device`, `queue` and `family` are its main RenderingDevice's `get_driver_resource`
    /// handles (TOPMOST_OBJECT, PHYSICAL_DEVICE, LOGICAL_DEVICE, COMMAND_QUEUE, QUEUE_FAMILY)
    /// and nothing else, asked on Godot's render thread; `verify` reads every frame back as
    /// well (to compare); `check_frames` the self-check's frames; `early` is the negative
    /// control (each slot given back as it is taken). Returns "" or why not (then frames keep
    /// coming as bytes).
    #[cfg(unix)]
    #[func]
    #[allow(clippy::too_many_arguments)]
    fn handoff_enable(&mut self, instance: i64, physical: i64, device: i64, queue: i64, family: i64, verify: bool, check_frames: i64, early: bool) -> GString {
        let Some(h) = &self.hosted else { return GString::from("the renderer has not started") };
        if !RenderingServer::singleton().is_on_render_thread() {
            return GString::from("Godot renders on a thread of its own");
        }
        let godot = match GodotDevice::from_godot(instance as u64, physical as u64, device as u64, queue as u64, family as u64) {
            Ok(g) => g,
            Err(e) => return GString::from(format!("{e:#}").as_str()),
        };
        let slots = std::env::var("CUBARIUM_FRAME_HANDOFF_SLOTS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(cubarium_gpu::handoff_pool::SLOTS);
        match HandoffPool::new(godot, slots, verify, check_frames.max(0) as u64) {
            Ok(pool) => {
                let as_handoff: Arc<dyn FrameHandoff> = pool.clone();
                h.set_handoff(Some(as_handoff));
                self.handoff = Some(pool);
                self.early_release = early;
                GString::new()
            }
            Err(e) => GString::from(format!("{e:#}").as_str()),
        }
    }

    /// What the handoff found on Godot's device (`godot_*`) and, once a frame opened it, ours
    /// (`ours_*`): `name`, `api`, `memory_fd_listed`/`_enabled`, `semaphore_fd_listed`/
    /// `_enabled`, `timeline_enabled`, `exportable`, `importable`, `uuid` (device, driver); and
    /// `same_gpu`.
    #[cfg(unix)]
    #[func]
    fn handoff_probe(&self) -> VarDictionary {
        let mut d = VarDictionary::new();
        let Some(p) = &self.handoff else { return d };
        let put = |d: &mut VarDictionary, k: &str, p: &Probe| {
            d.set(format!("{k}_name").as_str(), &GString::from(p.name.as_str()));
            d.set(format!("{k}_api").as_str(), &GString::from(p.api.as_str()));
            d.set(format!("{k}_memory_fd_listed").as_str(), p.memory_fd_listed);
            d.set(format!("{k}_memory_fd_enabled").as_str(), p.memory_fd_enabled);
            d.set(format!("{k}_semaphore_fd_listed").as_str(), p.semaphore_fd_listed);
            d.set(format!("{k}_semaphore_fd_enabled").as_str(), p.semaphore_fd_enabled);
            d.set(format!("{k}_timeline_enabled").as_str(), p.timeline_enabled);
            d.set(format!("{k}_exportable").as_str(), p.exportable);
            d.set(format!("{k}_importable").as_str(), p.importable);
            d.set(format!("{k}_exportable_hdr").as_str(), p.exportable_hdr);
            d.set(format!("{k}_importable_hdr").as_str(), p.importable_hdr);
            let uuid = p.ids.map_or_else(String::new, |i| format!("{:02x?} {:02x?}", i.device_uuid, i.driver_uuid));
            d.set(format!("{k}_uuid").as_str(), &GString::from(uuid.as_str()));
            let family = |f: Option<u32>| f.map_or(-1, i64::from);
            d.set(format!("{k}_queue_family").as_str(), family(p.queue_family));
            d.set(format!("{k}_transfer_family").as_str(), family(p.transfer_family));
        };
        put(&mut d, "godot", p.godot_probe());
        if let Some(ours) = p.our_probe() {
            put(&mut d, "ours", &ours);
            d.set("same_gpu", cubarium_gpu::handoff_vk::same_gpu(&ours, p.godot_probe()));
        }
        d
    }

    /// The handoff's turn on Godot's main thread, each frame before `take_frame`: `import_gen`,
    /// `width`, `height` and `images` (Godot-side VkImages to wrap with
    /// `texture_create_from_extension`, clear and copy from once, then `handoff_armed` when
    /// that frame finished on the GPU); `retire` (generations whose textures to free now, then
    /// `handoff_forget` each once a later frame finished); `failed` (said once); or {}.
    #[cfg(unix)]
    #[func]
    fn handoff_service(&mut self) -> VarDictionary {
        let mut d = VarDictionary::new();
        let Some(p) = &self.handoff else { return d };
        let s = p.service(godot::classes::Engine::singleton().get_process_frames());
        if let Some((id, size, format, images)) = s.import {
            d.set("import_gen", id as i64);
            d.set("width", size.0 as i64);
            d.set("height", size.1 as i64);
            d.set("hdr", format.is_hdr());
            let images: Vec<i64> = images.into_iter().map(|i| i as i64).collect();
            d.set("images", &PackedInt64Array::from(images.as_slice()));
        }
        if !s.retire.is_empty() {
            let gens: Vec<i64> = s.retire.into_iter().map(|g| g as i64).collect();
            d.set("retire", &PackedInt64Array::from(gens.as_slice()));
        }
        if let Some(f) = s.failed {
            d.set("failed", &GString::from(f.as_str()));
        }
        d
    }

    /// Generation `generation` is wrapped and its arming frame finished on Godot's GPU (`ok`),
    /// or Godot could not wrap it (the handoff turns off).
    #[cfg(unix)]
    #[func]
    fn handoff_armed(&self, generation: i64, ok: bool) {
        if let Some(p) = &self.handoff {
            p.armed(generation as u64, ok);
        }
    }

    /// The Godot frame that copied `slot` of `generation` for `serial` finished on its GPU.
    #[cfg(unix)]
    #[func]
    fn handoff_release(&self, generation: i64, slot: i64, serial: i64) -> bool {
        let (Some(p), Ok(slot)) = (&self.handoff, usize::try_from(slot)) else { return false };
        p.release(generation as u64, slot, serial as u64)
    }

    /// Generation `generation`'s textures are freed and a later frame finished on Godot's GPU.
    #[cfg(unix)]
    #[func]
    fn handoff_forget(&self, generation: i64) {
        if let Some(p) = &self.handoff {
            p.forget(generation as u64);
        }
    }

    /// The view compared a self-check frame's slot with its bytes: the same, or not (then the
    /// handoff turns off and frames come as bytes).
    #[cfg(unix)]
    #[func]
    fn handoff_checked(&self, same: bool) {
        if let Some(p) = &self.handoff {
            p.checked(same);
        }
    }

    /// Turn the handoff off for good: frames come as bytes from the next one on.
    #[cfg(unix)]
    #[func]
    fn handoff_disable(&self, why: GString) {
        if let Some(p) = &self.handoff {
            p.disable(&why.to_string());
        }
    }

    /// "none" (not asked), "starting", "arming", "checking", "on", or "off: why".
    #[cfg(unix)]
    #[func]
    fn handoff_state(&self) -> GString {
        GString::from(self.handoff.as_ref().map_or_else(|| "none".to_string(), |p| p.state()).as_str())
    }

    /// LOAD-FAIL: where the graphics the world waits on stand, for the player: `state` ""
    /// (nothing to say: drawn, or not waiting on them), "building" (still being prepared) or
    /// "failed" (they could not be prepared); `waited_s`, seconds the world has waited on them;
    /// `reason`, the renderer's error in one line when failed. Safe to poll every frame.
    #[func]
    fn graphics_state(&self) -> VarDictionary {
        use cubarium::sink::gpu::voxel::hosted::GraphicsState;
        let g = self.hosted.as_ref().map(|h| h.graphics()).unwrap_or_default();
        let state = match g.state {
            GraphicsState::Idle => "",
            GraphicsState::Building => "building",
            GraphicsState::Failed => "failed",
        };
        let mut d = VarDictionary::new();
        d.set("state", &GString::from(state).to_variant());
        d.set("waited_s", f64::from(g.waited_s));
        d.set("reason", &GString::from(g.reason.as_str()).to_variant());
        d
    }

    /// The last thing that went wrong, or "".
    #[func]
    fn error(&self) -> GString {
        self.hosted.as_ref().and_then(|h| h.error()).map_or_else(GString::new, |e| GString::from(e.as_str()))
    }

    /// Free the GPU renderer; the frames already taken stay. A still thumbnail does this.
    #[func]
    fn release(&self) {
        if let Some(h) = &self.hosted {
            h.release();
        }
    }
}

impl WorldRenderer {
    fn show_static(&mut self, session: Gd<CubariumSession>, index: i64, queued: bool) {
        self.detach();
        let (Some(h), Ok(i)) = (&self.hosted, usize::try_from(index)) else { return };
        h.show_static(session.bind().session.candidate_source(), i, queued);
    }
}

impl Drop for WorldRenderer {
    fn drop(&mut self) {
        self.detach();
    }
}

/// DEV-ROWS: a panel row's value as a config value (`None`: no bool, number or name).
fn toml_of(v: &Variant) -> Option<toml::Value> {
    match v.get_type() {
        VariantType::BOOL => Some(toml::Value::Boolean(v.to::<bool>())),
        VariantType::INT => Some(toml::Value::Integer(v.to::<i64>())),
        VariantType::FLOAT => Some(toml::Value::Float(v.to::<f64>())),
        VariantType::STRING | VariantType::STRING_NAME => Some(toml::Value::String(v.stringify().to_string())),
        _ => None,
    }
}

/// CAM-POSE: `free_orbit_pose`'s dictionary as a pose (`None`: a key missing or not a number;
/// `slice` may be left out). Whether it fits a world is the renderer's question.
fn orbit_pose_of(d: &VarDictionary) -> Option<cubarium::sink::gpu::voxel::hosted::free_cam::OrbitPose> {
    let number = |key: &str| {
        let v = d.get(key)?;
        match v.get_type() {
            VariantType::INT => Some(v.to::<i64>() as f64),
            VariantType::FLOAT => Some(v.to::<f64>()),
            _ => None,
        }
    };
    let focus = d.get("focus").filter(|v| v.get_type() == VariantType::VECTOR3)?.to::<Vector3>();
    let slice = match d.get("slice") {
        None => None,
        Some(_) => Some(number("slice")?).filter(|s| *s >= 0.0).map(|s| s.min(i32::MAX as f64) as i32),
    };
    Some(cubarium::sink::gpu::voxel::hosted::free_cam::OrbitPose {
        focus: [focus.x, focus.y, focus.z],
        yaw_deg: number("yaw")? as f32,
        pitch_deg: number("pitch")? as f32,
        zoom: number("zoom")? as f32,
        slice,
    })
}

/// DEV-ROWS: a config value for a panel row (nil for tables, arrays and dates: no row's).
fn variant_of(v: &toml::Value) -> Variant {
    match v {
        toml::Value::Boolean(b) => b.to_variant(),
        toml::Value::Integer(i) => i.to_variant(),
        toml::Value::Float(f) => f.to_variant(),
        toml::Value::String(s) => GString::from(s.as_str()).to_variant(),
        _ => Variant::nil(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    impl ByteSlot for Vec<u8> {
        fn len(&self) -> usize {
            Vec::len(self)
        }
        fn resize(&mut self, len: usize) {
            Vec::resize(self, len, 0);
        }
        fn as_slice(&self) -> &[u8] {
            Vec::as_slice(self)
        }
        fn as_mut_slice(&mut self) -> &mut [u8] {
            Vec::as_mut_slice(self)
        }
    }

    fn pattern(w: usize, h: usize, seed: u8) -> Vec<u8> {
        (0..w * h * 4).map(|i| seed.wrapping_add((i * 37 + 13) as u8)).collect()
    }

    // Model Godot byte arrays held by the view and by an outstanding self-check.
    impl ByteSlot for Rc<Vec<u8>> {
        fn len(&self) -> usize { self.as_ref().len() }
        fn resize(&mut self, len: usize) { Rc::make_mut(self).resize(len, 0); }
        fn as_slice(&self) -> &[u8] { self.as_ref().as_slice() }
        fn as_mut_slice(&mut self) -> &mut [u8] { Rc::make_mut(self).as_mut_slice() }
    }

    #[test]
    fn bridge_gpu_only_releases_check_buffers_and_can_resume_cpu_frames() {
        let mut bridge = FrameBridge::<Rc<Vec<u8>>>::default();
        let pending = bridge.frame_bytes(&[1, 2, 3, 4]).unwrap();
        let shown = bridge.frame_bytes(&[5, 6, 7, 8]).unwrap();
        assert_eq!((Rc::strong_count(&pending), Rc::strong_count(&shown)), (2, 2));
        for _ in 0..3 {
            assert!(bridge.frame_bytes(&[]).is_none());
            assert_eq!((Rc::strong_count(&pending), Rc::strong_count(&shown)), (1, 1));
            assert!(bridge.slots.iter().all(|slot| slot.capacity() == 0));
        }
        // A later CPU fallback can have a different format or size. Its slots warm once.
        for n in 9..13 {
            let bytes = [n; 8];
            assert_eq!(bridge.frame_bytes(&bytes).unwrap().as_slice(), &bytes);
        }
        assert_eq!((bridge.resizes, bridge.in_place), (4, 2));
        assert_eq!(pending.as_slice(), &[1, 2, 3, 4]);
        assert_eq!(shown.as_slice(), &[5, 6, 7, 8]);
    }

    #[test]
    fn bridge_reuses_two_slots_without_mutating_shown_frame() {
        let mut bridge: FrameBridge<Vec<u8>> = FrameBridge::default();
        let mut ptrs = [std::ptr::null(); 2];
        for frame in 0..8u8 {
            let src = pattern(16, 12, frame);
            let prev_slot = (frame as usize).wrapping_sub(1) & 1;
            let prev_snapshot = if frame > 0 { Some(bridge.slots[prev_slot].clone()) } else { None };
            let out = bridge.write(&src);
            assert_eq!(out, src, "frame {frame} bytes must match exactly");
            let slot = (frame as usize) & 1;
            let ptr = bridge.slots[slot].as_ptr();
            if frame < 2 {
                ptrs[slot] = ptr;
                assert_eq!(bridge.resizes, (frame + 1) as u64);
                assert_eq!(bridge.in_place, 0);
            } else {
                assert_eq!(ptr, ptrs[slot], "slot {slot} must be reused in place on frame {frame}");
                assert_eq!(bridge.resizes, 2, "no resize after both slots are sized");
                assert_eq!(bridge.in_place, (frame - 1) as u64);
            }
            if let Some(prev) = prev_snapshot {
                assert_eq!(
                    bridge.slots[prev_slot], prev,
                    "writing frame {frame} into slot {slot} must never touch the shown slot {prev_slot}"
                );
            }
        }
    }

    #[test]
    fn bridge_resize_reallocates_once_per_slot_and_preserves_bytes() {
        let mut bridge: FrameBridge<Vec<u8>> = FrameBridge::default();
        let sizes = [(8, 6, 4u8), (20, 14, 4), (6, 4, 4)];
        let mut expected_resizes = 0u64;
        let mut expected_in_place = 0u64;
        for (phase, &(w, h, count)) in sizes.iter().enumerate() {
            let mut ptrs = [std::ptr::null(); 2];
            for i in 0..count {
                let src = pattern(w, h, (phase as u8) * 31 + i);
                let out = bridge.write(&src);
                assert_eq!(out, src, "phase {phase} frame {i} at {w}x{h} must match");
                let slot = (bridge.next - 1) & 1;
                if i < 2 {
                    expected_resizes += 1;
                    ptrs[slot] = bridge.slots[slot].as_ptr();
                } else {
                    expected_in_place += 1;
                    assert_eq!(
                        bridge.slots[slot].as_ptr(),
                        ptrs[slot],
                        "phase {phase} frame {i} slot {slot} must stay at its resized allocation"
                    );
                }
                assert_eq!(bridge.resizes, expected_resizes);
                assert_eq!(bridge.in_place, expected_in_place);
            }
        }
    }
}
