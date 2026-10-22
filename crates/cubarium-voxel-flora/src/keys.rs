//! The plant layer's per-key arrays saved as maps by name (SAVE-FORMAT,
//! [`cubarium_voxel::statecodec::Keyed`]): a species or a death cause added is not a new save
//! layout.

use cubarium_voxel::statecodec::Key;

use crate::{DeathCause, Species};

impl Key for Species {
    const COUNT: usize = Species::COUNT;
    fn key(i: usize) -> &'static str {
        Species::ALL[i].name()
    }
}

impl Key for DeathCause {
    const COUNT: usize = DeathCause::COUNT;
    fn key(i: usize) -> &'static str {
        DeathCause::ALL[i].name()
    }
}

cubarium_voxel::keyed_with! {
    pub by_species = Keyed<crate::Species, Plain>;
    pub by_cause_species = Keyed<crate::DeathCause, Keyed<crate::Species, Plain>>;
    pub by_species_species = Keyed<crate::Species, Keyed<crate::Species, Plain>>;
}
