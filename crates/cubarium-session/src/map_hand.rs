//! Live map life editing by persistent editor ID. No snapshots or route graph builds.
#![allow(dead_code)] // SCULPT owns the callers of the removal/carry/undo seams.
use super::{
    map_life::{self, EditorLife},
    map_undo::{LifeChange, Txn},
    *,
};
use cubarium_voxel::sculpt::{self, ColumnShift, Falloff, SculptConfig};
use cubarium_voxel_fauna::DenChoice;
use cubarium_voxel_flora::{PlantStage, Site, Species};
use cubarium_voxel_sim::{
    Sim,
    edit::{At, Cover},
    found::{
        checks::{self, CheckRow, Group, Subject, Tier},
        intent::{
            self, AnimalAt, AnimalEntry, AnimalStage, CoverEntry, DenEntry, Entry, Mode, Placed,
            PlantEntry, RuntimeId,
        },
        terrain_life::RuntimeRef,
    },
    habitat,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) enum Cause {
    Edit,
    Undo,
    Hand,
}
#[derive(Serialize)]
pub(crate) struct Carried {
    pub id: u64,
    pub kind: &'static str,
    pub from: [u32; 3],
    pub to: [u32; 3],
}

fn site([x, y, z]: [u32; 3]) -> Site {
    Site { x, y, z }
}
fn at(a: AnimalAt) -> At {
    match a {
        AnimalAt::Face([x, y, z]) => At::Face { x, y, z },
        AnimalAt::Aloft([x_m, y_m, z_m]) => At::Point {
            x_m,
            y_m,
            z_m,
            aloft: true,
        },
    }
}
fn packs(e: &Editor) -> BTreeMap<u64, u64> {
    e.life
        .ids
        .iter()
        .filter_map(|(id, r)| match r {
            RuntimeId::Pack(p) => Some((*id, *p)),
            _ => None,
        })
        .collect()
}

/// Den and clutch ownership is expanded before touching the runtime roster.
pub(crate) fn remove_entries(
    e: &mut Editor,
    sim: &mut Sim,
    ids: &[u64],
    _cause: Cause,
) -> Vec<Entry> {
    let mut ids: BTreeSet<u64> = ids.iter().copied().collect();
    loop {
        let before = ids.len();
        for d in &e.life.intent.dens {
            let adults: Vec<_> = e
                .life
                .intent
                .animals
                .iter()
                .filter(|a| a.pack == Some(d.id) && a.stage == AnimalStage::Adult)
                .collect();
            if ids.contains(&d.id)
                || (!adults.is_empty() && adults.iter().all(|a| ids.contains(&a.id)))
            {
                ids.insert(d.id);
                ids.extend(
                    e.life
                        .intent
                        .animals
                        .iter()
                        .filter(|a| a.pack == Some(d.id))
                        .map(|a| a.id),
                );
            }
        }
        for id in ids.clone() {
            if let Some(RuntimeId::Eggs(s)) = e.life.ids.get(&id) {
                ids.extend(
                    e.life
                        .ids
                        .iter()
                        .filter(|(_, r)| matches!(r, RuntimeId::Eggs(t) if t == s))
                        .map(|(id, _)| *id),
                );
            }
        }
        if ids.len() == before {
            break;
        }
    }
    let mut removed = Vec::new();
    for id in ids {
        let Some(entry) = e.life.intent.take(id) else {
            continue;
        };
        let runtime = e.life.ids.remove(&id);
        sim.edit(|edit| match runtime {
            Some(RuntimeId::Animal(id)) => {
                let _ = edit.remove_animal(id);
            }
            Some(RuntimeId::Plant(id)) => {
                let _ = edit.remove_plant(id);
            }
            Some(RuntimeId::Eggs(s)) => {
                edit.fauna.remove_clutches(s);
            }
            Some(RuntimeId::Seeds(s)) => {
                if let Some(sp) = intent::species(entry.code()) {
                    edit.flora.remove_editor_patch(edit.world, sp, &[s], true);
                }
            }
            Some(RuntimeId::Cover(_)) => {
                if let Some(sp) = intent::species(entry.code()) {
                    let faces: Vec<Site> = match &entry {
                        Entry::Cover(c) => c.faces.iter().copied().map(site).collect(),
                        _ => entry.face().map(site).into_iter().collect(),
                    };
                    edit.flora
                        .remove_editor_patch(edit.world, sp, &faces, false);
                }
            }
            _ => (), // Packs disappear through the fauna's ordinary member succession.
        });
        e.life.refused.retain(|r| r.id != id);
        removed.push(entry);
    }
    e.checks.op_rows_mut().retain(|r| {
        !["place", "den", "route_pending"].contains(&r.row.check.as_str())
            || !r
                .row
                .subject
                .as_ref()
                .and_then(|s| s.editor_id)
                .is_some_and(|id| removed.iter().any(|r| r.id() == id))
    });
    map_life::sync_meta(e);
    removed
}

pub(crate) fn restore_entries(e: &mut Editor, sim: &mut Sim, entries: &[Entry]) -> Placed {
    e.life.intent.next_id = e.life.intent.next_id.max(
        entries
            .iter()
            .map(Entry::id)
            .max()
            .unwrap_or(0)
            .saturating_add(1),
    );
    for entry in entries {
        e.life.intent.put(entry.clone());
    }
    let mut packs = packs(e);
    let placed = sim.edit(|edit| intent::place_entries(edit, entries, &mut packs));
    e.life.ids.extend(placed.ids.clone());
    let ids: BTreeSet<_> = entries.iter().map(Entry::id).collect();
    e.life.refused.retain(|r| !ids.contains(&r.id));
    e.life.refused.extend(placed.refused.clone());
    e.life.approximate += placed.approximate;
    e.life.applied = true;
    map_life::sync_meta(e);
    placed
}

