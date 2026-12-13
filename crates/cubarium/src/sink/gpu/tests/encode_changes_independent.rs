//! STEP3-ENCODE-TESTS: **independent checks of the sparse plant encoder** (package C), written
//! from the package's requirements, not from its output.
//!
//! The law: after any sequence of world changes the encoder that follows each snapshot's flora
//! description holds what a full walk holds (and, for what carries no history, what a fresh
//! whole encode of the same world draws), and it never walks sparsely when it cannot trust the
//! description. Beside the image comparisons, every packet is held to what a receiver that
//! rebuilds only what moved (package D) is promised by [`Encoded::changes`]:
//!
//! - one change a slot sent, ascending; [`change::NEW`] exactly when the receiver holds nothing
//!   in that slot;
//! - a boxed change (geometry, settle, leave) carries a `was` box holding every cell the
//!   receiver held in the slot and a `now` box holding every cell of the new record (`x`
//!   counted from the anchor, unwrapped, so a stand on the seam is checked as it reaches past
//!   it);
//! - [`change::GEOMETRY`] whenever the kept cells, anchor or turn moved, and not for a change
//!   that moved none of them nor the shape;
//! - a changed record fades from what the receiver showed (`prev_*` = the held record's
//!   current), and no record is still fading or leaving once its window has passed.
//!
//! Merged packets ([`Encoded::absorb`]) are held to the same promises against the image
//! before the older one. Fixed seeds, small hand-built plots; every rate a fixture leans on is
//! set here.
#![forbid(unsafe_code)]

use std::cell::RefCell;

use super::super::super::feed::{FieldDelta, FieldFeed};
use super::super::super::snapshot::flora_changes::StandChanges;
use super::super::super::snapshot::{PackSnapshot, SnapshotCopier};
use super::super::*;
use super::{encoder_config, level, models, plant_on, plot, pool};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command, Deposit, DepositKind, Face, FaceDir, FaceLayer, Flora, FloraConfig, Site, Species, Splices, VineSeed};
use proptest::{
    prelude::*,
    test_runner::{Config as PropConfig, RngSeed, TestRunner},
};

// --- what a receiver holds -----------------------------------------------------------------

/// The cells record `r` keeps (its current shape and fills, or with `prev` its previous ones),
/// placed from its anchor and turned, `x` unwrapped. The GPU's keep rule (life_feed.rs): a
/// foliage or drape cell while its layer's fill is full or past the cell's threshold; a warm
/// accent while the accent is full (a lanternberry's fruit: past its fruit threshold).
fn kept(r: &Instance, shapes: &[ShapeDef], prev: bool) -> Vec<([i32; 3], u8)> {
    let (shape, fill, accent) = if prev { (r.prev_shape, r.prev_fill, r.prev_accent) } else { (r.shape, r.fill, r.accent) };
    if shape == NO_SHAPE {
        return Vec::new();
    }
    let def = shapes.get(shape as usize).unwrap_or_else(|| panic!("shape {shape} of slot {} is not sent", r.slot));
    let id = r.stand_id();
    let fruit = (r.bits >> SPECIES_SHIFT) & 0xFF == Species::Lanternberry.index() as u32;
    let keep = |t: f64, f: u32| f >= FULL || ((t * f64::from(FULL)) as u32) < f;
    let (ax, ay, az) = ((r.anchor & 4095) as i32, ((r.anchor >> 12) & 1023) as i32, ((r.anchor >> 22) & 1023) as i32);
    let q = (r.bits & BIT_QUARTER) as u8;
    let mut out: Vec<([i32; 3], u8)> = def
        .cells
        .iter()
        .filter(|c| match Tag::from_byte(c.tag) {
            Some(Tag::Foliage(l) | Tag::Drape(l)) => keep(model::keep_threshold(id, c.offset, l), fill.get(usize::from(l)).copied().unwrap_or(FULL)),
            Some(Tag::Accent) if c.material == model::WARM => {
                if fruit {
                    keep(model::keep_threshold(id, c.offset, model::FRUIT_LAYER), accent)
                } else {
                    accent == FULL
                }
            }
            _ => true,
        })
        .map(|c| {
            let (dx, dz) = model::turn(q, c.offset[0], c.offset[2]);
            ([ax + dx, ay + c.offset[1], az + dz], c.tag)
        })
        .collect();
    out.sort_unstable();
    out
}

fn inside(b: &CellBounds, p: [i32; 3]) -> bool {
    (0..3).all(|k| b.lo[k] <= p[k] && p[k] <= b.hi[k])
}

/// **The promises of `p`'s slot changes to a receiver holding `held`** (module note). `what`
/// names the packet; returns the broken promises (empty: all kept).
fn broken_promises(p: &Encoded, held: &FeedImage, what: &str) -> Vec<String> {
    let mut bad = Vec::new();
    if p.instances_whole {
        // The receiver drops what it held: no changes (`Encoded::changes`' doc), or every slot
        // sent once and new.
        let mut sent: Vec<u32> = p.upserts.iter().map(|r| r.slot).collect();
        sent.sort_unstable();
        let named: Vec<u32> = p.changes.iter().map(|c| c.slot).collect();
        if !p.changes.is_empty() && (named != sent || p.changes.iter().any(|c| c.bits & change::NEW == 0)) {
            bad.push(format!("{what}: a whole instance list's changes are neither empty nor every slot new once"));
        }
        return bad;
    }
    let shapes: Vec<ShapeDef> = held.shapes.iter().chain(&p.shapes).cloned().collect();
    let sent: Vec<u32> = p.upserts.iter().map(|r| r.slot).collect();
    let named: Vec<u32> = p.changes.iter().map(|c| c.slot).collect();
    if named.windows(2).any(|w| w[0] >= w[1]) {
        bad.push(format!("{what}: slot changes not one a slot, ascending: {named:?}"));
    }
    let (mut s, mut n) = (sent.clone(), named.clone());
    s.sort_unstable();
    n.sort_unstable();
    n.dedup();
    if s != n {
        bad.push(format!("{what}: slots sent {s:?} but changes name {n:?}"));
    }
    for c in &p.changes {
        let Some(new) = p.upserts.iter().find(|r| r.slot == c.slot) else { continue };
        let old = held.instances.get(&c.slot);
        let tag = format!("{what}: slot {} (bits {:#x})", c.slot, c.bits);
        if (c.bits & change::NEW != 0) != old.is_none() {
            bad.push(format!("{tag}: NEW is {} but the receiver {} the slot", c.bits & change::NEW != 0, if old.is_some() { "holds" } else { "does not hold" }));
        }
        let boxed = c.bits & (change::GEOMETRY | change::SETTLED | change::LEAVING) != 0;
        if boxed {
            if let Some(o) = old {
                let cells: Vec<[i32; 3]> = kept(o, &shapes, false).into_iter().chain(kept(o, &shapes, true)).map(|c| c.0).collect();
                match &c.was {
                    None if !cells.is_empty() => bad.push(format!("{tag}: no box before, but the receiver holds {} cells there", cells.len())),
                    Some(b) => {
                        if let Some(p) = cells.iter().find(|&&p| !inside(b, p)) {
                            bad.push(format!("{tag}: held cell {p:?} outside the box before {b:?}"));
                        }
                    }
                    None => {}
                }
            }
            let cells: Vec<[i32; 3]> = kept(new, &shapes, false).into_iter().chain(kept(new, &shapes, true)).map(|c| c.0).collect();
            match &c.now {
                None if !cells.is_empty() => bad.push(format!("{tag}: no box after, but the record draws {} cells", cells.len())),
                Some(b) => {
                    if let Some(p) = cells.iter().find(|&&p| !inside(b, p)) {
                        bad.push(format!("{tag}: new cell {p:?} outside the box after {b:?}"));
                    }
                }
                None => {}
            }
        }
        // Geometry: the kept cells, anchor or turn (or the shape) moved.
        if let Some(o) = old
            && !o.leaving()
        {
            let placed = |r: &Instance| (r.anchor, r.bits & BIT_QUARTER);
            let cells_moved = placed(o) != placed(new) || kept(o, &shapes, false) != kept(new, &shapes, false);
            let geometry = c.bits & change::GEOMETRY != 0;
            if cells_moved && !geometry {
                bad.push(format!("{tag}: the cells moved without GEOMETRY"));
            }
            // Colour only (the shape, fills and accent all held): never geometry. (A fill or
            // accent that moved without moving a kept cell may be flagged: the scope's
            // "need not"; counted in `over_flags`.)
            if geometry && !cells_moved && (o.shape, o.fill, o.accent) == (new.shape, new.fill, new.accent) {
                bad.push(format!(
                    "{tag}: GEOMETRY with the same shape, anchor, turn and kept cells (species {}, look {:#x} -> {:#x}, fill {:?} -> {:?}, accent {} -> {})",
                    (new.bits >> SPECIES_SHIFT) & 0xFF,
                    o.look,
                    new.look,
                    o.fill,
                    new.fill,
                    o.accent,
                    new.accent
                ));
            }
            // A changed record fades from what the receiver showed.
            if c.bits & (change::GEOMETRY | change::APPEARANCE) != 0
                && c.bits & (change::SETTLED | change::LEAVING) == 0
                && (new.prev_shape, new.prev_fill, new.prev_accent) != (o.shape, o.fill, o.accent)
            {
                bad.push(format!("{tag}: its fade starts from shape {} fill {:?}, the receiver showed shape {} fill {:?}", new.prev_shape, new.prev_fill, o.shape, o.fill));
            }
        }
    }
    bad
}

