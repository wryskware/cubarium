//! **WORLD-EDIT: plants placed, removed, lifted and set down at will** (Wrysk, 2026-10-09).
//! The plant half of the edit API; `cubarium_voxel_sim::edit` is the whole-world front.
//!
//! Edits run between ticks only, like [`Flora::apply`]; a refused edit changes nothing.
//!
//! **Validity** is the founding seeder's own rule (`habitat::suitable`): the species'
//! establishment gates on the site ([`crate::FloraView::establishment_gates`]) — a support
//! face, a free place for the species' [`FaceLayer`], water under its drown depth, standing
//! water where it needs it, light, aeration and substrate — and, for a mature plant, the
//! adult light check ([`crate::adult_light_cover`] ≥ 1). The pore-water gate is read as
//! **"soil or cave damp in the root box"** rather than "wet enough this minute": a dry spell
//! does not refuse a placement the next shower would take. A seed needs a support face with
//! soil (or cave damp) under it: the bank waits for the rest.
//!
//! **Ledger.** A placed plant, a painted cover or a planted seed is booked `seeded_*_in`; a
//! removed one `removed_*_out`, as [`Command::Clear`] books one. A lift books the stand out as
//! `removed_*_out` and a set-down back in as `seeded_*_in`; a move books nothing.

use cubarium_voxel::World;
use serde::{Deserialize, Serialize};

use crate::{FaceLayer, Flora, Ground, Site, Species, Stand, find_stand, seeds};

/// The stage a placed plant arrives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantStage {
    /// One propagule package of the species in the site's seed bank.
    Seed,
    /// A stand at the species' `alive_min` of wood.
    Seedling,
    /// A stand at the founders' largest wood fraction of `wood_max`
    /// (`founder_wood_fractions`).
    Mature,
}

impl PlantStage {
    pub fn parse(s: &str) -> Option<PlantStage> {
        match s {
            "seed" => Some(PlantStage::Seed),
            "seedling" => Some(PlantStage::Seedling),
            "mature" | "adult" => Some(PlantStage::Mature),
            _ => None,
        }
    }
}

/// What a plant placement made.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantPlaced {
    Stand { id: u64 },
    Seeds { site: Site, organic: f64 },
}

/// **A stand held off the world** ([`Flora::lift_stand`]): its whole state. Not saved: a
/// save while it is held saves a copy back where it was lifted ([`Flora::restore_stand_copy`]).
#[derive(Clone, Debug)]
pub struct LiftedStand {
    stand: Stand,
}

impl LiftedStand {
    pub fn stand(&self) -> &Stand {
        &self.stand
    }
    pub fn id(&self) -> u64 {
        self.stand.id
    }
}

impl Flora {
    /// **Whether a `species` plant at `stage` could be on `site`** (module note); `Err` says
    /// why not. `ignore` is a stand id whose place does not count as taken (a move).
    pub fn check_plant_site(&self, world: &World, species: Species, site: Site, stage: PlantStage) -> Result<(), String> {
        self.plant_site(world, species, site, stage, None)
    }

    fn plant_site(&self, world: &World, species: Species, site: Site, stage: PlantStage, ignore: Option<u64>) -> Result<(), String> {
        if self.config.species(species).trophic == crate::Trophic::Saprotroph {
            return Err(format!("the {} grows as a mycelium network, not a plant", species.name()));
        }
        let view = world.view();
        let c = view.config;
        if site.x >= c.width || site.z >= c.depth || site.y + 1 >= c.height {
            return Err("outside the world".into());
        }
        if !view.is_support(i64::from(site.x), site.y, site.z) {
            return Err("not a support face (solid with open air over it)".into());
        }
        let gates = self.view().establishment_gates(&view, site, species);
        if !gates.ground_ok {
            return Err("built ground cannot hold a plant".into());
        }
        if !(gates.soil_voxels > 0 || gates.pore_ok) {
            return Err(format!("no soil under it for a {}", species.name()));
        }
        if stage == PlantStage::Seed {
            return Ok(());
        }
        let place = self.config.face_layer(species);
        if let Ok(i) = find_stand(&self.config, &self.stands, site, place)
            && Some(self.stands[i].id) != ignore
        {
            return Err(format!("the face already holds a {}", self.stands[i].species.name()));
        }
        let sc = self.config.species(species);
        let why = if !gates.depth_ok {
            "under water deeper than it survives"
        } else if !gates.standing_ok {
            "it needs standing water there"
        } else if !gates.aeration_ok {
            "the soil is waterlogged"
        } else if !gates.light_ok {
            "too dark to establish"
        } else if stage == PlantStage::Mature && crate::adult_light_cover(sc, gates.sky_visibility) < 1.0 {
            "too dark for a grown one to keep itself"
        } else {
            return Ok(());
        };
        Err(format!("{why} ({})", species.name()))
    }

