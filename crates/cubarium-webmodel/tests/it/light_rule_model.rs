//! The web model's plant light follows the sim's light rule (Wrysk 2026-12-14,
//! `FloraConfig::porous_crowns`): with the switch off a foliage layer shades with its whole
//! leaf area, `k_ext · LAI`; on, with its porous `StandLayer::optical_depth`,
//! `k_ext · (1 − porosity) · LAI`. Expectations from those two formulas, on the sim's own layers.

use cubarium_voxel_flora::study::{Start, start_stand};
use cubarium_voxel_flora::{FloraConfig, Species, layers_of};
use cubarium_webmodel::flora::model::{crown_of, plant_depth};

#[test]
fn a_layer_shades_with_its_whole_leaf_unless_crowns_are_porous() {
    let whole = FloraConfig::for_voxel_size(0.125);
    assert!(!whole.porous_crowns, "fixture: the rule's default is the whole leaf");
    let porous = FloraConfig { porous_crowns: true, ..whole.clone() };
    let mut seen = 0;
    for sp in [Species::Bloomcrown, Species::Umbrellafrond, Species::Lanternberry] {
        let mut s = start_stand(&whole, sp, Start::Adult);
        s.bin_layers(&whole);
        for l in layers_of(&whole, &s, whole.voxel_m).iter().filter(|l| l.kind.bears_foliage() && l.stock > 0.0) {
            assert!(l.porosity > 0.0 && l.porosity < 1.0, "fixture: {sp:?} has a porous crown");
            // On: the layer's own depth, bit for bit.
            assert_eq!(plant_depth(&porous, sp, l).to_bits(), l.optical_depth.to_bits(), "{sp:?} porous");
            // Off: the porosity taken back out.
            let w = plant_depth(&whole, sp, l);
            let want = l.optical_depth / (1.0 - l.porosity);
            assert!((w - want).abs() <= 1e-12 * want, "{sp:?}: whole {w} against {want}");
            seen += 1;
        }
        // A crown passes less light under the rule than with its gaps.
        let (_, t_whole) = crown_of(&whole, sp, s.wood, s.foliage);
        let (_, t_porous) = crown_of(&porous, sp, s.wood, s.foliage);
        assert!(t_whole < t_porous && t_whole > 0.0, "{sp:?}: transmission {t_whole} under the rule, {t_porous} porous");
    }
    assert!(seen >= 3, "fixture: foliage layers to check");
}
