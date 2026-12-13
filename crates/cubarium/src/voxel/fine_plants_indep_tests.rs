//! FINE-PLANTS-TESTS (independent pass): the fine plants checked against the owner's
//! requirements (design/art-direction/standing-picks.md, "Plants on fine models", and
//! the FINE-PLANTS briefs), not against the code's own output.
//!
//! - A change's model marks each voxel with exactly the states that hold it, at every level
//!   (each state's own model is the reference), so voxels in both stay and the rest grow or
//!   shrink, also across a change of level.
//! - Changes start when the stand changes (no queue), settle on its current state and never
//!   overlap more than [`STATES`]; a newer target replaces one waiting, even when the newer one
//!   is what the stand already shows.
//! - Hand-overs between coarse and fine never jump, and a stand whose model arrives late
//!   starts from its coarse look.
//! - Glows: ripe seams and a lit glowcap lip emit, nothing does with emission off; a change
//!   is held until its glow has eased; each stand takes its own candle; a glowcap's lip is a
//!   share of its species' `wood_max`.
//! - Model files: a missing or damaged file leaves stands coarse without a crash; the tracked
//!   packs hold the workshop bake cell for cell (ignored: reads the main checkout's `art/`).
//! - The model cache gives room back; only stands whose fine level shows are near.
//!
//! Timings are explicit small test values, never the app's tuned defaults.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::PlantSlot;

/// A small deterministic generator (xorshift64*), so every case replays from its seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const P2: &str = "p2";

fn cell(offset: [i32; 3], tag: Tag, material: u8) -> ModelCell {
    ModelCell { offset, material, tag }
}

/// `list` as a shape's cells on a grid of `per` fine voxels a 125 mm world voxel.
fn shape_cells(list: &[ModelCell], per: u16, thins: bool) -> Cells {
    let top = list.iter().map(|c| c.offset[1]).max().unwrap_or(0);
    colour_cells(list, None, top, per, 0.125 / f32::from(per), thins)
}

fn timing() -> Timing {
    Timing { fade_s: 2.0, grow_s: 0.35, jitter: 0.3, colour_fade_s: 2.0, centre_out: false, hand_s: 0.4 }
}

fn draw(step: u16) -> FineDraw {
    FineDraw {
        shape: Shape { species: Species::Siphonreed, step, variant: 0, state: 0, fruit: None, under: None },
        look: 0,
        accent: false,
        fill: [1 << 24; 4],
        straw: 0,
        thins: true,
    }
}

fn slot(stand: u64, d: FineDraw) -> PlantSlot {
    PlantSlot { stand, species: d.shape.species, plant: stand as u32, root: [stand as i64 * 3, 1, 0], top: 4, fine: Some(d) }
}

/// The steps of a key's states in order (`-` a state of nothing).
fn steps_of(k: &Key) -> Vec<Option<u16>> {
    match k {
        Key::One(r) => vec![Some(r.shape.step)],
        Key::Chain(r, n) => r[..usize::from(*n)].iter().map(|r| r.map(|r| r.shape.step)).collect(),
    }
}

/// A builder whose model for step `s` is a column `1 + s` voxels tall, and whose model name
/// lists its states' steps (so the device side can be read back).
fn column_builder() -> Builder {
    Arc::new(|k: &Key| {
        let steps = steps_of(k);
        let sides: Vec<Option<Cells>> = steps
            .iter()
            .map(|s| s.map(|s| shape_cells(&(0..=i32::from(s)).map(|y| cell([0, y, 0], Tag::Trunk, 0)).collect::<Vec<_>>(), 16, true)))
            .collect();
        let sides: Vec<Option<&Cells>> = sides.iter().map(Option::as_ref).collect();
        let mut b = build(Species::Siphonreed, 0, true, &sides, 0.125, false)?;
        b.model.name = steps.iter().map(|s| s.map_or("-".to_string(), |s| s.to_string())).collect::<Vec<_>>().join(",");
        Ok(b)
    })
}

fn morph_of(i: &FineInstance) -> PlantMorph {
    match i.place {
        FinePlace::Grown { morph, .. } => morph,
        _ => panic!("a fine plant's instance is grown"),
    }
}

fn stand_of(i: &FineInstance) -> u64 {
    i.key & !(1 << 63)
}

fn handover(p: &FinePlants, stand: u64, now: f64) -> Option<f32> {
    p.instances(0, 2.0, false, now, &|_, _| 1.0).iter().find(|i| stand_of(i) == stand).map(|i| morph_of(i).handover)
}

// --- requirement 2: per voxel, at every level -------------------------------------------------

/// **Each level of a change's model marks a voxel with exactly the states that hold it.**
/// Random one-voxel-thick shapes (so every drawn voxel shows a face) on a grid of 4 fine voxels
/// a world voxel, three states each (a first or last state sometimes nothing: a stand born or
/// gone), all sharing their lowest corner so the levels' grids line up. Each state's own plain
/// model is the reference: at every level, a voxel of the change carries state bit `s` exactly
/// when state `s`'s model draws it there, the bits past the last state repeat the last state's
/// (a voxel every state holds stays), and the change draws the union of the states' voxels.
#[test]
fn fine_plants_indep_each_level_marks_a_voxel_with_exactly_the_states_that_hold_it() {
    const PER: u16 = 4;
    let voxels = |b: &Built, k: usize| -> FxHashMap<[u32; 3], u32> {
        let mut out = FxHashMap::default();
        for f in &b.model.levels[k].faces {
            let m = (f[1] >> 28) & 0xF;
            let prev = out.insert(cubarium_gpu::fine::word_voxel(f[0]), m);
            assert!(prev.is_none_or(|p| p == m), "one voxel's faces disagree on its states");
        }
        out
    };
    for seed in 0..16u64 {
        let mut rng = Rng::new(seed);
        let mut shape = || -> Vec<ModelCell> {
            let mut v = vec![cell([0, 0, 0], Tag::Trunk, 0)];
            for x in 0..12 {
                for z in 0..12 {
                    if (x, z) != (0, 0) && rng.below(2) == 0 {
                        v.push(cell([x, 0, z], Tag::Trunk, 0));
                    }
                }
            }
            v
        };
        let mut states: Vec<Option<Vec<ModelCell>>> = vec![Some(shape()), Some(shape()), Some(shape())];
        match seed % 4 {
            1 => states[0] = None,
            2 => states[2] = None,
            _ => {}
        }
        let cells: Vec<Option<Cells>> = states.iter().map(|s| s.as_ref().map(|s| shape_cells(s, PER, false))).collect();
        let sides: Vec<Option<&Cells>> = cells.iter().map(Option::as_ref).collect();
        let change = build(Species::Siphonreed, 0, false, &sides, 0.125, false).unwrap();
        let plain: Vec<Option<Built>> = cells.iter().map(|c| c.as_ref().map(|c| build(Species::Siphonreed, 0, false, &[Some(c)], 0.125, false).unwrap())).collect();
        let n = states.len();
        assert_eq!(change.model.levels.len(), (u32::from(PER).ilog2() + 1) as usize, "seed {seed}: a level per halving");
        for k in 0..change.model.levels.len() {
            let got = voxels(&change, k);
            let held: Vec<FxHashSet<[u32; 3]>> = plain.iter().map(|b| b.as_ref().map(|b| voxels(b, k).into_keys().collect()).unwrap_or_default()).collect();
            let union: FxHashSet<[u32; 3]> = held.iter().flatten().copied().collect();
            let drawn: FxHashSet<[u32; 3]> = got.keys().copied().collect();
            assert_eq!(drawn, union, "seed {seed} level {k}: the change draws every state's voxels and no others");
            for (v, &m) in &got {
                for (s, h) in held.iter().enumerate() {
                    assert_eq!((m >> s) & 1 == 1, h.contains(v), "seed {seed} level {k} voxel {v:?}: bit {s} of {m:#06b}");
                }
                for s in n..STATES {
                    assert_eq!((m >> s) & 1, (m >> (n - 1)) & 1, "seed {seed} level {k} voxel {v:?}: bit {s} repeats the last state's");
                }
                if held.iter().all(|h| h.contains(v)) {
                    assert_eq!(m, 0xF, "seed {seed} level {k}: a voxel every state holds stays");
                }
            }
        }
    }
}

// --- requirement 3: no queue, at most STATES, the current state ------------------------------

