//! **Map editor checkpoint 3: terrain brushes, undo and the heightmap**
//! (`design/handoffs/map-editor-3-contract-2026-10-24.md` §1, §2.2–§2.4, §3).
//!
//! - **A brush step** (`sculpt`, `paint`) runs at a loop command point, one `map_edit` message,
//!   never split: footprint, the stroke's owed cells, the fade when the brushes fade water,
//!   one [`World::apply_batch_logged`], the life the changed cells touch (removed or carried
//!   through MAP-HAND's seam), the books, the rows, the revisions. Its cells go into the
//!   stroke's open undo transaction.
//! - **Undo and redo** apply a transaction backwards or forwards: terrain through the same
//!   logged batch (so water is carried, not reset), life through MAP-HAND's seam, pours and
//!   inputs through the water's own verbs. More than `undo_chunk_cells` cells make it a map
//!   operation applied one chunk a loop pass ([`Loop::map_sculpt_poll`]), which `cancel()`
//!   cannot stop, replying when the last chunk lands.
//! - **The heightmap** (`Editor.heights`): every column's top, rebuilt whole when `t` moved
//!   by something else and patched by each step; read by the binding without waiting.
use super::map_hand::{self, Cause};
use super::map_session::{Editor, lock};
use super::map_undo::{TerrainChange, Txn, WaterChange};
use super::*;
use crate::session::map_water::{LastAction, Stage};
use cubarium_voxel::sculpt::{self, Falloff, Footprint, SculptConfig, SculptKind, unpack_material};
use cubarium_voxel::{Books, CellChange, CellEdit, Command};
use cubarium_voxel_sim::found::checks::{CheckRow, Group, Tier};
use cubarium_voxel_sim::found::intent::{AnimalAt, Entry};
use cubarium_voxel_sim::found::terrain_life::{self, RuntimeRef};
use cubarium_voxel::Material;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

/// The `map_edit` ops this module answers.
pub(crate) const OPS: [&str; 6] = ["sculpt", "paint", "stroke_end", "undo", "redo", "brush_water"];

/// The stroke a brush is in: its owed cells and painted columns.
pub(crate) struct Stroke {
    id: i64,
    /// `raise`, `lower`, `flatten`, `smooth`, `paint soil`, `paint rock`.
    label: String,
    kind: &'static str,
    steps: u64,
    cells_changed: usize,
    /// Whether a step has opened the stroke's undo transaction. Until one does (every step
    /// so far owed less than a whole cell), the stroke goes on with no transaction open.
    opened: bool,
    residual: FxHashMap<(u32, u32), f32>,
    painted: FxHashSet<(u32, u32)>,
    target_y: Option<u32>,
}

/// An undo or redo in flight one chunk a pass (contract §3.5).
pub(crate) struct Chunk {
    undo: bool,
    txn: Txn,
    edits: Vec<CellEdit>,
    next: usize,
    changes: Vec<CellChange>,
    wet_cells: usize,
    before: Option<Books>,
    reply: Sender<Result<Value, String>>,
}

/// **The brushes' session state** (`Editor.sculpt`).
pub(crate) struct EditorSculpt {
    pub(crate) config: SculptConfig,
    /// The `brush_water` switch: live water (true) or fade (false). Starts at the row.
    pub(crate) live: bool,
    pub(crate) stroke: Option<Stroke>,
    /// Water the brushes faded since the last Rebuild or Add water, m³.
    pub(crate) faded_m3: f64,
    /// When the open transaction last grew (a brush step, a hose or drain send).
    pub(crate) last_step: Option<Instant>,
    pub(crate) chunk: Option<Box<Chunk>>,
}

impl Default for EditorSculpt {
    fn default() -> Self {
        let config = SculptConfig::default();
        Self { live: config.brush_water_live, config, stroke: None, faded_m3: 0.0, last_step: None, chunk: None }
    }
}

/// **The editor map's heightmap** (`Editor.heights`): the top solid row per column, `z·width + x`,
/// `u16::MAX` for a column with no solid. `t` is the terrain revision it was last made at.
#[derive(Default)]
pub(crate) struct Heights {
    pub(crate) t: Option<u64>,
    pub(crate) width: u32,
    pub(crate) depth: u32,
    pub(crate) height: u32,
    pub(crate) top: Vec<u16>,
}

impl Heights {
    fn top_of(world: &World, x: u32, z: u32) -> u16 {
        world.view().surface_y(i64::from(x), z).map_or(u16::MAX, |y| y as u16)
    }

    /// Every column again.
    pub(crate) fn rebuild(&mut self, world: &World, t: u64) {
        let c = world.config();
        self.width = c.width;
        self.depth = c.depth;
        self.height = c.height;
        self.top.clear();
        self.top.reserve(c.width as usize * c.depth as usize);
        for z in 0..c.depth {
            for x in 0..c.width {
                self.top.push(Self::top_of(world, x, z));
            }
        }
        self.t = Some(t);
    }

    /// The columns a step or an undo changed; `t` follows only when it was current.
    fn patch(&mut self, world: &World, columns: impl IntoIterator<Item = (u32, u32)>, was_t: u64, t: u64) {
        let c = world.config();
        if self.t != Some(was_t) || (self.width, self.depth) != (c.width, c.depth) {
            return; // rebuilt whole at the next pass
        }
        for (x, z) in columns {
            self.top[(z * c.width + x) as usize] = Self::top_of(world, x, z);
        }
        self.t = Some(t);
    }
}

/// `map_heightmap()` (contract §2.2): `top` as little-endian `u16` per column.
pub struct Heightmap {
    pub t: u64,
    pub width: u32,
    pub depth: u32,
    pub height: u32,
    pub top: Vec<u8>,
}

fn brush(why: impl std::fmt::Display) -> String {
    format!("map_brush: {why}")
}

/// Whether brushes, undo and redo must wait (contract §2.2's widened busy rule).
fn busy(e: &Editor) -> bool {
    e.water.busy.is_some() || (e.state == "working" && e.op != "save") || e.sculpt.chunk.is_some()
}

