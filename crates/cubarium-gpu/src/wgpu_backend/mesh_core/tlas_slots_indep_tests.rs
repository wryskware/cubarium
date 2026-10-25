//! TLAS-DIRTY (independent pass): after any sequence of chunk edits, the incrementally kept
//! TLAS slots hold exactly what a full rewrite of the same final state holds.
//!
//! The slot contents of a real build need a device (`wgpu::Blas`), so this drives the CPU
//! seam `MeshRtx::build` composes: [`TlasLayout`]'s `pairs`, `writes`, `chunk_slots` and
//! `slots`, with a new (empty) TLAS whenever the layout differs. A chunk's state is the
//! identity of its terrain and stop BLASes (a generation number, `None` when it has no faces);
//! a chunk is dirty when either identity changed, as `build` pushes it to `slot_dirty`.
//!
//! Two oracles, both full rewrites of the final state:
//! - an independent one from the pre-change code: every chunk with faces on every lap pair
//!   `x in -laps..=laps`, `z in -laps_z..=laps_z`, shifted by `(lap * width, lap_z * depth)`,
//!   custom index the chunk, mask 1 terrain / 2 stops. Compared as a multiset (wgpu flattens
//!   the `Some` slots into the device's instance list, so order does not reach a ray);
//! - a from-scratch build through the same helpers, compared slot for slot.

use super::TlasLayout;

/// One TLAS instance: which BLAS (chunk, mask, generation), its custom index (the chunk) and
/// its lap shift in x and z.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Inst {
    chunk: usize,
    mask: u8,
    blas: u32,
    dx: i64,
    dz: i64,
}

/// Per chunk: the terrain BLAS and the stop BLAS (generation; `None` = no faces, no BLAS).
type State = Vec<[Option<u32>; 2]>;

/// The kept TLAS: its slots, and the layout it was last written under.
#[derive(Default)]
struct Kept {
    layout: Option<TlasLayout>,
    slots: Vec<Option<Inst>>,
    /// Slots assigned by the last sync.
    written: usize,
}

impl Kept {
    /// What `MeshRtx::build` does to the TLAS: `dirty` the chunks whose BLASes changed, `all`
    /// a forced rewrite (`rebuild_all`, the first build).
    fn sync(&mut self, layout: TlasLayout, state: &State, dirty: &[usize], all: bool) {
        assert_eq!(state.len(), layout.chunks, "test state sized to the layout");
        let previous = self.layout;
        let all = all || previous != Some(layout);
        if previous != Some(layout) {
            self.slots = vec![None; layout.slots()];
        }
        self.written = 0;
        if dirty.is_empty() && !all {
            return;
        }
        for (lap_i, (lx, lz)) in layout.pairs().enumerate() {
            for &i in &layout.writes(previous, dirty, all) {
                let inst = |mask, blas| Inst { chunk: i, mask, blas, dx: i64::from(lx) * i64::from(layout.width), dz: i64::from(lz) * i64::from(layout.depth) };
                let [a, b] = layout.chunk_slots(lap_i, i);
                self.slots[a] = state[i][0].map(|g| inst(0x01, g));
                self.slots[b] = state[i][1].map(|g| inst(0x02, g));
                self.written += 2;
            }
        }
        self.layout = Some(layout);
    }

    fn instances(&self) -> Vec<Inst> {
        let mut v: Vec<_> = self.slots.iter().flatten().copied().collect();
        v.sort_unstable();
        v
    }
}

/// The independent full rewrite (pre-change loop), as a sorted multiset.
fn full_rewrite(layout: TlasLayout, state: &State) -> Vec<Inst> {
    let (x, z) = (i64::from(layout.laps), i64::from(layout.laps_z));
    let mut v = Vec::new();
    for lz in -z..=z {
        for lx in -x..=x {
            for (i, [t, s]) in state.iter().enumerate() {
                let at = |mask, blas| Inst { chunk: i, mask, blas, dx: lx * i64::from(layout.width), dz: lz * i64::from(layout.depth) };
                v.extend(t.map(|g| at(0x01, g)));
                v.extend(s.map(|g| at(0x02, g)));
            }
        }
    }
    v.sort_unstable();
    v
}

fn lap_pairs(layout: TlasLayout) -> usize {
    (1 + 2 * layout.laps as usize) * (1 + 2 * layout.laps_z as usize)
}

