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
    // `CUBARIUM_CHURN_REPEAT=n`: then n more builds alternating the last two reads (one plant
    // step's change each), to weigh a profile toward the steady build.
    let repeat: usize = std::env::var("CUBARIUM_CHURN_REPEAT").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let tail = reads.len().saturating_sub(2);
    let order = (0..reads.len()).chain((0..repeat).map(|i| tail + (i + 1) % 2).filter(|&i| i < reads.len()));
    for faces in order.map(|i| &reads[i]) {
        let t = std::time::Instant::now();
        let b = build(faces, &mut cache).expect("built");
        let wall = t.elapsed().as_secs_f64() * 1e3;
        let c = &b.counts;
        if std::env::var_os("CUBARIUM_CHURN_NOREF").is_none() {
            let fresh = build_reference(faces).expect("built afresh");
            println!("tick {}: digest {:016x}, afresh {:016x}", b.tick, digest(&b), digest(&fresh));
        }
        println!("tick {} faces {}: wall {:.0} ms; bricks {:?} changed {:?} cells_changed {:?} models {:?} equal {} cells made {:?}; \
            faces changed {} visible {}; noise made {} {:.0} ms {:.1} MB, paint kept {:.1} MB; group {:.0} paint {:.0} cells {:.0} {:?} hash {:.0} model {:.0} {:?} ms",
            b.tick, b.faces, wall, c.bricks, c.changed, c.cells_changed, c.models, c.models_equal, c.cells_made,
            c.faces_changed, c.faces_visible, c.noise_made, c.noise_ms, c.noise_bytes as f64 / 1e6, c.paint_bytes as f64 / 1e6, c.group_ms, c.paint_ms, c.cells_ms, c.cells_ms_by.map(|v| v.round()), c.hash_ms,
            c.model_ms, c.model_ms_by.map(|v| v.round()));
        for look in 0..3 {
            let mine: Vec<_> = b.bricks.iter().filter(|x| usize::from(x.key.look) == look).collect();
            let per_level: Vec<(usize, usize, usize)> = (0..4).map(|k| mine.iter().filter_map(|x| x.model.levels.get(k))
                .fold((0, 0, 0), |(bx, v, f), l| (bx + l.dims.iter().map(|&d| d as usize).product::<usize>(), v + l.voxels, f + l.faces.len()))).collect();
            println!("  look {look}: {} bricks; per level (box voxels, drawn voxels, faces): {per_level:?}", mine.len());
        }
    }
}

/// A hand-laid world of all three looks on uneven ground: per look two bricks of faces (x
/// `x0..x0 + 12`, z `0..6`), the support rising one voxel every few columns, stocks varied
/// by column; the solid mask also marks voxels west of the face one row up where the ground
/// rises (any mask the drops read).
fn laid(edit: impl Fn(Site, &mut FaceIn)) -> CoverFaces {
    let config = FloraConfig::default();
    let mut faces = Vec::new();
    for (look, species) in SPECIES.iter().enumerate() {
        let x0 = 32 * look as u32;
        for z in 0..6u32 {
            for x in x0..x0 + 12 {
                let y = 3 + (x - x0 + z) / 4;
                let k = (x * 7 + z * 3) % 10;
                let mut face = FaceIn {
                    site: Site { x, y, z }, species: *species, cover: 0.4 + 0.06 * k as f32, fill: 0.25 + 0.075 * k as f32,
                    size: 0.3 + 0.07 * k as f32, cured: k == 9, moisture: 0.5, defence: 0.1, stripped: false, parcel: 0.2,
                    colours: colours(&config, *species),
                };
                edit(face.site, &mut face);
                let rise = (x - x0 + 1 + z) / 4 > (x - x0 + z) / 4;
                // Solid: the support row's nine voxels, and three west of it one row up.
                let solid = 0b111_111_111u64 | if rise { 1 << 9 | 1 << 12 | 1 << 15 } else { 0 };
                faces.push(CoverFace { face, solid });
            }
        }
    }
    faces.sort_by_key(|f| (f.face.site, f.face.species.index()));
    CoverFaces { faces, width: 128, height: 32, depth: 8, wrap_z: false, tick: 0 }
}

