//! CPU topographic analysis. Heights are top solid **faces**, in metres above y=0;
//! arrays use `z * width + x`. This skyline view cannot describe roofed floors.
//! Classification describes local terrain, not accessibility or a construction permit.
use crate::{Config, World};
use anyhow::{Result, ensure};
use std::path::Path;

/// Analysis knobs, independent of ecological configuration.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Side of the square footprint in metres (rounded up to columns).
    pub flat_window_m: f64,
    /// Maximum ground height range over that footprint, in voxels.
    pub flat_range_voxels: f64,
    /// Horizontal distance the slope is measured across, in metres (at least two columns).
    pub slope_baseline_m: f64,
    /// Gentle/steep boundary, degrees from horizontal.
    pub steep_degrees: f64,
    /// Steep/cliff boundary, degrees from horizontal.
    pub cliff_degrees: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            flat_window_m: 1.0,
            flat_range_voxels: 1.0,
            slope_baseline_m: 1.0,
            steep_degrees: 30.0,
            cliff_degrees: 60.0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Class {
    Flat,
    Gentle,
    Steep,
    Cliff,
    Water,
    NoGround,
}
impl Class {
    pub const ALL: [Self; 6] = [
        Self::Flat,
        Self::Gentle,
        Self::Steep,
        Self::Cliff,
        Self::Water,
        Self::NoGround,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Flat => "FLAT",
            Self::Gentle => "GENTLE",
            Self::Steep => "STEEP",
            Self::Cliff => "CLIFF",
            Self::Water => "WATER",
            Self::NoGround => "NO GROUND",
        }
    }
    fn color(self) -> [u8; 3] {
        match self {
            Self::Flat => [78, 161, 113],
            Self::Gentle => [219, 209, 132],
            Self::Steep => [223, 144, 69],
            Self::Cliff => [163, 68, 72],
            Self::Water => [64, 143, 199],
            Self::NoGround => [200, 200, 200],
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Column {
    /// None means this column contains no solid voxel.
    pub ground_m: Option<f64>,
    pub water_m: f64,
    /// Maximum of the two one-sided grades on each axis, combined as a gradient.
    /// This deliberately preserves one-cell cliffs that central differences miss.
    pub slope_degrees: f64,
    pub class: Class,
}
#[derive(Clone, Debug)]
pub struct Topo {
    pub width: u32,
    pub depth: u32,
    pub voxel_m: f64,
    pub wraps_z: bool,
    pub options: Options,
    pub columns: Vec<Column>,
}
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub class: Class,
    pub m2: f64,
    pub percent: f64,
}

impl Topo {
    /// Read actual solid material and supported standing water above the skyline.
    pub fn from_world(world: &World, options: Options) -> Result<Self> {
        let c = world.config();
        let v = world.view();
        let mut heights = Vec::with_capacity((c.width * c.depth) as usize);
        let mut water = Vec::with_capacity(heights.capacity());
        for z in 0..c.depth {
            for x in 0..c.width {
                let y = (0..c.height)
                    .rev()
                    .find(|&y| v.material_at(x as i64, y, z).is_solid());
                heights.push(y.map(|y| (y + 1) as f64 * c.voxel_m));
                water.push(y.map_or(0.0, |y| v.standing_depth_m(x as i64, y, z)));
            }
        }
        Self::from_arrays(c, &heights, &water, options)
    }

    /// Analyze supplied ground-face heights and standing depths, both in metres.
    /// x wraps for every Cubarium topology; z wraps only on a torus.
    pub fn from_arrays(
        c: &Config,
        heights: &[Option<f64>],
        water: &[f64],
        options: Options,
    ) -> Result<Self> {
        ensure!(
            c.width > 0 && c.depth > 0 && c.voxel_m.is_finite() && c.voxel_m > 0.0,
            "invalid map dimensions or voxel size"
        );
        let n = (c.width as usize)
            .checked_mul(c.depth as usize)
            .ok_or_else(|| anyhow::anyhow!("map size overflow"))?;
        ensure!(
            heights.len() == n && water.len() == n,
            "height/water arrays must contain width * depth entries"
        );
        ensure!(
            heights.iter().all(|h| h.is_none_or(|v| v.is_finite()))
                && water.iter().all(|v| v.is_finite() && *v >= 0.0),
            "nonfinite heights or invalid water depth"
        );
        ensure!(
            options.flat_window_m.is_finite()
                && options.flat_window_m > 0.0
                && options.flat_range_voxels.is_finite()
                && options.flat_range_voxels >= 0.0
                && options.slope_baseline_m.is_finite()
                && options.slope_baseline_m > 0.0,
            "invalid flat footprint, range or slope baseline"
        );
        ensure!(
            options.steep_degrees.is_finite()
                && options.cliff_degrees.is_finite()
                && options.steep_degrees > 0.0
                && options.steep_degrees < options.cliff_degrees
                && options.cliff_degrees <= 90.0,
            "need 0 < steep < cliff <= 90 degrees"
        );
        let mut topo = Self {
            width: c.width,
            depth: c.depth,
            voxel_m: c.voxel_m,
            wraps_z: c.topology.wraps_z(),
            options,
            columns: heights
                .iter()
                .zip(water)
                .map(|(&ground_m, &water_m)| Column {
                    ground_m,
                    water_m,
                    slope_degrees: 0.0,
                    class: Class::NoGround,
                })
                .collect(),
        };
        let side = (options.flat_window_m / c.voxel_m).ceil().max(1.0);
        let reach = ((options.slope_baseline_m / c.voxel_m / 2.0).round() as i64)
            .clamp(1, (c.width.min(c.depth) as i64 / 2).max(1));
        // Never scan repeated copies of a wrapped world, or unbounded caller windows.
        let side_x = side.min(c.width as f64) as i64;
        let side_z = side.min(c.depth as f64) as i64;
        for z in 0..c.depth as i64 {
            for x in 0..c.width as i64 {
                let i = topo.index(x, z);
                let Some(h) = heights[i] else { continue };
                // Grade across the slope baseline, not one column: voxel stairs on a
                // gentle slope would otherwise alternate between flat and 45 degrees.
                let mut grade = [0.0f64; 2];
                for (axis, (dx, dz)) in [(1, 0), (0, 1)].into_iter().enumerate() {
                    let ahead = heights[topo.index(x + reach * dx, z + reach * dz)];
                    let behind = heights[topo.index(x - reach * dx, z - reach * dz)];
                    grade[axis] = match (behind, ahead) {
                        (Some(b), Some(a)) => (a - b).abs() / (2 * reach) as f64,
                        (Some(o), None) | (None, Some(o)) => (o - h).abs() / reach as f64,
                        (None, None) => 0.0,
                    } / c.voxel_m;
                }
                let slope = grade[0].hypot(grade[1]).atan().to_degrees();
                let (mut lo, mut hi, mut dry) = (h, h, true);
                // Even footprints use the extra sample on the positive side.
                for dz in -(side_z - 1) / 2..=side_z / 2 {
                    for dx in -(side_x - 1) / 2..=side_x / 2 {
                        let j = topo.index(x + dx, z + dz);
                        match heights[j] {
                            Some(v) => {
                                lo = lo.min(v);
                                hi = hi.max(v);
                            }
                            None => dry = false,
                        }
                        dry &= water[j] == 0.0;
                    }
                }
                let class = if water[i] > 0.0 {
                    Class::Water
                } else if dry && hi - lo <= options.flat_range_voxels * c.voxel_m + 1e-9 {
                    Class::Flat
                } else if slope < options.steep_degrees {
                    Class::Gentle
                } else if slope < options.cliff_degrees {
                    Class::Steep
                } else {
                    Class::Cliff
                };
                topo.columns[i].slope_degrees = slope;
                topo.columns[i].class = class;
            }
        }
        Ok(topo)
    }
    fn index(&self, x: i64, z: i64) -> usize {
        let z = if self.wraps_z {
            z.rem_euclid(self.depth as i64)
        } else {
            z.clamp(0, self.depth as i64 - 1)
        };
        z as usize * self.width as usize + x.rem_euclid(self.width as i64) as usize
    }
    pub fn areas(&self) -> Vec<Area> {
        Class::ALL
            .into_iter()
            .map(|class| {
                let n = self.columns.iter().filter(|c| c.class == class).count() as f64;
                Area {
                    class,
                    m2: n * self.voxel_m.powi(2),
                    percent: n * 100.0 / self.columns.len() as f64,
                }
            })
            .collect()
    }
    pub fn height_range(&self) -> Option<(f64, f64)> {
        self.columns
            .iter()
            .filter_map(|c| c.ground_m)
            .fold(None, |acc, h| {
                Some(acc.map_or((h, h), |(lo, hi): (f64, f64)| (lo.min(h), hi.max(h))))
            })
    }

    /// Render two panels, legends and metrics as an owned RGB raster. No GPU/font service.
    /// `label` and `water_source` are printed into the image; use short provenance labels.
    pub fn render(&self, label: &str, water_source: &str, scale: u32) -> Result<RgbImage> {
        ensure!((1..=16).contains(&scale), "scale must be 1..16");
        let map_w = self
            .width
            .checked_mul(scale)
            .ok_or_else(|| anyhow::anyhow!("image width overflow"))?;
        let map_h = self
            .depth
            .checked_mul(scale)
            .ok_or_else(|| anyhow::anyhow!("image height overflow"))?;
        let panel = map_w.max(920);
        let width = panel
            .checked_mul(2)
            .and_then(|w| w.checked_add(208))
            .ok_or_else(|| anyhow::anyhow!("image width overflow"))?;
        let height = map_h
            .checked_add(620)
            .ok_or_else(|| anyhow::anyhow!("image height overflow"))?;
        ensure!(
            (width as u64) * (height as u64) <= 100_000_000,
            "image exceeds 100 megapixels; use a smaller scale"
        );
        let mut im = RgbImage {
            width,
            height,
            pixels: vec![246; width as usize * height as usize * 3],
        };
        let ink = [35, 43, 50];
        im.rect(0, 0, width, 170, [229, 235, 237]);
        im.text(32, 20, label, 4, ink);
        let (lo, hi) = self.height_range().unwrap_or((0.0, 0.0));
        im.text(
            32,
            60,
            &format!(
                "{} X {} COLUMNS | {:.2} X {:.2} M | GROUND {:.2} - {:.2} M",
                self.width,
                self.depth,
                self.width as f64 * self.voxel_m,
                self.depth as f64 * self.voxel_m,
                lo,
                hi
            ),
            3,
            ink,
        );
        im.text(32, 96, water_source, 2, ink);
        im.text(
            32,
            125,
            if self.wraps_z {
                "X RIGHT / Z DOWN | TORUS: X AND Z WRAP AT EDGES"
            } else {
                "X RIGHT / Z DOWN | X WRAPS / Z ENDS ARE BOUNDED"
            },
            2,
            ink,
        );
        // The gap keeps panel B's z labels clear of panel A.
        let origins = [64, panel + 160];
        let top = 244;
        im.text(origins[0], 190, "A  ELEVATION + WATER DEPTH", 3, ink);
        im.text(origins[1], 190, "B  BUILDING + WALKING GROUND", 3, ink);
        let max_depth = self.columns.iter().map(|c| c.water_m).fold(0.0, f64::max);
        for z in 0..self.depth {
            for x in 0..self.width {
                let i = self.index(x as i64, z as i64);
                let c = self.columns[i];
                let mut color = [200, 200, 200];
                let mut b = c.class.color();
                if let Some(h) = c.ground_m {
                    let at = |dx, dz| self.columns[self.index(x as i64 + dx, z as i64 + dz)];
                    let east = at(1, 0);
                    let south = at(0, 1);
                    let gx = (east.ground_m.unwrap_or(h) - at(-1, 0).ground_m.unwrap_or(h))
                        / (2.0 * self.voxel_m);
                    let gz = (south.ground_m.unwrap_or(h) - at(0, -1).ground_m.unwrap_or(h))
                        / (2.0 * self.voxel_m);
                    let lam = ((gx * 0.5 + 0.7 + gz * 0.5)
                        / ((gx * gx + 1.0 + gz * gz).sqrt() * 0.99))
                        .clamp(0.0, 1.0);
                    color = height_color((h - lo) / (hi - lo).max(1e-9));
                    color = tint(color, 0.78 + 0.25 * lam);
                    if c.water_m > 0.0 {
                        color = water_color(c.water_m / max_depth.max(1e-9));
                    } else {
                        let crossed = |interval: f64| {
                            [east, south]
                                .iter()
                                .filter_map(|v| v.ground_m)
                                .any(|v| (h / interval).floor() != (v / interval).floor())
                        };
                        if crossed(5.0) {
                            color = tint(color, 0.52);
                        } else if crossed(1.0) {
                            color = tint(color, 0.76);
                        }
                    }
                    let shore = [at(-1, 0), east, at(0, -1), south]
                        .iter()
                        .any(|v| (v.water_m > 0.0) != (c.water_m > 0.0));
                    if shore {
                        color = tint(color, 0.6);
                        b = tint(b, 0.65);
                    }
                }
                im.rect(origins[0] + x * scale, top + z * scale, scale, scale, color);
                im.rect(origins[1] + x * scale, top + z * scale, scale, scale, b);
            }
        }
        for origin in origins {
            for k in 0..=4 {
                let px = map_w * k / 4;
                let pz = map_h * k / 4;
                im.text(
                    origin + px.saturating_sub(8),
                    top - 22,
                    &format!("{:.0}", self.width as f64 * self.voxel_m * k as f64 / 4.0),
                    2,
                    ink,
                );
                im.text(
                    origin - 58,
                    top + pz,
                    &format!("{:.0}", self.depth as f64 * self.voxel_m * k as f64 / 4.0),
                    2,
                    ink,
                );
            }
            let bar_m = nice_bar(self.width as f64 * self.voxel_m / 4.0);
            let bar_px = (bar_m / self.voxel_m * scale as f64).round() as u32;
            im.rect(origin, top + map_h + 30, bar_px, 6, ink);
            im.text(
                origin + bar_px + 12,
                top + map_h + 24,
                &format!("{bar_m} M   X ->"),
                2,
                ink,
            );
        }
        let footer = top + map_h + 80;
        let lx = origins[0];
        im.text(lx, footer, "GROUND ELEVATION (M)", 2, ink);
        for k in 0..400 {
            im.rect(lx + k, footer + 28, 1, 22, height_color(k as f64 / 399.0));
        }
        for k in 0..=4 {
            im.text(
                lx + k * 100,
                footer + 58,
                &format!("{:.1}", lo + (hi - lo) * k as f64 / 4.0),
                2,
                ink,
            );
        }
        im.text(lx, footer + 92, "WATER DEPTH (M)", 2, ink);
        for k in 0..400 {
            im.rect(lx + k, footer + 120, 1, 22, water_color(k as f64 / 399.0));
        }
        im.text(
            lx,
            footer + 150,
            &format!("0                       {max_depth:.2}"),
            2,
            ink,
        );
        im.text(
            lx,
            footer + 190,
            "CONTOURS 1 M / BOLD 5 M | LIGHT HILLSHADE",
            2,
            ink,
        );
        im.text(
            lx,
            footer + 218,
            "TOP SOLID FACE; ROOFED FLOORS NOT SHOWN",
            2,
            ink,
        );
        let rx = origins[1];
        im.text(
            rx,
            footer,
            "CLASS             AREA M2       PERCENT",
            2,
            ink,
        );
        for (row, a) in self.areas().iter().enumerate() {
            let y = footer + 30 + row as u32 * 30;
            im.rect(rx, y, 18, 18, a.class.color());
            im.text(
                rx + 30,
                y,
                &format!(
                    "{:<12} {:>10.2}       {:>6.2}%",
                    a.class.name(),
                    a.m2,
                    a.percent
                ),
                2,
                ink,
            );
        }
        im.text(
            rx,
            footer + 220,
            &format!(
                "FLAT: RANGE <= {:.2} VOX / {:.2} M SQUARE, DRY",
                self.options.flat_range_voxels, self.options.flat_window_m
            ),
            2,
            ink,
        );
        im.text(
            rx,
            footer + 248,
            &format!(
                "GENTLE < {} DEG / STEEP < {} DEG / CLIFF ABOVE",
                self.options.steep_degrees, self.options.cliff_degrees
            ),
            2,
            ink,
        );
        im.text(
            rx,
            footer + 276,
            "LOCAL GRADE; NOT A CONNECTED WALKABILITY TEST",
            2,
            ink,
        );
        Ok(im)
    }
}
fn nice_bar(max: f64) -> f64 {
    let unit = 10f64.powf(max.log10().floor());
    [5.0, 2.0, 1.0]
        .into_iter()
        .find(|v| v * unit <= max)
        .unwrap_or(1.0)
        * unit
}
fn tint(c: [u8; 3], f: f64) -> [u8; 3] {
    c.map(|v| (v as f64 * f).clamp(0.0, 255.0) as u8)
}
fn mix(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f64 * (1.0 - t) + b[i] as f64 * t).round() as u8)
}
// Sequential cividis samples: increasing luminance, readable without red/green contrast.
fn height_color(t: f64) -> [u8; 3] {
    let ramp = [
        [0, 34, 78],
        [67, 78, 108],
        [124, 123, 120],
        [188, 173, 108],
        [254, 232, 56],
    ];
    let p = t.clamp(0.0, 1.0) * 4.0;
    let i = (p.floor() as usize).min(3);
    mix(ramp[i], ramp[i + 1], p - i as f64)
}
fn water_color(t: f64) -> [u8; 3] {
    mix([188, 230, 241], [20, 70, 143], t.clamp(0.0, 1.0).sqrt())
}