pub(crate) fn move_entry(
    e: &mut Editor,
    sim: &mut Sim,
    before: &Entry,
    after: &Entry,
) -> Result<(), String> {
    if before.id() != after.id() || before.kind() != after.kind() {
        return Err("entry identity changed".into());
    }
    match (e.life.ids.get(&before.id()).cloned(), after) {
        (Some(RuntimeId::Plant(id)), Entry::Plant(p)) => {
            sim.edit(|edit| edit.move_plant(id, at(AnimalAt::Face(p.face))))?
        }
        (Some(RuntimeId::Animal(id)), Entry::Animal(a)) => {
            sim.edit(|edit| edit.move_animal(id, at(a.at)))?
        }
        (Some(RuntimeId::Pack(anchor)), Entry::Den(d)) => {
            // BONDS stage 1: a den is each body's memory, so the den memory of every animal
            // holding the old face (the anchor's den while it lives, else the entry's face)
            // moves with it; bodies and bonds are kept.
            let founder = intent::lineage(&d.lineage).ok_or("unknown lineage")?;
            den_fit(sim, founder, d.face)?;
            let Entry::Den(old) = before else { return Err("entry identity changed".into()) };
            let from = sim.fauna().den_of(anchor).unwrap_or(site(old.face));
            sim.fauna_mut().move_den(from, site(d.face));
        }
        (None, _) => {
            let old_refused = e.life.refused.clone();
            let placed = restore_entries(e, sim, std::slice::from_ref(after));
            if !placed.ids.contains_key(&after.id()) {
                // The failed repair keeps the original intent and its original refusal.
                e.life.refused = old_refused;
                e.life.intent.put(before.clone());
                map_life::sync_meta(e);
                return Err(placed
                    .refused
                    .first()
                    .map_or("entry cannot be placed".into(), |r| r.reason.clone()));
            }
        }
        _ => return Err("this entry cannot be moved; remove it and place it again".into()),
    }
    e.life.intent.put(after.clone());
    e.life.refused.retain(|r| r.id != after.id());
    map_life::sync_meta(e);
    Ok(())
}

/// Carry remains disabled: field patches, clutches and riders do not have one common
/// atomic move with rollback. Every hit follows the ordinary removal path.
pub(crate) fn carry_on_shift(
    _e: &mut Editor,
    _sim: &mut Sim,
    _shifts: &[ColumnShift],
    hits: &[RuntimeRef],
) -> (Vec<Carried>, Vec<RuntimeRef>) {
    (Vec::new(), hits.to_vec())
}
impl EditorLife {
    pub(crate) fn editor_id(&self, r: &RuntimeRef) -> Option<u64> {
        self.ids.iter().find_map(|(id, v)| match (r, v) {
            (RuntimeRef::Stand(a), RuntimeId::Plant(b))
            | (RuntimeRef::Animal(a), RuntimeId::Animal(b))
            | (RuntimeRef::Den(a), RuntimeId::Pack(b))
                if a == b =>
            {
                Some(*id)
            }
            (RuntimeRef::Stand(a), RuntimeId::Cover(v)) if v.contains(a) => Some(*id),
            (RuntimeRef::Clutch(a), RuntimeId::Eggs(b)) if a == b => Some(*id),
            (RuntimeRef::Cover(s), RuntimeId::Cover(_))
                if self.intent.get(*id).is_some_and(|e| match e {
                    Entry::Cover(c) => c.faces.contains(&[s.x, s.y, s.z]),
                    _ => e.face() == Some([s.x, s.y, s.z]),
                }) =>
            {
                Some(*id)
            }
            _ => None,
        })
    }
}

fn den_fit(sim: &Sim, founder: Founder, face: [u32; 3]) -> Result<DenChoice, String> {
    let world = sim.world();
    let phys = sim.fauna().config().founder(founder);
    let table = phys.pack.ok_or("this lineage has no pack table")?;
    habitat::check_den_site(world, sim.fauna(), founder, site(face))?;
    let view = world.view();
    Ok(cubarium_voxel_fauna::den_quality(
        &view,
        sim.flora().config().species(Species::Glowcap),
        site(face),
        &table,
    )
    .choice)
}

fn entry_display(entry: &Entry) -> &str {
    match intent::lineage(entry.code()) {
        Some(f) => checks::display(f),
        None => entry.code(),
    }
}
fn entry_value(e: &Editor, entry: &Entry) -> Value {
    let (stage, pack) = match entry {
        Entry::Animal(a) => (json!(a.stage), json!(a.pack)),
        Entry::Plant(p) => (json!(p.stage), Value::Null),
        _ => (Value::Null, Value::Null),
    };
    json!({"id":entry.id(),"kind":entry.kind(),"code":entry.code(),"display":entry_display(entry),"face":entry.face(),"stage":stage,"pack":pack,
        "placed":e.life.ids.contains_key(&entry.id()),"refused":e.life.refused.iter().find(|r| r.id == entry.id()).map(|r| checks::row_message(&r.reason))})
}

/// `map_life_entries()`'s value, read under the editor lock the caller holds.
fn entries_value(e: &Editor, filter: &Value) -> Value {
    let entries: Vec<_> = e
        .life
        .intent
        .all()
        .into_iter()
        .filter(|x| filter["kind"].as_str().is_none_or(|k| k == x.kind()))
        .collect();
    let offset = filter["offset"].as_u64().unwrap_or(0) as usize;
    let limit = filter["limit"].as_u64().unwrap_or(100).min(1000) as usize;
    json!({"total":entries.len(),"entries":entries.iter().skip(offset).take(limit).map(|x| entry_value(e,x)).collect::<Vec<_>>()})
}