/// **Changes in any rhythm never queue, never overlap past [`STATES`] and settle on the
/// stand's current state.** Two stands near the camera, their size steps changed at random
/// moments (bounded runs from fixed seeds). Every frame, for each drawn stand: 1 to
/// [`STATES`] states, each naming one of its model's states, colour shares in 0..1 summing to
/// one, newer changes younger than older ones, its glow its own stand's candle, and its slot
/// holding a model that was put there. The newest state shows the stand's current step no
/// later than one change's length plus the chain's join gap (and a frame) after the step
/// changed: a queue of changes each waiting for the one before would fall further behind;
/// and while the chain has two places free, the frame the step changes (a change layers over
/// one in progress, it does not wait for it). Held still, each stand ends on one state, its
/// current step.
#[test]
fn fine_plants_indep_rapid_changes_never_queue_and_settle_on_the_current_state() {
    let t = timing();
    let landed = t.landed();
    let gap = landed / (STATES - 1) as f64;
    let dts = [0.05, 0.1, 0.2, 0.5, 1.0];
    let max_dt = 1.0;
    let candle = |id: u64, _: Species| 0.25 * id as f32;
    for seed in 0..4u64 {
        let mut rng = Rng::new(100 + seed);
        let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, t);
        let mut device: FxHashMap<usize, String> = FxHashMap::default();
        let mut target = [0u16; 2];
        let mut changed_at = [0.0f64; 2];
        let mut now = 0.0f64;
        let mut counts = [0usize; 2];
        let mut check = |p: &mut FinePlants, now: f64, target: &[u16; 2], changed_at: &[f64; 2], at_once: [bool; 2], settled: bool| -> [usize; 2] {
            let mut out = [0usize; 2];
            for (s, m) in p.puts(false) {
                if m.levels.is_empty() {
                    device.remove(&s);
                } else {
                    device.insert(s, m.name.clone());
                }
            }
            let list = p.instances(0, 2.0, false, now, &candle);
            assert!(list.len() <= 2, "seed {seed} t {now}: one instance a stand");
            for i in &list {
                let id = stand_of(i);
                let m = morph_of(i);
                let count = usize::from(m.count);
                assert!((1..=STATES).contains(&count), "seed {seed} t {now}: {count} states");
                let sum: f32 = m.states[..count].iter().map(|s| s.weight).sum();
                assert!((sum - 1.0).abs() < 1e-4, "seed {seed} t {now}: shares sum to {sum}");
                for k in 0..count {
                    let st = m.states[k];
                    assert!((0.0..=1.0).contains(&st.weight), "seed {seed} t {now}: share {}", st.weight);
                    assert!(st.model_state < m.stride, "seed {seed} t {now}: state {k} names model state {} of {}", st.model_state, m.stride);
                    if k >= 2 {
                        assert!(st.since >= 0.0 && st.since <= m.states[k - 1].since, "seed {seed} t {now}: change {k} older than the one before it");
                    }
                }
                assert_eq!(m.glow, candle(id, Species::Siphonreed), "seed {seed} t {now}: stand {id} takes its own candle");
                let name = device.get(&i.model).unwrap_or_else(|| panic!("seed {seed} t {now}: stand {id} drawn from slot {} with no model put", i.model));
                let steps: Vec<&str> = name.split(',').collect();
                let newest = steps[usize::from(m.newest().model_state)];
                let want = target[(id - 1) as usize].to_string();
                out[(id - 1) as usize] = count;
                assert!(!at_once[(id - 1) as usize] || newest == want, "seed {seed} t {now}: stand {id} changed to step {want} with room in its chain, but its newest change is to {newest}");
                if newest != want {
                    let late = now - changed_at[(id - 1) as usize];
                    assert!(!settled && late <= landed + gap + max_dt + 1e-9, "seed {seed} t {now}: stand {id} shows step {newest}, its step {want} since {late:.2} s ago");
                }
                if settled {
                    assert_eq!((count, newest), (1, want.as_str()), "seed {seed}: stand {id} held still ends on its own step alone");
                }
            }
            out
        };
        for _ in 0..200 {
            let mut at_once = [false; 2];
            for k in 0..2 {
                if rng.below(5) < 2 {
                    let s = rng.below(4) as u16;
                    if s != target[k] {
                        target[k] = s;
                        changed_at[k] = now;
                        at_once[k] = counts[k] >= 1 && counts[k] + 2 <= STATES;
                    }
                }
            }
            p.step(&[slot(1, draw(target[0])), slot(2, draw(target[1]))], now, &|_, _| true);
            counts = check(&mut p, now, &target, &changed_at, at_once, false);
            assert!(p.stats.slots <= p.slot_count());
            now += dts[rng.below(dts.len() as u64) as usize];
        }
        let end = now;
        for t_ in [end, end + 0.5, end + 1.0, end + 2.5, end + 4.5, end + 7.0] {
            p.step(&[slot(1, draw(target[0])), slot(2, draw(target[1]))], t_, &|_, _| true);
        }
        check(&mut p, end + 7.0, &target, &changed_at, [false; 2], true);
        assert_eq!(p.instances(0, 2.0, false, end + 7.0, &candle).len(), 2, "seed {seed}: both stands drawn fine");
    }
}

/// **A newer target replaces one still waiting, also when it is what the stand already
/// shows.** A stand changes A, B, C quickly (C leaves one place in the chain and the join gap
/// has not passed), then D is asked while that gap holds, then the stand is back at C before D
/// could join: D never plays. The newest change stays C's, begun when C joined.
#[test]
fn fine_plants_indep_a_waiting_change_is_dropped_when_the_stand_returns_to_what_it_shows() {
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, timing());
    let newest = |p: &FinePlants, now: f64| -> (u8, f32) {
        let list = p.instances(0, 2.0, false, now, &|_, _| 1.0);
        let m = morph_of(&list[0]);
        (m.count, m.newest().since)
    };
    p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
    p.step(&[slot(1, draw(1))], 1.0, &|_, _| true);
    p.step(&[slot(1, draw(2))], 1.1, &|_, _| true);
    assert_eq!(newest(&p, 1.1), (3, 0.0), "fixture: C joined at once, one place left");
    p.step(&[slot(1, draw(3))], 1.2, &|_, _| true);
    assert_eq!(newest(&p, 1.2).0, 3, "fixture: D waits for the join gap");
    p.step(&[slot(1, draw(2))], 1.3, &|_, _| true);
    for now in [1.9, 2.4] {
        p.step(&[slot(1, draw(2))], now, &|_, _| true);
        let (count, since) = newest(&p, now);
        assert!(count <= 3, "t {now}: no change joined after the stand came back ({count} states)");
        assert!((since - (now - 1.1) as f32).abs() < 1e-4, "t {now}: the newest change is still C's, begun at 1.1 (since {since})");
    }
}

// --- requirement 4: hand-overs -----------------------------------------------------------------

/// **A hand-over reversed part-way goes back from where it is.** A stand comes near (coarse
/// to fine), goes far before the hand-over is done, then comes near again: at each turn its
/// fine share is the same just before and just after the turn, and then moves the new way.
#[test]
fn fine_plants_indep_a_reversed_handover_continues_from_its_current_share() {
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, timing());
    let far2 = |s: &PlantSlot, _: bool| s.stand != 2;
    let list = [slot(1, draw(0)), slot(2, draw(1))];
    p.step(&list, 0.0, &far2);
    p.step(&list, 1.0, &|_, _| true);
    let before = handover(&p, 2, 1.2).expect("coming near");
    assert!(before > 0.0 && before < 1.0, "fixture: part-way at 1.2 ({before})");
    p.step(&list, 1.2, &far2);
    let after = handover(&p, 2, 1.2).expect("still handing back");
    assert!((after - before).abs() < 1e-5, "turning far keeps its share: {before} then {after}");
    let later = handover(&p, 2, 1.3).expect("handing back");
    assert!(later < after, "then it heads back to coarse: {after} then {later}");
    p.step(&list, 1.3, &|_, _| true);
    let again = handover(&p, 2, 1.3).expect("coming near again");
    assert!((again - later).abs() < 1e-5, "turning near keeps its share: {later} then {again}");
    assert!(handover(&p, 2, 1.4).unwrap() > again, "then it heads to fine again");
}

/// **A stand whose model is slotted late hands over from its coarse look when it is first
/// drawn**, not from when it came near. One model a frame may be put (past the first list):
/// two stands come near together, one is drawn fine that frame, the other a frame later; each
/// starts at share 0 (all coarse) on its first frame, and the one waiting has no instance
/// (its coarse cells draw it alone) meanwhile.
#[test]
fn fine_plants_indep_a_stand_slotted_late_hands_over_from_coarse_when_first_drawn() {
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, timing());
    p.set_budget(1, 0.0);
    let near1 = |s: &PlantSlot, _: bool| s.stand == 1;
    let list = [slot(1, draw(0)), slot(2, draw(1)), slot(3, draw(2))];
    p.step(&list, 0.0, &near1);
    p.step(&list, 1.0, &|_, _| true);
    let drawn: Vec<u64> = [2u64, 3].into_iter().filter(|&s| handover(&p, s, 1.0).is_some()).collect();
    assert_eq!(drawn.len(), 1, "fixture: one new model a frame ({drawn:?})");
    let (first, late) = (drawn[0], if drawn[0] == 2 { 3 } else { 2 });
    assert_eq!(handover(&p, first, 1.0), Some(0.0), "drawn fine from its coarse look");
    p.step(&list, 1.25, &|_, _| true);
    assert_eq!(handover(&p, late, 1.25), Some(0.0), "the late stand starts from its coarse look on its first frame");
    let h = handover(&p, late, 1.45).unwrap();
    assert!(h > 0.0 && h < 1.0, "and hands over from then ({h})");
}

// --- requirement 5: glows -----------------------------------------------------------------------

/// Every palette row a cell's colour takes in look `look`: (base, emit) per state.
fn rows_of(b: &Built, look: u8, at: [i32; 3], lo: [i32; 3]) -> Vec<Option<[f32; 3]>> {
    let v = [0, 1, 2].map(|a| (at[a] - lo[a]) as u32);
    let tuple = b.model.levels[0]
        .faces
        .iter()
        .find(|f| cubarium_gpu::fine::word_voxel(f[0]) == v)
        .map(|f| (f[1] & 0xFFF) as usize)
        .unwrap_or_else(|| panic!("no face of the voxel at {at:?}"));
    let first = b.look_row(look, false) as usize + tuple * b.states;
    (0..b.states).map(|s| b.model.palette[first + s].emit).collect()
}

/// **Glowing rows emit as the coarse emitting cells do: a ripe fruit's seams and a lit
/// glowcap lip glow, nothing glows with emission off.** A bloomcrown model of a trunk cell, a
/// fruit plate's body and a seam; a glowcap model of a lip (`p2`) foliage cell and a trunk.
/// Looks are packed as the coarse record packs them (`encode::pack_look`).
#[test]
fn fine_plants_indep_ripe_seams_and_a_lit_lip_emit_and_nothing_does_with_emission_off() {
    use crate::sink::gpu::voxel::encode::pack_look;
    let p2 = model::named_index(P2);
    let fruit = [cell([0, 0, 0], Tag::Trunk, p2), cell([0, 20, 0], Tag::Fruit, 0), cell([2, 20, 0], Tag::Fruit, 1)];
    let (ripe, unripe) = (pack_look(0, 0, false, true) as u8, pack_look(0, 0, false, false) as u8);
    let bloom = |emission: bool| build(Species::Bloomcrown, 0, false, &[Some(&shape_cells(&fruit, 16, false))], 0.125, emission).unwrap();
    let lo = [0, 0, 0];
    let lit = bloom(true);
    assert!(rows_of(&lit, ripe, [2, 20, 0], lo).iter().all(Option::is_some), "a ripe fruit's seam glows");
    assert!(rows_of(&lit, unripe, [2, 20, 0], lo).iter().all(Option::is_none), "an unripe fruit's seam does not");
    for look in [ripe, unripe] {
        assert!(rows_of(&lit, look, [0, 0, 0], lo).iter().all(Option::is_none), "the stem never glows (look {look:#x})");
    }
    let dark = bloom(false);
    for look in [ripe, unripe] {
        for at in [[0, 0, 0], [0, 20, 0], [2, 20, 0]] {
            assert!(rows_of(&dark, look, at, lo).iter().all(Option::is_none), "emission off: nothing glows ({at:?}, look {look:#x})");
        }
    }
    let cap = [cell([0, 0, 0], Tag::Trunk, p2), cell([1, 6, 0], Tag::Foliage(0), p2)];
    let glowcap = |emission: bool| build(Species::Glowcap, 0, false, &[Some(&shape_cells(&cap, 16, false))], 0.125, emission).unwrap();
    let lit = glowcap(true);
    for lip in [1u8, 2] {
        let look = pack_look(0, lip, false, false) as u8;
        assert!(rows_of(&lit, look, [1, 6, 0], lo).iter().all(Option::is_some), "a lit lip (lip {lip}) glows");
        assert!(rows_of(&lit, look, [0, 0, 0], lo).iter().all(Option::is_none), "its stem does not");
    }
    assert!(rows_of(&lit, pack_look(0, 0, false, false) as u8, [1, 6, 0], lo).iter().all(Option::is_none), "no lip: no glow");
    let dark = glowcap(false);
    assert!(rows_of(&dark, pack_look(0, 2, false, false) as u8, [1, 6, 0], lo).iter().all(Option::is_none), "emission off: the lip does not glow");
}

