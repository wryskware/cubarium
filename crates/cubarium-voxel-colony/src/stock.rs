//! **Stocks** (colony P1 §2.2): what the colony holds, in the sim's own units, each with
//! exactly one owner.
//!
//! A stock is never kilograms. It is one of:
//! - [`Stock::Bio`]: the plants' `Taken` triple (organic, mineral, energy), tagged with the
//!   animals' food class ([`BioFood`]) so a gut puts it in the right pool;
//! - [`Stock::Meal`]: a list of class lots and a cooked flag (only J-CRAFT makes one);
//! - [`Stock::Cells`]: stone or spoil counted in cells, with the dug faces' life
//!   ([`DugParcel`]s, FLORA-TAKE's `excavate`) riding with it;
//! - [`Stock::Water`]: cubic metres (the last P1 item);
//! - [`Stock::Spears`]: whole spears, each with the wood and stone it was made of;
//! - [`Stock::Goods`] (CRAFT-SIM): the ship's goods, counted whole ([`Goods`]: plastic film in
//!   sheets, scrap metal in pieces). They land in the landing's store with the party's food and
//!   are used up by building (`crate::buildings::SitePart`); they carry no organic matter,
//!   mineral or energy, and a store counts them in its cells room as it does spears.
//!
//! **One owner each** ([`Owner`]): a carry, a loose item, a store lot, a blueprint cell's
//! supplied stock, a built cell's embodied stock, or a pending op. The owners hold their stocks
//! **by value** ([`Held`]: a stock and its id), so moving a stock is moving the value — nothing
//! copies one — and the codec refuses a save in which two owners hold one id.
//!
//! **Split and merge** keep every component. A bio or meal split is pro rata by organic matter
//! (its mineral and energy in the same fraction, the plants' rule), the remainder what is left:
//! the two parts sum to the whole to rounding (one ulp per component). A cells split counts
//! whole cells and moves whole parcels (none is scaled), so it is exact; a water split is by m³.
//! A merge adds component by component, and only stocks of one [`LotKey`] merge.

use cubarium_voxel::Material;
use cubarium_voxel_fauna::ItemUnits;
pub use cubarium_voxel_flora::{DugParcel, FloraConfig, Taken};
use serde::{Deserialize, Serialize};

/// A stock's identity: from [`crate::ColonyIds`], never reused. The record ids (stocks, ops,
/// designations, buildings, stores) share one counter.
pub type StockId = u64;

/// A voxel cell, `[x, y, z]`, `x` wrapped onto the ring (canonical).
pub type Cell = [u32; 3];

/// A bio stock's food class, as the animals' guts name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BioFood {
    /// A stand's fruit (the gut's `Fruit` pool).
    Fruit,
    /// Meat: carrion butchered off a site's pool (the gut's `Carrion` pool).
    Meat,
    /// Wood: a felled stand's carried wood, or dead wood. No gut takes it.
    Wood,
}

impl BioFood {
    /// The gut pool this class goes into, or `None` (wood is not food).
    pub fn gut(self) -> Option<cubarium_voxel_fauna::Food> {
        match self {
            BioFood::Fruit => Some(cubarium_voxel_fauna::Food::Fruit),
            BioFood::Meat => Some(cubarium_voxel_fauna::Food::Carrion),
            BioFood::Wood => None,
        }
    }

    pub fn item(self) -> Item {
        match self {
            BioFood::Fruit => Item::Fruit,
            BioFood::Meat => Item::Meat,
            BioFood::Wood => Item::Wood,
        }
    }
}

/// One class lot: a food class and its triple.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    pub food: BioFood,
    pub amount: Taken,
}

/// The actual materials in one finished tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spear {
    pub wood: Taken,
    pub stone: u32,
    pub parcels: Vec<DugParcel>,
}

/// **CRAFT-SIM: the ship's goods**, counted whole (Wrysk, 2026-12-08: the grill uses "some like
/// scrap metal ... make sure the metal item is generic enough that other buildings or crafting
/// might require it early on. plastic film i think is already generic enough").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goods {
    /// Plastic film, in sheets (a cistern's liner).
    Film,
    /// Scrap metal, in pieces (a grill's grate).
    ScrapMetal,
}

impl Goods {
    pub fn item(self) -> Item {
        match self {
            Goods::Film => Item::Film,
            Goods::ScrapMetal => Item::ScrapMetal,
        }
    }

    /// The unit one is counted in, as the colony window shows it.
    pub fn unit(self) -> &'static str {
        match self {
            Goods::Film => "sheet",
            Goods::ScrapMetal => "piece",
        }
    }
}

