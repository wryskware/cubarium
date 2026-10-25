//! LIVE-TESTS (independent pass on LIVE-APP), CPU only: the style switch's fade
//! (`fine::StyleFade`) and LIVE's reference voxeliser (`fine_live`).
//!
//! Requirements guarded (Wrysk 2026-10-24/25, the LIVE-APP brief):
//! - switching SKIN <-> LIVE in view never pops: the picture's share of each style moves
//!   smoothly, over a bounded time, and ends on the style last asked for alone (never both
//!   drawn forever, never stuck);
//! - out of view an animal takes the new style at once;
//! - LIVE's posed voxels follow the bones.
//!
//! Every look value is explicit (fade times 0.4 s and 0.25 s, frames of 1/60 s); nothing here
//! reads the shipped defaults.

#![forbid(unsafe_code)]

use cubarium_gpu::fine::{FineStyle, LodLook, StyleFade};
use cubarium_gpu::fine_live::{Place, voxelise_pose};
use cubarium_gpu::frig::{Rows, bending_cylinder};

const FRAME: f64 = 1.0 / 60.0;

fn look(fade_s: f32) -> LodLook {
    LodLook { target_px: 3.0, hysteresis: 0.3, fade_s }
}

/// LIVE's share of what one instance shows: layer A at `1 - w`, layer B at `w` (the figure
/// layers' mix for one figure in both, `rcore_figure.wgsl`'s composite).
fn live_share(drawn: (FineStyle, Option<(FineStyle, f32)>)) -> f64 {
    let is_live = |s: FineStyle| if s == FineStyle::Live { 1.0 } else { 0.0 };
    match drawn {
        (a, None) => is_live(a),
        (a, Some((b, w))) => {
            let w = f64::from(w);
            is_live(a) * (1.0 - w) + is_live(b) * w
        }
    }
}

