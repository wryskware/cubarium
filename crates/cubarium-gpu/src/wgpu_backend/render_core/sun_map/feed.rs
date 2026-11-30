//! Adoption precedes GPU publication. Keep old and new footprints through queued
//! revisions, deferred terrain composition and the plant's grow/shrink interval.
use super::{CellBox, PLANT, Schedule, TERRAIN};
use crate::wgpu_backend::render_core::RenderCore;

struct Edit {
    cells: CellBox,
    cause: u8,
    release: Option<f64>,
}

#[derive(Default)]
pub(super) struct Feed {
    edits: Vec<Edit>,
    pub(super) whole: bool,
    whole_release: Option<f64>,
    seen: bool,
}

impl Feed {
    fn whole(&mut self) {
        self.edits.clear();
        self.whole = true;
        self.whole_release = None;
    }
    fn push(&mut self, cells: CellBox, cause: u8) {
        if self.edits.len() >= 4096 {
            self.whole();
        } else {
            self.edits.push(Edit {
                cells,
                cause,
                release: None,
            });
        }
    }
    fn publish(
        &mut self,
        schedule: &mut Schedule,
        dims: (u32, u32, u32),
        wrap_z: bool,
        now: f64,
        settled: bool,
        grow: f32,
    ) {
        if !std::mem::replace(&mut self.seen, true) {
            // The switch can come on in the middle of a load, revision or fade.
            self.whole();
        }
        let end = now + f64::from(grow.max(0.));
        if self.whole {
            if settled {
                self.whole_release.get_or_insert(end);
            }
            if self.whole_release.is_some_and(|t| now >= t) {
                self.whole = false;
                self.whole_release = None;
            }
            *schedule = Schedule::default();
        }
        self.edits.retain_mut(|e| {
            for b in schedule.banks.iter_mut().flatten() {
                b.dirty(&e.cells, dims, wrap_z, e.cause);
            }
            if settled {
                e.release.get_or_insert(if e.cause == TERRAIN { now } else { end });
            }
            e.release.is_none_or(|t| now < t)
        });
    }
}

impl RenderCore {
    /// Present only while the world sun buffers exist. Gate traversal of an encoded
    /// packet's bounds on this so the ordinary presenter does no additional packing.
    pub fn builds_sun_map(&self) -> bool {
        self.sun_map.is_some()
    }

    pub fn sun_feed_whole(&mut self) {
        if let Some(m) = &mut self.sun_map {
            m.feed.whole();
        }
    }

    pub fn sun_feed_terrain(&mut self, b: &CellBox) {
        if let Some(m) = &mut self.sun_map {
            m.feed.push(b.clone(), TERRAIN);
        }
    }

    /// Inclusive, unwrapped bounds as the encoder reports them, including negative laps.
    pub fn sun_feed_plant(&mut self, lo: [i32; 3], hi: [i32; 3]) {
        let Some(m) = &mut self.sun_map else { return };
        let (w, h, d) = self.world_size;
        let range = |i: usize, n: u32, wrap: bool| {
            let left = i64::from(lo[i]);
            let right = i64::from(hi[i]) + 1;
            let n = i64::from(n);
            if wrap {
                let start = left.rem_euclid(n) as u32;
                start..start + (right - left).clamp(0, n) as u32
            } else {
                left.clamp(0, n) as u32..right.clamp(0, n) as u32
            }
        };
        let b = CellBox {
            x: range(0, w, true),
            y: range(1, h, false),
            z: range(2, d, self.wrap_z),
        };
        m.feed.push(b, PLANT);
    }

    /// After this frame's feed submission. Local edits are rebuilt against each
    /// published volume until the last contributing update can have landed.
    pub fn sun_feed_published(&mut self, now: f64, settled: bool, grow: f32) {
        let Some(m) = &mut self.sun_map else { return };
        m.feed
            .publish(&mut m.schedule, self.world_size, self.wrap_z, now, settled, grow);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_bounds_survive_staging_and_retire_after_their_own_fade() {
        let mut f = Feed::default();
        let mut s = Schedule::default();
        let dims = (40, 24, 24);
        f.publish(&mut s, dims, false, 0., true, 0.);
        let b = CellBox {
            x: 4..6,
            y: 1..4,
            z: 8..10,
        };
        f.push(b.clone(), PLANT);
        f.push(b.clone(), TERRAIN);
        f.publish(&mut s, dims, false, 2., false, 3.);
        assert_eq!(f.edits.len(), 2);
        f.publish(&mut s, dims, false, 5., true, 3.);
        assert_eq!(f.edits.len(), 1);
        f.push(b, PLANT);
        f.publish(&mut s, dims, false, 8., false, 3.);
        assert_eq!(f.edits.len(), 1);
        assert_eq!(f.edits[0].release, None);
        f.publish(&mut s, dims, false, 9., true, 3.);
        f.publish(&mut s, dims, false, 12., true, 3.);
        assert!(f.edits.is_empty());
    }
}
