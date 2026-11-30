//! Independent fixtures: scalar face oracle, unfiltered offers, and serial-host parity.
use super::super::*;
use host::ExchangeBackend;

fn knobs() -> Params {
    Params {
        min_spread: 0.001,
        transfer_cap: 0.3,
        deadband: 0.00001,
        retain_rock: 0.02,
        retain_soil: 0.04,
    }
}

#[derive(Clone)]
struct Fixture {
    grid: Grid,
    layout: Stride,
    free: Vec<f64>,
    void: Vec<u128>,
    sky: Vec<u32>,
    wet: Vec<u128>,
    full: Vec<u128>,
    head: Vec<f64>,
    drive: Vec<f64>,
}

impl Fixture {
    fn new(width: usize, depth: usize, height: usize, wrap_z: bool) -> Self {
        let grid = Grid {
            width,
            depth,
            height,
            wrap_z,
        };
        let masks = vec![0; grid.plane() * grid.mask_words()];
        Self {
            grid,
            layout: Stride(grid.mask_words()),
            free: vec![0.0; grid.cells()],
            void: masks.clone(),
            sky: vec![height as u32; grid.plane()],
            wet: masks.clone(),
            full: masks,
            head: vec![0.0; grid.cells()],
            drive: vec![0.0; grid.cells()],
        }
    }

    fn open(&mut self, col: usize, lo: usize, hi: usize) {
        for y in lo..=hi {
            self.void[self.layout.index(col, y)] |= 1 << (y % MASK_ROWS);
        }
    }

    fn water(&mut self, col: usize, lo: usize, hi: usize, top: f64) {
        self.open(col, lo, hi);
        for y in lo..=hi {
            self.free[y * self.grid.plane() + col] = if y == hi { top } else { 1.0 };
        }
    }

    fn geometry(&mut self) {
        // Derive the skyline from the geometry, independently of the shortcut.
        for col in 0..self.grid.plane() {
            let mut bed = self.grid.height;
            while bed > 0
                && self
                    .layout
                    .has(self.layout.column(&self.void, col), bed - 1)
            {
                bed -= 1;
            }
            self.sky[col] = bed as u32;
        }
        self.heads();
    }

    fn heads(&mut self) {
        self.wet.fill(0);
        for (i, &free) in self.free.iter().enumerate() {
            let y = i / self.grid.plane();
            if free > 0.0 {
                self.wet[self.layout.index(i % self.grid.plane(), y)] |= 1 << (y % MASK_ROWS);
            }
            self.head[i] = y as f64;
        }
        let words = self.layout.words();
        for col in 0..self.grid.plane() {
            column_heads_words(
                self.grid,
                self.layout,
                col,
                self.layout.column(&self.wet, col),
                &mut self.full[col * words..(col + 1) * words],
                &self.free,
                |i, h| self.head[i] = h,
            );
        }
        self.drive.clone_from(&self.head);
    }

    fn field(&self) -> Field<'_, Stride> {
        Field {
            grid: self.grid,
            layout: self.layout,
            free: &self.free,
            void: &self.void,
            soil: &[],
            sky: &self.sky,
            wet: &self.wet,
            full: &self.full,
            head: &self.head,
            drive: &self.drive,
        }
    }
}

// Keep the source column and destination as well as the source row and exact amount.
// Sorting preserves multiplicity (including two different faces to the same neighbour).
type Offer = (usize, usize, usize, usize, u64);
fn offers<L: Layout>(field: &Field<L>, shortcut: bool) -> Vec<Offer> {
    let mut out = Vec::new();
    for col in 0..field.grid.plane() {
        let mut emit = |row, n, to, q: f64| out.push((col, row, n, to, q.to_bits()));
        if shortcut {
            column_edges(field, &knobs(), col, &mut emit);
        } else {
            column_edges_inner(field, &knobs(), col, &mut emit, false);
        }
    }
    out.sort_unstable();
    out
}

fn equal_offers(f: &Fixture, label: &str) -> Vec<Offer> {
    let reference = offers(&f.field(), false);
    assert_eq!(offers(&f.field(), true), reference, "{label}");
    // Exercise the specialized one-word layout too, on the same actual fixture.
    if f.layout.words() == 1 {
        let one = Field {
            grid: f.grid,
            layout: One,
            free: &f.free,
            void: &f.void,
            soil: &[],
            sky: &f.sky,
            wet: &f.wet,
            full: &f.full,
            head: &f.head,
            drive: &f.drive,
        };
        assert_eq!(offers(&one, true), reference, "One: {label}");
    }
    reference
}

