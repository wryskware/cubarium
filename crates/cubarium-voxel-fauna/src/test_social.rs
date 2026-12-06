//! **Test support for bonded groups** (BONDS stage 1): what the crate's tests used the stored
//! pack for — a group's members and den, a dependent young, two bodies as packmates — done
//! through the bodies' own bonds, odour, pedigree and den. Tests only.

use cubarium_voxel_flora::Site;

use crate::bonds::{BondKind, Rules};
use crate::{Fauna, Founder};

/// The grown bodies of pack lineages (not dependants), in id order.
pub(crate) fn grown_hounds(fauna: &Fauna) -> Vec<u64> {
    fauna.animals().iter().filter(|a| crate::pack::grown_hound(fauna.config(), a)).map(|a| a.id).collect()
}

/// The group's carrier as the tests read it: the founded pair's first (the lowest id of the
/// grown hounds holding a mate), else the lowest grown hound.
pub(crate) fn carrier(fauna: &Fauna) -> Option<u64> {
    let grown = grown_hounds(fauna);
    grown.iter().copied().find(|&id| crate::bonded::living_mate(fauna, id).is_some()).or_else(|| grown.first().copied())
}

/// Body `id`'s den set to `den` (or none), slept at now.
pub(crate) fn set_den(fauna: &mut Fauna, id: u64, den: Option<Site>) {
    let now = fauna.tick();
    fauna.lane(|cx| cx.side.place_memory.entry(id).or_default().set_den(den, now));
}

/// Bodies `a` and `b` made one pack by odour (BONDS-ODOUR): `b` takes `a`'s odour, or `a`
/// takes `b`'s when only `b` has one, or both take the one key of `a`'s own label when neither
/// has one.
pub(crate) fn share_odour(fauna: &mut Fauna, a: u64, b: u64) {
    fauna.lane(|cx| {
        let (oa, ob) = (cx.side.odour.get(&a).copied(), cx.side.odour.get(&b).copied());
        let smell = oa.or(ob).unwrap_or_else(|| crate::odour::Odour::of_key(crate::FOUNDING_GROUP_TAG | a));
        cx.side.odour.insert(a, smell);
        cx.side.odour.insert(b, smell);
    });
}

/// Body `id`'s odour set to the one key `key` (a pack of its own, or a fixture's other pack).
pub(crate) fn set_odour(fauna: &mut Fauna, id: u64, key: u64) {
    fauna.lane(|cx| {
        cx.side.odour.insert(id, crate::odour::Odour::of_key(key));
    });
}

/// Bodies `a` and `b` tied both ways at full strength as `kind` from `a`'s side (`Companion`
/// both ways, or `Mate` both ways, or `Young` for `a` and `Parent` for `b`), met now. Any
/// kind but a rival's also makes them one pack ([`share_odour`]), as a full tie did before
/// packs were read by odour.
pub(crate) fn tie(fauna: &mut Fauna, a: u64, b: u64, kind: BondKind) {
    let now = fauna.tick();
    let f = fauna.animals().iter().find(|x| x.id == a).and_then(|x| x.founder).unwrap_or(Founder::Chorister);
    let Some(r) = Rules::of(fauna.config(), f) else { return };
    let back = match kind {
        BondKind::Young => BondKind::Parent,
        BondKind::Parent => BondKind::Young,
        k => k,
    };
    let care = fauna.animals().iter().find(|x| x.id == if kind == BondKind::Young { b } else { a }).map_or(0, |y| crate::social::care_until(fauna.config(), y, now));
    fauna.lane(|cx| {
        cx.side.bonds.entry(a).or_default().note(b, kind, 1.0, now, &r, if kind.is_care() { care } else { 0 });
        cx.side.bonds.entry(b).or_default().note(a, back, 1.0, now, &r, if kind.is_care() { care } else { 0 });
    });
    if !matches!(kind, BondKind::Rival { .. }) {
        share_odour(fauna, a, b);
    }
}

/// **Body `young` made `carrier`'s dependent young** (it was a pack's pup): its recorded mother
/// is the carrier (so it is dependent while under `independence_age_s`), its den the
/// carrier's, its pedigree the carrier's young, and the two hold care ties at full strength.
pub(crate) fn make_dependent(fauna: &mut Fauna, young: u64, carrier: u64) {
    let den = fauna.den_of(carrier);
    fauna.lane(|cx| {
        if let Ok(i) = cx.animals.binary_search_by_key(&young, |a| a.id) {
            cx.animals[i].mother = Some(carrier);
        }
        let ck = cx.side.kin.get(&carrier).copied();
        cx.side.kin.insert(young, crate::kin::Kin::of_birth(young, (carrier, ck.as_ref()), None));
    });
    set_den(fauna, young, den);
    tie(fauna, carrier, young, BondKind::Young);
}

