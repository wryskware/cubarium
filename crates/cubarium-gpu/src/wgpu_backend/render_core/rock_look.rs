//! ROCK-LOOK (2026-12-05): how bare rock is drawn. On the first exposed-rock pictures the
//! bared rock's muted blue was hard to tell from the lavender soil (Wrysk: "maybe we can make
//! exposed rock ligher or have some different texture?"). Each [`RockLook`] other than
//! [`RockLook::Today`] changes rock's colour before wetness and light (`rcRockLook` in
//! `shaders/rcore.wgsl`, called from `rcFaceMaterial`, which both the ray and the mesh
//! primaries shade terrain with).
//!
//! ROCK-BLEND (2026-12-05): Wrysk picked "toned down cap will be good, and combine some grain
//! lift as well", so the default is [`RockLook::CapGrain`]: the pale lilac-grey cap, toned
//! down to [`RockAmounts::cap`] of the way, with grain's per-voxel tone and pale flecks; its
//! amounts are `[render.rock]` (`cubarium_voxel::registry::RockLookConfig`). On strata:
//! "its kinda just too uniform and stripey like this and theres already different colored
//! faces based on like wetness and stuff so it might just be confusing only drawn at the full
//! scale voxel level". So [`RockStrata`] are options, off by default, drawn finer than a voxel
//! (one face texel thick, a face being `S x S` texels) on rock's sides only, in beds of uneven
//! thickness whose height wanders across the map, some missing, fading out where a texel
//! shrinks to a pixel. They combine with any look (the cap on tops, strata on sides).
//!
//! "Sky-facing" rock is a rock cell's top face with no solid cell over it (the `openUp` the
//! face's rim and riser rules already read): the bare ground rock of a crest or a ledge, a
//! pool's bed under water too, a cave floor under an overhang's air gap. Cliff sides and
//! undersides are every other rock face. A built cell rides as rock's class and is never
//! touched; nor is bedrock, soil, a plant or an animal.
//!
//! Every pattern is a function of world position at the face texel's centre (a hash of the
//! cell, or a texel's world height), so it is anchored to the world and cannot crawl as the
//! camera moves; the strata's only camera term is their fade with distance, which is smooth.
//!
//! The words ride in the core's scene words header ([`super::fine_sun`]), words 36..50.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// The first header word the look takes (`rcExtra[36]`).
pub const WORD: usize = 36;
/// How many header words it takes (36..50).
pub const WORDS: usize = 14;

/// Bit 0 of word 36: a look is on.
pub const ON: u32 = 1;
/// Bit 1: a per-voxel grain (a tone per cell, with pale flecks) over sky-facing rock.
pub const GRAIN: u32 = 2;
/// Bit 2: the first strata option, bands by world height over every rock face, a voxel's
/// face one tone ([`RockLook::Strata`]).
pub const STRATA: u32 = 4;
/// Bits 8..10: which fine strata ([`RockStrata`]) rock's sides carry; 0 none.
pub const BEDS_SHIFT: u32 = 8;

/// How bare rock is drawn (`[render] rock_look`). [`RockLook::CapGrain`] by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RockLook {
    /// The picture before ROCK-LOOK: rock's palette colour (`ROCK_SRGB`, a muted indigo) on
    /// every face.
    Today,
    /// Sky-facing rock in the same indigo hue, lifted clear of the soil's tone.
    Lift,
    /// The same, lifted further.
    LiftMore,
    /// A weathered pale lilac-grey cap on sky-facing rock; cliff sides as today.
    PaleCap,
    /// Sky-facing rock shifted cool, toward a cyan slate.
    Slate,
    /// Sky-facing rock shifted warm, toward a dusty rose the red star lights.
    Rose,
    /// Lift plus texture: sky-facing rock lifted, each voxel its own tone, a few pale flecks.
    Grain,
    /// Lift plus texture: every rock face banded by height (strata), sky-facing tops lifted.
    Strata,
    /// Wrysk's pick (ROCK-BLEND): the pale cap toned down ([`RockAmounts::cap`]), with each
    /// voxel its own tone ([`RockAmounts::grain`]) and a share of pale flecks
    /// ([`RockAmounts::flecks`]); sky-facing tops only.
    #[default]
    CapGrain,
}

