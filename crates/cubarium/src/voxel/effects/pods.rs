//! RS-DRAW: **the rimling's swarms** for the renderer. A swarm (a pod) is a group of tiny
//! insects with one headcount that moves as one; the render core draws it as a cloud of dots
//! (`cubarium_gpu::wgpu_backend::render_core::pod_dots`). This presenter keeps the pods of the
//! last observed tick and, each frame, puts each pod where it is between its last two motion
//! steps: the sim moves a flying pod every `fauna.rimling.pod_move_s` (from `prev_pos` to `pos`),
//! so it is drawn one step behind, sliding from `prev_pos` at the step to `pos` one step later.
//! A pod settled on a plant stand is drawn on that stand's leafy crown (its foliage layers that
//! hold leaf: their middle, widest radius and height), so its dots sit on the outer leaves; the
//! sim's landing point is the crown's middle clamped to the pods' height band, so on a crown
//! above the band the dots are drawn higher than the pod's own point.
//!
//! The swarms are animals, not an effect: the Settings tab's particle level never hides them;
//! `[particles.rimling] on` does.
use std::sync::Arc;

use cubarium_gpu::particles::Pod;
pub use cubarium_gpu::wgpu_backend::render_core::pod_dots::DotShape;
use cubarium_voxel::TICK_HZ;
use cubarium_voxel_fauna::FaunaView;
use cubarium_voxel_flora::FloraView;
use serde::{Deserialize, Serialize};

/// The swarms' drawing knobs (`[particles.rimling]`). Presentation only. The dot size and colour
/// are Wrysk's (2026-12-08: a quarter voxel; concept C's magenta, "fine for now").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RimlingDots {
    /// The swarms are drawn.
    pub on: bool,
    /// The dots' colour, sRGB `0xRRGGBB` (opaque, unlit, no glow): concept C (twin-sail)'s
    /// magenta body, Wrysk 2026-12-08 "C is fine for now". Read from `interim_srgb` too, the
    /// key's name while the colour was an interim grey.
    #[serde(alias = "interim_srgb")]
    pub srgb: u32,
    /// Dots a swarm at most (one a head up to it).
    pub dots_max: u32,
    /// Dots a frame at most, all swarms together (nearest first): the swarms' own budget,
    /// apart from the particles' `max`.
    pub budget: u32,
    /// World voxels from the eye within which a swarm draws all its dots; beyond, fewer in
    /// proportion (at least one).
    pub full_vox: f32,
    /// A dot's radius (a cube's half-edge), world voxels: 0.125, a dot a quarter voxel across,
    /// about 3 cm at the 12.5 cm world voxel (Wrysk 2026-12-08, "a quarter voxel, about 3 cm";
    /// 2026-12-10 on the 6 cm cubes, "these seem kind of big"); the sim rimling's true size is
    /// 0.06 (1.5 cm long).
    pub dot_vox: f32,
    /// A flying swarm's dots lie in a ball of this radius, world voxels.
    pub flying_spread_vox: f32,
    /// A settled swarm's dots lie within this radius of its host's landing point across (half
    /// of it up and down), world voxels.
    pub settled_spread_vox: f32,
    /// A dot's shape: `"cube"` (default: a hard, opaque, shaded block; Wrysk 2026-12-10, card
    /// 20261210-9rhnb, "cube works"), `"square"`, or `"disc"` (the soft round dot before).
    pub shape: DotShape,
}

impl Default for RimlingDots {
    fn default() -> Self {
        RimlingDots {
            on: true,
            srgb: 0xE00090,
            dots_max: 24,
            budget: 4096,
            full_vox: 64.0,
            dot_vox: 0.125,
            flying_spread_vox: 2.0,
            settled_spread_vox: 3.0,
            shape: DotShape::Cube,
        }
    }
}

fn linear(c: u8) -> f32 {
    let s = f32::from(c) / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

impl RimlingDots {
    /// The render core's knobs.
    pub fn look(&self) -> cubarium_gpu::wgpu_backend::render_core::pod_dots::PodLook {
        let c = self.srgb;
        cubarium_gpu::wgpu_backend::render_core::pod_dots::PodLook {
            on: self.on,
            dots_max: self.dots_max,
            budget: self.budget,
            full_vox: self.full_vox,
            dot_vox: self.dot_vox,
            flying_spread_vox: self.flying_spread_vox,
            settled_spread_vox: self.settled_spread_vox,
            rgb: [linear((c >> 16) as u8), linear((c >> 8) as u8), linear(c as u8)],
            shape: self.shape,
        }
    }
}

/// One pod as last observed, world voxels; `crown`: settled on a stand, its crown's middle,
/// radius and half height.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    id: u64,
    pos: [f32; 3],
    prev: [f32; 3],
    count: u32,
    flying: bool,
    crown: Option<([f32; 3], [f32; 2])>,
}

