//! VRAM-TESTS: independent checks of the extra pass's job room rule (`job_room.rs`), from
//! the package's stated rule, not from the code's output:
//! - the room starts at the floor (1 MiB of jobs) unless today's room (1.5 jobs a pixel, at
//!   least 64) is less, and never passes today's room;
//! - a read-back asking for more than seven eighths of the room grows it at once to at least
//!   half again what was asked (rounded up to whole 64 KiB grains of 4096 jobs);
//! - after 120 read-backs in a row asking for little, it shrinks to half again their peak,
//!   never under the floor; a read asking for most of the room restarts the count;
//! - after any read-back the room holds at least the jobs that read asked for (or today's
//!   whole room): with the read-back one frame behind, a steady view passes its room on at
//!   most one frame after a jump.
#![forbid(unsafe_code)]

use super::job_room::{FLOOR_JOBS, QUIET_READS, Room, cap};

/// 3840 x 2160.
const PX4K: u64 = 3840 * 2160;
/// The grain rooms round up to (64 KiB of 16-byte jobs), as the module states.
const GRAIN_JOBS: u64 = 4096;

fn room(r: &Room, px: u64) -> u64 {
    r.for_picture(px, FLOOR_JOBS)
}

/// Half again `n`, rounded up (the least room a growth to "1.5x" may give).
fn half_again(n: u64) -> u64 {
    (3 * n).div_ceil(2)
}

#[test]
fn the_job_room_grows_only_past_seven_eighths_to_half_again_and_never_past_todays_room() {
    // Hand-worked: today's room at 4K is 1.5 x 8,294,400 = 12,441,600 jobs; at 96 x 64 it is
    // 9,216, less than the floor of 65,536, so a small picture starts with today's room.
    assert_eq!(cap(PX4K), 12_441_600);
    assert_eq!(room(&Room::new(), PX4K), FLOOR_JOBS);
    assert_eq!(room(&Room::new(), 96 * 64), 9_216, "a picture whose whole room is under the floor");
    assert_eq!(cap(1), 64, "today's room is at least 64 jobs");

    // At the floor (65,536), seven eighths is exactly 57,344: that many is not past it.
    let mut r = Room::new();
    assert!(!r.asked(57_344, PX4K, FLOOR_JOBS), "exactly seven eighths grew the room");
    assert_eq!(room(&r, PX4K), FLOOR_JOBS);
    // One more is past it: at once to half again (86,017.5, so at least 86,018), within a grain.
    assert!(r.asked(57_345, PX4K, FLOOR_JOBS), "past seven eighths did not grow the room");
    let grown = room(&r, PX4K);
    assert!(grown >= half_again(57_345) && grown < half_again(57_345) + GRAIN_JOBS, "57,345 asked: room {grown}");
    assert_eq!(grown % GRAIN_JOBS, 0, "rooms are whole grains: {grown}");

    // A jump far past the room grows it in one step (not by 1.5x of the old room).
    assert!(r.asked(5_000_000, PX4K, FLOOR_JOBS));
    let big = room(&r, PX4K);
    assert!(big >= 7_500_000 && big < 7_500_000 + GRAIN_JOBS, "5,000,000 asked: room {big}");

    // Asking for today's room or more gives today's room exactly, never more.
    assert!(r.asked(cap(PX4K) - 1, PX4K, FLOOR_JOBS));
    assert_eq!(room(&r, PX4K), cap(PX4K));
    assert!(!r.asked(10 * cap(PX4K), PX4K, FLOOR_JOBS), "a room already at today's grew");
    assert_eq!(room(&r, PX4K), cap(PX4K));
    // The same room seen at a smaller picture is that picture's whole room.
    assert_eq!(room(&r, 1920 * 1080), cap(1920 * 1080));
}

#[test]
fn the_job_room_shrinks_after_quiet_reads_to_half_again_their_peak_and_a_loud_read_restarts_the_count() {
    // At today's room (4K), so a loud read cannot grow it further but still breaks the quiet.
    let mut r = Room::new();
    assert!(r.asked(cap(PX4K), PX4K, FLOOR_JOBS));
    let full = room(&r, PX4K);
    assert_eq!(full, cap(PX4K));
    for _ in 0..QUIET_READS / 2 {
        assert!(!r.asked(0, PX4K, FLOOR_JOBS));
    }
    // A read asking for most of the room: no growth (it is at today's) but the count restarts.
    assert!(!r.asked(full, PX4K, FLOOR_JOBS));
    for i in 0..QUIET_READS - 1 {
        assert!(!r.asked(0, PX4K, FLOOR_JOBS), "shrank after {} quiet reads since a loud one", i + 1);
    }
    assert_eq!(room(&r, PX4K), full);
    // The 120th quiet read in a row: nothing was asked, so down to the floor.
    assert!(r.asked(0, PX4K, FLOOR_JOBS), "no shrink after {QUIET_READS} reads asking for nothing");
    assert_eq!(room(&r, PX4K), FLOOR_JOBS, "zero jobs asked: the floor");

    // From today's room again, a window whose largest ask is 1,000,000 (the rest less, in any
    // order) shrinks to half again that peak: 1,500,000 rounded up to a grain.
    let mut r = Room::new();
    r.asked(cap(PX4K), PX4K, FLOOR_JOBS);
    for i in 0..QUIET_READS {
        let want = if i == 37 { 1_000_000 } else { (u64::from(i) * 7_919) % 900_000 };
        let changed = r.asked(want, PX4K, FLOOR_JOBS);
        assert_eq!(changed, i + 1 == QUIET_READS, "read {i} changed the room: {changed}");
    }
    let small = room(&r, PX4K);
    assert!(small >= 1_500_000 && small < 1_500_000 + GRAIN_JOBS, "peak 1,000,000: room {small}");

    // A small picture whose whole room is under the floor never shrinks below that room.
    let px = 96 * 64;
    let mut r = Room::new();
    for _ in 0..3 * QUIET_READS {
        r.asked(0, px, FLOOR_JOBS);
        assert_eq!(room(&r, px), cap(px));
    }
}

