//! SIM3X-SMELL, the independent test pass: the smell fields still update every 0.5 s by
//! main's rule, and read their sources once every `fauna.cue.field_period_s`, holding them
//! between reads (brief SIM3X-SMELL-2).
//!
//! The laws, from the brief:
//! - at a knob of 0.5 s every update reads its sources, so the field is main's rule on the
//!   sources as they stand at each update;
//! - otherwise an update emits the sources as they stood at the field's last read, the read
//!   falls once a period on the cadence table's tick, and a source that appears, moves or is
//!   eaten is smelled at most one period late; a source that is gone stops emitting at the
//!   next read, so the field fades to nothing (no smell from nothing, never negative);
//! - a layer saved and loaded at any tick steps as the one never saved;
//! - a terrain edit between reads carries the held sources by cell: none is left on a cell
//!   that is no longer a support face;
//! - the scent field, unwanted across its read and wanted again, reads afresh;
//! - a live change of the knob moves the reads onto the new spacing at once, with at most
//!   the one extra read the change itself causes;
//! - the fungal field's two stands on one face hold their summed emission.
//!
//! The oracle for the field values is the diffusion rule itself, written out here densely
//! from the senses' module note and `design/voxel-senses.md` §1 (emit, decay by the
//! half-life over 0.5 s, then keep `1 - f` and take `f` of the four-neighbour mean, a
//! non-wrapping edge reflecting; values under the threshold dropped), not the field's code.

use crate::senses::{DetritusField, SavedSenses, Senses};
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::cadence::{FAUNA_FIELDS, fauna_field_scans, on_phase};
use cubarium_voxel::statecodec::{decode, encode};
use cubarium_voxel::{CellEdit, Config as VoxelConfig, Material, World, fixture as world_fixture};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

/// The scan period a knob value means, worked by hand from its registry row ("rounded to
/// whole 0.5 s updates; 0.5 reads them every update"), in fauna ticks (20 a second).
const KNOBS: [(f64, u64); 5] = [(0.5, 10), (0.7, 10), (1.0, 20), (2.0, 40), (7.0, 140)];

fn top(world: &World, x: u32, z: u32) -> Site {
    let y = world.view().highest_support_in(i64::from(x), z, 0, world.config().height).expect("a support face");
    Site { x, y, z }
}

fn lay(world: &World, flora: &mut Flora, x: u32, z: u32, kind: DepositKind, organic: f64) {
    let deposit = Deposit { kind, organic, mineral: 0.02 * organic, energy: 2.0 * organic };
    assert!(flora.deposit(top(world, x, z), deposit), "deposit at ({x}, {z})");
}

fn eat(world: &World, flora: &mut Flora, x: u32, z: u32) {
    let s = top(world, x, z);
    flora.take_litter(s, f64::MAX);
    flora.take_carrion(s, f64::MAX);
    let left = flora.view().ground_at(s).map_or(0.0, |g| g.litter + g.carrion);
    assert_eq!(left, 0.0, "({x}, {z}) emptied");
}

// ------------------------------------------------------------------ the rule by hand

/// The detritus field on a flat `w × d` plain (one support face a column, `x` wrapping),
/// dense, by the rule.
struct Rule {
    w: usize,
    d: usize,
    wrap_z: bool,
    val: Vec<f64>,
}

impl Rule {
    fn new(world: &World) -> Rule {
        let c = world.config();
        let (w, d) = (c.width as usize, c.depth as usize);
        Rule { w, d, wrap_z: c.wrap().wrap_z, val: vec![0.0; w * d] }
    }

    /// Each face's emission per update: `min((litter + carrion) / emit_reference, 1)` × 0.5 s.
    fn emission(&self, flora: &Flora, cue: &crate::CueConfig) -> Vec<f64> {
        let mut e = vec![0.0; self.w * self.d];
        for g in flora.view().ground.iter().filter(|g| g.litter > 0.0 || g.carrion > 0.0) {
            e[g.site.x as usize + self.w * g.site.z as usize] = ((g.litter + g.carrion) / cue.emit_reference).min(1.0) * 0.5;
        }
        e
    }