/// **The bodies `ids` made one group at den `den`** (it was a pack): each one's den is `den`
/// and every two are packmates at full strength; the first two are mates when `mated`.
pub(crate) fn make_group(fauna: &mut Fauna, ids: &[u64], den: Site, mated: bool) {
    for &a in ids {
        set_den(fauna, a, Some(den));
    }
    for (k, &a) in ids.iter().enumerate() {
        for &b in &ids[k + 1..] {
            tie(fauna, a, b, BondKind::Companion);
        }
    }
    if mated && ids.len() >= 2 {
        tie(fauna, ids[0], ids[1], BondKind::Mate);
    }
}

/// Whether `a` is a body of a pack lineage (the Veilhound).
pub(crate) fn hound(a: &crate::Animal) -> bool {
    a.founder == Some(Founder::Chorister)
}

/// Whether `a` is a founded (not born) body of a pack lineage: a grown member of a founded
/// group, never a dependent.
pub(crate) fn founded_hound(a: &crate::Animal) -> bool {
    hound(a) && a.mother.is_none_or(crate::is_founding_mother)
}

/// Whether `a` is a body of a pack lineage born in the world (a real mother): a dependent
/// young while under its lineage's `independence_age_s`.
pub(crate) fn born_hound(a: &crate::Animal) -> bool {
    hound(a) && a.mother.is_some_and(|m| !crate::is_founding_mother(m))
}

/// The founded pair: the carrier as [`carrier`] reads it and its living mate.
pub(crate) fn pair(fauna: &Fauna) -> Option<(u64, u64)> {
    let c = carrier(fauna)?;
    Some((c, crate::bonded::living_mate(fauna, c)?))
}

/// Body `id` cut out of every group: its own bonds and den gone, its odour a pack of its own
/// (BONDS-ODOUR2: every Veilhound carries one), and every other body's slot for it forgotten
/// (it was a body with no pack).
pub(crate) fn detach(fauna: &mut Fauna, id: u64) {
    set_den(fauna, id, None);
    fauna.lane(|cx| {
        cx.side.bonds.remove(&id);
        cx.side.odour.insert(id, crate::odour::arrival_odour(id));
        let peers: Vec<u64> = cx.side.bonds.iter().map(|(k, _)| *k).collect();
        for p in peers {
            if let Some(b) = cx.side.bonds.get_mut(&p) {
                b.forget(id);
            }
        }
    });
}

/// A fresh scent mark of body `marker`'s pack odour laid now on face `s`'s cell (the
/// Veilhound's rules); a marker with no odour (a body id no body holds) lays the one key of
/// its id, a pack no body carries.
pub(crate) fn mark(fauna: &mut Fauna, view: &cubarium_voxel::VoxelView<'_>, s: Site, marker: u64) {
    let Some(r) = Rules::of(fauna.config(), Founder::Chorister) else { return };
    let v = view.config.voxel_m;
    let (x, z) = crate::pack::centre(s, v);
    let cell = crate::marks::MarkCell::at(x, z, f64::from(view.config.width) * v, r.social.mark_cell_m);
    let now = fauna.tick();
    let odour = fauna.side().odour.get(&marker).copied().unwrap_or(crate::odour::Odour::of_key(marker));
    fauna.marks.lay(&r, cell, &odour, now);
}

/// Whether any hound holds a target (it was the pack record's target).
pub(crate) fn any_target(fauna: &Fauna) -> bool {
    fauna.side().hounds.values().any(|h| h.target.is_some())
}

/// Every grown hound's feast set to `kill` (it was the pack record's feast).
pub(crate) fn set_feast(fauna: &mut Fauna, kill: Option<u64>) {
    for id in grown_hounds(fauna) {
        fauna.side_mut(|s| {
            s.hounds.entry(id).or_default().feast = kill;
        });
    }
}

/// What the hounds booked eaten from their feasts, summed.
pub(crate) fn feast_eaten(fauna: &Fauna) -> f64 {
    fauna.side().hounds.values().map(|h| h.feast_eaten).sum()
}

/// Every dependent young of a pack lineage brought to its independence age (a test that
/// jumps the world's clock moves no body's age).
pub(crate) fn come_of_age(fauna: &mut Fauna) {
    let ids: Vec<(u64, u64)> = fauna
        .animals()
        .iter()
        .filter(|a| crate::pack::hound(fauna.config(), a) && crate::social::dependent(fauna.config(), a))
        .filter_map(|a| Some((a.id, (fauna.config().founder(a.founder?).pack?.independence_age_s / crate::DT).ceil() as u64)))
        .collect();
    for (id, age) in ids {
        fauna.body_mut(id).age_ticks = age;
    }
}