    /// The wood a stand of `species` at `stage` arrives with.
    fn stage_wood(&self, species: Species, stage: PlantStage) -> f64 {
        let sc = self.config.species(species);
        match stage {
            PlantStage::Seed | PlantStage::Seedling => sc.alive_min,
            PlantStage::Mature => {
                let f = self.config.founder_wood_fractions.iter().copied().fold(0.0, f64::max);
                (f * sc.wood_max).max(sc.alive_min)
            }
        }
    }

    /// **Place a `species` plant on `site` at `stage`** (module note): the stand's id, or the
    /// seed planted; `Err` with the reason, nothing changed.
    pub fn place_plant(&mut self, world: &World, species: Species, site: Site, stage: PlantStage) -> Result<PlantPlaced, String> {
        self.check_plant_site(world, species, site, stage)?;
        if stage == PlantStage::Seed {
            let sc = self.config.species(species).clone();
            let organic = sc.propagule_package();
            if !(organic > 0.0) {
                return Err(format!("a {} makes no seed", species.name()));
            }
            let mineral = sc.n_tissue * organic;
            let gi = self.ground_slot(site);
            if crate::groundcover::in_field(&self.config, species) {
                // A field species' seed is the face's seed density (GROUNDCOVER-2).
                crate::groundcover_spread::add_seed(&mut self.field, site, species, organic, mineral);
            } else {
                seeds::add_cohort(&mut self.ground[gi], species, organic, mineral, self.tick, &sc);
                if self.ground[gi].seeds.len() == 1 {
                    seeds::schedule(self, site);
                }
            }
            self.ledger.seeded_organic_in += organic;
            self.ledger.seeded_mineral_in += mineral;
            self.ledger.seeded_energy_in += sc.energy_density * organic;
            return Ok(PlantPlaced::Seeds { site, organic });
        }
        let wood = self.stage_wood(species, stage);
        let id = self.ledger.births;
        if !self.seed_founder(site, species, wood) {
            return Err("the plant layer refused the stand".into());
        }
        self.refresh_crowns(Some(world));
        Ok(PlantPlaced::Stand { id })
    }

    /// The ground entry of `site`, provisioned (its mineral booked seeded) when missing.
    fn ground_slot(&mut self, site: Site) -> usize {
        match self.ground.binary_search_by_key(&site, |g| g.site) {
            Ok(i) => i,
            Err(i) => {
                self.ledger.seeded_mineral_in += self.config.initial_mineral;
                self.ground.insert(i, Ground::new(site, self.config.initial_mineral));
                i
            }
        }
    }

    fn stand_index(&self, id: u64) -> Result<usize, String> {
        self.stands.iter().position(|s| s.id == id).ok_or_else(|| format!("no plant {id}"))
    }

    fn book_stand(&mut self, s: &Stand, sign: f64) {
        let organic = s.material();
        let energy = self.config.species(s.species).energy_density * organic;
        if sign > 0.0 {
            self.ledger.seeded_organic_in += organic;
            self.ledger.seeded_mineral_in += s.mineral;
            self.ledger.seeded_energy_in += energy;
        } else {
            self.ledger.removed_organic_out += organic;
            self.ledger.removed_mineral_out += s.mineral;
            self.ledger.removed_energy_out += energy;
        }
    }

    /// **Remove plant `id`**: its material booked `removed_*_out`.
    pub fn remove_stand(&mut self, world: &World, id: u64) -> Result<(), String> {
        let i = self.stand_index(id)?;
        let s = self.stands.remove(i);
        self.book_stand(&s, -1.0);
        self.refresh_crowns(Some(world));
        Ok(())
    }

    /// **Lift plant `id` off the world**, its whole state kept.
    pub fn lift_stand(&mut self, world: &World, id: u64) -> Result<LiftedStand, String> {
        let i = self.stand_index(id)?;
        let stand = self.stands.remove(i);
        self.book_stand(&stand, -1.0);
        self.refresh_crowns(Some(world));
        Ok(LiftedStand { stand })
    }

    /// **Set a lifted plant down on `site`** (a transplant: its state kept, its place the
    /// species' own). Refused, the plant handed back, where it could not grow.
    pub fn set_down_stand(&mut self, world: &World, lifted: LiftedStand, site: Site) -> Result<u64, (LiftedStand, String)> {
        let stage = self.stand_stage(&lifted.stand);
        if let Err(why) = self.check_plant_site(world, lifted.stand.species, site, stage) {
            return Err((lifted, why));
        }
        let mut stand = lifted.stand;
        self.relocate(&mut stand, site);
        let id = self.insert_stand(stand);
        self.refresh_crowns(Some(world));
        Ok(id)
    }