pub struct RgbImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
impl RgbImage {
    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<()> {
        let f = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut e = png::Encoder::new(f, self.width, self.height);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()?.write_image_data(&self.pixels)?;
        Ok(())
    }
    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        for yy in y..y.saturating_add(h).min(self.height) {
            for xx in x..x.saturating_add(w).min(self.width) {
                let i = (yy as usize * self.width as usize + xx as usize) * 3;
                self.pixels[i..i + 3].copy_from_slice(&color);
            }
        }
    }
    fn text(&mut self, mut x: u32, y: u32, text: &str, scale: u32, color: [u8; 3]) {
        for c in text.chars() {
            for (row, bits) in glyph(c.to_ascii_uppercase()).into_iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        self.rect(x + col * scale, y + row as u32 * scale, scale, scale, color);
                    }
                }
            }
            x += 6 * scale;
        }
    }
}
// Small embedded diagnostic font, avoiding platform fonts or a new dependency.
fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 4, 4, 8],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        ';' => [0, 12, 12, 0, 12, 4, 8],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '<' => [1, 2, 4, 8, 4, 2, 1],
        '>' => [16, 8, 4, 2, 4, 8, 16],
        '=' => [0, 0, 31, 0, 31, 0, 0],
        '%' => [17, 2, 4, 4, 8, 16, 17],
        '|' => [4; 7],
        ' ' => [0; 7],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Material, Topology};
    fn fixture() -> World {
        let c = Config {
            width: 12,
            depth: 12,
            height: 20,
            voxel_m: 0.25,
            topology: Topology::Torus,
            ..Config::default()
        };
        let mut w = World::empty(c);
        for z in 0..12 {
            for x in 0..12 {
                w.apply(Command::SetMaterial {
                    x,
                    y: 1,
                    z,
                    material: Material::Rock,
                });
            }
        }
        w
    }
    #[test]
    fn flat_plate_is_flat_and_area_is_physical() {
        let t = Topo::from_world(&fixture(), Options::default()).unwrap();
        assert!(
            t.columns
                .iter()
                .all(|c| c.class == Class::Flat && c.slope_degrees == 0.0)
        );
        assert!((t.areas()[0].m2 - 9.0).abs() < 1e-9);
    }
    #[test]
    fn forty_five_degree_ramp_is_steep() {
        let mut w = fixture();
        for z in 0..12 {
            for x in 0..12 {
                w.apply(Command::SetMaterial {
                    x,
                    y: x as u32 + 2,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let t = Topo::from_world(&w, Options::default()).unwrap();
        let c = t.columns[t.index(5, 5)];
        assert!((c.slope_degrees - 45.0).abs() < 1e-9);
        assert_eq!(c.class, Class::Steep);
    }
    #[test]
    fn one_cell_pit_reads_supported_water_depth() {
        let mut w = fixture();
        w.apply(Command::SetMaterial {
            x: 5,
            y: 1,
            z: 5,
            material: Material::Air,
        });
        w.apply(Command::SetMaterial {
            x: 5,
            y: 0,
            z: 5,
            material: Material::Rock,
        });
        w.apply(Command::AddWater {
            x: 5,
            y: 1,
            z: 5,
            volume_m3: 0.25f64.powi(3),
        });
        let t = Topo::from_world(&w, Options::default()).unwrap();
        let c = t.columns[t.index(5, 5)];
        assert_eq!(c.class, Class::Water);
        assert!((c.water_m - 0.25).abs() < 1e-9);
        assert_eq!(c.ground_m, Some(0.25));
    }
    #[test]
    fn torus_slope_crosses_both_seams() {
        // A 3.5 m wall just past each seam (x 9..12 on every row, z 9..12 on every
        // column); the 1 m slope baseline reaches 2 columns each way at 0.25 m voxels.
        let mut w = fixture();
        for a in 0..12u32 {
            for b in 9..12u32 {
                for (x, z) in [(b, a), (a, b)] {
                    w.apply(Command::SetMaterial {
                        x: x.into(),
                        y: 15,
                        z,
                        material: Material::Rock,
                    });
                }
            }
        }
        let t = Topo::from_world(&w, Options::default()).unwrap();
        // (0, 6) sees the wall only across the x seam; (6, 0) only across the z seam.
        for (x, z) in [(0, 6), (6, 0)] {
            let c = t.columns[t.index(x, z)];
            assert!(c.slope_degrees > 60.0, "({x}, {z}) {}", c.slope_degrees);
            assert_eq!(c.class, Class::Cliff);
        }
        // Mid-map, out of the baseline's reach of either wall: level ground.
        assert_eq!(t.columns[t.index(4, 4)].slope_degrees, 0.0);
    }
    #[test]
    fn arrays_reject_malformed_inputs_and_render_a_small_map() {
        let w = fixture();
        assert!(Topo::from_arrays(w.config(), &[], &[], Options::default()).is_err());
        let t = Topo::from_world(&w, Options::default()).unwrap();
        let im = t.render("PLATE", "HAND MADE", 2).unwrap();
        assert_eq!(im.pixels.len(), im.width as usize * im.height as usize * 3);
        assert!(t.render("PLATE", "HAND MADE", 0).is_err());
    }
}