/// **A stock** (module note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stock {
    /// Organic matter, its mineral and its energy, of one food class.
    Bio { food: BioFood, amount: Taken },
    /// A meal: its class lots (each digests in its own pool) and whether it was cooked.
    Meal { parts: Vec<Lot>, cooked: bool },
    /// Cells of one solid material (stone, spoil), with the life of the faces they were dug
    /// from (a parcel per dug face, empty ones dropped).
    Cells { material: Material, count: u32, parcels: Vec<DugParcel> },
    /// Water, cubic metres.
    Water { m3: f64 },
    Spears(Vec<Spear>),
    /// CRAFT-SIM: `count` whole sheets or pieces of the ship's goods.
    Goods { goods: Goods, count: u32 },
}

/// What stocks merge: one key, one lot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LotKey {
    Bio(BioFood),
    Meal { cooked: bool },
    /// Cells of the material with this code (`Material as u8`).
    Cells(u8),
    Water,
    Spear,
    Goods(Goods),
}

/// **What a store's room is counted in** for a stock (FOOD-STAPLE): its own unit
/// ([`Stock::qty`]): organic units (bio, meals), cells (stone, spoil) or m³ (water). A store
/// has a capacity in each ([`crate::buildings::Store`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    #[default]
    Organic,
    Cells,
    M3,
}

/// An item: the UI's name for a stock's kind (roadmap §5 P1: fruit, wood, stone, meat, a meal;
/// water as a volume), plus spoil.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    Fruit,
    Wood,
    Stone,
    Meat,
    Meal,
    /// Dug soil.
    Spoil,
    Water,
    Spear,
    /// CRAFT-SIM: plastic film, sheets.
    Film,
    /// CRAFT-SIM: scrap metal, pieces. Named as the colony window shows it.
    #[serde(rename = "scrap metal")]
    ScrapMetal,
}

impl Item {
    pub const ALL: [Item; 10] = [Item::Fruit, Item::Wood, Item::Stone, Item::Meat, Item::Meal, Item::Spoil, Item::Water, Item::Spear, Item::Film, Item::ScrapMetal];

    /// How much stock one of this item is (the display knob, [`ItemUnits`]): the UI's counts
    /// only (FOOD-STAPLE).
    pub fn unit(self, units: &ItemUnits) -> f64 {
        match self {
            Item::Fruit => units.fruit,
            Item::Wood => units.wood,
            Item::Stone => units.stone,
            Item::Meat => units.meat,
            Item::Meal => units.meal,
            Item::Spoil => units.spoil,
            Item::Water => units.water,
            Item::Spear | Item::Film | Item::ScrapMetal => 1.0,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Item::Fruit => "fruit",
            Item::Wood => "wood",
            Item::Stone => "stone",
            Item::Meat => "meat",
            Item::Meal => "meal",
            Item::Spoil => "spoil",
            Item::Water => "water",
            Item::Spear => "spear",
            Item::Film => "film",
            Item::ScrapMetal => "scrap metal",
        }
    }
}

/// A stock and its id: what an owner holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub id: StockId,
    pub stock: Stock,
}

/// **Where a stock is** (one owner each; §2.2.2): an address, for receipts, queries and the
/// validator's messages. The owners hold their stocks by value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// A colonist's hands (its animal id).
    Carry(u64),
    Workshop { building: u64, key: LotKey },
    /// Lying loose in the world (the stock's own id).
    Loose(StockId),
    /// A store's lot.
    StoreLot { store: u64, key: LotKey },
    /// A blueprint cell's supplied stock, until the cell is built.
    Supplied { building: u64, cell: Cell },
    /// A built cell's embodied stock.
    Embodied { building: u64, cell: Cell },
    /// CRAFT-SIM: a building's part (`crate::buildings::SitePart`), supplied or embodied.
    Part { building: u64, key: LotKey },
    /// A pending op ([`crate::ops::Op`]).
    Op(u64),
}

fn add(a: &mut Taken, b: Taken) {
    a.organic += b.organic;
    a.mineral += b.mineral;
    a.energy += b.energy;
}

/// `organic` of `t` split off, its mineral and energy pro rata; the whole of it when that is
/// all (or more), so no float dust is left. `t` keeps the rest.
pub fn split_taken(t: &mut Taken, organic: f64) -> Taken {
    if !(organic > 0.0) {
        return Taken::default();
    }
    if organic >= t.organic {
        return std::mem::take(t);
    }
    let f = organic / t.organic;
    let part = Taken { organic, mineral: t.mineral * f, energy: t.energy * f };
    t.organic -= part.organic;
    t.mineral -= part.mineral;
    t.energy -= part.energy;
    part
}

fn taken_ok(t: &Taken) -> bool {
    [t.organic, t.mineral, t.energy].iter().all(|v| v.is_finite() && *v >= 0.0)
}

impl Stock {
    /// A bio stock.
    pub fn bio(food: BioFood, amount: Taken) -> Stock {
        Stock::Bio { food, amount }
    }