/// The display name of an entry's code: the field guide's, never a code id.
fn display(code: &str) -> &'static str {
    crate::guide::display_name(code).unwrap_or("unnamed")
}

/// `Removed` (contract §2.2).
fn removed_value(e: &Entry) -> Value {
    let at = match e {
        Entry::Animal(a) => match a.at {
            AnimalAt::Face(f) => json!(f),
            AnimalAt::Aloft(p) => json!(p),
        },
        _ => e.face().map_or(Value::Null, |f| json!(f)),
    };
    json!({"id": e.id(), "kind": e.kind(), "code": e.code(), "display": display(e.code()), "at": at})
}

fn row(check: &str, group: Group, message: String) -> CheckRow {
    CheckRow { tier: Tier::Quick, check: check.into(), group, message, at: None, subject: None }
}

fn row_value(r: &CheckRow) -> Value {
    json!({"tier": r.tier.name(), "check": r.check, "group": r.group.name(), "message": r.message})
}

/// Close the open transaction (and the brush's stroke with it). Its id when kept, and how many
/// old transactions the budget evicted.
pub(crate) fn close_open(e: &mut Editor) -> (Option<u64>, usize) {
    e.sculpt.stroke = None;
    let cfg = e.sculpt.config.clone();
    let id = e.undo.close(&cfg);
    (id, e.undo.take_trimmed())
}

/// **A hose or drain send's pours, into its stroke's transaction** (contract §1.4): sends with
/// the same `stroke` group; a send with none is a transaction of its own.
pub(crate) fn record_pours(e: &mut Editor, stroke: Option<i64>, op: &str, cells: &[([u32; 3], f64)], sign: f64) -> usize {
    match stroke {
        Some(s) => {
            if e.undo.open().is_some_and(|t| t.stroke != Some(s) || t.label != op) {
                close_open(e);
            }
            e.undo.open_or_extend(Some(s), op).add_pours(cells, sign);
            e.sculpt.last_step = Some(Instant::now());
            e.undo.take_trimmed()
        }
        None => {
            let mut txn = Txn::new(op, None);
            txn.add_pours(cells, sign);
            e.undo.record(txn);
            e.undo.take_trimmed()
        }
    }
}

/// A water input's undo record: the spec that puts it back and the one that made it.
pub(crate) fn record_input(e: &mut Editor, op: &str, before: Value, after: Value) -> usize {
    let mut txn = Txn::new(op, None);
    txn.water = Some(WaterChange::Input { op: op.into(), before, after });
    e.undo.record(txn);
    e.undo.take_trimmed()
}

/// The `[x, y, z]` samples, normalised to columns (contract §1.2 step 1): `x` wraps, `z` wraps
/// on a torus and is dropped past a ring's wall; the latest `max` kept.
fn samples(cmd: &Value, wrap: cubarium_voxel::Wrap, max: usize) -> Result<Vec<(u32, u32)>, String> {
    let list = cmd.get("samples").and_then(Value::as_array).ok_or_else(|| brush("`samples` must be a list of [x, y, z]"))?;
    let mut out = Vec::new();
    for s in list.iter().skip(list.len().saturating_sub(max)) {
        let a = s.as_array().filter(|a| a.len() == 3).ok_or_else(|| brush("a sample must be [x, y, z]"))?;
        let n = |v: &Value| v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.floor() as i64));
        let (Some(x), Some(_), Some(z)) = (n(&a[0]), n(&a[1]), n(&a[2])) else {
            return Err(brush("a sample's coordinates must be numbers"));
        };
        if let Some(col) = wrap.col(x, z)
            && !out.contains(&col)
        {
            out.push(col);
        }
    }
    if out.is_empty() {
        return Err(brush("no sample inside the world"));
    }
    Ok(out)
}

/// What a brush message asks for.
struct Spec {
    label: String,
    kind: &'static str,
    sculpt: Option<SculptKind>,
    paint: Option<(Material, u32)>,
    stroke: i64,
    samples: Vec<(u32, u32)>,
    radius: u32,
    rate: f32,
    falloff: Falloff,
    dt_s: f32,
    target_y: Option<u32>,
    end: bool,
}

fn number(cmd: &Value, key: &str, default: f32) -> Result<f32, String> {
    match cmd.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|d| d.is_finite() && *d >= 0.0)
            .map(|d| d as f32)
            .ok_or_else(|| brush(format!("`{key}` must be a non-negative number"))),
    }
}

