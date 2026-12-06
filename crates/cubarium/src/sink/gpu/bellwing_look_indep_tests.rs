//! BELLWING-LOOK-TESTS (independent pass): the new bellwing model and the colour of the nectar
//! it drinks, checked against the requirement, never against the code's own output.
//!
//! Where the expectations come from:
//! - **The owner's picks** (`/build/scratch/BIRD/models/bellwing/notes.md`, which the brief says
//!   bind): the `blush-lip` table (cobalt-cyan at 0 to mix-cobalt-magenta-lip at 1) for
//!   bloomcrown (magenta) pigment, and "amber through pale gold (row 3)" for lanternberry
//!   (amber) pigment, at 0, 0.25, 0.5, 0.75 and 1; the vane film follows the magenta blend for
//!   both ("The vane film follows the magenta blend for both pigments"). The cobalt-cyan table
//!   gives the parts that never change: bell crown, upper and lower middle, fold lines, siphon.
//! - **"Never through green"**: the owner's own builder's flag
//!   (`amber_pale_bellwing.py` `flags`: OKLCH hue 100 to 170 degrees at chroma 0.03 or more).
//! - **The row contract** (`cubarium_gpu::fine_tint`): row `i * (S + 1) + j` holds amounts
//!   `i / S` magenta and `j / S` amber; a body's palette starts at `row * stride`.
//! - **The sim's pigment slots**: `Pigment::ALL`'s order (`magenta`, `amber`).
//!
//! Every test that reads the bellwing's rig is ignored by default, as the implementer's are: the
//! rig lives in `art/gen/runs/` (not in git). Run them with `--run-ignored all` in a tree that has
//! it (`CUBARIUM_RIG_ROOT` overrides the root). Nothing here pins a tuned default: the gain,
//! half-life and every config number are left alone; the colours checked are the owner's picks.
use super::{FineAnimal, FineRigged, fine_animals, fine_tints};
use crate::voxel::FineRig;
use cubarium_gpu::fine::Colour;
use cubarium_gpu::fine_pose::{PoseDriver, PoseLook, Seen};
use cubarium_gpu::fine_tint::{self, TintDoc};
use cubarium_voxel_fauna::Founder;
use std::collections::HashSet;
use std::path::PathBuf;

fn root() -> PathBuf {
    std::env::var_os("CUBARIUM_RIG_ROOT").map_or_else(|| crate::manifest_dir().join("../.."), PathBuf::from)
}

/// The app's own bellwing entry, its folder under the root.
fn entry() -> FineRig {
    let e = FineRig::bellwing();
    FineRig { dir: root().join(&e.dir), ..e }
}

fn doc() -> TintDoc {
    fine_tint::read(&entry().dir).expect("tints.json reads").expect("the bellwing's rig has tints.json")
}

fn rgb(hex: u32) -> [u8; 3] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

fn lin(hex: u32) -> [f32; 3] {
    cubarium_gpu::palette::srgb_linear(hex)
}

/// sRGB to OKLab (Björn Ottosson's matrices, as the owner's builders use).
fn oklab(c: [u8; 3]) -> [f64; 3] {
    let l = c.map(|v| {
        let x = f64::from(v) / 255.0;
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    });
    let lms = [
        0.4122214708 * l[0] + 0.5363325363 * l[1] + 0.0514459929 * l[2],
        0.2119034982 * l[0] + 0.6806995451 * l[1] + 0.1073969566 * l[2],
        0.0883024619 * l[0] + 0.2817188376 * l[1] + 0.6299787005 * l[2],
    ]
    .map(f64::cbrt);
    [
        0.2104542553 * lms[0] + 0.7936177850 * lms[1] - 0.0040720468 * lms[2],
        1.9779984951 * lms[0] - 2.4285922050 * lms[1] + 0.4505937099 * lms[2],
        0.0259040371 * lms[0] + 0.7827717662 * lms[1] - 0.8086757660 * lms[2],
    ]
}

/// The owner's "green" flag (`amber_pale_bellwing.py` `flags`).
fn green(c: [u8; 3]) -> bool {
    let [_, a, b] = oklab(c);
    let chroma = a.hypot(b);
    let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
    (100.0..=170.0).contains(&hue) && chroma >= 0.03
}