impl Session {
    pub fn map_life_catalog(&self) -> Value {
        let e = lock(&self.editor);
        let config: cubarium_voxel_fauna::FaunaConfig = e
            .exec
            .as_ref()
            .and_then(|x| toml::Value::Table(x.fauna.clone()).try_into().ok())
            .unwrap_or_default();
        json!({"lineages":Founder::ALL.iter().map(|&f| {
            let phys = config.founder(f);
            json!({"code":f.name(),"display":checks::display(f),"stages":["adult","juvenile","egg","rider"],"pack":phys.social.is_some(),"flyer":phys.flight.is_some() || phys.glider.is_some()})
        }).collect::<Vec<_>>(),"species":Species::ALL.iter().map(|s| json!({"code":s.name(),"display":s.name(),"stages":["seed","seedling","mature"]})).collect::<Vec<_>>()})
    }
    pub fn map_life_entries(&self, filter: &Value) -> Value {
        entries_value(&lock(&self.editor), filter)
    }
    /// The frame's read of [`Session::map_life_entries`]: `None`, without waiting, while
    /// another holder has the editor; the caller keeps the rows it shows and asks again later.
    pub fn map_life_entries_try(&self, filter: &Value) -> Option<Value> {
        super::try_lock(&self.editor).map(|e| entries_value(&e, filter))
    }
    pub fn map_life_pick(&self, pick: &Value) -> Value {
        let e = lock(&self.editor);
        let runtime = pick["animal"]
            .as_u64()
            .or_else(|| pick["animal"]["id"].as_u64())
            .map(RuntimeRef::Animal)
            .or_else(|| {
                pick["stand"]
                    .as_u64()
                    .or_else(|| pick["stand"]["id"].as_u64())
                    .map(RuntimeRef::Stand)
            });
        let id = runtime.as_ref().and_then(|r| e.life.editor_id(r));
        if runtime.is_none() && let Some(species) = pick["groundcover"]["species"].as_str() {
            let face = serde_json::from_value::<[u32; 3]>(pick["groundcover"]["cell"].clone()).ok();
            return e.life.intent.all().into_iter().find(|x| {
                x.code() == species && face.is_some_and(|f| match x {
                    Entry::Plant(p) => p.face == f,
                    Entry::Cover(c) => c.faces.contains(&f),
                    _ => false,
                })
                    && matches!(e.life.ids.get(&x.id()), Some(RuntimeId::Cover(_)))
            }).map_or_else(|| json!({}), |x| entry_value(&e, &x));
        }
        let face = serde_json::from_value::<[u32; 3]>(pick["cell"].clone())
            .ok()
            .or_else(|| serde_json::from_value::<[u32; 3]>(pick["face"].clone()).ok());
        let entry = id.and_then(|id| e.life.intent.get(id)).or_else(|| {
            e.life.intent.all().into_iter().find(|x| {
                face.is_some_and(|f| {
                    x.face() == Some(f) || matches!(x,Entry::Cover(c) if c.faces.contains(&f))
                })
            })
        });
        entry
            .as_ref()
            .map_or_else(|| json!({}), |x| entry_value(&e, x))
    }
}

pub(crate) fn life_state(e: &Editor) -> Value {
    let cache = e.checks.route_cache.as_ref();
    let state = cache.map_or("none", |c| {
        if c.t == e.revisions.t && c.water == e.revisions.water {
            "current"
        } else {
            "out_of_date"
        }
    });
    json!({"dens":e.life.intent.dens.iter().map(|d| json!({"id":d.id,"code":d.lineage,"display":intent::lineage(&d.lineage).map(checks::display).unwrap_or(&d.lineage),"face":d.face,
        "members":e.life.intent.animals.iter().filter(|a| a.pack == Some(d.id)).map(|a| a.id).collect::<Vec<_>>(),"placed":e.life.ids.contains_key(&d.id)})).collect::<Vec<_>>(),
        "fill_ready":e.water.stage.steps() && e.life.intent.has_entries(),"route_cache":{"state":state,"as_of_tick":cache.map(|c| c.tick)}})
}

fn record(e: &mut Editor, label: &str, life: LifeChange) -> u64 {
    let bytes = life
        .removed
        .iter()
        .chain(&life.added)
        .chain(life.moved.iter().flat_map(|(a, b)| [a, b]))
        .map(|x| serde_json::to_vec(x).map_or(0, |v| v.len()))
        .sum();
    e.undo.record(Txn {
        id: 0,
        label: label.into(),
        stroke: None,
        terrain: None,
        life: Some(life),
        water: None,
        faded_m3: 0.0,
        bytes,
    })
}
fn change(
    removed: Vec<Entry>,
    added: Vec<Entry>,
    moved: Vec<(Entry, Entry)>,
    mode_before: Option<Mode>,
) -> LifeChange {
    LifeChange {
        removed,
        added,
        moved,
        mode_before,
    }
}
fn commit(e: &mut Editor) {
    e.revisions.p += 1;
    e.dirty = true;
    e.life.applied = true;
    map_life::sync_meta(e);
}
fn authored(e: &mut Editor) -> Option<Mode> {
    if e.life.intent.mode == Mode::None {
        e.life.intent.mode = Mode::Authored;
        Some(Mode::None)
    } else {
        None
    }
}
fn rows(e: &mut Editor, sim: &Sim, entry: &Entry, error: Option<&str>) -> Vec<Value> {
    let check = if entry.kind() == "den" {
        "den"
    } else {
        "place"
    };
    let mut rows = if let Some(error) = error {
        vec![CheckRow {
            tier: Tier::Quick,
            check: check.into(),
            group: Group::Errors,
            message: checks::row_message(error),
            at: entry.face().map(|f| f.map(f64::from)),
            subject: Some(Subject {
                editor_id: Some(entry.id()),
                lineage: intent::lineage(entry.code()).map(|f| f.name().into()),
                species: intent::species(entry.code()).map(|s| s.name().into()),
            }),
        }]
    } else {
        let cache = e
            .checks
            .route_cache
            .as_ref()
            .filter(|c| c.t == e.revisions.t && c.water == e.revisions.water);
        let (world, flora, fauna) = sim.layers();
        let mut rows = checks::placement_rows(world, flora, fauna, entry, cache);
        rows.insert(
            0,
            CheckRow {
                tier: Tier::Quick,
                check: check.into(),
                group: Group::Expectations,
                message: format!("{} placed", entry_display(entry)),
                at: entry.face().map(|f| f.map(f64::from)),
                subject: Some(Subject {
                    editor_id: Some(entry.id()),
                    ..Default::default()
                }),
            },
        );
        rows
    };
    for name in [check, "route_pending"] {
        e.checks.op_rows_mut().retain(|r| {
            r.row.check != name
                || r.row.subject.as_ref().and_then(|s| s.editor_id) != Some(entry.id())
        });
        let tagged: Vec<_> = rows
            .iter()
            .filter(|r| r.check == name)
            .cloned()
            .enumerate()
            .map(|(index, row)| super::map_checks::Tagged {
                row,
                revisions: e.revisions,
                tick: sim.world().tick(),
                run: 0,
                index,
            })
            .collect();
        e.checks.op_rows_mut().extend(tagged);
    }
    // Ensure error strings from the lower edit APIs use display names too.
    for row in &mut rows {
        row.message = checks::row_message(&row.message);
    }
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            super::map_checks::Tagged {
                row,
                revisions: e.revisions,
                tick: sim.world().tick(),
                run: 0,
                index,
            }
            .value(e.revisions)
        })
        .collect()
}

