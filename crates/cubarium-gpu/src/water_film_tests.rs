//! WATER-FADE, checked independently of the implementation's own tests: the free-water
//! byte as √(free) (its definition and hand-worked bytes), the film ramps' shape and how
//! smoothly they cross the byte's steps, and the actual shaders on a headless device
//! (dry ground and falling water untouched, a film's surface gone below its ramp, its wet
//! darkening graded by the decoded depth, and the zero knobs drawing the old picture).
use super::*;
use crate::target::Headless;

/// The free byte of a wet cell holding `free`.
fn byte(free: f32) -> u8 {
    VoxelTexel::pack(0, PART_NONE, free, false, 0.0, 0).0[1]
}

/// **The byte is √free, quantised to the nearest 1/255, floored at 1 for any water.**
/// Hand-worked bytes: free 1/4 → √ = 1/2 → 127.5 + 0.5 → 128 (a linear byte would be 64);
/// free 1/100 → √ = 1/10 → 26; the first step, byte 1, decodes to 1/255² = 1.54e-5.
#[test]
fn the_free_byte_holds_the_square_root_of_free() {
    assert_eq!(byte(0.25), 128);
    assert_eq!(byte(0.01), 26);
    assert_eq!(byte(1.0), 255);
    assert_eq!(byte(7.0), 255, "overfull clamps to full");
    let first = VoxelTexel([0, 1, 0, 0]).free();
    assert!((first - 1.0 / 65025.0).abs() < 1e-9, "byte 1 decodes to 1/255²: {first}");
    assert_eq!(VoxelTexel([0, 255, 0, 0]).free(), 1.0, "full decodes to exactly 1");

    // Dry is 0 and only dry is 0: any water at all, however little, is at least 1.
    let dry = VoxelTexel::pack(0, PART_NONE, 0.3, true, 0.0, 0);
    assert_eq!((dry.0[1], dry.free(), dry.dry()), (0, 0.0, true));
    for free in [1e-12f32, 1e-7, 1e-5, 2e-5] {
        assert!(byte(free) >= 1, "{free} packs to {}", byte(free));
        assert!(VoxelTexel::pack(0, PART_NONE, free, false, 0.0, 0).free() > 0.0);
    }
    // A non-finite fraction on a wet cell still packs to a finite, wet byte.
    let nan = VoxelTexel::pack(0, PART_NONE, f32::NAN, false, 0.0, 0);
    assert!(nan.free().is_finite() && !nan.dry());
}

/// **Every byte survives decode → re-pack**, so the shader's fraction and the packer's
/// agree on every level, and decoding is strictly increasing (no two bytes alias).
#[test]
fn every_free_byte_round_trips_through_its_fraction() {
    let mut last = 0.0f32;
    for q in 1..=255u8 {
        let f = VoxelTexel([0, q, 0, 0]).free();
        let r = f32::from(q) / 255.0;
        assert!((f - r * r).abs() <= 1e-7, "byte {q} decodes to (q/255)² ({f})");
        assert!(f > last, "byte {q} decodes above byte {}", q - 1);
        assert_eq!(byte(f), q, "byte {q} re-packs to itself from {f}");
        last = f;
    }
}

/// **The decode error is the √ quantisation's**: √free is off by at most half a step,
/// 1/510, so free is off by at most (2√f + 1/510)/510; under 1/510 in √ the floor lifts
/// the byte to 1, an error of at most 1/255². A linear byte fails this badly at small
/// fractions (1e-4 would decode to 1/255, forty times the bound). Also monotone over a
/// log grid reaching well under the old 1/255 step.
#[test]
fn the_decode_error_is_bounded_by_square_root_quantisation() {
    let mut last = 0.0f32;
    for i in 0..=600 {
        let f = 10f32.powf(-7.0 + 7.0 * i as f32 / 600.0).min(1.0);
        let got = VoxelTexel::pack(0, PART_NONE, f, false, 0.0, 0).free();
        let r = f.sqrt();
        let bound = if r < 1.0 / 510.0 {
            1.0 / 65025.0
        } else {
            (2.0 * r + 1.0 / 510.0) / 510.0
        };
        // f32 slack: a few ulps of 1 on the squared value.
        assert!((got - f).abs() <= bound + 4e-7, "{f}: decoded {got}, bound {bound}");
        assert!(got >= last, "monotone at {f}: {got} < {last}");
        last = got;
    }
}