/// The changes of `p` flagged GEOMETRY though no kept cell, anchor, turn or shape moved (a fill
/// or accent moved within its band): more rebuilding for the receiver, not a wrong picture.
fn over_flags(p: &Encoded, held: &FeedImage) -> usize {
    if p.instances_whole {
        return 0;
    }
    let shapes: Vec<ShapeDef> = held.shapes.iter().chain(&p.shapes).cloned().collect();
    p.changes
        .iter()
        .filter(|c| c.bits & change::GEOMETRY != 0)
        .filter(|c| {
            let (Some(o), Some(n)) = (held.instances.get(&c.slot), p.upserts.iter().find(|r| r.slot == c.slot)) else { return false };
            !o.leaving() && (o.anchor, o.bits & BIT_QUARTER, o.shape) == (n.anchor, n.bits & BIT_QUARTER, n.shape) && kept(o, &shapes, false) == kept(n, &shapes, false)
        })
        .count()
}

/// **No record outlives its fade**: at `now`, every record whose window (`window` seconds from
/// its `t0` past `epoch`) has passed is settled, and none is still leaving.
fn overdue(img: &FeedImage, epoch: f64, window: f64, now: f64, what: &str) -> Vec<String> {
    // t0 is an f32 of at most REBASE_S seconds: about 2 ms resolution.
    const TOL: f64 = 0.01;
    let mut bad = Vec::new();
    let mut slots: Vec<&u32> = img.instances.keys().collect();
    slots.sort_unstable();
    for s in slots {
        let r = &img.instances[s];
        let end = epoch + f64::from(r.t0) + window;
        if now <= end + TOL {
            continue;
        }
        if r.leaving() {
            bad.push(format!("{what}: slot {s} still leaving {:.3} s past its fade", now - end));
        } else if r.bits & BIT_SETTLED == 0 {
            bad.push(format!("{what}: slot {s} still fading {:.3} s past its window", now - end));
        }
    }
    bad
}

/// What a live record draws that carries no history of the encoder's: placement, turn,
/// species, colour state, site, wind, canopy and its kept cells.
type Look = (u32, u32, u32, u32, [u32; 3], [[u32; 2]; LAYERS], Vec<([i32; 3], u8)>);

fn live_looks(img: &FeedImage) -> Vec<(u64, Look)> {
    let mut v: Vec<(u64, Look)> = img
        .instances
        .values()
        .filter(|r| !r.leaving())
        .map(|r| (r.stand_id(), (r.anchor, r.bits & (BIT_QUARTER | 0xFF << SPECIES_SHIFT), r.look & 0xFF, r.site, r.wind.map(f32::to_bits), r.discs, kept(r, &img.shapes, false))))
        .collect();
    v.sort_unstable_by_key(|e| e.0);
    v
}

/// The marks, each word with its style index replaced by the style it names (indices are an
/// encoder's own).
fn marks_of(img: &FeedImage) -> Vec<(u32, u32, Option<StyleKey>)> {
    let mut v: Vec<(u32, u32, Option<StyleKey>)> = img
        .marks
        .iter()
        .map(|(&c, &w)| (c, w & !(0xFF << 16), if mark_part(w) != cubarium_gpu::voxel::PART_NONE { img.styles.get(usize::from(mark_a(w))).copied().flatten() } else { None }))
        .collect();
    v.sort_unstable_by_key(|e| e.0);
    v
}

fn sparse_pair(cfg: &VoxelConfig, lib: &Arc<ModelLibrary>, tiles: bool) -> (Encoder, Encoder) {
    let p = pool();
    let mut a = Encoder::new(cfg, lib.clone()).unwrap();
    let mut b = Encoder::new(cfg, lib.clone()).unwrap();
    for (e, sparse) in [(&mut a, true), (&mut b, false)] {
        e.set_vine_tiles(tiles);
        e.set_pool(Some(p.clone()));
        e.set_sparse(sparse);
    }
    (a, b)
}

/// The description of one stand cleared from a list of `n` (at `i`, identity `id`).
fn removing(n: usize, i: u32, id: u64) -> StandChanges {
    StandChanges { splices: Some(Splices::removing(n, &[i as usize])), old_len: n as u32, new_len: n as u32 - 1, removed: vec![id], ..StandChanges::default() }
}

/// The description of one stand arriving at `k` in a list now of `n_after`.
fn inserting(n_after: usize, k: u32, id: u64) -> StandChanges {
    StandChanges {
        splices: Some(Splices::inserting(n_after, &[k as usize])),
        old_len: n_after as u32 - 1,
        new_len: n_after as u32,
        stands: vec![k],
        inserted: vec![id],
        ..StandChanges::default()
    }
}

fn quiet(n: usize) -> StandChanges {
    StandChanges { old_len: n as u32, new_len: n as u32, ..StandChanges::default() }
}

/// Three umbrellafronds on a level plot, on `x` 3, 8 and 13 at `z` 3.
fn three(world: &World) -> Flora {
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let wood = flora.config().species(Species::Umbrellafrond).wood_max * 0.8;
    for x in [3i64, 8, 13] {
        assert!(flora.apply(world, Command::Seed { x, z: 3, species: Species::Umbrellafrond, wood }));
    }
    flora
}

fn slot_of(e: &Encoder, id: u64) -> u32 {
    e.slots().get(id).unwrap_or_else(|| panic!("stand {id} holds a slot"))
}

// --- merged packets --------------------------------------------------------------------------

/// **A merged packet keeps the older box before and the newer box after, across a clock
/// rebase** (requirement 8, `absorb`). A stand born on one version is still fading when the
/// clock's epoch moves on the next (a long fade, set here), so that version re-sends it with
/// [`change::EPOCH`] alone; the version after clears it. Merged, the birth and the re-send
/// still say where the new record draws (`now`), and the re-send and the clearing still say
/// where the receiver's record drew (`was`). Each packet alone keeps its promises (so a
/// failure is the merge's), and the merged packets build the same image as the packets one
/// by one.
#[test]
fn a_merged_packet_keeps_the_older_box_before_and_the_newer_after_across_an_epoch() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = three(&world);
    let cfg = VoxelConfig { foliage_fade_s: 40_000.0, ..encoder_config(&world) };
    let lib = models(&world);
    let mut e = Encoder::new(&cfg, lib).unwrap();
    e.set_pool(Some(pool()));
    let p0 = e.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    let mut i0 = FeedImage::default();
    i0.apply(&p0);
    // A birth: fading for 40 000 s.
    let n = flora.view().stands.len();
    assert!(flora.apply(&world, Command::Seed { x: 18, z: 5, species: Species::Umbrellafrond, wood: flora.config().species(Species::Umbrellafrond).wood_max * 0.8 }));
    let (k, born) = plant_on(&flora, Site { x: 18, y: 2, z: 5 });
    let p1 = e.encode_since(&world.view(), flora.view(), fauna.view(), 0.5, Some(&inserting(n + 1, k, born)));
    let slot = slot_of(&e, born);
    // The epoch moves (REBASE_S on), the birth still fading.
    let t2 = REBASE_S + 1.0;
    let p2 = e.encode_since(&world.view(), flora.view(), fauna.view(), t2, Some(&quiet(n + 1)));
    assert!(p2.changes.iter().any(|c| c.slot == slot && c.bits == change::EPOCH), "fixture: the rebase re-sends the fading birth alone: {:?}", p2.changes);
    // The birth cleared.
    let (k, _) = plant_on(&flora, Site { x: 18, y: 2, z: 5 });
    assert!(flora.apply(&world, Command::Clear { x: 18, z: 5 }));
    let p3 = e.encode_since(&world.view(), flora.view(), fauna.view(), t2 + 0.5, Some(&removing(n + 1, k, born)));
    assert!(p3.changes.iter().any(|c| c.slot == slot && c.bits & change::LEAVING != 0), "fixture: the clearing sends the slot leaving: {:?}", p3.changes);

    let mut i1 = i0.clone();
    i1.apply(&p1);
    let mut i2 = i1.clone();
    i2.apply(&p2);
    let mut bad = Vec::new();
    bad.extend(broken_promises(&p1, &i0, "the birth alone"));
    bad.extend(broken_promises(&p2, &i1, "the re-send alone"));
    bad.extend(broken_promises(&p3, &i2, "the clearing alone"));
    assert!(bad.is_empty(), "each packet alone keeps its promises:\n{}", bad.join("\n"));

    // The birth then the re-send, merged, for a receiver at i0.
    let mut m12 = p2.clone();
    m12.absorb(p1.clone());
    let mut via = i0.clone();
    via.apply(&m12);
    assert!(via == i2, "fixture: the merged packet builds what the two did");
    bad.extend(broken_promises(&m12, &i0, "the birth and the re-send merged"));
    // The re-send then the clearing, merged, for a receiver at i1.
    let mut m23 = p3.clone();
    m23.absorb(p2.clone());
    let (mut via, mut seq) = (i1.clone(), i2.clone());
    via.apply(&m23);
    seq.apply(&p3);
    assert!(via == seq, "fixture: the merged packet builds what the two did");
    bad.extend(broken_promises(&m23, &i1, "the re-send and the clearing merged"));
    assert!(bad.is_empty(), "a merged packet tells the receiver where its record drew and draws:\n{}", bad.join("\n"));
}