/// **A change is held until its glow has eased** (FINE-GLOW: over `colour_fade_s`, as the
/// stand's coarse cells blend their glow): with the colour's fade longer than the shape's, a
/// stand's ripening (a look change) keeps both states past the shape's fade and lets the old
/// one go only once the colour and glow have eased, so the glow never jumps.
#[test]
fn fine_plants_indep_a_change_is_held_until_its_glow_has_eased() {
    use crate::sink::gpu::voxel::encode::pack_look;
    let t = Timing { fade_s: 1.0, grow_s: 0.2, jitter: 0.0, colour_fade_s: 3.0, centre_out: false, hand_s: 0.4 };
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, t);
    let ripe = FineDraw { look: pack_look(0, 0, false, true) as u8, ..draw(0) };
    let count = |p: &FinePlants, now: f64| morph_of(&p.instances(0, 2.0, false, now, &|_, _| 1.0)[0]).count;
    p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
    p.step(&[slot(1, ripe)], 1.0, &|_, _| true);
    assert_eq!(count(&p, 1.0), 2, "fixture: the ripening plays");
    p.step(&[slot(1, ripe)], 2.6, &|_, _| true);
    assert_eq!(count(&p, 2.6), 2, "past the shape's fade, the colour and glow still easing: both states held");
    p.step(&[slot(1, ripe)], 4.1, &|_, _| true);
    assert_eq!(count(&p, 4.1), 1, "the glow eased: the old state goes");
}