/// The two builds hand the renderer the same: every brick (key, faces, mean support, the
/// model with every level) and all the paint.
fn assert_same(got: &Built, want: &Built, what: &str) {
    assert_eq!(got.bricks.len(), want.bricks.len(), "{what}: bricks");
    for (g, w) in got.bricks.iter().zip(&want.bricks) {
        assert_eq!((g.key, g.faces, g.y.to_bits(), g.pos), (w.key, w.faces, w.y.to_bits(), w.pos), "{what}: brick {:?}", w.key);
        assert_eq!(g.model.levels.len(), w.model.levels.len(), "{what}: brick {:?} levels", w.key);
        for (k, (a, b)) in g.model.levels.iter().zip(w.model.levels.iter()).enumerate() {
            assert_eq!(a, b, "{what}: brick {:?} level {k}", w.key);
        }
        assert_eq!(*g.model, *w.model, "{what}: brick {:?}", w.key);
    }
    let flat = |b: &Built| b.flat.iter().map(|p| (p.site, p.rgba)).collect::<Vec<_>>();
    let quarters = |b: &Built| b.quarters.iter().map(|q| (q.site, q.rgba)).collect::<Vec<_>>();
    assert_eq!(flat(got), flat(want), "{what}: flat paint");
    assert_eq!(quarters(got), quarters(want), "{what}: quarter paint");
}

/// **The incremental build equals the build afresh**: through one cache, a first build, a
/// step where one column of each look changes its fill, one where moisture, defence and
/// parcel move everywhere (read by no look), one where a face goes, and one where a moss
/// face's neighbour changes cover; each equals the looks' own rules drawn afresh
/// (`build_reference`), every level of every brick and all the paint.
#[test]
fn the_incremental_build_draws_what_the_looks_draw_afresh() {
    let mut cache = BrickCache::default();
    let steps: Vec<(&str, CoverFaces)> = vec![
        ("first", laid(|_, _| {})),
        ("one column's fill", laid(|s, f| if s.x % 32 == 5 && s.z == 2 { f.fill *= 0.5 })),
        ("unread fields", laid(|s, f| {
            if s.x % 32 == 5 && s.z == 2 { f.fill *= 0.5 }
            (f.moisture, f.defence, f.parcel) = (0.9, 0.3, 0.7);
        })),
        ("a face gone", {
            let mut faces = laid(|s, f| if s.x % 32 == 5 && s.z == 2 { f.fill *= 0.5 });
            faces.faces.retain(|f| !(f.face.site.x % 32 == 9 && f.face.site.z == 4));
            faces
        }),
        ("a neighbour's cover", laid(|s, f| {
            if s.x % 32 == 5 && s.z == 2 { f.fill *= 0.5 }
            if s.x % 32 == 6 && s.z == 3 { f.cover = 0.15 }
        })),
    ];
    let mut last: Option<Built> = None;
    for (what, faces) in &steps {
        let got = build(faces, &mut cache).expect("built");
        let want = build_reference(faces).expect("built afresh");
        assert!(want.bricks.iter().any(|b| b.key.look == 1) && want.bricks.iter().any(|b| b.key.look == 2), "fixture: mosses drawn");
        assert_same(&got, &want, what);
        if *what == "unread fields" {
            let before = last.as_ref().expect("a build before");
            assert_eq!(got.counts.cells_made, [0; 3], "no brick's visible inputs moved");
            for (a, b) in got.bricks.iter().zip(&before.bricks) {
                assert!(Arc::ptr_eq(&a.model, &b.model), "brick {:?} kept its model", a.key);
            }
        }
        if *what == "one column's fill" {
            assert_eq!(got.counts.cells_made, [1, 1, 1], "only the changed column's brick of each look is drawn");
        }
        last = Some(got);
    }
}