    fn update(&mut self, emit: &[f64], cue: &crate::CueConfig) {
        let decay = (-(std::f64::consts::LN_2 * 0.5 / cue.half_life_s)).exp();
        let f = cue.diffuse_fraction;
        let (w, d) = (self.w, self.d);
        let p: Vec<f64> = self.val.iter().zip(emit).map(|(v, e)| (v + e) * decay).collect();
        for z in 0..d {
            for x in 0..w {
                let i = x + w * z;
                let mut total = p[(x + 1) % w + w * z] + p[(x + w - 1) % w + w * z];
                for dz in [-1i64, 1] {
                    let nz = z as i64 + dz;
                    total += if (0..d as i64).contains(&nz) {
                        p[x + w * nz as usize]
                    } else if self.wrap_z {
                        p[x + w * nz.rem_euclid(d as i64) as usize]
                    } else {
                        p[i]
                    };
                }
                let u = (1.0 - f) * p[i] + f * total / 4.0;
                self.val[i] = if u >= cue.threshold { u } else { 0.0 };
            }
        }
    }
}

/// The piles of the changing run, laid, eaten and moved before fauna tick `t`, on faces at
/// the plain's edges and seam too; everything is eaten before tick 301.
fn piles(world: &World, flora: &mut Flora, t: u64) {
    use DepositKind::{Carrion, Litter};
    match t {
        1 => {
            lay(world, flora, 1, 1, Litter, 0.02);
            lay(world, flora, 5, 3, Litter, 0.2);
            lay(world, flora, 6, 0, Carrion, 0.01);
        }
        3 => lay(world, flora, 3, 4, Litter, 0.03),
        42 => eat(world, flora, 5, 3),
        50 => {
            eat(world, flora, 1, 1);
            lay(world, flora, 2, 5, Litter, 0.02);
        }
        77 => lay(world, flora, 7, 2, Carrion, 0.04),
        131 => eat(world, flora, 3, 4),
        200 => lay(world, flora, 4, 1, Litter, 0.01),
        301 => {
            for (x, z) in [(6, 0), (2, 5), (7, 2), (4, 1)] {
                eat(world, flora, x, z);
            }
        }
        _ => {}
    }
}