fn spec(op: &str, cmd: &Value, cfg: &SculptConfig, world: &World) -> Result<Spec, String> {
    let c = world.config();
    let stroke = cmd.get("stroke").and_then(Value::as_i64).ok_or_else(|| brush("`stroke` must be an integer"))?;
    let radius = cmd.get("radius").and_then(Value::as_u64).ok_or_else(|| brush("`radius` must be a non-negative integer"))?;
    if radius > u64::from(cfg.radius_max) {
        return Err(format!("map_brush_size: radius {radius} is above the largest brush, {}", cfg.radius_max));
    }
    let samples = samples(cmd, c.wrap(), cfg.max_samples_per_step.max(1))?;
    let end = cmd.get("end").and_then(Value::as_bool).unwrap_or(false);
    let mut out = Spec {
        label: String::new(),
        kind: "",
        sculpt: None,
        paint: None,
        stroke,
        samples,
        radius: radius as u32,
        rate: 0.0,
        falloff: Falloff::Flat,
        dt_s: 0.0,
        target_y: None,
        end,
    };
    if op == "sculpt" {
        let k = cmd.get("kind").and_then(Value::as_str).ok_or_else(|| brush("`kind` must be raise, lower, flatten or smooth"))?;
        out.target_y = match cmd.get("target_y") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_i64() {
                Some(y) if (0..i64::from(c.height)).contains(&y) => Some(y as u32),
                _ => return Err(brush(format!("target_y {v} is outside the world"))),
            },
        };
        let kind = match k {
            "raise" => SculptKind::Raise,
            "lower" => SculptKind::Lower,
            "flatten" => SculptKind::Flatten { target_y: out.target_y.unwrap_or(0) },
            "smooth" => SculptKind::Smooth,
            other => return Err(brush(format!("unknown kind `{other}`"))),
        };
        out.sculpt = Some(kind);
        out.label = k.to_owned();
        out.kind = kind.name();
        out.rate = number(cmd, "strength", cfg.strength_cells_s)?;
        out.dt_s = number(cmd, "dt_s", 0.0)?;
        out.falloff = match cmd.get("falloff").and_then(Value::as_str) {
            None => Falloff::Smooth,
            Some(f) => Falloff::parse(f).ok_or_else(|| brush(format!("unknown falloff `{f}`")))?,
        };
    } else {
        let m = cmd.get("material").and_then(Value::as_str).ok_or_else(|| brush("`material` must be soil or rock"))?;
        let material = match m {
            "soil" => Material::Soil,
            "rock" => Material::Rock,
            other => return Err(brush(format!("unknown material `{other}`"))),
        };
        let depth = cmd.get("depth").and_then(Value::as_u64).ok_or_else(|| brush("`depth` must be a positive integer"))?;
        if depth == 0 || depth > u64::from(cfg.paint_depth_max) {
            return Err(brush(format!("depth {depth} is outside 1..={}", cfg.paint_depth_max)));
        }
        out.paint = Some((material, depth as u32));
        out.label = format!("paint {m}");
        out.kind = if material == Material::Soil { "paint soil" } else { "paint rock" };
    }
    Ok(out)
}

/// The footprint's columns and a ring of `margin` round them (the fade's columns).
fn with_margin(wrap: cubarium_voxel::Wrap, fp: &Footprint, margin: u32) -> Vec<(u32, u32)> {
    let cols: Vec<(u32, u32)> = fp.columns.iter().map(|&(x, z, _)| (x, z)).collect();
    if margin == 0 {
        return cols;
    }
    sculpt::footprint(wrap, &cols, margin, Falloff::Flat).columns.into_iter().map(|(x, z, _)| (x, z)).collect()
}

impl Loop {
    /// One checkpoint 3 brush or undo op at this command point. `undo` and `redo` reply through
    /// [`Loop::map_edit_reply`]; called here they answer only when they need no chunks.
    pub(crate) fn sculpt_edit(&mut self, op: &str, cmd: &Value) -> Result<Value, String> {
        match op {
            "sculpt" | "paint" => self.brush_step(op, cmd),
            "stroke_end" => {
                let stroke = cmd.get("stroke").and_then(Value::as_i64).ok_or_else(|| brush("`stroke` must be an integer"))?;
                let editor = self.shared.editor.clone();
                let mut e = lock(&editor);
                if e.current.is_none() {
                    return Err("map_none: no editor map is installed".into());
                }
                let ours = e.undo.open().is_some_and(|t| t.stroke == Some(stroke));
                let (txn, trimmed) = if ours { close_open(&mut e) } else { (None, 0) };
                // A stroke that changed nothing opened no transaction: it ends here too.
                if e.sculpt.stroke.as_ref().is_some_and(|st| st.id == stroke) {
                    e.sculpt.stroke = None;
                }
                drop(e);
                self.trimmed_notice(trimmed);
                Ok(json!({"ok": true, "txn": txn}))
            }
            "brush_water" => {
                let mode = cmd.get("mode").and_then(Value::as_str).ok_or_else(|| brush("`mode` must be live or fade"))?;
                let live = match mode {
                    "live" => true,
                    "fade" => false,
                    other => return Err(brush(format!("unknown water mode `{other}`"))),
                };
                let mut e = lock(&self.shared.editor);
                if e.current.is_none() {
                    return Err("map_none: no editor map is installed".into());
                }
                e.sculpt.live = live;
                Ok(json!({"ok": true, "mode": mode}))
            }
            "undo" | "redo" => {
                let (tx, rx) = mpsc::channel();
                self.undo_op(op == "undo", tx);
                rx.try_recv().unwrap_or_else(|_| Err("map_busy: the undo is working; its reply follows".into()))
            }
            other => Err(format!("map_op: unknown map_edit op `{other}`")),
        }
    }

    /// `map_edit` with its reply sent by the loop: at once, or (a chunked undo or redo) when
    /// its last chunk lands.
    pub(crate) fn map_edit_reply(&mut self, cmd: &Value, reply: Sender<Result<Value, String>>) {
        match cmd.get("op").and_then(Value::as_str) {
            Some(op @ ("undo" | "redo")) => self.undo_op(op == "undo", reply),
            _ => {
                let _ = reply.send(self.map_edit(cmd));
            }
        }
    }

    /// **A water op, recorded for undo** (contract §3.1): a water input that changed something
    /// (`w` moved) is one `Input` transaction holding the spec that puts it back; the hose and
    /// drain record their own pours ([`record_pours`]).
    pub(crate) fn water_edit_undoable(&mut self, op: &str, cmd: &Value) -> Result<Value, String> {
        let input = matches!(op, "spring" | "outlet" | "water_table" | "lake_level" | "raised_lake");
        let before = if input { self.input_before(op, cmd) } else { None };
        let w = lock(&self.shared.editor).revisions.w;
        let out = self.water_edit(op, cmd)?;
        if let Some(before) = before {
            let mut e = lock(&self.shared.editor);
            if e.revisions.w != w {
                let trimmed = record_input(&mut e, op, before, cmd.clone());
                drop(e);
                self.trimmed_notice(trimmed);
            }
        }
        Ok(out)
    }