/// **A slot freed and taken again between two posts still tells the receiver what it held**
/// (requirement 8 with requirement 2). A cleared stand's slot is freed once its fade has
/// passed; the next version a new stand takes the lowest free slot, that one. A receiver that
/// took neither packet gets them merged: it still holds the cleared stand's ghost in the slot,
/// so the merged packet must either free the slot or box the ghost's cells as the slot's
/// `was` (a NEW with nothing before tells it the slot was empty).
#[test]
fn a_slot_freed_and_taken_again_between_posts_still_boxes_what_the_receiver_held() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = three(&world);
    let cfg = encoder_config(&world);
    let window = f64::from(life_timing(&cfg).window());
    let mut e = Encoder::new(&cfg, models(&world)).unwrap();
    e.set_pool(Some(pool()));
    let mut img = FeedImage::default();
    let mut now = 0.0;
    img.apply(&e.encode_since(&world.view(), flora.view(), fauna.view(), now, None));
    let n = flora.view().stands.len();
    let (i, gone) = plant_on(&flora, Site { x: 8, y: 2, z: 3 });
    let freed = slot_of(&e, gone);
    assert!(flora.apply(&world, Command::Clear { x: 8, z: 3 }));
    now += 0.05;
    img.apply(&e.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&removing(n, i, gone))));
    // The receiver stops here; the fade ends, the slot is freed.
    now += window + 0.1;
    let older = e.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&quiet(n - 1)));
    assert!(older.removes.contains(&freed), "fixture: the cleared stand's slot is freed after its fade");
    let wood = flora.config().species(Species::Umbrellafrond).wood_max * 0.8;
    assert!(flora.apply(&world, Command::Seed { x: 18, z: 5, species: Species::Umbrellafrond, wood }));
    let (k, born) = plant_on(&flora, Site { x: 18, y: 2, z: 5 });
    now += 0.05;
    let newer = e.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&inserting(n, k, born)));
    assert_eq!(slot_of(&e, born), freed, "fixture: the birth takes the freed slot");
    let mut seq = img.clone();
    seq.apply(&older);
    seq.apply(&newer);
    let mut merged = newer.clone();
    merged.absorb(older.clone());
    let mut via = img.clone();
    via.apply(&merged);
    assert!(via == seq, "fixture: the merged packet builds what the two did");
    let bad = broken_promises(&merged, &img, "the freeing and the birth merged");
    assert!(bad.is_empty() || merged.removes.contains(&freed), "the receiver learns the slot's old cells (removes {:?}):\n{}", merged.removes, bad.join("\n"));
}

// --- identities ------------------------------------------------------------------------------

/// **An identity that returns during its own fade resumes its slot; a new identity at the dead
/// one's index takes a new slot** (requirement 2). Hand-written descriptions over cloned
/// plant layers: the middle stand cleared, then either the same stand back (its id inserted at
/// its old index) or a new stand on its face (a new id at that index). The returning stand
/// keeps its slot, is not NEW and fades in from the ghost the receiver shows; the new stand is
/// NEW in another slot while the ghost fades out and is freed on time. The sparse image equals
/// the full walk's after every version, and the live stands at the end are a fresh whole's.
#[test]
fn an_identity_returning_in_its_fade_resumes_and_a_new_one_at_its_index_takes_a_new_slot() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let with = three(&world);
    let mut without = with.clone();
    let n = with.view().stands.len();
    let (i, x) = plant_on(&with, Site { x: 8, y: 2, z: 3 });
    assert!(without.apply(&world, Command::Clear { x: 8, z: 3 }));
    let mut other = without.clone();
    let wood = other.config().species(Species::Umbrellafrond).wood_max * 0.5;
    assert!(other.apply(&world, Command::Seed { x: 8, z: 3, species: Species::Umbrellafrond, wood }));
    let (j, y) = plant_on(&other, Site { x: 8, y: 2, z: 3 });
    assert_eq!(j, i, "fixture: the new stand stands at the cleared one's index");
    assert_ne!(y, x, "fixture: a new identity");
    let cfg = encoder_config(&world);
    let window = f64::from(life_timing(&cfg).window());
    let lib = models(&world);

    for (returning, back) in [(true, &with), (false, &other)] {
        let case = if returning { "returning" } else { "new at its index" };
        let (mut a, mut b) = sparse_pair(&cfg, &lib, false);
        let (mut ia, mut ib) = (FeedImage::default(), FeedImage::default());
        let mut now = 0.0;
        let post = |a: &mut Encoder, b: &mut Encoder, flora: &Flora, now: f64, c: Option<&StandChanges>, what: &str, ia: &mut FeedImage, ib: &mut FeedImage| {
            let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, c);
            let pb = b.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
            if c.is_some() {
                assert!(pa.sparse, "{case} {what}: the description is followed");
            }
            let mut bad = broken_promises(&pa, ia, what);
            ia.apply(&pa);
            ib.apply(&pb);
            bad.extend(overdue(ia, pa.epoch, window, now, what));
            assert!(bad.is_empty(), "{case}:\n{}", bad.join("\n"));
            assert!(*ia == *ib, "{case} {what}: the sparse image is the full walk's");
            pa
        };
        post(&mut a, &mut b, &with, now, None, "first", &mut ia, &mut ib);
        let s = slot_of(&a, x);
        now += 0.05;
        post(&mut a, &mut b, &without, now, Some(&removing(n, i, x)), "cleared", &mut ia, &mut ib);
        let ghost = ia.instances[&s];
        assert!(ghost.leaving(), "fixture: the cleared stand's slot is leaving");
        now += window * 0.3;
        let back_id = if returning { x } else { y };
        let p = post(&mut a, &mut b, back, now, Some(&inserting(n, i, back_id)), "back", &mut ia, &mut ib);
        let t = slot_of(&a, back_id);
        let ch = p.changes.iter().find(|c| c.slot == t).copied().unwrap_or_else(|| panic!("{case}: the stand back is sent"));
        if returning {
            assert_eq!(t, s, "{case}: the identity keeps its slot");
            assert!(ch.bits & change::NEW == 0 && ch.bits & change::GEOMETRY != 0, "{case}: drawn again, not new: {ch:?}");
            let r = ia.instances[&t];
            assert!(!r.leaving(), "{case}: no longer leaving");
            assert_eq!((r.prev_shape, r.prev_fill), (ghost.shape, ghost.fill), "{case}: it fades in from the ghost shown");
        } else {
            assert_ne!(t, s, "{case}: a new identity takes a new slot, not the ghost's");
            assert!(ch.bits & change::NEW != 0, "{case}: a new slot: {ch:?}");
            assert!(ia.instances[&s].leaving(), "{case}: the ghost still fades out");
        }
        // Quiet versions past every fade: the queue alone settles and frees.
        for q in 0..4 {
            now += window * 0.4;
            post(&mut a, &mut b, back, now, Some(&quiet(n)), &format!("quiet {q}"), &mut ia, &mut ib);
        }
        assert_eq!(ia.instances.contains_key(&s), returning, "{case}: the ghost's slot is freed only when its identity did not return");
        let (view, f, fa) = (world.view(), back.view(), fauna.view());
        let mut fresh = Encoder::new(&cfg, lib.clone()).unwrap();
        let mut want = FeedImage::default();
        want.apply(&fresh.whole(&view, f, fa, FieldDelta::default(), now));
        assert_eq!(live_looks(&ia), live_looks(&want), "{case}: the live stands are a fresh whole's");
    }
}