    /// `count` cells of `material`, with no parcel.
    pub fn cells(material: Material, count: u32) -> Stock {
        Stock::Cells { material, count, parcels: Vec::new() }
    }

    /// CRAFT-SIM: `count` of the ship's `goods`.
    pub fn goods(goods: Goods, count: u32) -> Stock {
        Stock::Goods { goods, count }
    }

    pub fn key(&self) -> LotKey {
        match self {
            Stock::Bio { food, .. } => LotKey::Bio(*food),
            Stock::Meal { cooked, .. } => LotKey::Meal { cooked: *cooked },
            Stock::Cells { material, .. } => LotKey::Cells(*material as u8),
            Stock::Spears(_) => LotKey::Spear,
            Stock::Water { .. } => LotKey::Water,
            Stock::Goods { goods, .. } => LotKey::Goods(*goods),
        }
    }

    /// Its item kind: soil cells are spoil, every other solid stone.
    pub fn item(&self) -> Item {
        match self {
            Stock::Bio { food, .. } => food.item(),
            Stock::Meal { .. } => Item::Meal,
            Stock::Cells { material: Material::Soil, .. } => Item::Spoil,
            Stock::Cells { .. } => Item::Stone,
            Stock::Spears(_) => Item::Spear,
            Stock::Water { .. } => Item::Water,
            Stock::Goods { goods, .. } => goods.item(),
        }
    }

    /// Its quantity in its own unit: organic units (bio, meal), cells, or m³.
    pub fn qty(&self) -> f64 {
        match self {
            Stock::Bio { amount, .. } => amount.organic,
            Stock::Meal { parts, .. } => parts.iter().map(|l| l.amount.organic).sum(),
            Stock::Cells { count, .. } => f64::from(*count),
            Stock::Spears(s) => s.len() as f64,
            Stock::Water { m3 } => *m3,
            Stock::Goods { count, .. } => f64::from(*count),
        }
    }

    /// What a store's room counts it in ([`Measure`]; [`Stock::qty`] is in it).
    pub fn measure(&self) -> Measure {
        match self {
            Stock::Bio { .. } | Stock::Meal { .. } => Measure::Organic,
            Stock::Cells { .. } => Measure::Cells,
            Stock::Spears(_) | Stock::Goods { .. } => Measure::Cells,
            Stock::Water { .. } => Measure::M3,
        }
    }

    /// Its quantity in item units ([`Item::unit`]): the UI's count only.
    pub fn items(&self, units: &ItemUnits) -> f64 {
        let u = self.item().unit(units);
        if u > 0.0 { self.qty() / u } else { 0.0 }
    }

    /// Nothing in it: no organic, mineral or energy, no cells, no water.
    pub fn is_empty(&self) -> bool {
        match self {
            Stock::Bio { amount, .. } => amount.organic <= 0.0 && amount.mineral <= 0.0 && amount.energy <= 0.0,
            Stock::Meal { parts, .. } => parts.iter().all(|l| l.amount.organic <= 0.0 && l.amount.mineral <= 0.0 && l.amount.energy <= 0.0),
            Stock::Cells { count, parcels, .. } => *count == 0 && parcels.is_empty(),
            Stock::Spears(s) => s.is_empty(),
            Stock::Water { m3 } => *m3 <= 0.0,
            Stock::Goods { count, .. } => *count == 0,
        }
    }

    /// **Its organic matter, mineral and energy** (the colony ledger's currencies): a bio
    /// stock's triple, a meal's lots summed, a cells stock's parcels (every bank, the seeds too,
    /// at the plants' energy densities in `flora`), none for water.
    pub fn taken(&self, flora: &FloraConfig) -> Taken {
        let mut t = Taken::default();
        match self {
            Stock::Bio { amount, .. } => add(&mut t, *amount),
            Stock::Meal { parts, .. } => parts.iter().for_each(|l| add(&mut t, l.amount)),
            Stock::Cells { parcels, .. } => parcels.iter().for_each(|p| add(&mut t, p.total(flora))),
            Stock::Spears(s) => {
                for tool in s {
                    add(&mut t, tool.wood);
                    for p in &tool.parcels {
                        add(&mut t, p.total(flora));
                    }
                }
            },
            Stock::Water { .. } | Stock::Goods { .. } => {}
        }
        t
    }

    /// Its cells, `(material, count)`, for a cells stock.
    pub fn cell_count(&self) -> Option<(Material, u32)> {
        match self {
            Stock::Spears(s) => Some((Material::Rock, s.iter().map(|p| p.stone).sum())),
            Stock::Cells { material, count, .. } => Some((*material, *count)),
            _ => None,
        }
    }

    /// Its water, m³ (zero but for water).
    pub fn m3(&self) -> f64 {
        match self {
            Stock::Water { m3 } => *m3,
            _ => 0.0,
        }
    }