/// **A glowcap's lip is a share of its species' `wood_max`** (more than 0.2 of it), not a
/// fixed wood: with the species' `wood_max` eight times the default, a colony at a quarter
/// of it has its lip and one at 0.15 of it (more wood than the default's whole `wood_max`)
/// is a button without one.
#[test]
fn fine_plants_indep_a_glowcap_lip_is_a_share_of_its_species_wood_max() {
    use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
    use cubarium_voxel_flora::{Command, Flora, FloraConfig};
    let mut world = World::empty(Config { width: 8, height: 8, depth: 8, ..Config::default() });
    for z in 0..8 {
        for x in 0..8 {
            world.apply(VoxelCommand::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    let mut config = FloraConfig::default();
    let default_max = config.species(Species::Glowcap).wood_max;
    config.species_mut(Species::Glowcap).wood_max = 8.0 * default_max;
    let mut flora = Flora::new(config);
    let sc = flora.config().species(Species::Glowcap).clone();
    assert!(flora.apply(&world, Command::Seed { x: 4, z: 4, species: Species::Glowcap, wood: sc.wood_max }));
    let stand = *flora.view().stands.first().expect("the seeded glowcap");
    let lip = |wood: f64| stand::model_inputs_of(flora.view(), &cubarium_voxel_flora::Stand { wood, parcel: sc.propagule_package(), ..stand }, true, None).lip;
    assert_ne!(lip(0.25 * sc.wood_max), colours::Lip::None, "a quarter of wood_max: a lip");
    assert!(0.15 * sc.wood_max > default_max, "fixture: more wood than the default species' whole wood_max");
    assert_eq!(lip(0.15 * sc.wood_max), colours::Lip::None, "0.15 of wood_max: a button");
}

// --- requirement 8: model files ----------------------------------------------------------------

/// A scratch folder removed on drop (also when a test fails).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("fine-plants-indep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An FVX1 model of `cells` (x, y, z, tag byte; material `p2`) in the pack's column form
/// (`scripts/blender/fine_pack.py`): 4 fine voxels a 125 mm world voxel.
fn fvx_columns(cells: &[[i16; 3]], tag: u8) -> Vec<u8> {
    let mut b = b"FVX1".to_vec();
    b.push(0);
    b.extend((0.125f32 / 4.0).to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.push(1);
    b.push(P2.len() as u8);
    b.extend(P2.as_bytes());
    b.push(0);
    b.extend((cells.len() as u32).to_le_bytes());
    for axis in 0..3 {
        let mut prev = 0i16;
        for c in cells {
            b.extend(c[axis].wrapping_sub(prev).to_le_bytes());
            prev = c[axis];
        }
    }
    b.extend(std::iter::repeat_n(0u8, cells.len()));
    b.extend(std::iter::repeat_n(tag, cells.len()));
    b.extend(std::iter::repeat_n(0u8, cells.len()));
    b
}

/// An FVP1 file of `models` (name, FVX1 column bytes), each its own zstd frame.
fn fvp(models: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let frames: Vec<Vec<u8>> = models.iter().map(|(_, b)| zstd::bulk::compress(b, 3).unwrap()).collect();
    let mut out = b"FVP1".to_vec();
    out.extend((models.len() as u32).to_le_bytes());
    let mut at = 8 + models.iter().map(|(n, _)| 1 + n.len() + 12).sum::<usize>();
    for ((name, raw), frame) in models.iter().zip(&frames) {
        out.push(name.len() as u8);
        out.extend(name.as_bytes());
        for v in [at, frame.len(), raw.len()] {
            out.extend((v as u32).to_le_bytes());
        }
        at += frame.len();
    }
    frames.iter().for_each(|f| out.extend(f));
    out
}

/// **A missing or damaged model file leaves its stands on their coarse look, without a
/// crash.** The siphonreed's file holds a good first model and a second whose bytes are cut
/// off; the glowcap has no file; the bloomcrown's is not a pack. The species with a missing or
/// unreadable file are refused; a near stand of the damaged model is never drawn fine (its
/// coarse cells draw it) while a stand of the good model is.
#[test]
fn fine_plants_indep_a_missing_or_damaged_file_leaves_stands_coarse_without_a_crash() {
    let dir = Scratch::new("damaged");
    let column: Vec<[i16; 3]> = (0..8).map(|y| [1, y, 1]).collect();
    let good = fvp(&[("s00-v0-k0", fvx_columns(&column, Tag::Trunk.to_byte())), ("s01-v0-k0", fvx_columns(&column[..4], Tag::Trunk.to_byte()))]);
    // Cut inside the second model's frame.
    let cut = good.len() - 6;
    std::fs::write(dir.0.join("siphonreed.fvp"), &good[..cut]).unwrap();
    std::fs::write(dir.0.join("bloomcrown.fvp"), b"FVX1 this is not a pack of models at all").unwrap();
    let source = Source::new(&dir.0, 0.125, true);
    assert!(source.has(Species::Siphonreed).is_ok(), "fixture: its first model reads");
    assert!(source.has(Species::Glowcap).is_err(), "a missing file is refused");
    assert!(source.has(Species::Bloomcrown).is_err(), "a file that is not a pack is refused");
    let mut p = FinePlants::new(Arc::new(source), 4, 0, 64, timing());
    let list = [slot(1, draw(0)), slot(2, draw(1))];
    for now in [0.0, 0.5, 1.0] {
        p.step(&list, now, &|_, _| true);
        assert!(handover(&p, 1, now).is_some(), "t {now}: the good model's stand is drawn fine");
        assert!(handover(&p, 2, now).is_none(), "t {now}: the damaged model's stand stays coarse");
    }
    assert!(p.stats.failed >= 1, "the damaged model is known as failed: {:?}", p.stats);
}

/// **A stand whose next model cannot be built goes back to its coarse look** rather than
/// keeping a stale fine model: the coarse path draws its new step, so the fine one must not
/// stay on the old step at full strength. Its first model is good, the next one's file is
/// damaged; once the stand grows to it, within a hand-over's time (and a frame) it is no longer
/// drawn fine at full share.
#[test]
fn fine_plants_indep_a_stand_whose_next_model_cannot_be_built_goes_back_to_coarse() {
    let dir = Scratch::new("stale");
    let column: Vec<[i16; 3]> = (0..8).map(|y| [1, y, 1]).collect();
    let good = fvp(&[("s00-v0-k0", fvx_columns(&column, Tag::Trunk.to_byte())), ("s01-v0-k0", fvx_columns(&column[..4], Tag::Trunk.to_byte()))]);
    std::fs::write(dir.0.join("siphonreed.fvp"), &good[..good.len() - 6]).unwrap();
    let mut p = FinePlants::new(Arc::new(Source::new(&dir.0, 0.125, true)), 4, 0, 64, timing());
    p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
    assert_eq!(handover(&p, 1, 0.0), Some(1.0), "fixture: drawn fine on its good model");
    let hand = f64::from(timing().hand_s);
    for now in [1.0, 1.1, 1.0 + hand + 0.1] {
        p.step(&[slot(1, draw(1))], now, &|_, _| true);
    }
    let now = 1.0 + hand + 0.1;
    let h = handover(&p, 1, now);
    assert!(h.is_none_or(|h| h < 1.0), "its coarse look draws its new step: still fine at full share ({h:?}) on the old model");
}

/// **The tracked model files hold the workshop bake cell for cell**: every model of every
/// species' `.fvp` reads back as its `.fvx` in the bake (same names, voxel size, grid,
/// materials and cells in order). Reads the main checkout's ignored bake folder
/// (`CUBARIUM_FINE_BAKE_DIR`, default `art/gen/runs/fine-plants-2026-12-07/models` of the
/// checkout), so it is run by hand: `--ignored`.
#[test]
#[ignore = "reads the workshop bake under the main checkout's art/ (not in git)"]
fn fine_plants_indep_tracked_packs_hold_the_workshop_bake_cell_for_cell() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bake = std::env::var_os("CUBARIUM_FINE_BAKE_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("art/gen/runs/fine-plants-2026-12-07/models"));
    assert!(bake.is_dir(), "no bake at {}", bake.display());
    let config = FineConfig::default();
    for name in &config.plants {
        let pack = super::super::fine::FinePack::open(&root.join(&config.plants_dir).join(format!("{name}.fvp"))).unwrap();
        let mut packed: Vec<String> = pack.names().map(str::to_string).collect();
        packed.sort();
        let mut baked: Vec<String> = std::fs::read_dir(bake.join(name))
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok()?.strip_suffix(".fvx").map(str::to_string))
            .collect();
        baked.sort();
        assert_eq!(packed, baked, "{name}: the pack names every baked model and no other");
        for m in &baked {
            let (a, b) = (super::super::fine::read_fvx(&bake.join(name).join(format!("{m}.fvx"))).unwrap(), pack.read(m).unwrap());
            assert_eq!((a.voxel_m, a.per_world(), a.materials()), (b.voxel_m, b.per_world(), b.materials()), "{name} {m}");
            let cells = |f: &super::super::fine::Fvx| f.cells.iter().map(|c| (c.p(), c.material(), c.tag())).collect::<Vec<_>>();
            assert!(cells(&a) == cells(&b), "{name} {m}: the cells differ");
        }
    }
}

// --- requirement 9: the cache gives room back --------------------------------------------------

/// **Slots and bytes stay bounded when many distinct models pass through.** Stands of 120
/// distinct models (each a 24 x 24 plate with a column of its own height) come near three at
/// a time and go (each shrinking out), with 1 MiB of built models kept and 12 slots (room
/// for the stands and their changes). Every frame: no more slots than
/// the pass has; the models kept are within the cache unless the slotted ones alone exceed it;
/// and the device, as the puts leave it (a slot let go is put an empty model), holds exactly
/// the slotted models' bytes.
#[test]
fn fine_plants_indep_many_distinct_models_keep_slots_and_bytes_bounded() {
    let builder: Builder = Arc::new(|k: &Key| {
        let sides: Vec<Option<Cells>> = steps_of(k)
            .iter()
            .map(|s| {
                s.map(|s| {
                    let mut v: Vec<ModelCell> = (0..24).flat_map(|x| (0..24).map(move |z| cell([x, 0, z], Tag::Trunk, 0))).collect();
                    v.extend((1..=i32::from(s) % 40 + 1).map(|y| cell([i32::from(s) % 24, y, 0], Tag::Trunk, 0)));
                    shape_cells(&v, 16, false)
                })
            })
            .collect();
        let sides: Vec<Option<&Cells>> = sides.iter().map(Option::as_ref).collect();
        build(Species::Siphonreed, 0, false, &sides, 0.125, false)
    });
    let cache = 1usize << 20;
    let mut p = FinePlants::with_builder(builder, 12, 0, 1, timing());
    let mut device: FxHashMap<usize, usize> = FxHashMap::default();
    let mut most_kept = 0usize;
    let mut biggest = 0usize;
    let mut passed = 0usize;
    for f in 0..80u64 {
        // Frames further apart than a change lasts, so the stands gone have shrunk out.
        let now = f as f64 * 2.5;
        let list: Vec<PlantSlot> = (0..3u64).map(|k| slot(10 + 3 * f + k, draw(((3 * f + k) % 120) as u16))).collect();
        p.step(&list, now, &|_, _| true);
        for (s, m) in p.puts(false) {
            let bytes = m.bytes() + m.palette.len() * 32;
            biggest = biggest.max(bytes);
            passed += bytes;
            device.insert(s, bytes);
        }
        let s = p.stats;
        assert!(s.slots <= p.slot_count(), "frame {f}: {} slots of {}", s.slots, p.slot_count());
        assert!(s.kept_bytes <= cache.max(s.slot_bytes), "frame {f}: {} bytes kept, cache {cache}, slotted {}", s.kept_bytes, s.slot_bytes);
        assert_eq!(device.values().sum::<usize>(), s.slot_bytes, "frame {f}: the device holds the slotted models alone");
        most_kept = most_kept.max(s.kept_bytes);
    }
    assert!(passed > 4 * cache, "fixture: far more model bytes passed through ({passed}) than the cache holds");
    assert!(most_kept <= cache.max(p.slot_count() * biggest), "kept at most {most_kept} bytes");
}

/// A full model list replaced the device slots while plant drawing was skipped.
/// By the next upload, one stand stayed, one left and one joined.
#[test]
fn fine_plants_indep_after_a_reset_only_current_models_are_owed_once() {
    let mut p = FinePlants::with_builder(column_builder(), 3, 0, 1, Timing { hand_s: 0.0, ..timing() });
    let rows = [slot(1, draw(1)), slot(2, draw(2)), slot(3, draw(3))];
    p.step_selected(&rows, 0., &[true, true, false]);
    assert_eq!(p.puts(false).len(), 2);

    p.reset_uploads();
    p.step_selected(&rows, 1., &[true, false, true]);
    p.step_selected(&rows, 2., &[true, false, true]);
    let puts = p.puts(false);
    assert_eq!(puts.len(), 2, "no empty slot from the previous list");
    let drawn = p.instances(0, 2., false, 2., &|_, _| 1.);
    assert_eq!(drawn.iter().map(stand_of).collect::<Vec<_>>(), [1, 3]);
    for i in &drawn {
        let (_, model) = puts.iter().find(|(s, _)| *s == i.model).expect("each occupied slot restored");
        assert_eq!(model.name, stand_of(i).to_string());
    }
    assert!(p.puts(false).is_empty());
}

/// The device still has model 1. Two stands now need model 3 in that slot.
/// Neither may draw the stale model, and model 2 must be unaffected.
#[test]
fn fine_plants_indep_a_refused_replacement_stays_coarse_until_its_shared_model_uploads() {
    let mut p = FinePlants::with_builder(column_builder(), 2, 0, 1, Timing { hand_s: 0.0, ..timing() });
    let rows = [slot(1, draw(1)), slot(2, draw(2)), slot(3, draw(3)), slot(4, draw(3))];
    p.step_selected(&rows, 0., &[true, true, false, false]);
    let first = p.puts(false);
    let old = first.iter().find(|(_, m)| m.name == "1").unwrap().0;
    let kept = first.iter().find(|(_, m)| m.name == "2").unwrap().0;
    let near = [false, true, true, true];
    p.step_selected(&rows, 1., &[false, true, false, false]);
    p.step_selected(&rows, 2., &near);
    let replacement = p.puts(false);
    assert_eq!(replacement.len(), 1);
    assert_eq!((replacement[0].0, replacement[0].1.name.as_str()), (old, "3"));
    p.put_failed(old);

    let drawn = |p: &FinePlants, now| {
        // The pass has other models before its plant slots.
        let first_plant = 7;
        p.instances(first_plant, 2., false, now, &|_, _| 1.).iter()
            .map(|i| (stand_of(i), i.model - first_plant)).collect::<Vec<_>>()
    };
    assert_eq!(drawn(&p, 2.), [(2, kept)]);
    for frame in 1..=64 {
        let now = 2. + f64::from(frame);
        p.step_selected(&rows, now, &near);
        let retry = p.puts(false);
        if retry.is_empty() {
            assert_eq!(drawn(&p, now), [(2, kept)]);
            continue;
        }
        assert_eq!(retry.len(), 1);
        assert_eq!((retry[0].0, retry[0].1.name.as_str()), (old, "3"));
        assert_eq!(drawn(&p, now), [(2, kept), (3, old), (4, old)]);
        p.step_selected(&rows, now + 1., &near);
        assert!(p.puts(false).is_empty(), "a successful upload needs no acknowledgement");
        return;
    }
    panic!("the unchanged model never retried");
}

/// The same shrink model serves both stands. While its upload is refused,
/// one comes back and inherits the other's tip. Neither clock should restart.
#[test]
fn fine_plants_indep_a_refused_fade_retries_with_the_returning_stands_current_tip_and_age() {
    let mut p = FinePlants::with_builder(column_builder(), 2, 0, 1, timing());
    let a = slot(1, draw(2));
    let b = slot(2, draw(2));
    p.step_selected(&[a, b], 0., &[true; 2]);
    let original = p.puts(false)[0].0;
    p.step_selected(&[], 1., &[]);
    let puts = p.puts(false);
    let shrink = puts.iter().find(|(_, m)| m.name == "2,-").unwrap().0;
    p.put_failed(shrink);
    assert!(p.instances(7, 2., false, 1., &|_, _| 1.).is_empty());

    let back = PlantSlot { plant: b.plant, ..a };
    p.step_selected(&[back], 1.25, &[true]);
    // Releasing the old model makes room for an immediate retry.
    let retry = p.puts(false);
    assert!(retry.iter().any(|(s, m)| *s == original && m.levels.is_empty()));
    assert!(retry.iter().any(|(s, m)| *s == shrink && m.name == "2,-"));
    let drawn = p.instances(7, 2., false, 1.5, &|_, _| 1.);
    assert_eq!(drawn.len(), 2);
    for (id, tip, age) in [(a.stand, Some(b.plant), 0.25), (b.stand, None, 0.5)] {
        let i = drawn.iter().find(|i| stand_of(i) == id).unwrap();
        let FinePlace::Grown { plant, morph, .. } = i.place else { unreachable!() };
        assert_eq!((i.model, plant, morph.newest().since), (7 + shrink, tip, age));
    }

    p.step_observed(3., &[true]);
    let drawn = p.instances(7, 2., false, 3., &|_, _| 1.);
    assert_eq!(drawn.len(), 1);
    assert_eq!((stand_of(&drawn[0]), morph_of(&drawn[0]).newest().since), (a.stand, 1.75));
}

/// A row without a fine draw can return unchanged before its disappearance
/// model arrives. The pending build must neither steal the tip nor start a fade.
#[test]
fn fine_plants_indep_a_late_shrink_cannot_unbind_a_restored_row() {
    let mut p = FinePlants::with_builder(column_builder(), 1, 0, 1, timing());
    let a = slot(1, draw(2));
    p.step_selected(&[a], 0., &[true]);
    let original = p.puts(false)[0].0;

    // Drive the builder's channels directly so completion falls on a known picture.
    let (jobs, requests) = mpsc::channel();
    let (results, done) = mpsc::channel();
    p.threads = 1;
    p.jobs = Some(jobs);
    p.done = Some(done);
    p.step_selected(&[PlantSlot { fine: None, ..a }], 1., &[false]);
    let shrink = requests.try_recv().unwrap();
    assert_eq!(steps_of(&shrink), [Some(2), None]);
    let shown = |p: &FinePlants, now| {
        let drawn = p.instances(0, 2., false, now, &|_, _| 1.);
        assert_eq!(drawn.len(), 1);
        let FinePlace::Grown { plant, morph, .. } = drawn[0].place else { unreachable!() };
        (drawn[0].model, plant, morph.count, morph.handover)
    };
    assert_eq!(shown(&p, 1.), (original, None, 1, 1.));
    p.step_selected(&[a], 1.25, &[true]);
    assert_eq!(shown(&p, 1.25), (original, Some(a.plant), 1, 1.));
    results.send((shrink, column_builder()(&shrink))).unwrap();
    for now in [1.5, 4.] {
        p.step_observed(now, &[true]);
        assert_eq!(shown(&p, now), (original, Some(a.plant), 1, 1.));
        assert!(p.puts(false).is_empty());
    }
}

/// One of two neighbours moves and the other disappears. Only the picture
/// we step can give their tips to new owners, even after a different match.
#[test]
fn fine_plants_indep_only_the_stepped_picture_reassigns_tips_at_a_shared_root() {
    let mut p = FinePlants::with_builder(column_builder(), 4, 0, 1, timing());
    let row = |id, x, plant| PlantSlot { root: [x, 1, 0], plant, ..slot(id, draw(1)) };
    let a = row(1, 3, 0);
    let b = row(2, 3, 1);
    p.step_selected(&[a, b], 0., &[true; 2]);

    // The skipped picture would lose 2. The actual picture loses 1 and
    // moves 2 onto its tip. Both new rows precede the old shared root.
    let skipped = Arc::new(vec![a, row(3, 3, 1)]);
    drop(p.match_rows(&skipped));
    let rows = Arc::new(vec![row(3, 1, 1), row(2, 2, 0)]);
    let matched = Box::new(p.match_rows(&rows));
    p.observe_matched(&rows, 1., Some(matched));
    let held = [0, 1].map(p.fine_lookup());
    assert_eq!(held, [false, true]);
    p.step_observed(1., &held);
    let shown = |p: &FinePlants, now| {
        p.instances(0, 2., false, now, &|_, _| 1.).iter().map(|i| {
            let FinePlace::Grown { root, plant, morph, .. } = i.place else { unreachable!() };
            (morph.id, root[0], plant, morph.count)
        }).collect::<Vec<_>>()
    };
    let gone = (1, 3., None, 2);
    let moved = (2, 2., Some(0), 1);
    assert_eq!(shown(&p, 1.), [gone, moved]);

    // The camera comes closer. Stand 3 has already been growing offscreen
    // for the same quarter second that 1 has been shrinking.
    p.step_observed(1.25, &[true; 2]);
    assert_eq!(shown(&p, 1.25), [gone, moved, (3, 1., Some(1), 2)]);
    let drawn = p.instances(0, 2., false, 1.25, &|_, _| 1.);
    assert_eq!([0, 2].map(|i| morph_of(&drawn[i]).newest().since), [0.25; 2]);
}

/// The old stand is still shrinking when its tips index goes to another plant.
/// If it comes back, it must take the new index from the live row.
#[test]
fn fine_plants_indep_a_fading_stand_releases_its_tips_until_it_returns() {
    let mut p = FinePlants::with_builder(column_builder(), 4, 0, 1, timing());
    let a = slot(1, draw(1));
    let b = slot(2, draw(2));
    let tips = |p: &FinePlants, now| {
        p.instances(0, 2., false, now, &|_, _| 1.).iter().map(|i| {
            let FinePlace::Grown { plant, .. } = i.place else { panic!("expected a plant") };
            (stand_of(i), plant)
        }).collect::<Vec<_>>()
    };
    p.step(&[a, b], 0., &|_, _| true);
    assert_eq!(tips(&p, 0.), [(1, Some(1)), (2, Some(2))]);
    p.step(&[b], 1., &|_, _| true);
    assert_eq!(tips(&p, 1.), [(1, None), (2, Some(2))]);
    let b = PlantSlot { plant: a.plant, ..b };
    p.step(&[b], 1.25, &|_, _| true);
    assert_eq!(tips(&p, 1.25), [(1, None), (2, Some(1))]);
    p.step(&[PlantSlot { plant: 7, ..a }, b], 1.5, &|_, _| true);
    assert_eq!(tips(&p, 1.5), [(1, Some(7)), (2, Some(1))]);
}

/// **A stand gone while every slot is in use still shrinks out and gives its slot back.**
/// Two slots, two stands drawn fine; one stand goes (it died: the coarse world no longer has
/// it). Within a change's length (and a frame) it is no longer drawn, and a stand that comes
/// later can then be drawn fine in the slot it left. Its own slot is what it gives up, so a
/// full set of slots must not hold a gone plant on screen.
#[test]
fn fine_plants_indep_a_stand_gone_while_every_slot_is_taken_still_shrinks_out() {
    let mut p = FinePlants::with_builder(column_builder(), 2, 0, 64, timing());
    let landed = timing().landed();
    p.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0, &|_, _| true);
    assert!(handover(&p, 1, 0.0).is_some() && handover(&p, 2, 0.0).is_some(), "fixture: both drawn fine, every slot taken");
    let end = 1.0 + landed + 0.1;
    for now in [1.0, 1.5, 2.0, end] {
        p.step(&[slot(1, draw(0))], now, &|_, _| true);
    }
    assert!(handover(&p, 2, end).is_none(), "the gone stand is still drawn {:.1} s after it went", end - 1.0);
    for now in [end + 0.1, end + 0.2] {
        p.step(&[slot(1, draw(0)), slot(3, draw(2))], now, &|_, _| true);
    }
    assert!(handover(&p, 3, end + 0.2).is_some(), "a later stand is drawn fine in the slot the gone one left");
}

/// Three stands share the only model. One dies while a second goes out of
/// view, then turns back partway. Both still need the old model as they fade.
#[test]
fn fine_growth_indep_a_returning_stand_keeps_its_share_until_the_last_owner_can_grow() {
    let mut p = FinePlants::with_builder(column_builder(), 1, 0, 1, Timing { hand_s: 0.5, ..timing() });
    let rows = [slot(1, draw(0)), slot(2, draw(0)), slot(3, draw(0))];
    p.step_selected(&rows, 0., &[true; 3]);
    assert_eq!(p.puts(false)[0].1.name, "0");
    let living = [rows[1], slot(3, draw(1))];
    for (now, near, shares) in [
        (1., false, vec![(1, 1.), (2, 1.), (3, 1.)]),
        (1.25, true, vec![(1, 0.5), (2, 0.5), (3, 1.)]),
        (1.5, true, vec![(2, 0.75), (3, 1.)]),
        (1.75, false, vec![(2, 1.), (3, 1.)]),
    ] {
        p.step_selected(&living, now, &[near, true]);
        assert!(p.puts(false).is_empty(), "a shared model was replaced at {now}");
        let drawn = p.instances(0, 2., false, now, &|_, _| 1.);
        let got: Vec<_> = drawn.iter().map(|i| (stand_of(i), morph_of(i).handover)).collect();
        assert_eq!(got, shares, "at {now}");
    }

    p.step_selected(&living, 2.25, &[false, true]);
    let puts = p.puts(false);
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].1.name, "0,1");
    let drawn = p.instances(0, 2., false, 2.5, &|_, _| 1.);
    assert_eq!(drawn.len(), 1);
    assert_eq!((stand_of(&drawn[0]), morph_of(&drawn[0]).newest().since), (3, 0.25));
}

