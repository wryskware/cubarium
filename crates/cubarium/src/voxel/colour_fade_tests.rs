//! GLOW-EASE round 2's mechanisms on hand-built switches, against whatever fade the test
//! gives (no default is asserted).

use super::*;

/// The packer's rate: a style fade moves once a pack.
const PACK_HZ: f64 = 20.0;
const FPS: f64 = 60.0;

const GREEN: Style = Style { wood: [0.1, 0.1, 0.3], crown: [0.1, 0.6, 0.8], heart: [0.7, 0.9, 1.0] };
const STRAW: Style = Style { wood: [0.1, 0.1, 0.3], crown: [0.7, 0.6, 0.2], heart: [0.9, 0.8, 0.5] };

fn lum(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The crown's distance from `a` to `b`, largest channel.
fn apart(a: Style, b: Style) -> f32 {
    (0..3).map(|k| (a.crown[k] - b.crown[k]).abs()).fold(0.0, f32::max)
}

/// A cell packed every pack from `t0` for `seconds` with target `to`, `held` what it drew
/// the pack before: what it draws each pack.
fn packs(f: &mut StyleFades, cell: u32, mut held: Style, to: Style, t0: f64, seconds: f64) -> Vec<Style> {
    (0..=(seconds * PACK_HZ).round() as usize)
        .map(|k| {
            let now = t0 + k as f64 / PACK_HZ;
            f.begin(now, usize::MAX);
            held = f.draw(cell, Some(held), to, now);
            held
        })
        .collect()
}

#[test]
fn a_style_swap_passes_through_blends_of_the_two_and_never_outruns_the_fade() {
    let fade = 3.0;
    let mut f = StyleFades::new(fade);
    let drawn = packs(&mut f, 5, GREEN, STRAW, 10.0, f64::from(fade) + 1.0);
    let whole = apart(GREEN, STRAW);
    let allowed = whole / (fade * PACK_HZ as f32) + 1e-5;
    let mut between = 0;
    for w in drawn.windows(2) {
        assert!(apart(w[0], w[1]) <= allowed, "one pack moved {} (the fade allows {allowed})", apart(w[0], w[1]));
    }
    for s in &drawn {
        let (a, b) = (apart(*s, GREEN), apart(*s, STRAW));
        if a > 1e-4 && b > 1e-4 {
            between += 1;
            // A blend lies on the line between the two: its distances add up to the whole.
            assert!((a + b - whole).abs() < 1e-4, "{s:?} is not a blend of the two");
        }
    }
    assert!(between as f64 >= 0.9 * f64::from(fade) * PACK_HZ, "only {between} packs in between");
    assert_eq!(drawn[0], GREEN, "the first pack still draws the old colours");
    assert_eq!(*drawn.last().unwrap(), STRAW, "it ends on the new ones");
    assert!(f.is_empty(), "a finished ramp is forgotten");
}

#[test]
fn a_style_reversal_mid_fade_runs_back_from_where_it_got_to() {
    let fade = 2.0;
    let mut f = StyleFades::new(fade);
    let there = packs(&mut f, 1, GREEN, STRAW, 0.0, 0.8);
    let mid = *there.last().unwrap();
    assert!(apart(mid, GREEN) > 0.0 && apart(mid, STRAW) > 0.0, "part way");
    // The stand wakes again: back toward green from the blend, no jump on the way.
    let back = packs(&mut f, 1, mid, GREEN, 0.8 + 1.0 / PACK_HZ, f64::from(fade) + 0.5);
    assert!(lum(GREEN.crown) < lum(STRAW.crown), "fixture");
    let allowed = apart(GREEN, STRAW) / (fade * PACK_HZ as f32) + 1e-5;
    assert!(apart(mid, back[0]) <= allowed, "the reversal starts where the swap had got to");
    for w in back.windows(2) {
        assert!(apart(w[0], w[1]) <= allowed);
        // Green's crown is darker than straw's: heading back only darkens.
        assert!(lum(w[1].crown) <= lum(w[0].crown) + 1e-6, "it heads back");
    }
    assert_eq!(*back.last().unwrap(), GREEN);
}

#[test]
fn a_continuously_moving_style_is_followed_without_a_step() {
    // A source that drifts a little every pack (the style path's wilt): each pack's drawn
    // move is at most the target's own move plus what the fade allows, and it ends there.
    let fade = 2.0;
    let mut f = StyleFades::new(fade);
    let mut held = GREEN;
    let n = (6.0 * PACK_HZ) as usize;
    for k in 0..=n {
        let now = k as f64 / PACK_HZ;
        let to = blend(GREEN, STRAW, k as f32 / n as f32);
        f.begin(now, usize::MAX);
        let d = f.draw(3, Some(held), to, now);
        assert!(apart(d, held) <= apart(GREEN, STRAW) / n as f32 + apart(GREEN, STRAW) / (fade * PACK_HZ as f32) + 1e-5);
        held = d;
    }
    let end = 6.0 + f64::from(fade) + 0.1;
    f.begin(end, usize::MAX);
    assert_eq!(f.draw(3, Some(held), STRAW, end), STRAW);
}

#[test]
fn no_colour_fade_draws_the_target_at_once() {
    let mut f = StyleFades::new(0.0);
    assert_eq!(
        f.draw(9, Some(GREEN), STRAW, 1.0),
        STRAW,
        "no fade: at once"
    );
}

#[test]
fn a_clock_jump_snaps_pending_and_new_swaps_for_the_whole_pack() {
    for jump in [JUMP_S + 1.0, -1.0] {
        let mut f = StyleFades::new(4.0);
        f.begin(0.0, 0);
        assert_eq!(f.draw(9, Some(GREEN), STRAW, 0.0), GREEN);
        assert!(f.waiting(9), "the swap waits for table room");
        f.begin(jump, 0);
        for cell in [9, 10] {
            assert_eq!(
                f.draw(cell, Some(GREEN), STRAW, jump),
                STRAW,
                "a jump draws every target even without room for blends"
            );
            assert!(!f.waiting(cell));
            assert!(!f.fading(cell));
        }
        let next = jump + 1.0 / PACK_HZ;
        f.begin(next, usize::MAX);
        assert_eq!(
            f.draw(9, Some(STRAW), GREEN, next),
            STRAW,
            "the next ordinary pack fades again"
        );
        assert!(f.fading(9));
    }
}

#[test]
fn an_ordinary_swap_matches_the_colour_fade_formula_at_start_middle_and_end() {
    let colour_fade_s = 4.0;
    let mut f = StyleFades::new(colour_fade_s);
    let drawn = packs(&mut f, 9, GREEN, STRAW, 0.0, f64::from(colour_fade_s));
    for (index, fraction) in [(0, 0.0), (drawn.len() / 2, 0.5), (drawn.len() - 1, 1.0)] {
        let actual = drawn[index];
        for (from, to, got) in [
            (GREEN.wood, STRAW.wood, actual.wood),
            (GREEN.crown, STRAW.crown, actual.crown),
            (GREEN.heart, STRAW.heart, actual.heart),
        ] {
            for channel in 0..3 {
                let expected = from[channel] + (to[channel] - from[channel]) * fraction;
                assert!(
                    (got[channel] - expected).abs() < 1e-6,
                    "at {fraction} of colour_fade_s: {got:?}"
                );
            }
        }
    }
    assert!(!f.fading(9));
}

#[test]
fn a_clock_jump_in_the_middle_of_a_colour_fade_lands_on_the_target() {
    let colour_fade_s = 4.0;
    for jump in [JUMP_S + 1.0, -1.0] {
        let mut f = StyleFades::new(colour_fade_s);
        let drawn = packs(&mut f, 9, GREEN, STRAW, 0.0, f64::from(colour_fade_s) / 2.0);
        let mid = *drawn.last().unwrap();
        assert!(apart(mid, GREEN) > 0.0 && apart(mid, STRAW) > 0.0);
        let now = f64::from(colour_fade_s) / 2.0 + jump;
        f.begin(now, usize::MAX);
        assert_eq!(f.draw(9, Some(mid), STRAW, now), STRAW);
        assert!(!f.fading(9));
    }
}

const FULL: Tile = (0x0f, 2);
const BARE: Tile = (0x0f, 0);
const FRUIT: Tile = (0x0f, 2 | 3 << 4);

/// The old tile's share of `cell` each frame from `t0` for `seconds`.
fn shares(v: &VineFades, cell: u32, t0: f64, seconds: f64) -> Vec<(Option<Tile>, f32)> {
    (0..=(seconds * FPS).round() as usize)
        .map(|k| match v.old(cell, t0 + k as f64 / FPS) {
            Some((t, s)) => (Some(t), s),
            None => (None, 0.0),
        })
        .collect()
}

#[test]
fn a_vine_tile_swap_cross_fades_the_old_tile_out_over_frames() {
    let fade = 2.5;
    let mut v = VineFades::new(fade);
    v.switch(40, FULL, BARE, 3.0);
    let s = shares(&v, 40, 3.0, f64::from(fade) + 0.5);
    let allowed = 1.0 / (fade * FPS as f32) + 1e-5;
    assert_eq!(s[0], (Some(FULL), 1.0), "at the switch the old tile shows whole");
    for w in s.windows(2) {
        assert!(w[0].1 - w[1].1 >= -1e-6 && w[0].1 - w[1].1 <= allowed, "the old tile's share falls smoothly");
    }
    let between = s.iter().filter(|(_, x)| *x > 0.01 && *x < 0.99).count();
    assert!(between as f64 >= 0.9 * f64::from(fade) * FPS);
    assert_eq!(s.last().unwrap().1, 0.0, "and is gone at the end");
    v.retire(3.0 + f64::from(fade), |_| panic!("nothing waits"));
    assert!(v.is_empty());
}

#[test]
fn a_vine_reversal_mid_fade_runs_back() {
    let fade = 2.0;
    let mut v = VineFades::new(fade);
    v.switch(7, FULL, BARE, 0.0);
    let t = 0.5;
    let (_, s) = v.old(7, t).unwrap();
    // Back to full at t: the bare tile is now the old one, showing what full did not.
    v.switch(7, BARE, FULL, t);
    let (old, s2) = v.old(7, t).unwrap();
    assert_eq!(old, BARE);
    assert!((s2 - (1.0 - s)).abs() < 1e-5, "full still shows {s}, so bare shows {}", 1.0 - s);
    let back = shares(&v, 7, t, f64::from(fade));
    for w in back.windows(2) {
        assert!(w[0].1 >= w[1].1 - 1e-6 && w[0].1 - w[1].1 <= 1.0 / (fade * FPS as f32) + 1e-5);
    }
    // No fade: nothing is held.
    let mut v = VineFades::new(0.0);
    v.switch(9, FULL, BARE, 0.0);
    assert!(v.old(9, 0.0).is_none());
}

/// What `cell` shows each frame: each tile's share of it, given the tile its texel
/// carries (its own, `own`, unless one waits in its place) and its old one.
fn showing(v: &VineFades, cell: u32, own: Tile, now: f64) -> Vec<(Tile, f32)> {
    let texel = v.drawn(cell).unwrap_or(own);
    match v.old(cell, now) {
        Some((old, _)) if old == texel => vec![(texel, 1.0)],
        Some((old, s)) => vec![(old, s), (texel, 1.0 - s)],
        None => vec![(texel, 1.0)],
    }
}

fn share(shows: &[(Tile, f32)], t: Tile) -> f32 {
    shows.iter().filter(|(x, _)| *x == t).map(|(_, s)| s).sum()
}

#[test]
fn a_third_tile_mid_fade_waits_and_then_fades_in_without_a_jump() {
    // Round 3: full -> bare, and fruit arrives a fifth of the way through. Every frame, no
    // tile's share moves by more than the fade allows; the cell ends on fruit alone.
    let fade = 2.0;
    let mut v = VineFades::new(fade);
    let mut own = BARE;
    v.switch(8, FULL, BARE, 0.0);
    let allowed = 1.0 / (fade * FPS as f32) + 1e-4;
    let mut last = showing(&v, 8, own, 0.0);
    let mut restarted = 0;
    for k in 1..=(3.0 * f64::from(fade) * FPS) as usize {
        let now = k as f64 / FPS;
        if k == (0.2 * f64::from(fade) * FPS) as usize {
            v.switch(8, own, FRUIT, now);
            own = FRUIT;
            assert_eq!(v.drawn(8), Some(BARE), "the texel keeps the running ramp's tile");
        }
        // The packer retires once a pack.
        if k % 3 == 0 {
            v.retire(now, |c| {
                assert_eq!(c, 8);
                restarted += 1;
            });
        }
        let now_shows = showing(&v, 8, own, now);
        for t in [FULL, BARE, FRUIT] {
            let d = (share(&now_shows, t) - share(&last, t)).abs();
            assert!(d <= allowed + 1.0 / (fade * PACK_HZ as f32), "frame {k}: {t:?} moved {d}");
        }
        last = now_shows;
    }
    assert_eq!(restarted, 1, "the waiting tile started once");
    assert_eq!(share(&last, FRUIT), 1.0, "it ends on the third tile");
    assert!(v.is_empty() || v.old(8, 3.0 * f64::from(fade)).is_none());
}

#[test]
fn a_tiny_colour_change_shows_at_once_and_a_visible_one_fades() {
    // Round 3: a step below one visible sRGB step is drawn at once (a drifting source no
    // longer keeps a ramp running); a larger one fades as before.
    let mut f = StyleFades::new(2.0);
    f.begin(0.0, usize::MAX);
    let mut tiny = GREEN;
    tiny.crown[1] += 0.0005;
    assert!(close(GREEN, tiny));
    assert_eq!(f.draw(1, Some(GREEN), tiny, 0.0), tiny);
    assert!(!f.fading(1));
    assert!(!close(GREEN, STRAW));
    assert_eq!(f.draw(2, Some(GREEN), STRAW, 0.0), GREEN);
    assert!(f.fading(2));
}

#[test]
fn swaps_wait_for_room_in_the_style_table_and_never_step() {
    // Round 3: with room for one group's blends, a second group (other colours) waits,
    // its cells showing their old colours, and starts once the first has ended; nothing
    // ever moves more in a pack than the fade allows. Cells of the first group share it.
    let fade = 1.0;
    let mut f = StyleFades::new(fade);
    let other = Style { crown: [0.2, 0.2, 0.9], ..STRAW };
    let (mut a, mut b, mut c) = (GREEN, GREEN, other);
    let step = apart(GREEN, STRAW).max(apart(other, GREEN)) / (fade * PACK_HZ as f32) + 1e-5;
    let mut b_waited = false;
    for k in 0..=(4.0 * f64::from(fade) * PACK_HZ) as usize {
        let now = k as f64 / PACK_HZ;
        // Two slots free: one running group's blend and its next.
        f.begin(now, 2);
        let na = f.draw(1, Some(a), STRAW, now);
        let nb = f.draw(2, Some(b), STRAW, now);
        let nc = f.draw(3, Some(c), GREEN, now);
        assert!(apart(na, a) <= step && apart(nb, b) <= step && apart(nc, c) <= step, "pack {k}");
        assert_eq!(na, nb, "one group, one blend");
        b_waited |= f.waiting(3) && nc == other;
        (a, b, c) = (na, nb, nc);
    }
    assert!(b_waited, "the second group waited for room");
    assert_eq!((a, c), (STRAW, GREEN), "both got there");
    // With no room and nothing running, a swap shows at once after the wait.
    let mut f = StyleFades::new(fade);
    let mut shown = GREEN;
    for k in 0..=((WAIT_FADES + 1.0) * f64::from(fade) * PACK_HZ) as usize {
        let now = k as f64 / PACK_HZ;
        f.begin(now, 0);
        shown = f.draw(4, Some(shown), STRAW, now);
    }
    assert_eq!(shown, STRAW);
    assert!(!f.waiting(4));
}
