//! The animal layer's per-key arrays saved as maps by name (SAVE-FORMAT,
//! [`cubarium_voxel::statecodec::Keyed`]): a founder, a food, a departure cause or a beacon
//! kind added is not a new save layout (schemas 87, 90 and 97 were bumps for that alone).

use cubarium_voxel::statecodec::Key;

use crate::light::{BeaconKind, LightMode};
use crate::scent::ScentChannel;
use crate::{BoutKind, Departure, Food, Founder};

impl Key for Founder {
    const COUNT: usize = Founder::COUNT;
    fn key(i: usize) -> &'static str {
        Founder::ALL[i].name()
    }
}

impl Key for Food {
    const COUNT: usize = Food::COUNT;
    fn key(i: usize) -> &'static str {
        Food::ALL[i].name()
    }
}

impl Key for Departure {
    const COUNT: usize = Departure::COUNT;
    fn key(i: usize) -> &'static str {
        Departure::ALL[i].name()
    }
}

impl Key for BoutKind {
    const COUNT: usize = BoutKind::COUNT;
    fn key(i: usize) -> &'static str {
        BoutKind::ALL[i].name()
    }
}

impl Key for BeaconKind {
    const COUNT: usize = BeaconKind::COUNT;
    fn key(i: usize) -> &'static str {
        BeaconKind::ALL[i].name()
    }
}

impl Key for LightMode {
    const COUNT: usize = LightMode::COUNT;
    fn key(i: usize) -> &'static str {
        LightMode::NAMES[i]
    }
}

impl Key for ScentChannel {
    const COUNT: usize = ScentChannel::COUNT;
    fn key(i: usize) -> &'static str {
        ScentChannel::ALL[i].name()
    }
}

/// What a sensed body is to its observer ([`crate::perception::class`]), as a key.
pub struct TrackClass;

impl Key for TrackClass {
    const COUNT: usize = crate::perception::class::COUNT;
    fn key(i: usize) -> &'static str {
        ["prey", "threat", "kin", "food", "beacon", "unknown"][i]
    }
}

cubarium_voxel::keyed_with! {
    pub(crate) by_founder = Keyed<crate::Founder, Plain>;
    pub(crate) by_founder_food = Keyed<crate::Founder, Keyed<crate::Food, Plain>>;
    pub(crate) by_founder_founder = Keyed<crate::Founder, Keyed<crate::Founder, Plain>>;
    pub(crate) by_founder_beacon = Keyed<crate::Founder, Keyed<crate::light::BeaconKind, Plain>>;
    pub(crate) by_founder_bout = Keyed<crate::Founder, Keyed<crate::BoutKind, Plain>>;
    pub(crate) by_founder_plant = Keyed<crate::Founder, Keyed<cubarium_voxel_flora::Species, Plain>>;
    pub(crate) by_founder_departure = Keyed<crate::Founder, Keyed<crate::Departure, Plain>>;
    pub(crate) by_founder_light = Keyed<crate::Founder, Keyed<crate::light::LightMode, Plain>>;
    pub(crate) by_food = Keyed<crate::Food, Plain>;
    pub(crate) by_plant = Keyed<cubarium_voxel_flora::Species, Plain>;
    pub(crate) by_departure = Keyed<crate::Departure, Plain>;
    pub(crate) by_track_class = Keyed<crate::keys::TrackClass, Plain>;
    pub(crate) by_scent = Keyed<crate::scent::ScentChannel, Plain>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key's names are distinct (two entries under one name would load as one).
    #[test]
    fn every_keys_names_are_distinct() {
        fn distinct<K: Key>() {
            let mut names: Vec<&str> = (0..K::COUNT).map(K::key).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), K::COUNT, "{names:?}");
        }
        distinct::<Founder>();
        distinct::<Food>();
        distinct::<Departure>();
        distinct::<BoutKind>();
        distinct::<BeaconKind>();
        distinct::<LightMode>();
        distinct::<ScentChannel>();
        distinct::<TrackClass>();
        distinct::<cubarium_voxel_flora::Species>();
        distinct::<cubarium_voxel_flora::DeathCause>();
    }
}
