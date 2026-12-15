//! Compare the slab store with a flat list after edits that move global ranks.
use crate::FaceLayer::{Fungus, Plant, Under};
use crate::{FaceLayer, Flora, FloraConfig, Site, Species, Stand, StandStore, StandView, seeds, snapshot};

fn stand(config: &FloraConfig, x: u32, z: u32, place: FaceLayer) -> Stand {
    let species = match place {
        Plant => Species::Vaulttree,
        Fungus => Species::Glowcap,
        Under => Species::Springturf,
    };
    let mut row = seeds::newborn_stand(config, Site { x, y: 2, z }, species);
    row.place = place;
    row
}

// The three places at one site straddle rank 32. The far slab starts at 64.
fn rows(config: &FloraConfig) -> Vec<Stand> {
    (0..31).map(|z| stand(config, 0, z, Plant))
        .chain([Plant, Fungus, Under].map(|p| stand(config, 128, 0, p)))
        .chain((0..30).map(|z| stand(config, 512, z, Plant)))
        .chain((0..4).map(|z| stand(config, 2048, z, Plant)))
        .enumerate()
        .map(|(i, mut row)| {
            row.id = 1 + i as u64;
            row
        })
        .collect()
}

fn check(store: &StandStore, flat: &[Stand]) {
    let view: StandView<'_> = store.view();
    assert_eq!(store.len(), flat.len());
    assert_eq!(view.len(), flat.len());
    assert!(store.iter().eq(flat));
    assert!(view.iter().rev().eq(flat.iter().rev()));
    for (i, row) in flat.iter().enumerate() {
        assert_eq!(&store[i], row);
        assert_eq!(&view[i], row);
        assert_eq!(store.get(i), Some(row));
        assert_eq!(view.get(i), Some(row));
    }
    assert_eq!(store.get(flat.len()), None);
    assert_eq!(view.get(flat.len()), None);
    assert_eq!(view.range(flat.len()..).len(), 0);
}

#[test]
fn removing_and_repopulating_slabs_moves_ranks_but_leaves_distant_rows_in_place() {
    let config = FloraConfig::default();
    let mut flat = rows(&config);
    let mut store = StandStore::from(flat.clone());
    let far = std::ptr::from_ref(&store[64]).addr();
    check(&store, &flat);

    // Two holes in the first slab shift all 29 survivors once. Emptying
    // the next slab and trimming the third one's tail shift no residents.
    let gone = [0, 3, 31, 32, 33, 63];
    assert_eq!(store.remove_at(&gone), 29);
    for i in gone.into_iter().rev() {
        flat.remove(i);
    }
    check(&store, &flat);
    assert_eq!(std::ptr::from_ref(&store[58]).addr(), far);

    let mut born = vec![
        stand(&config, 4096, 1, Plant),
        stand(&config, 128, 0, Under),
        stand(&config, 0, 3, Plant),
        stand(&config, 128, 0, Plant),
        stand(&config, 128, 0, Fungus),
    ];
    for (i, row) in born.iter_mut().enumerate() {
        row.id = 100 + i as u64;
    }
    flat.extend_from_slice(&born);
    flat.sort_by_key(|s| (s.site, s.place));
    assert_eq!(store.insert_sorted(&config, born), [2, 30, 31, 32, 66]);
    check(&store, &flat);
    assert_eq!(std::ptr::from_ref(&store[62]).addr(), far);

    let all: Vec<_> = (0..flat.len()).collect();
    assert_eq!(store.remove_at(&all), 0);
    check(&store, &[]);
    assert_eq!(store.insert_sorted(&config, vec![flat[62]]), [0]);
    check(&store, &flat[62..63]);
}

