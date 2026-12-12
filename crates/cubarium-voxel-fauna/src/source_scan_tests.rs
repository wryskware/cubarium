//! SIM3X-SMELL: the smell fields update every 0.5 s as before, and read their sources once
//! every `fauna.cue.field_period_s` (2 s), holding them between reads. The laws (the brief):
//! - with sources that hold still, every update is bit for bit the old one, which read them
//!   at every update;
//! - an update emits exactly the sources as they stood at the field's last read, so a source
//!   that appears, moves or is eaten is smelled at most one period late, never lost or
//!   counted twice: the oracle is the old update fed the plants as they were at that read;
//! - a field saved and loaded at any tick updates as the one never saved.
//! The scan ticks come from the cadence table ([`cubarium_voxel::cadence::fauna_field_scans`]).

use super::*;

use cubarium_voxel::cadence::{FAUNA_FIELDS, fauna_field_scans, on_phase, period_of};
use cubarium_voxel::statecodec::{decode, encode};
use cubarium_voxel::{World, fixture as world_fixture};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

#[cfg(feature = "parallel")]
#[test]
fn a_fungal_source_split_between_workers_is_emitted_once_in_stand_order() {
    use cubarium_voxel_flora::{Command, Species, Trophic};
    let split = SCAN_MIN_ENTRIES;
    let depth = (2 * split).div_ceil(64) as u32;
    let world = world_fixture::flat(world_fixture::ring(64, 8, depth), 1);
    let mut flora = Flora::new(FloraConfig::default());
    for species in [Species::Springturf, Species::Glowcap] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, Command::Seed { x: 0, z: 0, species, wood }));
    }
    // As in the cropped-stand test, give the plant's place a second edible saprotroph.
    let mut config = flora.config().clone();
    config.species_mut(Species::Springturf).trophic = Trophic::Saprotroph;
    let mut fv = flora.view();
    fv.config = &config;
    let (turf, cap) = (fv.stands[0], fv.stands[1]);
    let stands: Vec<_> = (0..2 * split).map(|i| {
        let mut s = if i == split - 1 { turf } else { cap };
        let column = (i - usize::from(i >= split)) as u32;
        s.site.x = column / depth;
        s.site.z = column % depth;
        s
    }).collect();
    fv.stands = (&stands).into();
    let stock = |s| fv.edible_foliage(s) + fv.edible_mycelium(s);
    assert!(stock(&turf) > 0.0 && stock(&cap) > 0.0);
    let mut one = DetritusField { source: CueSource::Fungal, ..DetritusField::default() };
    one.cue.emit_reference = 2.0 * (stock(&turf) + stock(&cap));
    let mut two = one.clone();
    one.update_in(&world.view(), &fv, 1, Some(1));
    two.update_in(&world.view(), &fv, 2, Some(1));
    assert_eq!(two.held.len(), stands.len() - 1);
    assert!((two.held[split - 1].1 - 0.5 * UPDATE_S).abs() < 1e-12);
    assert_eq!(two.held, one.held);
    assert_eq!(two.value, one.value);
}

/// A flat ring, 32 by 16, with litter (and one carrion pile) on a few faces.
fn ground() -> (World, Flora) {
    let world = world_fixture::flat(world_fixture::ring(32, 8, 16), 1);
    let mut flora = Flora::new(FloraConfig::default());
    for (x, z, organic) in [(4u32, 3u32, 0.2), (12, 8, 0.03), (20, 12, 0.5), (27, 5, 0.01)] {
        put(&world, &mut flora, x, z, DepositKind::Litter, organic);
    }
    put(&world, &mut flora, 16, 2, DepositKind::Carrion, 0.3);
    (world, flora)
}

fn face(world: &World, x: u32, z: u32) -> Site {
    let y = world.view().highest_support_in(i64::from(x), z, 0, world.config().height).expect("a support face");
    Site { x, y, z }
}