    /// The `map_edit` spec that would put a water input back as it stands now.
    fn input_before(&self, op: &str, cmd: &Value) -> Option<Value> {
        let r = self.run.as_ref().filter(|r| r.editor)?;
        let world = r.sim.world();
        let e = lock(&self.shared.editor);
        let meta = &e.current.as_ref()?.meta;
        Some(match op {
            "spring" => json!({"op": "spring", "at": world.spring_cell().map(|c| [c.0, c.1, c.2]),
                "rate_m3_s": world.config().reentry_m3_per_s, "supply": world.spring_supply().name()}),
            "outlet" => json!({"op": "outlet", "open": world.outlet_open()}),
            "water_table" => json!({"op": "water_table", "head_m": meta.resolved_config.initial_aquifer_head_m}),
            "lake_level" => json!({"op": "lake_level", "y": meta.declarations.lake_datum_y}),
            "raised_lake" => match cmd.get("action").and_then(Value::as_str) {
                Some("add") => json!({"op": "raised_lake", "action": "remove", "at": cmd.get("at")}),
                Some("remove") => {
                    let at: [i64; 3] = serde_json::from_value(cmd.get("at")?.clone()).ok()?;
                    let c = world.config();
                    let at = [c.wrap().x(at[0]), u32::try_from(at[1]).ok()?, c.wrap().z(at[2])?];
                    let l = meta.resolved_config.raised_lakes.iter().find(|l| l.at == at)?;
                    json!({"op": "raised_lake", "action": "add", "at": l.at, "level_y": l.level_y,
                        "sealed": l.sealed, "feed_m3_per_s": l.feed_m3_per_s})
                }
                _ => return None,
            },
            _ => return None,
        })
    }

    fn trimmed_notice(&self, n: usize) {
        if n > 0 {
            self.notice(Notice::say("map_undo", format!("trimmed: {n} oldest edits dropped to stay under the undo budget")));
        }
    }

    /// The editor world was moved by an edit: the feed, the observer and the hook follow.
    pub(crate) fn editor_moved(&mut self) {
        if let Some(r) = self.run.as_mut() {
            r.moved = true;
            r.observer.request();
        }
        self.hook_moved = true;
    }