// --- the seam --------------------------------------------------------------------------------

/// **A stand on the `x` seam is boxed unwrapped from its anchor** (requirement 8): a vaulttree
/// on `x = 0` of a 24-wide ring reaches past the seam; its new slot's box and its leaving box
/// hold every kept cell counted from the anchor (negative `x` included), and the box is no
/// wider than the tree (a box wrapped round the ring would span it).
#[test]
fn a_stand_on_the_seam_is_boxed_unwrapped_from_its_anchor() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let wood = flora.config().species(Species::Vaulttree).wood_max * 0.8;
    assert!(flora.apply(&world, Command::Seed { x: 0, z: 3, species: Species::Vaulttree, wood }));
    let mut e = Encoder::new(&encoder_config(&world), models(&world)).unwrap();
    let mut img = FeedImage::default();
    let p = e.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    let r = p.upserts[0];
    let cells = kept(&r, &p.shapes, false);
    assert!(cells.iter().any(|c| c.0[0] < 0), "fixture: the tree reaches past the seam: {:?}", cells.iter().map(|c| c.0[0]).min());
    let bad = broken_promises(&p, &img, "the tree's first record");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    let bx = p.changes[0].now.expect("a box");
    let span = cells.iter().map(|c| c.0[0]).max().unwrap() - cells.iter().map(|c| c.0[0]).min().unwrap();
    assert!(bx.hi[0] - bx.lo[0] <= span + 2, "the box {bx:?} is the tree's width ({span}), not the ring's");
    img.apply(&p);
    let n = flora.view().stands.len();
    let (i, id) = plant_on(&flora, Site { x: 0, y: 2, z: 3 });
    assert!(flora.apply(&world, Command::Clear { x: 0, z: 3 }));
    let p = e.encode_since(&world.view(), flora.view(), fauna.view(), 0.05, Some(&removing(n, i, id)));
    assert!(p.changes.iter().any(|c| c.bits & change::LEAVING != 0), "fixture: the tree leaves");
    let bad = broken_promises(&p, &img, "the tree leaving");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// --- vines -----------------------------------------------------------------------------------

/// **Each face covered beside covered ones leaves exactly the tiles a whole redraw gives**
/// (requirement 7): a tile's neighbour mask reads the faces one step up, right, down and left
/// of it and, up and down a wall, the face one step up or down a staircase (`vine::mask`), so
/// a face covered next to drawn ones changes their tiles too. Faces are covered one a version
/// on a wall with a step behind its top (a staircase), by the vine itself and by a second vine
/// beside it; every version moves the tiles locally and leaves none that differ from the
/// cover's whole redraw.
#[test]
fn vine_tiles_follow_every_face_covered_beside_drawn_ones() {
    let mut world = plot(24, 10, 0.25, |_| 0.6);
    // The step: a rock course one voxel behind the wall's top (`z = 7`, `y = 6`), seen from
    // the camera's side (`-z` faces, the ones the tile layer draws).
    for x in 14..=22 {
        world.apply(WorldCommand::SetMaterial { x, y: 6, z: 7, material: Material::Rock });
    }
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let pz = |x: u32, y: u32, z: u32| Face::new(x, y, z, FaceDir::NegZ);
    let seed = |flora: &mut Flora, x: u32| {
        let s = VineSeed { root: Site { x, y: 2, z: 5 }, first: pz(x, 3, 6), reserve: 20.0, lineage: None };
        flora.seed_vine(&world, s).expect("fixture: a vine roots at the wall's foot")
    };
    let a = seed(&mut flora, 16);
    let mut e = Encoder::new(&encoder_config(&world), models(&world)).unwrap();
    e.set_vine_tiles(true);
    let mut now = 0.0;
    let _ = e.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
    assert_eq!(e.vine_mismatches(&world.view(), flora.view()), 0, "fixture: the first redraw is whole");
    let b_root = 21;
    let mut b = None;
    // (owner, face): the vine's own run up and across, the step's face over the wall's top
    // (a staircase neighbour of the top row), then a second vine growing into its edge.
    let steps: [(char, Face); 10] = [
        ('a', pz(17, 3, 6)),
        ('a', pz(17, 4, 6)),
        ('a', pz(16, 4, 6)),
        ('a', pz(16, 5, 6)),
        ('a', pz(16, 6, 7)),
        ('a', pz(18, 4, 6)),
        ('b', pz(21, 3, 6)),
        ('b', pz(20, 3, 6)),
        ('b', pz(19, 3, 6)),
        ('b', pz(19, 4, 6)),
    ];
    for (k, (owner, face)) in steps.into_iter().enumerate() {
        let id = match owner {
            'a' => a,
            _ if face == pz(b_root, 3, 6) => {
                b = Some(seed(&mut flora, b_root));
                b.unwrap()
            }
            _ => b.expect("the second vine seeded"),
        };
        let covered = face == pz(b_root, 3, 6) || flora.cover_face(&world, id, face, 1.0);
        assert!(covered, "fixture: step {k} covers {face:?}");
        now += 0.05;
        let p = e.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&quiet(flora.view().stands.len())));
        assert!(p.vine_voxels.is_some_and(|n| n > 0), "step {k}: the tiles move locally ({:?})", p.vine_voxels);
        let diff = e.vine_diff(&world.view(), flora.view());
        assert!(diff.is_empty(), "step {k} ({face:?}): tiles differ from the whole redraw at {:?}", diff.iter().map(|d| d.0).collect::<Vec<_>>());
    }
    assert_eq!(e.vine_cells.len(), steps.len() + 1, "fixture: every covered face draws a tile");
}

// --- the property --------------------------------------------------------------------------

/// One step of a random world history between posts.
#[derive(Clone, Copy, Debug)]
enum Op {
    /// Ticks, then a post.
    Step(u8),
    /// Soil at `(x, 2, z)` dug out, a tick, a post.
    Dig(u8, u8),
    /// Soil laid at `(x, 2, z)`, a tick, a post.
    Lay(u8, u8),
    /// Dead wood on `(x, 2, z)`, a tick, a post.
    Log(u8, u8),
    /// A clearing command at `(x, z)` (a whole description).
    Clear(u8, u8),
    /// A seeding command (a glowcap when `true`, else springturf).
    Seed(u8, u8, bool),
    /// The snapshot filled, stepped and filled again before the post (A → B → C).
    Refill,
    /// A fill into a buffer the encoders never read, a tick, then the post (a stale base).
    Stale,
    /// Another producer (a fresh copier and snapshot: a foreign base).
    Foreign,
    /// No tick; the clock runs `0.4` of a fade window.
    Quiet,
    /// A tick; the clock jumps past the epoch's span (a rebase).
    Rebase,
    /// A whole install, both encoders.
    Install,
    /// Beside the `k`-th fungus (mod their count), on its neighbour `d` (of four): its support
    /// dug out (`0`), soil laid back (`1`) or dead wood laid there (`2`); a tick, a post.
    Beside(u8, u8, u8),
    /// The `k`-th plant (mod their count) grazed of `f` sixteenths of its foliage (a
    /// consumer's take), a tick, a post.
    Graze(u8, u8),
}

fn xz() -> impl Strategy<Value = (u8, u8)> {
    (0u8..24, 0u8..10)
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        10 => (1u8..=4).prop_map(Op::Step),
        2 => xz().prop_map(|(x, z)| Op::Dig(x, z)),
        1 => xz().prop_map(|(x, z)| Op::Lay(x, z)),
        2 => xz().prop_map(|(x, z)| Op::Log(x, z)),
        1 => xz().prop_map(|(x, z)| Op::Clear(x, z)),
        1 => (xz(), any::<bool>()).prop_map(|((x, z), g)| Op::Seed(x, z, g)),
        1 => Just(Op::Refill),
        1 => Just(Op::Stale),
        1 => Just(Op::Foreign),
        2 => Just(Op::Quiet),
        1 => Just(Op::Rebase),
        1 => Just(Op::Install),
        4 => (any::<u8>(), 0u8..4, 0u8..3).prop_map(|(k, d, kind)| Op::Beside(k, d, kind)),
        3 => (any::<u8>(), 1u8..=16).prop_map(|(k, f)| Op::Graze(k, f)),
    ]
}