    /// **`want` of it split off** (its own unit, [`Stock::qty`]), `None` when that is nothing.
    /// Bio and meal: pro rata by organic matter (each meal lot in the same fraction), the whole
    /// stock for `want ≥ qty`. Cells: `⌊want⌋` whole cells, at most all, and of its parcels the
    /// share `⌊parcels · cells / count⌋` from the front, whole (all of them with the last cell).
    /// Water: `want` m³, at most all. `self` keeps the rest.
    pub fn split(&mut self, want: f64) -> Option<Stock> {
        if !(want > 0.0) {
            return None;
        }
        let out = match self {
            Stock::Bio { food, amount } => {
                let part = split_taken(amount, want);
                Stock::Bio { food: *food, amount: part }
            }
            Stock::Meal { parts, cooked } => {
                let total: f64 = parts.iter().map(|l| l.amount.organic).sum();
                let whole = want >= total;
                let f = if total > 0.0 { want / total } else { 1.0 };
                let mut out = Vec::with_capacity(parts.len());
                for l in parts.iter_mut() {
                    let take = if whole { f64::INFINITY } else { l.amount.organic * f };
                    let amount = if whole { std::mem::take(&mut l.amount) } else { split_taken(&mut l.amount, take) };
                    out.push(Lot { food: l.food, amount });
                }
                if whole {
                    parts.clear();
                }
                Stock::Meal { parts: out, cooked: *cooked }
            }
            Stock::Cells { material, count, parcels } => {
                let k = (want.floor().min(f64::from(*count))) as u32;
                if k == 0 {
                    return None;
                }
                let n = if k == *count { parcels.len() } else { parcels.len() * k as usize / *count as usize };
                let moved: Vec<DugParcel> = parcels.drain(..n).collect();
                *count -= k;
                Stock::Cells { material: *material, count: k, parcels: moved }
            }
            Stock::Spears(s) => Stock::Spears(s.drain(..(want as usize).min(s.len())).collect()),
            Stock::Goods { goods, count } => {
                let k = (want.floor().min(f64::from(*count))) as u32;
                *count -= k;
                Stock::Goods { goods: *goods, count: k }
            }
            Stock::Water { m3 } => {
                let part = want.min(*m3);
                *m3 -= part;
                if *m3 < 0.0 {
                    *m3 = 0.0;
                }
                Stock::Water { m3: part }
            }
        };
        (!out.is_empty()).then_some(out)
    }

    /// **`other` merged into it**, component by component; `Err(other)` back, unchanged, when
    /// their keys differ ([`Stock::key`]).
    pub fn merge(&mut self, other: Stock) -> Result<(), Stock> {
        if self.key() != other.key() {
            return Err(other);
        }
        match (self, other) {
            (Stock::Bio { amount, .. }, Stock::Bio { amount: b, .. }) => add(amount, b),
            (Stock::Meal { parts, .. }, Stock::Meal { parts: more, .. }) => {
                for l in more {
                    match parts.iter_mut().find(|p| p.food == l.food) {
                        Some(p) => add(&mut p.amount, l.amount),
                        None => parts.push(l),
                    }
                }
            }
            (Stock::Cells { count, parcels, .. }, Stock::Cells { count: c, parcels: more, .. }) => {
                *count += c;
                parcels.extend(more);
            }
            (Stock::Spears(a), Stock::Spears(b)) => a.extend(b),
            (Stock::Water { m3 }, Stock::Water { m3: m }) => *m3 += m,
            (Stock::Goods { count, .. }, Stock::Goods { count: c, .. }) => *count += c,
            _ => unreachable!("one key, one variant"),
        }
        Ok(())
    }

    /// **The stock's rules** (the codec's and the dev ops' check): every component finite and
    /// not below zero; a cells stock of a solid material; a meal's lots each of a food class once.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Stock::Bio { amount, .. } if !taken_ok(amount) => Err(format!("a bio stock of {amount:?}")),
            Stock::Meal { parts, .. } => {
                if let Some(l) = parts.iter().find(|l| !taken_ok(&l.amount)) {
                    return Err(format!("a meal lot of {:?}", l.amount));
                }
                let mut foods: Vec<BioFood> = parts.iter().map(|l| l.food).collect();
                foods.sort();
                if foods.windows(2).any(|w| w[0] == w[1]) {
                    return Err("a meal holds one food class twice".into());
                }
                Ok(())
            }
            Stock::Spears(s) if s.iter().any(|p| !taken_ok(&p.wood) || p.stone == 0) => Err("invalid spear materials".into()),
            Stock::Cells { material, .. } if !material.is_solid() => Err(format!("a cells stock of {material:?}")),
            Stock::Water { m3 } if !(m3.is_finite() && *m3 >= 0.0) => Err(format!("a water stock of {m3} m3")),
            _ => Ok(()),
        }
    }
}