#[test]
fn selected_writes_and_two_ended_ranges_cross_rank_samples_and_empty_space() {
    let mut flat = rows(&FloraConfig::default());
    let mut store = StandStore::from(flat.clone());
    let ranks = [0, 30, 31, 32, 33, 34, 63, 64, 67];
    let selected = store.selected_mut(&ranks);
    assert_eq!(selected.len(), ranks.len());
    for (row, rank) in selected.into_iter().zip(ranks) {
        let expected = &mut flat[rank as usize];
        assert_eq!(row.id, expected.id);
        expected.last_step_tick = 100 + u64::from(rank);
        row.last_step_tick = expected.last_step_tick;
    }
    check(&store, &flat);

    let view = store.view();
    assert!(view.range(..=32).eq(&flat[..=32]));
    assert!(view.range(32..).eq(&flat[32..]));
    for (lo, hi) in [(0, 68), (30, 65), (31, 34), (32, 33), (64, 64)] {
        let mut actual = view.range(lo..hi);
        let mut expected = flat[lo..hi].iter();
        while expected.len() != 0 {
            assert_eq!(actual.len(), expected.len());
            assert_eq!(actual.next(), expected.next());
            assert_eq!(actual.next_back(), expected.next_back());
            assert!(actual.clone().eq(expected.clone()));
        }
        assert_eq!(actual.len(), 0);
        assert_eq!(actual.next(), None);
        assert_eq!(actual.next_back(), None);
    }
}

#[test]
fn saves_hold_one_ordered_sequence_and_rebuild_all_three_places() {
    let mut flora = Flora::new(FloraConfig::default());
    let mut flat = rows(flora.config());
    flora.stands = StandStore::from(flat.clone());
    flora.ledger.births = flat.len() as u64;
    let restored = snapshot::decode(&snapshot::encode(&flora)).unwrap();
    check(&restored.stands, &flat);
    let view = restored.view();
    let site = flat[31].site;
    assert_eq!(view.stand_at(site), Some(&flat[31]));
    assert_eq!(view.stand_in(site, FaceLayer::Fungus), Some(&flat[32]));
    assert_eq!(view.understorey_at(site), Some(&flat[33]));

    // Stand omits a missing last_send_tick. Positional postcard needs
    // every field present, unlike the named snapshot just checked.
    for row in &mut flat {
        row.last_send_tick = std::num::NonZeroU64::new(row.id);
    }
    let bytes = postcard::to_stdvec(&flat).unwrap();
    let store = StandStore::from(flat.clone());
    assert_eq!(postcard::to_stdvec(&store).unwrap(), bytes);
    check(&postcard::from_bytes::<StandStore>(&bytes).unwrap(), &flat);
    assert_eq!(postcard::from_bytes::<Vec<Stand>>(&bytes).unwrap(), flat);
}

#[test]
fn reject_saved_duplicates_and_out_of_order_slabs() {
    let mut flat = rows(&FloraConfig::default());
    for row in &mut flat { row.last_send_tick = std::num::NonZeroU64::new(row.id); }
    for bad in [[flat[0], flat[0]], [flat[1], flat[0]], [flat[32], flat[31]], [flat[64], flat[0]]] {
        let bytes = postcard::to_stdvec(&bad.as_slice()).unwrap();
        assert!(postcard::from_bytes::<StandStore>(&bytes).is_err());
    }
}

#[test]
fn a_cloned_layer_logs_its_own_stands_and_rejects_mixed_views() {
    let mut seed = Flora::new(FloraConfig::default());
    seed.stands = rows(seed.config()).into();
    seed.ledger.births = seed.stands.len() as u64;
    let live = snapshot::decode(&snapshot::encode(&seed)).unwrap();
    let clone = live.clone();
    let a = live.view();
    let b = clone.view();
    let cursor = b.scene_cursor().unwrap();
    assert!(b.touched_since(cursor).is_some());
    assert!(b.touched_since(a.touch_cursor()).is_none());
    let mixed = crate::FloraView { stands: a.stands, ..b };
    assert!(mixed.touched_since(cursor).is_none());
    assert!(mixed.scene_cursor().is_none());
}