    /// **One brush step** (contract §1.2, §2).
    fn brush_step(&mut self, op: &str, cmd: &Value) -> Result<Value, String> {
        let editor = self.shared.editor.clone();
        let mut e = lock(&editor);
        if e.current.is_none() {
            return Err("map_none: no editor map is installed".into());
        }
        if busy(&e) {
            return Err("map_busy: another map operation is working".into());
        }
        let Some(r) = self.run.as_mut().filter(|r| r.editor) else {
            return Err("map_none: no editor map is installed".into());
        };
        let cfg = e.sculpt.config.clone();
        let mut s = spec(op, cmd, &cfg, r.sim.world())?;
        let wrap = r.sim.world().config().wrap();
        let fp = sculpt::footprint(wrap, &s.samples, s.radius, s.falloff);
        if fp.len() > cfg.max_columns_per_step {
            return Err(format!(
                "map_brush_size: the step covers {} columns, above {}",
                fp.len(),
                cfg.max_columns_per_step
            ));
        }
        // The stroke (contract §1.4): another stroke, or another tool, closes the open one. A
        // stroke whose steps have changed nothing yet has no transaction open, and keeps its
        // owed fractions: fast small steps add up to whole cells (strength × held time).
        let same = e.sculpt.stroke.as_ref().is_some_and(|st| {
            st.id == s.stroke
                && st.label == s.label
                && match e.undo.open() {
                    Some(t) => t.stroke == Some(s.stroke),
                    None => !st.opened,
                }
        });
        let mut trimmed = 0;
        if !same {
            if e.undo.open().is_some() {
                trimmed += close_open(&mut e).1;
            }
            let target_y = match s.sculpt {
                Some(SculptKind::Flatten { .. }) => {
                    s.target_y.or_else(|| r.sim.world().view().surface_y(i64::from(s.samples[0].0), s.samples[0].1))
                }
                _ => None,
            };
            e.sculpt.stroke = Some(Stroke {
                id: s.stroke,
                label: s.label.clone(),
                kind: s.kind,
                steps: 0,
                cells_changed: 0,
                opened: false,
                residual: FxHashMap::default(),
                painted: FxHashSet::default(),
                target_y,
            });
        }
        let stroke = e.sculpt.stroke.as_mut().expect("stroke set");
        if let Some(SculptKind::Flatten { target_y }) = &mut s.sculpt {
            *target_y = stroke.target_y.unwrap_or(0);
        }
        let world = r.sim.world();
        let plan = match (s.sculpt, s.paint) {
            (Some(kind), _) => {
                let dt = s.dt_s.min(cfg.max_dt_s);
                for &(x, z, w) in &fp.columns {
                    *stroke.residual.entry((x, z)).or_insert(0.0) += w * s.rate * dt;
                }
                sculpt::sculpt_edits(world, &fp, kind, &mut stroke.residual, &cfg)
            }
            (None, Some((material, depth))) => sculpt::paint_edits(world, &fp, material, depth, &mut stroke.painted),
            (None, None) => unreachable!("a brush spec is a sculpt or a paint"),
        };
        let stage = e.water.stage;
        let wet_world = stage.steps();
        let live = e.sculpt.live;
        let c = world.config().clone();
        let view = world.view();
        let wet_cells = plan
            .edits
            .iter()
            .filter(|ed| {
                let i = c.index(ed.x, ed.y, ed.z);
                !view.material[i].is_solid() && view.free[i] > 0.0
            })
            .count();
        let mut before: Option<Books> = None;
        let mut faded = 0.0;
        let world = r.sim.world_mut();
        let displaced_was = world.view().ledger.displaced_out;
        // The books' closure (a whole-world read, ~10 ms at 512²) only where water is moved:
        // a step on wet cells, or any fade. A dry step on a wet map carries only pore water,
        // which `set_material` moves with its cell; what it cannot place shows in the
        // ledger's `displaced_out`, read either way.
        if !plan.edits.is_empty() && wet_world && (wet_cells > 0 || !live) {
            before = Some(world.books());
            if !live {
                faded = world.fade_water(&with_margin(wrap, &fp, cfg.fade_margin_cells));
            }
        }
        let (committed, changes) = world.apply_batch_logged(&plan.edits);
        // Life on the changed cells (§2.3): dens flagged, the rest carried (if on) or removed.
        let hits = {
            let (w, flora, fauna) = r.sim.layers();
            terrain_life::life_on_cells(w, flora, fauna, &changes)
        };
        let mut rows: Vec<CheckRow> = Vec::new();
        let (dens, rest): (Vec<RuntimeRef>, Vec<RuntimeRef>) = hits.into_iter().partition(|h| matches!(h, RuntimeRef::Den(_)));
        for d in &dens {
            let id = e.life.editor_id(d);
            let RuntimeRef::Den(pack) = d else { continue };
            let Some(id) = id else { continue };
            let who = r.sim.fauna().view().animal(*pack).and_then(|a| a.founder)
                .map_or("pack", |f| display(f.name()));
            let mut r = row("den_ground", Group::Errors, format!("the brush changed the ground under the {who} den; designate it again"));
            r.subject = Some(cubarium_voxel_sim::found::checks::Subject { editor_id: Some(id), ..Default::default() });
            rows.push(r);
        }
        let (carried, rest) = if cfg.carry_life && s.sculpt.is_some() && !rest.is_empty() {
            map_hand::carry_on_shift(&mut e, &mut r.sim, &plan.shifts, &rest)
        } else {
            (Vec::new(), rest)
        };
        let ids: Vec<u64> = rest.iter().filter_map(|h| e.life.editor_id(h)).collect();
        let removed = if ids.is_empty() { Vec::new() } else { map_hand::remove_entries(&mut e, &mut r.sim, &ids, Cause::Edit) };
        let after = before.map(|_| r.sim.world().books());
        let displaced = r.sim.world().view().ledger.displaced_out - displaced_was;
        // The step's undo record.
        let changed = !changes.is_empty();
        let touched = changed || !removed.is_empty() || faded > 0.0;
        let mut txn_removed: Vec<Entry> = Vec::new();
        let txn_id = if touched {
            let snapshot_at = cfg.undo_snapshot_cells;
            let txn = e.undo.open_or_extend(Some(s.stroke), &s.label);
            txn.add_cells(&changes);
            if !removed.is_empty() {
                txn.life_mut().removed.extend(removed.iter().cloned());
                // The stroke's whole list so far: its one removed-by-edits row covers every step.
                txn_removed = txn.life_mut().removed.clone();
            }
            txn.faded_m3 += faded;
            if matches!(txn.terrain, Some(TerrainChange::Cells(ref m)) if m.len() > snapshot_at) {
                txn.to_snapshot(&r.sim.world().view().material);
            }
            Some(txn.id)
        } else {
            e.undo.open().filter(|t| t.stroke == Some(s.stroke)).map(|t| t.id)
        };
        // Revisions (§1.2 step 7).
        let was_t = e.revisions.t;
        if changed {
            e.revisions.t += 1;
        }
        if (changed && wet_cells > 0) || faded > 0.0 {
            e.revisions.water += 1;
        }
        if !removed.is_empty() || !carried.is_empty() {
            e.revisions.p += 1;
        }
        if touched {
            e.dirty = true;
        }
        if faded > 0.0 {
            e.sculpt.faded_m3 += faded;
            e.water.stage = Stage::Stale;
            if !e.water.stale_why.contains(&"faded") {
                e.water.stale_why.push("faded");
            }
        }
        let t = e.revisions.t;
        let cols: Vec<(u32, u32)> = plan.shifts.iter().map(|sh| (sh.x, sh.z)).collect();
        e.heights.patch(r.sim.world(), cols, was_t, t);
        let step = {
            let st = e.sculpt.stroke.as_mut().expect("stroke set");
            st.steps += 1;
            st.cells_changed += committed.changed;
            st.opened |= touched;
            st.steps
        };
        e.sculpt.last_step = Some(Instant::now());
        // Books and rows (§5).
        let last = match (before, after) {
            (Some(b), Some(a)) => Some(LastAction {
                action: if live { op.to_owned() } else { "fade".to_owned() },
                before_m3: b.total_m3,
                authored_m3: -faded,
                after_m3: a.total_m3,
            }),
            _ => None,
        };
        if !removed.is_empty() {
            let n = |k: &str| removed.iter().filter(|r| r.kind() == k).count();
            rows.push(row(
                "removed_by_edit",
                Group::Removed,
                format!(
                    "the brush removed {} plants, {} animals, {} cover patches, {} other entries",
                    n("plant"),
                    n("animal"),
                    n("cover"),
                    removed.len() - n("plant") - n("animal") - n("cover")
                ),
            ));
        }
        if displaced > 0.0 {
            rows.push(row(
                "displaced_out",
                Group::Errors,
                format!("the brush pushed {displaced:.3} m³ of water out of the world (no void within reach)"),
            ));
        }
        if let Some(l) = &last
            && l.value()["closed"] != true
        {
            rows.push(row(
                "books",
                Group::Errors,
                format!("the books did not close on the brush: {:.6} m³ unaccounted", l.after_m3 - l.before_m3 - l.authored_m3),
            ));
        }
        let rev = e.revisions;
        let tick = r.sim.world().tick();
        if faded > 0.0 {
            let total = e.sculpt.faded_m3;
            let faded_row =
                row("water_faded", Group::Expectations, format!("brushes faded {total:.1} m³ of water; Rebuild water to restore it"));
            e.checks.set_op_rows("water_faded", vec![faded_row.clone()], rev, tick);
            rows.push(faded_row);
        }
        // Removed life keeps one row per transaction in MAP-HAND's bounded list (contract §4.4),
        // so a later step or edit doesn't replace another transaction's row.
        if let Some(id) = txn_id
            && !removed.is_empty()
        {
            map_hand::removed_row(&mut e, &r.sim, id, &txn_removed);
        }
        for check in ["den_ground", "displaced_out", "books"] {
            let mine: Vec<CheckRow> = rows.iter().filter(|r| r.check == check).cloned().collect();
            if !mine.is_empty() {
                e.checks.set_op_rows(check, mine, rev, tick);
            }
        }
        let carried_value: Vec<Value> =
            carried.iter().map(|c| json!({"id": c.id, "kind": c.kind, "from": c.from, "to": c.to})).collect();
        let mut value = json!({
            "ok": true, "stroke": s.stroke, "step": step, "txn": txn_id,
            "changed": {"cells": committed.changed, "columns": plan.shifts.len().max(
                changes.iter().map(|ch| { let (x, _, z) = c.coords(ch.cell as usize); (x, z) }).collect::<FxHashSet<_>>().len())},
            "skipped": {"built": plan.skipped.built, "bedrock": plan.skipped.bedrock,
                "ceiling": plan.skipped.ceiling, "floor": plan.skipped.floor},
            "removed": removed.iter().map(removed_value).collect::<Vec<_>>(),
            "water": {"mode": if live { "live" } else { "fade" }, "wet_cells": wet_cells, "faded_m3": faded,
                "displaced_m3": displaced, "last": last.as_ref().map(LastAction::value)},
            "rows": rows.iter().map(row_value).collect::<Vec<_>>(),
        });
        if op == "sculpt" {
            value["carried"] = json!(carried_value);
        }
        if s.end {
            trimmed += close_open(&mut e).1;
        }
        trimmed += e.undo.take_trimmed();
        drop(e);
        if touched {
            self.editor_moved();
        }
        if last.is_some() {
            self.refresh_water_with(last, false, after);
        }
        self.trimmed_notice(trimmed);
        Ok(value)
    }