/// **A garden on a 24 × 10 ring**: springturf donors dropping packages (births), a dry band of
/// starving umbrellafronds with springturf beneath some (deaths, plants under plants),
/// bloomcrowns, a vaulttree and a lanternberry on the `x` seam, glowcaps sharing plants' faces
/// and on their own, and two latticevines on a rock wall, one rooted dry (dormancy comes in
/// a couple of seconds) and one wet.
fn garden() -> (World, Flora) {
    let (w, d) = (24u32, 10u32);
    let world = plot(w, d, 0.25, |z| if z >= 7 { 0.0 } else { 0.6 });
    let mut c = FloraConfig { step_every: 40, plant_slices: 20, voxel_m: 0.25, ..FloraConfig::default() }.drop_seeds_checked_each_tick();
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    c.species_mut(Species::Umbrellafrond).maintenance *= 1e4;
    c.latticevine.dry_spell_s = 2.0;
    c.latticevine.wet_spell_s = 2.0;
    let mut flora = Flora::new(c);
    let sp = |f: &Flora, s: Species| f.config().species(s).wood_max;
    let mut seeded = 0;
    for x in [1i64, 6, 11, 16, 21] {
        for z in [1u32, 4] {
            seeded += usize::from(flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood: sp(&flora, Species::Springturf) }));
        }
    }
    for x in [3i64, 13] {
        seeded += usize::from(flora.apply(&world, Command::Seed { x, z: 2, species: Species::Bloomcrown, wood: 0.4 }));
    }
    seeded += usize::from(flora.apply(&world, Command::Seed { x: 0, z: 3, species: Species::Vaulttree, wood: sp(&flora, Species::Vaulttree) * 0.8 }));
    seeded += usize::from(flora.apply(&world, Command::Seed { x: 23, z: 4, species: Species::Lanternberry, wood: sp(&flora, Species::Lanternberry) * 0.7 }));
    let alive = flora.config().species(Species::Umbrellafrond).alive_min;
    for x in (0..24i64).step_by(3) {
        for z in [8u32, 9] {
            seeded += usize::from(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood: alive * 1.0001 }));
        }
    }
    for x in [0u32, 6, 12, 18] {
        let wood = flora.config().species(Species::Springturf).alive_min * 2.0;
        flora.apply(&world, Command::SeedBeneath { site: Site { x, y: 2, z: 8 }, species: Species::Springturf, wood });
    }
    let cap = flora.config().species(Species::Glowcap).wood_max * 0.6;
    for (x, z) in [(6i64, 4u32), (11, 1), (9, 8), (2, 5), (23, 6)] {
        flora.apply(&world, Command::Seed { x, z, species: Species::Glowcap, wood: cap });
    }
    assert!(seeded >= 25, "fixture: the garden is planted ({seeded})");
    for (root, dir, faces) in [(Site { x: 16, y: 2, z: 7 }, FaceDir::PosZ, [(17u32, 3u32), (16, 4)]), (Site { x: 20, y: 2, z: 5 }, FaceDir::NegZ, [(19, 3), (20, 4)])] {
        let seed = VineSeed { root, first: Face::new(root.x, 3, 6, dir), reserve: 20.0, lineage: None };
        let id = flora.seed_vine(&world, seed).expect("fixture: a vine roots at the wall's foot");
        for (x, y) in faces {
            assert!(flora.cover_face(&world, id, Face::new(x, y, 6, dir), 1.0), "fixture: the vine covers the wall");
        }
    }
    (world, flora)
}

/// What the property met over all its cases (the fixture checks it is not vacuous).
#[derive(Default, Debug)]
struct Met {
    posts: usize,
    sparse: usize,
    dependants: usize,
    due: usize,
    vines_local: usize,
    new_slots: usize,
    leaving: usize,
    removes: usize,
    geometry: usize,
    appearance_only: usize,
    epoch: usize,
    fresh_checks: usize,
    over_flags: usize,
}

/// What a post's walk must be.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Walk {
    /// Followed from the description (an ordinary version after one the encoder read).
    Sparse,
    /// Walked whole (a description the encoder cannot trust).
    Full,
    /// Either.
    Any,
}

struct Garden {
    world: World,
    flora: Flora,
    fauna: Fauna,
    feed: FieldFeed,
    copier: SnapshotCopier,
    snap: PackSnapshot,
    a: Encoder,
    b: Encoder,
    ia: FeedImage,
    ib: FeedImage,
    now: f64,
    window: f64,
    cfg: VoxelConfig,
    lib: Arc<ModelLibrary>,
    posts: usize,
}

impl Garden {
    fn new() -> Garden {
        let (world, flora) = garden();
        let cfg = encoder_config(&world);
        let lib = models(&world);
        let (a, b) = sparse_pair(&cfg, &lib, true);
        Garden {
            fauna: Fauna::new(FaunaConfig::default()),
            feed: FieldFeed::new(pool()),
            copier: SnapshotCopier::new(0),
            snap: PackSnapshot::default(),
            a,
            b,
            ia: FeedImage::default(),
            ib: FeedImage::default(),
            now: 0.0,
            window: f64::from(life_timing(&cfg).window()),
            cfg,
            lib,
            world,
            flora,
            posts: 0,
        }
    }

    fn tick(&mut self) {
        self.world.step();
        self.flora.step_clocked(&mut self.world, 1);
    }

    fn fill(&mut self) {
        self.copier.fill_scene(&self.world.view(), self.flora.view(), self.fauna.view(), &mut self.feed, &mut self.snap);
    }

