//! **BW-LOOP-2, independent pass: the hover-sip teacher's perched takeoff.** Perched under
//! open sky at its band's top ("up" is clamped by the band and goes nowhere), it takes off
//! forward and level; under the band's top it takes off up. Hanging from an underside it
//! drops, wherever it is in the band; under low cover it takes off forward and level.
//!
//! Each case is one decision of a fresh `HoverSip` on a hand-set observation. Channels are
//! found by their manifest names (`Self.altitude`, `Air.perched`, ...), every other input at
//! its quiet value (motor delivery 1). The roost ceiling is set here (0.5 of the band), so
//! "low cover" (`overhead` 0.2) and "open sky" (`overhead` 1) do not lean on its default.

use crate::manifest::Manifest;
use crate::{Controller as _, Founder, HoverSip, Response, TeacherConfig};

fn slot(m: &Manifest, module: &str, channel: &str) -> usize {
    let md = m.modules.iter().find(|x| x.name == module).unwrap_or_else(|| panic!("no {module} module"));
    let i = md.channels.iter().position(|c| *c == channel).unwrap_or_else(|| panic!("no {module}.{channel}"));
    md.offset + i
}

/// The perched teacher's first order as `(forward, lift)`.
fn takeoff(altitude: f64, hanging: bool, overhead: f64) -> (f64, f64) {
    let m = Founder::Bellwing.manifest();
    let mut cfg = TeacherConfig::default();
    cfg.bellwing_roost_ceiling = 0.5;
    let mut o = vec![0.0; m.inputs()];
    o[slot(&m, "Self", "motor_delivery")] = 1.0;
    o[slot(&m, "Self", "altitude")] = altitude;
    o[slot(&m, "Self", "ceiling")] = 1.0;
    o[slot(&m, "Air", "perched")] = 1.0;
    o[slot(&m, "Air", "hanging")] = if hanging { 1.0 } else { 0.0 };
    o[slot(&m, "Air", "overhead")] = overhead;
    match HoverSip::with_config(cfg).drive(&o) {
        Response::Body(a, b) => (a.forward, b.lift),
        r => panic!("the teacher answers body actions: {r:?}"),
    }
}

/// **Open sky: up under the band's top, forward and level at it.** Perched, not hanging,
/// overhead open: at altitude 0 (a crown top on the floor's level), 0.5 and 0.9 it orders
/// lift up; at altitude 1 (the band's top) it orders forward with no lift.
///
/// Catches: the band-top test inverted (up at the top, level below it); a band-top test
/// that always holds, so it never climbs anywhere; a takeoff at the top that still asks up
/// or asks down (the brief says level), or that does not move on.
#[test]
fn perched_under_open_sky_it_climbs_below_the_band_top_and_goes_level_at_it() {
    for alt in [0.0, 0.5, 0.9] {
        let (_, lift) = takeoff(alt, false, 1.0);
        assert!(lift > 0.0, "at altitude {alt} under open sky it takes off up: lift {lift}");
    }
    let (forward, lift) = takeoff(1.0, false, 1.0);
    assert!(forward > 0.0, "at the band's top it moves on: forward {forward}");
    assert_eq!(lift, 0.0, "at the band's top it takes off level");
}

/// **Its other takeoffs are unchanged.** Hanging from an underside it drops (lift down),
/// at the band's top as below it, whether `overhead` reads cover or open; perched on a top
/// under low cover it takes off forward and level, at mid-band as at the top.
///
/// Catches: the band-top branch put ahead of the underside drop (a body hanging at the
/// band's top would go level and stay hung); the low-cover branch lost or reordered behind
/// the band-top one.
#[test]
fn hanging_it_drops_and_under_low_cover_it_goes_level_wherever_it_is_in_the_band() {
    for alt in [0.5, 1.0] {
        for overhead in [0.0, 1.0] {
            let (_, lift) = takeoff(alt, true, overhead);
            assert!(lift < 0.0, "hanging at altitude {alt}, overhead {overhead}: it drops, lift {lift}");
        }
        let (forward, lift) = takeoff(alt, false, 0.2);
        assert!(forward > 0.0 && lift == 0.0, "under low cover at altitude {alt}: forward {forward}, lift {lift}");
    }
}
