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

/// The `tints.json` in folder `dir`, if it has one.
pub fn read(dir: &Path) -> Result<Option<TintDoc>> {
    let path = dir.join(FILE);
    if !path.exists() {
        return Ok(None);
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

    #[test]
    fn the_file_parses_and_checks_its_rows() {
        let ok = r#"{"format":"TINT1","pigments":["magenta","amber"],"steps":1,"colours":{"40F6FF":["40F6FF","FFB341","FF19CE","FF8099"]}}"#;
        let d = parse(ok).unwrap();
        assert_eq!((d.steps, d.rows(), d.colours[0].0), (1, 4, [0x40, 0xF6, 0xFF]));
        assert!(parse(&ok.replace(",\"FF8099\"", "")).is_err(), "a colour short of a row");
        assert!(parse(&ok.replace("TINT1", "TINT0")).is_err());
    }
}
