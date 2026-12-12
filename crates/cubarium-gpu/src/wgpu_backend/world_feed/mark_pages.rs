//! One mark buffer: an absolute word offset per 4³ page (zero for bare pages),
//! then the allocated pages. The host keeps only offsets and a presence bit per
//! allocated cell. A page is empty precisely when all 64 words have been zeroed.

const WORDS: u32 = 64;

pub(super) struct MarkPages {
    directory: Vec<u32>,
    present: Vec<u64>,
    free: Vec<u32>,
}

/// Only record changes to page ownership and presence bits. A word replaced
/// by another nonzero word needs no CPU state or undo entry.
pub(super) struct Undo {
    slots: usize,
    edits: Vec<Edit>,
}

enum Edit {
    Allocated(u32),
    Freed(u32),
    Flipped(u32),
}

/// Page and word within the page, both x-fastest. See `mark_at` in feed_marks.wgsl.
fn address((w, h, _): (u32, u32, u32), cell: u32) -> (usize, u32) {
    let (x, y, z) = (cell % w, cell / w % h, cell / (w * h));
    let page = x / 4 + w.div_ceil(4) * (y / 4 + h.div_ceil(4) * (z / 4));
    (page as usize, x % 4 + 4 * (y % 4) + 16 * (z % 4))
}

impl MarkPages {
    pub(super) fn new((w, h, d): (u32, u32, u32)) -> Self {
        let pages = w.div_ceil(4) * h.div_ceil(4) * d.div_ceil(4);
        Self { directory: vec![0; pages as usize], present: Vec::new(), free: Vec::new() }
    }

    pub(super) fn clear(&mut self) {
        self.directory.fill(0);
        self.present.clear();
        self.free.clear();
    }

    pub(super) fn bytes(&self) -> u64 {
        4 * (self.directory.len() as u64 + u64::from(WORDS) * self.present.len() as u64)
    }

    /// Leave some room for new marks between growth copies. Never reserve more
    /// than a page per directory entry.
    pub(super) fn grown_bytes(&self) -> u64 {
        let pages = self.directory.len() as u64;
        let used = self.present.len() as u64;
        4 * (pages + u64::from(WORDS) * (used + (used / 4).max(16)).min(pages))
    }

    /// Translate one batch of unique cells to unique physical writes, including
    /// the directory. A deletion always zeroes its old word. Only recycle a slot
    /// in a *later* dispatch so that zero cannot race a new owner's first write.
    pub(super) fn writes(
        &mut self,
        dims: (u32, u32, u32),
        changes: impl Iterator<Item = (u32, u32)>,
        mut write: impl FnMut(u32, u32),
    ) -> Undo {
        let start = self.directory.len() as u32;
        let mut undo = Undo { slots: self.present.len(), edits: Vec::new() };
        let mut emptied = Vec::new();
        for (cell, word) in changes {
            let (page, local) = address(dims, cell);
            let base = &mut self.directory[page];
            if *base == 0 {
                if word == 0 { continue; }
                let slot = self.free.pop().unwrap_or_else(|| {
                    self.present.push(0);
                    (self.present.len() - 1) as u32
                });
                *base = start + slot * WORDS;
                undo.edits.push(Edit::Allocated(page as u32));
                write(page as u32, *base);
            }
            let slot = (*base - start) / WORDS;
            let mask = &mut self.present[slot as usize];
            let bit = 1u64 << local;
            let present = *mask & bit != 0;
            if word == 0 && !present { continue; }
            if present != (word != 0) {
                *mask ^= bit;
                if (slot as usize) < undo.slots {
                    undo.edits.push(Edit::Flipped(slot * WORDS + local));
                }
                if *mask == 0 { emptied.push((page, slot)); }
            }
            write(*base + local, word);
        }
        for (page, slot) in emptied {
            // A later cell in this same page may have filled it again.
            if self.present[slot as usize] == 0 {
                self.directory[page] = 0;
                self.free.push(slot);
                undo.edits.push(Edit::Freed(page as u32));
                write(page as u32, 0);
            }
        }
        undo
    }

