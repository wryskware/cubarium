//! **What an eye sees of a stand, pushed when it changes** (SIGHT-PUSH, Wrysk 2026-12-02: "i
//! still think updates should be driven from plant and litter systems, and not from an
//! independent 'update the vis map' system").
//!
//! The animals' sight grid lays each stand as one disc per profile layer: the layer's rows
//! (`StandLayer::cells`), the integer disc of its radius (`⌊radius_v²⌋`), and its class (a
//! trunk; foliage while the layer holds stock above its grazing floor; else a stripped
//! crown). That is the stand's **footprint**, a function of its wood and layer stocks alone.
//! The crown cache keeps each stand's footprint as last published ([`SightRec`], beside its
//! crown in the reach index), and whoever moves a stand's wood or layer stocks — the plant
//! step's crown publish for the stands it re-read, a consumer's bite for its stand — compares
//! the new footprint with it and lists the stand on the change log's sight list
//! ([`crate::Touched`]) only when it differs. A record is tied to the log it was published
//! in: after the log begins afresh every reader reads the layer whole, and a record from an
//! older log is unknown and published again at its stand's next change. It is tied to its
//! stand too ([`crate::Stand::id`]): the record sits in the crown cache's slot of a face and
//! layer, and another plant in that slot (one promoted from beneath when the top one died,
//! two that swapped places) is a stand whose footprint has moved, whatever its stocks.

use crate::{CROWN_LAYERS, MAX_FOLIAGE_LAYERS, Stand, StandLayer};

/// A stand's footprint as last published (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SightRec {
    /// The change log ([`crate::Touched`]) it was published in; 0: never.
    log: u64,
    /// The stand it was published for ([`crate::Stand::id`]).
    id: u64,
    wood: u64,
    stock: [u64; MAX_FOLIAGE_LAYERS],
    /// Layers in `layers`; [`SightRec::WIDE`] for a footprint not held (more layers than
    /// [`CROWN_LAYERS`], or one that does not pack), which is published at every change.
    n: u8,
    layers: [u64; CROWN_LAYERS],
}

impl Default for SightRec {
    fn default() -> SightRec {
        SightRec::UNKNOWN
    }
}

impl SightRec {
    /// No record: published at the stand's next change.
    pub(crate) const UNKNOWN: SightRec =
        SightRec { log: 0, id: 0, wood: 0, stock: [0; MAX_FOLIAGE_LAYERS], n: 0, layers: [0; CROWN_LAYERS] };
    const WIDE: u8 = u8::MAX;

    /// The record of `stand`, whose profile layers are `layers`, in log `log`.
    pub(crate) fn of(stand: &Stand, layers: impl Iterator<Item = StandLayer>, log: u64) -> SightRec {
        let mut rec = SightRec {
            log,
            id: stand.id,
            wood: stand.wood.to_bits(),
            stock: stand.layer_stock.map(f64::to_bits),
            n: 0,
            layers: [0; CROWN_LAYERS],
        };
        for layer in layers {
            match (rec.layers.get_mut(rec.n as usize), pack(stand, &layer)) {
                (Some(slot), Some(p)) if rec.n != SightRec::WIDE => {
                    *slot = p;
                    rec.n += 1;
                }
                _ => rec.n = SightRec::WIDE,
            }
        }
        rec
    }

    /// Whether this was published for `stand` itself, with the wood and layer stocks it holds,
    /// in log `log`: its footprint cannot have moved.
    pub(crate) fn current(&self, stand: &Stand, log: u64) -> bool {
        self.log == log
            && self.log != 0
            && self.id == stand.id
            && self.wood == stand.wood.to_bits()
            && self.stock == stand.layer_stock.map(f64::to_bits)
    }

    /// Whether `next` shows an eye something else than this: always for an unknown record
    /// (another log), one not held, or another stand's (a reader holds what it laid for the
    /// stand it read, under that stand's species and place).
    pub(crate) fn moved(&self, next: &SightRec) -> bool {
        self.log != next.log || self.log == 0 || self.id != next.id
            || self.n == SightRec::WIDE || next.n == SightRec::WIDE || self.n != next.n
            || self.layers[..self.n as usize] != next.layers[..next.n as usize]
    }
}

