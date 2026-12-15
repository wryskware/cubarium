//! **The colony API's shared fixtures** (colony P1 §2.7.4; Astra 21): writes
//! `game/tests/colony_fixtures/*.json` from the real serde types in
//! `cubarium_voxel_colony::query` and `::marks`, so UI-SHELL's gdscript test and
//! SESSION-COLONY's Rust test read the same shapes.
//!
//! - `edit_*.json`: one `{"colony": …}` edit each (a drag box across the seam, an elevated face,
//!   a one-cell click, a slice, a blueprint on a side face, cancel, spawn, summon, unlock);
//! - `drags.json`: each drag fixture's inputs — the world's width, depth and whether z wraps
//!   (a torus), the two picked cells, the layer and face — and the edit file it must yield
//!   ([`BoxSel::from_corners`]); drags across the x seam on a ring, and across the z seam and
//!   the corner on a torus (WRAP-APP: the box's `z` is `[z0, len]` like `x`, on every world);
//! - `reply_*.json`: the replies to an edit, `query("colony")` and `query("colonist", {id})`;
//! - `marks.json`: one `ColonyMarks`.
//!
//! Every file is read back through its type and compared before the next is written, so a
//! shape that does not round-trip fails loudly.
//!
//! `cargo run -p cubarium-voxel-colony --example colony_fixtures [-- <dir>]`

use std::path::{Path, PathBuf};

use cubarium_voxel_colony::BuildingKind;
use cubarium_voxel_colony::marks::{BuildingMark, ColonyMarks, DesignationMark, GhostMark, ItemMark, PendingMark};
use cubarium_voxel_colony::query::{
    Backlog, BoxSel, ColonistReply, ColonistRow, ColonyEdit, ColonyReply, DesignateKind, DesignationRow, EditEnvelope, EditReply, InterruptRow, Layer, NotDeliveredRow, RefusalRow, ReliefRow, StockRow,
    StoreRow, BrushKind, BrushTarget, JobsAtReply, OrderLevels,
};
use cubarium_voxel::Wrap;
use cubarium_voxel_colony::stock::Item;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The ring the strip drags pick on: 512 wide, 128 deep (z never crosses).
const RING: Wrap = Wrap::ring(512, 128);
/// The torus the square drags pick on: the 512² world (`w512`), x and z wrapping.
const TORUS: Wrap = Wrap::torus(512, 512);

/// One drag: what the UI picked and the edit file it must yield.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Drag {
    name: String,
    width: i64,
    depth: i64,
    /// Whether z wraps too (a torus).
    wrap_z: bool,
    kind: DesignateKind,
    /// The first and last picked cells, `[x, y, z]` (x may be either side of the seam).
    a: [i64; 3],
    b: [i64; 3],
    layer: Layer,
    face: [i8; 3],
    /// The `edit_*.json` it yields.
    edit: String,
}

fn write<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(dir: &Path, name: &str, value: &T) -> anyhow::Result<()> {
    let text = serde_json::to_string_pretty(value)? + "\n";
    let back: T = serde_json::from_str(&text)?;
    anyhow::ensure!(&back == value, "{name} does not round-trip: {back:?}");
    std::fs::write(dir.join(name), text)?;
    println!("wrote {}", dir.join(name).display());
    Ok(())
}

fn designate(wrap: Wrap, kind: DesignateKind, a: [i64; 3], b: [i64; 3], layer: Layer, face: [i8; 3]) -> EditEnvelope {
    let bounds = BoxSel::from_corners(a, b, wrap);
    bounds.validate().expect("a fixture box keeps its rules");
    EditEnvelope { colony: ColonyEdit::Designate { kind, bounds, layer, face, priority: None, instant: false } }
}

fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game/tests/colony_fixtures"));
    std::fs::create_dir_all(&dir)?;

    // The drags: each a designate edit from two picks.
    let up = [0, 1, 0];
    let drag = |name: &str, wrap: Wrap, kind: DesignateKind, a: [i64; 3], b: [i64; 3], layer: Layer, face: [i8; 3], edit: &str| Drag {
        name: name.into(),
        width: i64::from(wrap.width),
        depth: i64::from(wrap.depth),
        wrap_z: wrap.wrap_z,
        kind,
        a,
        b,
        layer,
        face,
        edit: edit.into(),
    };
    let drags = vec![
        // Across the seam: from x 509 to x 2 is the short way round, one box x [509, 6].
        drag("dig across the seam", RING, DesignateKind::Dig, [509, 40, 100], [2, 40, 104], Layer::Top, up, "edit_designate_seam.json"),
        // The same box dragged the other way: the same payload.
        drag("dig across the seam, dragged back", RING, DesignateKind::Dig, [2, 40, 104], [509, 40, 100], Layer::Top, up, "edit_designate_seam.json"),
        // An elevated face: a cliff's top at y 72, a slice at the picked height.
        drag("dig a slice on an elevated face", RING, DesignateKind::Dig, [200, 72, 60], [205, 72, 58], Layer::Slice, up, "edit_designate_elevated.json"),
        // A side face picked (its normal +x): a strip along the wall at the picked height.
        drag("gather on a side face", RING, DesignateKind::Gather, [130, 52, 20], [130, 52, 24], Layer::Slice, [1, 0, 0], "edit_designate_side.json"),
        // One click: a box of one cell.
        drag("fell by a click", RING, DesignateKind::Fell, [77, 33, 41], [77, 33, 41], Layer::Top, up, "edit_designate_click.json"),
        // A torus: across the z seam, from z 509 to z 2 the short way, one box z [509, 6].
        drag("dig across the z seam on a torus", TORUS, DesignateKind::Dig, [100, 40, 509], [104, 40, 2], Layer::Top, up, "edit_designate_z_seam.json"),
        // The same box dragged the other way.
        drag("dig across the z seam on a torus, dragged back", TORUS, DesignateKind::Dig, [104, 40, 2], [100, 40, 509], Layer::Top, up, "edit_designate_z_seam.json"),
        // Across the corner: both seams at once, one box x [510, 4], z [509, 5].
        drag("dig across the corner on a torus", TORUS, DesignateKind::Dig, [510, 40, 509], [1, 40, 1], Layer::Top, up, "edit_designate_corner.json"),
        // The ring's long way is the torus's short way: z 2 to z 104 on a torus is z [2, 103] still.
        drag("dig a long box on a torus", TORUS, DesignateKind::Dig, [30, 40, 104], [33, 40, 2], Layer::Top, up, "edit_designate_torus_long.json"),
    ];
    for d in &drags {
        let wrap = Wrap { width: d.width as u32, depth: d.depth as u32, wrap_z: d.wrap_z };
        write(&dir, &d.edit, &designate(wrap, d.kind, d.a, d.b, d.layer, d.face))?;
    }
    let seam = designate(RING, DesignateKind::Dig, [509, 40, 100], [2, 40, 104], Layer::Top, up);
    let ColonyEdit::Designate { bounds, .. } = &seam.colony else { unreachable!() };
    anyhow::ensure!(bounds.x == [509, 6] && bounds.z == [100, 5], "the seam box is {bounds:?}");
    anyhow::ensure!(bounds.columns(RING).iter().any(|&(x, _)| x == 0), "the seam box covers x 0");
    let corner = designate(TORUS, DesignateKind::Dig, [510, 40, 509], [1, 40, 1], Layer::Top, up);
    let ColonyEdit::Designate { bounds, .. } = &corner.colony else { unreachable!() };
    anyhow::ensure!(bounds.x == [510, 4] && bounds.z == [509, 5], "the corner box is {bounds:?}");
    anyhow::ensure!(bounds.columns(TORUS).contains(&(0, 0)) && bounds.columns(TORUS).len() == 20, "the corner box covers (0, 0) once in 20 columns");
    write(&dir, "drags.json", &drags)?;

    // The other edits.
    write(&dir, "edit_blueprint.json", &EditEnvelope { colony: ColonyEdit::Blueprint { kind: BuildingKind::Store, at: [140, 41, 96], face: up, wall: None, priority: None } })?;
    write(&dir, "edit_blueprint_side.json", &EditEnvelope { colony: ColonyEdit::Blueprint { kind: BuildingKind::Workbench, at: [511, 45, 12], face: [-1, 0, 0], wall: None, priority: None } })?;
    write(&dir, "edit_cancel.json", &EditEnvelope { colony: ColonyEdit::Cancel { id: 42 } })?;
    write(&dir, "edit_spawn.json", &EditEnvelope { colony: ColonyEdit::Spawn { at: [17.5, 5.25, 12.0], n: Some(6) } })?;
    write(&dir, "edit_summon.json", &EditEnvelope { colony: ColonyEdit::Summon { ages: None } })?;
    write(&dir, "edit_unlock.json", &EditEnvelope { colony: ColonyEdit::Unlock { what: "workbench".into() } })?;
    // ORDERS-SIM-A: a drag with dots set, and the wheel on an order.
    write(&dir, "edit_designate_dots.json", &EditEnvelope { colony: ColonyEdit::Designate { kind: DesignateKind::Gather, bounds: BoxSel { x: [77, 1], y: [33, 33], z: [41, 1] }, layer: Layer::Top, face: up, priority: Some(4), instant: false } })?;
    write(&dir, "edit_priority.json", &EditEnvelope { colony: ColonyEdit::Priority { id: 58, dots: 5 } })?;

    // Brush strokes: canonical picked cells in stroke order, without repeats.
    write(&dir, "edit_paint.json", &EditEnvelope { colony: ColonyEdit::Paint { kind: BrushKind::Gather, at: vec![[77, 33, 41], [78, 33, 41]], radius: 2.0, animals: vec![], stands: vec![], priority: None, instant: false } })?;
    write(&dir, "edit_paint_seam.json", &EditEnvelope { colony: ColonyEdit::Paint { kind: BrushKind::Fell, at: vec![[511, 40, 100], [0, 40, 100], [1, 40, 100]], radius: 1.0, animals: vec![], stands: vec![], priority: None, instant: false } })?;
    write(&dir, "edit_paint_hunt_click.json", &EditEnvelope { colony: ColonyEdit::Paint { kind: BrushKind::Hunt, at: vec![], radius: 0.0, animals: vec![8001], stands: vec![], priority: Some(4), instant: false } })?;
    write(&dir, "reply_edit_paint.json", &EditReply { ok: true, id: Some(62), ids: vec![62, 63], count: 2, error: None })?;
    write(&dir, "reply_jobs_at_tree.json", &JobsAtReply { jobs: vec![BrushKind::Fell, BrushKind::Gather], target: BrushTarget::Stand, species: Some("Vaulttree".into()), troop: None })?;
    write(&dir, "reply_jobs_at_animal.json", &JobsAtReply { jobs: vec![BrushKind::Hunt], target: BrushTarget::Animal, species: Some("Frondgrazer".into()), troop: None })?;
    write(&dir, "reply_jobs_at_ground.json", &JobsAtReply { jobs: vec![], target: BrushTarget::Ground, species: None, troop: None })?;

    // The replies.
    write(&dir, "reply_edit_ok.json", &EditReply { ok: true, id: Some(57), ids: vec![57], count: 30, error: None })?;
    write(&dir, "reply_edit_error.json", &EditReply { ok: false, id: None, ids: vec![], count: 0, error: Some("box x length 0 is below 1".into()) })?;
    let carry = StockRow { id: 61, item: Item::Wood, items: 1.5 };
    let worker = ColonistRow {
        id: 9001,
        job: "haul".into(),
        phase: "deliver".into(),
        blocked: None,
        equipped: None,
        carry: Some(carry),
        hunger: 0.25,
        rest: 0.0,
        fear: 0.0,
        at: [17.5, 5.25, 12.0],
        interrupted: None,
        refused: vec![RefusalRow { designation: 59, by: 9001, why: "danger".into(), since: 71_900, last: 72_010 }],
        doing: None,
        relieve: 0.25,
        relieved: Some(ReliefRow { how: "latrine".into(), tick: 71_000 }),
    };
    let stuck = ColonistRow {
        id: 9002,
        job: "dig".into(),
        phase: "travel".into(),
        blocked: Some("unreachable".into()),
        equipped: None,
        carry: None,
        hunger: 0.5,
        rest: 0.0,
        fear: 0.5,
        at: [63.875, 9.0, 0.125],
        interrupted: Some(InterruptRow { designation: 57, by: 9002, cause: "fled".into(), since: 71_990 }),
        refused: Vec::new(),
        doing: None,
        relieve: 1.0,
        relieved: None,
    };
    let colony = ColonyReply {
        orders: OrderLevels { levels: 5, normal: 3 },
        colonists: vec![worker.clone(), stuck],
        designations: vec![
            DesignationRow {
                id: 57,
                at: Some([63.875, 9.0, 0.125]),
                kind: "dig".into(),
                status: "claimed".into(),
                by: Some(9002),
                cells: 30,
                blocked: None,
                priority: 3,
                not_delivered: None,
                interrupted: Some(InterruptRow { designation: 57, by: 9002, cause: "fled".into(), since: 71_990 }),
                refused: Vec::new(),
                beacon: None,
                plan: None,
            },
            DesignationRow { id: 58, at: Some([19.375, 8.375, 10.375]), kind: "fell".into(), status: "open".into(), by: None, cells: 1, blocked: Some("no_colonist_free".into()), priority: 3, not_delivered: None, interrupted: None, refused: Vec::new(), beacon: None, plan: None },
            DesignationRow {
                id: 59,
                at: Some([17.5, 5.25, 12.0]),
                kind: "hunt".into(),
                status: "open".into(),
                by: None,
                cells: 1,
                blocked: None,
                priority: 2,
                not_delivered: None,
                interrupted: None,
                refused: vec![RefusalRow { designation: 59, by: 9001, why: "danger".into(), since: 71_900, last: 72_010 }],
                beacon: None,
                plan: None,
            },
            DesignationRow {
                id: 60,
                at: Some([18.5, 5.25, 12.0]),
                kind: "gather".into(),
                status: "open".into(),
                by: None,
                cells: 4,
                blocked: None,
                priority: 4,
                not_delivered: Some(NotDeliveredRow { reason: "en_route".into(), eta_tick: Some(72_040), eta_s: Some(1.0), from: Some([17.5, 5.25, 12.0]), launched_tick: 71_960 }),
                interrupted: None,
                refused: Vec::new(),
                beacon: None,
                plan: None,
            },
        ],
        stores: vec![StoreRow {
            id: 12,
            building: 11,
            capacity: 40.0,
            held_items: 7.0,
            lots: vec![StockRow { id: 30, item: Item::Fruit, items: 4.0 }, StockRow { id: 31, item: Item::Stone, items: 3.0 }],
        }],
        loose: vec![StockRow { id: 64, item: Item::Spoil, items: 0.375 }],
        backlog: Backlog { ops: 3, next_flush_tick: 72_020 },
        stations: Vec::new(),
        beacons: Vec::new(),
        plan: Vec::new(),
        piles: Vec::new(),
        crafting: Vec::new(),
        // GOAL-LINE: absent here; the HUD's goal tests write their own replies.
        goal: None,
    };
    write(&dir, "reply_colony.json", &colony)?;
    write(&dir, "reply_colonist.json", &ColonistReply { colonist: worker, designation: None, target: Some("item 61".into()), dest: Some("store 12".into()), op: None, progress: 0.0 })?;

    // The marks.
    let marks = ColonyMarks {
        version: 7,
        plan_version: 0,
        blocked_cells: Vec::new(),
        designations: vec![DesignationMark { id: 57, kind: "dig".into(), status: "claimed".into(), cells: vec![[509, 40, 100], [510, 40, 100], [0, 40, 100]], blocked: None, refused: false }],
        ghosts: vec![GhostMark { building: 11, cell: [140, 41, 96], material: "stone_wall".into(), supplied: false }],
        pending: vec![PendingMark { op: 70, cell: [511, 40, 101], kind: "dig".into() }],
        items: vec![ItemMark { id: 64, item: Item::Spoil, at: [63.875, 9.0, 0.125], items: 0.375 }],
        stores: vec![BuildingMark { id: 11, kind: BuildingKind::Store, origin: [140, 41, 96], complete: true, held_items: 7.0, capacity: 40.0 }],
        workbenches: Vec::new(),
        grills: Vec::new(),
        standing: Vec::new(),
    };
    write(&dir, "marks.json", &marks)?;
    Ok(())
}