/// Two changes a second apart with two-second fades. At t=3 the second
/// change is halfway through, even though the first has just finished.
#[test]
fn fine_growth_indep_finishing_one_change_keeps_the_next_visible_and_on_time() {
    let mut p = FinePlants::with_builder(column_builder(), 4, 0, 1, timing());
    for (now, step) in [(0., 0), (1., 1), (2., 2), (3., 2), (4., 2)] {
        p.step_selected(&[slot(7, draw(step))], now, &[true]);
        let models = p.puts(true);
        let drawn = p.instances(0, 2., false, now, &|_, _| 1.);
        assert_eq!(drawn.len(), 1, "stand vanished at {now}");
        let m = morph_of(&drawn[0]);
        let (_, model) = models.iter().find(|(s, _)| *s == drawn[0].model).unwrap();
        let newest = m.newest();
        assert_eq!(model.name.split(',').nth(newest.model_state as usize).unwrap(), step.to_string());
        if now == 3. {
            assert_eq!((newest.since, newest.weight), (1., 0.5));
        } else if now == 4. {
            assert_eq!(newest.weight, 1.);
        }
    }
}

// --- requirement 1: near stands only ----------------------------------------------------------

/// **Only a stand whose fine level would show is near.** A stand under a 45-degree camera
/// framing more and more of the world: near while close, far once its voxels are small, the
/// switch happening once (never near again further out); a stand drawn fine stays near a
/// little longer than one that is not (the levels' hysteresis), never the other way; a stand
/// out of view is never near however close the camera is.
#[test]
fn fine_plants_indep_only_stands_whose_fine_level_would_show_are_near() {
    use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
    let size = (320u32, 180u32);
    let stand = PlantSlot { root: [32, 1, 32], ..slot(1, draw(2)) };
    let near_at = |across: f32, fine_now: bool, s: &PlantSlot| {
        let view = CoreCamera::framing([32.5, 2.0, 32.5], 30.0, 45.0, 35.0, across, size).view(size);
        let rule = crate::sink::gpu::voxel::plant_near_rule(&view, size, 2.0, 16, (64.0, 64.0, false));
        rule(s, fine_now)
    };
    let acrosses: Vec<f32> = (0..40).map(|k| 4.0 * 1.25f32.powi(k)).collect();
    let plain: Vec<bool> = acrosses.iter().map(|&a| near_at(a, false, &stand)).collect();
    let fine: Vec<bool> = acrosses.iter().map(|&a| near_at(a, true, &stand)).collect();
    assert!(plain[0], "close up the stand is near");
    assert!(!fine[acrosses.len() - 1], "framing {} voxels the stand is far", acrosses[acrosses.len() - 1]);
    let switch = plain.iter().position(|n| !n).unwrap();
    assert!(plain[switch..].iter().all(|n| !n), "once far, far further out: {plain:?}");
    assert!(plain.iter().zip(&fine).all(|(p, f)| !p || *f), "near when not fine implies near when fine");
    assert!(plain.iter().zip(&fine).any(|(p, f)| !p && *f), "a band where only a stand already fine stays near");
    let away = PlantSlot { root: [2, 1, 2], ..stand };
    assert!(!near_at(4.0, false, &away) && !near_at(4.0, true, &away), "a stand out of view is never near");
}

// --- PLANT-CAP: the fine budget over frames ----------------------------------------------------

/// One app frame of the PLANT-CAP wiring (`sink/gpu/voxel.rs`): each stand takes `copies_in_view`
/// entries (NEAREST-COPY: the app gives each one, its nearest copy's); the budget picks the
/// stands drawn fine; the plants step. Returns each stand's `fine_now` after the step.
fn plant_cap_frame(p: &mut FinePlants, list: &[PlantSlot], now: f64, d2: &dyn Fn(u64) -> f32, copies_in_view: &dyn Fn(u64) -> u32, budget: u32) -> Vec<bool> {
    let copies = |s: &PlantSlot| copies_in_view(s.stand);
    let fine = crate::sink::gpu::voxel::plant_fine_budget(list, &|_, _| true, &|id| p.fine_now(id), &|s| d2(s.stand), &copies, budget);
    p.step(list, now, &|s, _| fine.contains(&s.stand));
    list.iter().map(|s| p.fine_now(s.stand)).collect()
}

