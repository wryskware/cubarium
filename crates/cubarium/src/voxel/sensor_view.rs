//! **The drone's sensor view** (`[sensor]`, SENSOR stage 2): its numbers. In the drone camera,
//! where plants hide an animal, a tight patch round it is drawn in the plan view's cyber look
//! (`render_core::sensor`). The look takes the plan view's `[plan.solid]`; these are its own.
use anyhow::{Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::sensor::{SensorPalette, SensorStyle, SLOTS};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SensorConfig {
    /// How far the patch reaches from the animal's silhouette, as a share of its height on
    /// screen (Wrysk: "fairly tight").
    pub reach: f32,
    /// The least reach, pixels at 1080 lines.
    pub reach_least_px: f32,
    /// The patch's outer band, where it goes over to the normal picture, as a share of the reach.
    pub band: f32,
    /// The plants' outlines in the patch, as a share of the plan look's line (Wrysk: "fade the
    /// plants").
    pub plant_outline: f32,
    /// The animal's fill, times the plan look's solid fill (Wrysk: "shade the animal a bit").
    pub animal_fill: f32,
    /// Seconds a patch takes to ease in when its animal is hidden, and out when it is seen.
    pub ease_seconds: f32,
    /// Which animals (Wrysk 2026-12-15): the animal picked on the drone's screen, at any range.
    /// `nearby` (a dev switch, off; Wrysk: "B could be like a tech tree upgrade") adds the
    /// others within `range_m` metres of the drone, nearest first, `most` in all.
    pub nearby: bool,
    pub range_m: f32,
    pub most: usize,
    /// SENSOR-LOOKS, look question 5 (Wrysk's to choose; today's by default): the patch's
    /// colours, `"cyber"` (the cyber look's own) or `"player"` (every tone in the patch one of
    /// `player_colour`, a monochrome feed).
    pub palette: Palette,
    /// The player's one colour (sRGB, `"#RRGGBB"`): the drone screen's ink. The app does not
    /// pass the player's own colour yet.
    pub player_colour: HexColour,
    /// SENSOR-LOOKS, look question 3 (Wrysk's to choose; off by default: plants only): the
    /// picked animal shows in the patch behind a rise or a boulder too, as behind plants;
    /// never while terrain stands over its head ([`roofed`]: seeing into caves is its own item).
    pub through_ground: bool,
}

/// `[sensor] palette`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Palette {
    #[default]
    Cyber,
    Player,
}

/// An sRGB colour written `"#RRGGBB"` (the `0xRRGGBB` it holds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HexColour(pub u32);

impl HexColour {
    /// The drone screen's ink (`game/ui/drone_screen.gd`'s `ink`).
    pub const DRONE_INK: Self = Self(0x42C5F8);
}

impl Serialize for HexColour {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:06X}", self.0 & 0xFF_FFFF))
    }
}

impl<'de> Deserialize<'de> for HexColour {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let hex = text.strip_prefix('#').unwrap_or(&text);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(serde::de::Error::custom(format!("a colour is \"#RRGGBB\", not {text:?}")));
        }
        u32::from_str_radix(hex, 16).map(Self).map_err(serde::de::Error::custom)
    }
}

/// How far above an animal's feet the terrain over its head is looked for, voxels: above any
/// step its feet stand beside (a Veilhound stands about 5).
pub const ROOF_FROM_VOXELS: i32 = 3;

/// Whether solid terrain stands over the head of an animal whose feet are at `feet` (world
/// voxels): any solid cell in its own column from [`ROOF_FROM_VOXELS`] above its feet to the
/// world's top (`height` levels). `any_solid(lo, hi)` says whether any terrain cell (solid, not
/// water) of the inclusive box `lo..=hi` is solid. Then it is underground or under an overhang,
/// and `through_ground` leaves it out: seeing into caves is its own item. Runs on the CPU once
/// a frame for each chosen animal (the app's pick map; a capture's world).
pub fn roofed(feet: [f32; 3], height: u32, any_solid: impl Fn([i32; 3], [i32; 3]) -> bool) -> bool {
    let (x, z) = (feet[0].floor() as i32, feet[2].floor() as i32);
    let lo = feet[1].floor() as i32 + ROOF_FROM_VOXELS;
    let top = height as i32 - 1;
    lo <= top && any_solid([x, lo.max(0), z], [x, top, z])
}

