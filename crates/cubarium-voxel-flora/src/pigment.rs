//! **Nectar pigment** (BELLWING-PIGMENT, Wrysk 2026-12-04/05, `design/art-direction/standing-picks.md`,
//! "The bellwing": "Pigment is
//! a property of each nectar plant", "Amber is the second pigment"): the colour a nectar feeder
//! takes up from the nectar it drinks. A plant species' nectar carries at most one pigment at a
//! strength ([`crate::SpeciesConfig::nectar_pigment`], [`crate::VineConfig::nectar_pigment`]);
//! the animal layer keeps one amount per pigment on each body that takes it up. Cyan, the look of
//! no pigment, is not a pigment.
//!
//! A pigment added later is a new variant here (appended), with its name in [`Pigment::ALL`]: a
//! body's amounts are saved as a map by these names, so older saves load it at 0.

use serde::{Deserialize, Serialize};

/// A colour a plant's nectar can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pigment {
    /// Bloomcrown's nectar.
    Magenta,
    /// Lanternberry's nectar.
    Amber,
}

impl Pigment {
    /// How many pigments there are: the length of a body's per-pigment amounts.
    pub const COUNT: usize = Pigment::ALL.len();

    /// Appended only, so a slot keeps its meaning.
    pub const ALL: [Pigment; 2] = [Pigment::Magenta, Pigment::Amber];

    /// This pigment's slot in a per-pigment array, the index [`Pigment::ALL`] holds it at.
    pub fn index(self) -> usize {
        match self {
            Pigment::Magenta => 0,
            Pigment::Amber => 1,
        }
    }

    /// Its name in a save and a readout column.
    pub fn name(self) -> &'static str {
        match self {
            Pigment::Magenta => "magenta",
            Pigment::Amber => "amber",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Pigment;

    #[test]
    fn every_pigment_sits_at_its_own_index_and_names_are_distinct() {
        for (i, p) in Pigment::ALL.into_iter().enumerate() {
            assert_eq!(p.index(), i);
        }
        let mut names: Vec<_> = Pigment::ALL.iter().map(|p| p.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Pigment::COUNT);
    }
}