/// **The stage's detritus field is the rule on the piles as they stood at its last read, at
/// every knob; at 0.5 s (and 0.7 s, which rounds to it) that is every update, main's
/// behaviour; and once the piles are gone it fades to nothing.** Fauna stepped with no
/// animals on an 8 × 6 ring plain, piles laid, eaten and moved over 300 ticks (on, before and
/// after the read ticks, at the seam and the non-wrapping edges). The rule's field is fed the
/// piles read at the field's first update and at each update on the cadence table's read
/// tick (`fauna_field_scans`, at the hand-worked period of the knob). After every tick every
/// face equals the rule's to 1e-12 (the same sums, the neighbours' order aside), is finite
/// and never negative; and 800 ticks after the last pile went every face is zero.
/// Catches a read every update at 2 s, no read at 0.5 s, a read on the wrong tick or period
/// (a field handed another field's period, a knob rounded the wrong way), a held source
/// emitting twice or not at all, and a gone pile smelled for ever.
#[test]
fn the_stage_field_is_the_rule_on_the_piles_at_its_last_read_at_every_knob() {
    for (knob, every) in KNOBS {
        let world = world_fixture::flat(world_fixture::ring(8, 6, 6), 1);
        let mut flora = Flora::new(FloraConfig::default());
        let mut config = FaunaConfig::default();
        config.cue.field_period_s = knob;
        let cue = config.cue;
        let mut fauna = Fauna::new(config);
        let mut senses = Senses::with_cue(cue);
        let mut rule = Rule::new(&world);
        // The rule fed the piles as they stand at every update: what a field reading at every
        // update would hold; the held field must differ from it somewhere when it holds.
        let (mut live, mut lagged) = (Rule::new(&world), false);
        let mut read: Option<Vec<f64>> = None;
        let scan = fauna_field_scans(every)[0];
        let (mut epoch, mut last_update, mut reads, mut peak) = (senses.field.epoch, None::<u64>, 0, 0.0f64);
        let view = world.view();
        for t in 1..=1300u64 {
            piles(&world, &mut flora, t);
            fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
            assert_eq!(fauna.core().tick, t);
            if senses.field.epoch != epoch {
                epoch = senses.field.epoch;
                if let Some(l) = last_update {
                    assert_eq!(t - l, 10, "knob {knob}: the detritus field updates every 0.5 s");
                }
                last_update = Some(t);
                if read.is_none() || on_phase(t, every, scan) {
                    read = Some(rule.emission(&flora, &cue));
                    reads += 1;
                }
                rule.update(read.as_ref().unwrap(), &cue);
                live.update(&live.emission(&flora, &cue), &cue);
                lagged |= live.val != rule.val;
            }
            for x in 0..8u32 {
                for z in 0..6u32 {
                    let s = top(&world, x, z);
                    let got = senses.field.value_at(view.config.index(i64::from(x), s.y, z));
                    let want = rule.val[x as usize + 8 * z as usize];
                    assert!(got.is_finite() && got >= 0.0, "knob {knob}, tick {t}, face ({x}, {z}): {got}");
                    assert!((got - want).abs() <= 1e-12, "knob {knob}, tick {t}, face ({x}, {z}): the field {got}, the rule on the piles at its last read {want}");
                    peak = peak.max(got);
                }
            }
        }
        assert!(peak > 0.01, "knob {knob}: non-vacuous, the piles were smelled ({peak})");
        assert!(reads >= 1300 / every - 1, "knob {knob}: {reads} reads in 1300 ticks");
        assert!(rule.val.iter().all(|&v| v == 0.0), "knob {knob}: the rule's field faded (the run is long enough)");
        assert_eq!(lagged, every > 10, "knob {knob}: the piles read at the last read differ from the piles now at some update exactly when the reads are spaced");
    }
}

// ------------------------------------------------------------------ the knob, live