/// **The ramps are smoothsteps between their ends**, as the shader's `smoothstep` is:
/// half way at the middle, 5/32 a quarter of the way in (a linear ramp would give 1/4),
/// and 1 − darken once fully wet. Ends given the wrong way round make a step at the start.
#[test]
fn a_film_ramp_is_a_smoothstep_between_its_ends() {
    let film = WaterFilm { wet_from: 0.1, wet_full: 0.3, skin_from: 0.2, full: 0.6, darken: 0.5 };
    assert_eq!(film.surface(0.19), 0.0);
    assert!((film.surface(0.4) - 0.5).abs() < 1e-6);
    assert!((film.surface(0.3) - 5.0 / 32.0).abs() < 1e-6, "{}", film.surface(0.3));
    assert_eq!(film.surface(0.6), 1.0);
    assert_eq!(film.surface(5.0), 1.0);
    assert_eq!(film.wet_factor(0.05), 1.0, "no darkening below wet_from");
    assert!((film.wet_factor(0.2) - 0.75).abs() < 1e-6, "half wet: 1 − 0.5·0.5");
    assert!((film.wet_factor(0.3) - 0.5).abs() < 1e-6);
    assert!((film.wet_factor(2.0) - 0.5).abs() < 1e-6);

    // Ends swapped: the ramp is a step at its start, not a reversed fade.
    let swapped = WaterFilm { skin_from: 0.6, full: 0.2, ..film };
    assert_eq!((swapped.surface(0.59), swapped.surface(0.6), swapped.surface(0.9)), (0.0, 1.0, 1.0));
    // Darkening never goes past black or brightens.
    let over = WaterFilm { darken: 3.0, ..film };
    assert_eq!(over.wet_factor(1.0), 0.0);
    let under = WaterFilm { darken: -1.0, ..film };
    assert_eq!(under.wet_factor(1.0), 1.0);
}

/// **A sub-millimetre wet ramp fades in over many byte levels.** 0.1 → 0.6 mm at 0.1 m
/// voxels is 0.001 → 0.006 of a cell: √ of those are bytes 8.1 → 19.8, so eleven levels
/// cross the ramp and no single byte step moves it by more than a quarter (hand bound:
/// at the steepest point, f ≈ 0.0035, one step is 31/255² = 4.8e-4 of a cell, 0.095 of
/// the ramp, 0.14 of smoothstep). With a linear byte the whole ramp sits inside the first
/// step (1/255 = 0.0039) and switches on at once.
#[test]
fn a_sub_millimetre_wet_ramp_crosses_many_byte_levels() {
    let film = WaterFilm { wet_from: 0.001, wet_full: 0.006, skin_from: 0.02, full: 0.3, darken: 0.4 };
    let ramp = |q: u8| (1.0 - film.wet_factor(VoxelTexel([0, q, 0, 0]).free())) / film.darken;
    let ramp_s = |q: u8| film.surface(VoxelTexel([0, q, 0, 0]).free());
    let mut inside = 0;
    for q in 1..=255u8 {
        let (a, b) = (ramp(q - 1), ramp(q));
        assert!(b - a <= 0.25, "wet ramp jumps {a} -> {b} at byte {q}");
        assert!(b >= a);
        let (sa, sb) = (ramp_s(q - 1), ramp_s(q));
        assert!(sb - sa <= 0.25 && sb >= sa, "surface ramp jumps {sa} -> {sb} at byte {q}");
        if b > 0.0 && b < 1.0 {
            inside += 1;
        }
    }
    assert!(inside >= 8, "only {inside} byte levels inside the wet ramp");
}