fn put(world: &World, flora: &mut Flora, x: u32, z: u32, kind: DepositKind, organic: f64) {
    let deposit = Deposit { kind, organic, mineral: 0.02 * organic, energy: 2.0 * organic };
    assert!(flora.deposit(face(world, x, z), deposit), "deposit at ({x}, {z})");
}

/// What the plants do between updates in the changing runs: at fauna tick `t`, a pile appears,
/// one is eaten, one moves (taken from one face and laid on another), and carrion appears and
/// is eaten, at ticks that fall before, on and after the detritus field's scans.
fn mutate(world: &World, flora: &mut Flora, t: u64) {
    match t {
        7 => put(world, flora, 8, 10, DepositKind::Litter, 0.4),
        23 => {
            flora.take_litter(face(world, 4, 3), 1.0);
        }
        42 => {
            flora.take_litter(face(world, 20, 12), 1.0);
            put(world, flora, 22, 13, DepositKind::Litter, 0.5);
        }
        55 => put(world, flora, 2, 14, DepositKind::Carrion, 0.2),
        61 => {
            flora.take_carrion(face(world, 16, 2), 1.0);
        }
        81 => put(world, flora, 30, 1, DepositKind::Litter, 0.05),
        _ => {}
    }
}

/// The detritus field's update ticks and its scan period at each, for a scan period of
/// `every` fauna ticks.
fn detritus_due(t: u64, every: u64) -> Option<u64> {
    on_phase(t, crate::UPDATE_TICKS, FAUNA_FIELDS[0]).then(|| period_of(t, every, fauna_field_scans(every)[0]))
}

fn text(f: &DetritusField) -> String {
    format!("{:?}", DetritusField { held: Vec::new(), held_period: None, ..f.clone() })
}

/// **Still sources: every update is the old one, bit for bit.** The field reading its sources
/// once in 40 ticks and the field reading them at every update (the old update) are equal in
/// every value, active node and working set after each of 30 updates, while the held field
/// read the world on one update in four.
#[test]
fn with_still_sources_every_update_is_the_old_one() {
    let (world, flora) = ground();
    let (view, fv) = (world.view(), flora.view());
    let every = source_scan_ticks(&CueConfig::default());
    assert_eq!(every, 40, "the default reads the sources every 2 s");
    for source in [CueSource::Detritus, CueSource::Film] {
        let mut held = DetritusField { source, ..DetritusField::default() };
        let mut old = held.clone();
        let (mut updates, mut reads, mut last) = (0, 0, None);
        for t in 1..=300u64 {
            let Some(period) = detritus_due(t, every) else { continue };
            held.update_in(&view, &fv, 1, Some(period));
            old.update(&view, &fv);
            updates += 1;
            if last != held.held_period {
                reads += 1;
                last = held.held_period;
            }
            assert_eq!(text(&held), text(&old), "{source:?}, fauna tick {t}");
        }
        assert_eq!(updates, 30);
        assert!((7..=8).contains(&reads), "{source:?}: {reads} reads in 30 updates, not one in four");
    }
    let (_, sum) = old_sum(&world, &flora);
    assert!(sum > 0.0, "non-vacuous: the litter feeds the field");
}

fn old_sum(world: &World, flora: &Flora) -> (DetritusField, f64) {
    let mut f = DetritusField::default();
    f.update(&world.view(), &flora.view());
    let sum = f.active.iter().map(|&n| f.value[n as usize]).sum();
    (f, sum)
}

