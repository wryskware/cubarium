//! A scene can sit out several edits. Compare each return to the current live list.
use crate::{FloraConfig, Site, Species, Splices, Stand, StandSnapshot, StandStore, TouchCursor, Touched, TouchedSince, seeds};

fn plant(config: &FloraConfig, x: u32, z: u32) -> Stand {
    let mut s = seeds::newborn_stand(config, Site { x, y: 2, z }, Species::Vaulttree);
    s.id = (u64::from(x) << 32) + u64::from(z) + 1;
    s
}

// The last slab alone is larger than all local edits and crosses a rank sample.
const FAR: usize = 40;

fn plants(config: &FloraConfig) -> StandStore {
    let rows: Vec<_> = [(2, 4), (9, 2), (11, 1), (64, FAR as u32)]
        .into_iter()
        .flat_map(|(x, n)| (0..n).map(move |z| plant(config, x, z)))
        .collect();
    StandStore::from(rows)
}

#[track_caller]
fn publish(scene: &mut StandSnapshot, live: &StandStore, delta: Option<&TouchedSince<'_>>) -> usize {
    let writes = scene.update(live.view(), delta);
    let view = scene.view();
    assert_eq!(view, live.view());
    for (i, row) in live.iter().enumerate() {
        assert_eq!(view.get(i), Some(row), "rank {i}");
    }
    writes
}

#[track_caller]
fn catch_up(scene: &mut StandSnapshot, live: &StandStore, log: &Touched, cursor: TouchCursor) {
    let delta = log.since(cursor).unwrap();
    let writes = publish(scene, live, Some(&delta));
    assert!((1..FAR).contains(&writes), "local edits wrote {writes} records");
}

#[test]
fn alternating_scenes_catch_up_across_a_death_birth_and_cross_slab_reread() {
    let config = FloraConfig::default();
    let mut live = plants(&config);
    let mut log = Touched::default();
    let mut a = StandSnapshot::default();
    let mut b = StandSnapshot::default();
    publish(&mut a, &live, None);
    publish(&mut b, &live, None);
    let start = log.cursor();

    // The first x=9 plant is listed twice, then shifts to rank 3.
    for tick in [1, 2] {
        live[4].last_step_tick = tick;
        log.stand(4);
    }
    let death = Splices::removing(live.len(), &[1]);
    live.remove(1);
    log.epoch(death.clone(), death, false);
    catch_up(&mut a, &live, &log, start);
    let after_death = log.cursor();

    // For B, x=2 has its old length but both middle ranks now hold different plants.
    live.insert(3, plant(&config, 2, 4));
    let birth = Splices::inserting(live.len(), &[3]);
    log.epoch(birth.clone(), birth, false);
    live[5].last_step_tick = 3;
    live[6].last_step_tick = 4;
    let reread = Splices::rereading(live.len(), std::iter::once(5..7));
    log.epoch(reread, Splices::identity(live.len()), true);
    catch_up(&mut b, &live, &log, start);
    let after_reread = log.cursor();

    // A missed the birth and the reread. Remove the tail of x=2 and all of
    // x=9 in one run, and fill a previously empty slab in the gap.
    let death = Splices::removing(live.len(), &[3, 4, 5]);
    live.remove_at(&[3, 4, 5]);
    live.insert(3, plant(&config, 7, 0));
    let edit = death.then(&Splices::inserting(live.len(), &[3]));
    log.epoch(edit.clone(), edit, false);
    catch_up(&mut a, &live, &log, after_death);
    let after_edit = log.cursor();

    for i in [4, 0, 4] {
        live[i].last_step_tick += 1;
        log.stand(i);
    }
    catch_up(&mut b, &live, &log, after_reread);
    catch_up(&mut a, &live, &log, after_edit);
    assert_eq!(publish(&mut a, &live, log.since(log.cursor()).as_ref()), 0);
}

#[test]
fn losing_history_or_either_splice_length_reloads_unlisted_records() {
    let mut live = plants(&FloraConfig::default());
    let n = live.len();
    let mut scene = StandSnapshot::default();
    let mut log = Touched::default();
    publish(&mut scene, &live, None);
    let stale = log.cursor();
    log.restart();
    live[n - 1].last_step_tick = 1;
    publish(&mut scene, &live, log.since(stale).as_ref());

    // Only one endpoint of the supplied edit matches. Both real lists have n rows.
    for edit in [Splices::inserting(n, &[1]), Splices::removing(n, &[1])] {
        let cursor = log.cursor();
        log.epoch(edit.clone(), edit, false);
        live[n - 1].last_step_tick += 1;
        publish(&mut scene, &live, Some(&log.since(cursor).unwrap()));
    }
}

#[test]
fn all_slabs_can_disappear_and_return_in_one_run() {
    let config = FloraConfig::default();
    let mut live = plants(&config);
    let mut scene = StandSnapshot::default();
    let mut log = Touched::default();
    publish(&mut scene, &live, None);

    let cursor = log.cursor();
    let gone: Vec<_> = (0..live.len()).collect();
    let clear = Splices::removing(live.len(), &gone);
    live.remove_at(&gone);
    log.epoch(clear.clone(), clear, false);
    publish(&mut scene, &live, log.since(cursor).as_ref());

    let cursor = log.cursor();
    live.insert(0, plant(&config, 0, 0));
    live.insert(1, plant(&config, 4096, 0));
    let refill = Splices::inserting(live.len(), &[0, 1]);
    log.epoch(refill.clone(), refill, false);
    publish(&mut scene, &live, log.since(cursor).as_ref());
}
