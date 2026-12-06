//! ROCK-LOOK-TESTS (independent pass, 2026-12-05): bare rock's settings through the game's
//! config, `[render] rock_look`, `[render] rock_strata` and `[render.rock]` (cap, grain,
//! flecks, strata). Requirement: the settings round-trip through the config, and unknown
//! values are refused. Explicit values only; no default is pinned.

use cubarium::voxel::{RenderConfig, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::rock_look::{RockAmounts, RockDraw, RockLook, RockStrata};

fn text(look: &str, strata: &str, rock: &str) -> String {
    format!("[render]\nrock_look = \"{look}\"\nrock_strata = \"{strata}\"\n[render.rock]\n{rock}")
}

/// Every look with every strata option and explicit amounts, written as a config file reads
/// back as exactly that drawing, and the `[render]` table written out and read again is the
/// same table.
///
/// Catches: a name the config spells differently from the option list, an amount dropped or
/// swapped on its way to the drawing, a field not written back.
#[test]
fn rock_settings_round_trip_through_the_config() {
    let amounts = RockAmounts { cap: 0.3, grain: 0.1, flecks: 0.5, strata: 0.7 };
    let rock = "cap = 0.3\ngrain = 0.1\nflecks = 0.5\nstrata = 0.7\n";
    for look in RockLook::ALL {
        for strata in RockStrata::ALL {
            let at = format!("{} + {}", look.name(), strata.name());
            let cfg: VoxelConfig = toml::from_str(&text(look.name(), strata.name(), rock)).unwrap_or_else(|e| panic!("{at}: {e}"));
            assert_eq!(cfg.render.rock_draw().expect("in range"), RockDraw { look, strata, amounts }, "{at}");
            let written = toml::to_string(&cfg.render).expect("the render table writes");
            let back: RenderConfig = toml::from_str(&written).unwrap_or_else(|e| panic!("{at}: {e}\n{written}"));
            assert_eq!(back, cfg.render, "{at}: written as\n{written}");
        }
    }
}

/// An unknown look, an unknown strata option and an unknown key under `[render.rock]` are
/// refused when the config is read; an amount outside 0..1 is refused when the drawing is
/// made from it.
///
/// Catches: unknown names falling back to a default silently; a stray key ignored; amounts
/// past their range reaching the shader.
#[test]
fn unknown_rock_settings_are_refused() {
    let rock = "cap = 0.3\n";
    for (what, file) in [
        ("an unknown look", text("chalk", "none", rock)),
        ("an unknown strata option", text("today", "stripes", rock)),
        ("an unknown amount", text("today", "none", "gloss = 0.5\n")),
    ] {
        assert!(toml::from_str::<VoxelConfig>(&file).is_err(), "{what} was accepted:\n{file}");
    }
    for bad in ["cap = 1.5\n", "grain = -0.1\n", "flecks = 2.0\n", "strata = 1.01\n"] {
        let cfg: VoxelConfig = toml::from_str(&text("cap-grain", "seams", bad)).expect("an amount parses");
        assert!(cfg.render.rock_draw().is_err(), "`{}` out of 0..1 was accepted", bad.trim());
    }
}