    /// One op, its post and every check of it.
    fn run(&mut self, op: Op, met: &mut Met) {
        let mut walk = Walk::Any;
        let mut dt = 0.05;
        let site = |x: u8, z: u8| (i64::from(x), 2u32, u32::from(z));
        match op {
            Op::Step(n) => {
                for _ in 0..n {
                    self.tick();
                }
                walk = Walk::Sparse;
            }
            Op::Dig(x, z) | Op::Lay(x, z) => {
                let (x, y, z) = site(x, z);
                let material = if matches!(op, Op::Dig(..)) { Material::Air } else { Material::Soil };
                self.world.apply(WorldCommand::SetMaterial { x, y, z, material });
                self.tick();
            }
            Op::Log(x, z) => {
                self.flora.deposit(Site { x: u32::from(x), y: 2, z: u32::from(z) }, Deposit { kind: DepositKind::DeadWood, organic: 2.0, mineral: 0.0, energy: 0.0 });
                self.tick();
            }
            Op::Clear(x, z) => {
                if self.flora.apply(&self.world, Command::Clear { x: i64::from(x), z: u32::from(z) }) {
                    walk = Walk::Full;
                }
            }
            Op::Seed(x, z, glowcap) => {
                let species = if glowcap { Species::Glowcap } else { Species::Springturf };
                let wood = self.flora.config().species(species).wood_max * 0.6;
                if self.flora.apply(&self.world, Command::Seed { x: i64::from(x), z: u32::from(z), species, wood }) {
                    walk = Walk::Full;
                }
            }
            Op::Refill => {
                self.tick();
                self.fill();
                self.tick();
            }
            Op::Stale => {
                let mut other = PackSnapshot::default();
                self.copier.fill_scene(&self.world.view(), self.flora.view(), self.fauna.view(), &mut self.feed, &mut other);
                let _ = other.take_feed();
                self.tick();
                walk = Walk::Full;
            }
            Op::Foreign => {
                self.copier = SnapshotCopier::new(0);
                self.snap = PackSnapshot::default();
                self.feed.reset();
                self.tick();
                walk = Walk::Full;
            }
            Op::Quiet => {
                dt = self.window * 0.4;
                walk = Walk::Sparse;
            }
            Op::Rebase => {
                self.tick();
                dt = REBASE_S + 0.25;
                walk = Walk::Sparse;
            }
            Op::Install => {
                self.tick();
                self.feed.reset();
            }
            Op::Beside(k, d, kind) => {
                let fungi: Vec<(Site, u64)> = self.flora.view().stands.iter().filter(|s| s.place == FaceLayer::Fungus).map(|s| (s.site, s.id)).collect();
                if !fungi.is_empty() {
                    let (s, id) = fungi[usize::from(k) % fungi.len()];
                    let (dx, dz) = [(1i64, 0i64), (0, 1), (-1, 0), (0, -1)][usize::from(d)];
                    // An even `d` aims at the face the fungus is drawn on, as the receiver
                    // shows it (when drawn beside its own); an odd one at neighbour `d`.
                    let drawn = self.a.slots().get(id).and_then(|t| self.ia.instances.get(&t)).map(|r| ((r.anchor & 4095) as i64, ((r.anchor >> 22) & 1023) as i64));
                    let (x, z) = match drawn {
                        Some((x, z)) if d % 2 == 0 && (x, z) != (i64::from(s.x), i64::from(s.z)) => (x, z),
                        _ => ((i64::from(s.x) + dx).rem_euclid(24), i64::from(s.z) + dz),
                    };
                    if (0..10).contains(&z) {
                        let z = z as u32;
                        match kind {
                            0 | 1 => {
                                let material = if kind == 0 { Material::Air } else { Material::Soil };
                                self.world.apply(WorldCommand::SetMaterial { x, y: s.y, z, material });
                            }
                            _ => {
                                self.flora.deposit(Site { x: x as u32, y: s.y, z }, Deposit { kind: DepositKind::DeadWood, organic: 2.0, mineral: 0.0, energy: 0.0 });
                            }
                        }
                    }
                }
                self.tick();
            }
            Op::Graze(k, f) => {
                let plants: Vec<(Site, f64)> = self.flora.view().stands.iter().filter(|s| s.place == FaceLayer::Plant && s.foliage > 0.0).map(|s| (s.site, s.foliage)).collect();
                if !plants.is_empty() {
                    let (site, foliage) = plants[usize::from(k) % plants.len()];
                    let _ = self.flora.take_foliage(site, foliage * f64::from(f) / 16.0);
                }
                self.tick();
                walk = Walk::Sparse;
            }
        }
        self.now += dt;
        let now = self.now;
        self.fill();
        let what = format!("post {} ({op:?})", self.posts);
        if self.posts == 0 {
            // The first post: nothing read before it.
            walk = Walk::Full;
        }
        let (pa, pb) = if matches!(op, Op::Install) {
            let pa = self.a.whole_snapshot(&mut self.snap, now);
            let (view, f, fa) = self.snap.scene_views();
            let pb = self.b.whole(&view, f, fa, pa.fields.clone(), now);
            (pa, pb)
        } else {
            let (material, fields) = self.snap.take_feed();
            let pa = self.a.encode_parts(&self.snap, material.clone(), fields.clone(), now);
            let pb = self.b.encode_parts(&self.snap, material, fields, now);
            (pa, pb)
        };
        self.posts += 1;
        match walk {
            Walk::Sparse => assert!(pa.sparse, "{what}: an ordinary version after one the encoder read is followed, not walked whole"),
            Walk::Full => assert!(!pa.sparse, "{what}: a description the encoder cannot trust is walked whole"),
            Walk::Any => {}
        }
        assert!(!pb.sparse, "{what}: the full twin walks whole");
        met.over_flags += over_flags(&pa, &self.ia);
        let mut bad = broken_promises(&pa, &self.ia, &format!("{what} sparse"));
        bad.extend(broken_promises(&pb, &self.ib, &format!("{what} full")));
        self.ia.apply(&pa);
        self.ib.apply(&pb);
        bad.extend(overdue(&self.ia, pa.epoch, self.window, now, &format!("{what} sparse")));
        bad.extend(overdue(&self.ib, pb.epoch, self.window, now, &format!("{what} full")));
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        if self.ia != self.ib {
            let mut slots: Vec<u32> = self.ia.instances.keys().chain(self.ib.instances.keys()).copied().collect();
            slots.sort_unstable();
            slots.dedup();
            let differ: Vec<(u32, Option<u64>, Option<u64>)> = slots
                .into_iter()
                .filter(|s| self.ia.instances.get(s) != self.ib.instances.get(s))
                .map(|s| (s, self.ia.instances.get(&s).map(Instance::stand_id), self.ib.instances.get(&s).map(Instance::stand_id)))
                .collect();
            panic!("{what}: the sparse image is not the full walk's: instances differ at {differ:?}; marks equal {}; slots equal {}", self.ia.marks == self.ib.marks, self.ia.slots == self.ib.slots);
        }
        let (view, f, _) = self.snap.scene_views();
        assert_eq!(self.a.vine_mismatches(&view, f), 0, "{what}: the vine tiles are the cover's whole redraw");
        let mut scan = Vec::new();
        super::super::super::fine_bloomcrowns(f, &mut scan);
        assert_eq!(self.a.fine_bloomcrowns(), &scan[..], "{what}: the fine list is a scan's");
        if self.posts % 6 == 0 {
            self.fresh(&what);
            met.fresh_checks += 1;
        }
        met.posts += 1;
        if pa.sparse {
            met.sparse += 1;
            met.dependants += pa.visits.dependants;
            met.due += pa.visits.due;
        }
        met.vines_local += usize::from(pa.vine_voxels.is_some_and(|n| n > 0));
        met.removes += pa.removes.len();
        for c in pa.changes.iter().filter(|_| !pa.instances_whole) {
            met.new_slots += usize::from(c.bits & change::NEW != 0);
            met.leaving += usize::from(c.bits & change::LEAVING != 0);
            met.geometry += usize::from(c.bits & change::GEOMETRY != 0 && c.bits & change::NEW == 0);
            met.appearance_only += usize::from(c.bits & change::APPEARANCE != 0 && c.bits & change::GEOMETRY == 0);
            met.epoch += usize::from(c.bits & change::EPOCH != 0);
        }
    }

    /// The live stands and marks against a fresh encoder's whole of the same world.
    fn fresh(&self, what: &str) {
        let (view, f, fa) = self.snap.scene_views();
        let mut fresh = Encoder::new(&self.cfg, self.lib.clone()).unwrap();
        fresh.set_vine_tiles(true);
        let mut want = FeedImage::default();
        want.apply(&fresh.whole(&view, f, fa, FieldDelta::default(), self.now));
        let (got, exp) = (live_looks(&self.ia), live_looks(&want));
        if got != exp {
            let ids = |v: &[(u64, Look)]| v.iter().map(|e| e.0).collect::<Vec<_>>();
            let differ: Vec<u64> = exp.iter().filter(|e| !got.contains(e)).map(|e| e.0).chain(got.iter().filter(|e| !exp.contains(e)).map(|e| e.0)).collect();
            panic!("{what}: the live stands are not a fresh whole's: differ {differ:?} (held {:?}, fresh {:?})", ids(&got), ids(&exp));
        }
        assert!(marks_of(&self.ia) == marks_of(&want), "{what}: the marks are a fresh whole's");
    }
}

fn runner(cases: u32, seed: u64) -> TestRunner {
    TestRunner::new(PropConfig { cases, rng_seed: RngSeed::Fixed(seed), failure_persistence: None, max_shrink_iters: 24, ..PropConfig::default() })
}

/// **Over random world histories the sparse encoder holds what the full walk holds, and every
/// packet keeps its promises** (the law; requirements 1 to 8): plant steps with births and
/// deaths, grazes (a consumer's take), digs and lays under and beside stands and the vine wall,
/// digs, lays and logs aimed at the face a fungus is drawn on and its neighbours (without them
/// the fungus dependants go unexercised: a walk that drops them passed), logs on glowcap
/// ground, commands, refills before a take, stale and foreign bases, quiet stretches past fades, clock
/// rebases and installs, in random order. After every post: the walk is sparse exactly when it
/// may be (ordinary versions follow, untrusted ones walk whole); both packets keep the slot
/// change promises; no record outlives its fade; the two images are equal; the vine tiles are
/// the cover's whole redraw; the fine list is a scan's. Every sixth post and so at least
/// once a case, the live stands and marks are a fresh whole's.
#[test]
fn the_sparse_encoder_holds_the_full_walk_and_keeps_its_promises_over_random_histories() {
    let met = RefCell::new(Met::default());
    let mut runner = runner(6, 0x5e3c_0de5);
    let result = runner.run(&prop::collection::vec(op(), 36..56), |ops| {
        let mut g = Garden::new();
        let mut m = met.borrow_mut();
        g.run(Op::Step(1), &mut m);
        let drawn = |s: Species| g.ia.instances.values().filter(|r| (r.bits >> SPECIES_SHIFT) & 0xFF == s.index() as u32).count();
        let under = g.flora.view().stands.iter().filter(|s| s.place == FaceLayer::Under).count();
        assert!(drawn(Species::Glowcap) >= 3 && under >= 2, "fixture: fungi drawn ({}) and plants beneath ({under})", drawn(Species::Glowcap));
        for &op in &ops {
            g.run(op, &mut m);
        }
        g.fresh("the end");
        Ok(())
    });
    let met = met.into_inner();
    eprintln!("{met:?}");
    if let Err(e) = result {
        panic!("{e}");
    }
    assert!(met.sparse * 2 >= met.posts, "fixture: most posts follow their description ({met:?})");
    assert!(met.dependants > 0 && met.due > 0, "fixture: dependants found and fades came due ({met:?})");
    assert!(met.removes > 0 && met.new_slots > 0 && met.leaving > 0, "fixture: stands came and went ({met:?})");
    assert!(met.vines_local > 0, "fixture: vine tiles moved locally ({met:?})");
    assert!(met.epoch > 0, "fixture: a rebase met a fading record ({met:?})");
    assert_eq!(met.over_flags, 0, "GEOMETRY only where a kept cell, the anchor, turn or shape moved ({met:?})");
}