fn dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (oklab(a), oklab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The rows a listed no-pigment colour takes (its key within a palette bin's move of 4 on a
/// channel, which the rig builder makes to keep each colour in its own bin).
fn rows_of<'a>(d: &'a TintDoc, hex: u32) -> &'a [[u8; 3]] {
    let want = rgb(hex);
    let near = |k: &[u8; 3]| (0..3).all(|c| (i32::from(k[c]) - i32::from(want[c])).abs() <= 4);
    let hits: Vec<_> = d.colours.iter().filter(|(k, _)| near(k)).collect();
    assert_eq!(hits.len(), 1, "fixture: #{hex:06X} is one tinted colour of the rig ({} found)", hits.len());
    &hits[0].1
}

/// Row of amounts `(m / s, a / s)` (the row contract).
fn row(d: &TintDoc, m: u32, a: u32) -> usize {
    (m * (d.steps + 1) + a) as usize
}

fn close(got: [u8; 3], want: u32, what: &str) {
    let w = rgb(want);
    assert!((0..3).all(|c| (i32::from(got[c]) - i32::from(w[c])).abs() <= 2), "{what}: drew {got:02X?}, the pick is #{want:06X}");
}

/// The owner's picks: part, its colour at magenta 0, 1/4, 1/2, 3/4, 1 (blush-lip), and at amber
/// 0 .. 1 (amber through pale gold, row 3). From notes.md, by hand.
const PICKS: &[(&str, [u32; 5], [u32; 5])] = &[
    ("bell near the mouth", [0x1368E9, 0x245FF2, 0x375BEF, 0x4456EB, 0x4F52E7], [0x1368E9; 5]),
    ("flare (blush)", [0x0099E0, 0x0D7CF4, 0x5364F8, 0x7A4FF4, 0x9A2CEA], [0x0099E0, 0xA1C9E6, 0xE8CD9D, 0xECA84D, 0xE58200]),
    ("pale spots", [0x45D8FC, 0x52ABFB, 0x888DFC, 0xCA81FE, 0xFFABE3], [0x45D8FC, 0xC1E5F0, 0xF1E7D1, 0xF4DFB1, 0xF8D690]),
    ("lip", [0x40F6FF, 0x00B5FA, 0x6C8AFF, 0xB463FF, 0xFF19CE], [0x40F6FF, 0xBBF2F4, 0xF1E2C3, 0xF6CC89, 0xFFB341]),
    ("underside by the rim", [0x00E8FB, 0x00ACF6, 0x6884FF, 0xAF5CFF, 0xF500D0], [0x00E8FB, 0xA0E7EF, 0xEBD4A8, 0xF4BE69, 0xFFA400]),
    ("underside, deep", [0x00C2E2, 0x0096EA, 0x616DFF, 0xA532FF, 0xCC00B7], [0x00C2E2, 0x98DAEA, 0xE9D0A2, 0xF2B150, 0xF19100]),
    ("underside ribs", [0x0079B3, 0x0056F1, 0x6000FC, 0x7D00C1, 0x880089], [0x0079B3, 0x8FBFE2, 0xE6CA99, 0xE69F49, 0xDC7100]),
    ("wing roots", [0x8A4ADA, 0x9441D9, 0x9C3CD4, 0xA736D0, 0xB431CF], [0x8A4ADA, 0xBEB2D7, 0xE8CD9E, 0xEDA74D, 0xE88000]),
    ("leading edge, root half", [0x00D5F2, 0x20A3FF, 0x807DFF, 0xCF4BFF, 0xFF61B7], [0x00D5F2, 0xA0DFED, 0xEBD5A9, 0xF5C171, 0xFFA832]),
    ("leading edge, tip half", [0x79F8FF, 0x4EBCFF, 0x8B94FF, 0xDD75FF, 0xFFA5C6], [0x79F8FF, 0xC7F4F6, 0xF3EBD7, 0xF5E3BA, 0xF8DA9C]),
];

/// The vane film cycle's five stops at magenta 0 .. 1 (blush-lip); amber follows the same.
const FILM: [[u32; 5]; 5] = [
    [0xFF8FD1, 0xD6ADFD, 0xB5C7FB, 0x9DDAFA, 0x53F2F2],
    [0xC691FF, 0x9DB0FC, 0x7AC5F9, 0x4AD9EC, 0x5AE6C6],
    [0xF798FD, 0xCCB8FD, 0xB4C7FE, 0x9ED4FF, 0x6EE4FF],
    [0xE6DAFF, 0xDBE2FD, 0xD4E7FB, 0xCDECF9, 0xB9F5F8],
    [0xB3C0FF, 0xA8C4FF, 0x9CC7FF, 0x8ECBFF, 0x7BCFFF],
];