impl RockLook {
    /// Every look, today's first.
    pub const ALL: [RockLook; 9] = [
        RockLook::Today, RockLook::Lift, RockLook::LiftMore, RockLook::PaleCap,
        RockLook::Slate, RockLook::Rose, RockLook::Grain, RockLook::Strata, RockLook::CapGrain,
    ];

    /// Its name in the config (`[render] rock_look`).
    pub fn name(self) -> &'static str {
        match self {
            RockLook::Today => "today",
            RockLook::Lift => "lift",
            RockLook::LiftMore => "lift-more",
            RockLook::PaleCap => "pale-cap",
            RockLook::Slate => "slate",
            RockLook::Rose => "rose",
            RockLook::Grain => "grain",
            RockLook::Strata => "strata",
            RockLook::CapGrain => "cap-grain",
        }
    }

    /// The look of this name.
    pub fn from_name(name: &str) -> Option<RockLook> {
        RockLook::ALL.into_iter().find(|l| l.name() == name)
    }
}

/// ROCK-BLEND: fine strata on rock's sides (`[render] rock_strata`), none by default. Each is
/// one face texel thick, in beds of uneven thickness (some missing, some pinching out along
/// the face) whose height wanders a voxel or two across the map, and fades out with distance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RockStrata {
    /// No strata: rock's sides as the look draws them.
    #[default]
    None,
    /// Thin dark bedding seams: a bed floor about every 2.6 voxels of height, half of them
    /// drawn, each over about half its length.
    Seams,
    /// Fine beds of slightly different tone, about a voxel thick, each bed's tone drifting
    /// along it.
    Bands,
    /// Sparse thin pale veins, the cap's lilac-grey, about one every 3.6 voxels where present.
    Veins,
}

impl RockStrata {
    /// Every option, none first.
    pub const ALL: [RockStrata; 4] = [RockStrata::None, RockStrata::Seams, RockStrata::Bands, RockStrata::Veins];

    /// Its name in the config (`[render] rock_strata`).
    pub fn name(self) -> &'static str {
        match self {
            RockStrata::None => "none",
            RockStrata::Seams => "seams",
            RockStrata::Bands => "bands",
            RockStrata::Veins => "veins",
        }
    }

    /// The option of this name.
    pub fn from_name(name: &str) -> Option<RockStrata> {
        RockStrata::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Its code in word 36's bits 8..10 (0 none; `rcRockBeds` in rcore.wgsl reads it).
    fn code(self) -> u32 {
        match self {
            RockStrata::None => 0,
            RockStrata::Seams => 1,
            RockStrata::Bands => 2,
            RockStrata::Veins => 3,
        }
    }
}

/// ROCK-BLEND: the tunable amounts (`[render.rock]`; the rows and their meaning are
/// `cubarium_voxel::registry::rock_look`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockAmounts {
    /// [`RockLook::CapGrain`]: how far a sky-facing rock top goes from rock's colour to the
    /// pale cap (linear light), 0..1. The old [`RockLook::PaleCap`] is 1.
    pub cap: f32,
    /// [`RockLook::CapGrain`]: each voxel's tone within +-this share of its colour.
    pub grain: f32,
    /// [`RockLook::CapGrain`]: the share of sky-facing rock voxels drawn as a pale fleck.
    pub flecks: f32,
    /// [`RockStrata`]: how strong the strata are, 0..1 (a seam's or vein's mix toward its
    /// colour; the bands' tone swing is 0.4 of it).
    pub strata: f32,
}

impl RockAmounts {
    pub const DEFAULT: Self = Self { cap: 0.4, grain: 0.28, flecks: 0.125, strata: 0.5 };
}

