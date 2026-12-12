//! DETRITUS-SPIKE: a cue field covering much of its graph updates over the whole graph in node
//! ranges on the pool ([`DetritusField::update_dense`]). The laws, with hand-worked values:
//! - one update refreshes every node: none is left at its value before the update, whatever
//!   the ranges (a torn update would leave a range behind);
//! - a source that changes is smelled from the first update of the next read period, as the
//!   sparse update smells it (SIM3X-SMELL);
//! - a field that thins from the dense update to the sparse one leaves no value outside its
//!   active list, so the sparse update, which walks only that list, misses none.

use super::*;

use cubarium_voxel::{World, fixture as world_fixture};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

const W: u32 = 64;
const D: u32 = 32;

/// A flat ring, `W` by `D` (2048 support faces, past [`DENSE_MIN_NODES`]), and a ground
/// entry for every face built by `litter(x, z)`.
fn world_and_ground(litter: impl Fn(u32, u32) -> f64) -> (World, Flora, Vec<Ground>) {
    let world = world_fixture::flat(world_fixture::ring(W, 8, D), 1);
    let mut flora = Flora::new(FloraConfig::default());
    let y = world.view().highest_support_in(0, 0, 0, world.config().height).expect("a support face");
    let deposit = Deposit { kind: DepositKind::Litter, organic: 0.1, mineral: 0.002, energy: 0.2 };
    assert!(flora.deposit(Site { x: 0, y, z: 0 }, deposit));
    let template = flora.view().ground[0].clone();
    let mut ground = Vec::new();
    for x in 0..W {
        for z in 0..D {
            let mut g = template.clone();
            g.site = Site { x, y, z };
            g.litter = litter(x, z);
            g.carrion = 0.0;
            ground.push(g);
        }
    }
    (world, flora, ground)
}

fn field() -> DetritusField {
    DetritusField { source: CueSource::Detritus, cue: CueConfig::default(), ..Default::default() }
}

/// The litter that emits `e` cue units per update: `min(litter / reference, 1) · UPDATE_S`.
fn litter_for(e: f64) -> f64 {
    e / UPDATE_S * CueConfig::default().emit_reference
}

/// Every node with a value is in the active list exactly once.
fn assert_no_stray(f: &DetritusField, what: &str) {
    let mut listed = vec![false; f.value.len()];
    for &n in &f.active {
        assert!(!listed[n as usize], "{what}: node {n} listed twice");
        listed[n as usize] = true;
    }
    for (n, v) in f.value.iter().enumerate() {
        assert!(*v == 0.0 || listed[n], "{what}: node {n} holds {v} outside the active list");
    }
}

#[test]
fn one_update_refreshes_every_node_whatever_the_ranges() {
    // Uniform litter emitting e on every face of a layer with reflecting edges: a uniform
    // field stays uniform under the diffusion, so after one update from nothing every node
    // holds e·k (k the decay per update) and after a second (sources held) (e·k + e)·k.
    let e = 0.25;
    let k = (-(std::f64::consts::LN_2 * UPDATE_S / CueConfig::default().half_life_s)).exp();
    let (world, flora, ground) = world_and_ground(|_, _| litter_for(e));
    let view = world.view();
    let fv = FloraView { ground: &ground, stands: (&[]).into(), ..flora.view() };
    for threads in [1, 4, 7] {
        let mut f = field();
        f.update_in(&view, &fv, threads, Some(0));
        assert_eq!(f.graph.len(), (W * D) as usize, "one face per column");
        assert!(f.emit_dense && f.work.is_empty(), "t{threads}: the dense update ran");
        for (want, turn) in [(e * k, 1), ((e * k + e) * k, 2)] {
            if turn == 2 {
                f.update_in(&view, &fv, threads, Some(0));
            }
            for (n, v) in f.value.iter().enumerate() {
                assert!((v - want).abs() <= 1e-12 * want, "t{threads} update {turn}: node {n} holds {v}, want {want}");
            }
            assert_eq!(f.active.len(), f.graph.len(), "t{threads} update {turn}: every node holds a value");
            assert_no_stray(&f, "uniform");
        }
    }
}

#[test]
fn a_changed_source_is_smelled_from_the_next_read_period() {
    let e = 0.25;
    let (world, flora, mut ground) = world_and_ground(|_, _| litter_for(e));
    let view = world.view();
    let (gone, far) = (Site { x: 10, ..ground[0].site }, Site { x: 40, ..ground[0].site });
    let (gone, far) = (Site { z: 16, ..gone }, Site { z: 16, ..far });
    let cell = |s: Site| view.config.index(i64::from(s.x), s.y, s.z);
    let mut f = field();
    {
        let fv = FloraView { ground: &ground, stands: (&[]).into(), ..flora.view() };
        f.update_in(&view, &fv, 4, Some(0));
    }
    // The litter at `gone` is eaten within read period 0.
    let i = ground.iter().position(|g| g.site == gone).unwrap();
    ground[i].litter = 0.0;
    let fv = FloraView { ground: &ground, stands: (&[]).into(), ..flora.view() };
    // Still period 0: the held sources emit, `gone` among them, so the field stays uniform.
    f.update_in(&view, &fv, 4, Some(0));
    assert_eq!(f.value_at(cell(gone)).to_bits(), f.value_at(cell(far)).to_bits(), "held within the period");
    // Period 1 reads the ground again: `gone` no longer emits. Its value v·k mixes with its
    // emitting neighbours' (v + e)·k, so it sits below a far face's (v + e)·k and above zero.
    let v = f.value_at(cell(far));
    let k = (-(std::f64::consts::LN_2 * UPDATE_S / CueConfig::default().half_life_s)).exp();
    let fr = CueConfig::default().diffuse_fraction;
    f.update_in(&view, &fv, 4, Some(1));
    assert!(f.emit_dense, "the dense update ran");
    let want_gone = (1.0 - fr) * v * k + fr * (v + e) * k;
    let got = f.value_at(cell(gone));
    assert!((got - want_gone).abs() <= 1e-12 * want_gone, "gone: {got}, want {want_gone}");
    let want_far = (v + e) * k;
    assert!((f.value_at(cell(far)) - want_far).abs() <= 1e-12 * want_far);
    assert_no_stray(&f, "after the change");
}