/// **A stand at the fine budget's edge settles under a still camera** (PLANT-CAP requirement
/// 3: stands at the edge of the budget do not flicker frame to frame). Two near stands, the
/// camera still: stand 1 nearest with 2 copies in view, stand 2 behind it with 3; a budget of 4
/// entries holds either alone, not both. Stand 1 is fine every frame; after a settling second,
/// stand 2 stays fine or stays coarse: it does not switch back and forth while nothing moves.
#[test]
fn plant_cap_indep_a_stand_at_the_budgets_edge_settles_under_a_still_camera() {
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, timing());
    let list = [slot(1, draw(0)), slot(2, draw(1))];
    let d2 = |id: u64| if id == 1 { 1.0 } else { 4.0 };
    let copies = |id: u64| if id == 1 { 2 } else { 3 };
    let dt = 1.0 / 60.0;
    let states: Vec<Vec<bool>> = (0..300).map(|i| plant_cap_frame(&mut p, &list, f64::from(i) * dt, &d2, &copies, 4)).collect();
    assert!(states.iter().all(|s| s[0]), "the nearest stand, which fits alone, is fine every frame");
    let flips: Vec<usize> = (61..states.len()).filter(|&i| states[i][1] != states[i - 1][1]).collect();
    assert!(flips.is_empty(), "camera still: stand 2 switched between fine and coarse {} times in 4 s (frames {:?}...)", flips.len(), &flips[..flips.len().min(8)]);
}

/// **Stands at the budget's edge hold while the camera wobbles, and one leaving the budget
/// hands back eased** (PLANT-CAP requirement 3). Room for one stand; two stands whose squared
/// distances trade places every frame by two hundredths (a wobbling camera): exactly one is
/// fine each frame and it never changes. Then the camera moves on, the other stand far nearer:
/// it comes in, and the stand that was fine hands back over frames (a share between fine and
/// coarse on some frame, never rising) before it is let go, never dropped at once.
#[test]
fn plant_cap_indep_stands_at_the_budgets_edge_hold_under_a_wobble_and_hand_back_eased() {
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, timing());
    let list = [slot(1, draw(0)), slot(2, draw(1))];
    let dt = 1.0 / 60.0;
    let mut states = Vec::new();
    for i in 0..120 {
        let w: f32 = if i % 2 == 0 { 1.02 } else { 0.98 };
        let d2 = move |id: u64| if id == 1 { 100.0 * w } else { 100.0 * (2.0 - w) };
        states.push(plant_cap_frame(&mut p, &list, f64::from(i) * dt, &d2, &|_| 1, 1));
    }
    assert!(states.iter().all(|s| s.iter().filter(|&&f| f).count() == 1), "room for one: one stand fine each frame");
    let flips = states.windows(2).filter(|w| w[0] != w[1]).count();
    assert_eq!(flips, 0, "a wobble of two hundredths switched the fine stand {flips} times in 2 s");
    let (kept, other) = if states[0][0] { (1u64, 2u64) } else { (2, 1) };
    let d2 = move |id: u64| if id == kept { 1600.0 } else { 25.0 };
    let mut shares = Vec::new();
    for i in 120..180 {
        let now = f64::from(i) * dt;
        plant_cap_frame(&mut p, &list, now, &d2, &|_| 1, 1);
        shares.push(handover(&p, kept, now));
    }
    assert!(p.fine_now(other) && !p.fine_now(kept), "the nearer stand takes the room");
    assert!(shares.iter().flatten().any(|&h| h > 0.0 && h < 1.0), "the stand leaving the budget hands back over frames: {shares:?}");
    let held: Vec<f32> = shares.iter().map_while(|h| *h).collect();
    assert!(held.windows(2).all(|w| w[1] <= w[0] + 1e-6), "handing back, its fine share never rises: {held:?}");
    assert!(shares.last().unwrap().is_none(), "and it is let go once handed back");
}

// --- LANTERNBERRY-FINE (independent pass): ripe lanterns glow on the fine model --------------
//
// Wrysk, 2026-12-08: lanternberry is drawn from its fine model near the camera. Its lanterns are
// the model's `Accent` cells of the `WARM` material (the inside seen through each bell's mouth).
// As on the 125 mm model, the ripe flag is the stand's accent bit: a ripe lantern glows
// `LANTERN_RIPE` (here over the whole fine cell), an unripe one shows the unripe colour, no glow.
// No other lanternberry cell glows, and other species' warm accents keep their own rules.

/// The palette rows (one a state) a voxel's colour tuple takes in look `look` with its accents
/// shown or not (the lanternberry's ripe flag).
fn lanternberry_fine_indep_rows(b: &Built, look: u8, accent: bool, tuple: usize) -> &[Colour] {
    let first = b.look_row(look, accent) as usize + tuple * b.states;
    &b.model.palette[first..first + b.states]
}

/// The colour tuple of the level-0 voxel at `at` (fine coordinates; `lo` the model's lowest
/// corner).
fn lanternberry_fine_indep_tuple(b: &Built, at: [i32; 3], lo: [i32; 3]) -> usize {
    let v = [0, 1, 2].map(|a| (at[a] - lo[a]) as u32);
    b.model.levels[0]
        .faces
        .iter()
        .find(|f| cubarium_gpu::fine::word_voxel(f[0]) == v)
        .map(|f| (f[1] & 0xFFF) as usize)
        .unwrap_or_else(|| panic!("no face of the voxel at {at:?}"))
}

fn lanternberry_fine_indep_close(a: [f32; 3], b: [f32; 3]) -> bool {
    // Both sides are the same sRGB value decoded once: only float rounding separates them.
    (0..3).all(|k| (a[k] - b[k]).abs() <= 1e-5)
}

/// The ripe lantern glow, in the linear light the palette holds.
fn lanternberry_fine_indep_lantern_glow() -> [f32; 3] {
    srgb_linear(colours::LANTERN_RIPE)
}

/// **Requirements 1 to 3 on a hand-built lanternberry**: a violet stem, a `p1` leaf, a plum
/// shell, a warm accent (the lantern) and a magenta accent (a seam), each a lone voxel so each
/// shows faces. At every wilt level: with the accent shown (ripe) the lantern's row emits the
/// ripe lantern glow; with it hidden (unripe) it emits nothing and its base is the species'
/// unripe accent colour (not its ripe one); no other cell ever emits; with emission off nothing
/// does. Catches: the lantern left out of the fine glow filter (a marked glow dropped on the fine
/// model), a glow that ignores ripeness, and a glow leaking onto the shell, seams or stems.
#[test]
fn lanternberry_fine_indep_ripe_lanterns_glow_whole_and_nothing_else_does() {
    use crate::sink::gpu::voxel::encode::pack_look;
    let sp = Species::Lanternberry;
    let (stem, leaf, shell, lantern, seam) = ([0, 0, 0], [2, 3, 0], [0, 6, 2], [2, 7, 2], [4, 7, 2]);
    let list = [
        cell(stem, Tag::Trunk, model::named_index("violet")),
        cell(leaf, Tag::Foliage(0), model::named_index("p1")),
        cell(shell, Tag::Trunk, model::named_index("plum")),
        cell(lantern, Tag::Accent, model::WARM),
        cell(seam, Tag::Accent, model::MAGENTA),
    ];
    let shape = shape_cells(&list, 16, false);
    let lo = [0, 0, 0];
    let lantern_band = shape.cells.iter().find(|c| c.0 == lantern).expect("the lantern cell").1.band;
    let unripe = srgb_linear(colours::plant(sp, Tag::Accent, model::WARM, lantern_band, false).body);
    let ripe_body = srgb_linear(colours::plant(sp, Tag::Accent, model::WARM, lantern_band, true).body);
    assert!(!lanternberry_fine_indep_close(unripe, ripe_body), "fixture: the species' ripe and unripe accents differ");
    let glow = lanternberry_fine_indep_lantern_glow();

    let lit = build(sp, 0, false, &[Some(&shape)], 0.125, true).unwrap();
    let dark = build(sp, 0, false, &[Some(&shape)], 0.125, false).unwrap();
    for wilt in 0..model::WILT_LEVELS {
        let look = pack_look(wilt, 0, false, false) as u8;
        let t = lanternberry_fine_indep_tuple(&lit, lantern, lo);
        for row in lanternberry_fine_indep_rows(&lit, look, true, t) {
            let e = row.emit.unwrap_or_else(|| panic!("wilt {wilt}: a ripe lantern glows"));
            assert!(lanternberry_fine_indep_close(e, glow), "wilt {wilt}: the ripe lantern glow ({e:?} vs {glow:?})");
        }
        for row in lanternberry_fine_indep_rows(&lit, look, false, t) {
            assert!(row.emit.is_none(), "wilt {wilt}: an unripe lantern does not glow ({:?})", row.emit);
            if wilt == 0 {
                assert!(lanternberry_fine_indep_close(row.base, unripe), "an unripe lantern shows the unripe colour ({:?} vs {unripe:?})", row.base);
            }
        }
        for (name, at) in [("stem", stem), ("leaf", leaf), ("plum shell", shell), ("magenta seam", seam)] {
            let t = lanternberry_fine_indep_tuple(&lit, at, lo);
            for accent in [false, true] {
                assert!(
                    lanternberry_fine_indep_rows(&lit, look, accent, t).iter().all(|r| r.emit.is_none()),
                    "wilt {wilt}, ripe {accent}: the {name} never glows"
                );
            }
        }
        for at in [stem, leaf, shell, lantern, seam] {
            let t = lanternberry_fine_indep_tuple(&dark, at, lo);
            for accent in [false, true] {
                assert!(lanternberry_fine_indep_rows(&dark, look, accent, t).iter().all(|r| r.emit.is_none()), "emission off: nothing glows ({at:?}, ripe {accent})");
            }
        }
    }
}

