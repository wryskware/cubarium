//! BELLWING-LOOK (2026-12-06): **a fine model's colour rows**, one per amount of each of two
//! pigments, so each body of a species can wear its own colouring (the bellwing's nectar
//! pigment, Wrysk 2026-12-04/05: "blush lip", "amber 2a", "row 3") while every body shares one
//! model.
//!
//! A rig folder may hold `tints.json` (`art/gen/tools/bellwing_rig.py`):
//! `{ "format": "TINT1", "pigments": [a, b], "steps": S, "colours": { "RRGGBB": [row colours] } }`:
//! for every model colour a pigment changes (its no-pigment sRGB), that colour in each of the
//! `(S + 1)^2` rows, row `i * (S + 1) + j` for amounts `i / S` of the first pigment and `j / S`
//! of the second. Colours not listed are the same in every row.
//!
//! [`apply`] lays the model's palette out as those rows, one after another, each the model's
//! own palette's length ([`Tints::stride`]); a body's row ([`Tints::offset`]) is an offset into
//! it, so the fine pass draws it by starting its palette there. No face, skin or level changes,
//! and nothing on the device changes per body.
//!
//! BODY-DRAW: a rig folder may hold `skin.json` instead (`art/gen/tools/colonist-body`):
//! `{ "format": "SKIN1", "drawn": [RRGGBB, ...], "tones": [{ "name", "colours": [RRGGBB, ...] }] }`:
//! the colours the mesh is painted in, one a slot, and each tone's colours in their place (two
//! tones or more). It reads as the rows of one pigment, the tone ([`skin_rows`]): tone `t` of
//! `n` is row `t * n` (amounts `t / (n - 1)` and 0).
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use crate::fine::{Colour, MAX_COLOURS, Model};

/// The file's name in a rig folder.
pub const FILE: &str = "tints.json";

/// A parsed `tints.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct TintDoc {
    pub pigments: [String; 2],
    pub steps: u32,
    /// No-pigment sRGB -> its sRGB in every row.
    pub colours: Vec<([u8; 3], Vec<[u8; 3]>)>,
}

impl TintDoc {
    /// The rows: `(steps + 1)^2`.
    pub fn rows(&self) -> u32 {
        (self.steps + 1) * (self.steps + 1)
    }
}

/// A model's rows, once laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tints {
    /// Palette entries a row (the model's own palette's length).
    pub stride: u32,
    pub steps: u32,
}

impl Tints {
    /// The row of amounts `amounts` (each clamped to 0..1, to the nearest step).
    pub fn row(&self, amounts: [f32; 2]) -> u32 {
        let s = self.steps as f32;
        let step = |x: f32| if x.is_finite() { (x.clamp(0.0, 1.0) * s).round() as u32 } else { 0 };
        step(amounts[0]) * (self.steps + 1) + step(amounts[1])
    }

    /// The palette offset of that row: where a body carrying `amounts` starts its palette.
    pub fn offset(&self, amounts: [f32; 2]) -> u32 {
        self.row(amounts) * self.stride
    }
}

