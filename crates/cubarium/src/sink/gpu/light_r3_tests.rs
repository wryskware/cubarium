//! R3-PACKER-TESTS: the glow set's terrain counts, now one copy its grids share.
//!
//! Contract (the brief, not the code): every grid of a [`GlowSet`] reads the terrain as its own
//! dense copy did. An edit through the set reaches every grid, so each lit grid spreads again
//! and lights as a set built on the edited terrain from scratch does; an edit to one grid's copy
//! is seen by that grid only (copy on write), never by another grid still holding the counts.
//!
//! Oracles: a second set built on the edited terrain directly (its spread and every grid's
//! bytes); the counts from scratch of a lone [`Glow`] on that terrain; the other grids' counts
//! snapshotted before a one-grid edit. CPU only (no device), but under `sink::gpu`: run through
//! labd, never on the desktop.
#![forbid(unsafe_code)]

use super::*;

fn config() -> Config {
    Config { width: 24, height: 12, depth: 6, ..Config::default() }
}

/// A rock wall filling glow column x 8..12 (whole glow cells: no light enters it), air elsewhere, in the world's `(y · depth + z) · width + x` order.
fn walled(c: &Config) -> Vec<Material> {
    (0..c.width * c.height * c.depth)
        .map(|i| if (8..12).contains(&(i % c.width)) { Material::Rock } else { Material::Air })
        .collect()
}

/// A door dug through the wall, one whole glow cell (x 8..12, y 4..8, z 0..4), and one air cell
/// filled at (3, 1, 1).
fn flips() -> Vec<(u32, u32, u32, bool)> {
    let mut f = vec![(3, 1, 1, false)];
    for y in 4..8 {
        for z in 0..4 {
            for x in 8..12 {
                f.push((x, y, z, true));
            }
        }
    }
    f
}

fn edited(c: &Config, mut m: Vec<Material>) -> Vec<Material> {
    for (x, y, z, air) in flips() {
        m[((y * c.depth + z) * c.width + x) as usize] = if air { Material::Air } else { Material::Rock };
    }
    m
}

/// A steady emitter and two curves', all beside the wall (so the door changes their light).
fn emitters() -> Vec<((u32, u32, u32), u8, [f32; 3])> {
    vec![((5, 5, 1), 0, [0.05, 0.56, 0.94]), ((13, 5, 2), 1, [0.9, 0.6, 0.1]), ((6, 2, 5), 3, [0.4, 0.9, 0.2])]
}

fn counts(g: &Glow) -> (Vec<u16>, Vec<u16>) {
    (g.total.to_vec(), g.air.to_vec())
}

/// Requirement 5 through the set: after an edit every grid's counts are the edited terrain's
/// from scratch, every lit grid spreads again (each sees the terrain moved), and each grid's light
/// is that of a set built on the edited terrain directly.
#[test]
fn an_edit_through_the_set_reaches_every_grid_and_relights_each_as_from_scratch() {
    let c = config();
    let (before, after) = (walled(&c), edited(&c, walled(&c)));
    let mut set = GlowSet::new(c.width, c.height, c.depth);
    set.set_terrain(&c, &before);
    assert_eq!(set.update(emitters().into_iter(), 0.5, 4), 3, "fixture: three lit grids");
    assert_eq!(set.update(emitters().into_iter(), 0.5, 4), 0, "fixture: nothing moved");
    let lit_before: Vec<Vec<u8>> = set.grids.iter().map(|g| g.bytes.clone()).collect();

    set.edit_terrain(&flips());
    assert_eq!(set.update(emitters().into_iter(), 0.5, 4), 3, "each lit grid spreads again after the edit");

    let mut lone = Glow::new(c.width, c.height, c.depth);
    lone.set_terrain(&c, &after);
    let want = counts(&lone);
    let mut fresh = GlowSet::new(c.width, c.height, c.depth);
    fresh.set_terrain(&c, &after);
    assert_eq!(fresh.update(emitters().into_iter(), 0.5, 4), 3);
    for (k, (g, f)) in set.grids.iter().zip(&fresh.grids).enumerate() {
        assert!(counts(g) == want, "grid {k}: counts are not the edited terrain's");
        assert!(g.bytes == f.bytes, "grid {k}: light differs from a set built on the edited terrain");
    }
    assert!((0..set.grids.len()).any(|k| set.grids[k].bytes != lit_before[k]), "fixture: the door moved some light");
    let gains = vec![0.6f32; set.grids.len()];
    set.mix(&gains);
    fresh.mix(&gains);
    assert!(set.bytes == fresh.bytes, "the mixed volume is the from-scratch set's");
}

/// Requirement 5, copy on write: an edit to one grid's copy moves that grid's counts and no other
/// grid's, though all held the one copy; a later set-wide terrain gives every grid the new
/// terrain again.
#[test]
fn an_edit_to_one_grids_copy_is_seen_by_that_grid_only() {
    let c = config();
    let (before, after) = (walled(&c), edited(&c, walled(&c)));
    let mut set = GlowSet::new(c.width, c.height, c.depth);
    set.set_terrain(&c, &before);
    let old: Vec<_> = set.grids.iter().map(counts).collect();
    assert!(old.iter().all(|o| *o == old[0]), "fixture: one terrain for all grids");

    set.grids[2].edit_terrain(&flips());
    let mut lone = Glow::new(c.width, c.height, c.depth);
    lone.set_terrain(&c, &after);
    assert!(counts(&set.grids[2]) == counts(&lone), "the edited grid sees its edit");
    for (k, g) in set.grids.iter().enumerate().filter(|&(k, _)| k != 2) {
        assert!(counts(g) == old[k], "grid {k} saw another grid's edit");
    }

    set.set_terrain(&c, &after);
    for (k, g) in set.grids.iter().enumerate() {
        assert!(counts(g) == counts(&lone), "grid {k}: the set-wide terrain");
    }
}
