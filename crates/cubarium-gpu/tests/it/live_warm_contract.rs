//! LIVE-WARM, CPU only: a switch to LIVE asked before LIVE's pipelines are ready (they compile
//! off the frame path) keeps drawing SKIN, with no fade started, and cross-fades once they
//! arrive; the fine pass steps each rig instance's `StyleFade` toward
//! `fine::style_to_show(asked, ready)` every frame, as this does. Look values are explicit
//! (a 0.4 s fade, frames of 1/60 s).

#![forbid(unsafe_code)]

use cubarium_gpu::fine::{FineStyle, LodLook, StyleFade, style_to_show};

const FRAME: f64 = 1.0 / 60.0;

fn live_share(drawn: (FineStyle, Option<(FineStyle, f32)>)) -> f64 {
    let is_live = |s: FineStyle| if s == FineStyle::Live { 1.0 } else { 0.0 };
    match drawn {
        (a, None) => is_live(a),
        (a, Some((b, w))) => is_live(a) * (1.0 - f64::from(w)) + is_live(b) * f64::from(w),
    }
}

#[test]
fn a_switch_before_live_is_ready_keeps_skin_then_fades_once_it_is() {
    let l = LodLook { target_px: 3.0, hysteresis: 0.3, fade_s: 0.4 };
    let (ask_at, ready_at) = (1.0, 1.5);
    let mut s = StyleFade::new(style_to_show(FineStyle::Skin, false));
    let mut share = 0.0;
    let mut first_fading: Option<f64> = None;
    for i in 1..=(3.0 / FRAME) as usize {
        let now = i as f64 * FRAME;
        let want = if now >= ask_at { FineStyle::Live } else { FineStyle::Skin };
        s.update(style_to_show(want, now >= ready_at), false, now, &l);
        let drawn = s.draw(now, &l);
        if now < ready_at {
            assert_eq!(drawn, (FineStyle::Skin, None), "t {now:.3}: LIVE not ready, yet not SKIN alone");
            assert!(!s.fading(now, &l), "t {now:.3}: a fade started before LIVE was ready");
            continue;
        }
        if first_fading.is_none() && drawn.1.is_some() {
            first_fading = Some(now);
        }
        let next = live_share(drawn);
        assert!(next >= share - 1e-9 && next - share <= 2.0 * FRAME / 0.4 + 1e-6, "t {now:.3}: LIVE's share {share:.3} -> {next:.3}");
        share = next;
        if now >= ready_at + 0.4 + 2.0 * FRAME {
            assert_eq!(drawn, (FineStyle::Live, None), "t {now:.3}: not settled on LIVE");
        }
    }
    let started = first_fading.expect("the switch never faded");
    assert!(started - ready_at < 2.0 * FRAME, "the fade started at {started:.3}, not as LIVE became ready at {ready_at}");

    // Asked and taken back before LIVE is ready: nothing to see; and asked but never ready:
    // SKIN for good.
    for (ask, ready_at) in [((0.5, 1.0), 1.5), ((0.5, f64::INFINITY), f64::INFINITY)] {
        let mut s = StyleFade::new(FineStyle::Skin);
        for i in 1..=(2.0 / FRAME) as usize {
            let now = i as f64 * FRAME;
            let want = if now >= ask.0 && now < ask.1 { FineStyle::Live } else { FineStyle::Skin };
            s.update(style_to_show(want, now >= ready_at), false, now, &l);
            assert_eq!(s.draw(now, &l), (FineStyle::Skin, None), "asked {ask:?}, ready {ready_at}: t {now:.3} drew LIVE");
        }
    }
}