    /// Undo an unrecorded dispatch, in reverse order so each free-list push
    /// meets its matching pop. Newly appended slots can simply be truncated.
    pub(super) fn rollback(&mut self, undo: Undo) {
        let start = self.directory.len() as u32;
        for edit in undo.edits.into_iter().rev() {
            match edit {
                Edit::Freed(page) => {
                    let slot = self.free.pop().expect("released in this batch");
                    self.directory[page as usize] = start + slot * WORDS;
                }
                Edit::Flipped(i) => self.present[(i / WORDS) as usize] ^= 1u64 << (i % WORDS),
                Edit::Allocated(page) => {
                    let base = std::mem::take(&mut self.directory[page as usize]);
                    let slot = (base - start) / WORDS;
                    if (slot as usize) < undo.slots { self.free.push(slot); }
                }
            }
        }
        self.present.truncate(undo.slots);
    }

    /// Diagnostics use the directory actually read back from the device.
    pub(super) fn unpack(dims: (u32, u32, u32), buffer: &[u32]) -> Vec<u32> {
        (0..dims.0 * dims.1 * dims.2).map(|cell| {
            let (page, local) = address(dims, cell);
            let base = buffer[page];
            if base == 0 { 0 } else { buffer[(base + local) as usize] }
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scatter_has_no_conflicting_writes_and_reuses_only_empty_pages() {
        let dims = (9, 5, 5);
        let mut pages = MarkPages::new(dims);
        let mut buffer = vec![0u32; 12 + 3 * 64];
        let mut expected = vec![0u32; 9 * 5 * 5];
        let batches: &[&[(u32, u32)]] = &[
            &[(0, 1), (165, u32::MAX), (224, 0)],  // (3,3,3) ends the first page
            &[(0, 0), (4, 7)],                    // still occupied at bit 63
            &[(4, 0), (5, 2), (165, 0)],          // empty then refill the second page
            &[(5, 0), (224, 3)],                  // old slot reused on the partial edge
            &[(0, 4), (224, 0)],
        ];
        for batch in batches {
            let mut written = std::collections::BTreeSet::new();
            pages.writes(dims, batch.iter().copied(), |i, word| {
                assert!(written.insert(i), "two invocations write {i}");
                buffer[i as usize] = word;
            });
            for &(cell, word) in *batch { expected[cell as usize] = word; }
            assert_eq!(MarkPages::unpack(dims, &buffer), expected);
        }
        assert_eq!(pages.bytes(), (12 + 2 * 64) * 4);
    }

    #[test]
    fn a_failed_batch_restores_ownership_masks_and_free_slots() {
        let dims = (33, 3, 3);
        let mut pages = MarkPages::new(dims);
        pages.writes(dims, [(0, 1), (4, 2), (8, 3)].into_iter(), |_, _| {});
        pages.writes(dims, [(8, 0)].into_iter(), |_, _| {});
        let expected = (pages.directory.clone(), pages.present.clone(), pages.free.clone());
        let edits = [(0, 0), (4, 5), (5, 1), (12, 1), (16, 1)];
        let undo = pages.writes(dims, edits.into_iter(), |_, _| {});
        pages.rollback(undo);
        assert_eq!((pages.directory, pages.present, pages.free), expected);
    }

    #[test]
    fn a_sparse_world_allocates_a_directory_and_only_the_touched_pages() {
        let dims = (512, 256, 512);
        let mut pages = MarkPages::new(dims);
        assert_eq!(pages.bytes(), 4 << 20);
        // Even if every visited mark site in the audit were nonzero and alone in a page.
        let n = 269_741;
        let sites = (0..n).map(|i| {
            let (x, y, z) = (i % 128, i / 128 % 64, i / (128 * 64));
            (4 * (x + 512 * (y + 256 * z)), 1)
        });
        pages.writes(dims, sites, |_, _| {});
        assert_eq!(pages.bytes(), (4 << 20) + u64::from(n) * 256);
        assert!(pages.grown_bytes() <= 128 << 20);
        pages.clear();
        assert_eq!(pages.bytes(), 4 << 20);
    }
}