/// **A knob changed in mid-run moves the reads onto the new spacing at once.** The three cue
/// fields stepped through the stage over 1100 ticks with the knob changed between ticks to
/// 1, 7, 0.5, 0.7 and back to 2 s, at ticks off every read. In each stretch a field reads on
/// every one of its updates that falls on the new period's read tick (no read skipped), and
/// on no other update but possibly the first of the stretch (the change itself may cause one
/// read); no two fields read on one tick. The knob's rounding is the registry row's, worked by
/// hand. Catches a change that waits for the old period to run out, reads at the old spacing,
/// or reads on every update after a change.
#[test]
fn a_live_knob_change_moves_the_reads_onto_the_new_spacing() {
    for (knob, every) in KNOBS.into_iter().chain([(0.74, 10), (0.76, 20), (0.25, 10)]) {
        let cue = crate::CueConfig { field_period_s: knob, ..crate::CueConfig::default() };
        assert_eq!(crate::senses::source_scan_ticks(&cue), every, "knob {knob} s");
    }
    let world = world_fixture::flat(world_fixture::ring(8, 6, 6), 1);
    let mut flora = Flora::new(FloraConfig::default());
    lay(&world, &mut flora, 3, 3, DepositKind::Litter, 0.05);
    let mut config = FaunaConfig::default();
    config.cue.field_period_s = 2.0;
    let mut senses = Senses::with_cue(config.cue);
    let mut fauna = Fauna::new(config);
    // (first tick under the knob, knob, its period in ticks)
    let stretches: [(u64, f64, u64); 6] = [(1, 2.0, 40), (97, 1.0, 20), (233, 7.0, 140), (611, 0.5, 10), (704, 0.7, 10), (803, 2.0, 40)];
    let end = 1100u64;
    let state = |s: &Senses| [&s.field, &s.fungal, &s.film].map(|f: &DetritusField| (f.epoch, f.held_period));
    let mut was = state(&senses);
    let mut reads_in: Vec<[Vec<u64>; 3]> = vec![Default::default(); stretches.len()];
    let mut updates_in: Vec<[Vec<u64>; 3]> = vec![Default::default(); stretches.len()];
    let mut k_stretch = 0;
    for t in 1..=end {
        if k_stretch + 1 < stretches.len() && stretches[k_stretch + 1].0 == t {
            k_stretch += 1;
            fauna.config_mut().cue.field_period_s = stretches[k_stretch].1;
        }
        fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        let now = state(&senses);
        let mut read_here = 0;
        for k in 0..3 {
            if now[k].0 != was[k].0 {
                updates_in[k_stretch][k].push(t);
                if now[k].1 != was[k].1 {
                    reads_in[k_stretch][k].push(t);
                    read_here += 1;
                }
            }
        }
        assert!(read_here <= 1, "tick {t}: {read_here} fields read their sources");
        was = now;
    }
    for (s, &(from, knob, every)) in stretches.iter().enumerate() {
        let scans = fauna_field_scans(every);
        for k in 0..3 {
            let (updates, reads) = (&updates_in[s][k], &reads_in[s][k]);
            assert!(!updates.is_empty(), "stretch from {from}: field {k} updated");
            for &t in updates {
                assert!(on_phase(t, 10, FAUNA_FIELDS[k]), "field {k} updated off its tick at {t}");
                let due = on_phase(t, every, scans[k]);
                let read = reads.contains(&t);
                if due {
                    assert!(read, "knob {knob} from tick {from}: field {k} did not read at {t}, its read tick");
                } else if read {
                    assert_eq!(t, updates[0], "knob {knob} from tick {from}: field {k} read at {t}, off its read tick and not the change's first update");
                }
            }
            assert!(!reads.is_empty(), "knob {knob} from tick {from}: field {k} read at least once");
        }
    }
}

// ------------------------------------------------------------------ terrain edits

/// A 16 × 8 plain, soil rows 1..=3 over bedrock, the faces at row 3.
fn soil_plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 16,
        depth: 8,
        height: 8,
        voxel_m: 0.25,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..VoxelConfig::default()
    });
    let mut order = Vec::new();
    for z in 0..8u32 {
        for x in 0..16i64 {
            for y in 1..=3 {
                order.push(CellEdit { x, y, z, material: Material::Soil });
            }
        }
    }
    w.apply_batch(&order);
    w
}

fn held_cells(f: &DetritusField) -> std::collections::BTreeSet<usize> {
    f.held.iter().map(|&(n, _)| f.graph.cell[n as usize]).collect()
}