impl Default for RockAmounts {
    fn default() -> Self { Self::DEFAULT }
}

/// How bare rock is drawn: the look on its tops, the strata on its sides, and the amounts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockDraw {
    pub look: RockLook,
    pub strata: RockStrata,
    pub amounts: RockAmounts,
}

impl Default for RockDraw {
    fn default() -> Self { Self::DEFAULT }
}

impl RockDraw {
    /// The default: Wrysk's cap-grain, no strata, the default amounts.
    pub const DEFAULT: Self = Self { look: RockLook::CapGrain, strata: RockStrata::None, amounts: RockAmounts::DEFAULT };
    /// The picture before ROCK-LOOK: no look, no strata.
    pub const TODAY: Self = Self { look: RockLook::Today, strata: RockStrata::None, amounts: RockAmounts::DEFAULT };

    /// This look with no strata and the default amounts.
    pub fn look(look: RockLook) -> Self { Self { look, ..Self::TODAY } }

    /// Header words 36..50: the mode (bits [`ON`], [`GRAIN`], [`STRATA`], the fine strata from
    /// [`BEDS_SHIFT`]); the sky-facing cap's colour (linear), and how far a sky-facing face
    /// goes to it; a second colour (the grain's flecks, the old strata's light bands;
    /// linear); the grain's or the old strata's amplitude; the fleck share; the fine strata's
    /// strength and colour (linear). All zero for today's look without strata.
    pub fn words(self) -> [u32; WORDS] {
        const PALE: u32 = 0x00A4_9CC8;
        const FLECK: u32 = 0x009C_94C8;
        let a = self.amounts;
        // (mode, cap sRGB, cap share, second sRGB, amplitude, fleck share)
        let (mode, cap, share, second, amp, flecks) = match self.look {
            RockLook::Today => (0, 0, 0.0, 0, 0.0, 0.0),
            RockLook::Lift => (ON, 0x004C_3CB0, 1.0, 0, 0.0, 0.0),
            RockLook::LiftMore => (ON, 0x006A_5CD2, 1.0, 0, 0.0, 0.0),
            RockLook::PaleCap => (ON, PALE, 1.0, 0, 0.0, 0.0),
            RockLook::Slate => (ON, 0x004C_80A8, 1.0, 0, 0.0, 0.0),
            RockLook::Rose => (ON, 0x00A8_647A, 1.0, 0, 0.0, 0.0),
            RockLook::Grain => (ON | GRAIN, 0x0054_46B8, 1.0, FLECK, 0.28, 0.125),
            RockLook::Strata => (ON | STRATA, 0x0060_52C4, 0.8, 0x0048_3A9C, 1.0, 0.0),
            RockLook::CapGrain => (ON | GRAIN, PALE, a.cap, FLECK, a.grain, a.flecks),
        };
        let beds = self.strata.code();
        if mode == 0 && beds == 0 {
            return [0; WORDS];
        }
        // A seam darkens toward a deep indigo below rock's own; a vein pales toward the cap.
        let strata_colour = match self.strata {
            RockStrata::Veins => PALE,
            _ => 0x0016_0E3A,
        };
        let c = srgb_linear(cap);
        let s = srgb_linear(second);
        let k = srgb_linear(strata_colour);
        [ON | mode | beds << BEDS_SHIFT, c[0].to_bits(), c[1].to_bits(), c[2].to_bits(), f32::to_bits(share),
         s[0].to_bits(), s[1].to_bits(), s[2].to_bits(), f32::to_bits(amp), f32::to_bits(flecks),
         f32::to_bits(if beds == 0 { 0.0 } else { a.strata }), k[0].to_bits(), k[1].to_bits(), k[2].to_bits()]
    }
}