    /// The stage a standing plant counts as for the site rule: mature from its first grown
    /// profile.
    fn stand_stage(&self, s: &Stand) -> PlantStage {
        if s.profile_stage >= 1 { PlantStage::Mature } else { PlantStage::Seedling }
    }

    fn relocate(&mut self, stand: &mut Stand, site: Site) {
        stand.site = site;
        stand.place = self.config.face_layer(stand.species);
        stand.support = None;
        self.ground_slot(site);
    }

    fn insert_stand(&mut self, stand: Stand) -> u64 {
        let id = stand.id;
        self.book_stand(&stand, 1.0);
        let at = match find_stand(&self.config, &self.stands, stand.site, stand.place) {
            Ok(i) | Err(i) => i,
        };
        self.stands.insert(at, stand);
        id
    }

    /// **A lifted plant back where it was lifted**, unchecked. Its id.
    pub fn restore_stand(&mut self, world: &World, lifted: LiftedStand) -> u64 {
        let id = self.insert_stand(lifted.stand);
        self.refresh_crowns(Some(world));
        id
    }

    /// **A copy of a lifted plant put back where it was lifted** (a save while it is held),
    /// meant for a clone being saved.
    pub fn restore_stand_copy(&mut self, lifted: &LiftedStand) {
        self.insert_stand(lifted.stand);
        self.refresh_crowns(None);
    }

    /// **Move plant `id` to `site`**: a transplant in place, its state kept; books nothing.
    pub fn move_stand(&mut self, world: &World, id: u64, site: Site) -> Result<(), String> {
        let i = self.stand_index(id)?;
        let stage = self.stand_stage(&self.stands[i]);
        self.plant_site(world, self.stands[i].species, site, stage, Some(id))?;
        let mut stand = self.stands.remove(i);
        self.relocate(&mut stand, site);
        let at = match find_stand(&self.config, &self.stands, stand.site, stand.place) {
            Ok(i) | Err(i) => i,
        };
        self.stands.insert(at, stand);
        self.refresh_crowns(Some(world));
        Ok(())
    }

    /// **Paint `species` over `sites`** (cover such as springturf, or any stand species):
    /// on each face that passes the site rule for a mature plant and holds none, a stand of
    /// `amount` (`0..=1`) of the species' `wood_max`. The faces painted and, for the rest,
    /// why not.
    pub fn paint(&mut self, world: &World, species: Species, sites: &[Site], amount: f64) -> (Vec<u64>, Vec<(Site, String)>) {
        let sc = self.config.species(species);
        let wood = amount * sc.wood_max;
        let (mut done, mut refused) = (Vec::new(), Vec::new());
        if !(wood.is_finite() && wood >= sc.alive_min) {
            refused.extend(sites.iter().map(|s| (*s, format!("amount {amount} is below a living {}", species.name()))));
            return (done, refused);
        }
        for &site in sites {
            if let Err(why) = self.check_plant_site(world, species, site, PlantStage::Mature) {
                refused.push((site, why));
                continue;
            }
            let id = self.ledger.births;
            if self.seed_founder(site, species, wood) {
                done.push(id);
            } else {
                refused.push((site, "the plant layer refused the stand".into()));
            }
        }
        self.refresh_crowns(Some(world));
        (done, refused)
    }

    /// **Clear `sites`**: every stand on each, and every latticevine rooted there, booked
    /// `removed_*_out`. `(stands, vines)` removed.
    pub fn clear_sites(&mut self, world: &World, sites: &[Site]) -> (usize, usize) {
        let (mut stands, mut vines) = (0, 0);
        for &site in sites {
            let run = crate::on_site(&self.stands, site);
            for s in self.stands.drain(run).collect::<Vec<_>>() {
                self.book_stand(&s, -1.0);
                stands += 1;
            }
            vines += self.clear_vines_at(site);
        }
        self.refresh_crowns(Some(world));
        (stands, vines)
    }

