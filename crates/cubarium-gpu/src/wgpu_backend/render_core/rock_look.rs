//! ROCK-LOOK (2026-12-05): options for how bare rock is drawn, for Wrysk to pick from. On the
//! first exposed-rock pictures the bared rock's muted blue was hard to tell from the lavender
//! soil (Wrysk: "maybe we can make exposed rock ligher or have some different texture?"). Each
//! [`RockLook`] other than [`RockLook::Today`] changes rock's colour before wetness and light
//! (`rcRockLook` in `shaders/rcore.wgsl`, called from `rcFaceMaterial`, which both the ray and
//! the mesh primaries shade terrain with). The default is today's picture: word 36 is zero and
//! the shader's branch is skipped.
//!
//! "Sky-facing" rock is a rock cell's top face with no solid cell over it (the `openUp` the
//! face's rim and riser rules already read): the bare ground rock of a crest or a ledge, a
//! pool's bed under water too, a cave floor under an overhang's air gap. Cliff sides and
//! undersides are every other rock face. A built cell rides as rock's class and is never
//! touched; nor is bedrock, soil, a plant or an animal.
//!
//! Every pattern is constant over a voxel's face (a hash of the cell, or its height), so it is
//! anchored to the world and cannot crawl or shimmer below a voxel as the camera moves.
//!
//! The words ride in the core's scene words header ([`super::fine_sun`]), words 36..45.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// The first header word the look takes (`rcExtra[36]`).
pub const WORD: usize = 36;
/// How many header words it takes (36..45).
pub const WORDS: usize = 9;

/// Bit 0 of word 36: a look is on.
pub const ON: u32 = 1;
/// Bit 1: a per-voxel grain (a tone per cell, with pale flecks) over sky-facing rock.
pub const GRAIN: u32 = 2;
/// Bit 2: strata, bands by world height over every rock face.
pub const STRATA: u32 = 4;

/// How bare rock is drawn (`[render] rock_look`). Today's look by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RockLook {
    /// Today: rock's palette colour (`ROCK_SRGB`, a muted indigo) on every face.
    #[default]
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
}

impl RockLook {
    /// Every look, today's first.
    pub const ALL: [RockLook; 8] = [
        RockLook::Today, RockLook::Lift, RockLook::LiftMore, RockLook::PaleCap,
        RockLook::Slate, RockLook::Rose, RockLook::Grain, RockLook::Strata,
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
        }
    }

    /// The look of this name.
    pub fn from_name(name: &str) -> Option<RockLook> {
        RockLook::ALL.into_iter().find(|l| l.name() == name)
    }

    /// Header words 36..45: the mode (bits [`ON`], [`GRAIN`], [`STRATA`]); the sky-facing
    /// cap's colour (linear), and how far a sky-facing face goes to it; a second colour (the
    /// grain's flecks, the strata's light bands; linear); the texture's amplitude. All zero
    /// for [`RockLook::Today`].
    pub fn words(self) -> [u32; WORDS] {
        // (mode, cap sRGB, cap share, second sRGB, amplitude)
        let (mode, cap, share, second, amp) = match self {
            RockLook::Today => return [0; WORDS],
            RockLook::Lift => (ON, 0x004C_3CB0, 1.0, 0, 0.0),
            RockLook::LiftMore => (ON, 0x006A_5CD2, 1.0, 0, 0.0),
            RockLook::PaleCap => (ON, 0x00A4_9CC8, 1.0, 0, 0.0),
            RockLook::Slate => (ON, 0x004C_80A8, 1.0, 0, 0.0),
            RockLook::Rose => (ON, 0x00A8_647A, 1.0, 0, 0.0),
            RockLook::Grain => (ON | GRAIN, 0x0054_46B8, 1.0, 0x009C_94C8, 0.28),
            RockLook::Strata => (ON | STRATA, 0x0060_52C4, 0.8, 0x0048_3A9C, 1.0),
        };
        let c = srgb_linear(cap);
        let s = srgb_linear(second);
        [mode, c[0].to_bits(), c[1].to_bits(), c[2].to_bits(), f32::to_bits(share),
         s[0].to_bits(), s[1].to_bits(), s[2].to_bits(), f32::to_bits(amp)]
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

    #[test]
    fn today_is_the_default_and_writes_no_words() {
        assert_eq!(RockLook::default(), RockLook::Today);
        assert_eq!(RockLook::Today.words(), [0; WORDS], "word 36 zero skips the shader's branch");
    }

    #[test]
    fn every_other_look_is_on_and_names_round_trip() {
        for look in RockLook::ALL {
            assert_eq!(RockLook::from_name(look.name()), Some(look));
            let back: RockLook = serde_json::from_str(&format!("\"{}\"", look.name())).unwrap();
            assert_eq!(back, look, "the config spells it as its name");
            if look != RockLook::Today {
                assert_ne!(look.words()[0] & ON, 0, "{look:?} is on");
            }
        }
        assert_eq!(RockLook::from_name("chalk"), None);
    }

    /// Every look but today's lifts sky-facing rock above today's rock colour (sRGB
    /// 0x2C2070, `ROCK_SRGB`): the cap's luminance is higher, so it reads off the soil.
    #[test]
    fn every_cap_is_lighter_than_todays_rock() {
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let rock = luma(srgb_linear(0x002C_2070));
        for look in RockLook::ALL.into_iter().skip(1) {
            let w = look.words();
            let cap = [f32::from_bits(w[1]), f32::from_bits(w[2]), f32::from_bits(w[3])];
            assert!(luma(cap) > 1.5 * rock, "{look:?}: cap {cap:?}");
        }
    }
}
