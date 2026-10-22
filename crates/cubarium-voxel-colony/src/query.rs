//! **The colony's API shapes** (colony P1 §2.7.3–4; Astra 21): the serde types for
//! `edit({"colony": …})` and the replies to `query("colony")` and `query("colonist", {id})`,
//! frozen here so UI-SHELL's gdscript and SESSION-COLONY's Rust read the same fixture files
//! (`examples/colony_fixtures.rs` writes them from these types).
//!
//! **The drag payload**: `{"colony": {"op": "designate", "kind": …, "box": {"x": [x0, len],
//! "y": [y0, y1], "z": [z0, z1]}, "layer": "top" | "slice", "face": [nx, ny, nz]}}`.
//! - `x` is a canonical wrapped interval, a start (in `0..width`) and a length (≥ 1), so a box
//!   across the seam is one box; `y` and `z` are inclusive bounds;
//! - `layer` is explicit: the top face under the box (`top`), or a slice at the picked height
//!   (`slice`, `y0 == y1`);
//! - `face` is the picked face's normal: where a build goes when it is placed on a face.

use serde::{Deserialize, Serialize};

use crate::buildings::BuildingKind;
use crate::stock::Item;

/// The envelope: `{"colony": <op>}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditEnvelope {
    pub colony: ColonyEdit,
}

/// **A colony edit** (its `op` tag).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ColonyEdit {
    /// A designation from a drag or a click.
    Designate {
        kind: DesignateKind,
        #[serde(rename = "box")]
        bounds: BoxSel,
        layer: Layer,
        face: [i8; 3],
    },
    /// Cancel designation (or blueprint) `id`.
    Cancel { id: u64 },
    /// Place a blueprint of `kind` with its origin at `at` (a cell), on the picked face; a
    /// shelter's walls of `wall` (WALL-MATERIALS: timber, stone or earth; none: the knob
    /// `dig.shelter_wall`).
    Blueprint {
        kind: BuildingKind,
        at: [i64; 3],
        face: [i8; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wall: Option<cubarium_voxel_fauna::settlement::WallMaterial>,
    },
    /// Dev: spawn `n` colonists round `at` (metres).
    Spawn { at: [f64; 3], n: u32 },
    /// Dev: grant an unlock (no research in P1).
    Unlock { what: String },
}

/// What a designate tool orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignateKind {
    Fell,
    Gather,
    Hunt,
    Dig,
    Dump,
}

/// **A box of cells** (module note): `x = [x0, len]` wrapped, `y` and `z` inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxSel {
    pub x: [i64; 2],
    pub y: [i64; 2],
    pub z: [i64; 2],
}

impl BoxSel {
    /// The box from two picked cells `a` and `b` on a ring `width` round: x the shorter way
    /// round from `a` to `b` (so a drag across the seam is one box), y and z their bounds.
    pub fn from_corners(a: [i64; 3], b: [i64; 3], width: i64) -> BoxSel {
        let w = width.max(1);
        let (ax, bx) = (a[0].rem_euclid(w), b[0].rem_euclid(w));
        let fwd = (bx - ax).rem_euclid(w);
        let (x0, len) = if fwd <= w - fwd { (ax, fwd + 1) } else { (bx, w - fwd + 1) };
        BoxSel { x: [x0, len.min(w)], y: [a[1].min(b[1]), a[1].max(b[1])], z: [a[2].min(b[2]), a[2].max(b[2])] }
    }

    /// Every column `(x, z)` in it, x wrapped onto `0..width`, in x-then-z order.
    pub fn columns(&self, width: u32) -> Vec<(u32, u32)> {
        let w = i64::from(width.max(1));
        let len = self.x[1].clamp(0, w);
        let mut out = Vec::new();
        for z in self.z[0].max(0)..=self.z[1] {
            for k in 0..len {
                out.push(((self.x[0] + k).rem_euclid(w) as u32, z as u32));
            }
        }
        out
    }

    /// Its rules: a length of at least one, bounds in order.
    pub fn validate(&self) -> Result<(), String> {
        if self.x[1] < 1 {
            return Err(format!("box x length {} is below 1", self.x[1]));
        }
        if self.y[0] > self.y[1] || self.z[0] > self.z[1] {
            return Err(format!("box bounds out of order: y {:?}, z {:?}", self.y, self.z));
        }
        Ok(())
    }
}

/// Which cells of a box a designation takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// The top face under each column of the box.
    Top,
    /// The cells at the picked height (`y0 == y1`).
    Slice,
}

/// The reply to an edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditReply {
    pub ok: bool,
    /// The new record's id (a designation, a blueprint, the first colonist).
    pub id: Option<u64>,
    /// How many records it made (cells designated, colonists spawned).
    pub count: u32,
    pub error: Option<String>,
}

/// A stock as the UI shows it: its item and item units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StockRow {
    pub id: u64,
    pub item: Item,
    pub items: f64,
}

/// One colonist in `query("colony")`, and the head of `query("colonist", {id})`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonistRow {
    pub id: u64,
    /// Its job kind and phase (`crate::jobs::JobKind::name`, `Phase::name`).
    pub job: String,
    pub phase: String,
    /// Why its job stopped, if it did (`Blocked::name`).
    pub blocked: Option<String>,
    pub carry: Option<StockRow>,
    pub hunger: f64,
    pub rest: f64,
    pub fear: f64,
    /// Metres.
    pub at: [f64; 3],
}

/// One designation in `query("colony")`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesignationRow {
    pub id: u64,
    pub kind: String,
    pub status: String,
    /// The colonist working it.
    pub by: Option<u64>,
    pub cells: u32,
    pub blocked: Option<String>,
}

/// One store in `query("colony")`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoreRow {
    pub id: u64,
    pub building: u64,
    pub capacity: f64,
    pub held_items: f64,
    pub lots: Vec<StockRow>,
}

/// The terrain queue in `query("colony")`: ops and cells waiting to commit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backlog {
    pub ops: u32,
    pub next_flush_tick: u64,
}

/// **`query("colony")`'s reply.**
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonyReply {
    pub colonists: Vec<ColonistRow>,
    pub designations: Vec<DesignationRow>,
    pub stores: Vec<StoreRow>,
    pub loose: Vec<StockRow>,
    pub backlog: Backlog,
}

/// **`query("colonist", {id})`'s reply**: the row, its job's fields and its last receipts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonistReply {
    pub colonist: ColonistRow,
    pub designation: Option<u64>,
    pub target: Option<String>,
    pub dest: Option<String>,
    pub op: Option<u64>,
    pub progress: f64,
}
