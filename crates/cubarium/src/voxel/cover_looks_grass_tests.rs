//! The grass candidates' rules against the plan's own words (§3.3), by hand-worked cases.
use super::super::{Cell, Colours, Env, FaceIn, Level, Neighbours, CoverLook};
use super::*;
use cubarium_voxel_flora::{Site, Species};
use std::collections::BTreeSet;

const COL: Colours = Colours { wood: 0x2E4FB5, crown: 0x42C5F8, heart: 0xBFEBFF, straw: 0xC2A15A };

fn face(x: u32, z: u32) -> FaceIn {
    FaceIn {
        site: Site { x, y: 20, z },
        species: Species::Springturf,
        cover: 1.0,
        fill: 1.0,
        size: 0.5,
        cured: false,
        moisture: 1.0,
        defence: 0.0,
        stripped: false,
        parcel: 0.0,
        colours: COL,
    }
}

fn cells(look: &dyn CoverLook, f: &FaceIn, level: Level, env: &Env<'_>) -> Vec<Cell> {
    let mut out = Vec::new();
    look.cells(f, &Neighbours::alone(), level, env, &mut out);
    out
}

fn many() -> impl Iterator<Item = FaceIn> {
    (0..40u32).flat_map(|x| (0..40u32).map(move |z| face(x, z)))
}

#[test]
fn ga_draws_twelve_blades_at_full_cover_and_fill_and_round_of_twelve_times_the_share() {
    for (cover, fill, want) in [(1.0, 1.0, 12), (0.5, 0.5, 3), (1.0, 0.25, 3), (0.0, 1.0, 0), (0.6, 1.0, 7)] {
        let f = FaceIn { cover, fill, ..face(3, 4) };
        let blades = ga_blades(&f);
        assert_eq!(blades.len(), want, "cover {cover} fill {fill}");
        let spots: BTreeSet<_> = blades.iter().map(|b| b.at).collect();
        assert_eq!(spots.len(), want, "blades stand at distinct spots");
        assert!(blades.iter().all(|b| (0..8).contains(&b.at.0) && (0..8).contains(&b.at.1)), "on the 8x8 grid");
        // Each blade: two eighths of wood at its base, one tip eighth of heart ice.
        let c = cells(&GA, &f, Level::Near, &Env::default());
        assert_eq!(c.iter().filter(|c| c.rgb == COL.wood).count(), 2 * want);
        assert_eq!(c.iter().filter(|c| c.rgb == COL.heart).count(), want);
        assert_eq!(c.iter().filter(|c| c.at[1] == 0).count(), want, "one base cell a blade");
    }
}

#[test]
fn ga_heights_follow_the_base_size_within_thirty_percent_and_halve_when_grazed() {
    for f in many() {
        for (size, lo, hi) in [(0.0f32, 4.0f32, 4.0f32), (1.0, 14.0, 14.0)] {
            let g = FaceIn { size, ..f };
            for b in ga_blades(&g) {
                let h = b.height as f32;
                assert!(h >= (lo * 0.7).round() && h <= (hi * 1.3).round(), "size {size}: height {h}");
            }
            let s = FaceIn { stripped: true, ..g };
            for (a, b) in ga_blades(&g).iter().zip(ga_blades(&s)) {
                assert_eq!(b.height, (a.height / 2).max(1), "grazed halves");
                assert_eq!(a.at, b.at, "the same blades");
            }
        }
    }
}

#[test]
fn ga_tops_lean_one_eighth_and_the_base_stays_on_its_spot() {
    for b in ga_blades(&face(9, 9)) {
        let f = face(9, 9);
        let mut out = Vec::new();
        super::blade_cells(&f, &b, 0.0, &mut out);
        assert_eq!(out.len(), b.height as usize);
        assert_eq!((out[0].at[0], out[0].at[2]), b.at, "the base cell on its spot");
        let top = out.last().unwrap();
        assert_eq!((top.at[0] - b.at.0, top.at[2] - b.at.1), b.lean);
        assert!(b.lean.0.abs() <= 1 && b.lean.1.abs() <= 1 && b.lean != (0, 0));
    }
}