#[test]
fn a_field_thinning_from_dense_to_sparse_leaves_no_value_unlisted() {
    // Every face emits a little (a level that falls under the threshold a few updates after
    // its litter goes) and one face a lot; then all but that face lose their litter. The field
    // starts dense and ends as a small blob round the one face, updated sparsely.
    // The hot face's emission per update: small enough that its blob (about 0.8 node of
    // screening length at the default decay and mixing) stays well under 1/8 of the graph.
    const HOT: f64 = 0.01;
    let threshold = CueConfig::default().threshold;
    let low = 2.0 * threshold;
    let hot = Site { x: 20, y: 0, z: 12 };
    let (world, flora, ground) = world_and_ground(|x, z| litter_for(if (x, z) == (hot.x, hot.z) { HOT } else { low }));
    let hot = Site { y: ground[0].site.y, ..hot };
    let only_hot: Vec<Ground> = ground.iter().filter(|g| g.site == hot).cloned().collect();
    let view = world.view();
    for threads in [1, 4] {
        let mut f = field();
        let (mut dense, mut sparse) = (0, 0);
        for update in 0..40u64 {
            let g = if update == 0 { &ground[..] } else { &only_hot[..] };
            let fv = FloraView { ground: g, stands: (&[]).into(), ..flora.view() };
            f.update_in(&view, &fv, threads, Some(update));
            if f.emit_dense { dense += 1 } else { sparse += 1 }
            assert_no_stray(&f, &format!("t{threads} update {update}"));
        }
        assert!(dense > 0 && sparse > 0, "t{threads}: both updates ran (dense {dense}, sparse {sparse})");
        // The faces far from the hot one fell under the threshold and hold nothing; the hot
        // face still holds its emission.
        let far = view.config.index(i64::from(hot.x + 32), hot.y, hot.z);
        assert_eq!(f.value_at(far), 0.0, "t{threads}: a far face");
        // It keeps at least what stays of its own emission: (1 - mixing) · HOT · k.
        let k = (-(std::f64::consts::LN_2 * UPDATE_S / CueConfig::default().half_life_s)).exp();
        let fr = CueConfig::default().diffuse_fraction;
        assert!(f.value_at(view.config.index(i64::from(hot.x), hot.y, hot.z)) >= (1.0 - fr) * HOT * k);
        assert!(f.active.len() * DENSE_SHARE < f.graph.len(), "t{threads}: it ended sparse");
    }
}

/// A study, run by name on a save (`DENSE_FIELD_SAVE=DIR`): the detritus and film fields'
/// update on a read tick (with and without the site notes) and between reads, fastest of
/// five, on 1 and `DENSE_FIELD_THREADS` (10) threads.
#[test]
#[ignore = "study: run by name"]
fn dense_field_update_timing() {
    let dir = std::path::PathBuf::from(std::env::var("DENSE_FIELD_SAVE").expect("DENSE_FIELD_SAVE"));
    let read = |prefix: &str| {
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.file_name().unwrap().to_str().unwrap().starts_with(prefix))
            .unwrap();
        std::fs::read(path).unwrap()
    };
    let world = cubarium_voxel::World::load(&read("world-")).unwrap();
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora-"), &world).unwrap();
    let fauna = crate::Fauna::load(&read("fauna-")).unwrap();
    let view = world.view();
    let fv = flora.view();
    let many: usize = std::env::var("DENSE_FIELD_THREADS").ok().and_then(|t| t.parse().ok()).unwrap_or(10);
    let mut senses = Senses::with_cue(fauna.config().cue);
    for (name, field) in [("detritus", &mut senses.field), ("film", &mut senses.film)] {
        field.update_in(&view, &fv, many, Some(0));
        for threads in [1, many] {
            let best = |f: &mut dyn FnMut() -> std::time::Duration| (0..5).map(|_| f()).min().unwrap();
            let mut period = 1;
            let fresh = best(&mut || {
                let mut g = field.clone();
                g.site_nodes = Default::default();
                period += 1;
                let at = std::time::Instant::now();
                g.update_in(&view, &fv, threads, Some(period));
                at.elapsed()
            });
            let noted = best(&mut || {
                let mut g = field.clone();
                period += 1;
                let at = std::time::Instant::now();
                g.update_in(&view, &fv, threads, Some(period));
                at.elapsed()
            });
            let held = best(&mut || {
                let mut g = field.clone();
                let at = std::time::Instant::now();
                g.update_in(&view, &fv, threads, Some(0));
                at.elapsed()
            });
            eprintln!(
                "{name} t{threads}: read without notes {fresh:?}, read with notes {noted:?}, between reads {held:?}; nodes {}, held {}, dense {}",
                field.graph.len(),
                field.held.len(),
                field.dense_due(field.graph.len())
            );
        }
    }
}

/// The independent test pass (DETRITUS-SPIKE-TESTS), kept beside these as a child module so
/// that no production file changes to register it.
#[path = "detritus_spike_indep_tests.rs"]
mod indep;
