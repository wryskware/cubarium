//! MAP-LIFE's own checks on population intent (contract §2): freeze then apply keeps the
//! entries, refusals stay in the intent, `P#` ignores entry order, and parse refuses by name.
//! A small hand-built world; no tuned number is asserted.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config, Material};
use cubarium_voxel_fauna::FaunaConfig;
use cubarium_voxel_flora::FloraConfig;

const W: u32 = 64;
const H: u32 = 24;
const D: u32 = 32;
const V: f64 = 0.25;

/// A soil plain (support at y = 2) with a low rock roof at `y 6..=7` over `x 8..=15, z 8..=15`.
fn world() -> World {
    let mut w = World::empty(Config { width: W, height: H, depth: D, voxel_m: V, ..Config::default() });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
            if (8..=15).contains(&x) && (8..=15).contains(&z) {
                for y in 6..=7 {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    w
}

fn layers() -> LayerConfig {
    LayerConfig { flora: FloraConfig::for_voxel_size(V), fauna: FaunaConfig::default() }
}

fn adult() -> BodySpec {
    BodySpec { stage: BodyStage::Adult, fullness: Some(0.8), stomach: None, group: Group::Auto, heading_rad: 0.5, ..BodySpec::default() }
}

/// A world with a pack (den, breeder, a second adult, a pup), a lone browser and two plants.
fn populated() -> (World, Flora, Fauna) {
    let world = world();
    let (mut flora, mut fauna) = layers().layers();
    {
        let mut e = Edit::new(&world, &mut flora, &mut fauna);
        e.place_plant(Species::Bloomcrown, At::Column { x: 40, z: 6 }, PlantStage::Mature).unwrap();
        e.place_plant(Species::Bloomcrown, At::Column { x: 44, z: 6 }, PlantStage::Seedling).unwrap();
        crate::habitat::found_group_at(
            &world, e.fauna, Founder::Chorister, Site { x: 30, y: 2, z: 20 },
            cubarium_voxel_fauna::StartingStores::FULL, Some(3), 0.5,
        ).unwrap();
        e.place_animal(Founder::Browser, At::Column { x: 50, z: 26 }, adult()).unwrap();
    }
    (world, flora, fauna)
}

fn bodies_of(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count()
}

#[test]
fn an_authored_den_by_itself_founds_a_bonded_group() {
    let face = [30, 2, 20];
    let intent = PopulationIntent {
        mode: Mode::Authored,
        next_id: 2,
        dens: vec![DenEntry { id: 1, lineage: Founder::Chorister.name().into(), face }],
        ..PopulationIntent::default()
    };
    let applied = apply(world(), &layers(), &intent, &()).unwrap();
    assert!(applied.refused.is_empty(), "{:?}", applied.refused);
    let read = cubarium_voxel_fauna::social::groups(&applied.fauna);
    assert_eq!(read.pairs(), 1);
    let group = &read.groups[0];
    assert!(group.grown.iter().all(|&id| applied.fauna.den_of(id) == Some(site(face))));
}

#[test]
fn freeze_then_apply_keeps_the_entries_and_refusals_stay_in_the_intent() {
    let (world, flora, fauna) = populated();
    let mut next = 0;
    let mut intent = freeze(&world, &flora, &fauna, &mut next).intent;
    assert_eq!(intent.mode, Mode::Authored);
    assert_eq!(intent.dens.len(), cubarium_voxel_fauna::social::groups(&fauna).groups.len());
    assert_eq!(intent.animals.len(), fauna.view().animals.len());
    assert_eq!(intent.plants.len(), flora.view().stands.len());
    // Editor ids are positive, distinct and below next_id.
    let mut all: Vec<u64> = intent.dens.iter().map(|d| d.id).chain(intent.animals.iter().map(|a| a.id))
        .chain(intent.plants.iter().map(|p| p.id)).chain(intent.extras.iter().map(|x| x.id)).collect();
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n);
    assert!(all.iter().all(|&id| id > 0 && id < next));
    assert_eq!(next, intent.next_id, "freeze leaves next_id where the counter is");
    let members: Vec<_> = intent.animals.iter().filter(|a| a.pack.is_some()).collect();
    assert_eq!(members.len(), 3, "the pack's three members name its den");

    // An entry no check takes: a plant on the bare rock roof.
    let bad = intent.next_id;
    intent.next_id += 1;
    intent.plants.push(PlantEntry { id: bad, species: "bloomcrown".into(), face: [12, 7, 12], stage: PlantStage::Seedling, wood_frac: None });
    let before = intent.clone();

    let applied = apply(world.clone(), &layers(), &intent, &()).expect("unwatched");
    assert_eq!(intent, before, "apply never edits the intent: refused entries stay");
    assert_eq!(applied.refused.len(), 1, "{:?}", applied.refused);
    assert_eq!((applied.refused[0].id, applied.refused[0].kind), (bad, "plant"));
    assert!(!applied.refused[0].reason.is_empty());
    assert!(!applied.ids.contains_key(&bad));
    assert_eq!(applied.ids.len() + applied.refused.len(), intent.placeable(), "each entry placed or refused");
    assert!(applied.terrain_hash_unchanged(&world));

    // The same life again: counts by kind, lineage and pack.
    assert_eq!(applied.flora.view().stands.len(), flora.view().stands.len());
    for f in [Founder::Chorister, Founder::Browser] {
        assert_eq!(bodies_of(&applied.fauna, f), bodies_of(&fauna, f), "{}", f.name());
    }
    let social = cubarium_voxel_fauna::social::groups(&applied.fauna);
    assert_eq!((social.groups.len(), social.pairs()), (1, 1));
    assert_eq!(social.groups[0].grown.len(), 3);
    assert!(social.groups[0].grown.iter().all(|id| applied.fauna.den_of(*id) == Some(site(before.dens[0].face))));
    let mut again = 0;
    let refrozen = freeze(&applied.world, &applied.flora, &applied.fauna, &mut again).intent;
    assert_eq!(refrozen.entries(), before.entries().with_plants(before.plants.len() - 1));
    assert_eq!(applied.approximate, 0, "the grown group fits its authored sites");
}

#[test]
fn a_member_whose_den_is_refused_is_refused_too() {
    let (world, flora, fauna) = populated();
    let mut next = 1;
    let mut intent = freeze(&world, &flora, &fauna, &mut next).intent;
    intent.dens[0].face = [12, H + 4, 12]; // above the world: no face to stand on
    let applied = apply(world, &layers(), &intent, &()).unwrap();
    let den = intent.dens[0].id;
    assert!(applied.refused.iter().any(|r| r.id == den && r.kind == "den"));
    for m in intent.animals.iter().filter(|a| a.pack == Some(den)) {
        assert!(applied.refused.iter().any(|r| r.id == m.id), "member {} refused", m.id);
    }
    assert!(cubarium_voxel_fauna::social::groups(&applied.fauna).groups.is_empty());
}

#[test]
fn a_stopped_apply_is_cancelled() {
    struct Stop;
    impl FoundingWatch for Stop {
        fn go_on(&self) -> bool {
            false
        }
    }
    let (world, flora, fauna) = populated();
    let intent = freeze(&world, &flora, &fauna, &mut 1).intent;
    assert!(apply(world, &layers(), &intent, &Stop).is_err());
}

#[test]
fn the_digest_ignores_entry_order_and_sees_every_change() {
    let (world, flora, fauna) = populated();
    let intent = freeze(&world, &flora, &fauna, &mut 1).intent;
    let mut shuffled = intent.clone();
    shuffled.animals.reverse();
    shuffled.plants.reverse();
    assert_eq!(digest(&intent), digest(&shuffled));
    let d = digest(&intent);
    assert_eq!(d.len(), 64);
    assert!(d.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    let mut moved = intent.clone();
    moved.plants[0].face[0] += 1;
    assert_ne!(digest(&moved), d);
    let mut mode = intent.clone();
    mode.mode = Mode::Automatic;
    assert_ne!(digest(&mode), d);
}

#[test]
fn parse_round_trips_and_refuses_by_name() {
    let (world, flora, fauna) = populated();
    let intent = freeze(&world, &flora, &fauna, &mut 1).intent;
    let value = serde_json::to_value(&intent).unwrap();
    assert_eq!(parse(&value).unwrap(), intent);
    assert_eq!(value["animals"][0]["at"]["face"].as_array().map(Vec::len), Some(3));
    let refuse = |edit: &dyn Fn(&mut serde_json::Value), word: &str| {
        let mut v = value.clone();
        edit(&mut v);
        let why = parse(&v).expect_err(word);
        assert!(why.contains(word), "{why} names {word}");
    };
    refuse(&|v| v["version"] = 2.into(), "version");
    refuse(&|v| v["animals"][0]["lineage"] = "wolf".into(), "wolf");
    refuse(&|v| v["plants"][0]["species"] = "oak".into(), "oak");
    refuse(&|v| v["plants"][0]["id"] = v["plants"][1]["id"].clone(), "repeated");
    refuse(&|v| v["animals"][0]["pack"] = 999_999.into(), "no den");
}

impl Applied {
    fn terrain_hash_unchanged(&self, before: &World) -> bool {
        self.world.terrain_hash() == before.terrain_hash()
    }
}

impl EntryCounts {
    fn with_plants(mut self, plants: usize) -> Self {
        self.plants = plants;
        self
    }
}

#[test]
fn hand_freeze_ids_resolve_to_every_frozen_runtime_kind() {
    let (world,flora,fauna) = populated();
    let frozen = freeze(&world,&flora,&fauna,&mut 1);
    assert_eq!(frozen.ids.len(),frozen.intent.placeable());
    for (id,r) in &frozen.ids {
        assert!(frozen.intent.get(*id).is_some());
        match r {
            RuntimeId::Plant(id) => assert!(flora.view().stands.iter().any(|s| s.id == *id)),
            RuntimeId::Animal(id) => assert!(fauna.view().animals.iter().any(|s| s.id == *id)),
            RuntimeId::Pack(id) => assert!(fauna.den_of(*id).is_some()),
            RuntimeId::Eggs(s) => assert!(fauna.view().clutches.iter().any(|c| c.site == *s)),
            RuntimeId::Cover(ids) => assert!(ids.iter().all(|id| flora.view().stands.iter().any(|s| s.id == *id))),
            RuntimeId::Seeds(_) => panic!("fixture has no seed entry"),
        }
    }
    assert_eq!(frozen.ids.values().filter(|r| matches!(r,RuntimeId::Pack(_))).count(),cubarium_voxel_fauna::social::groups(&fauna).groups.len());
    assert_eq!(frozen.ids.values().filter(|r| matches!(r,RuntimeId::Animal(_))).count(),fauna.view().animals.len());
}

#[test]
fn hand_around_keeps_the_designated_den_and_deducts_scaled_counts() {
    let (world,flora,fauna) = populated();
    let fixed = freeze(&world,&flora,&fauna,&mut 1).intent;
    let mut layers = layers();
    layers.fauna.founding.reference_land_m2 = 0.0; // unscaled, hand-built request
    let mut counts = [0;Founder::COUNT]; counts[Founder::Chorister.index()] = 1;
    let prepared = crate::found::WaterPrepared { revision:world.water_digest(),pre:crate::habitat::PreRoll::from_standing(&world),mid_shower:None };
    let crate::found::TerrainFounding::Founded(f) = crate::found::place_life_judged(&world,&prepared,&crate::found::Population::Around(Box::new(fixed.clone())),&layers,counts,1,&(),|_| true) else { panic!("authored plus fill founded"); };
    assert_eq!(cubarium_voxel_fauna::social::groups(&f.fauna).groups.len(),1,"designated den counts toward the requested pack total");
    let g = cubarium_voxel_fauna::social::groups(&f.fauna);
    assert_eq!(f.fauna.den_of(g.groups[0].label), Some(site(fixed.dens[0].face)));
    let frozen = freeze_around(&f.world,&f.flora,&f.fauna,&fixed,&f.placed.ids,&mut fixed.next_id.clone());
    for entry in fixed.all() { assert_eq!(frozen.intent.get(entry.id()),Some(entry)); }
    for p in &fixed.plants {
        let RuntimeId::Plant(id) = f.placed.ids[&p.id] else { panic!("plant placed"); };
        assert_eq!(f.flora.view().stands.iter().filter(|s| face(s.site) == p.face).map(|s| s.id).collect::<Vec<_>>(),vec![id],"automatic stands avoid authored faces");
    }
    assert!(matches!(crate::found::Population::of_map(&{
        let mut m = cubarium_voxel::map::MapMeta::new("around",&world);
        let mut i = fixed; i.mode = Mode::Automatic; m.population_intent = Some(serde_json::to_value(i).unwrap()); m
    }).unwrap(),crate::found::Population::Around(_)));
}

#[test]
fn hand_freeze_around_keeps_cover_patches_without_duplicate_stands() {
    for field in [false,true] {
        let world = world();
        let mut layers = layers(); layers.flora.groundcover_field = field;
        let fixed = PopulationIntent { mode:Mode::Authored,next_id:2,cover:vec![CoverEntry { id:1,species:Species::Springturf.name().into(),faces:vec![[40,2,20]],amount:0.5 }],..Default::default() };
        let applied = apply(world,&layers,&fixed,&()).unwrap();
        assert!(applied.refused.is_empty(),"{:?}",applied.refused);
        let frozen = freeze_around(&applied.world,&applied.flora,&applied.fauna,&fixed,&applied.ids,&mut 2);
        assert_eq!(frozen.intent.cover,fixed.cover);
        assert!(frozen.intent.plants.is_empty(),"a stand already owned by a cover entry must not be frozen twice");
    }
}

#[test]
fn map_compat_old_population_keeps_intent_and_detects_edits() {
    let intent = PopulationIntent { mode: Mode::Authored, ..PopulationIntent::default() };
    let json = serde_json::to_string(&intent).unwrap();
    let older = json.replace("\"counts\":null,", "");
    assert_ne!(json, older);
    let value: serde_json::Value = serde_json::from_str(&older).unwrap();
    let mut h = Sha256::new();
    h.update(DIGEST_DOMAIN);
    h.update(older.as_bytes());
    let key = format!("{:x}", h.finalize());
    let world = cubarium_voxel::map::flat_blank(Config { width: 4, height: 6, depth: 3, ..Config::default() }, Some(1.0)).unwrap();
    let mut meta = cubarium_voxel::map::MapMeta::new("old population", &world);
    meta.population_intent = Some(value.clone());
    meta.population_digest = Some(key);
    assert!(matches!(crate::found::Population::of_map(&meta), Ok(crate::found::Population::Authored(_))), "old intent with a missing defaulted field is accepted");
    meta.population_intent.as_mut().unwrap()["mode"] = serde_json::json!("none");
    assert!(crate::found::Population::of_map(&meta).unwrap_err().contains("population_digest"));
}