    /// **Undo or redo the top transaction** (contract §3.4): at once, or chunked.
    fn undo_op(&mut self, undo: bool, reply: Sender<Result<Value, String>>) {
        let editor = self.shared.editor.clone();
        let mut e = lock(&editor);
        fn refuse(e: std::sync::MutexGuard<'_, Editor>, reply: Sender<Result<Value, String>>, error: String) {
            drop(e);
            let _ = reply.send(Err(error));
        }
        if e.current.is_none() {
            return refuse(e, reply, "map_none: no editor map is installed".into());
        }
        if busy(&e) {
            return refuse(e, reply, "map_busy: another map operation is working".into());
        }
        let Some(r) = self.run.as_mut().filter(|r| r.editor) else {
            return refuse(e, reply, "map_none: no editor map is installed".into());
        };
        let (_, trimmed) = close_open(&mut e);
        let txn = if undo { e.undo.pop_undo() } else { e.undo.pop_redo() };
        let Some(mut txn) = txn else {
            drop(e);
            self.trimmed_notice(trimmed);
            let _ = reply.send(Err(if undo {
                "map_nothing_to_undo: there is nothing to undo".into()
            } else {
                "map_nothing_to_redo: there is nothing to redo".into()
            }));
            return;
        };
        // The terrain's cells, each to its `was` (undo) or `now` (redo).
        let world = r.sim.world();
        let c = world.config().clone();
        let edits: Result<Vec<CellEdit>, String> = match &mut txn.terrain {
            None => Ok(Vec::new()),
            Some(TerrainChange::Cells(m)) => {
                let mut cells: Vec<(&u32, &(Material, Material))> = m.iter().collect();
                cells.sort_by_key(|(cell, _)| **cell);
                Ok(cells
                    .into_iter()
                    .map(|(&cell, &(was, now))| {
                        let (x, y, z) = c.coords(cell as usize);
                        CellEdit { x: i64::from(x), y, z, material: if undo { was } else { now } }
                    })
                    .collect())
            }
            Some(TerrainChange::Snapshot { before, after, .. }) => {
                let current = world.view().material;
                if undo {
                    // What a redo comes back to: the grid as the undo finds it.
                    *after = sculpt::pack_material(current).into();
                }
                let target = if undo { before.clone() } else { after.clone() };
                unpack_material(&target, current.len()).map(|target| {
                    target
                        .iter()
                        .enumerate()
                        .filter(|(i, m)| current[*i] != **m)
                        .map(|(i, &m)| {
                            let (x, y, z) = c.coords(i);
                            CellEdit { x: i64::from(x), y, z, material: m }
                        })
                        .collect()
                })
            }
        };
        let edits = match edits {
            Ok(edits) => edits,
            Err(why) => {
                // Put it back where it was: nothing was applied.
                if undo { e.undo.push_undone_back(txn) } else { e.undo.push_redo(txn) }
                return refuse(e, reply, format!("map_undo: {why}"));
            }
        };
        let view = world.view();
        let wet_cells = edits
            .iter()
            .filter(|ed| {
                let i = c.index(ed.x, ed.y, ed.z);
                !view.material[i].is_solid() && view.free[i] > 0.0
            })
            .count();
        let before = (e.water.stage.steps() && (!edits.is_empty() || txn.water.is_some())).then(|| world.books());
        let chunk = Box::new(Chunk { undo, txn, edits, next: 0, changes: Vec::new(), wet_cells, before, reply });
        if chunk.edits.len() > e.sculpt.config.undo_chunk_cells.max(1) {
            // A map operation (contract §3.5): committing from the start, so cancel() does nothing.
            e.state = "working";
            e.op = if undo { "undo".into() } else { "redo".into() };
            e.progress = 0.0;
            e.label = if undo { "Undoing".into() } else { "Redoing".into() };
            e.error = None;
            e.committing = true;
            e.sculpt.chunk = Some(chunk);
            drop(e);
            self.trimmed_notice(trimmed);
            return;
        }
        drop(e);
        let mut chunk = chunk;
        let edits = std::mem::take(&mut chunk.edits);
        if let Some(r) = self.run.as_mut() {
            let (_, changes) = r.sim.world_mut().apply_batch_logged(&edits);
            chunk.changes = changes;
        }
        self.trimmed_notice(trimmed);
        self.finish_replay(*chunk);
    }