/// A small deterministic generator (no seedless randomness in tests).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// The rule's laws over a long mixed sequence of read-backs at several picture sizes: a
/// level that drifts, jumps up and down, zeros and asks past today's room. After each read:
/// the room is within [min(floor, today's), today's]; it holds at least what that read asked
/// for (or today's whole room); it changes exactly when `asked` says so; it grows only on a
/// read past seven eighths, and then to at least half again that read; it shrinks only after
/// at least 120 quiet reads in a row, and then to at least half again the largest of the last
/// 120 (never under what the window asked).
/// The stated rule's own boundary (added by the parent with the fix): a window whose largest
/// ask was under half the room gives memory back, down to half again that ask; one whose
/// largest ask was over half keeps the room.
#[test]
fn the_job_room_shrinks_when_the_windows_peak_was_under_half_of_it() {
    let full = cap(PX4K);
    for (peak, shrinks) in [(5_000_000u64, true), (full / 2, true), (full / 2 + 4096, false), (full * 3 / 4, false)] {
        let mut r = Room::starting(FLOOR_JOBS);
        assert!(r.asked(full, PX4K, FLOOR_JOBS));
        for i in 0..QUIET_READS {
            let changed = r.asked(peak, PX4K, FLOOR_JOBS);
            assert_eq!(changed, shrinks && i + 1 == QUIET_READS, "peak {peak}, read {i}");
        }
        let now = room(&r, PX4K);
        if shrinks {
            assert!(now >= half_again(peak) && now < half_again(peak) + 4096 && now < full, "peak {peak}: room {now}");
            assert!(peak * 8 <= now * 7, "peak {peak}: the shrunk room {now} would grow again at once");
        } else {
            assert_eq!(now, full, "peak {peak}");
        }
    }
}

#[test]
fn the_job_room_keeps_its_laws_over_a_long_mixed_run_of_read_backs() {
    let sizes = [96 * 64, 1920 * 1080, 2560 * 1440, PX4K];
    let mut g = Lcg(0x5EED_0F_70B5);
    let mut r = Room::new();
    let mut px = PX4K;
    let mut level = 100_000u64;
    // Quiet reads in a row since the room last changed or a read was loud, and their asks.
    let mut quiet: Vec<u64> = Vec::new();
    let (mut grew, mut shrank) = (0, 0);
    for step in 0..40_000u32 {
        if g.below(500) == 0 {
            px = sizes[g.below(sizes.len() as u64) as usize];
        }
        match g.below(1000) {
            0..=3 => level = g.below(cap(px) * 2),
            4..=9 => level = g.below(level.max(1)),
            _ => {}
        }
        let want = match g.below(100) {
            0 => 0,
            1 => cap(px) + g.below(1000),
            _ => level / 2 + g.below(level / 2 + 1),
        };
        let lo = FLOOR_JOBS.min(cap(px));
        let before = room(&r, px);
        let changed = r.asked(want, px, FLOOR_JOBS);
        let after = room(&r, px);
        let at = format!("step {step}: {want} asked at {px} px, room {before} -> {after}");
        assert!(after >= lo && after <= cap(px), "{at}: outside [{lo}, {}]", cap(px));
        assert!(after >= want.min(cap(px)), "{at}: the room holds less than was just asked");
        assert_eq!(changed, after != before, "{at}: `asked` said {changed}");
        let loud = want * 8 > before * 7;
        if after > before {
            grew += 1;
            assert!(loud, "{at}: grew on a read not past seven eighths");
            assert!(after >= half_again(want).min(cap(px)), "{at}: grew to less than half again");
        }
        if after < before {
            shrank += 1;
            assert!(!loud, "{at}: shrank on a loud read");
            quiet.push(want);
            assert!(quiet.len() >= QUIET_READS as usize, "{at}: shrank after {} quiet reads", quiet.len());
            let peak = quiet[quiet.len() - QUIET_READS as usize..].iter().copied().max().unwrap();
            assert!(after >= half_again(peak).min(cap(px)), "{at}: shrank under half again the window's peak {peak}");
        }
        if changed || loud {
            quiet.clear();
        } else {
            quiet.push(want);
        }
    }
    assert!(grew > 20 && shrank > 20, "the run did not exercise the rule: {grew} growths, {shrank} shrinks");
}