impl Default for SensorConfig {
    fn default() -> Self {
        let s = SensorStyle::DEFAULT;
        Self {
            reach: s.reach, reach_least_px: s.reach_least_px, band: s.band, plant_outline: s.plant_outline,
            animal_fill: s.animal_fill, ease_seconds: s.ease_s, nearby: false, range_m: RANGE_M, most: SLOTS,
            palette: Palette::Cyber, player_colour: HexColour::DRONE_INK, through_ground: s.through_ground,
        }
    }
}

/// The `nearby` switch's range, metres from the drone.
pub const RANGE_M: f32 = 20.0;

impl SensorConfig {
    pub fn style(&self) -> SensorStyle {
        SensorStyle {
            reach: self.reach, reach_least_px: self.reach_least_px, band: self.band, plant_outline: self.plant_outline,
            animal_fill: self.animal_fill, ease_s: self.ease_seconds,
            palette: match self.palette { Palette::Cyber => SensorPalette::Cyber, Palette::Player => SensorPalette::Player },
            player: cubarium_gpu::palette::srgb_linear(self.player_colour.0),
            through_ground: self.through_ground,
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for (name, v) in [("reach", self.reach), ("reach_least_px", self.reach_least_px), ("band", self.band),
            ("plant_outline", self.plant_outline), ("animal_fill", self.animal_fill), ("ease_seconds", self.ease_seconds),
            ("range_m", self.range_m)] {
            ensure!(v.is_finite() && v >= 0.0, "[sensor] {name} must be finite and non-negative");
        }
        ensure!(self.band <= 1.0, "[sensor] band is a share of the reach, at most 1");
        ensure!((1..=SLOTS).contains(&self.most), "[sensor] most must be 1 to {SLOTS}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both looks Wrysk has not chosen are off by default: the cyber palette, plants only.
    #[test]
    fn the_new_switches_default_to_todays_look() {
        let c = SensorConfig::default();
        assert_eq!((c.palette, c.through_ground), (Palette::Cyber, false));
        assert_eq!(c.player_colour, HexColour(0x42C5F8));
        let s = c.style();
        assert_eq!((s.palette, s.through_ground), (SensorPalette::Cyber, false));
        for (got, want) in s.player.iter().zip(SensorStyle::DEFAULT.player) {
            assert!((got - want).abs() < 1e-5, "{:?}", s.player);
        }
    }

    /// `[sensor]` reads the palette and the colour as written, and refuses a colour that is not
    /// `#RRGGBB`.
    #[test]
    fn the_palette_and_colour_read_from_toml() {
        let c: SensorConfig = toml::from_str("palette = \"player\"\nplayer_colour = \"#ff8000\"\nthrough_ground = true").unwrap();
        assert_eq!((c.palette, c.player_colour, c.through_ground), (Palette::Player, HexColour(0xFF8000), true));
        assert_eq!(c.style().palette, SensorPalette::Player);
        assert_eq!(c.style().player, [1.0, cubarium_gpu::palette::srgb_linear(0x80)[2], 0.0]);
        assert!(toml::from_str::<SensorConfig>("player_colour = \"#ff80\"").is_err());
        assert!(toml::from_str::<SensorConfig>("palette = \"amber\"").is_err());
        let back: SensorConfig = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }

    /// A terrain of column tops 10 (cells 0..=9 solid) and, over x 20..=24, a ledge at y 16.
    fn solid(lo: [i32; 3], hi: [i32; 3]) -> bool {
        (lo[0]..=hi[0]).any(|x| (lo[1]..=hi[1]).any(|y| y < 10 || ((20..=24).contains(&x) && y == 16)))
    }

    /// An animal on open ground is not roofed, though it stands beside a wall or a step; one
    /// under a ledge (or underground) is; the world's top bounds the search.
    #[test]
    fn an_animal_under_terrain_is_roofed_and_one_in_the_open_is_not() {
        assert!(!roofed([5.5, 10.0, 5.5], 64, solid), "open ground");
        assert!(!roofed([19.5, 10.0, 5.5], 64, solid), "beside the ledge, not under it");
        assert!(roofed([22.5, 10.0, 5.5], 64, solid), "under the ledge");
        assert!(roofed([5.5, 4.0, 5.5], 64, solid), "underground");
        assert!(!roofed([22.5, 10.0, 5.5], 16, solid), "the ledge is above the world's top");
        // A step of two cells under its feet's column (standing at its edge) is no roof.
        let step = |lo: [i32; 3], hi: [i32; 3]| (lo[1]..=hi[1]).any(|y| y < 12);
        assert!(!roofed([5.5, 10.0, 5.5], 64, step));
    }
}