// --- the shaders, headless --------------------------------------------------------------

const FILM_FREE: f32 = 0.002;
/// Water cells: a film on the floor at x 2..8, nothing at x 12..18, a falling cell (air
/// under it) at x 22..28.
const FILM_X: (u32, u32) = (2, 8);
const DRY_X: (u32, u32) = (12, 18);
const FALL_X: (u32, u32) = (22, 28);

fn gpu_params(lit: bool) -> VoxelParams {
    VoxelParams {
        width: 32,
        height: 8,
        depth: 4,
        base: 64,
        raster_w: 128,
        raster_h: 64,
        lit,
        haze: 0.0,
        rock: [0.3, 0.25, 0.2],
        effects: crate::sunvis::Effects {
            shadows: false,
            reflections: false,
            glow: false,
            ao: false,
            ..Default::default()
        },
        ..super::tests::params()
    }
}

fn stage(r: &mut VoxelRenderer, film_cells: bool) {
    let p = r.params();
    let mut cells = vec![VoxelTexel::default(); p.voxel_count()];
    let at = |x, y, z| VoxelStaging::index(p.width, p.height, x, y, z);
    for z in 0..p.depth {
        for x in 0..p.width {
            cells[at(x, 0, z)] = VoxelTexel::pack(2, PART_NONE, 0.0, true, 0.0, 0);
        }
        if film_cells {
            for x in FILM_X.0..FILM_X.1 {
                cells[at(x, 1, z)] = VoxelTexel::pack(0, PART_NONE, FILM_FREE, false, 0.0, 0);
            }
        }
        for x in FALL_X.0..FALL_X.1 {
            cells[at(x, 3, z)] = VoxelTexel::pack(0, PART_NONE, 0.5, false, 0.0, 0);
        }
    }
    assert!(r.stage([1; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.fill(255);
        st.canopy.fill(0);
        st.glow.fill(0);
    }));
}

fn draw(gpu: &Gpu, r: &mut VoxelRenderer, target: &mut Headless, film: WaterFilm) -> Vec<u8> {
    let p = VoxelParams { film, ..r.params() };
    r.set_params(p).unwrap();
    let mut look = crate::weather::noon(&r.params());
    look.sun = [0.0; 3];
    look.sun_strength = 0.0;
    r.force_look_for_test(look);
    target.draw(gpu, r, ()).unwrap();
    r.read_raster(gpu).unwrap()
}

/// The RGB of every pixel in the screen columns of cells `xs` (one cell in from each side,
/// so a neighbour's edge never counts).
fn strip(img: &[u8], p: &VoxelParams, xs: (u32, u32)) -> Vec<u8> {
    let (c0, c1) = ((xs.0 + 1) * p.s, (xs.1 - 1) * p.s);
    let mut out = Vec::new();
    for row in 0..p.raster_h {
        for col in c0..c1 {
            let i = ((row * p.raster_w + col) * 4) as usize;
            out.extend_from_slice(&img[i..i + 3]);
        }
    }
    out
}

fn sum(v: &[u8]) -> u64 {
    v.iter().map(|&b| u64::from(b)).sum()
}