/// A tiny deterministic generator (xorshift64*), so a failing case replays from its seed.
struct Gen(u64);
impl Gen {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// **Property: an instance in view never jumps between styles and always settles.**
///
/// Bounded random runs (8 seeds x 2 fade times, 9 s of 1/60 s frames each): the viewer flips
/// the asked style at random frames (sometimes twice within one fade) and level fades come and
/// go (each lasting one fade time, as a level change does). Every frame:
/// - at most two styles draw and B's weight is finite and in [0, 1];
/// - LIVE's share of the picture moves by no more than `2 dt / fade_s` (an eased fade over
///   `fade_s`: smoothstep's steepest slope is 1.5 times linear; a pop moves it by 1, twelve
///   times this bound at 0.4 s);
/// - and once the asking stops (the last 3 s, no level fade), within two fades plus one level
///   fade it draws the last style asked for alone: a fade still running finishes, a fade back
///   starts and finishes, and then nothing fades.
#[test]
fn in_view_a_style_switch_never_jumps_and_settles_on_the_last_style_asked() {
    for fade_s in [0.4f32, 0.25] {
        let l = look(fade_s);
        let bound = 2.0 * FRAME / f64::from(fade_s) + 1e-6;
        for seed in 1..=8u64 {
            let mut g = Gen(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut want = if g.next() < 0.5 { FineStyle::Skin } else { FineStyle::Live };
            let mut s = StyleFade::new(want);
            let mut share = live_share(s.draw(0.0, &l));
            let mut level_until = f64::NEG_INFINITY;
            let frames = (9.0 / FRAME) as usize;
            let quiet_from = frames - (3.0 / FRAME) as usize;
            let mut last_ask = 0.0f64;
            for i in 1..=frames {
                let now = i as f64 * FRAME;
                if i < quiet_from {
                    if g.next() < 0.03 {
                        want = if want == FineStyle::Skin { FineStyle::Live } else { FineStyle::Skin };
                        last_ask = now;
                    }
                    if now >= level_until && g.next() < 0.01 {
                        level_until = now + f64::from(fade_s);
                    }
                }
                let level_fading = now < level_until;
                s.update(want, level_fading, now, &l);
                let drawn = s.draw(now, &l);
                if let (a, Some((b, w))) = drawn {
                    assert!(w.is_finite() && (0.0..=1.0).contains(&w), "seed {seed} fade {fade_s} t {now:.3}: weight {w}");
                    assert_ne!(a, b, "seed {seed} fade {fade_s} t {now:.3}: a fade between one style and itself");
                }
                let next = live_share(drawn);
                assert!(
                    (next - share).abs() <= bound,
                    "seed {seed} fade {fade_s} t {now:.3}: LIVE's share jumped {share:.3} -> {next:.3} (bound {bound:.3}); drawn {drawn:?}"
                );
                share = next;
                let settled_by = last_ask.max(level_until) + 2.0 * f64::from(fade_s) + 2.0 * FRAME;
                if i >= quiet_from && now >= settled_by {
                    assert_eq!(drawn, (want, None), "seed {seed} fade {fade_s} t {now:.3}: not settled on {want:?} (asked at {last_ask:.3})");
                    assert!(!s.fading(now, &l), "seed {seed} fade {fade_s} t {now:.3}: still fading after settling");
                }
            }
            assert_eq!(s.draw(frames as f64 * FRAME, &l), (want, None), "seed {seed} fade {fade_s}: the run ends mid-switch");
        }
    }
}

/// **Out of view, a switch lands at once** (the pass snaps an instance nobody sees): snapped
/// mid-fade it draws the new style alone, and asking that style again in view starts no fade.
/// First sight draws one style, no fade.
#[test]
fn out_of_view_a_switch_lands_at_once_even_mid_fade() {
    let l = look(0.4);
    for (from, to) in [(FineStyle::Skin, FineStyle::Live), (FineStyle::Live, FineStyle::Skin)] {
        assert_eq!(StyleFade::new(from).draw(3.0, &l), (from, None), "first sight fades in");
        let mut s = StyleFade::new(from);
        s.update(to, false, 1.0, &l);
        assert!(s.draw(1.2, &l).1.is_some(), "{from:?} -> {to:?}: an in-view switch should be fading at 0.2 s of 0.4 s");
        s.snap(to);
        assert_eq!(s.draw(1.2, &l), (to, None), "{from:?} -> {to:?}: snapped mid-fade, still fading");
        s.update(to, false, 1.25, &l);
        assert_eq!(s.draw(1.25, &l), (to, None), "{from:?} -> {to:?}: a snapped instance fades again in view");
        assert!(!s.fading(1.25, &l));
    }
}

/// **LIVE's voxels follow a moving body**: posing both bones by the same translation of
/// whole level voxels moves the voxelised body by exactly that many voxels along the place's
/// axes, and changes nothing else. The rig is the synthetic two-bone cylinder with no blend
/// (each vertex on one bone at weight 1), so the skinning is exact; level voxels are a quarter
/// world voxel; the place heads 0 (model x -> world +z, model z -> world -x). Catches rows
/// read in the wrong unit, a translation applied in the world frame instead of the model's,
/// and a lattice bound taken from the rest pose (moved voxels clipped away).
#[test]
fn live_voxels_move_with_their_bones_by_exactly_the_bones_move() {
    const UNIT_M: f32 = 0.125;
    const SIZE: f32 = 0.25;
    let rig = bending_cylinder(0.06, 0.25, 0.0, std::f32::consts::FRAC_PI_2, 24, 0.02);
    assert_eq!(rig.bones.len(), 2);
    let boxes = rig.bone_boxes();
    let place = Place::upright([10.0, 5.0, 6.0], 0.0);
    let set_of = |rows: &[Rows]| -> std::collections::BTreeSet<[i32; 3]> {
        let (lat, set) = voxelise_pose(&rig, &boxes, 0, rows, UNIT_M, &place, SIZE).expect("a lattice");
        let (dx, dy) = (lat.dims[0] as usize, lat.dims[1] as usize);
        set.iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .map(|(i, _)| [lat.min[0] + (i % dx) as i32, lat.min[1] + ((i / dx) % dy) as i32, lat.min[2] + (i / (dx * dy)) as i32])
            .collect()
    };
    let identity: Rows = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let rest = set_of(&[identity, identity]);
    assert!(rest.len() > 200, "the rest body voxelised to only {} voxels", rest.len());
    // (model-frame move in level voxels, expected world shift in level voxels).
    for (k, shift) in [([3i32, 0, 0], [0, 0, 3]), ([0, 0, -5], [5, 0, 0]), ([2, 0, 4], [-4, 0, 2])] {
        let t = k.map(|v| v as f32 * SIZE);
        let moved: Rows = [[1.0, 0.0, 0.0, t[0]], [0.0, 1.0, 0.0, t[1]], [0.0, 0.0, 1.0, t[2]]];
        let got = set_of(&[moved, moved]);
        let want: std::collections::BTreeSet<[i32; 3]> = rest.iter().map(|p| [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]]).collect();
        let missing = want.difference(&got).count();
        let extra = got.difference(&want).count();
        assert!(missing == 0 && extra == 0, "moved {k:?} level voxels: {missing} voxels missing and {extra} extra of {} (want world shift {shift:?})", want.len());
    }
}