    /// Remove the selected editor species' cover or seed bank, booking its stock out.
    /// Other species, ground pools and vines on the face stay in place.
    pub fn remove_editor_patch(&mut self, world: &World, species: Species, sites: &[Site], seeds_only: bool) {
        self.crowns.touched.restart();
        let mut out = (0.0, 0.0, 0.0);
        let energy = self.config.species(species).energy_density;
        for &site in sites {
            if seeds_only {
                if let Ok(i) = self.ground.binary_search_by_key(&site, |g| g.site) {
                    self.ground[i].seeds.retain(|s| {
                        if s.species != species { return true; }
                        out.0 += s.organic; out.1 += s.mineral; out.2 += energy * s.organic; false
                    });
                }
                if let Some(s) = self.field.take_seed(site, species) {
                    out.0 += s.organic; out.1 += s.mineral; out.2 += energy * s.organic;
                }
            } else {
                let ids: Vec<_> = self.stands.iter().filter(|s| s.site == site && s.species == species).map(|s| s.id).collect();
                for id in ids { let _ = self.remove_stand(world, id); }
                if let Some(cell) = self.field.cell_mut(site) {
                    let faces = f64::from(cell.faces);
                    cell.stocks.retain(|s| {
                        if s.species != species { return true; }
                        out.0 += s.organic(); out.1 += s.mineral; out.2 += energy * s.organic();
                        self.ledger.cover_removed[species.index()] += faces * s.cover.max(0.0); false
                    });
                    if cell.stocks.is_empty() { self.field.take(site); } else { self.field.show_pending(site); }
                    self.field.forget(&[(site, species)]);
                }
            }
        }
        self.ledger.removed_organic_out += out.0;
        self.ledger.removed_mineral_out += out.1;
        self.ledger.removed_energy_out += out.2;
        self.field.bump();
        crate::groundcover::sync_pending(&self.config, &mut self.field);
    }

    /// The stands on `site`, for a picker.
    pub fn stands_at(&self, site: Site) -> &[Stand] {
        self.stands.view().at_site(site).1
    }
}

impl FaceLayer {
    /// A short name for a picker.
    pub fn name(self) -> &'static str {
        match self {
            FaceLayer::Plant => "plant",
            FaceLayer::Under => "under",
            FaceLayer::Fungus => "fungus",
        }
    }
}

impl Flora {
    // Colony work removes a known run. Keep the reach index and its readers on
    // the same change log, including the identity splice for a ground-only edit.
    fn publish_excavation(&mut self, removed: std::ops::Range<usize>) {
        if let Some(wrap) = self.crowns.wrap() {
            let old_len = self.stands.len() + removed.len();
            let splices = crate::Splices::removing(old_len, &removed.collect::<Vec<_>>());
            self.crowns.refresh_spliced(&self.config, &self.stands, &splices, &splices, wrap, false);
        } else {
            self.refresh_crowns(None);
        }
    }

    /// Fell one stand between ticks. The complete split sums to its original stocks;
    /// only the carried wood is booked to the colony. Missing ids change nothing.
    pub fn fell_stand(&mut self, id: u64) -> Option<crate::Felled> {
        let i = self.stands.iter().position(|s| s.id == id)?;
        let stand = self.stands.remove(i);
        let organic = stand.material();
        let density = self.config.species(stand.species).energy_density;
        let part = |amount| crate::Taken {
            organic: amount,
            mineral: stand.mineral * (amount / organic),
            energy: density * amount,
        };
        let wood = part(stand.wood * self.config.fell_wood_fraction);
        let remaining = crate::Taken {
            organic: organic - wood.organic,
            mineral: stand.mineral - wood.mineral,
            energy: density * organic - wood.energy,
        };
        let dead_organic =
            (stand.wood * self.config.fell_dead_wood_fraction).min(remaining.organic);
        let share = if remaining.organic > 0.0 {
            dead_organic / remaining.organic
        } else {
            0.0
        };
        let dead_wood = crate::Taken {
            organic: dead_organic,
            mineral: remaining.mineral * share,
            energy: remaining.energy * share,
        };
        let litter = crate::Taken {
            organic: remaining.organic - dead_wood.organic,
            mineral: remaining.mineral - dead_wood.mineral,
            energy: remaining.energy - dead_wood.energy,
        };
        // These two deposits are an internal transfer, not a colony return.
        for (kind, stock) in [
            (crate::DepositKind::Litter, litter),
            (crate::DepositKind::DeadWood, dead_wood),
        ] {
            self.return_pool(stand.site, kind, stock);
        }
        self.book_colony_out(wood);
        self.publish_excavation(i..i + 1);
        Some(crate::Felled {
            wood,
            litter,
            dead_wood,
        })
    }