    /// **The command point's brush work** (called beside [`Loop::map_life_poll`]): the
    /// heightmap when `t` moved under it, the idle stroke's close, and one chunk of a chunked
    /// undo.
    pub(crate) fn map_sculpt_poll(&mut self) {
        let Some(r) = self.run.as_mut().filter(|r| r.editor) else { return };
        let editor = self.shared.editor.clone();
        let mut e = lock(&editor);
        if e.current.is_none() {
            return;
        }
        let t = e.revisions.t;
        if e.heights.t != Some(t) {
            e.heights.rebuild(r.sim.world(), t);
        }
        let mut trimmed = 0;
        let idle = Duration::from_millis(e.sculpt.config.stroke_idle_ms);
        if e.sculpt.chunk.is_none() && e.undo.open().is_some() && e.sculpt.last_step.is_none_or(|at| at.elapsed() >= idle) {
            trimmed += close_open(&mut e).1;
        }
        let Some(mut chunk) = e.sculpt.chunk.take() else {
            drop(e);
            self.trimmed_notice(trimmed);
            return;
        };
        let n = e.sculpt.config.undo_chunk_cells.max(1);
        let end = (chunk.next + n).min(chunk.edits.len());
        let (_, changes) = r.sim.world_mut().apply_batch_logged(&chunk.edits[chunk.next..end]);
        chunk.changes.extend(changes);
        chunk.next = end;
        e.progress = end as f64 / chunk.edits.len().max(1) as f64;
        if end < chunk.edits.len() {
            e.sculpt.chunk = Some(chunk);
            drop(e);
            self.editor_moved();
            return;
        }
        drop(e);
        self.trimmed_notice(trimmed);
        chunk.edits.clear();
        self.finish_replay(*chunk);
        let mut e = lock(&editor);
        e.state = "ready";
        e.progress = 1.0;
        e.label = "Ready".into();
        e.committing = false;
    }

    /// The rest of an undo or redo once its terrain is applied: the life the terrain touched,
    /// the life part, the water part, the revisions, the books and the reply.
    fn finish_replay(&mut self, chunk: Chunk) {
        let Chunk { undo, mut txn, changes, wet_cells, before, reply, .. } = chunk;
        let editor = self.shared.editor.clone();
        let mut e = lock(&editor);
        let Some(r) = self.run.as_mut().filter(|r| r.editor) else {
            drop(e);
            let _ = reply.send(Err("map_none: no editor map is installed".into()));
            return;
        };
        let c = r.sim.world().config().clone();
        // The life the terrain change touched (§3.4 step 2's last line).
        let hits = {
            let (w, flora, fauna) = r.sim.layers();
            terrain_life::life_on_cells(w, flora, fauna, &changes)
        };
        let ids: Vec<u64> =
            hits.iter().filter(|h| !matches!(h, RuntimeRef::Den(_))).filter_map(|h| e.life.editor_id(h)).collect();
        let mut removed = if ids.is_empty() { Vec::new() } else { map_hand::remove_entries(&mut e, &mut r.sim, &ids, Cause::Undo) };
        // The life part.
        let (mut restored, mut refused) = (Vec::new(), Vec::new());
        let life_touched = txn.life.is_some() || !removed.is_empty();
        if let Some(life) = txn.life.as_mut() {
            let (take, put) = if undo { (&life.added, &life.removed) } else { (&life.removed, &life.added) };
            let take_ids: Vec<u64> = take.iter().map(Entry::id).collect();
            if !take_ids.is_empty() {
                removed.extend(map_hand::remove_entries(&mut e, &mut r.sim, &take_ids, Cause::Undo));
            }
            if !put.is_empty() {
                let placed = map_hand::restore_entries(&mut e, &mut r.sim, put);
                restored.extend(placed.ids.keys().copied());
                refused.extend(placed.refused.iter().map(|f| json!({"id": f.id, "kind": f.kind, "reason": f.reason})));
            }
            for (b, a) in &life.moved {
                let (from, to) = if undo { (a, b) } else { (b, a) };
                if let Err(why) = map_hand::move_entry(&mut e, &mut r.sim, from, to) {
                    refused.push(json!({"id": from.id(), "kind": from.kind(), "reason": why}));
                }
            }
            if let Some(mode) = life.mode_before.as_mut() {
                std::mem::swap(mode, &mut e.life.intent.mode);
            }
        }
        // Undoing a transaction drops its removed-by-edits row; redoing it brings the row back
        // (contract §4.4).
        if undo {
            map_hand::drop_removed_row(&mut e, txn.id, r.sim.world().tick());
        } else if let Some(life) = txn.life.as_ref().filter(|l| !l.removed.is_empty()) {
            map_hand::removed_row(&mut e, &r.sim, txn.id, &life.removed);
        }
        // The water part.
        let (mut authored, mut short) = (0.0, 0.0);
        let mut input: Option<(String, Value)> = None;
        let mut pours_touched = false;
        match &txn.water {
            Some(WaterChange::Pours(p)) => {
                pours_touched = !p.is_empty();
                let sign = if undo { -1.0 } else { 1.0 };
                let world = r.sim.world_mut();
                for &(cell, net) in p {
                    let want = sign * net;
                    if want > 0.0 {
                        let got: f64 = crate::session::map_water::pour(world, (cell[0], cell[1], cell[2]), want)
                            .iter()
                            .map(|(_, m)| m)
                            .sum();
                        authored += got;
                        short += want - got;
                    } else if want < 0.0 {
                        let need = -want;
                        let got = -world.apply(Command::RemoveWater { x: i64::from(cell[0]), y: cell[1], z: cell[2], volume_m3: need });
                        let rest = need - got;
                        let mut withdrawn = 0.0;
                        if rest > 0.0 {
                            withdrawn = -world.apply(Command::ChargeAquifer { volume_m3: -rest });
                        }
                        authored -= got + withdrawn;
                        short += rest - withdrawn;
                    }
                }
                if let Some(cur) = e.current.as_mut() {
                    let intent = cur.meta.water_intent.get_or_insert_with(Default::default);
                    for &(cell, net) in p {
                        intent.authored.add(cell, sign * net);
                    }
                    cur.meta.refresh_keys();
                }
            }
            Some(WaterChange::Input { op, before, after }) => {
                input = Some((op.clone(), if undo { before.clone() } else { after.clone() }));
            }
            None => {}
        }
        // Revisions (§3.6).
        let terrain_touched = !changes.is_empty();
        let was_t = e.revisions.t;
        if terrain_touched {
            e.revisions.t += 1;
        }
        if life_touched {
            e.revisions.p += 1;
        }
        if pours_touched {
            e.revisions.w += 1;
            e.revisions.water += 1;
        } else if terrain_touched && wet_cells > 0 {
            e.revisions.water += 1;
        }
        if terrain_touched || life_touched || pours_touched {
            e.dirty = true;
        }
        let t = e.revisions.t;
        let cols: FxHashSet<(u32, u32)> = changes
            .iter()
            .map(|ch| {
                let (x, _, z) = c.coords(ch.cell as usize);
                (x, z)
            })
            .collect();
        e.heights.patch(r.sim.world(), cols, was_t, t);
        let wet = e.water.stage.steps();
        let mut rows = Vec::new();
        if terrain_touched && wet {
            let mut msg = "water may differ from before the undone edit".to_string();
            if txn.faded_m3 > 0.0 {
                msg.push_str(&format!("; the {:.1} m³ the brush faded is not restored (Rebuild water restores it)", txn.faded_m3));
            }
            rows.push(row("undo_water", Group::Expectations, msg));
        }
        if short > 0.0 {
            rows.push(row("short_m3", Group::Errors, format!("{short:.3} m³ of the undone water could not be taken back or put back")));
        }
        let rev = e.revisions;
        let tick = r.sim.world().tick();
        for check in ["undo_water", "short_m3"] {
            let mine: Vec<CheckRow> = rows.iter().filter(|r| r.check == check).cloned().collect();
            if !mine.is_empty() {
                e.checks.set_op_rows(check, mine, rev, tick);
            }
        }
        let after = before.map(|_| r.sim.world().books());
        let (id, label) = (txn.id, txn.label.clone());
        if undo {
            e.undo.push_redo(txn);
        } else {
            e.undo.push_undone_back(txn);
        }
        drop(e);
        if terrain_touched || pours_touched || life_touched {
            self.editor_moved();
        }
        // A water input is replayed through the water's own verb (same validation, same
        // staleness); it reads its own books.
        let mut input_error = None;
        if let Some((op, spec)) = input
            && let Err(why) = self.water_edit(&op, &spec)
        {
            input_error = Some(why);
        }
        if let (Some(b), Some(a)) = (before, after) {
            let last = LastAction {
                action: if undo { "undo".into() } else { "redo".into() },
                before_m3: b.total_m3,
                authored_m3: authored,
                after_m3: a.total_m3,
            };
            self.refresh_water_with(Some(last), false, Some(a));
        }
        let e = lock(&editor);
        let working = e.sculpt.chunk.is_some();
        let mut value = json!({
            "ok": true, "txn": id, "label": label,
            "removed": removed.iter().map(removed_value).collect::<Vec<_>>(),
            "restored": restored, "refused": refused,
            "water": {"authored_m3": authored, "short_m3": short},
            "rows": rows.iter().map(row_value).collect::<Vec<_>>(),
            "undo": e.undo.value(working),
        });
        if let Some(why) = input_error {
            value["water"]["input_error"] = json!(why);
        }
        drop(e);
        let _ = reply.send(Ok(value));
    }
}