pub(crate) fn removed_row(e: &mut Editor, sim: &Sim, txn: u64, removed: &[Entry]) {
    if removed.is_empty() {
        return;
    }
    e.life.removed_rows.retain(|(id, _)| *id != txn);
    e.life.removed_rows.push_back((
        txn,
        CheckRow {
            tier: Tier::Quick,
            check: "removed_by_edit".into(),
            group: Group::Removed,
            message: format!("transaction {txn} removed {} life entries", removed.len()),
            at: removed
                .iter()
                .find_map(Entry::face)
                .map(|f| f.map(f64::from)),
            subject: Some(Subject {
                editor_id: Some(txn),
                ..Default::default()
            }),
        },
    ));
    while e.life.removed_rows.len() > e.checks.config.removed_rows_max {
        e.life.removed_rows.pop_front();
    }
    post_removed_rows(e, sim.world().tick());
}
pub(crate) fn drop_removed_row(e: &mut Editor, txn: u64, tick: u64) {
    e.life.removed_rows.retain(|(id, _)| *id != txn);
    post_removed_rows(e, tick);
}
fn post_removed_rows(e: &mut Editor, tick: u64) {
    e.checks.set_op_rows(
        "removed_by_edit",
        e.life.removed_rows.iter().map(|(_, r)| r.clone()).collect(),
        e.revisions,
        tick,
    );
}

fn parse_at(v: &Value) -> Result<AnimalAt, String> {
    if !v["face"].is_null() {
        return serde_json::from_value(v["face"].clone())
            .map(AnimalAt::Face)
            .map_err(|e| format!("map_spec: face: {e}"));
    }
    serde_json::from_value::<[f64; 3]>(v["aloft"].clone())
        .ok()
        .filter(|a| a.iter().all(|v| v.is_finite()))
        .map(AnimalAt::Aloft)
        .ok_or_else(|| "map_spec: at needs face or aloft".into())
}
fn face_arg(v: &Value) -> Result<[u32; 3], String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("map_spec: face: {e}"))
}
fn id_arg(cmd: &Value) -> Result<u64, String> {
    cmd["id"]
        .as_u64()
        .ok_or_else(|| "map_life_id: an editor ID is required".into())
}
fn lookup(e: &Editor, id: u64) -> Result<Entry, String> {
    e.life
        .intent
        .get(id)
        .ok_or_else(|| format!("map_life_id: unknown editor ID {id}"))
}