#[test]
fn independent_pipe_owned_faces_at_endpoints_words_and_wrapped_neighbours() {
    for (lo, hi) in [
        (0, 2),
        (2, 10),
        (124, 132),
        (252, 260),
        (127, 128),
        (255, 256),
    ] {
        let height = hi + 3; // Includes partially used final mask words.
        for (wrap_z, target) in [(false, 3), (false, 2), (true, 6)] {
            for hole in [lo, (lo + hi) / 2, hi, hi + 1] {
                for bank in [lo, hi, hi + 2, height] {
                    let mut f = Fixture::new(3, 3, height, wrap_z);
                    f.water(0, lo, hi, 0.375);
                    f.open(0, hi + 1, height - 1);
                    if bank < height {
                        f.open(target, bank, height - 1);
                    }
                    f.open(target, hole, hole);
                    f.geometry();
                    let field = f.field();
                    // Deliberately scalar: no word masks, sky max, or exclusive end arithmetic.
                    let expected = field.grid.neighbours(0).into_iter().any(|n| {
                        n != NONE
                            && (lo..=hi).any(|y| {
                                f.layout.has(f.layout.column(&f.void, n), y)
                                    && (y < f.sky[0] as usize || y < f.sky[n] as usize)
                            })
                    });
                    let label = format!(
                        "lo={lo} hi={hi} hole={hole} bank={bank} target={target} wrap={wrap_z}"
                    );
                    assert_eq!(
                        has_local_face(&field, 0, &field.grid.neighbours(0), lo, hi),
                        expected,
                        "face oracle: {label}"
                    );
                    let edges = equal_offers(&f, &label);
                    if hole <= hi && hole < f.sky[target] as usize {
                        assert!(
                            edges
                                .iter()
                                .any(|&(c, y, n, _, _)| c == 0 && y == hole && n == target),
                            "cave must actually receive: {label}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn independent_pipe_owned_lakes_and_multiple_stacks() {
    for tops in [[1.0, 1.0, 1.0], [0.375, 0.375, 0.375], [0.2, 0.8, 0.5]] {
        let mut f = Fixture::new(3, 1, 47, false);
        for (col, top) in tops.into_iter().enumerate() {
            f.open(col, 2, 46);
            f.water(col, 2, 41, top);
        }
        f.geometry();
        assert!(equal_offers(&f, "deep supported lake, still or moving surface").is_empty());
    }
    // A skipped first stack must not hide a later cave face or later stack.
    let mut f = Fixture::new(3, 1, 25, false);
    for (lo, hi) in [(2, 5), (9, 14), (18, 21)] {
        f.water(0, lo, hi, 0.6);
    }
    f.open(1, 11, 11);
    f.open(2, 20, 20);
    f.geometry();
    let edges = equal_offers(&f, "three separate stacks with internal cave faces");
    for (row, target) in [(11, 1), (20, 2)] {
        assert!(
            edges
                .iter()
                .any(|&(c, y, n, _, _)| c == 0 && y == row && n == target)
        );
    }
}

#[test]
fn independent_pipe_owned_downward_room_on_later_rows_and_strict_thresholds() {
    // All these rows share one head, even the almost-full internal cell. Only the
    // later row has a positive driving drop; its tiny offer must survive the skip.
    for below in [0.5, 1.0 - ROOM_EPS / 2.0, 1.0] {
        for drop in [0.0, 0.25] {
            let mut f = Fixture::new(3, 1, 9, false);
            f.open(0, 2, 8);
            f.water(0, 2, 6, 0.4);
            f.free[3 * f.grid.plane()] = below;
            f.heads();
            // An explicit driver-supplied common head isolates the eligibility
            // boundary from head construction (which is tested by the short run).
            for y in 2..=6 {
                f.head[y * f.grid.plane()] = 6.4;
                f.drive[y * f.grid.plane()] = 6.4;
            }
            f.drive[4 * f.grid.plane()] += drop;
            f.sky[0] = 2;
            let expected = below < 1.0 && drop > 0.0;
            assert_eq!(
                downward_room(&f.field(), 0, 4),
                expected,
                "free={below} drop={drop}"
            );
            let edges = equal_offers(&f, "internal downward receiver");
            assert_eq!(
                edges
                    .iter()
                    .any(|&(c, y, n, to, _)| (c, y, n, to) == (0, 4, 0, 3)),
                expected
            );
        }
    }
    // The bottom cell can drain into a dry or partially filled receiver as well.
    for receiver in [0.0, 0.25] {
        let mut f = Fixture::new(3, 1, 9, false);
        f.open(0, 1, 8);
        f.water(0, 3, 6, 0.4);
        f.free[2 * f.grid.plane()] = receiver;
        f.geometry();
        assert!(
            equal_offers(&f, "draining stack bottom")
                .iter()
                .any(|&(c, y, n, to, _)| (c, y, n, to) == (0, 3, 0, 2))
        );
    }
}

#[test]
fn independent_pipe_owned_empty_sky_uses_every_local_face() {
    let mut f = Fixture::new(3, 1, 13, false);
    for col in 0..3 {
        f.open(col, 2, 12);
    }
    f.water(0, 2, 9, 0.6);
    f.water(1, 2, 7, 0.3);
    f.geometry();
    f.sky.clear();
    let edges = equal_offers(&f, "pipes disabled");
    assert!(
        !edges.is_empty(),
        "empty-sky comparison needs actual horizontal offers"
    );
    assert!(edges.iter().any(|&(c, _, n, _, _)| c == 0 && n == 2));
}

fn reference_exchange(f: &mut Fixture) {
    // Same rules as the serial host, with only phase B replaced by the unfiltered
    // walk. No alternate shortcut, and no sorting that changes summation order.
    f.heads();
    let mut confined = vec![0; f.wet.len()];
    let words = f.layout.words();
    for col in 0..f.grid.plane() {
        confined_words(
            f.grid,
            f.layout,
            f.layout.column(&f.void, col),
            f.layout.column(&f.full, col),
            &mut confined[col * words..(col + 1) * words],
        );
    }
    for _ in 0..HEAD_PASSES {
        let mut next = f.drive.clone();
        let mut raised = false;
        for col in 0..f.grid.plane() {
            raised |= column_drive_pass(
                f.grid,
                f.layout,
                col,
                &f.wet,
                &confined,
                &f.drive,
                |i, h| next[i] = h,
            );
        }
        f.drive = next;
        if !raised {
            break;
        }
    }
    let mut proposed = vec![0.0; f.free.len()];
    let mut edges = Vec::new();
    for col in 0..f.grid.plane() {
        column_edges_inner(
            &f.field(),
            &knobs(),
            col,
            |row, n, to, q| {
                let dst = to * f.grid.plane() + n;
                proposed[dst] += q;
                edges.push((row * f.grid.plane() + col, dst, q));
            },
            false,
        );
    }
    let mut delta: Vec<_> = proposed
        .iter()
        .zip(&f.free)
        .map(|(&p, &v)| p * accept(p, v))
        .collect();
    for (src, dst, q) in edges {
        delta[src] -= moved(q, proposed[dst], f.free[dst]);
    }
    for (v, d) in f.free.iter_mut().zip(delta) {
        if d != 0.0 {
            *v = commit(*v, d);
        }
    }
    f.heads();
}

#[test]
fn independent_pipe_owned_short_run_matches_unfiltered_state_each_substep() {
    let mut live = Fixture::new(6, 1, 13, false);
    for (col, bed) in [1, 1, 1, 7, 1, 1].into_iter().enumerate() {
        live.open(col, bed, 12);
    }
    for col in 0..3 {
        live.water(col, 1, 6, 0.6);
    }
    live.open(3, 3, 4); // Cave beside the lake, with a solid roof at 5..6.
    live.water(3, 7, 9, 0.5); // Raised source spilling over a ledge into column 4.
    live.water(5, 5, 5, 0.7); // Suspended pocket with empty room below.
    live.geometry();
    let mut reference = live.clone();
    let mut host = host::Serial::default();
    let p = pipes::PipeParams {
        voxel_m: 0.1,
        manning: [0.04, 0.06],
        retain: [0.02, 0.04],
        cfl: 0.4,
        max_steps: 4,
        theta: 0.7,
        froude_max: 1.0,
        damping: 0.05,
        damping_depth: 0.2,
        deadband: 0.00001,
        hold: 0.001,
        q_stop: 0.000001,
        still_head: 0.0,
        still_speed: 0.0,
        still_wake: 1.0,
    };
    let mut scratch = [pipes::PipeScratch::default(), pipes::PipeScratch::default()];
    let mut qx = [vec![0.0; 6], vec![0.0; 6]];
    let mut qz = qx.clone();
    let mut speed = [0.0; 2];
    let (mut pipe_moved, mut rained) = (0.0, 0.0);
    for tick in 0..240 {
        if tick % 7 == 0 {
            // Identical external rain, with no dependence on either arm's result.
            for f in [&mut live, &mut reference] {
                let i = 10 * f.grid.plane();
                f.free[i] += 0.03;
                f.heads();
            }
            rained += 0.03;
        }
        host.exchange_sleeping(
            live.grid,
            &mut live.free,
            &live.void,
            &[],
            &live.sky,
            &mut live.wet,
            &knobs(),
            None,
        );
        live.heads();
        reference_exchange(&mut reference);
        assert_eq!(live.free, reference.free, "exchange free at substep {tick}");
        assert_eq!(live.wet, reference.wet, "exchange wet at substep {tick}");
        assert_eq!(
            live.head, reference.head,
            "exchange heads at substep {tick}"
        );
        if tick == 0 {
            let at = |col, y| y * live.grid.plane() + col;
            assert!(live.free[at(3, 3)] > 0.0, "lake must feed the cave");
            assert!(live.free[at(5, 4)] > 0.0, "pocket must drain down");
        }
        for (arm, f) in [&mut live, &mut reference].into_iter().enumerate() {
            let report = pipes::step(
                &host::Exec::serial(),
                pipes::Surface {
                    grid: f.grid,
                    free: &mut f.free,
                    wet: &mut f.wet,
                    soil: &[],
                    sky: &f.sky,
                    qx: &mut qx[arm],
                    qz: &mut qz[arm],
                    marks: crate::water::Marks::none(),
                },
                &mut scratch[arm],
                &p,
                0.01,
                speed[arm],
                None,
            );
            assert!(report.unplaced.is_empty());
            speed[arm] = report.speed;
            if arm == 0 {
                pipe_moved += report.moved;
            }
            f.heads();
        }
        assert_eq!(live.free, reference.free, "pipes free at substep {tick}");
        assert_eq!(live.wet, reference.wet, "pipes wet at substep {tick}");
        assert_eq!(live.head, reference.head, "pipes heads at substep {tick}");
        if tick == 0 {
            assert!(qx[0][3] > 0.0, "raised source must spill over the ledge");
        }
        assert_eq!(qx[0], qx[1], "pipe momentum at substep {tick}");
        assert_eq!(qz[0], qz[1]);
    }
    assert!(
        pipe_moved > 0.0 && rained > 0.0,
        "exercise moving pipes and rain"
    );
    assert!(
        live.free[live.grid.plane() + 4] > 0.0,
        "waterfall must reach the low floor"
    );
}

#[test]
fn independent_pipe_owned_dry_receiver_ignores_cached_head() {
    let mut f = Fixture::new(3, 1, 12, false);
    f.open(0, 1, 11);
    f.water(0, 1, 8, 0.5);
    f.geometry();
    let mut backend = host::Serial::default();
    backend.exchange_sleeping(
        f.grid,
        &mut f.free,
        &f.void,
        &[],
        &f.sky,
        &mut f.wet,
        &knobs(),
        None,
    );

    // A driver can remove free water between exchanges (pipes, evaporation, uptake).
    // Dry cells have no current water head; the host's cached old head is irrelevant.
    f.free.fill(0.0);
    f.water(0, 4, 6, 0.5);
    f.heads();
    let mut reference = f.clone();
    let edges = offers(&reference.field(), false);
    assert!(
        edges
            .iter()
            .any(|&(c, y, n, to, _)| (c, y, n, to) == (0, 4, 0, 3)),
        "unfiltered stack must drain into the now-dry cell"
    );
    backend.exchange_sleeping(
        f.grid,
        &mut f.free,
        &f.void,
        &[],
        &f.sky,
        &mut f.wet,
        &knobs(),
        None,
    );
    reference_exchange(&mut reference);
    let receiver = 3 * f.grid.plane();
    assert_eq!(
        f.free[receiver], reference.free[receiver],
        "cached head of a dry receiver must not suppress a downward offer"
    );
    assert_eq!(f.free, reference.free);
    assert_eq!(f.wet, reference.wet);
}