    /// Transfer a site's entire inventory to colony spoil before its terrain is dug.
    /// Stands, rooted vines and cover die into litter. Water stays owned by the world.
    /// An empty site returns an empty parcel and books nothing.
    pub fn excavate(&mut self, site: Site) -> crate::DugParcel {
        use crate::{DugParcel, Taken};
        let mut parcel = DugParcel::default();
        let removed_stands = crate::on_site(&self.stands, site);
        for s in self.stands.drain(removed_stands.clone()) {
            parcel.litter.add(Taken {
                organic: s.material(),
                mineral: s.mineral,
                energy: self.config.species(s.species).energy_density * s.material(),
            });
        }
        if let Ok(i) = self.ground.binary_search_by_key(&site, |g| g.site) {
            let g = self.ground.remove(i);
            self.ground_slices.removed(g.site);
            self.crowns.touched.ground(g.site);
            parcel.litter.add(Taken {
                organic: g.litter,
                mineral: g.litter_mineral,
                energy: g.litter_energy,
            });
            parcel.dead_wood = Taken {
                organic: g.dead_wood,
                mineral: g.dead_wood_mineral,
                energy: g.dead_wood_energy,
            };
            parcel.carrion = Taken {
                organic: g.carrion,
                mineral: g.carrion_mineral,
                energy: g.carrion_energy,
            };
            parcel.film = Taken {
                organic: g.film,
                mineral: g.film_mineral,
                energy: g.film_energy,
            };
            // MYC-FIELD: its mycelium, and the caps of a troop standing on it, go with the
            // spoil as litter (the parcel's layout is unchanged).
            parcel.litter.add(crate::mycelium::dug_face(&mut self.mycelium, &g));
            parcel.mineral = g.mineral;
            parcel.seeds = g.seeds;
            parcel.vine_seeds = g.vine_seeds;
            self.sight_ground_moved(site);
        }
        // Reuse the cover/vine removal paths so derived geometry and access caches
        // are invalidated too; move their boundary booking into this parcel.
        let ledger = std::mem::take(&mut self.ledger);
        crate::groundcover::clear(&self.config, &mut self.field, &mut self.ledger, site);
        self.clear_rooted_vines(site);
        let removed = std::mem::replace(&mut self.ledger, ledger);
        parcel.litter.add(Taken {
            organic: removed.removed_organic_out,
            mineral: removed.removed_mineral_out,
            energy: removed.removed_energy_out,
        });
        for species in Species::ALL {
            self.ledger.cover_removed[species.index()] += removed.cover_removed[species.index()];
        }
        for species in Species::ALL {
            if let Some(seed) = self.field.take_seed(site, species) {
                parcel.field_seeds.push(seed);
            }
        }
        self.book_colony_out(parcel.total(&self.config));
        self.bank_wheel.clear();
        self.publish_excavation(removed_stands);
        parcel
    }

    /// Mark newly exposed/dump support faces at the terrain flush, preventing later
    /// lazy provisioning from creating mineral. Existing entries keep their stocks.
    /// The caller supplies canonical support sites from the committed world edit.
    pub fn expose(&mut self, sites: &[Site]) {
        let before = self.ground.as_ptr();
        for &site in sites {
            if let Err(i) = self.ground.binary_search_by_key(&site, |g| g.site) {
                self.crowns.touched.ground(site);
                self.ground.insert(i, Ground::new(site, 0.0));
            }
        }
        // A fill over open air may expose a face without excavating one. If it
        // moved the ground allocation, vouch for the listed arrivals just as
        // a spread step does when it moves the allocation.
        if self.ground.as_ptr() != before {
            let n = self.stands.len();
            self.crowns.touched.epoch(crate::Splices::identity(n), crate::Splices::identity(n), false);
        }
    }