/// One layer's disc as one word: its rows over the stand's support, `⌊radius_v²⌋` and its
/// class (0 a stripped crown, 1 foliage, 2 a trunk, the grid's classes). `None` past the
/// word's ranges.
fn pack(stand: &Stand, layer: &StandLayer) -> Option<u64> {
    let y = i64::from(stand.site.y);
    let lo = i16::try_from(layer.cells.0 - y).ok()?;
    let hi = i16::try_from(layer.cells.1 - y).ok()?;
    let r2 = (layer.radius_v * layer.radius_v).floor();
    if !(r2 >= 0.0 && r2 < f64::from(1u32 << 24)) {
        return None;
    }
    let class: u64 = if !layer.kind.bears_foliage() {
        2
    } else if layer.edible() > 0.0 {
        1
    } else {
        0
    };
    Some(u64::from(lo as u16) | (u64::from(hi as u16) << 16) | ((r2 as u64) << 32) | (class << 56))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Flora, FloraConfig, Site, Species};

    fn stand(flora: &Flora) -> Stand {
        flora.founder_stand(Site { x: 3, y: 2, z: 3 }, Species::Vaulttree, 1.0, crate::FaceLayer::Plant)
    }

    /// A record is current only for the stocks and the log it was made in; a record of
    /// another log, or never made, has moved whatever the footprint.
    #[test]
    fn a_record_is_current_only_for_its_stocks_and_its_log() {
        let flora = Flora::new(FloraConfig::default());
        let s = stand(&flora);
        let layers = || crate::layer_iter(&flora.config, &s, flora.config.voxel_m);
        let a = SightRec::of(&s, layers(), 7);
        assert!(a.current(&s, 7));
        assert!(!a.current(&s, 8), "another log");
        assert!(!a.moved(&SightRec::of(&s, layers(), 7)), "the same footprint in the same log");
        assert!(a.moved(&SightRec::of(&s, layers(), 8)), "a record of another log is unknown");
        assert!(SightRec::UNKNOWN.moved(&a));
        let mut t = s;
        t.layer_stock[0] += 1e-9;
        assert!(!a.current(&t, 7), "a stock moved by a bit");
    }

    /// Stripping a layer to its floor changes its class, so the footprint moved; a bite that
    /// leaves food above the floor moves no cell.
    #[test]
    fn stripping_a_layer_moves_the_footprint_and_a_small_bite_does_not() {
        let flora = Flora::new(FloraConfig::default());
        let s = stand(&flora);
        let layers = |s: &Stand| crate::layer_iter(&flora.config, s, flora.config.voxel_m).collect::<Vec<_>>();
        let full = SightRec::of(&s, layers(&s).into_iter(), 1);
        let first = layers(&s).into_iter().find(|l| l.kind.bears_foliage()).expect("a foliage layer");
        let fi = first.foliage_index.unwrap();
        let mut bitten = s;
        bitten.layer_stock[fi] = first.floor + 0.5 * (first.stock - first.floor);
        assert!(!full.moved(&SightRec::of(&bitten, layers(&bitten).into_iter(), 1)));
        let mut bare = s;
        bare.layer_stock[fi] = first.floor;
        assert!(full.moved(&SightRec::of(&bare, layers(&bare).into_iter(), 1)));
    }

    fn ground(litter: f64, dead_wood: f64, carrion: f64) -> crate::Ground {
        let mut g = crate::Ground::new(Site { x: 0, y: 4, z: 0 }, 0.0);
        (g.litter, g.dead_wood, g.carrion) = (litter, dead_wood, carrion);
        g
    }

    /// The pile height against the litter report's hand-worked figures
    /// (`/build/scratch/SIM-3X/litter/report.md` §3) on a 0.125 m face: 1.25 units of
    /// springturf litter are 1.25 × 2.1 g = 2.625 g, over 29.6 kg/m³ that is 88.7 cm³, 5.7 mm
    /// over 0.015625 m², no whole voxel; a 100 kg carcass at 1045 kg/m³ is 0.0957 m³, 6.12 m on
    /// one face, 48 whole voxels; one unit of dead wood, 0.42 kg over 400 kg/m³, is 6.7 cm.
    #[test]
    fn the_pile_height_matches_the_hand_worked_figures() {
        let c = FloraConfig::default();
        let v = 0.125;
        let h = c.pile_height_m(&ground(1.25, 0.0, 0.0), v);
        assert!((h - 0.002625 / 29.6 / 0.015625).abs() < 1e-12 && (h - 0.0057).abs() < 1e-4, "litter: {h}");
        assert_eq!(c.pile_cells(&ground(1.25, 0.0, 0.0), v), 0);
        let units = 100.0 / c.carrion_kg_per_unit;
        let h = c.pile_height_m(&ground(0.0, 0.0, units), v);
        assert!((h - 100.0 / 1045.0 / 0.015625).abs() < 1e-9 && (h - 6.12).abs() < 0.01, "carcass: {h}");
        assert_eq!(c.pile_cells(&ground(0.0, 0.0, units), v), 48, "6.12 m is 48 whole voxels of 0.125 m");
        let h = c.pile_height_m(&ground(0.0, 1.0, 0.0), v);
        assert!((h - 0.42 / 400.0 / 0.015625).abs() < 1e-12, "dead wood: {h}");
    }

    /// A pile just under one voxel blocks nothing; one just at a voxel blocks one; the kinds add
    /// by volume (half a voxel of litter and half of dead wood make one).
    #[test]
    fn a_face_just_under_a_voxel_fills_none_and_just_at_one_fills_one() {
        let c = FloraConfig::default();
        let v = 0.125;
        let litter = v * v * v * c.litter_bulk_density_kg_m3 / c.litter_kg_per_unit;
        let wood = v * v * v * c.dead_wood_bulk_density_kg_m3 / c.dead_wood_kg_per_unit;
        assert_eq!(c.pile_cells(&ground(litter * (1.0 - 1e-6), 0.0, 0.0), v), 0, "just under");
        assert_eq!(c.pile_cells(&ground(litter, 0.0, 0.0), v), 1, "just at");
        assert_eq!(c.pile_cells(&ground(litter * 1.999_999, 0.0, 0.0), v), 1);
        assert_eq!(c.pile_cells(&ground(2.0 * litter, 0.0, 0.0), v), 2);
        assert_eq!(c.pile_cells(&ground(0.5 * litter, 0.5 * wood, 0.0), v), 1, "the kinds add by volume");
        assert_eq!(c.pile_cells(&ground(0.0, 0.0, 0.0), v), 0);
        assert_eq!(c.pile_cells(&ground(-1.0, 0.0, 0.0), v), 0, "a negative residue is no pile");
    }
}