/// **Changing sources: an update emits the sources as they stood at the field's last read.**
/// The oracle is the old update (it reads its sources at every update) fed a copy of the
/// plants taken at each read, so a pile laid, eaten or moved between reads is smelled from the
/// next read on and not before, once. The field equals the oracle after every update over 140
/// ticks of changes, it lags the live plants at some update (non-vacuous), and each new pile is
/// in the field within one period of being laid.
#[test]
fn a_changed_source_is_smelled_from_the_next_read_exactly() {
    let (world, mut flora) = ground();
    let view = world.view();
    let every = 40;
    let mut held = DetritusField::default();
    let mut oracle = held.clone();
    let mut live = held.clone();
    let mut at_read = flora.clone();
    let (mut lagged, mut last) = (false, None);
    let new_pile = view.config.index(8, face(&world, 8, 10).y, 10);
    let mut seen_at = None;
    for t in 1..=140u64 {
        mutate(&world, &mut flora, t);
        let Some(period) = detritus_due(t, every) else { continue };
        if last != Some(period) {
            at_read = flora.clone();
            last = Some(period);
        }
        held.update_in(&view, &flora.view(), 1, Some(period));
        oracle.update(&view, &at_read.view());
        live.update(&view, &flora.view());
        assert_eq!(text(&held), text(&oracle), "fauna tick {t}: the field is not the old update on the plants at its last read");
        lagged |= text(&held) != text(&live);
        if seen_at.is_none() && held.value_at(new_pile) > 0.0 {
            seen_at = Some(t);
        }
    }
    assert!(lagged, "non-vacuous: some update emitted held sources the live plants no longer had");
    let seen = seen_at.expect("the pile laid at tick 7 is smelled");
    assert!(seen > 7 && seen <= 7 + every, "laid at tick 7, first smelled at {seen}: more than a period late");
}

/// One fauna tick of the three cue fields as the stage runs them ([`Senses::update_jobs`]).
fn senses_tick(senses: &mut Senses, world: &World, flora: &Flora, t: u64, every: u64) {
    let (view, fv) = (world.view(), flora.view());
    let due = [0, 1, 2].map(|k| on_phase(t, crate::UPDATE_TICKS, FAUNA_FIELDS[k]));
    let scans = fauna_field_scans(every);
    let periods = [0, 1, 2].map(|k| period_of(t, every, scans[k]));
    let jobs = senses.update_jobs(&view, &fv, 1, due, periods);
    crate::par::run(1, jobs);
}

/// **A save at any tick steps as the world never saved.** The senses saved (through the save
/// codec) and restored after each of the first 85 ticks, then stepped 45 more with the same
/// changes, write the same saved bytes after every tick as the twin never saved: the held
/// sources and the period they were read in are in the save.
#[test]
fn senses_saved_and_restored_at_any_tick_step_as_never_saved() {
    let every = 40;
    let cue = CueConfig::default();
    let (world, flora0) = ground();
    let mut flora = flora0.clone();
    let mut twin = Senses::with_cue(cue);
    let mut kept = vec![(encode(&twin.snapshot()), flora.clone())];
    let mut bytes = vec![encode(&twin.snapshot())];
    for t in 1..=130u64 {
        mutate(&world, &mut flora, t);
        senses_tick(&mut twin, &world, &flora, t, every);
        kept.push((encode(&twin.snapshot()), flora.clone()));
        bytes.push(encode(&twin.snapshot()));
    }
    assert!(bytes.windows(2).any(|w| w[0] != w[1]), "the fields moved");
    for at in 0..=85usize {
        let (saved, plants) = &kept[at];
        let mut flora = plants.clone();
        let saved: SavedSenses = decode(saved).expect("the senses decode");
        let mut loaded = Senses::restore(saved, &world.view(), cue);
        for t in at as u64 + 1..=at as u64 + 45 {
            mutate(&world, &mut flora, t);
            senses_tick(&mut loaded, &world, &flora, t, every);
            assert!(encode(&loaded.snapshot()) == bytes[t as usize], "saved at {at}: tick {t} differs from the run never saved");
        }
    }
}