/// The cobalt-cyan parts no pigment changes: bell crown, upper middle, lower middle, fold
/// lines, siphon stalk and corkscrew.
const NEVER: [u32; 6] = [0x2C2693, 0x2F34B7, 0x2A4BD1, 0x23086B, 0xFF9044, 0xFFA752];

// --- the rows against the owner's picks ------------------------------------------------------

/// **Each pigment's rows are the owner's picked scales.** At every quarter of bloomcrown
/// (magenta) pigment each part is its blush-lip colour, at every quarter of lanternberry (amber)
/// pigment its "through pale gold" colour, and the vane film the blush-lip film at the same
/// amount for either pigment; the file's pigments are the sim's slots in order. Within 2 of 255
/// a channel (the picks are printed hex of OKLCH colours clipped to sRGB). Rejects: the two
/// pigments' axes swapped (row `a * (S + 1) + m`), amber taking the short (green) way, the
/// lip moving under amber but the bell near the mouth too, rows offset by one step, the file's
/// pigments in the other order from the sim's (a bloomcrown-fed body drawn amber).
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn each_pigments_rows_are_the_owners_picked_scale_at_every_quarter() {
    let d = doc();
    let sim: Vec<&str> = cubarium_voxel_flora::Pigment::ALL.iter().map(|p| p.name()).collect();
    assert_eq!(d.pigments.iter().map(String::as_str).collect::<Vec<_>>(), sim, "the file's pigments are the sim's slots, in order");
    assert_eq!(d.steps % 4, 0, "fixture: quarters are rows ({} steps)", d.steps);
    let q = d.steps / 4;
    for (part, mag, amb) in PICKS {
        let rows = rows_of(&d, mag[0]);
        for k in 0..5u32 {
            close(rows[row(&d, k * q, 0)], mag[k as usize], &format!("{part}, magenta {k}/4"));
            close(rows[row(&d, 0, k * q)], amb[k as usize], &format!("{part}, amber {k}/4"));
        }
    }
    for stops in FILM {
        let rows = rows_of(&d, stops[0]);
        for k in 0..5u32 {
            close(rows[row(&d, k * q, 0)], stops[k as usize], &format!("film #{:06X}, magenta {k}/4", stops[0]));
            close(rows[row(&d, 0, k * q)], stops[k as usize], &format!("film #{:06X}, amber {k}/4", stops[0]));
        }
    }
}

/// **No amount of either pigment, alone or mixed, draws a green.** Every row of every tinted
/// colour, by the owner's flag. The flag is checked to bite first: the plain sRGB halfway of the
/// cyan lip and the amber lip (what a straight blend would draw at amber 1/2) is green.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn no_pigment_amount_alone_or_mixed_draws_green() {
    let (cyan, amber) = (rgb(0x40F6FF), rgb(0xFFB341));
    let halfway = std::array::from_fn(|c| ((u16::from(cyan[c]) + u16::from(amber[c])) / 2) as u8);
    assert!(green(halfway), "the oracle: a straight blend's halfway {halfway:02X?} is green");
    assert!(!green(cyan) && !green(amber) && !green(rgb(0xFF19CE)), "the oracle: the three picks are not");
    let d = doc();
    let mut seen = 0;
    for (key, rows) in &d.colours {
        for (r, c) in rows.iter().enumerate() {
            let (m, a) = (r as u32 / (d.steps + 1), r as u32 % (d.steps + 1));
            assert!(!green(*c), "#{:02X?} at magenta {m}/{s}, amber {a}/{s}: {c:02X?} is green", key, s = d.steps);
            seen += 1;
        }
    }
    assert!(seen >= 289, "fixture: rows were checked ({seen})");
}