/// **A terrain edit between reads carries the held sources by cell.** Six piles read at one
/// update; then, before the next update of the same period: one built over (spelled across
/// the seam at x = -1 for one of them), one whose own cell is dug, one dug *under* at the seam
/// (its cell stays a support face, and the column gains a second face, so the graph's nodes
/// are renumbered), and a ledge dug beside a pile across the seam. After that update the held
/// sources are exactly the piles whose cells are still support faces, each held on its own
/// cell; every value sits on a support face, finite and not negative; a pile far from every
/// edit reads as on a twin plain never edited; the senses saved before the edit and loaded on
/// the edited plain update to the same saved bytes; and the next read holds the same piles.
/// Catches held node numbers kept across a renumbering (emission on the wrong face), a held
/// source left on a cell built over or dug out (smell from inside the ground), and a load
/// that loses or misplaces the held sources on edited terrain.
#[test]
fn held_sources_follow_their_cells_through_edits_between_reads() {
    let mut world = soil_plain();
    let twin = world.clone();
    let mut flora = Flora::new(FloraConfig::default());
    // A far, B built over, C its cell dug, D dug under at the seam, E beside a seam ledge,
    // F built over spelled at x = -1.
    let piles = [("A", 6u32, 4u32), ("B", 10, 2), ("C", 3, 5), ("D", 0, 1), ("E", 15, 6), ("F", 15, 3)];
    for &(_, x, z) in &piles {
        lay(&world, &mut flora, x, z, DepositKind::Litter, 0.03);
    }
    let wc = world.config().clone();
    let cell = |name: &str| {
        let &(_, x, z) = piles.iter().find(|p| p.0 == name).unwrap();
        wc.index(i64::from(x), 3, z)
    };
    let cue = crate::CueConfig::default();
    let mut senses = Senses::with_cue(cue);
    let mut never = Senses::with_cue(cue);
    senses.field.update_in(&world.view(), &flora.view(), 1, Some(5));
    never.field.update_in(&twin.view(), &flora.view(), 1, Some(5));
    assert_eq!(held_cells(&senses.field).len(), 6, "setup: six piles read");
    let saved = encode(&senses.snapshot());
    let node_before = senses.field.graph.node(6, 3, 4).expect("A is a node");

    let committed = world.apply_batch(&[
        CellEdit { x: 10, y: 4, z: 2, material: Material::Soil },
        CellEdit { x: 3, y: 3, z: 5, material: Material::Air },
        CellEdit { x: 0, y: 2, z: 1, material: Material::Air },
        CellEdit { x: 0, y: 2, z: 6, material: Material::Air },
        CellEdit { x: -1, y: 4, z: 3, material: Material::Soil },
    ]);
    assert_eq!(committed.changed, 5, "every edit landed");
    let view = world.view();
    let mut loaded = Senses::restore(decode::<SavedSenses>(&saved).expect("decodes"), &view, cue);

    senses.field.update_in(&view, &flora.view(), 1, Some(5));
    never.field.update_in(&twin.view(), &flora.view(), 1, Some(5));
    loaded.field.update_in(&view, &flora.view(), 1, Some(5));
    assert_eq!(senses.field.held_period, Some(5), "the edit is no read");
    assert_ne!(senses.field.graph.node(6, 3, 4), Some(node_before), "non-vacuous: the ledges renumbered the nodes, so held node numbers must be carried by cell");

    let want: std::collections::BTreeSet<usize> = ["A", "D", "E"].into_iter().map(cell).collect();
    let support = |c: usize| {
        let (x, y, z) = view.config.coords(c);
        view.is_support(i64::from(x), y, z)
    };
    assert_eq!(held_cells(&senses.field), want, "held after the edit: the piles still on support faces, on their own cells");
    for &n in &senses.field.active {
        let c = senses.field.graph.cell[n as usize];
        let v = senses.field.value[n as usize];
        assert!(support(c), "a value on cell {c}, which is no support face");
        assert!(v.is_finite() && v >= 0.0, "cell {c}: {v}");
    }
    assert_eq!(
        senses.field.value_at(cell("A")).to_bits(),
        never.field.value_at(cell("A")).to_bits(),
        "the far pile reads as on the plain never edited"
    );
    assert!(never.field.value_at(cell("A")) > 0.0, "non-vacuous: the far pile is smelled");
    assert_eq!(encode(&loaded.snapshot()), encode(&senses.snapshot()), "saved before the edit, loaded on the edited plain: the same field after the update");

    senses.field.update_in(&view, &flora.view(), 1, Some(6));
    assert_eq!(senses.field.held_period, Some(6));
    assert_eq!(held_cells(&senses.field), want, "the next read finds the same piles");
}

// ------------------------------------------------------------------ the fungal field