/// The leafy crown of the stand a settled pod is on (`state` and `site` its own): the middle of
/// the foliage layers holding leaf, their widest radius and half their height, voxels.
fn crown_of(flora: &FloraView<'_>, pod: &cubarium_voxel_fauna::pods::RimlingPod) -> Option<([f32; 3], [f32; 2])> {
    use cubarium_voxel_fauna::larva::LarvaHost;
    use cubarium_voxel_fauna::pods::PodState;
    let PodState::Settled { host: LarvaHost::Stand(id) } = pod.state else { return None };
    let site = pod.trip.site?;
    let stand = flora.stands_on(site).iter().find(|s| s.id == id)?;
    let (mut lo, mut hi, mut r) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
    for l in flora.layers(stand).filter(|l| l.stock > 0.0) {
        lo = lo.min(l.band_v[0]);
        hi = hi.max(l.band_v[1]);
        r = r.max(l.radius_v);
    }
    (lo.is_finite() && hi.is_finite() && r > 0.0).then(|| {
        let at = [site.x as f32 + 0.5, (0.5 * (lo + hi)) as f32, site.z as f32 + 0.5];
        (at, [r as f32, (0.5 * (hi - lo)).max(0.5) as f32])
    })
}

/// The pods of the last observed tick and the clock they move on.
#[derive(Clone, Debug, Default)]
pub struct PodTrack {
    pods: Arc<Vec<Seen>>,
    /// The fauna tick they were observed at, and ticks between the sim's motion steps.
    tick: u64,
    move_ticks: u64,
    /// The world's width and depth in voxels, and whether it wraps in z.
    dims: [f32; 2],
    wrap_z: bool,
}

impl PodTrack {
    /// The pods of `fauna` (a world of `voxel_m` voxels, `dims` wide and deep, wrapping in z
    /// with `wrap_z`), at its tick.
    pub fn observe(&mut self, fauna: &FaunaView<'_>, flora: &FloraView<'_>, voxel_m: f64, dims: [u32; 2], wrap_z: bool) {
        let v = if voxel_m > 0.0 { 1.0 / voxel_m } else { 0.0 };
        let to = |p: [f64; 3]| p.map(|x| (x * v) as f32);
        let pods: Vec<Seen> = fauna
            .pods
            .pods()
            .iter()
            .map(|p| Seen { id: p.id, pos: to(p.pos), prev: to(p.prev_pos), count: p.count, flying: p.flying(), crown: if p.flying() { None } else { crown_of(flora, p) } })
            .collect();
        if *self.pods != pods {
            self.pods = Arc::new(pods);
        }
        self.tick = fauna.tick;
        let move_s = fauna.config.rimling.pod_move_s.max(cubarium_voxel::DT);
        self.move_ticks = cubarium_voxel::ticks_at_least_one(move_s);
        self.dims = dims.map(|d| d as f32);
        self.wrap_z = wrap_z;
    }

    /// Forget every pod (a world change or a rewind).
    pub fn clear(&mut self) {
        *self = PodTrack::default();
    }

    /// How far (0..1) from `prev` to `pos` a pod is drawn at `now`, unwrapped seconds on the
    /// fauna clock: the share of a motion step since the last step at or before the observed
    /// tick (the sim steps on ticks that are multiples of `move_ticks`).
    pub fn share_at(&self, now: f64) -> f32 {
        let n = self.move_ticks.max(1);
        let step = self.tick - self.tick % n;
        let t = now * f64::from(TICK_HZ);
        ((t - step as f64) / n as f64).clamp(0.0, 1.0) as f32
    }