impl Loop {
    pub(crate) fn hand_edit(&mut self, op: &str, cmd: &Value) -> Result<Value, String> {
        let editor = self.shared.editor.clone();
        let mut e = lock(&editor);
        if e.current.is_none() {
            return Err("map_none: no editor map is installed".into());
        }
        if e.state == "working" || e.water.busy.is_some() {
            return Err("map_busy: a map operation is working".into());
        }
        if !e.water.stage.steps() {
            return Err("map_dry: add water before placing life".into());
        }
        let sim = &mut self
            .run
            .as_mut()
            .filter(|r| r.editor)
            .ok_or("map_none: no editor world")?
            .sim;
        match op {
            "life_place" => {
                let code = cmd["code"]
                    .as_str()
                    .ok_or("map_spec: code is required")?
                    .to_string();
                let id = e.life.intent.next_id.max(1);
                let position = parse_at(&cmd["at"])?;
                let mut entry = match cmd["kind"].as_str() {
                    Some("animal") => Entry::Animal(AnimalEntry {
                        id,
                        lineage: code,
                        at: position,
                        stage: if cmd["stage"].is_null() {
                            AnimalStage::Adult
                        } else {
                            serde_json::from_value(cmd["stage"].clone())
                                .map_err(|x| format!("map_spec: {x}"))?
                        },
                        heading_rad: cmd["heading_rad"].as_f64().unwrap_or(0.0),
                        fullness: cmd["fullness"].as_f64(),
                        pack: cmd["pack"].as_u64(),
                    }),
                    Some("plant") => Entry::Plant(PlantEntry {
                        id,
                        species: code,
                        face: match position {
                            AnimalAt::Face(f) => f,
                            _ => return Err("map_spec: a plant needs a face".into()),
                        },
                        stage: if cmd["stage"].is_null() {
                            PlantStage::Mature
                        } else {
                            serde_json::from_value(cmd["stage"].clone())
                                .map_err(|x| format!("map_spec: {x}"))?
                        },
                        wood_frac: None,
                    }),
                    _ => return Err("map_spec: kind must be animal or plant".into()),
                };
                if let Entry::Animal(a) = &entry {
                    if a.pack
                        .is_some_and(|id| !matches!(e.life.intent.get(id), Some(Entry::Den(_))))
                    {
                        return Err("map_life_id: pack must name a den editor ID".into());
                    }
                }
                let mut packs = packs(&e);
                let placed = sim.edit(|edit| {
                    intent::place_entries(edit, std::slice::from_ref(&entry), &mut packs)
                });
                if !placed.ids.contains_key(&id) {
                    let why = placed
                        .refused
                        .first()
                        .map_or("placement refused".into(), |r| {
                            checks::row_message(&r.reason)
                        });
                    rows(&mut e, sim, &entry, Some(&why));
                    return Err(format!("map_place_refused: {why}"));
                }
                e.life.intent.issue();
                let mut added = Vec::new();
                if let Entry::Animal(a) = &mut entry {
                    if let Some(RuntimeId::Animal(runtime)) = placed.ids.get(&id) {
                        if let Some(den) = sim.fauna().den_of(*runtime) {
                            let den_id = if let Some(id) = e.life.ids.iter().find_map(|(id, r)| {
                                match r {
                                    RuntimeId::Pack(anchor) if sim.fauna().den_of(*anchor) == Some(den) => Some(*id),
                                    _ => None,
                                }
                            }) {
                                id
                            } else {
                                let id = e.life.intent.issue();
                                let den = Entry::Den(DenEntry {
                                    id,
                                    lineage: a.lineage.clone(),
                                    face: [den.x, den.y, den.z],
                                });
                                e.life.intent.put(den.clone());
                                e.life.ids.insert(id, RuntimeId::Pack(*runtime));
                                added.push(den);
                                id
                            };
                            a.pack = Some(den_id);
                        }
                    }
                }
                e.life.intent.put(entry.clone());
                e.life.ids.extend(placed.ids);
                added.push(entry.clone());
                let mode_before = authored(&mut e);
                let txn = record(
                    &mut e,
                    "Place life",
                    change(vec![], added, vec![], mode_before),
                );
                commit(&mut e);
                let rows = rows(&mut e, sim, &entry, None);
                Ok(
                    json!({"ok":true,"id":id,"entry":entry_value(&e,&entry),"txn":txn,"mode":e.life.intent.mode.name(),"rows":rows}),
                )
            }
            "life_remove" => {
                let id = id_arg(cmd)?;
                lookup(&e, id)?;
                let removed = remove_entries(&mut e, sim, &[id], Cause::Hand);
                let txn = record(
                    &mut e,
                    "Remove life",
                    change(removed.clone(), vec![], vec![], None),
                );
                commit(&mut e);
                removed_row(&mut e, sim, txn, &removed);
                Ok(
                    json!({"ok":true,"removed":removed.iter().map(|x| json!({"id":x.id(),"kind":x.kind(),"code":x.code(),"display":entry_display(x),"face":x.face()})).collect::<Vec<_>>(),"txn":txn}),
                )
            }
            "life_move" => {
                let id = id_arg(cmd)?;
                let before = lookup(&e, id)?;
                let mut after = before.clone();
                let position = parse_at(&cmd["at"])?;
                match &mut after {
                    Entry::Animal(a) => a.at = position,
                    Entry::Plant(p) => {
                        p.face = match position {
                            AnimalAt::Face(f) => f,
                            _ => return Err("map_spec: a plant needs a face".into()),
                        }
                    }
                    _ => return Err("map_place_refused: use life_den to move a den".into()),
                }
                if let Err(why) = move_entry(&mut e, sim, &before, &after) {
                    rows(&mut e, sim, &after, Some(&why));
                    return Err(format!("map_place_refused: {}", checks::row_message(why)));
                }
                let txn = record(
                    &mut e,
                    "Move life",
                    change(vec![], vec![], vec![(before.clone(), after.clone())], None),
                );
                commit(&mut e);
                let rows = rows(&mut e, sim, &after, None);
                Ok(
                    json!({"ok":true,"id":id,"from":before.face(),"to":after.face(),"txn":txn,"rows":rows}),
                )
            }
            "life_den" => den(&mut e, sim, cmd),
            "life_cover" => cover(&mut e, sim, cmd),
            _ => Err("map_op: unknown life operation".into()),
        }
    }
}