// EDITOR-VANISH-TESTS: a paused version against the running fades.
#[path = "encode_vanish_independent.rs"]
mod vanish_independent;

/// The old and new plants have different neighbours. Neither fungus is in
/// the edit, and the first now reads a log across the seam. Blocking and
/// opening that face while its log also changes must move the cap only once.
#[test]
fn sparse_perches_follow_both_ends_of_a_splice_then_the_log_across_the_seam() {
    use cubarium_voxel_flora::Ground;

    let mut world = level(24, 8);
    // At the front edge leave just one neighbour for each fungus, x=23 and x=9.
    for (x, z) in [(1, 0), (0, 1), (7, 0), (8, 1)] {
        world.apply(WorldCommand::SetMaterial { x, y: 3, z, material: Material::Rock });
    }
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..Default::default() });
    for x in [0, 8] {
        for species in [Species::Umbrellafrond, Species::Glowcap] {
            let wood = flora.config().species(species).wood_max * 0.6;
            assert!(flora.apply(&world, Command::Seed { x, z: 0, species, wood }));
        }
    }
    let all = flora.view();
    assert_eq!(all.stands.len(), 4, "two shared faces");
    let [plant0, cap0, plant8, cap8] = [0, 1, 2, 3].map(|i| all.stands[i]);
    let old = [cap0, plant8, cap8];
    let new = [plant0, cap0, cap8];
    let swap = StandChanges {
        splices: Some(Splices::removing(3, &[1]).then(&Splices::inserting(3, &[0]))),
        removed: vec![plant8.id], inserted: vec![plant0.id], stands: vec![0], ..quiet(3)
    };
    let seam = Site { x: 23, y: 2, z: 0 };
    let mut log = [Ground::new(seam, 0.)];
    log[0].dead_wood = 1.;
    let ground = StandChanges { ground: vec![seam], ..quiet(3) };
    let mut cfg = encoder_config(&world);
    cfg.render.fine.plants = vec![Species::Glowcap.name().into()];
    let mut enc = Encoder::new(&cfg, models(&world)).unwrap();
    let mut image = FeedImage::default();
    let mut check = |world: &World, stands: &[Stand], logs: &[Ground], edit: Option<&StandChanges>, roots: [[u32; 3]; 2]| {
        let view = FloraView { stands: stands.into(), ground: logs, ..all };
        let packet = enc.encode_since(&world.view(), view, fauna.view(), 0., edit);
        assert_eq!(packet.sparse, edit.is_some());
        let bad = broken_promises(&packet, &image, "perch");
        assert!(bad.is_empty(), "{bad:?}");
        image.apply(&packet);
        let rows = enc.published_plants();
        assert_eq!(rows.len(), 2);
        for ((id, [x, y, z]), row) in [cap0.id, cap8.id].into_iter().zip(roots).zip(rows.iter()) {
            assert_eq!((row.stand, row.root), (id, [x, y, z].map(i64::from)));
            let anchors: Vec<_> = image.instances.values().filter(|r| r.stand_id() == id && !r.leaving()).map(|r| r.anchor).collect();
            assert_eq!(anchors, [pack_anchor(x, y, z)], "glowcap {id}");
        }
    };
    check(&world, &old, &[], None, [[0, 3, 0], [9, 3, 0]]);
    check(&world, &new, &[], Some(&swap), [[23, 3, 0], [8, 3, 0]]);
    check(&world, &new, &log, Some(&ground), [[23, 4, 0], [8, 3, 0]]);
    world.apply(WorldCommand::SetMaterial { x: 23, y: 3, z: 0, material: Material::Rock });
    check(&world, &new, &[], Some(&ground), [[0, 3, 0], [8, 3, 0]]);
    world.apply(WorldCommand::SetMaterial { x: 23, y: 3, z: 0, material: Material::Air });
    check(&world, &new, &log, Some(&ground), [[23, 4, 0], [8, 3, 0]]);
}

/// The fungus itself is listed on each growth step. It can also be a
/// dependant of that same edit, even when its drawing crosses the seam.
#[test]
fn sparse_glowcap_tracks_its_perch_through_growth_and_regrowth() {
    use cubarium_voxel_flora::Ground;

    let mut world = level(24, 8);
    // At the front edge only the wrapped neighbour can take the cap.
    for (x, z) in [(1, 0), (0, 1)] {
        world.apply(WorldCommand::SetMaterial { x, y: 3, z, material: Material::Rock });
    }
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..Default::default() });
    for species in [Species::Umbrellafrond, Species::Glowcap] {
        let wood = flora.config().species(species).wood_max * 0.6;
        assert!(flora.apply(&world, Command::Seed { x: 0, z: 0, species, wood }));
    }
    let all = flora.view();
    let (plant, cap) = (all.stands[0], all.stands[1]);
    let sc = all.config.species(Species::Glowcap);
    let small = Stand { foliage: (cap.foliage + sc.alpha * sc.alive_min) * 0.5, ..cap };
    let bare = Stand { foliage: 0., ..cap };
    let seam = Site { x: 23, y: 2, z: 0 };
    let mut log = [Ground::new(seam, 0.)];
    log[0].dead_wood = 1.;

    let mut cfg = encoder_config(&world);
    cfg.render.fine.plants = vec![Species::Glowcap.name().into()];
    let (mut sparse, mut full) = sparse_pair(&cfg, &models(&world), false);
    let mut image = FeedImage::default();
    let dt = f64::from(life_timing(&cfg).window()) / 8.;
    let mut now = 0.;
    let mut post = |world: &World, stands: &[Stand], ground: &[Ground], edit: Option<&StandChanges>, root: Option<[u32; 3]>| {
        let view = FloraView { stands: stands.into(), ground, ..all };
        let a = sparse.encode_since(&world.view(), view, fauna.view(), now, edit);
        let b = full.encode_since(&world.view(), view, fauna.view(), now, None);
        assert_eq!(a.sparse, edit.is_some());
        super::same(&a, &b, &format!("glowcap at {now}"));
        image.apply(&a);
        let r = image.instances[&slot_of(&sparse, cap.id)];
        let rows = sparse.published_plants();
        assert_eq!(rows, full.published_plants());
        assert_eq!(r.leaving(), root.is_none(), "cap visibility at {now}");
        if let Some([x, y, z]) = root {
            assert_eq!(r.anchor, pack_anchor(x, y, z), "cap at {now}");
            assert_eq!(rows[0].root, [x, y, z].map(i64::from));
        }
        now += dt;
    };
    let arrival = StandChanges { stands: vec![0, 1], ..inserting(2, 0, plant.id) };
    let stock = StandChanges { stands: vec![1], ..quiet(2) };
    let lifted = StandChanges { ground: vec![seam], ..stock.clone() };
    post(&world, &[small], &[], None, Some([0, 3, 0]));
    post(&world, &[plant, cap], &[], Some(&arrival), Some([23, 3, 0]));
    world.apply(WorldCommand::SetMaterial { x: 23, y: 3, z: 0, material: Material::Rock });
    post(&world, &[plant, small], &[], Some(&stock), Some([0, 3, 0]));
    world.apply(WorldCommand::SetMaterial { x: 23, y: 3, z: 0, material: Material::Air });
    post(&world, &[plant, cap], &[], Some(&stock), Some([23, 3, 0]));
    post(&world, &[plant, small], &log, Some(&lifted), Some([23, 4, 0]));
    post(&world, &[plant, cap], &log, Some(&stock), Some([23, 4, 0]));

    // The log vanishes during the fade. Regrowth alone must find bare soil.
    post(&world, &[plant, bare], &log, Some(&stock), None);
    post(&world, &[plant, bare], &[], Some(&StandChanges { ground: vec![seam], ..quiet(2) }), None);
    post(&world, &[plant, small], &[], Some(&stock), Some([23, 3, 0]));
}