/// **The scent field's carrion: laid as it stood at the last read; saved and loaded, as never
/// saved.** The held field against the old update on the plants at its last read, over
/// carrion that appears and is eaten, on every face; and the field serialized and read back
/// after each update steps the same.
#[test]
fn the_scent_carrion_is_the_last_read_and_survives_a_save() {
    use crate::scent::{ScentChannel, ScentField};
    let (world, mut flora) = ground();
    let view = world.view();
    let config = crate::FaunaConfig::default();
    let every = source_scan_ticks(&config.cue);
    let scan = fauna_field_scans(every)[3];
    let mut held = ScentField::default();
    let mut oracle = ScentField::default();
    let mut at_read = flora.clone();
    let mut last = None;
    let mut laid = false;
    for t in 1..=140u64 {
        mutate(&world, &mut flora, t);
        if !on_phase(t, crate::UPDATE_TICKS, FAUNA_FIELDS[3]) {
            continue;
        }
        let period = period_of(t, every, scan);
        if last != Some(period) {
            at_read = flora.clone();
            last = Some(period);
        }
        // Through the save and back before each update: the held carrion is in it.
        let bytes = encode(&held);
        held = decode(&bytes).expect("the scent field decodes");
        held.update_in(&view, &flora.view(), &[], &[], &config, Some(period));
        oracle.update(&view, &at_read.view(), &[], &config);
        for x in 0..32u32 {
            for z in 0..16u32 {
                let s = face(&world, x, z);
                let (a, b) = (
                    held.level(&view, ScentChannel::Carrion, i64::from(x), s.y, z),
                    oracle.level(&view, ScentChannel::Carrion, i64::from(x), s.y, z),
                );
                assert_eq!(a.to_bits(), b.to_bits(), "fauna tick {t}, face ({x}, {z})");
                laid |= a > 0.0;
            }
        }
    }
    assert!(laid, "non-vacuous: the carrion is smelled");
}

/// The three fields' saved levels and held sources (the save's `cue` copy left out: it is
/// the config the field ran under, compared through what the fields hold after it).
fn saved_fields(senses: &Senses) -> Vec<u8> {
    let s = senses.snapshot();
    encode(&(s.detritus, s.fungal, s.film))
}

/// **A cue knob changed while the world runs is the cue the fields update under**: the
/// animals' layer stepped with its senses, its `fauna.cue` decay, diffusion and threshold
/// changed between ticks, then stepped on, updates as a world loaded at that tick under the
/// new config (the senses restored from their save with the loaded layer's cue); and that
/// differs from the world that kept the old knobs (non-vacuous: the knobs move the fields).
#[test]
fn a_live_cue_change_updates_as_a_world_loaded_under_the_new_config() {
    let (world, mut flora) = ground();
    let config = crate::FaunaConfig::default();
    let mut fauna = crate::Fauna::new(config.clone());
    let mut senses = Senses::with_cue(config.cue);
    for _ in 0..30 {
        fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
    }
    let (mut kept_fauna, mut kept_flora, mut kept_senses) = (fauna.clone(), flora.clone(), senses.clone());
    {
        let cue = &mut fauna.config_mut().cue;
        cue.half_life_s *= 0.25;
        cue.fungal_half_life_s *= 0.25;
        cue.diffuse_fraction *= 0.5;
        cue.threshold *= 4.0;
    }
    let mut loaded_fauna = fauna.clone();
    let mut loaded_flora = flora.clone();
    let saved: SavedSenses = decode(&encode(&senses.snapshot())).expect("the senses decode");
    let mut loaded = Senses::restore(saved, &world.view(), fauna.config().cue);
    let mut differs = false;
    for t in 0..60 {
        fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        loaded_fauna.step_with_senses(&world, &mut loaded_flora, 1, &mut loaded);
        kept_fauna.step_with_senses(&world, &mut kept_flora, 1, &mut kept_senses);
        assert!(saved_fields(&senses) == saved_fields(&loaded), "tick {t} after the change: the live fields are not the loaded world's");
        differs |= saved_fields(&senses) != saved_fields(&kept_senses);
    }
    assert!(differs, "non-vacuous: the changed knobs move the fields");
}

/// The independent test pass's cases (SIM3X-SMELL).
#[path = "smell_scan_indep_tests.rs"]
mod indep;
