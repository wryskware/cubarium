//! DETRITUS-SPIKE, the independent test pass: the detritus cue field's dense update, its
//! parallel source scan and its site-to-node notes, checked against the requirements rather
//! than against the old update. Every expectation here comes from the field's documented
//! contract, worked by hand:
//! - **sources**: after a read, the held sources are exactly the ground entries with
//!   detritus (litter + carrion) on a support face, each emitting
//!   `min(detritus / emit_reference, 1) · UPDATE_S` at that face's cell; between reads the
//!   held ones emit (SIM3X-SMELL);
//! - **mass balance**: one update is emission, then decay by `k = exp(-ln 2 · UPDATE_S /
//!   half_life_s)`, then a nearest-neighbour mix that conserves the total (the same-height
//!   adjacency is symmetric and a missing neighbour reflects the node's own value, so every
//!   node's value enters the sums exactly four times), then a discard of values under the
//!   threshold. So `total' = k · (total + emitted) - discarded`, with
//!   `0 <= discarded < nodes · threshold`;
//! - **bounds**: every value finite, zero or at least the threshold, and listed as active;
//!   every active node and held source is a support face of the current terrain.
//!
//! The fixtures are flat rings with explicit cue numbers ([`cue`]), never the shipped defaults.

use super::super::*;

use cubarium_voxel::{Command as WorldCommand, Material, World, fixture as world_fixture};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

/// Flat ground: bedrock rows 0 and 1, so every column's support face is on row 1.
const Y: u32 = 1;

/// Explicit cue numbers for these tests: a short half-life so a field thins within a few
/// dozen updates, and a threshold high enough that thinning ends.
fn cue() -> CueConfig {
    CueConfig { emit_reference: 0.05, half_life_s: 1.0, diffuse_fraction: 0.4, threshold: 1e-4, ..CueConfig::default() }
}

fn decay(cue: &CueConfig) -> f64 {
    (-(std::f64::consts::LN_2 * UPDATE_S / cue.half_life_s)).exp()
}

fn field(cue: CueConfig) -> DetritusField {
    DetritusField { source: CueSource::Detritus, cue, ..Default::default() }
}

fn world(w: u32, d: u32) -> World {
    let world = world_fixture::flat(world_fixture::ring(w, 8, d), Y);
    assert!(world.view().is_support(0, Y, 0) && !world.view().is_support(0, Y + 1, 0), "flat ground on row {Y}");
    world
}