/// The kept TLAS against both oracles.
fn assert_exact(kept: &Kept, layout: TlasLayout, state: &State, what: &str) {
    assert_eq!(kept.instances(), full_rewrite(layout, state), "{what}: kept instances differ from a full rewrite");
    let mut fresh = Kept::default();
    fresh.sync(layout, state, &[], true);
    assert_eq!(kept.slots, fresh.slots, "{what}: kept slots differ slot for slot from a from-scratch build");
}

/// The chunks whose BLAS identities differ (what `build` pushes to `slot_dirty`).
fn changed(before: &State, after: &State) -> Vec<usize> {
    (0..after.len()).filter(|&i| before.get(i) != Some(&after[i])).collect()
}

/// A ring (x laps only) and a torus (x and z laps), each as a 3 x 3 chunk grid on the
/// ground (index `cx + 3 cz`; the TLAS knows chunks only by index).
const RING: TlasLayout = TlasLayout { chunks: 9, width: 96, height: 32, depth: 96, laps: 2, laps_z: 0 };
const TORUS: TlasLayout = TlasLayout { chunks: 9, width: 96, height: 32, depth: 96, laps: 2, laps_z: 2 };

#[test]
fn edit_sequences_keep_every_lap_equal_to_a_full_rewrite() {
    for (name, layout, seam) in [
        // A cell at x = 0 changes the faces of cx = 0 and its wrapped neighbour cx = 2.
        ("ring", RING, vec![0, 2]),
        // On a torus also across z: the corner cell touches the four corner chunks.
        ("torus", TORUS, vec![0, 2, 6, 8]),
    ] {
        let mut blas = 0;
        let mut next = || {
            blas += 1;
            Some(blas)
        };
        // Every chunk has terrain; the middle row has stop cells too.
        let mut state: State = (0..9).map(|i| [next(), if (3..6).contains(&i) { next() } else { None }]).collect();
        let mut kept = Kept::default();
        kept.sync(layout, &state, &[], true);
        assert_exact(&kept, layout, &state, &format!("{name}: first build"));
        assert_eq!(kept.written, layout.slots(), "{name}: the first build writes every slot");

        let step = |kept: &mut Kept, state: &mut State, edit: &dyn Fn(&mut State), what: &str| {
            let before = state.clone();
            edit(state);
            let dirty = changed(&before, state);
            kept.sync(layout, state, &dirty, false);
            assert_exact(kept, layout, state, &format!("{name}: {what}"));
            assert_eq!(kept.written, 2 * dirty.len() * lap_pairs(layout), "{name}: {what}: only the changed chunks' slots, on every lap");
        };

        // A dig in one chunk: a new terrain BLAS.
        let g = next();
        step(&mut kept, &mut state, &|s: &mut State| s[4][0] = g, "terrain BLAS replaced");
        // Edits in several chunks over a sequence of frames, terrain and stops apart.
        let (a, b) = (next(), next());
        step(&mut kept, &mut state, &|s: &mut State| { s[1][0] = a; s[7][1] = b; }, "two chunks, terrain and a new stop BLAS");
        let c = next();
        step(&mut kept, &mut state, &|s: &mut State| s[3][1] = c, "stop BLAS replaced alone");
        // The seam.
        let gens: Vec<_> = seam.iter().map(|_| next()).collect();
        step(&mut kept, &mut state, &|s: &mut State| seam.iter().zip(&gens).for_each(|(&i, &g)| s[i][0] = g), "edit on the lap seam");
        // A chunk dug out: no terrain, no stops; its slots cleared on every lap.
        step(&mut kept, &mut state, &|s: &mut State| s[5] = [None, None], "chunk becomes empty");
        assert!(kept.instances().iter().all(|i| i.chunk != 5), "{name}: an emptied chunk leaves nothing on any lap");
        // Nothing changed: nothing written, nothing moved.
        let held = kept.slots.clone();
        step(&mut kept, &mut state, &|_: &mut State| {}, "no change");
        assert_eq!(kept.written, 0, "{name}: an unchanged frame writes no slot");
        assert_eq!(kept.slots, held, "{name}: an unchanged frame leaves the slots alone");
        // The same chunk filled again, terrain only, then its stops back.
        let (d, e) = (next(), next());
        step(&mut kept, &mut state, &|s: &mut State| s[5][0] = d, "empty chunk refilled (terrain)");
        step(&mut kept, &mut state, &|s: &mut State| s[5][1] = e, "refilled chunk gains stops");
        // Stops gone while terrain stays.
        step(&mut kept, &mut state, &|s: &mut State| s[7][1] = None, "stops cleared, terrain kept");
    }
}