/// An `0x00RRGGBB` sRGB colour in linear light.
fn srgb_linear(c: u32) -> [f32; 3] {
    let ch = |s: u32| {
        let v = ((c >> s) & 0xFF) as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    [ch(16), ch(8), ch(0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap_of(w: [u32; WORDS]) -> [f32; 3] { [f32::from_bits(w[1]), f32::from_bits(w[2]), f32::from_bits(w[3])] }

    #[test]
    fn cap_grain_is_the_default_and_today_writes_no_words() {
        assert_eq!(RockLook::default(), RockLook::CapGrain);
        assert_eq!(RockStrata::default(), RockStrata::None);
        assert_eq!(RockDraw::default(), RockDraw::DEFAULT);
        assert_eq!(RockDraw::DEFAULT.look, RockLook::default());
        assert_eq!(RockDraw::TODAY.words(), [0; WORDS], "word 36 zero skips the shader's branch");
    }

    #[test]
    fn every_other_look_is_on_and_names_round_trip() {
        for look in RockLook::ALL {
            assert_eq!(RockLook::from_name(look.name()), Some(look));
            let back: RockLook = serde_json::from_str(&format!("\"{}\"", look.name())).unwrap();
            assert_eq!(back, look, "the config spells it as its name");
            if look != RockLook::Today {
                assert_ne!(RockDraw::look(look).words()[0] & ON, 0, "{look:?} is on");
            }
        }
        for strata in RockStrata::ALL {
            assert_eq!(RockStrata::from_name(strata.name()), Some(strata));
            let back: RockStrata = serde_json::from_str(&format!("\"{}\"", strata.name())).unwrap();
            assert_eq!(back, strata);
        }
        assert_eq!(RockLook::from_name("chalk"), None);
        assert_eq!(RockStrata::from_name("stripes"), None);
    }

    /// Every look but today's lifts sky-facing rock above today's rock colour (sRGB
    /// 0x2C2070, `ROCK_SRGB`): the cap's luminance is higher, so it reads off the soil.
    #[test]
    fn every_cap_is_lighter_than_todays_rock() {
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let rock = luma(srgb_linear(0x002C_2070));
        for look in RockLook::ALL.into_iter().skip(1) {
            let cap = cap_of(RockDraw::look(look).words());
            assert!(luma(cap) > 1.5 * rock, "{look:?}: cap {cap:?}");
        }
    }

    /// The amounts reach cap-grain's words and only its words: the cap share, the grain's
    /// amplitude and the fleck share are the settings; another look ignores them.
    #[test]
    fn amounts_reach_cap_grain() {
        let amounts = RockAmounts { cap: 0.3, grain: 0.1, flecks: 0.5, strata: 0.7 };
        let w = RockDraw { look: RockLook::CapGrain, strata: RockStrata::None, amounts }.words();
        assert_eq!((f32::from_bits(w[4]), f32::from_bits(w[8]), f32::from_bits(w[9])), (0.3, 0.1, 0.5));
        assert_eq!(f32::from_bits(w[10]), 0.0, "no strata, no strength");
        let other = RockDraw { look: RockLook::PaleCap, strata: RockStrata::None, amounts };
        assert_eq!(other.words(), RockDraw::look(RockLook::PaleCap).words());
    }

    /// Strata switch the look on even over today's tops (which they leave alone: a cap share
    /// of zero), carry their option in bits 8..10 and the strength in word 46.
    #[test]
    fn strata_ride_with_any_look() {
        for strata in RockStrata::ALL.into_iter().skip(1) {
            for look in [RockLook::Today, RockLook::CapGrain] {
                let w = RockDraw { look, strata, amounts: RockAmounts::DEFAULT }.words();
                assert_ne!(w[0] & ON, 0, "{look:?} + {strata:?} is on");
                assert_eq!(w[0] >> BEDS_SHIFT & 7, strata.code());
                assert_eq!(f32::from_bits(w[10]), RockAmounts::DEFAULT.strata);
                if look == RockLook::Today {
                    assert_eq!(f32::from_bits(w[4]), 0.0, "today's tops keep rock's colour");
                }
            }
        }
    }
}