fn film_on_the_device(lit: bool, expect_bare: bool) {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let p = gpu_params(lit);
    let mut r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).unwrap();
    let mut target = Headless::new(&gpu, &r).unwrap();
    let tier = if lit { "lit" } else { "flat" };

    // The film (byte 11, decoded 0.00186 of a cell) sits half way up a 0 → 0.004 wet ramp
    // and far under a 0.5 → 0.6 surface ramp.
    let ramps = WaterFilm { wet_from: 0.0, wet_full: 0.004, skin_from: 0.5, full: 0.6, darken: 0.0 };
    let half_wet = WaterFilm { darken: 0.6, ..ramps };
    let fully_wet = WaterFilm { wet_full: 0.0, darken: 0.6, ..ramps };
    let quiet = WaterFilm { wet_from: 0.1, wet_full: 0.2, skin_from: 0.0, full: 0.0, darken: 0.0 };

    stage(&mut r, false);
    let bare = draw(&gpu, &mut r, &mut target, ramps);
    stage(&mut r, true);
    let off = draw(&gpu, &mut r, &mut target, WaterFilm::OFF);
    let quiet_img = draw(&gpu, &mut r, &mut target, quiet);
    let no_dark = draw(&gpu, &mut r, &mut target, ramps);
    let half = draw(&gpu, &mut r, &mut target, half_wet);
    let full = draw(&gpu, &mut r, &mut target, fully_wet);
    target.destroy(&gpu);
    r.destroy(&gpu);

    // Zero darkening and a zero surface ramp are the old picture, whatever the wet ramp.
    assert!(off == quiet_img, "{tier}: darken = skin_from = full = 0 is not the OFF picture");

    // Dry ground and falling water are untouched by any film setting.
    for (name, xs) in [("dry ground", DRY_X), ("falling water", FALL_X)] {
        let o = strip(&off, &p, xs);
        for (knobs, img) in [("half wet", &half), ("fully wet", &full), ("no dark", &no_dark)] {
            assert!(o == strip(img, &p, xs), "{tier}: {name} changed under {knobs}");
        }
    }

    // Below its surface ramp a film draws no surface: the OFF picture shows water there,
    // the faded one shows the bare floor exactly.
    let film_off = strip(&off, &p, FILM_X);
    let film_none = strip(&no_dark, &p, FILM_X);
    assert!(film_off != film_none, "{tier}: the film's surface did not fade");
    let film_bare = strip(&bare, &p, FILM_X);
    let differ = film_none.iter().zip(&film_bare).filter(|(a, b)| a != b).count();
    let worst = film_none.iter().zip(&film_bare).map(|(&a, &b)| a.abs_diff(b)).max().unwrap_or(0);
    if expect_bare {
        assert!(differ == 0, "{tier}: a surfaceless film is not bare ground ({differ} channels, worst {worst})");
    }

    // The wet darkening is graded by the decoded depth: half way up the ramp darkens less
    // than fully wet, and both darken, never brighten.
    let film_half = strip(&half, &p, FILM_X);
    let film_full = strip(&full, &p, FILM_X);
    for ((&n, &h), &f) in film_none.iter().zip(&film_half).zip(&film_full) {
        assert!(f <= h && h <= n, "{tier}: wet darkening brightened a pixel ({n} {h} {f})");
    }
    let (n, h, f) = (sum(&film_none), sum(&film_half), sum(&film_full));
    assert!(n > h && h > f, "{tier}: film brightness not graded by depth: {n} > {h} > {f}");
}

#[test]
fn the_flat_tier_draws_a_film_by_its_depth_and_leaves_the_rest() {
    film_on_the_device(false, true);
}

/// The lit tier, all but the bare-ground check (see the DEFECT below).
#[test]
fn the_lit_tier_draws_a_film_by_its_depth_and_leaves_the_rest() {
    film_on_the_device(true, false);
}

/// **DEFECT (WATER-FADE, lit tier).** A film far below its surface ramp should draw as
/// bare (wet) ground, as the flat tier does; the lit tier still tints it with the water
/// body's absorption and in-scatter (`waterAtLit`'s Beer–Lambert slab is not weighted by
/// `filmSurface`). The slab runs over the drawn fill, at least one row (1/S of a cell),
/// so a 0.002-cell film absorbs like a 1/S-cell one: here 128 of 1024 strip pixels differ
/// from bare ground, by up to 33 levels. With `water_absorb = 0` the film is bare ground
/// exactly, which places the cause in the body term.
#[test]
#[ignore = "DEFECT: the lit tier's water body still tints a surfaceless film"]
fn defect_the_lit_tier_draws_a_surfaceless_film_as_bare_ground() {
    film_on_the_device(true, true);
}