/// **More pigment never draws the lip band less changed.** Along each pigment alone, the lip's
/// and the underside-by-the-rim's OKLab distance from their no-pigment colour never falls by
/// more than 0.02 (about one just-noticeable OKLab difference) from one step to any later one,
/// and the full row is the farthest within that. Rejects rows in the wrong order (a step drawn
/// back toward cyan) or a ramp that runs out and back.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn more_of_either_pigment_never_draws_the_lip_band_less_changed() {
    let d = doc();
    for (part, hex) in [("lip", 0x40F6FF), ("underside by the rim", 0x00E8FB)] {
        let rows = rows_of(&d, hex);
        for (name, at) in [("magenta", (1, 0)), ("amber", (0, 1))] {
            let ds: Vec<f64> = (0..=d.steps).map(|k| dist(rows[0], rows[row(&d, k * at.0, k * at.1)])).collect();
            let mut most = 0.0f64;
            for (k, &x) in ds.iter().enumerate() {
                assert!(x >= most - 0.02, "{part}, {name} {k}/{}: {x:.3} from no pigment, after {most:.3} at less ({ds:.3?})", d.steps);
                most = most.max(x);
            }
            assert!(*ds.last().unwrap() >= most - 0.02, "{part}, {name}: full pigment is not the most changed ({ds:.3?})");
        }
    }
}

// --- the model's palette rows ----------------------------------------------------------------

/// A scratch folder under the build's target (never /tmp), removed on drop.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// **Row 0 is the model's own palette, and the cobalt bell, fold lines and siphon draw the same
/// at every pigment.** The rig loaded as the app loads it, against the same rig without its
/// `tints.json` (the rig's files linked into a scratch folder): that one loads with no rows
/// (its own colours, no error); the tinted model's palette is whole rows of the untinted one's
/// length, row 0 is it entry for entry, and every entry that is a never-changing part's colour
/// is that same colour in all rows. Rejects a ramp touching the bell, row 0 not the model's
/// own colours (a body without pigment drawn tinted), or rows laid out with another stride.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn row_zero_is_the_models_own_palette_and_the_bell_is_cobalt_in_every_row() {
    let e = entry();
    let tinted = crate::voxel::fine::load_rig("bellwing", &e, 0.125).expect("the rig loads");
    let scratch = Scratch(crate::manifest_dir().join(format!("../../target/test-scratch/bellwing-look-indep-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&scratch.0);
    std::fs::create_dir_all(&scratch.0).unwrap();
    for f in std::fs::read_dir(&e.dir).unwrap() {
        let f = f.unwrap();
        if f.file_name() != fine_tint::FILE {
            std::os::unix::fs::symlink(f.path(), scratch.0.join(f.file_name())).unwrap();
        }
    }
    let plain = crate::voxel::fine::load_rig("bellwing", &FineRig { dir: scratch.0.clone(), ..e.clone() }, 0.125).expect("the rig without tints loads");
    assert!(plain.tints.is_none(), "without tints.json it has no rows");
    let own = &plain.model.palette;
    let t = tinted.tints.expect("the rig's rows");
    let stride = t.stride as usize;
    let rows = ((t.steps + 1) * (t.steps + 1)) as usize;
    assert_eq!(stride, own.len(), "a row is the model's own palette's length");
    assert_eq!(tinted.model.palette.len(), stride * rows, "whole rows");
    // Row 0 draws a tinted colour as its exact sRGB and the untinted model its 6-bit palette
    // bin's middle (`fine_tint`, `fine_skin::palette`): the same colour within 2 of 255 a
    // channel, below what the eye tells apart.
    let srgb = |c: [f32; 3]| c.map(|x| {
        let v = if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (v.clamp(0.0, 1.0) * 255.0).round() as i32
    });
    for (i, (t0, o)) in tinted.model.palette[..stride].iter().zip(own).enumerate() {
        let (a, b) = (srgb(t0.base), srgb(o.base));
        assert!((0..3).all(|k| (a[k] - b[k]).abs() <= 2) && t0.emit == o.emit, "row 0 entry {i}: {a:?} is not the model's own {b:?}");
    }
    let near = |c: &Colour, hex: u32| (0..3).all(|k| (c.base[k] - lin(hex)[k]).abs() < 0.012);
    for hex in NEVER {
        let at: Vec<usize> = (0..stride).filter(|&i| near(&own[i], hex)).collect();
        assert!(!at.is_empty(), "fixture: #{hex:06X} is one of the model's colours");
        for i in at {
            for r in 1..rows {
                assert_eq!(tinted.model.palette[r * stride + i], own[i], "#{hex:06X} (entry {i}) in row {r}");
            }
        }
    }
}

// --- the clips -------------------------------------------------------------------------------

const LOOK: PoseLook = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.25 };
const FRAME: f64 = 1.0 / 60.0;

/// The rotation part's largest difference between two bones' rows (an angle of θ moves an entry
/// by up to sin θ).
fn turn(a: &cubarium_gpu::frig::Rows, b: &cubarium_gpu::frig::Rows) -> f32 {
    (0..3).flat_map(|r| (0..3).map(move |c| (a[r][c] - b[r][c]).abs())).fold(0.0, f32::max)
}

/// **A bellwing beats its vanes while it flies, holding still or sipping, and sips in a pose
/// of its own.** The app's own entry and rig, its pose driver fed one body that never moves:
/// in the air and not eating, over one hover clip and a fade, each vane's rows turn by more
/// than 0.05 (about 3 degrees) somewhere in the beat; in the air and eating, the same; and the
/// bell's rows while sipping are never within 0.05 of any of its rows while hovering (the two
/// poses differ). Rejects a still flyer frozen (a walk rate that follows ground speed down to
/// 0), the feed clip missing (a sipping bellwing drawn hovering), or a clip whose vanes never
/// move.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn a_bellwing_beats_its_vanes_hovering_still_and_sipping_and_sips_in_its_own_pose() {
    let l = crate::voxel::fine::load_rig("bellwing", &entry(), 0.125).expect("the rig loads");
    assert_eq!(l.founder, Founder::Bellwing);
    let vanes: Vec<usize> = l.rig.bones.iter().enumerate().filter(|(_, b)| b.name.starts_with("vane")).map(|(i, _)| i).collect();
    let bell = l.rig.bones.iter().position(|b| b.name == "bell").expect("fixture: a bell bone");
    assert!(!vanes.is_empty(), "fixture: vane bones");
    let period = l.rig.clips.iter().map(|c| c.seconds()).fold(0.0, f64::max);
    assert!(period > 0.0 && period < 10.0, "fixture: clips of a few seconds ({period})");
    let frames = ((period + 2.0 * LOOK.fade_s) / FRAME).ceil() as usize + 2;
    let mut d = PoseDriver::with_clips(&l.rig, 0.125, [None, None], &l.clips);
    let flying: HashSet<u64> = [7].into();
    let mut now = 0.0;
    let mut run = |d: &mut PoseDriver, eating: bool| -> Vec<Vec<cubarium_gpu::frig::Rows>> {
        let mut out = Vec::new();
        for k in 0..frames {
            now += FRAME;
            d.step_flying(now, &[Seen { id: 7, pos: [10.0, 4.0], eating }], &flying, &LOOK);
            // After the fade into the act.
            if f64::from(k as u32) * FRAME > 2.0 * LOOK.fade_s {
                out.push(d.rows(7, &LOOK).expect("seen"));
            }
        }
        out
    };
    let hover = run(&mut d, false);
    let feed = run(&mut d, true);
    for (what, poses) in [("hovering still", &hover), ("sipping", &feed)] {
        for &v in &vanes {
            let most = poses.iter().map(|p| turn(&p[v], &poses[0][v])).fold(0.0, f32::max);
            assert!(most > 0.05, "{what}: vane {} turns at most {most:.4} over its beat", l.rig.bones[v].name);
        }
    }
    let nearest = feed.iter().flat_map(|f| hover.iter().map(move |h| turn(&f[bell], &h[bell]))).fold(f32::INFINITY, f32::min);
    assert!(nearest > 0.05, "the sipping bell comes within {nearest:.4} of a hovering one");
}