/// **Requirement 4: other species' warm accents (and a bloomcrown's ripe fruit) follow their
/// own rules as before.** A model of a stem, a warm accent and a fruit plate's body for each of
/// four other species; in every look (lip, ripe crop) and accent state, a warm accent emits
/// exactly when its species' own emission for it (`colours::plant_emission`, the coarse rule)
/// glows over the whole cell, in that colour; a ripe bloomcrown plate's body (not a seam) never
/// glows. Catches a fine glow filter widened past the lantern (every marked glow lit whole).
#[test]
fn lanternberry_fine_indep_other_species_warm_accents_follow_their_own_rules() {
    use crate::sink::gpu::voxel::encode::pack_look;
    let (stem, warm, body) = ([0, 0, 0], [2, 5, 0], [0, 20, 0]);
    let lo = [0, 0, 0];
    for sp in [Species::Bloomcrown, Species::Glowcap, Species::Siphonreed, Species::Umbrellafrond] {
        let list = [cell(stem, Tag::Trunk, model::named_index("p2")), cell(warm, Tag::Accent, model::WARM), cell(body, Tag::Fruit, 0)];
        let b = build(sp, 0, false, &[Some(&shape_cells(&list, 16, false))], 0.125, true).unwrap();
        let (tw, tb) = (lanternberry_fine_indep_tuple(&b, warm, lo), lanternberry_fine_indep_tuple(&b, body, lo));
        for lip in 0..3u8 {
            for crop in [false, true] {
                let look = pack_look(0, lip, false, crop) as u8;
                for accent in [false, true] {
                    let want = colours::plant_emission(sp, Tag::Accent, model::WARM, accent, Lip::None).filter(|g| g.whole).map(|g| srgb_linear(g.rgb));
                    for row in lanternberry_fine_indep_rows(&b, look, accent, tw) {
                        let ok = match (row.emit, want) {
                            (None, None) => true,
                            (Some(e), Some(w)) => lanternberry_fine_indep_close(e, w),
                            _ => false,
                        };
                        assert!(ok, "{sp:?} lip {lip} crop {crop} accent {accent}: warm accent emits {:?}, its own rule {want:?}", row.emit);
                    }
                    assert!(
                        lanternberry_fine_indep_rows(&b, look, accent, tb).iter().all(|r| r.emit.is_none()),
                        "{sp:?} lip {lip} crop {crop} accent {accent}: a plate's body (not a seam) never glows"
                    );
                }
            }
        }
    }
}

/// **Requirement 5, and 1 to 3 on the real model**: `lanternberry` is in the default fine plant
/// list, its tracked `.fvp` loads at the 125 mm world voxel, and on its first model holding
/// lanterns (warm accents) every visible voxel's rows obey the lantern rule: warm accents glow
/// the ripe lantern glow when ripe and nothing (in the unripe colour) when not; every other cell
/// (stems, leaves, the plum shell, the magenta seams) never glows. Catches the species left off
/// the list, a pack that does not load or carries no visible lanterns, and the rule failing on
/// the model's real materials and tags.
#[test]
fn lanternberry_fine_indep_is_listed_and_its_model_loads_with_glowing_lanterns() {
    use crate::sink::gpu::voxel::encode::pack_look;
    let sp = Species::Lanternberry;
    let config = FineConfig::default();
    assert!(config.plants.iter().any(|n| n == "lanternberry"), "lanternberry is a default fine plant: {:?}", config.plants);
    assert!(species_of(&config).contains(&sp), "the name resolves to the species");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = Source::new(&root.join(&config.plants_dir), 0.125, true);
    source.has(sp).expect("the lanternberry model file loads at the 125 mm world voxel");
    let models = source.models(sp).expect("its models are listed");
    assert!(!models.is_empty(), "its file holds models");
    let req_of = |(step, variant, state): (u16, u8, u8)| Req {
        shape: Shape { species: sp, step, variant, state, fruit: None, under: None },
        straw: 0,
        thins: false,
    };
    let with_lanterns = models
        .iter()
        .copied()
        .find(|&m| source.cells(&req_of(m)).unwrap().cells.iter().any(|c| c.1.tag == Tag::Accent && c.1.material == model::WARM))
        .expect("some lanternberry model holds lanterns (warm accents)");
    let req = req_of(with_lanterns);
    let cells = source.cells(&req).unwrap();
    let lo = [0, 1, 2].map(|a| cells.cells.iter().map(|c| c.0[a]).min().unwrap());
    let ck_at: FxHashMap<[i32; 3], Ck> = cells.cells.iter().map(|c| (c.0, c.1)).collect();
    let b = source.build(&Key::One(req)).unwrap();
    // Each visible voxel's colour tuple and colour key.
    let mut seen: FxHashMap<usize, Ck> = FxHashMap::default();
    for f in &b.model.levels[0].faces {
        let v = cubarium_gpu::fine::word_voxel(f[0]);
        let p = [0, 1, 2].map(|a| lo[a] + v[a] as i32);
        let ck = *ck_at.get(&p).unwrap_or_else(|| panic!("a face at {p:?} of no cell"));
        let prev = seen.insert((f[1] & 0xFFF) as usize, ck);
        assert!(prev.is_none_or(|q| q == ck), "one tuple, two colour keys");
    }
    let lanterns = seen.values().filter(|c| c.tag == Tag::Accent && c.material == model::WARM).count();
    assert!(lanterns > 0, "{with_lanterns:?}: its lanterns are visible");
    assert!(seen.len() > lanterns, "{with_lanterns:?}: it has other visible cells too");
    let glow = lanternberry_fine_indep_lantern_glow();
    for wilt in 0..model::WILT_LEVELS {
        let look = pack_look(wilt, 0, false, false) as u8;
        for (&t, ck) in &seen {
            let lantern = ck.tag == Tag::Accent && ck.material == model::WARM;
            for row in lanternberry_fine_indep_rows(&b, look, true, t) {
                if lantern {
                    assert!(row.emit.is_some_and(|e| lanternberry_fine_indep_close(e, glow)), "wilt {wilt}: a ripe lantern ({ck:?}) glows {glow:?}, not {:?}", row.emit);
                } else {
                    assert!(row.emit.is_none(), "wilt {wilt}, ripe: {ck:?} does not glow");
                }
            }
            for row in lanternberry_fine_indep_rows(&b, look, false, t) {
                assert!(row.emit.is_none(), "wilt {wilt}, unripe: {ck:?} does not glow");
                if lantern && wilt == 0 {
                    let unripe = srgb_linear(colours::plant(sp, Tag::Accent, model::WARM, ck.band, false).body);
                    assert!(lanternberry_fine_indep_close(row.base, unripe), "an unripe lantern shows the unripe colour");
                }
            }
        }
    }
}

// --- QUAD-MERGE-TESTS: what a grown plant's quads may join -----------------------------------

/// **QUAD-MERGE requirements 2 to 4 on built plants, at every level** (Wrysk, 2026-12-08: merged
/// quads, "same look"): a quad of several faces joins only faces whose voxels stay whole in every
/// state (never a change's arriving or leaving voxel), never thin (layer 0), and are not drawn by
/// a thinning neighbour across a world voxel (bit 26); all its faces lie in one world voxel
/// (worked from each face's voxel, its level's box and the grid, not from the merge's block),
/// and a side quad's at one height. Fixture (four seeds, 8 fine voxels a world voxel, so four
/// levels): a trunk slab with holes across world-voxel walls (from x -6, so off the box's own
/// grid), a column up through the next world voxel, thinning foliage over the slab (its faces
/// toward the slab cross a world-voxel wall), and a change in which the slab's low west end
/// leaves and a block on the column arrives. Every level but the world-voxel one merges
/// something; that one merges nothing. Rejects a merge rule that lets a moving, thinned or
/// bit-26 face in, a block not halved per level (`per` for `per >> k`), a block counted from
/// the box rather than the world voxels, and side quads that span heights.
#[test]
fn quad_merge_indep_a_plant_quad_joins_only_whole_faces_of_one_world_voxel_and_one_height() {
    use cubarium_gpu::fine::{quad_parts, word_voxel};
    const PER: u16 = 8;
    let anchor = [-0.5f32, 0.0, -0.5];
    for seed in 0..4u64 {
        let mut rng = Rng::new(seed);
        let mut old = Vec::new();
        for x in -6..14 {
            for y in 0..8 {
                for z in 0..8 {
                    if rng.below(12) != 0 {
                        old.push(cell([x, y, z], Tag::Trunk, 0));
                    }
                }
            }
        }
        let column = |x: i32, z: i32| (2..6).contains(&x) && (2..6).contains(&z);
        for x in 2..6 {
            for y in 8..12 {
                for z in 2..6 {
                    old.push(cell([x, y, z], Tag::Trunk, 0));
                }
            }
        }
        for x in -4..12 {
            for y in 8..12 {
                for z in -2..10 {
                    if !column(x, z) && rng.below(4) != 0 {
                        old.push(cell([x, y, z], Tag::Foliage(rng.below(3) as u8), 0));
                    }
                }
            }
        }
        let arriving = (2..6).flat_map(|x| (12..14).flat_map(move |y| (2..6).map(move |z| cell([x, y, z], Tag::Trunk, 0))));
        let new: Vec<ModelCell> = old.iter().copied().filter(|c| !(c.offset[0] < 0 && c.offset[1] < 3)).chain(arriving).collect();
        let (a, b) = (shape_cells(&old, PER, true), shape_cells(&new, PER, true));
        let built = build(Species::Siphonreed, 0, true, &[Some(&a), Some(&b)], 0.125, false).unwrap();
        let levels = &built.model.levels;
        assert_eq!(levels.len(), 4, "seed {seed}: a level per halving of 8");
        let l0 = &levels[0].faces;
        assert!(l0.iter().any(|f| f[1] >> 28 != 0xF), "seed {seed}: fixture: a change's moving faces");
        assert!(l0.iter().any(|f| f[1] >> 12 & 7 != 0), "seed {seed}: fixture: thinning faces");
        assert!(l0.iter().any(|f| f[1] >> 26 & 3 == 1), "seed {seed}: fixture: faces drawn by a thinning neighbour across a world voxel");
        for (k, l) in levels.iter().enumerate() {
            // The level's box in absolute voxels of its own size, counted from the anchor; the
            // world voxel of its voxel `c`.
            let lo = [0, 1, 2].map(|ax| ((l.origin[ax] - anchor[ax]) / l.size).round() as i64);
            let world = |c: [u32; 3]| [0, 1, 2].map(|ax| ((lo[ax] + i64::from(c[ax])) << k).div_euclid(i64::from(PER)));
            let mut multi = 0;
            for &q in &l.quads {
                let (first, w, h) = quad_parts(q);
                if w * h == 1 {
                    continue;
                }
                multi += 1;
                let f0 = l.faces[first as usize];
                let (d, c0) = (word_face(f0[0]), word_voxel(f0[0]));
                for i in first..first + w * h {
                    let f = l.faces[i as usize];
                    let c = word_voxel(f[0]);
                    let what = format!("seed {seed}, level {k}: face {c:?} (direction {d}) of the {w} x {h} quad at {c0:?}");
                    assert_eq!(f[1] >> 28, 0xF, "{what}: its voxel arrives or leaves");
                    assert_eq!(f[1] >> 12 & 7, 0, "{what}: its voxel thins");
                    assert_eq!(f[1] >> 26 & 1, 0, "{what}: a thinning neighbour across a world voxel draws it");
                    assert_eq!(world(c), world(c0), "{what}: in another world voxel");
                    if d != 2 && d != 3 {
                        assert_eq!(c[1], c0[1], "{what}: a side quad over two heights");
                    }
                }
            }
            if k + 1 < levels.len() {
                assert!(multi > 0, "seed {seed}, level {k}: some faces merge");
            } else {
                assert_eq!(multi, 0, "seed {seed}: the world-voxel level merges nothing");
            }
        }
    }
}