    /// Return owned spoil to a face already marked by `expose`. The caller validates
    /// terrain at Commit; an unexposed destination or invalid stock refuses the whole
    /// parcel without any mutation. Empty parcels are valid. On refusal ownership is
    /// returned in `Err`; on success the colony books the parcel's complete `total`.
    pub fn return_from_colony(
        &mut self,
        site: Site,
        parcel: crate::DugParcel,
    ) -> Result<(), crate::DugParcel> {
        use crate::{DepositKind, SpoilSeeds, Taken};
        if self.ground.binary_search_by_key(&site, |g| g.site).is_err()
            || !parcel.valid(&self.config)
        {
            return Err(parcel);
        }
        self.crowns.touched.ground(site);
        let total = parcel.total(&self.config);
        let seed_stock = parcel.seed_stock(&self.config);
        for (kind, stock) in [
            (DepositKind::Litter, parcel.litter),
            (DepositKind::Litter, parcel.film),
            (DepositKind::DeadWood, parcel.dead_wood),
            (DepositKind::Carrion, parcel.carrion),
            (
                DepositKind::Litter,
                Taken {
                    mineral: parcel.mineral,
                    ..Taken::default()
                },
            ),
        ] {
            self.return_pool(site, kind, stock);
        }
        match self.config.spoil_seeds {
            SpoilSeeds::Vanish => {
                self.ledger.removed_organic_out += seed_stock.organic;
                self.ledger.removed_mineral_out += seed_stock.mineral;
                self.ledger.removed_energy_out += seed_stock.energy;
            }
            SpoilSeeds::Rot => self.return_pool(site, DepositKind::Litter, seed_stock),
            SpoilSeeds::Ride => {
                let gi = self
                    .ground
                    .binary_search_by_key(&site, |g| g.site)
                    .expect("exposed site");
                let ground = &mut self.ground[gi];
                for seed in parcel.seeds {
                    let key = (seed.species, seed.bin_start_tick);
                    match ground
                        .seeds
                        .binary_search_by_key(&key, |s| (s.species, s.bin_start_tick))
                    {
                        Ok(i) => {
                            ground.seeds[i].organic += seed.organic;
                            ground.seeds[i].mineral += seed.mineral;
                        }
                        Err(i) => ground.seeds.insert(i, seed),
                    }
                }
                if let Some(seed) = parcel.vine_seeds {
                    if let Some(held) = &mut ground.vine_seeds {
                        held.organic += seed.organic;
                        held.mineral += seed.mineral;
                        held.landed_tick = held.landed_tick.min(seed.landed_tick);
                    } else {
                        ground.vine_seeds = Some(seed);
                    }
                }
                for seed in parcel.field_seeds {
                    crate::groundcover_spread::add_seed(
                        &mut self.field,
                        site,
                        seed.species,
                        seed.organic,
                        seed.mineral,
                    );
                }
                seeds::schedule(self, site);
            }
        }
        self.ledger.colony_organic_in += total.organic;
        self.ledger.colony_mineral_in += total.mineral;
        self.ledger.colony_energy_in += total.energy;
        Ok(())
    }

    // deposit_recycled supplies the ordinary pool rules (including heat from the
    // litter cap); this helper leaves the boundary booking to its caller.
    fn return_pool(&mut self, site: Site, kind: crate::DepositKind, stock: crate::Taken) {
        if stock == crate::Taken::default() {
            return;
        }
        let before = [
            self.ledger.deposited_organic_in,
            self.ledger.deposited_mineral_in,
            self.ledger.deposited_energy_in,
        ];
        let accepted = self.deposit_recycled(
            site,
            crate::Deposit {
                kind,
                organic: stock.organic,
                mineral: stock.mineral,
                energy: stock.energy,
            },
        );
        assert!(accepted, "a prevalidated colony pool must be accepted");
        self.ledger.deposited_organic_in = before[0];
        self.ledger.deposited_mineral_in = before[1];
        self.ledger.deposited_energy_in = before[2];
    }
}

#[cfg(test)]
mod flora_take_tests {
    use super::*;
    use crate::{Command, Deposit, DepositKind, FloraConfig, SpoilSeeds, Taken};
    use cubarium_voxel::{Command as WorldCommand, Config, Material};

    const SITE: Site = Site { x: 1, y: 2, z: 1 };
    const DUMP: Site = Site { x: 2, y: 2, z: 1 };

    fn fixture(seeds: SpoilSeeds) -> (World, Flora) {
        let mut world = World::empty(Config {
            width: 4,
            depth: 4,
            height: 8,
            ..Config::default()
        });
        for site in [SITE, DUMP] {
            world.apply(WorldCommand::SetMaterial {
                x: i64::from(site.x),
                y: site.y,
                z: site.z,
                material: Material::Soil,
            });
            world.apply(WorldCommand::AddWater {
                x: i64::from(site.x),
                y: site.y,
                z: site.z,
                volume_m3: 0.001,
            });
        }
        let mut flora = Flora::new(FloraConfig {
            spoil_seeds: seeds,
            ..FloraConfig::default()
        });
        flora.expose(&[SITE, DUMP]);
        (world, flora)
    }

    fn close(a: f64, b: f64) {
        assert!(
            (a - b).abs() <= 1e-10 * (1.0 + a.abs() + b.abs()),
            "{a} != {b}"
        );
    }

    fn closes(flora: &Flora) {
        let view = flora.view();
        close(view.organic(), view.ledger.expected_organic());
        close(view.mineral(), view.ledger.expected_mineral());
        close(view.energy(), view.ledger.expected_energy());
    }

    fn stocks(flora: &Flora) -> Taken {
        let view = flora.view();
        Taken {
            organic: view.organic(),
            mineral: view.mineral(),
            energy: view.energy(),
        }
    }

    fn same(a: Taken, b: Taken) {
        close(a.organic, b.organic);
        close(a.mineral, b.mineral);
        close(a.energy, b.energy);
    }