#[test]
fn ga_cured_draws_straw_bodies_and_paler_straw_tips_and_no_crown() {
    let f = FaceIn { cured: true, size: 1.0, ..face(1, 2) };
    let c = cells(&GA, &f, Level::Near, &Env::default());
    assert!(!c.is_empty());
    assert!(c.iter().all(|c| c.rgb != COL.crown && c.rgb != COL.heart));
    assert!(c.iter().any(|c| c.rgb == COL.straw));
    assert_eq!(c.iter().filter(|c| c.rgb == step(COL.straw, PALE)).count(), ga_blades(&f).len());
}

#[test]
fn ga_mid_is_one_cell_where_cover_times_fill_passes_in_three_steps_of_the_crown() {
    let steps: BTreeSet<u32> = STEPS3.iter().map(|&t| step(COL.crown, t)).collect();
    let (mut drawn, mut total) = (0, 0);
    for f in many() {
        assert!(cells(&GA, &FaceIn { cover: 0.0, ..f }, Level::Mid, &Env::default()).is_empty());
        let full = cells(&GA, &f, Level::Mid, &Env::default());
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].at, [0, 0, 0]);
        assert!(steps.contains(&full[0].rgb));
        total += 1;
        drawn += cells(&GA, &FaceIn { fill: 0.5, ..f }, Level::Mid, &Env::default()).len();
    }
    let share = drawn as f64 / total as f64;
    assert!((0.42..0.58).contains(&share), "about half the faces at cover x fill 0.5: {share}");
}

#[test]
fn gb_is_one_or_two_world_cells_with_holes_by_cover_and_rare_heart_flecks() {
    assert!(!GB.has_near());
    let (mut tall, mut flecks, mut n) = (0, 0, 0);
    let steps: BTreeSet<u32> = STEPS4.iter().map(|&t| step(COL.crown, t)).collect();
    for f in many() {
        assert!(cells(&GB, &FaceIn { cover: 0.0, ..f }, Level::Mid, &Env::default()).is_empty());
        let one = cells(&GB, &FaceIn { size: 0.0, ..f }, Level::Mid, &Env::default());
        assert_eq!(one.len(), 1, "size 0: never two high");
        let c = cells(&GB, &FaceIn { size: 1.0, ..f }, Level::Mid, &Env::default());
        assert!(c.iter().all(|c| c.at[0] == 0 && c.at[2] == 0), "a whole world cell on its face");
        tall += usize::from(c.len() == 2);
        let top = c.last().unwrap().rgb;
        flecks += usize::from(top == COL.heart);
        assert!(top == COL.heart || steps.contains(&top));
        n += 1;
    }
    let (t, fl) = (tall as f64 / n as f64, flecks as f64 / n as f64);
    assert!((0.42..0.58).contains(&t), "size 1: about half two high: {t}");
    assert!((0.03..0.075).contains(&fl), "about one face in twenty flecked: {fl}");
}

