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
//! older log is unknown and published again at its stand's next change.

use crate::{CROWN_LAYERS, MAX_FOLIAGE_LAYERS, Stand, StandLayer};

/// A stand's footprint as last published (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SightRec {
    /// The change log ([`crate::Touched`]) it was published in; 0: never.
    log: u64,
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
        SightRec { log: 0, wood: 0, stock: [0; MAX_FOLIAGE_LAYERS], n: 0, layers: [0; CROWN_LAYERS] };
    const WIDE: u8 = u8::MAX;

    /// The record of `stand`, whose profile layers are `layers`, in log `log`.
    pub(crate) fn of(stand: &Stand, layers: impl Iterator<Item = StandLayer>, log: u64) -> SightRec {
        let mut rec = SightRec {
            log,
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

    /// Whether `stand`'s wood and layer stocks are the ones this was published for, in log
    /// `log`: its footprint cannot have moved.
    pub(crate) fn current(&self, stand: &Stand, log: u64) -> bool {
        self.log == log && self.log != 0 && self.wood == stand.wood.to_bits() && self.stock == stand.layer_stock.map(f64::to_bits)
    }

    /// Whether `next` shows an eye something else than this: always for an unknown record
    /// (another log) or one not held.
    pub(crate) fn moved(&self, next: &SightRec) -> bool {
        self.log != next.log || self.log == 0 || self.n == SightRec::WIDE || next.n == SightRec::WIDE || self.n != next.n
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
}