/// **Two saprotroph stands on one face hold their summed emission between reads.** A glowcap
/// and a turf made saprotroph share one face (the turf seeded as a plant, then the plant
/// config turned saprotroph, so both are the fungal field's sources there), both cropped
/// below the emission reference. Read once, then one stand cropped further before an update
/// of the same period: the face's held emission is `min((a + b) / reference, 1) × 0.5 s` of
/// the two edible stocks as read, worked by hand, both before and after the crop; the field
/// equals the old update on the plants as read; the next period's read holds the new sum.
/// Catches a held emission of one stand only (the last one scanned), a sum clipped per
/// stand, and a crop between reads leaking into the held emission.
#[test]
fn two_fungal_stands_on_one_face_hold_their_summed_emission() {
    use cubarium_voxel_flora::{Command as FloraCommand, FaceLayer, Species, Trophic};
    let world = fixture::clock_off(11);
    let mut flora = Flora::new(FloraConfig::default());
    let (x, z) = (20i64, 6u32);
    let wood = flora.config().species(Species::Glowcap).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Glowcap, wood }), "a glowcap");
    let turf_wood = flora.config().species(Species::Springturf).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Springturf, wood: turf_wood }), "a turf");
    let site = Site { x: x as u32, y: fixture::SURFACE_Y, z };
    let mut c = flora.config().clone();
    c.species_mut(Species::Springturf).trophic = Trophic::Saprotroph;
    c.glowcap.mycelium_graze_fraction = 0.0;
    flora.set_config_rebinned(c);
    let mut cue = crate::CueConfig::default();
    let all = i64::MIN..=i64::MAX;
    let edible = |flora: &Flora, place: FaceLayer| {
        let fv = flora.view();
        let st = fv.stands.iter().find(|st| st.site == site && st.place == place).expect("the stand");
        fv.edible_foliage(st) + fv.edible_mycelium(st)
    };
    // Size the reference from the smaller stand's edible stock so both crop to 0.25× and sum
    // under 1× regardless of unit scale (ECO-C1 kg-dry glowcap caps are ~0.0008 kg).
    let min_edible = edible(&flora, FaceLayer::Fungus).min(edible(&flora, FaceLayer::Plant));
    assert!(min_edible > 0.0, "setup: both stands hold edible food");
    cue.emit_reference = (2.0 * min_edible).min(cue.emit_reference);
    // Crop each to a quarter of the emission reference, so the sum does not saturate.
    for place in [FaceLayer::Fungus, FaceLayer::Plant] {
        let have = edible(&flora, place);
        assert!(have > 0.25 * cue.emit_reference, "setup: {place:?} holds food ({have})");
        flora.take_foliage_of(site, place, have - 0.25 * cue.emit_reference, &all).expect("cropped");
    }
    let (a, b) = (edible(&flora, FaceLayer::Fungus), edible(&flora, FaceLayer::Plant));
    assert!(a > 0.0 && b > 0.0 && a + b < cue.emit_reference, "setup: two stocks under the reference ({a}, {b})");
    let by_hand = |a: f64, b: f64| ((a + b) / cue.emit_reference).min(1.0) * 0.5;

    let view = world.view();
    let mut field = DetritusField { cue, source: crate::senses::CueSource::Fungal, ..DetritusField::default() };
    let mut oracle = field.clone();
    let node = |f: &DetritusField| f.graph.node(x, site.y, z).expect("the face is a node");
    let held_at = |f: &DetritusField| f.held.iter().find(|h| h.0 == node(f)).map(|h| h.1);
    field.update_in(&view, &flora.view(), 1, Some(1));
    let at_read = flora.clone();
    oracle.update(&view, &at_read.view());
    assert_eq!(field.held.len(), 1, "one source face");
    assert!((held_at(&field).unwrap() - by_hand(a, b)).abs() <= 1e-15, "held {:?}, by hand {}", held_at(&field), by_hand(a, b));

    flora.take_foliage_of(site, FaceLayer::Plant, 0.5 * b, &all).expect("cropped again");
    let b2 = edible(&flora, FaceLayer::Plant);
    assert!(b2 < b, "the second crop took food");
    for _ in 0..3 {
        field.update_in(&view, &flora.view(), 1, Some(1));
        oracle.update(&view, &at_read.view());
        assert!((held_at(&field).unwrap() - by_hand(a, b)).abs() <= 1e-15, "between reads the held emission is the read's");
        assert_eq!(field.value_at(view.config.index(x, site.y, z)).to_bits(), oracle.value_at(view.config.index(x, site.y, z)).to_bits());
    }
    field.update_in(&view, &flora.view(), 1, Some(2));
    assert!((held_at(&field).unwrap() - by_hand(a, b2)).abs() <= 1e-15, "the next read holds the new sum");
}