/// A clearing shifts the last stand, then a log lifts it before the next
/// picture. The ground edit alone must find the shifted glowcap and refresh
/// the row that changed position on the earlier, unpublished edit.
#[test]
fn fine_growth_indep_a_shifted_glowcap_takes_its_log_after_a_skipped_picture() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = three(&world);
    let species = Species::Glowcap;
    let wood = flora.config().species(species).wood_max * 0.6;
    assert!(flora.apply(&world, Command::Seed { x: 18, z: 3, species, wood }));
    let mut cfg = encoder_config(&world);
    cfg.render.fine.plants = vec![Species::Umbrellafrond.name().into(), species.name().into()];
    let mut enc = Encoder::new(&cfg, models(&world)).unwrap();
    enc.encode_since(&world.view(), flora.view(), fauna.view(), 0., None);
    let old = enc.published_plants();
    assert_eq!(old.len(), 4);
    assert_eq!(old[3].root, [18, 3, 3]);

    assert!(flora.apply(&world, Command::Clear { x: 3, z: 3 }));
    let cut = removing(4, 0, old[0].stand);
    assert!(enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.01, Some(&cut)).sparse);
    let site = Site { x: 18, y: 2, z: 3 };
    assert!(flora.deposit(site, Deposit { kind: DepositKind::DeadWood, organic: 5., mineral: 0., energy: 0. }));
    let log = StandChanges { ground: vec![site], ..quiet(3) };
    let packet = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.02, Some(&log));
    assert!(packet.sparse);
    let rows = enc.published_plants();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[..2], old[1..3]);
    assert_eq!((rows[2].stand, rows[2].plant, rows[2].root), (old[3].stand, old[3].plant, [18, 4, 3]));
}

/// A wilted stand is encoded but that packet never gets published. Its next
/// quiet packet must show the wilt, and a palette edit needs no stand change.
#[test]
fn fine_picture_keeps_an_unpublished_wilt_and_reads_a_new_cured_colour() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let flora = three(&world);
    let species = Species::Umbrellafrond;
    let mut cfg = encoder_config(&world);
    cfg.render.fine.plants = vec![species.name().into()];
    let lib = models(&world);
    let mut encoder = Encoder::new(&cfg, lib.clone()).unwrap();
    let mut stands = flora.view().stands.to_vec();
    stands[1].moisture = 1.;
    let mut colours = flora.config().clone();
    colours.species_mut(species).cured_srgb = 0x112233;
    let initial = FloraView { stands: (&stands).into(), config: &colours, ..flora.view() };
    encoder.encode_since(&world.view(), initial, fauna.view(), 0., None);
    let first = encoder.published_plants();
    assert_eq!(first.len(), 3);

    stands[1].moisture = 0.;
    let wilted = FloraView { stands: (&stands).into(), config: &colours, ..flora.view() };
    let changed = StandChanges { stands: vec![1], ..quiet(3) };
    let edit = encoder.encode_since(&world.view(), wilted, fauna.view(), 0.01, Some(&changed));
    assert!(edit.sparse && edit.upserts.iter().any(|r| r.stand_id() == first[1].stand));
    let next = encoder.encode_since(&world.view(), wilted, fauna.view(), 0.02, Some(&quiet(3)));
    assert!(next.sparse && next.upserts.is_empty());
    let rows = encoder.published_plants();
    assert_eq!([rows[0], rows[2]], [first[0], first[2]]);
    assert_ne!(rows[1].fine.unwrap().look, first[1].fine.unwrap().look);
    assert_eq!(rows[1].plant, first[1].plant);

    colours.species_mut(species).cured_srgb = 0x445566;
    let recoloured = FloraView { stands: (&stands).into(), config: &colours, ..flora.view() };
    let palette = encoder.encode_since(&world.view(), recoloured, fauna.view(), 0.03, Some(&quiet(3)));
    assert!(palette.sparse && palette.upserts.is_empty());
    let current = encoder.published_plants();
    let mut fresh = Encoder::new(&cfg, lib).unwrap();
    fresh.encode_since(&world.view(), recoloured, fauna.view(), 0.03, None);
    assert_eq!(current, fresh.published_plants());
    assert!(current.iter().all(|p| p.fine.unwrap().straw == 0x445566));
    assert!(first.iter().all(|p| p.fine.unwrap().straw == 0x112233));
}

/// The stand list never changes. A capless fungus between visible plants
/// gains its first slot in an encode the camera misses.
#[test]
fn fine_publication_inserts_new_caps_in_place_after_skipping_their_first_picture() {
    let world = level(24, 8);
    let mut flora = three(&world);
    let fauna = Fauna::new(FaunaConfig::default());
    let species = Species::Glowcap;
    let wood = flora.config().species(species).wood_max * 0.6;
    assert!(flora.apply(&world, Command::Seed { x: 6, z: 3, species, wood }));
    let mut cfg = encoder_config(&world);
    cfg.render.fine.plants = vec![Species::Umbrellafrond.name().into(), species.name().into()];
    let mut enc = Encoder::new(&cfg, models(&world)).unwrap();
    let mut bare = flora.view().stands.to_vec();
    let id = bare[1].id;
    assert_eq!(bare[1].species, species);
    bare[1].foliage = 0.;
    let hidden = FloraView { stands: (&bare).into(), ..flora.view() };
    enc.encode_since(&world.view(), hidden, fauna.view(), 0., None);
    let held = enc.published_plants();
    assert_eq!(held.iter().map(|r| r.root[0]).collect::<Vec<_>>(), [3, 8, 13]);
    assert!(enc.slots().get(id).is_none());

    let growth = StandChanges { stands: vec![1], ..quiet(4) };
    let edit = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.01, Some(&growth));
    assert!(edit.sparse);
    let slot = slot_of(&enc, id);
    let next = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.02, Some(&quiet(4)));
    assert!(next.sparse && next.upserts.is_empty());
    let shown = enc.published_plants();
    assert_eq!(shown.len(), 4);
    assert_eq!((shown[1].stand, shown[1].plant, shown[1].root), (id, slot, [6, 3, 3]));
    assert!(shown[1].fine.is_some());
    assert_eq!([shown[0], shown[2], shown[3]], held.as_slice());
}

/// The dry vine's owner changes in the skipped picture. Its two face
/// records stay identical, and the last step changes no drawing inputs.
#[test]
fn fine_publication_carries_dormancy_to_both_vine_views_across_a_skipped_snapshot() {
    let mut world = plot(24, 10, 0.25, |_| 0.);
    let mut config = FloraConfig { voxel_m: 0.25, step_every: 1, plant_slices: 1, ..Default::default() };
    config.latticevine.dry_spell_s = 0.001;
    config.latticevine.leaf_fall_s = 1e20; // No measurable loss of leaf in two ticks.
    let mut flora = Flora::new(config);
    let fauna = Fauna::new(FaunaConfig::default());
    let face = |y| Face::new(16, y, 6, FaceDir::NegZ);
    let seed = VineSeed { root: Site { x: 16, y: 2, z: 5 }, first: face(3), reserve: 20., lineage: None };
    let id = flora.seed_vine(&world, seed).unwrap();
    assert!(flora.cover_face(&world, id, face(4), 1.));
    let mut copier = SnapshotCopier::new(0);
    let mut feed = FieldFeed::new(pool());
    let mut snap = PackSnapshot::default();
    let cfg = encoder_config(&world);
    let lib = models(&world);
    let mut enc = Encoder::new(&cfg, lib.clone()).unwrap();
    enc.set_vine_tiles(false);
    copier.fill_live_scene(&world.view(), &flora, &fauna, &mut feed, &mut snap);
    enc.encode_snapshot(&mut snap, 0.);
    let first = snap.shared_cover().unwrap().clone();
    let colours = |e: &Encoder| [3, 4].map(|y| e.stands.style(e.stands.at(16, y, 5)).unwrap());
    let bakes = |s: &crate::voxel::vine_fine::live::Source| {
        s.bricks.keys().map(|&b| (b, s.bake(b, 0))).collect::<std::collections::BTreeMap<_, _>>()
    };
    let green = colours(&enc);
    let held = enc.vine_detail.source.clone().unwrap();
    let leafy = bakes(&held);
    for _ in 0..2 {
        world.step();
        flora.step_clocked(&mut world, 1);
        copier.fill_live_scene(&world.view(), &flora, &fauna, &mut feed, &mut snap);
    }
    let last = snap.shared_cover().unwrap();
    assert!(!first.vine(id).unwrap().dormant && last.vine(id).unwrap().dormant);
    assert_eq!(first.faces(), last.faces());
    assert_eq!(last.drawn_since(&Arc::downgrade(&first)).unwrap(), [0, 1]);
    enc.encode_snapshot(&mut snap, 0.1);
    let mut fresh = Encoder::new(&cfg, lib).unwrap();
    fresh.set_vine_tiles(false);
    fresh.encode_since(&world.view(), flora.view(), fauna.view(), 0.1, None);
    let bare = colours(&fresh);
    assert!(green.iter().zip(bare).all(|(a, b)| *a != b));
    assert_eq!(colours(&enc), bare);
    let dormant = bakes(fresh.vine_detail.source.as_ref().unwrap());
    assert_ne!(leafy, dormant);
    assert_eq!(bakes(enc.vine_detail.source.as_ref().unwrap()), dormant);
    assert_eq!(bakes(&held), leafy);
}