// --- the sim's pigment to the drawn row ------------------------------------------------------

/// **A real bellwing's own pigment picks the colour it is drawn in, and the capture override
/// replaces it only when set.** Four bellwings put aloft in a real fauna, their pigment set as
/// the sim stores it (by `Pigment::index`); the membership the app builds (`fine_animals`) and
/// the rows (`fine_tints`, with the real rig's rows). With no override: none draws the cyan
/// lip; full magenta the magenta lip (#FF19CE); full amber the amber lip (#FFB341); magenta
/// 10/16 with amber 2/16 the lip of that row; each flies (`airborne`, which plays the beat).
/// The override as the app config writes it (`[render.fine] pigment_override`), parsed through
/// the render config: every bellwing draws the override's row; left out, it is `None`. Rejects
/// the two pigments swapped between the sim and the rows, a body's pigment lost on the way
/// (every bellwing cyan), an override applied when unset, or the config key not read.
#[test]
#[ignore = "needs the bellwing's rig folder (art/gen/runs, not in git)"]
fn a_real_bellwings_own_pigment_picks_its_drawn_lip_and_the_override_only_when_set() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Pose, StartingStores};
    use cubarium_voxel_flora::Pigment;
    let c = Config { width: 32, height: 24, depth: 16, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(c.clone());
    for x in 0..32 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let amounts = |m: f32, a: f32| {
        let mut p = [0.0f32; Pigment::COUNT];
        p[Pigment::Magenta.index()] = m;
        p[Pigment::Amber.index()] = a;
        p
    };
    let wants = [amounts(0.0, 0.0), amounts(1.0, 0.0), amounts(0.0, 1.0), amounts(0.625, 0.125)];
    let mut ids = Vec::new();
    for k in 0..wants.len() {
        let pose = Pose { x: 0.5 + k as f64, z: 1.0, heading_rad: 0.0, y_m: 1.5 };
        assert!(fauna.apply(&world, FaunaCommand::IntroduceAloft { pose, founder: Founder::Bellwing, stores: StartingStores::FULL }), "fixture: bellwing {k} aloft");
        ids.push(fauna.view().ledger.births - 1);
    }
    let view = fauna.view();
    let mut bodies = view.animals.to_vec();
    for (id, p) in ids.iter().zip(wants) {
        bodies.iter_mut().find(|a| a.id == *id).expect("placed").pigment = p;
    }
    let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..view };
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(view, Some(&lib), &mut members);
    for id in &ids {
        let m = members.iter().find(|m| m.id == *id).unwrap_or_else(|| panic!("fixture: the adult bellwing {id} is a fine animal"));
        assert!(m.airborne, "bellwing {id} aloft flies (it beats its vanes)");
    }

    let l = crate::voxel::fine::load_rig("bellwing", &entry(), 0.125).expect("the rig loads");
    let t = l.tints.expect("the rig's rows");
    let stride = t.stride as usize;
    let lip = (0..stride).find(|&i| (0..3).all(|k| (l.model.palette[i].base[k] - lin(0x40F6FF)[k]).abs() < 1e-3)).expect("fixture: the cyan lip in row 0");
    let d = doc();
    let lip_rows = rows_of(&d, 0x40F6FF);
    let unit_m = 0.125f32;
    let rigged = vec![FineRigged {
        founder: Founder::Bellwing,
        offset: l.offset,
        driver: PoseDriver::with_clips(&l.rig, unit_m, [None, None], &l.clips),
        tints: Some(t),
        old: None,
        upright_intents: Vec::new(),
    }];
    let drawn = |offsets: &rustc_hash::FxHashMap<u64, u32>, id: u64| -> [f32; 3] {
        let at = offsets.get(&id).copied().unwrap_or(0) as usize;
        assert!(at + stride <= l.model.palette.len(), "body {id}: its row is inside the palette");
        l.model.palette[at + lip].base
    };
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 0.01);

    let parse = |text: &str| toml::from_str::<crate::voxel::RenderConfig>(text).expect("the render config parses").fine.pigment_override;
    let unset = parse("[fine]\nenabled = true\n");
    assert_eq!(unset, None, "left out, the override is unset");
    let own = fine_tints(&rigged, &members, unset);
    let r = |m: u32, a: u32| lip_rows[(m * (d.steps + 1) + a) as usize];
    let lin3 = |c: [u8; 3]| lin(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]));
    assert!(near(drawn(&own, ids[0]), lin(0x40F6FF)), "no pigment: the cyan lip");
    assert!(near(drawn(&own, ids[1]), lin(0xFF19CE)), "bloomcrown pigment: the magenta lip");
    assert!(near(drawn(&own, ids[2]), lin(0xFFB341)), "lanternberry pigment: the amber lip");
    assert_eq!(d.steps % 16, 0, "fixture: 10/16 and 2/16 are rows ({} steps)", d.steps);
    let s = d.steps / 16;
    assert!(near(drawn(&own, ids[3]), lin3(r(10 * s, 2 * s))), "magenta 10/16, amber 2/16: that row's lip");

    let forced = parse("[fine]\npigment_override = [0.0, 1.0]\n");
    assert_eq!(forced, Some([0.0, 1.0]));
    let over = fine_tints(&rigged, &members, forced);
    for id in &ids {
        assert!(near(drawn(&over, *id), lin(0xFFB341)), "override amber: bellwing {id} draws the amber lip");
    }
}