// ------------------------------------------------------------------ the scent field

/// A plain with one smelling browser (so the scent field updates) and the knob at 2 s.
fn smelling() -> (World, Flora, Fauna) {
    let world = fixture::clock_off(29);
    let flora = Flora::new(FloraConfig::default());
    let mut config = FaunaConfig::placeholder();
    config.cue.field_period_s = 2.0;
    let t = &mut config.founders[Founder::Browser.index()].senses;
    t.live = true;
    t.smell_min = 1e-6;
    let mut fauna = Fauna::new(config);
    fixture::introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
    assert!(fauna.scent_wanted(), "setup: a lineage smells");
    (world, flora, fauna)
}

fn set_smelling(fauna: &mut Fauna, on: bool) {
    fauna.config_mut().founders[Founder::Browser.index()].senses.live = on;
    assert_eq!(fauna.scent_wanted(), on);
}

/// **The scent field unwanted across its read, and wanted again mid-period, reads the carrion
/// afresh.** Carrion P lies from the start; the field updates (and reads) while a lineage
/// smells; the smelling stops before tick 45 and resumes before tick 101, so the field misses
/// its read at tick 79; while it is unwanted P is eaten and Q laid. After every update the
/// carrion level on every face equals an oracle scent field that reads the ground at each of
/// the same updates (unchanged carrion between reads makes the two agree). Catches the field
/// laying P, read long ago, after it returns, or not smelling Q until a read tick.
#[test]
fn the_scent_field_unwanted_across_its_read_reads_afresh_when_wanted_again() {
    use crate::scent::{ScentChannel, ScentField};
    let (world, mut flora, mut fauna) = smelling();
    let view = world.view();
    lay(&world, &mut flora, 20, 6, DepositKind::Carrion, 0.3);
    let mut oracle = ScentField::default();
    let config = fauna.config().clone();
    let (mut updates, mut quiet_ok) = (0, true);
    for t in 1..=160u64 {
        match t {
            45 => set_smelling(&mut fauna, false),
            60 => {
                eat(&world, &mut flora, 20, 6);
                lay(&world, &mut flora, 34, 3, DepositKind::Carrion, 0.3);
            }
            101 => set_smelling(&mut fauna, true),
            _ => {}
        }
        let before = format!("{:?}", fauna.core().scent);
        fauna.step_with(&world, &mut flora, 1);
        let wanted = !(45..101).contains(&t);
        let due = wanted && on_phase(t, 10, FAUNA_FIELDS[3]);
        if !wanted {
            quiet_ok &= format!("{:?}", fauna.core().scent) == before;
            continue;
        }
        if !due {
            continue;
        }
        updates += 1;
        oracle.update(&view, &flora.view(), &[], &config);
        let mut q = 0.0;
        for x in 0..48u32 {
            for z in 0..12u32 {
                let s = top(&world, x, z);
                let got = fauna.core().scent.level(&view, ScentChannel::Carrion, i64::from(x), s.y, z);
                let want = oracle.level(&view, ScentChannel::Carrion, i64::from(x), s.y, z);
                assert_eq!(got.to_bits(), want.to_bits(), "tick {t}, face ({x}, {z}): carrion {got}, read afresh {want}");
                if (x, z) == (34, 3) {
                    q = got;
                }
            }
        }
        if t == 109 {
            assert!(q > 0.0, "Q, laid while the field was unwanted, is smelled at the first update back");
        }
    }
    assert!(quiet_ok, "setup: the scent field did not update while no lineage smelled");
    assert_eq!(updates, 4 + 6, "updates at 9..=39 and 109..=159");
}