    fn populated() -> (World, Flora) {
        let (world, mut flora) = fixture(SpoilSeeds::Ride);
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 1,
                z: 1,
                species: Species::Vaulttree,
                wood: flora.config.vaulttree.wood_max
            }
        ));
        for kind in [
            DepositKind::Carrion,
            DepositKind::Litter,
            DepositKind::DeadWood,
        ] {
            assert!(flora.deposit_recycled(
                SITE,
                Deposit {
                    kind,
                    organic: 0.6,
                    mineral: 0.03,
                    energy: 0.7
                }
            ));
        }
        assert!(flora.deposit_seeds(
            SITE,
            Species::Vaulttree,
            0.02,
            0.004,
            flora.config.vaulttree.energy_density * 0.02
        ));
        assert!(flora.deposit_vine_seeds(
            SITE,
            0.03,
            0.005,
            flora.config.latticevine.energy_density * 0.03
        ));
        let gi = flora
            .ground
            .binary_search_by_key(&SITE, |g| g.site)
            .unwrap();
        let g = &mut flora.ground[gi];
        g.mineral += 0.04;
        g.film = 0.05;
        g.film_mineral = 0.006;
        g.film_energy = 0.07;
        flora.ledger.seeded_organic_in += g.film;
        flora.ledger.seeded_mineral_in += 0.04 + g.film_mineral;
        flora.ledger.seeded_energy_in += g.film_energy;
        closes(&flora);
        (world, flora)
    }

    #[test]
    fn fell_three_parts_sum_to_stand_and_only_wood_leaves() {
        let (world, mut flora) = fixture(SpoilSeeds::Ride);
        flora.config.fell_wood_fraction = 0.5;
        flora.config.fell_dead_wood_fraction = 0.25;
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 1,
                z: 1,
                species: Species::Vaulttree,
                wood: flora.config.vaulttree.wood_max
            }
        ));
        let stand = flora.stands[0];
        let before = stocks(&flora);
        let split = flora.fell_stand(stand.id).unwrap();
        let mut sum = split.wood;
        sum.add(split.litter);
        sum.add(split.dead_wood);
        same(sum, before);
        close(
            split.wood.organic,
            stand.wood * flora.config.fell_wood_fraction,
        );
        close(
            split.dead_wood.organic,
            stand.wood * flora.config.fell_dead_wood_fraction,
        );
        let l = &flora.ledger;
        same(
            split.wood,
            Taken {
                organic: l.colony_organic_out,
                mineral: l.colony_mineral_out,
                energy: l.colony_energy_out,
            },
        );
        assert_eq!(l.consumed_organic_out, 0.0);
        assert_eq!(l.deposited_organic_in, 0.0);
        assert!(flora.fell_stand(stand.id).is_none());
        closes(&flora);
    }

    #[test]
    fn wet_face_excavated_and_returned_conserves_every_currency_without_new_mineral() {
        let (_world, mut flora) = populated();
        let before = stocks(&flora);
        let seeded = flora.ledger.seeded_mineral_in;
        let heat = flora.ledger.heat_out;
        let parcel = flora.excavate(SITE);
        same(parcel.total(flora.config()), before);
        closes(&flora);
        assert!(flora.stands_at(SITE).is_empty());
        assert!(flora.view().ground_at(SITE).is_none());
        flora.return_from_colony(DUMP, parcel).unwrap();
        let after = stocks(&flora);
        close(after.organic, before.organic);
        close(after.mineral, before.mineral);
        close(after.energy + flora.ledger.heat_out - heat, before.energy);
        close(flora.ledger.seeded_mineral_in, seeded);
        assert_eq!(
            flora.ledger.colony_organic_in,
            flora.ledger.colony_organic_out
        );
        assert_eq!(flora.view().ground_at(DUMP).unwrap().seeds.len(), 1);
        assert!(flora.view().ground_at(DUMP).unwrap().vine_seeds.is_some());
        closes(&flora);
    }

    #[test]
    fn refused_return_keeps_the_entire_parcel_and_changes_nothing() {
        let (_world, mut flora) = populated();
        let parcel = flora.excavate(SITE);
        let before = crate::snapshot::encode(&flora);
        let total = parcel.total(flora.config());
        let parcel = flora.return_from_colony(SITE, parcel).unwrap_err();
        same(parcel.total(flora.config()), total);
        assert_eq!(crate::snapshot::encode(&flora), before);
        flora.expose(&[SITE]);
        flora.return_from_colony(SITE, parcel).unwrap();
        closes(&flora);
    }

    #[test]
    fn prune_after_excavate_books_nothing_more_for_the_site() {
        let (mut world, mut flora) = populated();
        let _parcel = flora.excavate(SITE);
        let before = [
            flora.ledger.removed_organic_out,
            flora.ledger.removed_mineral_out,
            flora.ledger.removed_energy_out,
        ];
        world.apply(WorldCommand::SetMaterial {
            x: 1,
            y: 2,
            z: 1,
            material: Material::Air,
        });
        flora.step(&mut world);
        assert_eq!(
            [
                flora.ledger.removed_organic_out,
                flora.ledger.removed_mineral_out,
                flora.ledger.removed_energy_out
            ],
            before
        );
        closes(&flora);
    }

    #[test]
    fn hand_patch_removal_books_cover_and_seeds_without_removing_other_ground() {
        let (world, mut flora) = fixture(SpoilSeeds::Ride);
        flora.config.groundcover_field = true;
        assert!(flora.apply(&world, Command::Seed { x:1,z:1,species:Species::Springturf,wood:flora.config.springturf.wood_max }));
        assert!(flora.deposit_seeds(SITE,Species::Springturf,0.02,0.003,flora.config.springturf.energy_density*0.02));
        let before = flora.view().field.cell_at(SITE).unwrap().stock(Species::Springturf).unwrap().organic();
        let removed = flora.ledger.removed_organic_out;
        flora.remove_editor_patch(&world,Species::Springturf,&[SITE],false);
        assert!(flora.field.cells().is_empty()); assert!(!flora.field.seeds().is_empty());
        close(flora.ledger.removed_organic_out-removed,before);
        flora.remove_editor_patch(&world,Species::Springturf,&[SITE],true);
        assert!(flora.field.seeds().is_empty());
        assert!(flora.view().ground.iter().any(|g| g.site == DUMP));
        closes(&flora);
    }

    #[test]
    fn field_cover_and_seed_density_travel_with_spoil_and_exposure_stays_unseeded() {
        let (mut world, mut flora) = fixture(SpoilSeeds::Ride);
        flora.config.groundcover_field = true;
        let seeded = flora.ledger.seeded_mineral_in;
        assert!(flora.apply(
            &world,
            Command::Seed {
                x: 1,
                z: 1,
                species: Species::Springturf,
                wood: flora.config.springturf.wood_max
            }
        ));
        // Founding imports its own tissue mineral, but no initial site mineral.
        close(
            flora.ledger.seeded_mineral_in - seeded,
            flora.field.cells[0].stocks[0].mineral,
        );
        assert!(flora.deposit_seeds(
            SITE,
            Species::Springturf,
            0.02,
            0.003,
            flora.config.springturf.energy_density * 0.02
        ));
        let before = stocks(&flora);
        let parcel = flora.excavate(SITE);
        same(parcel.total(flora.config()), before);
        assert!(flora.field.cells.is_empty());
        assert!(flora.field.seeds.is_empty());
        assert_eq!(parcel.field_seeds.len(), 1);
        closes(&flora);
        world.apply(WorldCommand::SetMaterial {
            x: 1,
            y: 2,
            z: 1,
            material: Material::Air,
        });
        let removed = flora.ledger.removed_organic_out;
        flora.step(&mut world);
        close(flora.ledger.removed_organic_out, removed);
        flora.return_from_colony(DUMP, parcel).unwrap();
        assert!(flora.field.seeds.iter().all(|s| s.site == DUMP));
        closes(&flora);
    }

    #[test]
    fn seed_fates_and_take_reclassification_keep_the_ledger_closed() {
        for fate in [SpoilSeeds::Ride, SpoilSeeds::Rot, SpoilSeeds::Vanish] {
            let (_world, mut flora) = populated();
            flora.config.spoil_seeds = fate;
            let parcel = flora.excavate(SITE);
            let seed_stock = parcel.seed_stock(flora.config());
            let total = parcel.total(flora.config());
            flora.return_from_colony(DUMP, parcel).unwrap();
            let ground = flora.view().ground_at(DUMP).unwrap().clone();
            assert_eq!(ground.seeds.is_empty(), fate != SpoilSeeds::Ride);
            let after = stocks(&flora);
            close(
                after.organic,
                total.organic
                    - if fate == SpoilSeeds::Vanish {
                        seed_stock.organic
                    } else {
                        0.0
                    },
            );
            closes(&flora);
            let take = flora.take_carrion(DUMP, 0.1).unwrap();
            let removed = flora.ledger.removed_organic_out;
            let before = flora.ledger.colony_organic_out;
            flora.book_to_colony(take);
            close(flora.ledger.colony_organic_out, before + take.organic);
            close(flora.ledger.consumed_organic_out, 0.0);
            close(flora.ledger.removed_organic_out, removed);
            closes(&flora);
        }
    }
}