fn den(e: &mut Editor, sim: &mut Sim, cmd: &Value) -> Result<Value, String> {
    let face = face_arg(&cmd["face"])?;
    if let Some(id) = cmd["pack"].as_u64() {
        let before = lookup(e, id)?;
        let Entry::Den(d) = &before else {
            return Err("map_life_id: pack must name a den".into());
        };
        let founder = intent::lineage(&d.lineage);
        let mut after = d.clone();
        after.face = face;
        let after = Entry::Den(after);
        if let Err(why) = move_entry(e, sim, &before, &after) {
            rows(e, sim, &after, Some(&why));
            return Err(format!("map_den: {}", checks::row_message(why)));
        }
        let txn = record(
            e,
            "Move den",
            change(vec![], vec![], vec![(before, after.clone())], None),
        );
        commit(e);
        let rows = rows(e, sim, &after, None);
        let members: Vec<_> = e
            .life
            .intent
            .animals
            .iter()
            .filter(|a| a.pack == Some(id))
            .map(|a| a.id)
            .collect();
        let choice = founder.and_then(|f| den_fit(sim, f, face).ok());
        return Ok(
            json!({"ok":true,"den":{"id":id,"face":face,"choice":choice},"members":members,"txn":txn,"rows":rows}),
        );
    }
    let founder = cmd["code"]
        .as_str()
        .and_then(intent::lineage)
        .ok_or("map_den: unknown lineage")?;
    let candidate = Entry::Den(DenEntry {
        id: e.life.intent.next_id.max(1),
        lineage: founder.name().into(),
        face,
    });
    if let Err(why) = den_fit(sim, founder, face) {
        rows(e, sim, &candidate, Some(&why));
        return Err(format!("map_den: {}", checks::row_message(why)));
    }
    let stores = habitat::founder_arrival(&sim.fauna().config().founding);
    let founded = sim
        .edit(|edit| {
            habitat::found_group_at(
                edit.world,
                edit.fauna,
                founder,
                site(face),
                stores,
                None,
                0.0,
            )
        })
        .map_err(|why| format!("map_den: {}", checks::row_message(why)))?;
    let den_id = e.life.intent.issue();
    let entry = Entry::Den(DenEntry {
        id: den_id,
        lineage: founder.name().into(),
        face,
    });
    e.life.intent.put(entry.clone());
    e.life.ids.insert(den_id, RuntimeId::Pack(founded[0]));
    let mut added = vec![entry.clone()];
    let mut members = Vec::new();
    let view = sim.fauna().view();
    let core = sim.fauna().config().founder(founder).core;
    for a in founded.into_iter().filter_map(|id| view.animal(id)) {
        let id = e.life.intent.issue();
        let entry = Entry::Animal(AnimalEntry {
            id,
            lineage: founder.name().into(),
            stage: if a.body >= core.birth_body {
                AnimalStage::Adult
            } else {
                AnimalStage::Juvenile
            },
            at: AnimalAt::Face([a.site.x, a.site.y, a.site.z]),
            heading_rad: a.pose.heading_rad,
            fullness: Some((a.reserve / core.reserve_of(a.body)).clamp(0.0, 1.0)),
            pack: Some(den_id),
        });
        members.push(id);
        e.life.ids.insert(id, RuntimeId::Animal(a.id));
        e.life.intent.put(entry.clone());
        added.push(entry);
    }
    let mode_before = authored(e);
    let txn = record(
        e,
        "Designate den",
        change(vec![], added, vec![], mode_before),
    );
    commit(e);
    let rows = rows(e, sim, &entry, None);
    let choice = den_fit(sim, founder, face).ok();
    Ok(
        json!({"ok":true,"den":{"id":den_id,"face":face,"choice":choice},"members":members,"txn":txn,"rows":rows,"mode":e.life.intent.mode.name()}),
    )
}