// ------------------------------------------------------------------ saves

/// **A layer saved and loaded at every tick of a whole 40-tick read period steps as the
/// layer never saved.** Browsers that smell and blind ones on a plain with film everywhere,
/// litter and carrion (carrion laid and eaten inside the window, so held sources differ from
/// the ground's); the layer and its senses saved through the codecs after each tick from 30
/// to 72 (every field's read tick and the ticks either side of it: detritus 42, fungal 55,
/// film 67, scent 39), loaded, and stepped to tick 110 with the same plants: after every tick
/// the layer's save and the senses' save are the bytes of the run never saved. Catches held
/// sources (cue or carrion) or their read period left out of a save, or a loaded field that
/// rereads (or does not) where the unbroken one did not (or did).
#[test]
fn a_layer_saved_at_every_tick_of_a_read_period_steps_as_never_saved() {
    let mut world = fixture::clock_off(13);
    let mut flora = crate::reflex_test_support::plants();
    crate::reflex_test_support::seed_land_film(&mut world, &mut flora);
    for (x, z) in [(4u32, 3u32), (20, 7), (33, 2), (41, 10)] {
        lay(&world, &mut flora, x, z, DepositKind::Litter, 0.6);
    }
    lay(&world, &mut flora, 26, 5, DepositKind::Carrion, 0.3);
    let mut config = FaunaConfig::placeholder();
    let t = &mut config.founders[Founder::Browser.index()].senses;
    t.live = true;
    t.smell_min = 1e-6;
    let cue = config.cue;
    assert_eq!(crate::senses::source_scan_ticks(&cue), 40, "the default knob, 2 s");
    let mut fauna = Fauna::new(config);
    for k in 0..6u64 {
        let id = fixture::introduce(&mut fauna, &world, if k % 2 == 0 { Founder::Browser } else { Founder::Blind }, StartingStores::FULL);
        fixture::place(&mut fauna, id, 1.0 + 1.7 * k as f64, 0.5 + 0.3 * k as f64, fixture::EAST);
    }
    assert!(fauna.scent_wanted(), "setup: a lineage smells");
    let mut senses = Senses::with_cue(cue);
    let plan = |world: &World, flora: &mut Flora, t: u64| match t {
        36 => lay(world, flora, 9, 8, DepositKind::Carrion, 0.2),
        41 => eat(world, flora, 26, 5),
        60 => lay(world, flora, 30, 9, DepositKind::Carrion, 0.25),
        _ => {}
    };
    let end = 110u64;
    let mut kept: Vec<(Vec<u8>, Vec<u8>, Flora)> = vec![(fauna.save(), encode(&senses.snapshot()), flora.clone())];
    for t in 1..=end {
        plan(&world, &mut flora, t);
        fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        kept.push((fauna.save(), encode(&senses.snapshot()), flora.clone()));
    }
    assert!(kept[38].0 != kept[42].0 && kept[40].1 != kept[44].1, "non-vacuous: the layer and the fields move");
    for at in 30..=72u64 {
        let (layer, saved, plants) = &kept[at as usize];
        let mut flora = plants.clone();
        let mut fauna = Fauna::load_in_world(layer, &world).expect("the layer loads");
        let mut senses = Senses::restore(decode::<SavedSenses>(saved).expect("the senses decode"), &world.view(), cue);
        for t in at + 1..=end {
            plan(&world, &mut flora, t);
            fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
            let (want_layer, want_senses, _) = &kept[t as usize];
            assert!(&encode(&senses.snapshot()) == want_senses, "saved after tick {at}: the senses at tick {t} differ from the run never saved");
            assert!(&fauna.save() == want_layer, "saved after tick {at}: the layer at tick {t} differs from the run never saved");
        }
    }
}