fn hex(s: &str) -> Result<[u8; 3]> {
    ensure!(s.len() == 6, "colour {s:?} is not RRGGBB");
    let v = u32::from_str_radix(s, 16).with_context(|| format!("colour {s:?}"))?;
    Ok([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Parse a `tints.json`.
pub fn parse(text: &str) -> Result<TintDoc> {
    let v: serde_json::Value = serde_json::from_str(text).context("tints.json")?;
    ensure!(v["format"] == "TINT1", "tints.json: format {} is not TINT1", v["format"]);
    let names: Vec<String> = v["pigments"].as_array().context("tints.json: pigments")?
        .iter().filter_map(|p| p.as_str().map(str::to_string)).collect();
    let pigments: [String; 2] = names.try_into().map_err(|n: Vec<String>| anyhow::anyhow!("tints.json: {} pigments, not 2", n.len()))?;
    let steps = v["steps"].as_u64().context("tints.json: steps")? as u32;
    ensure!((1..=64).contains(&steps), "tints.json: steps {steps} must be 1 to 64");
    let rows = ((steps + 1) * (steps + 1)) as usize;
    let mut colours = Vec::new();
    for (key, list) in v["colours"].as_object().context("tints.json: colours")? {
        let list = list.as_array().with_context(|| format!("tints.json: colour {key}"))?;
        ensure!(list.len() == rows, "tints.json: colour {key} has {} rows, not {rows}", list.len());
        let row: Result<Vec<[u8; 3]>> = list.iter().map(|c| hex(c.as_str().unwrap_or(""))).collect();
        colours.push((hex(key)?, row?));
    }
    Ok(TintDoc { pigments, steps, colours })
}

/// BODY-DRAW: the skin-tone file's name in a rig folder.
pub const SKIN_FILE: &str = "skin.json";

/// BODY-DRAW: parse a `skin.json` as the rows of one pigment, the tone: `steps` is the tones
/// less one, and row `i * (steps + 1) + j` holds tone `i` (whatever `j`, the unused second
/// pigment's amount), so tone `t` is the row of amounts `[t / steps, 0]`.
pub fn skin_rows(text: &str) -> Result<TintDoc> {
    let v: serde_json::Value = serde_json::from_str(text).context("skin.json")?;
    ensure!(v["format"] == "SKIN1", "skin.json: format {} is not SKIN1", v["format"]);
    let drawn: Vec<[u8; 3]> = v["drawn"].as_array().context("skin.json: drawn")?.iter().map(|c| hex(c.as_str().unwrap_or(""))).collect::<Result<_>>()?;
    ensure!(!drawn.is_empty(), "skin.json: no drawn colours");
    let tones = v["tones"].as_array().context("skin.json: tones")?;
    ensure!((2..=65).contains(&tones.len()), "skin.json: {} tones; two to 65", tones.len());
    let mut by_tone = Vec::with_capacity(tones.len());
    for (t, tone) in tones.iter().enumerate() {
        let list = tone["colours"].as_array().with_context(|| format!("skin.json: tone {t}: colours"))?;
        ensure!(list.len() == drawn.len(), "skin.json: tone {t} has {} colours, not {}", list.len(), drawn.len());
        by_tone.push(list.iter().map(|c| hex(c.as_str().unwrap_or(""))).collect::<Result<Vec<_>>>()?);
    }
    let n = by_tone.len();
    let colours = drawn.iter().enumerate().map(|(slot, &key)| (key, (0..n * n).map(|r| by_tone[r / n][slot]).collect())).collect();
    Ok(TintDoc { pigments: ["tone".into(), "none".into()], steps: n as u32 - 1, colours })
}

/// The `tints.json` in folder `dir`, if it has one; else its `skin.json` ([`skin_rows`]), if
/// it has that.
pub fn read(dir: &Path) -> Result<Option<TintDoc>> {
    let path = dir.join(FILE);
    if !path.exists() {
        let skin = dir.join(SKIN_FILE);
        if !skin.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&skin).with_context(|| format!("{}", skin.display()))?;
        return skin_rows(&text).map(Some).with_context(|| format!("{}", skin.display()));
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("{}", path.display()))?;
    parse(&text).map(Some).with_context(|| format!("{}", path.display()))
}

fn linear(c: [u8; 3]) -> [f32; 3] {
    crate::palette::srgb_linear(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
}

/// What the skinned chain's palette holds for sRGB `c`: its 6-bit bin's middle
/// (`fine_skin::palette`'s key at its finest, which every model of up to 4,096 such bins uses).
fn binned(c: [u8; 3]) -> [f32; 3] {
    linear(c.map(|v| ((v >> 2) << 2) + 2))
}

/// **Lay `model`'s palette out as `doc`'s rows.** Each palette entry that is a listed colour's
/// takes that colour's rows (row 0 included, so the listed colour draws exactly); every other
/// entry is the same in every row. Fails when no listed colour is in the palette (the file is
/// not this model's). The rows grow the model's palette `(steps + 1)^2` times (the pass's
/// palette arena holds up to 2^20 entries).
pub fn apply(model: &mut Model, doc: &TintDoc) -> Result<Tints> {
    let stride = model.palette.len();
    ensure!(stride > 0 && stride <= MAX_COLOURS, "{}: palette of {stride}", model.name);
    let mut by_bin: HashMap<[u32; 3], &Vec<[u8; 3]>> = HashMap::new();
    for (key, rows) in &doc.colours {
        if by_bin.insert(binned(*key).map(f32::to_bits), rows).is_some() {
            bail!("{}: two tinted colours share the palette bin of {key:?}", model.name);
        }
    }
    let base = model.palette.clone();
    let found: Vec<Option<&Vec<[u8; 3]>>> = base.iter().map(|c| by_bin.get(&c.base.map(f32::to_bits)).copied()).collect();
    let matched = found.iter().filter(|f| f.is_some()).count();
    ensure!(matched > 0 || doc.colours.is_empty(), "{}: none of the {} tinted colours is in its palette", model.name, doc.colours.len());
    let rows = doc.rows() as usize;
    let mut palette = Vec::with_capacity(stride * rows);
    for r in 0..rows {
        for (c, f) in base.iter().zip(&found) {
            palette.push(match f {
                Some(list) => Colour { base: linear(list[r]), emit: c.emit },
                None => *c,
            });
        }
    }
    model.palette = palette;
    Ok(Tints { stride: stride as u32, steps: doc.steps })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fine::{Fill, Grid, ModelSpec};

    fn model(colours: &[[u8; 3]]) -> Model {
        let cells = (0..colours.len()).map(|i| ([i as i32, 0, 0], i as u16, 0u8));
        let spec = ModelSpec { name: "t".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false };
        let pal = colours.iter().map(|&c| Colour { base: binned(c), emit: None }).collect();
        Model::build(&spec, Grid::from_cells(cells), pal).unwrap()
    }

    fn doc(steps: u32, colours: Vec<([u8; 3], Vec<[u8; 3]>)>) -> TintDoc {
        TintDoc { pigments: ["magenta".into(), "amber".into()], steps, colours }
    }

    /// A body with no pigment draws row 0; a pigment's amount picks its row; the listed colour
    /// follows its row and an unlisted one stays put in every row.
    #[test]
    fn each_row_holds_the_listed_colour_at_that_amount_and_the_rest_unchanged() {
        let lip = [0x40, 0xF6, 0xFF];
        let bell = [0x2C, 0x26, 0x93];
        let mut m = model(&[bell, lip]);
        // One step a pigment: rows (0,0), (0,1), (1,0), (1,1).
        let rows = vec![lip, [0xFF, 0xB3, 0x41], [0xFF, 0x19, 0xCE], [0xFF, 0x80, 0x99]];
        let t = apply(&mut m, &doc(1, vec![(lip, rows.clone())])).unwrap();
        assert_eq!(t.stride, 2);
        assert_eq!(m.palette.len(), 8);
        for (r, want) in rows.iter().enumerate() {
            assert_eq!(m.palette[r * 2].base, binned(bell), "row {r}: the bell");
            assert_eq!(m.palette[r * 2 + 1].base, linear(*want), "row {r}: the lip");
        }
        assert_eq!(t.offset([0.0, 0.0]), 0);
        assert_eq!(t.offset([0.0, 1.0]), 2);
        assert_eq!(t.offset([1.0, 0.0]), 4);
        assert_eq!(t.offset([1.0, 1.0]), 6);
    }

    /// Amounts round to the nearest step and stay within the rows, whatever they are.
    #[test]
    fn a_row_is_the_nearest_step_and_never_past_the_last() {
        let t = Tints { stride: 10, steps: 16 };
        assert_eq!(t.row([0.5, 0.0]), 8 * 17);
        assert_eq!(t.row([0.0, 0.49 / 16.0]), 0);
        assert_eq!(t.row([2.0, -1.0]), 16 * 17);
        assert_eq!(t.row([f32::NAN, 1.0]), 16);
        assert!(t.offset([1.0, 1.0]) < 17 * 17 * 10);
    }

    #[test]
    fn a_file_for_another_model_is_refused() {
        let mut m = model(&[[0x2C, 0x26, 0x93]]);
        let other = [0x00, 0xFF, 0x00];
        assert!(apply(&mut m, &doc(1, vec![(other, vec![other; 4])])).is_err());
    }

    /// BODY-DRAW: a skin file's tones are one pigment's rows: tone `t` of three is the row of
    /// amounts `[t / 2, 0]`, its drawn colours each the tone's own in its slot, and a colour the
    /// file does not name (the undergarments) the same in every row.
    #[test]
    fn a_skin_files_tone_is_the_row_of_its_share_of_the_tones() {
        let skin = r#"{"format":"SKIN1","drawn":["b08c68","a8825d"],"tones":[
            {"name":"Light","colours":["bba58f","b99e85"]},{"name":"Medium","colours":["b08c68","a8825d"]},
            {"name":"Deep","colours":["915e40","825335"]}]}"#;
        let d = skin_rows(skin).unwrap();
        assert_eq!(d.steps, 2);
        let (skin_c, shade, cloth) = ([0xb0, 0x8c, 0x68], [0xa8, 0x82, 0x5d], [0x68, 0x67, 0x7d]);
        let mut m = model(&[skin_c, shade, cloth]);
        let t = apply(&mut m, &d).unwrap();
        let tones = [([0xbb, 0xa5, 0x8f], [0xb9, 0x9e, 0x85]), (skin_c, shade), ([0x91, 0x5e, 0x40], [0x82, 0x53, 0x35])];
        for (k, (a, b)) in tones.iter().enumerate() {
            let at = t.offset([k as f32 / 2.0, 0.0]) as usize;
            assert_eq!(at, k * 3 * 3, "tone {k}: row {k} * 3 of stride 3");
            assert_eq!((m.palette[at].base, m.palette[at + 1].base), (linear(*a), linear(*b)), "tone {k}");
            assert_eq!(m.palette[at + 2].base, binned(cloth), "tone {k}: the undergarments");
        }
        let one = r#"{"format":"SKIN1","drawn":["b08c68","a8825d"],"tones":[{"name":"Medium","colours":["b08c68","a8825d"]}]}"#;
        assert!(skin_rows(one).is_err(), "one tone");
        assert!(skin_rows(&skin.replace(r#"["915e40","825335"]"#, r#"["915e40"]"#)).is_err(), "a tone short of a slot");
    }

    #[test]
    fn the_file_parses_and_checks_its_rows() {
        let ok = r#"{"format":"TINT1","pigments":["magenta","amber"],"steps":1,"colours":{"40F6FF":["40F6FF","FFB341","FF19CE","FF8099"]}}"#;
        let d = parse(ok).unwrap();
        assert_eq!((d.steps, d.rows(), d.colours[0].0), (1, 4, [0x40, 0xF6, 0xFF]));
        assert!(parse(&ok.replace(",\"FF8099\"", "")).is_err(), "a colour short of a row");
        assert!(parse(&ok.replace("TINT1", "TINT0")).is_err());
    }
}