/// A settled strip of leaves straddles x = -4. At y = 3 the faces look up at
/// three leaves of one layer, one of another, a trunk and air, across y = 4.
/// The last two tests differ even though both encode neighbour layer zero.
#[test]
fn quad_merge_indep_settled_leaves_share_only_one_thinning_decision_and_wind_height() {
    use cubarium_gpu::fine::{quad_parts, word_voxel};

    let mut strip = Vec::new();
    for x in -6..0 {
        strip.push(cell([x, 2, 0], Tag::Foliage(u8::from(x == -1)), 0));
        strip.push(cell([x, 3, 0], Tag::Foliage(0), 0));
        if x < -1 {
            let above = if x == -2 { Tag::Trunk } else { Tag::Foliage(u8::from(x == -3)) };
            strip.push(cell([x, 4, 0], above, 0));
        }
    }
    let cells = shape_cells(&strip, 4, true);
    let built = build(Species::Siphonreed, 0, true, &[Some(&cells)], 0.125, false).unwrap();
    let level = &built.model.levels[0];
    let mut above = [None; 6];
    for &[pos, flags] in &level.faces {
        let [x, y, _] = word_voxel(pos);
        if y == 1 && word_face(pos) == 3 {
            above[x as usize] = Some((flags >> 26 & 1, flags >> 15 & 7));
        }
    }
    assert_eq!(above, [(1, 1), (1, 1), (1, 1), (1, 2), (1, 0), (0, 0)].map(Some));

    let decision = |[pos, flags]: [u32; 2]| {
        let [x, y, _] = word_voxel(pos);
        // Local x = 2 starts world voxel -1. Each row has its own wind displacement.
        (x < 2, y, flags >> 12 & 7, flags >> 26 & 1, flags >> 15 & 7)
    };
    let mut merged_leaves = false;
    for &q in &level.quads {
        let (first, w, h) = quad_parts(q);
        let faces = &level.faces[first as usize..(first + w * h) as usize];
        let key = decision(faces[0]);
        merged_leaves |= w * h > 1 && key.2 != 0;
        for &face in faces {
            assert_eq!(decision(face), key, "quad at {:?}", word_voxel(faces[0][0]));
        }
    }
    assert!(merged_leaves, "some leaves with the same thinning decision should merge");
}

#[test]
fn quad_merge_indep_scaled_leaves_in_different_world_voxels_stay_separate() {
    // Both leaves fit in the first four-cell block. At 1.5 times the usual size
    // their centres, measured from the world voxel's left edge, are 11/16 and 17/16.
    let mut cells = shape_cells(&[2, 3].map(|x| cell([x, 0, 0], Tag::Foliage(0), 0)), 4, true);
    cells.voxel_m *= 1.5;
    let built = build(Species::Siphonreed, 0, true, &[Some(&cells)], 0.125, false).unwrap();
    let level = &built.model.levels[0];
    assert_eq!(level.voxels, 2);
    for &q in &level.quads {
        let (_, w, h) = cubarium_gpu::fine::quad_parts(q);
        assert_eq!(w * h, 1, "the leaves hash different world voxels");
    }
}

// --- FINE-GLOW-TESTS: the fine glow's fade is the far model's, `colour_fade_s` ------------------
//
// Requirement (Wrysk, 2026-12-08, "4 s for both"): a fine plant's glow comes on, and goes off,
// over `[light] colour_fade_s`, linearly, as the far model's colour row (emission included)
// blends; a change is held until its glow has eased. The plant shade reads a state's glow share
// as `since / fade` clamped to 0..1 (whole at once when the fade is 0), from the morph's
// `since` and the pass timing's `glow_fade_s` (`rcore_plant_fine.wgsl`, `plantFineShade`; the
// device tests in `cubarium-gpu`'s `fine_glow_indep` check that reading). These tests check
// what the stand side hands it. The shape's fade (0.5 s) and the colour's (3 s) are set apart,
// so a glow eased over the wrong one is seen.

/// The glow share of a state `since` seconds into its change, as the plant shade reads it.
fn fine_glow_indep_share(since: f32, fade: f32) -> f32 {
    if fade > 0.0 { (since / fade).clamp(0.0, 1.0) } else { 1.0 }
}

/// A shape fade of 0.5 s and a colour fade of `colour` seconds.
fn fine_glow_indep_timing(colour: f32) -> Timing {
    Timing { fade_s: 0.5, grow_s: 0.2, jitter: 0.0, colour_fade_s: colour, centre_out: false, hand_s: 0.4 }
}

fn fine_glow_indep_ripe() -> FineDraw {
    use crate::sink::gpu::voxel::encode::pack_look;
    FineDraw { look: pack_look(0, 0, false, true) as u8, ..draw(0) }
}

fn fine_glow_indep_morph(p: &FinePlants, now: f64) -> PlantMorph {
    let list = p.instances(0, 2.0, false, now, &|_, _| 1.0);
    assert_eq!(list.len(), 1, "at {now}: one stand drawn fine");
    morph_of(&list[0])
}

/// **A ripening's glow comes on over exactly `colour_fade_s`, linearly** (requirement 1): with
/// the shape's fade 0.5 s and the colour's 3 s, the new state's glow share is 0 at the change,
/// a quarter at 0.75 s, a half at 1.5 s, whole at 3 s and after; at every moment it equals the
/// new state's colour weight (the far model blends colour and glow together); once the change
/// has landed the ripe state stands alone (its glow whole). Rejects a glow eased over the shape's
/// fade (whole by 0.5 s), the grow or hand-over time, or a share that lags the colour's.
#[test]
fn fine_glow_indep_a_ripening_glows_in_linearly_over_colour_fade_s() {
    let t = fine_glow_indep_timing(3.0);
    let fade = t.pass().glow_fade_s;
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, t);
    p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
    p.step(&[slot(1, fine_glow_indep_ripe())], 1.0, &|_, _| true);
    assert_eq!(fine_glow_indep_morph(&p, 1.0).count, 2, "fixture: the ripening plays");
    for (dt, want) in [(0.0f64, 0.0f32), (0.75, 0.25), (1.5, 0.5), (2.25, 0.75), (3.0, 1.0), (4.5, 1.0)] {
        let now = 1.0 + dt;
        if dt < 3.0 {
            p.step(&[slot(1, fine_glow_indep_ripe())], now, &|_, _| true);
        }
        let m = fine_glow_indep_morph(&p, now);
        assert_eq!(m.count, 2, "{dt} s in: the change still plays");
        let share = fine_glow_indep_share(m.states[1].since, fade);
        assert!((share - want).abs() < 1e-4, "{dt} s into a 3 s colour fade the glow share is {want}, not {share}");
        assert!((m.states[1].weight - share).abs() < 1e-4, "{dt} s in: the glow ({share}) keeps pace with the colour ({})", m.states[1].weight);
    }
    p.step(&[slot(1, fine_glow_indep_ripe())], 4.5, &|_, _| true);
    assert_eq!(fine_glow_indep_morph(&p, 4.5).count, 1, "landed: the ripe state stands alone, its glow whole");
}

/// **A glow switched off eases out over `colour_fade_s`, and the change is held until then**
/// (requirements 2 and 3): a ripe stand turning unripe keeps its old (glowing) state past the
/// shape's 0.5 s fade, its glow share half gone at 1.5 s and a quarter left at 2.25 s, still
/// held at 2.9 s, and lets it go after 3 s. Rejects a change landed on the shape's fade alone
/// (the glow cut at 0.5 s) or an old glow dropped faster than the new colour arrives.
#[test]
fn fine_glow_indep_a_glow_switched_off_eases_out_and_is_held_over_colour_fade_s() {
    let t = fine_glow_indep_timing(3.0);
    let fade = t.pass().glow_fade_s;
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, t);
    p.step(&[slot(1, fine_glow_indep_ripe())], 0.0, &|_, _| true);
    p.step(&[slot(1, draw(0))], 1.0, &|_, _| true);
    assert_eq!(fine_glow_indep_morph(&p, 1.0).count, 2, "fixture: the change plays");
    for (dt, left) in [(1.5f64, 0.5f32), (2.25, 0.25), (2.9, 0.1 / 3.0)] {
        p.step(&[slot(1, draw(0))], 1.0 + dt, &|_, _| true);
        let m = fine_glow_indep_morph(&p, 1.0 + dt);
        assert_eq!(m.count, 2, "{dt} s in (past the shape's 0.5 s fade): the glowing state is held");
        let old = 1.0 - fine_glow_indep_share(m.states[1].since, fade);
        assert!((old - left).abs() < 1e-4, "{dt} s into a 3 s fade {left} of the old glow is left, not {old}");
    }
    p.step(&[slot(1, draw(0))], 4.1, &|_, _| true);
    assert_eq!(fine_glow_indep_morph(&p, 4.1).count, 1, "the glow has eased out: the old (ripe) state goes");
}

/// **`colour_fade_s = 0` switches the glow at once** (requirement 4): the new state's glow and
/// colour are whole from the change's first moment, and the change is held only for the
/// shape's fade. Rejects a zero fade read as "never" (a share of 0, or NaN from 0 / 0) or one
/// that still holds the change past the shape's fade.
#[test]
fn fine_glow_indep_colour_fade_zero_switches_the_glow_at_once() {
    let t = Timing { fade_s: 1.0, ..fine_glow_indep_timing(0.0) };
    let fade = t.pass().glow_fade_s;
    assert_eq!(fade, 0.0, "a zero colour fade is a zero glow fade");
    let mut p = FinePlants::with_builder(column_builder(), 8, 0, 64, t);
    p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
    p.step(&[slot(1, fine_glow_indep_ripe())], 1.0, &|_, _| true);
    let m = fine_glow_indep_morph(&p, 1.0);
    assert_eq!(m.count, 2, "the shape's fade still plays");
    assert_eq!(fine_glow_indep_share(m.states[1].since, fade), 1.0, "the glow is whole at once");
    assert_eq!((m.states[0].weight, m.states[1].weight), (0.0, 1.0), "the colour is whole at once");
    p.step(&[slot(1, fine_glow_indep_ripe())], 2.1, &|_, _| true);
    assert_eq!(fine_glow_indep_morph(&p, 2.1).count, 1, "landed with the shape's 1 s fade");
}