#[test]
fn layout_changes_rewrite_every_slot_even_with_one_chunk_dirty() {
    let mut blas = 0;
    let mut fill = |n: usize| -> State {
        (0..n).map(|i| {
            blas += 2;
            [Some(blas), (i % 2 == 0).then_some(blas + 1)]
        }).collect()
    };
    let mut state = fill(TORUS.chunks);
    let mut kept = Kept::default();
    kept.sync(TORUS, &state, &[], true);
    // The world stops wrapping in z (the lap set changes, chunks the same) while one chunk is
    // edited: only that chunk is dirty, every slot must still come out as a full rewrite.
    let ring = TlasLayout { laps_z: 0, ..TORUS };
    state[4][0] = Some(1000);
    kept.sync(ring, &state, &[4], false);
    assert_exact(&kept, ring, &state, "lap set change with an edit");
    assert_eq!(kept.written, ring.slots(), "a lap set change rewrites every slot");
    // A new chunk layout (more chunks, a wider world, fewer x laps), nothing marked dirty.
    let wide = TlasLayout { chunks: 12, width: 128, laps: 1, ..ring };
    let state = fill(wide.chunks);
    kept.sync(wide, &state, &[], false);
    assert_exact(&kept, wide, &state, "chunk layout change, nothing dirty");
    // Back on the remembered layout, incremental again: an edit writes its chunk only.
    let mut after = state.clone();
    after[11] = [None, Some(2000)];
    kept.sync(wide, &after, &changed(&state, &after), false);
    assert_exact(&kept, wide, &after, "edit after a layout change");
    assert_eq!(kept.written, 2 * lap_pairs(wide), "after a layout change the next edit is incremental");
    // A forced rewrite (rebuild_all) on an unchanged layout writes everything, same result.
    kept.sync(wide, &after, &[], true);
    assert_exact(&kept, wide, &after, "forced rewrite");
    assert_eq!(kept.written, wide.slots());
}

/// A bounded random walk over edits and layouts (state machine): each step the kept TLAS
/// must match both oracles. Seeded; a failure names the seed and step to replay.
#[test]
fn random_edit_walks_match_a_full_rewrite() {
    let layouts = [
        RING,
        TORUS,
        TlasLayout { chunks: 4, width: 64, height: 32, depth: 64, laps: 2, laps_z: 0 },
        TlasLayout { chunks: 4, width: 64, height: 32, depth: 64, laps: 2, laps_z: 2 },
        TlasLayout { chunks: 6, width: 192, height: 64, depth: 128, laps: 1, laps_z: 1 },
    ];
    for seed in [1u64, 0x9e37_79b9_7f4a_7c15, 0xdead_beef] {
        let mut rng = seed;
        let mut roll = |n: u64| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng % n
        };
        let mut blas = 0u32;
        let mut layout = layouts[0];
        let mut state: State = vec![[None, None]; layout.chunks];
        let mut kept = Kept::default();
        kept.sync(layout, &state, &[], true);
        for step in 0..300 {
            let before = state.clone();
            let mut next = layout;
            if roll(12) == 0 {
                next = layouts[roll(layouts.len() as u64) as usize];
                state.resize(next.chunks, [None, None]);
            }
            for _ in 0..roll(4) {
                let i = roll(next.chunks as u64) as usize;
                let k = roll(2) as usize;
                state[i][k] = if roll(4) == 0 { None } else { blas += 1; Some(blas) };
            }
            // A seam pair: the first and last chunk change together.
            if roll(8) == 0 {
                let last = next.chunks - 1;
                for i in [0, last] {
                    blas += 1;
                    state[i][0] = Some(blas);
                }
            }
            let all = roll(20) == 0;
            let dirty = if next == layout { changed(&before, &state) } else { Vec::new() };
            kept.sync(next, &state, &dirty, all);
            let what = format!("seed {seed:#x} step {step}");
            assert_exact(&kept, next, &state, &what);
            if next == layout && !all {
                assert_eq!(kept.written, 2 * dirty.len() * lap_pairs(next), "{what}: only changed chunks' slots");
            }
            layout = next;
        }
    }
}