fn cover(e: &mut Editor, sim: &mut Sim, cmd: &Value) -> Result<Value, String> {
    let cfg = SculptConfig::default();
    let radius = cmd["radius"]
        .as_u64()
        .ok_or("map_spec: radius is required")?;
    if radius > u64::from(cfg.radius_max) {
        return Err("map_brush_size: radius exceeds the limit".into());
    }
    let samples = cmd["samples"]
        .as_array()
        .ok_or("map_brush: samples are required")?;
    if samples.len() > cfg.max_samples_per_step {
        return Err("map_brush_size: too many samples".into());
    }
    let wrap = sim.world().config().wrap();
    let mut columns = Vec::new();
    for v in samples {
        let a: [i64; 3] =
            serde_json::from_value(v.clone()).map_err(|x| format!("map_brush: {x}"))?;
        if let Some(z) = wrap.z(a[2]) {
            columns.push((wrap.x(a[0]), z));
        }
    }
    if columns.is_empty() {
        return Err("map_brush: no sample inside the world".into());
    }
    let footprint = sculpt::footprint(wrap, &columns, radius as u32, Falloff::Flat);
    if footprint.columns.len() > cfg.max_columns_per_step {
        return Err("map_brush_size: footprint exceeds the limit".into());
    }
    let mut faces = Vec::new();
    for (x, z, _) in footprint.columns {
        if let Some(y) = (0..sim.world().config().height.saturating_sub(1))
            .rev()
            .find(|&y| {
                sim.world()
                    .view()
                    .material_at(i64::from(x), y, z)
                    .is_solid()
                    && !sim
                        .world()
                        .view()
                        .material_at(i64::from(x), y + 1, z)
                        .is_solid()
            })
        {
            faces.push([x, y, z]);
        }
    }
    let stroke = cmd["stroke"]
        .as_i64()
        .ok_or("map_spec: stroke is required")?;
    let clear = cmd["clear"].as_bool().unwrap_or(false);
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut painted = 0;
    let mut cleared = 0;
    let mut refused = 0;
    let mut mode_before = None;
    if clear {
        for mut c in e.life.intent.cover.clone() {
            let removed_faces: Vec<_> = c
                .faces
                .iter()
                .copied()
                .filter(|f| faces.contains(f))
                .collect();
            if removed_faces.is_empty() {
                continue;
            }
            let before = Entry::Cover(c.clone());
            if let Some(sp) = intent::species(&c.species) {
                sim.edit(|edit| {
                    edit.flora.remove_editor_patch(
                        edit.world,
                        sp,
                        &removed_faces.iter().copied().map(site).collect::<Vec<_>>(),
                        false,
                    )
                });
            }
            c.faces.retain(|f| !removed_faces.contains(f));
            cleared += removed_faces.len();
            e.life.intent.take(c.id);
            e.life.ids.remove(&c.id);
            removed.push(before);
            if !c.faces.is_empty() {
                let entry = Entry::Cover(c);
                e.life.intent.put(entry.clone());
                e.life.ids.insert(entry.id(), RuntimeId::Cover(vec![]));
                added.push(entry);
            }
        }
    } else {
        let sp = cmd["code"]
            .as_str()
            .and_then(intent::species)
            .ok_or("map_spec: unknown cover species")?;
        let amount = cmd["amount"]
            .as_f64()
            .filter(|a| (0.0..=1.0).contains(a))
            .ok_or("map_spec: amount must be in 0..1")?;
        let prior = e
            .life
            .cover_stroke
            .filter(|(s, _)| *s == stroke)
            .and_then(|(_, id)| e.life.intent.cover.iter().find(|c| c.id == id))
            .cloned();
        if prior
            .as_ref()
            .is_some_and(|c| c.species != sp.name() || c.amount != amount)
        {
            return Err(
                "map_spec: cover species and amount must stay fixed during a stroke".into(),
            );
        }
        if let Some(c) = &prior {
            faces.retain(|f| !c.faces.contains(f));
        }
        let mut c = prior.clone().unwrap_or_else(|| CoverEntry {
            id: e.life.intent.issue(),
            species: sp.name().into(),
            faces: vec![],
            amount,
        });
        let (made, no) = sim.edit(|edit| {
            edit.paint(
                Cover::Stand(sp),
                &faces.iter().copied().map(site).collect::<Vec<_>>(),
                amount,
            )
        });
        refused = no.len();
        faces.retain(|f| !no.iter().any(|(s, _)| *s == site(*f)));
        painted = faces.len();
        if painted > 0 {
            mode_before = authored(e);
            if let Some(old) = prior {
                removed.push(Entry::Cover(old));
            }
            c.faces.extend(faces);
            e.life.intent.put(Entry::Cover(c.clone()));
            let r = e
                .life
                .ids
                .entry(c.id)
                .or_insert_with(|| RuntimeId::Cover(vec![]));
            if let RuntimeId::Cover(ids) = r {
                ids.extend(made);
            }
            e.life.cover_stroke = Some((stroke, c.id));
            added.push(Entry::Cover(c));
        }
    }
    let txn = e.undo.open_or_extend(
        Some(stroke),
        if clear { "Clear cover" } else { "Paint cover" },
    );
    let id = txn.id;
    let life = txn
        .life
        .get_or_insert_with(|| change(vec![], vec![], vec![], mode_before));
    for old in removed {
        if let Some(i) = life.added.iter().position(|a| a.id() == old.id()) {
            life.added.remove(i);
        } else if !life.removed.iter().any(|a| a.id() == old.id()) {
            life.removed.push(old);
        }
    }
    for new in added {
        life.added.retain(|a| a.id() != new.id());
        life.added.push(new);
    }
    txn.bytes = life
        .removed
        .iter()
        .chain(&life.added)
        .map(|a| serde_json::to_vec(a).map_or(0, |v| v.len()))
        .sum();
    if cmd["end"].as_bool().unwrap_or(false) {
        e.undo.close(&cfg);
        e.life.cover_stroke = None;
    }
    commit(e);
    Ok(json!({"ok":true,"txn":id,"painted":painted,"cleared":cleared,"refused":refused,"mode":e.life.intent.mode.name()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel::{
        Config,
        map::{self, MapMeta},
    };
    use cubarium_voxel_sim::{found::LayerConfig, params::Params};

    fn host(width: u32) -> (Session, Loop) {
        let options = SessionOptions {
            feed: false,
            exec: SimParams {
                threads: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let session = Session::new(options.clone());
        let (tx, _rx) = mpsc::channel();
        let mut host = Loop::new(options, tx, session.shared.clone());
        let cfg = Config {
            width,
            height: 24,
            depth: if width == 512 { 512 } else { 32 },
            voxel_m: 0.25,
            ..Config::default()
        };
        let world = map::flat_blank(cfg.clone(), Some(0.75)).unwrap();
        let meta = MapMeta::new("hand", &world);
        let layers = LayerConfig::new(&Params::defaults(), cfg.voxel_m);
        let (flora, fauna) = layers.layers();
        host.install_mode(
            Prepared {
                world,
                flora,
                fauna,
                label: "hand".into(),
                exec: SimParams {
                    world: cfg,
                    threads: 1,
                    ..Default::default()
                },
            },
            0,
            None,
            true,
        );
        let mut e = lock(&session.editor);
        e.current = Some(Current {
            meta,
            size: "small".into(),
        });
        e.water.stage = crate::session::map_water::Stage::Live;
        drop(e);
        (session, host)
    }
    #[test]
    fn hand_ids_place_move_remove_and_pick_the_live_body() {
        let (session, mut host) = host(64);
        assert!(
            host.hand_edit("life_remove", &json!({"id":999}))
                .unwrap_err()
                .starts_with("map_life_id")
        );
        let placed = host
            .hand_edit(
                "life_place",
                &json!({"kind":"animal","code":Founder::Browser.name(),"at":{"face":[30,2,20]}}),
            )
            .unwrap();
        let id = placed["id"].as_u64().unwrap();
        let runtime = {
            let e = lock(&session.editor);
            match e.life.ids[&id] {
                RuntimeId::Animal(id) => id,
                _ => panic!("body"),
            }
        };
        assert_eq!(session.map_life_pick(&json!({"animal":runtime}))["id"], id);
        host.hand_edit("life_move", &json!({"id":id,"at":{"face":[35,2,20]}}))
            .unwrap();
        assert_eq!(
            host.run
                .as_ref()
                .unwrap()
                .sim
                .fauna()
                .view()
                .animals
                .iter()
                .find(|a| a.id == runtime)
                .unwrap()
                .site,
            site([35, 2, 20])
        );
        assert_eq!(
            host.hand_edit("life_remove", &json!({"id":id})).unwrap()["removed"][0]["id"],
            id
        );
        assert!(
            host.run
                .as_ref()
                .unwrap()
                .sim
                .fauna()
                .view()
                .animals
                .is_empty()
        );
    }
    #[test]
    fn hand_den_removal_takes_its_members_and_rows_use_display_names() {
        let (session, mut host) = host(64);
        let den = host
            .hand_edit(
                "life_den",
                &json!({"code":Founder::Chorister.name(),"face":[30,2,20]}),
            )
            .unwrap();
        let id = den["den"]["id"].as_u64().unwrap();
        let members = den["members"].as_array().unwrap().len();
        assert!(members > 0);
        let catalog = session.map_life_catalog();
        assert!(
            catalog["lineages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["display"] == "Veilhound")
        );
        let messages = den["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["message"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(!messages.contains(Founder::Chorister.name()));
        let removed = host.hand_edit("life_remove", &json!({"id":id})).unwrap();
        assert_eq!(removed["removed"].as_array().unwrap().len(), members + 1);
        assert!(
            host.run
                .as_ref()
                .unwrap()
                .sim
                .fauna()
                .view()
                .animals
                .is_empty()
        );
        assert!(lock(&session.editor).life.intent.dens.is_empty());
    }
    #[test]
    fn hand_refused_entry_repair_places_it_and_failure_keeps_its_original_face() {
        let (session, mut host) = host(64);
        let mut e = lock(&session.editor);
        let entry = Entry::Animal(AnimalEntry {
            id: 1,
            lineage: Founder::Browser.name().into(),
            stage: AnimalStage::Adult,
            at: AnimalAt::Face([30, 23, 20]),
            heading_rad: 0.0,
            fullness: None,
            pack: None,
        });
        let sim = &mut host.run.as_mut().unwrap().sim;
        let placed = restore_entries(&mut e, sim, &[entry.clone()]);
        assert_eq!(placed.refused.len(), 1);
        assert!(e.life.ids.is_empty());
        let dir =
            std::env::temp_dir().join(format!("cubarium-hand-refused-{}", std::process::id()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        map::save_map(
            &dir,
            sim.world(),
            &e.current.as_ref().unwrap().meta,
            None,
            None,
        )
        .unwrap();
        let (meta, loaded) = map::load_map(&dir).unwrap();
        e.life.intent = intent::parse(meta.population_intent.as_ref().unwrap()).unwrap();
        let layer = LayerConfig::new(&Params::defaults(), loaded.config().voxel_m);
        let again = intent::apply(loaded, &layer, &e.life.intent, &()).unwrap();
        assert_eq!(
            again.refused, placed.refused,
            "loaded refused entry is checked again with its reason"
        );
        assert_eq!(e.life.intent.get(1), Some(entry));
        drop(e);
        assert!(
            host.hand_edit("life_move", &json!({"id":1,"at":{"face":[31,23,20]}}))
                .is_err()
        );
        assert!(
            session.map_checks()["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["check"] == "place"
                    && r["group"] == "errors"
                    && !r["message"].as_str().unwrap().is_empty())
        );
        assert_eq!(
            lock(&session.editor).life.intent.get(1).unwrap().face(),
            Some([30, 23, 20])
        );
        host.hand_edit("life_move", &json!({"id":1,"at":{"face":[31,2,20]}}))
            .unwrap();
        assert!(lock(&session.editor).life.ids.contains_key(&1));
    }
    #[test]
    fn hand_terrain_revision_does_not_retry_refused_life() {
        let (session, mut host) = host(64);
        let mut e = lock(&session.editor);
        e.life.intent.issue();
        e.life.intent.put(Entry::Animal(AnimalEntry {
            id: 1,
            lineage: Founder::Browser.name().into(),
            stage: AnimalStage::Adult,
            at: AnimalAt::Face([30, 23, 20]),
            heading_rad: 0.0,
            fullness: None,
            pack: None,
        }));
        e.life.auto_for_epoch = Some(e.life.layers_epoch);
        e.revisions.t += 1;
        drop(e);
        host.map_life_poll();
        assert!(
            lock(&session.editor).life.auto.is_none(),
            "a brush alone must not schedule a snapshot/re-apply"
        );
    }
    #[test]
    fn hand_removal_rows_accumulate_by_transaction_and_undo_drops_one() {
        let (session, host) = host(64);
        let sim = &host.run.as_ref().unwrap().sim;
        let mut e = lock(&session.editor);
        e.checks.config.removed_rows_max = 2;
        let entry = Entry::Den(DenEntry {
            id: 1,
            lineage: Founder::Chorister.name().into(),
            face: [30, 2, 20],
        });
        for txn in 1..=3 {
            removed_row(&mut e, sim, txn, &[entry.clone()]);
        }
        let value = e.checks.value(e.revisions);
        let ids: Vec<_> = value["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["removed_by_edit:txn2", "removed_by_edit:txn3"]);
        drop_removed_row(&mut e, 2, 0);
        assert_eq!(e.life.removed_rows.len(), 1);
    }
    #[test]
    fn hand_route_cache_ages_on_geometry_and_not_population_or_ticks() {
        let (session, host) = host(64);
        let mut e = lock(&session.editor);
        e.checks.route_cache = Some(checks::RouteCache {
            t: e.revisions.t,
            water: e.revisions.water,
            tick: 7,
            ..Default::default()
        });
        e.revisions.p += 1;
        assert_eq!(life_state(&e)["route_cache"]["state"], "current");
        assert_eq!(life_state(&e)["route_cache"]["as_of_tick"], 7);
        e.revisions.water += 1;
        assert_eq!(life_state(&e)["route_cache"]["state"], "out_of_date");
        assert_eq!(host.run.as_ref().unwrap().sim.world().tick(), 0);
    }
    #[test]
    #[ignore = "study: measure inline placement checks at w512"]
    fn hand_placement_cost_w512() {
        let (session, mut host) = host(512);
        for cached in [false, true] {
            if cached {
                let mut e = lock(&session.editor);
                let mut cache = checks::RouteCache {
                    t: e.revisions.t,
                    water: e.revisions.water,
                    tick: 42,
                    ..Default::default()
                };
                cache.faces[Founder::Browser.index()] = Some(Arc::new(
                    (0..8).map(|i| site([100 + i * 4, 2, 100])).collect(),
                ));
                e.checks.route_cache = Some(cache);
            }
            let mut elapsed = Duration::ZERO;
            for i in 0..8 {
                let start = Instant::now();
                host.hand_edit("life_place",&json!({"kind":"animal","code":Founder::Browser.name(),"at":{"face":[100+i*4,2,100]}})).unwrap();
                elapsed += start.elapsed();
            }
            eprintln!(
                "w512x24x512 cached={cached}: {:.3} ms per placement (8 placements, validation + inline rows + transaction)",
                elapsed.as_secs_f64() * 1000.0 / 8.0
            );
        }
    }
}