    /// Every pod where it is drawn at `now` (fauna clock), canonical lap, into `out` (cleared).
    pub fn at(&self, now: f64, out: &mut Vec<Pod>) {
        out.clear();
        let s = self.share_at(now);
        let [w, d] = self.dims;
        let wraps = [w > 0.0, false, self.wrap_z && d > 0.0];
        let size = [w, 1.0, d];
        for p in self.pods.iter() {
            if let Some((at, crown)) = p.crown {
                out.push(Pod { id: p.id, at, count: p.count, flying: false, crown: Some(crown) });
                continue;
            }
            let at: [f32; 3] = std::array::from_fn(|k| {
                let mut delta = p.pos[k] - p.prev[k];
                if wraps[k] {
                    // The short way round a wrapping axis.
                    delta -= size[k] * (delta / size[k]).round();
                }
                let x = p.prev[k] + s * delta;
                if wraps[k] { x.rem_euclid(size[k]) } else { x }
            });
            out.push(Pod { id: p.id, at, count: p.count, flying: p.flying, crown: None });
        }
    }

    pub fn len(&self) -> usize {
        self.pods.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pods.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(pods: Vec<Seen>, tick: u64) -> PodTrack {
        PodTrack { pods: Arc::new(pods), tick, move_ticks: 5, dims: [100.0, 80.0], wrap_z: false }
    }

    #[test]
    fn a_pod_slides_from_its_last_step_to_where_it_is_over_one_step() {
        // Motion steps every 5 ticks (0.25 s at 20 Hz); observed at tick 12, the last step at 10.
        let t = track(vec![Seen { id: 3, pos: [14.0, 6.0, 20.0], prev: [10.0, 4.0, 20.0], count: 9, flying: true, crown: None }], 12);
        let mut out = Vec::new();
        for (ticks, want) in [(10.0, [10.0, 4.0]), (12.5, [12.0, 5.0]), (15.0, [14.0, 6.0]), (17.0, [14.0, 6.0])] {
            t.at(ticks / 20.0, &mut out);
            assert!((out[0].at[0] - want[0]).abs() < 1e-4 && (out[0].at[1] - want[1]).abs() < 1e-4, "at tick {ticks}: {:?}", out[0].at);
        }
        assert_eq!((out[0].id, out[0].count, out[0].flying), (3, 9, true));
    }

    #[test]
    fn a_pod_crossing_the_seam_slides_the_short_way() {
        let t = track(vec![Seen { id: 1, pos: [1.0, 2.0, 5.0], prev: [99.0, 2.0, 5.0], count: 4, flying: true, crown: None }], 10);
        let mut out = Vec::new();
        t.at(12.5 / 20.0, &mut out);
        assert!((out[0].at[0] - 0.0).abs() < 1e-4 || (out[0].at[0] - 100.0).abs() < 1e-4, "{:?}", out[0].at);
    }

    /// A config written while the colour was interim (`interim_srgb`) reads as the colour, and
    /// the colour reaches the renderer in linear light: sRGB 0xFF0000 is linear red 1, and
    /// sRGB 0x80 (128/255) is about 0.2158 linear by the sRGB curve.
    #[test]
    fn the_old_colour_key_reads_and_the_colour_goes_linear() {
        let d: RimlingDots = toml::from_str("interim_srgb = 0xFF0080").expect("the old key reads");
        assert_eq!(d.srgb, 0xFF0080);
        let l = d.look();
        assert!(l.on);
        assert!((l.rgb[0] - 1.0).abs() < 1e-6 && l.rgb[1].abs() < 1e-6, "{:?}", l.rgb);
        assert!((l.rgb[2] - 0.2158).abs() < 1e-3, "{:?}", l.rgb);
    }

    #[test]
    fn dot_shape_parses_all_three_and_rejects_unknown_values() {
        let def = RimlingDots::default();
        assert_eq!(def.look().shape, def.shape, "the look carries the default shape");

        for (raw, want) in [("disc", DotShape::Disc), ("square", DotShape::Square), ("cube", DotShape::Cube)] {
            let d: RimlingDots = toml::from_str(&format!("shape = \"{raw}\"")).expect(raw);
            assert_eq!(d.shape, want);
            assert_eq!(d.look().shape, want);
            assert_eq!(d.srgb, def.srgb, "only the shape changes");
            assert_eq!(d.dot_vox, def.dot_vox, "only the shape changes");
            assert_eq!(raw.parse::<DotShape>().expect(raw), want);
        }

        assert!(toml::from_str::<RimlingDots>("shape = \"sphere\"").is_err());
        assert!("sphere".parse::<DotShape>().is_err());
        assert!(toml::from_str::<RimlingDots>("unknown_field = true").is_err());
    }
}
