//! FINE-ROWS-TESTS: the plant list's row revisions, by an independent pass. The requirement: the
//! pass keeps a settled row while its revision (and the model, lap, level, quarter, exponent and
//! haze it compares itself) match, so a revision must never name two different sets of the
//! row's other inputs: not for one stand over time, not for another stand, not in another plant
//! list in the process (a world loaded again).
use super::*;

/// What a settled stand's row is made from besides what the pass compares itself (model,
/// quarter, exponent, haze, lap, level): the full row key's other fields, from the instance.
/// Glow and hand-over are not in the row.
fn settled_row(i: &FineInstance) -> Option<Vec<u64>> {
    let FinePlace::Grown { root, plant, top, morph, .. } = i.place else { unreachable!("a grown instance") };
    if morph.count != 1 {
        return None; // a growth row: built every picture
    }
    let f = |x: f32| u64::from(x.to_bits());
    let s = &morph.states[0];
    let mut v = vec![i.key, plant.map_or(u64::MAX, u64::from), f(top), u64::from(morph.stride), u64::from(morph.thins),
        morph.id, f(morph.top), f(morph.radius), u64::from(s.look), u64::from(s.model_state), f(s.since), f(s.weight)];
    v.extend(root.map(f));
    v.extend(s.fill.map(u64::from));
    Some(v)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn chance(&mut self, per_mille: u64) -> bool {
        self.next() % 1000 < per_mille
    }
}

/// One stand as the feed shows it: what it draws and where.
#[derive(Clone, Copy)]
struct Shown {
    step: u16,
    fill: u32,
    shift: i64,
    top: i64,
}

impl Shown {
    fn roll(r: &mut Rng) -> Shown {
        Shown { step: (r.next() % 3) as u16, fill: if r.chance(500) { 1 << 24 } else { 1 << 23 }, shift: (r.next() % 2) as i64, top: 4 + (r.next() % 2) as i64 }
    }
}

/// A world: its plant list and the stands its feed shows (`None`: not in the list).
struct World {
    plants: FinePlants,
    shown: [Option<Shown>; 5],
    /// Where its stands stand apart from another world's.
    x0: i64,
}

impl World {
    fn new(x0: i64) -> World {
        World { plants: plants(4), shown: [None; 5], x0 }
    }

    /// One frame's changes, then the step. The list is in root order, each stand's `plant`
    /// its index in it.
    fn step(&mut self, r: &mut Rng, now: f64) {
        let reroll_all = r.chance(40);
        for s in &mut self.shown {
            *s = match *s {
                Some(_) if r.chance(80) => None,
                None if r.chance(300) => Some(Shown::roll(r)),
                Some(mut d) => {
                    if reroll_all {
                        d = Shown::roll(r);
                    }
                    if r.chance(120) { d.step = (d.step + 1 + (r.next() % 2) as u16) % 3; }
                    if r.chance(100) { d.fill ^= 3 << 23; }
                    if r.chance(100) { d.shift ^= 1; }
                    if r.chance(50) { d.top ^= 1; }
                    Some(d)
                }
                None => None,
            };
        }
        let list: Vec<PlantSlot> = self.shown.iter().enumerate().filter_map(|(k, s)| s.map(|s| (k, s))).enumerate()
            .map(|(row, (k, s))| {
                let mut d = draw(s.step);
                d.fill = [s.fill; 4];
                PlantSlot { stand: k as u64 + 1, species: d.shape.species, plant: row as u32, root: [self.x0 + 4 * k as i64 + s.shift, 1, 0], top: s.top, fine: Some(d) }
            }).collect();
        let near: Vec<bool> = list.iter().map(|_| !r.chance(150)).collect();
        self.plants.step_selected(&list, now, &near);
        // The pass takes the puts; now and then the device refuses one, offered again later.
        let puts = self.plants.puts(false);
        if let Some(&(slot, _)) = puts.first() && r.chance(100) {
            self.plants.put_failed(slot);
        }
    }
}

