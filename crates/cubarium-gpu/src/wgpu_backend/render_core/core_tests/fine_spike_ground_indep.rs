//! FINE-SPIKE (independent pass): the ground table packed off the presenter
//! ([`GroundWords::pack`]) and set with [`RenderCore::set_ground_words`] is what the device
//! holds, over a sequence of tables that grow a little, grow a lot, shrink and repeat; a
//! table that grows a little is written in place (the same buffer, its groups kept); a table
//! packed for another world is refused and leaves the device's table as it was.
//!
//! Oracle: a fresh core's [`RenderCore::set_ground`] of the same paint (a from-scratch pack
//! written into a new buffer), read back from the device. Run with
//! `cargo nextest run -p cubarium-gpu --lib -E 'test(fine_spike_indep)'`.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::life_feed::read_words;
use crate::wgpu_backend::render_core::meadow::{GroundPaint, GroundQuarters, GroundWords, words_at};

/// Paint at `n` supports and `q` quarter-painted ones from a fixed LCG (`seed`), inside a
/// world of `world` (some flat paint bare: high byte 0, left out of the table).
fn paint(n: usize, q: usize, seed: u32, world: (u32, u32, u32)) -> (Vec<GroundPaint>, Vec<GroundQuarters>) {
    let mut s = seed;
    let mut next = || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        s >> 8
    };
    let site = |next: &mut dyn FnMut() -> u32| [next() % world.0, 1 + next() % (world.1 - 1), next() % world.2];
    let flat = (0..n).map(|i| {
        let at = site(&mut next);
        GroundPaint { site: at, rgba: if i % 7 == 3 { 0x0012_3456 } else { 0xff00_0000 | next() & 0x00ff_ffff } }
    }).collect();
    let quarters = (0..q).map(|_| {
        let at = site(&mut next);
        GroundQuarters { site: at, rgba: std::array::from_fn(|_| 0xff00_0000 | next() & 0x00ff_ffff) }
    }).collect();
    (flat, quarters)
}

/// The device's ground table: `len` words at the table's place.
fn table(gpu: &Gpu, core: &RenderCore, len: usize) -> Vec<u32> {
    let at = (words_at() / 4) as usize;
    let words = read_words(gpu, &core.fine_sun.buffer, words_at() + 4 * len as u64).expect("read the scene words");
    words[at..at + len].to_vec()
}

/// **A sequence of ground tables set from words packed ahead ends, each time, with what a
/// fresh core holds after a from-scratch set of the same paint; a little growth is written
/// in place; a table packed for another world is refused and changes nothing.** Tables: 300
/// supports and 40 quarter-painted (the first, a new buffer), the same plus one support (a
/// few words more: the same buffer), ten times as many (grown), 50 (shrunk: the same buffer),
/// the 50 again. Rejects a packed table that differs from the presenter's own pack, a
/// growth that makes a new buffer every few words (groups bound afresh on the presenter), a
/// shrink that leaves the longer table's head readable as the new one, and a mismatched world
/// written anyway.
#[test]
fn fine_spike_indep_ground_words_set_in_place_equal_a_fresh_pack() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let gpu = &rig.gpu;
    let p = rig.r.params();
    let mut core = rig.core();
    let world = core.world_size();
    assert_eq!(world, (p.width, p.height, p.depth), "the core's world is the renderer's");

    let (f1, q1) = paint(300, 40, 7, world);
    let mut f2 = f1.clone();
    f2.push(GroundPaint { site: [world.0 - 1, 2, world.2 - 1], rgba: 0xff11_2233 });
    let (f3, q3) = paint(3000, 400, 11, world);
    let (f4, q4) = paint(50, 0, 13, world);
    let steps: [(&str, &[GroundPaint], &[GroundQuarters], Option<bool>); 5] = [
        ("first", &f1, &q1, None),
        ("one support more", &f2, &q1, Some(true)),
        ("ten times as many", &f3, &q3, None),
        ("shrunk", &f4, &q4, Some(true)),
        ("the same again", &f4, &q4, Some(true)),
    ];
    for (what, flat, quarters, same_buffer) in steps {
        let before = core.fine_sun.buffer.clone();
        let packed = GroundWords::pack(flat, quarters, world).expect("the paint packs");
        assert!(!packed.words.is_empty(), "fixture: {what} paints the ground");
        core.set_ground_words(&gpu, &packed, None, true).expect("set the packed table");
        let got = table(&gpu, &core, packed.words.len());

        let mut fresh = rig.core();
        fresh.set_ground(&gpu, flat, quarters, None, true).expect("set from scratch");
        let want = table(&gpu, &fresh, packed.words.len());
        assert!(got == want, "{what}: the table set from words packed ahead differs from a fresh core's from-scratch set");
        if let Some(same) = same_buffer {
            assert_eq!(core.fine_sun.buffer == before, same, "{what}: the scene words buffer was made again for a table that fits");
        }
    }

    // Packed for another world: refused, the device's table as it was.
    let held = table(&gpu, &core, GroundWords::pack(&f4, &q4, world).unwrap().words.len());
    let (f5, q5) = paint(80, 5, 17, world);
    let other = GroundWords::pack(&f5, &q5, (world.0 + 16, world.1, world.2)).expect("packs for the other world");
    assert!(core.set_ground_words(&gpu, &other, None, true).is_err(), "a table packed for another world was taken");
    assert_eq!(table(&gpu, &core, held.len()), held, "a refused table changed the device's");
    assert!(gpu.take_errors().is_empty(), "GPU validation errors");
}
