//! FINE-ROWS (CAND-SORT): the frame's draw order, (key, candidate) pairs, put in order by a
//! stable byte-wise radix sort instead of a comparison sort. The result is exactly
//! `sort_unstable`'s: candidates are unique, so that order is total.

/// Below this many pairs the comparison sort is as quick.
const SMALL: usize = 256;

/// Sort `v` by key, then candidate, as `v.sort_unstable()` does. `scratch` is room kept
/// between frames; on return it holds no meaning.
///
/// A stable sort by key alone gives the same order when equal keys already sit in candidate
/// order. That holds when the list is a few runs of rising candidates whose key ranges do not
/// overlap (the plants' run, then the others'). Otherwise the candidate's bytes are sorted
/// first. Bytes every pair shares take no pass.
pub(super) fn sort_pairs(v: &mut Vec<(u64, u32)>, scratch: &mut Vec<(u64, u32)>) {
    let n = v.len();
    if n <= SMALL {
        v.sort_unstable();
        return;
    }
    const RUNS: usize = 8;
    let (mut key_or, mut key_and, mut cand_or, mut cand_and) = (0u64, u64::MAX, 0u32, u32::MAX);
    // Each run of rising candidates and its key range, while there are few.
    let mut runs: Vec<(u64, u64)> = Vec::with_capacity(RUNS);
    let mut last = None;
    let mut few = true;
    for &(key, cand) in v.iter() {
        key_or |= key;
        key_and &= key;
        cand_or |= cand;
        cand_and &= cand;
        if !few { continue; }
        let full = runs.len() == RUNS;
        match runs.last_mut() {
            Some(range) if last < Some(cand) => {
                range.0 = range.0.min(key);
                range.1 = range.1.max(key);
            }
            _ if full => few = false,
            _ => runs.push((key, key)),
        }
        last = Some(cand);
    }
    let apart = few && runs.iter().enumerate()
        .all(|(i, a)| runs[i + 1..].iter().all(|b| a.1 < b.0 || b.1 < a.0));
    // Least significant first: the candidate's bytes (if needed), then the key's.
    let mut digits: Vec<(bool, u32)> = Vec::with_capacity(12);
    if !apart {
        digits.extend((0..4).filter(|b| (cand_or ^ cand_and) >> (8 * b) & 255 != 0).map(|b| (false, b)));
    }
    digits.extend((0..8).filter(|b| (key_or ^ key_and) >> (8 * b) & 255 != 0).map(|b| (true, b)));
    let byte = |(key, b): (bool, u32), p: (u64, u32)| -> usize {
        if key { (p.0 >> (8 * b)) as u8 as usize } else { (p.1 >> (8 * b)) as u8 as usize }
    };
    let mut counts = vec![[0u32; 256]; digits.len()];
    for &p in v.iter() {
        for (c, &d) in counts.iter_mut().zip(&digits) {
            c[byte(d, p)] += 1;
        }
    }
    scratch.clear();
    scratch.resize(n, (0, 0));
    for (c, &d) in counts.iter_mut().zip(&digits) {
        let mut at = 0;
        for slot in c.iter_mut() {
            let k = *slot;
            *slot = at;
            at += k;
        }
        for &p in v.iter() {
            let b = byte(d, p);
            scratch[c[b] as usize] = p;
            c[b] += 1;
        }
        std::mem::swap(v, scratch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(input: Vec<(u64, u32)>, what: &str) {
        let mut want = input.clone();
        want.sort_unstable();
        let mut got = input;
        sort_pairs(&mut got, &mut Vec::new());
        assert_eq!(got, want, "{what}");
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            // xorshift64*: any fixed stream will do.
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
    }

    // Keys as the pass packs them: a plant's (model, level), or another's with the high bit.
    fn draw_key(r: &mut Rng, models: u64) -> u64 {
        let x = r.next();
        let plant = x & 1 == 0;
        let key = (x >> 8) % models << 9 | (x >> 40) % 8 << 1;
        if plant { key } else { 1 << 62 | key | (x >> 50) & 1 }
    }

    #[test]
    fn the_radix_order_is_the_comparison_sorts_on_every_shape() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for n in [0, 1, 2, SMALL, SMALL + 1, 1000, 30_600] {
            // Shuffled distinct candidates under random full-width and pass-shaped keys.
            let mut cands: Vec<u32> = (0..n as u32).collect();
            for i in (1..cands.len()).rev() {
                cands.swap(i, r.next() as usize % (i + 1));
            }
            check(cands.iter().map(|&c| (r.next(), c)).collect(), "random keys");
            check(cands.iter().map(|&c| (draw_key(&mut r, 400), c)).collect(), "draw keys, shuffled");
            check(cands.iter().map(|&c| (r.next() % 3, c)).collect(), "three keys, many equal");
            check(cands.iter().map(|&c| (7, c)).collect(), "all keys equal");
            check(cands.iter().map(|&c| (u64::MAX, c ^ 0xFFFF_0000)).collect(), "high candidate bytes");
            // Rising candidates: plants then others (the pass's usual list), and one run.
            let rising: Vec<u32> = (0..n as u32).map(|c| c * 3 + 1).collect();
            let (mut plants, mut others): (Vec<_>, Vec<_>) =
                rising.iter().map(|&c| (draw_key(&mut r, 300), c)).partition(|p| p.0 >> 62 == 0);
            plants.append(&mut others);
            check(plants, "plants run then others run");
            check(rising.iter().map(|&c| (draw_key(&mut r, 3), c)).collect(), "one rising run, interleaved keys");
            // Already sorted, reversed, and two runs whose key ranges overlap.
            let mut sorted: Vec<_> = rising.iter().map(|&c| (r.next() % 50, c)).collect();
            sorted.sort_unstable();
            check(sorted.clone(), "already sorted");
            sorted.reverse();
            check(sorted, "reversed");
            let half = n / 2;
            let overlap: Vec<_> = rising[half..].iter().chain(&rising[..half]).map(|&c| (r.next() % 4, c)).collect();
            check(overlap, "two rising runs with shared keys");
            // Many short rising runs, past the runs the shortcut tracks.
            let saw: Vec<_> = (0..n as u32).map(|i| ((i % 5) as u64, (i % 9) * 10_000 + i / 9)).collect();
            check(saw, "many runs");
        }
    }
}