fn site(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// A real ground entry from the plants (so every field the scan does not read is plausible),
/// to be cloned onto other sites.
fn template() -> (Flora, Ground) {
    let mut flora = Flora::new(FloraConfig::default());
    assert!(flora.deposit(site(0, Y, 0), Deposit { kind: DepositKind::Litter, organic: 0.01, mineral: 0.0002, energy: 0.02 }));
    let g = flora.view().ground[0].clone();
    (flora, g)
}

/// A ground list from `(site, litter)` pairs, sorted by site as the plants keep it.
fn ground(template: &Ground, entries: impl IntoIterator<Item = (Site, f64)>) -> Vec<Ground> {
    let mut out: Vec<Ground> = entries
        .into_iter()
        .map(|(s, litter)| {
            let mut g = template.clone();
            g.site = s;
            g.litter = litter;
            g.carrion = 0.0;
            g
        })
        .collect();
    out.sort_by_key(|g| g.site);
    out
}

/// The oracle for one read: every entry with detritus on a support face, by cell, with its
/// emission per update, ascending by cell.
fn expected_sources(view: &VoxelView<'_>, ground: &[Ground], cue: &CueConfig) -> Vec<(usize, f64)> {
    let mut out: Vec<(usize, f64)> = ground
        .iter()
        .filter(|g| g.litter + g.carrion > 0.0)
        .filter(|g| g.site.z < view.config.depth && view.is_support(i64::from(g.site.x), g.site.y, g.site.z))
        .map(|g| {
            let cell = view.config.index(i64::from(g.site.x), g.site.y, g.site.z);
            (cell, ((g.litter + g.carrion) / cue.emit_reference).min(1.0) * UPDATE_S)
        })
        .collect();
    out.sort_by_key(|&(c, _)| c);
    out
}

fn held(f: &DetritusField) -> Vec<(usize, f64)> {
    f.snapshot().held.map(|h| h.sources).unwrap_or_default()
}

fn assert_sources(f: &DetritusField, want: &[(usize, f64)], what: &str) {
    let got = held(f);
    let cells = |v: &[(usize, f64)]| v.iter().map(|p| p.0).collect::<Vec<_>>();
    assert_eq!(cells(&got), cells(want), "{what}: the held source cells");
    for (&(c, g), &(_, w)) in got.iter().zip(want) {
        assert!((g - w).abs() <= 1e-12 * w, "{what}: cell {c} emits {g}, want {w}");
    }
}

/// The field's bounds against the terrain it was last updated on (see the module text).
fn assert_bounds(f: &DetritusField, view: &VoxelView<'_>, what: &str) {
    let n = f.graph.len();
    assert!(f.graph.current(view), "{what}: the graph is the terrain's");
    assert_eq!(f.value.len(), n, "{what}: one value per node");
    let mut listed = vec![false; n];
    for &a in &f.active {
        assert!((a as usize) < n, "{what}: active node {a} out of range ({n} nodes)");
        assert!(!listed[a as usize], "{what}: node {a} listed twice");
        listed[a as usize] = true;
    }
    let threshold = f.cue.threshold;
    for (k, &v) in f.value.iter().enumerate() {
        assert!(v.is_finite() && v >= 0.0, "{what}: node {k} holds {v}");
        assert!(v == 0.0 || v >= threshold, "{what}: node {k} holds {v} under the threshold {threshold}");
        assert!(v == 0.0 || listed[k], "{what}: node {k} holds {v} outside the active list");
    }
    let saved = f.snapshot();
    for &(cell, _) in saved.levels.iter().chain(saved.held.iter().flat_map(|h| h.sources.iter())) {
        let (x, y, z) = view.config.coords(cell);
        assert!(view.is_support(i64::from(x), y, z), "{what}: a cue or source on ({x}, {y}, {z}), no support face");
    }
}

fn total(f: &DetritusField) -> f64 {
    f.value.iter().sum()
}

fn at(f: &DetritusField, view: &VoxelView<'_>, s: Site) -> f64 {
    f.value_at(view.config.index(i64::from(s.x), s.y, s.z))
}

/// **Requirement 1.** The scan's notes are by ground position; ground entries added, removed,
/// moved, gone off the graph, or the list shrunk and regrown between reads must still give,
/// at every read, exactly the sources the ground holds, at their own cells, and between reads
/// the sources of the last read. A clone sharing the notes reads its own ground. 2048 entries
/// on 4 threads: the scan runs in two ground ranges, and an insertion or removal shifts the
/// entries across the range boundary.
#[test]
fn site_notes_follow_a_ground_list_that_shifts_between_reads() {
    let (w, d) = (64u32, 32u32);
    let world = world(w, d);
    let view = world.view();
    let (flora, t) = template();
    let cue = cue();
    let lit = |x: u32, z: u32| if (x + 2 * z) % 5 == 0 { 0.01 + 0.0005 * f64::from(x % 7) } else { 0.0 };
    // Every face but three, so there are sites to add.
    let missing = [(20u32, 7u32), (40, 9), (41, 9)];
    let base: Vec<(Site, f64)> =
        (0..w).flat_map(|x| (0..d).map(move |z| (x, z))).filter(|p| !missing.contains(p)).map(|(x, z)| (site(x, Y, z), lit(x, z))).collect();
    let g0 = ground(&t, base.iter().copied());
    // Added: a source at a missing site in the middle, shifting every later entry by one.
    let g1 = ground(&t, base.iter().copied().chain([(site(20, Y, 7), 0.04)]));
    // Removed: a source entry before the range boundary, shifting the later ones back.
    let gone = site(10, Y, 0);
    assert!(lit(10, 0) > 0.0);
    let g2 = ground(&t, g1.iter().map(|g| (g.site, g.litter)).filter(|&(s, _)| s != gone));
    // Moved: one face's litter taken and laid on its neighbour; and two entries that are no
    // node (a floating site, and one past the strip's depth).
    let (from, to) = (site(35, Y, 0), site(36, Y, 0));
    assert!(lit(35, 0) > 0.0 && lit(36, 0) == 0.0);
    let g3 = ground(
        &t,
        g2.iter()
            .map(|g| (g.site, if g.site == from { 0.0 } else if g.site == to { 0.03 } else { g.litter }))
            .chain([(site(5, 4, 5), 0.05), (site(6, Y, d + 3), 0.05)]),
    );
    // Shrunk to a handful, then the whole list again.
    let g4 = ground(&t, [(site(1, Y, 1), 0.02), (site(63, Y, 31), 0.02), (site(30, Y, 30), 0.0)]);
    let g5 = g0.clone();

    let mut f = field(cue);
    let mut clone = None;
    for (period, (g, between)) in [(&g0, &g1), (&g1, &g2), (&g2, &g3), (&g3, &g4), (&g4, &g5), (&g5, &g0)].into_iter().enumerate() {
        let period = period as u64;
        let want = expected_sources(&view, g, &cue);
        assert!(!want.is_empty());
        f.update_in(&view, &FloraView { ground: g, stands: (&[]).into(), ..flora.view() }, 4, Some(period));
        assert_sources(&f, &want, &format!("read {period}"));
        assert_bounds(&f, &view, &format!("read {period}"));
        // The ground changes again within the period: the field keeps what it read.
        f.update_in(&view, &FloraView { ground: between, stands: (&[]).into(), ..flora.view() }, 4, Some(period));
        assert_sources(&f, &want, &format!("held through period {period}"));
        assert_bounds(&f, &view, &format!("held through period {period}"));
        if period == 1 {
            // A clone shares the notes until one of them reads: each reads its own ground.
            let mut c = f.clone();
            c.update_in(&view, &FloraView { ground: &g3, stands: (&[]).into(), ..flora.view() }, 4, Some(100));
            assert_sources(&c, &expected_sources(&view, &g3, &cue), "the clone's read");
            clone = Some(c);
        }
    }
    // The removed and moved-away faces emit nothing once read again, the clone's ground included.
    let cell = |s: Site| view.config.index(i64::from(s.x), s.y, s.z);
    let c = clone.unwrap();
    for s in [gone, from] {
        assert!(!held(&c).iter().any(|p| p.0 == cell(s)), "the clone still emits at {s:?}");
    }
}

/// **Requirement 2.** Live terrain edits between updates, on a sparse field (a few sources)
/// and on a dense one (litter on every face): a dig of two neighbouring columns, a fill of one
/// of them, and a ledge that adds a face to a column (so the graph is renumbered). The ground
/// list still holds the dug faces' old entries. After each edit every cue and source sits on
/// a support face of the new terrain; the dug faces start empty (their old faces are gone and
/// nothing on their new height feeds them); stale ground on a face that is gone emits nothing;
/// and litter laid on the dug ground reaches its dug neighbour by the first update after the
/// next read.
#[test]
fn terrain_edits_between_updates_keep_every_cue_on_the_new_ground() {
    let (w, d) = (64u32, 32u32);
    let cue = cue();
    for background in [0.0, 0.004] {
        let what = if background > 0.0 { "dense" } else { "sparse" };
        let mut world = world(w, d);
        let (flora, t) = template();
        let (a, b) = (site(10, Y, 5), site(11, Y, 5));
        let (a0, b0) = (site(10, Y - 1, 5), site(11, Y - 1, 5));
        let far = site(40, Y, 20);
        let ledge = site(30, Y + 2, 10);
        let lay = |extra: &[(Site, f64)]| -> Vec<Ground> {
            let mut entries: Vec<(Site, f64)> = Vec::new();
            if background > 0.0 {
                entries.extend((0..w).flat_map(|x| (0..d).map(move |z| (site(x, Y, z), background))));
            }
            for &(s, l) in extra {
                entries.retain(|e| e.0 != s);
                entries.push((s, l));
            }
            ground(&t, entries)
        };
        let mut f = field(cue);
        let step = |f: &mut DetritusField, world: &World, g: &[Ground], period: u64, label: &str| {
            let view = world.view();
            f.update_in(&view, &FloraView { ground: g, stands: (&[]).into(), ..flora.view() }, 4, Some(period));
            assert_bounds(f, &view, &format!("{what}, {label}"));
        };

        let before = lay(&[(a, 0.05), (b, 0.02), (far, 0.05)]);
        for _ in 0..3 {
            step(&mut f, &world, &before, 0, "before the dig");
        }
        assert!(at(&f, &world.view(), a) > 0.0 && at(&f, &world.view(), b) > 0.0, "{what}: the faces to dig hold a cue");

        // Dig both columns one row down: their faces move to row Y - 1, neighbours only of
        // each other there.
        for s in [a, b] {
            world.apply(WorldCommand::SetMaterial { x: i64::from(s.x), y: s.y, z: s.z, material: Material::Air });
        }
        {
            let v = world.view();
            assert!(v.is_support(10, Y - 1, 5) && v.is_support(11, Y - 1, 5) && !v.is_support(10, Y, 5), "the dig");
        }
        // Same period: the held sources follow their faces, and the two dug faces are gone.
        step(&mut f, &world, &before, 0, "after the dig, same period");
        let v = world.view();
        assert_eq!((at(&f, &v, a0), at(&f, &v, b0)), (0.0, 0.0), "{what}: a dug face inherits no cue");
        // The next read: the stale entries on the vanished faces are no source.
        step(&mut f, &world, &before, 1, "after the dig, read");
        assert_sources(&f, &expected_sources(&world.view(), &before, &cue), &format!("{what}, read after the dig"));
        let v = world.view();
        assert_eq!((at(&f, &v, a0), at(&f, &v, b0)), (0.0, 0.0), "{what}: stale ground on a dug face emits nothing");

        // Litter now lies on the dug face a0: from the next read it emits and reaches b0.
        let dug = lay(&[(a0, 0.05), (far, 0.05)]);
        step(&mut f, &world, &dug, 2, "litter on the dug ground, read");
        assert_sources(&f, &expected_sources(&world.view(), &dug, &cue), &format!("{what}, read with litter on the dug face"));
        let v = world.view();
        assert!(at(&f, &v, a0) > 0.0, "{what}: the dug face's litter is smelled there");
        assert!(at(&f, &v, b0) > 0.0, "{what}: the dug face's litter reaches its dug neighbour");

        // Fill b back: b0 is gone again and b is a face once more (its stale entry included).
        world.apply(WorldCommand::SetMaterial { x: i64::from(b.x), y: b.y, z: b.z, material: Material::Rock });
        assert!(world.view().is_support(11, Y, 5) && !world.view().is_support(11, Y - 1, 5), "the fill");
        let filled = lay(&[(a0, 0.05), (b, 0.02), (far, 0.05)]);
        step(&mut f, &world, &filled, 2, "after the fill, same period");
        step(&mut f, &world, &filled, 3, "after the fill, read");
        assert_sources(&f, &expected_sources(&world.view(), &filled, &cue), &format!("{what}, read after the fill"));
        assert!(at(&f, &world.view(), b) > 0.0, "{what}: litter on the refilled face is smelled");

        // A ledge: column (30, 10) gains a second face, so every later node is renumbered.
        let nodes = f.graph.len();
        world.apply(WorldCommand::SetMaterial { x: i64::from(ledge.x), y: ledge.y, z: ledge.z, material: Material::Rock });
        assert!(world.view().is_support(30, Y + 2, 10) && world.view().is_support(30, Y, 10), "the ledge");
        let ledged = lay(&[(a0, 0.05), (b, 0.02), (far, 0.05), (ledge, 0.05)]);
        step(&mut f, &world, &ledged, 4, "after the ledge, read");
        assert_eq!(f.graph.len(), nodes + 1, "{what}: the ledge is one more node");
        assert_sources(&f, &expected_sources(&world.view(), &ledged, &cue), &format!("{what}, read after the ledge"));
        step(&mut f, &world, &ledged, 4, "after the ledge, held");
        let v = world.view();
        assert!(at(&f, &v, ledge) > 0.0 && at(&f, &v, far) > 0.0, "{what}: the ledge and the far source are smelled where they lie");
        assert_eq!(f.emit_dense, background > 0.0, "{what}: the update path this case is for");
    }
}

/// One scenario for requirements 3 and 4: a few sources (sparse), then litter on every face
/// (dense), then the few again, the field thinning back to sparse. A read every second
/// update; the ground switches on a read. Returns the field after every update, with the
/// emission the update added (the oracle's, for the ground of that update's read).
fn crossing_run(w: u32, d: u32, threads: usize, updates: u64, mut each: impl FnMut(u64, &DetritusField, f64, &VoxelView<'_>)) {
    let world = world(w, d);
    let view = world.view();
    let (flora, t) = template();
    let cue = cue();
    let hot = [site(3, Y, 4), site(w / 2, Y, d / 2), site(w / 2 + 1, Y, d / 2), site(w - 2, Y, d - 1)];
    let few = ground(&t, hot.iter().map(|&s| (s, 0.05)));
    let all = ground(
        &t,
        (0..w).flat_map(|x| (0..d).map(move |z| (x, z))).map(|(x, z)| {
            let s = site(x, Y, z);
            (s, if hot.contains(&s) { 0.05 } else { 0.0025 + 0.00001 * f64::from((x * 7 + z * 3) % 11) })
        }),
    );
    let mut f = field(cue);
    for u in 0..updates {
        let g = if (6..16).contains(&u) { &all } else { &few };
        let emitted: f64 = expected_sources(&view, g, &cue).iter().map(|p| p.1).sum();
        f.update_in(&view, &FloraView { ground: g, stands: (&[]).into(), ..flora.view() }, threads, Some(u / 2));
        each(u, &f, emitted, &view);
    }
}

/// **Requirement 3.** Through a sparse field filling up and thinning out again: every update
/// keeps the bounds, balances its mass against the emission, the configured decay and the
/// discard, and both crossings happen.
#[test]
fn crossing_dense_and_sparse_both_ways_keeps_bounds_and_mass_balance() {
    let cue = cue();
    let k = decay(&cue);
    let (w, d) = (64u32, 32u32);
    let nodes = f64::from(w * d);
    let mut before = 0.0;
    let mut paths = Vec::new();
    crossing_run(w, d, 4, 70, |u, f, emitted, view| {
        let what = format!("update {u}");
        assert_bounds(f, view, &what);
        let after = total(f);
        let predicted = k * (before + emitted);
        let discarded = predicted - after;
        let tol = 1e-9 * (predicted + 1.0);
        assert!(
            discarded >= -tol && discarded <= nodes * cue.threshold + tol,
            "{what}: total {before} + emitted {emitted}, decayed by {k}, should give {predicted} less a discard under \
             {} (nodes x threshold); it gave {after} (dense: {})",
            nodes * cue.threshold,
            f.emit_dense
        );
        before = after;
        paths.push(f.emit_dense);
    });
    let first_dense = paths.iter().position(|&p| p).expect("the filled field took the dense update");
    let back = paths[first_dense..].iter().position(|&p| !p).map(|k| k + first_dense).expect("the thinned field went back to sparse");
    assert!(!paths[0] && first_dense >= 6, "sparse while few sources ({paths:?})");
    assert!(back > 16 && paths[back..].iter().all(|&p| !p), "dense until it thinned, then sparse for good ({paths:?})");
}

/// **Requirement 4.** The same scenario on 1, 2, 3 and 8 threads (8192 nodes, so 8 threads
/// split both the scan and the dense update into eight ranges and 3 into uneven ones) gives
/// the same field after every update. Each node's new value is computed from frozen inputs
/// with the same arithmetic whatever range it falls in, and the only reduction is a maximum,
/// so no sum is reordered: the tolerance (1e-12 relative) only allows a future reordered sum
/// a few ulps; anything a torn or misjoined range would give is far larger.
#[test]
fn the_field_does_not_depend_on_the_thread_count() {
    let (w, d) = (128u32, 64u32);
    let run = |threads: usize| {
        let mut out = Vec::new();
        let mut dense = 0;
        crossing_run(w, d, threads, 40, |_, f, _, _| {
            let s = f.snapshot();
            dense += usize::from(f.emit_dense);
            out.push((s.levels, s.held.map(|h| h.sources).unwrap_or_default()));
        });
        assert!(dense > 0, "{threads} threads: the dense update ran");
        out
    };
    // The widest first, so the process's compute pool is built with 8 workers.
    let reference = run(8);
    for threads in [1, 2, 3] {
        let other = run(threads);
        for (u, ((la, ha), (lb, hb))) in reference.iter().zip(&other).enumerate() {
            assert_eq!(ha, hb, "update {u}: held sources, 8 against {threads} threads");
            assert_eq!(la.len(), lb.len(), "update {u}: active nodes, 8 against {threads} threads");
            for (&(ca, va), &(cb, vb)) in la.iter().zip(lb) {
                assert_eq!(ca, cb, "update {u}: active cells, 8 against {threads} threads");
                assert!((va - vb).abs() <= 1e-12 * va.abs().max(vb.abs()), "update {u}, cell {ca}: {va} on 8 threads, {vb} on {threads}");
            }
        }
    }
}

/// **Requirement 5.** A shredder (the detritus eater, which reads `Chem(detritus)` through
/// [`Senses::sample_cue`] at its pose) two faces from a 3 by 3 litter patch reads more one
/// face toward the patch than one face away, on bare ground (sparse) and on ground with a
/// little litter everywhere (dense); and still after the patch is eaten down to a quarter
/// (still above the background), once the eating has been read, with the reading toward the
/// patch lower than before. The senses step as the game steps them: the three fields as jobs
/// on 4 threads, reading their sources every 4 updates.
#[test]
fn a_shredder_smells_the_patch_side_stronger_before_and_after_it_is_eaten_down() {
    let (w, d) = (64u32, 32u32);
    for background in [0.0, 0.004] {
        let what = if background > 0.0 { "on littered ground" } else { "on bare ground" };
        let world = world(w, d);
        let view = world.view();
        let mut flora = Flora::new(FloraConfig::default());
        let put = |flora: &mut Flora, s: Site, organic: f64| {
            assert!(flora.deposit(s, Deposit { kind: DepositKind::Litter, organic, mineral: 0.02 * organic, energy: 2.0 * organic }));
        };
        if background > 0.0 {
            for x in 0..w {
                for z in 0..d {
                    put(&mut flora, site(x, Y, z), background);
                }
            }
        }
        let patch: Vec<Site> = (31..=33).flat_map(|x| (15..=17).map(move |z| site(x, Y, z))).collect();
        for &s in &patch {
            put(&mut flora, s, 0.04 - background);
        }
        let litter_at = |flora: &Flora, s: Site| flora.view().ground.iter().find(|g| g.site == s).map_or(0.0, |g| g.litter);
        let far_litter = litter_at(&flora, site(5, Y, 5));
        assert!(litter_at(&flora, patch[4]) > 4.0 * far_litter.max(1e-6), "{what}: the patch is litter-rich");

        let v = view.config.voxel_m;
        let pose = |x: u32| Pose { x: (f64::from(x) + 0.5) * v, z: (16.0 + 0.5) * v, heading_rad: 0.0, y_m: 2.0 * v };
        // The shredder stands on (35, 16); the patch's edge is column 33.
        let (toward, away) = (pose(34), pose(36));
        let mut senses = Senses::with_cue(cue());
        let mut dense = false;
        let mut gradient = Vec::new();
        for u in 0..44u64 {
            if u == 17 {
                // Eaten down within read period 4: a quarter of the patch stays.
                for &s in &patch {
                    let keep = litter_at(&flora, s) / 4.0;
                    let _ = flora.take_litter(s, litter_at(&flora, s) - keep);
                }
                assert!(litter_at(&flora, patch[4]) > 2.0 * far_litter, "{what}: the eaten patch is still above the background");
            }
            {
                let fv = flora.view();
                let jobs = senses.update_jobs(&view, &fv, 4, [true; 3], [u / 4; 3]);
                crate::par::run(4, jobs);
            }
            dense |= senses.field.emit_dense;
            let near = senses.sample_cue(&view, &toward, Y).expect("the shredder's ground is a node");
            let off = senses.sample_cue(&view, &away, Y).expect("the shredder's ground is a node");
            assert!(near > off, "{what}, update {u}: toward the patch {near}, away {off}");
            gradient.push(near - off);
        }
        assert_eq!(dense, background > 0.0, "{what}: the update path this case is for");
        // The difference across the shredder is the patch's share alone (the background is
        // uniform), and the field is linear in its sources: a patch emitting a quarter as much
        // gives about a quarter of it once the field has settled again (23 updates after the
        // read, the old share has decayed by k^23 < 1e-3). Under half: the eating was smelled.
        assert!(
            gradient[43] < 0.5 * gradient[16],
            "{what}: the eaten patch's pull {} before, {} after",
            gradient[16],
            gradient[43]
        );
    }
}
