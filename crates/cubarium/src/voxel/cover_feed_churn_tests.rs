//! COVER-CHURN: the brick build on a real world's faces (`CUBARIUM_COVER_DUMP` writes them),
//! offline: `CUBARIUM_COVER_FACES=<dir> cargo test --release -p cubarium --lib churn_bench --
//! --ignored --nocapture` builds each dumped read in turn through one cache and prints the
//! counts and milliseconds of every build.
use super::*;

fn dumped() -> Vec<CoverFaces> {
    let Some(dir) = std::env::var_os("CUBARIUM_COVER_FACES") else { return Vec::new() };
    (0..8).map_while(|n| std::fs::read(std::path::Path::new(&dir).join(format!("faces-{n}.bin"))).ok())
        .map(|b| load_faces(&b).expect("a faces dump"))
        .collect()
}

/// A digest of everything a build hands the renderer: every brick's key, anchor, faces, mean
/// support and model (every level's faces, box and counts, the palette and the bounds), and
/// the ground paint.
fn digest(b: &Built) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    for brick in &b.bricks {
        brick.key.hash(&mut h);
        (brick.faces, brick.y.to_bits(), brick.pos.map(f32::to_bits)).hash(&mut h);
        let m = &brick.model;
        (&m.name, m.finest.to_bits(), m.rigged, m.centre.map(f32::to_bits), m.radius.to_bits(), m.top.to_bits()).hash(&mut h);
        for c in &m.palette {
            (c.base.map(f32::to_bits), c.emit.map(|e| e.map(f32::to_bits))).hash(&mut h);
        }
        for l in &m.levels {
            (l.size.to_bits(), l.origin.map(f32::to_bits), l.dims, l.voxels, &l.faces, &l.skin, &l.quads).hash(&mut h);
        }
    }
    for p in &b.flat {
        (p.site, p.rgba).hash(&mut h);
    }
    for q in &b.quarters {
        (q.site, q.rgba).hash(&mut h);
    }
    h.finish()
}

#[test]
#[ignore = "needs CUBARIUM_COVER_FACES, a directory of dumped faces"]
fn churn_bench() {
    let reads = dumped();
    assert!(!reads.is_empty(), "no faces dumped");
    let mut cache = BrickCache::default();
    for faces in &reads {
        let t = std::time::Instant::now();
        let b = build(faces, &mut cache).expect("built");
        let wall = t.elapsed().as_secs_f64() * 1e3;
        let c = &b.counts;
        if std::env::var_os("CUBARIUM_CHURN_NOREF").is_none() {
            let fresh = build_reference(faces).expect("built afresh");
            println!("tick {}: digest {:016x}, afresh {:016x}", b.tick, digest(&b), digest(&fresh));
        }
        println!("tick {} faces {}: wall {:.0} ms; bricks {:?} changed {:?} cells_changed {:?} models {:?} equal {} cells made {:?}; \
            faces changed {} visible {}; noise made {} {:.0} ms {:.1} MB; group {:.0} paint {:.0} cells {:.0} {:?} hash {:.0} model {:.0} {:?} ms",
            b.tick, b.faces, wall, c.bricks, c.changed, c.cells_changed, c.models, c.models_equal, c.cells_made,
            c.faces_changed, c.faces_visible, c.noise_made, c.noise_ms, c.noise_bytes as f64 / 1e6, c.group_ms, c.paint_ms, c.cells_ms, c.cells_ms_by.map(|v| v.round()), c.hash_ms,
            c.model_ms, c.model_ms_by.map(|v| v.round()));
        for look in 0..3 {
            let mine: Vec<_> = b.bricks.iter().filter(|x| usize::from(x.key.look) == look).collect();
            let per_level: Vec<(usize, usize, usize)> = (0..4).map(|k| mine.iter().filter_map(|x| x.model.levels.get(k))
                .fold((0, 0, 0), |(bx, v, f), l| (bx + l.dims.iter().map(|&d| d as usize).product::<usize>(), v + l.voxels, f + l.faces.len()))).collect();
            println!("  look {look}: {} bricks; per level (box voxels, drawn voxels, faces): {per_level:?}", mine.len());
        }
    }
}