/// `map_state()`'s `sculpt` and `undo` (contract §2.2).
pub(crate) fn state_values(e: &Editor) -> (Value, Value) {
    let s = &e.sculpt;
    let c = &s.config;
    let sculpt = json!({
        "brush_water": if s.live { "live" } else { "fade" },
        "carry_life": c.carry_life,
        "stroke": s.stroke.as_ref().map(|st| json!({"id": st.id, "kind": st.kind, "steps": st.steps, "cells_changed": st.cells_changed})),
        "faded_m3": s.faded_m3,
        "limits": {"radius_max": c.radius_max, "strength_cells_s": c.strength_cells_s,
            "paint_depth_max": c.paint_depth_max, "max_columns_per_step": c.max_columns_per_step},
    });
    let working = s.chunk.is_some();
    (sculpt, e.undo.value(working))
}

impl Session {
    /// **`map_heightmap()`** (contract §2.2): the top solid row per column, as last made. It
    /// never waits for a rebuild that has not run yet (its `t` can be older than
    /// `revisions.t`), but it takes the editor lock, so it **waits** while a command point holds
    /// the editor (rebuilding this very heightmap over every column, or applying a chunk of an
    /// undo). A frame uses [`Session::map_heightmap_try`]. `None` before an editor map's
    /// heightmap is made.
    pub fn map_heightmap(&self) -> Option<Heightmap> {
        heightmap_value(&lock(&self.editor))
    }

    /// **The frame's read of [`Session::map_heightmap`]: it never waits.** `None` while another
    /// holder has the editor; `Some(None)` before a heightmap is made. The caller keeps the
    /// picture it has and asks again later; the heightmap's own `t` says how new it is.
    pub fn map_heightmap_try(&self) -> Option<Option<Heightmap>> {
        super::try_lock(&self.editor).map(|e| heightmap_value(&e))
    }
}

/// `map_heightmap()`'s value, read under the editor lock the caller holds.
fn heightmap_value(e: &Editor) -> Option<Heightmap> {
    let h = &e.heights;
    let t = h.t?;
    e.current.as_ref()?;
    let mut top = Vec::with_capacity(h.top.len() * 2);
    for v in &h.top {
        top.extend_from_slice(&v.to_le_bytes());
    }
    Some(Heightmap { t, width: h.width, depth: h.depth, height: h.height, top })
}

#[cfg(test)]
#[path = "map_sculpt_tests.rs"]
mod tests;