/// Bounded random runs of two worlds (one loaded again now and then) through births, growth,
/// moves, fill and height changes, departures and returns, hand-overs both ways, list rows
/// shifting and refused puts. Every settled instance's revision, at the step's clock and a
/// later one, must name one set of row inputs across both worlds and every reload.
#[test]
fn no_revision_names_two_sets_of_settled_row_inputs_across_lists_and_reloads() {
    let mut kept_across_steps = 0;
    let mut remade_in_place = 0;
    let mut growing = 0;
    for seed in [0x9E37_79B9_7F4A_7C15u64, 0xD1B5_4A32_D192_ED03, 0x2545_F491_4F6C_DD1D] {
        let mut r = Rng(seed);
        let mut worlds = [World::new(0), World::new(100)];
        // revision -> the row inputs it names, shared by both worlds and every reload
        let mut seen: FxHashMap<u64, Vec<u64>> = FxHashMap::default();
        let mut last: FxHashMap<(usize, u64), u64> = FxHashMap::default();
        let mut now = 0.0;
        for step in 0..200 {
            now += [0.05, 0.15, 0.4, 1.0, 2.5][(r.next() % 5) as usize];
            if step % 60 == 59 {
                // The second world is loaded again: a fresh plant list, the same feed.
                worlds[1].plants = plants(4);
            }
            for (w, world) in worlds.iter_mut().enumerate() {
                world.step(&mut r, now);
                for at in [now, now + 0.3] {
                    for i in world.plants.instances(0, 2.0, true, at, &|_, _| 1.0) {
                        let FinePlace::Grown { morph, .. } = i.place else { unreachable!() };
                        let Some(inputs) = settled_row(&i) else {
                            growing += 1;
                            continue;
                        };
                        let first = seen.entry(morph.rev).or_insert_with(|| inputs.clone());
                        assert_eq!(*first, inputs, "seed {seed:#x} step {step} world {w} at {at}: revision {} names two rows", morph.rev);
                        match last.insert((w, i.key), morph.rev) {
                            Some(old) if old == morph.rev => kept_across_steps += 1,
                            Some(_) => remade_in_place += 1,
                            None => {}
                        }
                    }
                }
            }
        }
    }
    // The runs did reach the cases (not a vacuous pass).
    assert!(kept_across_steps > 100, "revisions kept across pictures: {kept_across_steps}");
    assert!(remade_in_place > 20, "settled stands given a new revision: {remade_in_place}");
    assert!(growing > 20, "growth instances seen: {growing}");
}

fn rev_and_row(p: &FinePlants, stand: u64, now: f64) -> (u64, Vec<u64>) {
    let list = p.instances(0, 2.0, true, now, &|_, _| 1.0);
    let i = list.iter().find(|i| (i.key & !(1 << 63)) == stand).expect("the stand draws");
    let FinePlace::Grown { morph, .. } = i.place else { unreachable!() };
    (morph.rev, settled_row(i).expect("settled"))
}

/// The point of the change: a settled stand whose feed does not change keeps its revision
/// picture after picture (the clocks alone change nothing), and a change the pass cannot see
/// for itself gives a new one: a fill (once its change has played out and the stand is settled
/// again), the stand's row in the list (at once).
#[test]
fn a_settled_stand_keeps_its_revision_until_its_row_inputs_change() {
    let mut p = plants(4);
    let at = |stand: u64, plant: u32, fill: u32| {
        let mut d = draw(1);
        d.fill = [fill; 4];
        PlantSlot { stand, species: d.shape.species, plant, root: [4 * stand as i64, 1, 0], top: 4, fine: Some(d) }
    };
    let both = [at(1, 0, 1 << 24), at(2, 1, 1 << 24)];
    p.step_selected(&both, 0.0, &[true, true]);
    let (rev, row) = rev_and_row(&p, 2, 0.0);
    for k in 1..=10 {
        let now = f64::from(k) * 0.7;
        p.step_selected(&both, now, &[true, true]);
        assert_eq!(rev_and_row(&p, 2, now), (rev, row.clone()), "an unchanged stand at {now}");
    }
    // A fill change: the same model, place and slot; only the revision can tell the pass.
    let filled = [at(1, 0, 1 << 24), at(2, 1, 1 << 23)];
    // The change plays as a chain (a growth row) and settles well within 6 s (fade 2 s).
    for now in [8.0, 11.0, 14.0] {
        p.step_selected(&filled, now, &[true, true]);
    }
    let (rev2, row2) = rev_and_row(&p, 2, 14.0);
    assert_ne!(row2, row, "the fill reaches the row");
    assert_ne!(rev2, rev, "a fill change takes a new revision");
    // The first stand leaves: the second's row in the list shifts down (its `plant`).
    p.step_selected(&[at(2, 0, 1 << 23)], 15.0, &[true]);
    let (rev3, row3) = rev_and_row(&p, 2, 15.0);
    assert_ne!(row3, row2, "the list row reaches the instance");
    assert_ne!(rev3, rev2, "a new list row takes a new revision");
}