#[test]
fn gc_patches_are_smooth_and_span_short_and_tall_across_a_few_metres() {
    let line: Vec<f32> = (0..256).map(|x| gc_patch(x as f32 + 0.5, 100.5)).collect();
    let step_max = line.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(step_max < 0.4, "neighbouring columns differ little (the noise's steepest slope is under 0.4 a voxel): {step_max}");
    let (lo, hi) = line.iter().fold((1.0f32, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
    assert!(lo < 0.2 && hi > 0.8, "short and tall patches along 32 m: {lo}..{hi}");
}

#[test]
fn gc_clumps_hold_three_to_five_blades_and_grow_taller_and_denser_in_tall_patches() {
    let mut by_patch: Vec<(f32, usize, i32)> = Vec::new();
    for x in 0..200u32 {
        let f = face(x, 100);
        let c = cells(&GC, &f, Level::Near, &Env::default());
        let top = c.iter().map(|c| c.at[1]).max().unwrap_or(-1);
        assert!(top < GC_HIGH as i32, "under the tallest clump");
        // Base cells (y 0): 3-5 blades on each clump's 2x2 base, at most 5 clumps.
        let base = c.iter().filter(|c| c.at[1] == 0).count();
        assert!(base <= 5 * 5);
        by_patch.push((gc_patch(x as f32 + 0.5, 100.5), c.len(), top));
        assert!(cells(&GC, &FaceIn { cover: 0.0, ..f }, Level::Near, &Env::default()).is_empty());
    }
    by_patch.sort_by(|a, b| a.0.total_cmp(&b.0));
    let q = by_patch.len() / 4;
    let mean = |s: &[(f32, usize, i32)]| s.iter().map(|v| v.1 as f64).sum::<f64>() / s.len() as f64;
    let top = |s: &[(f32, usize, i32)]| s.iter().map(|v| v.2 as f64).sum::<f64>() / s.len() as f64;
    assert!(mean(&by_patch[3 * q..]) > 2.0 * mean(&by_patch[..q]), "tall patches hold more grass");
    assert!(top(&by_patch[3 * q..]) > top(&by_patch[..q]) + 2.0, "and taller");
}

#[test]
fn gd_in_still_air_is_ga_and_wind_bends_tops_along_plus_x_not_bases() {
    for f in many().take(200) {
        let still = Env::default();
        assert_eq!(cells(&GD, &f, Level::Near, &still), cells(&GA, &f, Level::Near, &still));
        assert_eq!(cells(&GD, &f, Level::Mid, &still), cells(&GA, &f, Level::Mid, &still));
    }
    let f = FaceIn { size: 1.0, ..face(5, 5) };
    // A crest at the face: the wave at its middle near 1 (x chosen at a crest at t 0).
    let windy = Env { wind: 1.0, ..Env::default() };
    let a = cells(&GA, &f, Level::Near, &Env::default());
    let d = cells(&GD, &f, Level::Near, &windy);
    assert_eq!(a.len(), d.len(), "no cell added or lost");
    for (a, d) in a.iter().zip(&d) {
        assert_eq!((a.at[1], a.at[2], a.rgb), (d.at[1], d.at[2], d.rgb));
        assert!(d.at[0] >= a.at[0], "bent toward +x only");
        if a.at[1] == 0 {
            assert_eq!(a.at[0], d.at[0], "a base never moves");
        }
    }
    assert!(d.iter().zip(&a).map(|(d, a)| d.at[0] - a.at[0]).sum::<i32>() >= 0);
}

#[test]
fn gd_wave_travels_toward_plus_x_at_its_speed() {
    for x in [0.0f32, 5.0, 17.0] {
        let now = gd_wave(x, 3.0, 0.0);
        let later = gd_wave(x + GD_SPEED * 0.5, 3.0, 0.5);
        assert!((now - later).abs() < 1e-3, "the crest moved GD_SPEED voxels a second along +x");
    }
}

#[test]
fn ge_is_a_two_eighth_mat_without_heads_and_grows_stalks_with_heads_near_a_package() {
    let f = face(7, 7);
    let mat = cells(&GE, &f, Level::Near, &Env::default());
    assert_eq!(mat.len(), 64 * 2, "full cover: the whole face two eighths deep");
    assert!(mat.iter().all(|c| c.at[1] < GE_MAT));
    let half = cells(&GE, &FaceIn { cover: 0.5, ..f }, Level::Near, &Env::default());
    assert!((40..=88).contains(&half.len()), "about half the spots: {}", half.len());
    let ripe = FaceIn { parcel: 0.9, ..f };
    let c = cells(&GE, &ripe, Level::Near, &Env::default());
    let heads = c.iter().filter(|c| c.rgb == COL.heart).count();
    assert!(heads == 8 || heads == 16, "one or two 2x2x2 heads: {heads}");
    let top = c.iter().map(|c| c.at[1]).max().unwrap();
    assert!((GE_STALK_LOW - 1..GE_STALK_HIGH).contains(&top), "stalks 10-16 eighths: top {top}");
    let cured = cells(&GE, &FaceIn { cured: true, ..ripe }, Level::Near, &Env::default());
    assert_eq!(cured.iter().filter(|c| c.rgb == COL.heart).count(), 0, "straw heads when cured");
    // Mid: pale top only with heads.
    assert_eq!(cells(&GE, &ripe, Level::Mid, &Env::default())[0].rgb, COL.heart);
    assert_eq!(cells(&GE, &f, Level::Mid, &Env::default())[0].rgb, COL.crown);
}
