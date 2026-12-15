//! Independent comparisons with the pre-change code, plus witnesses for each mechanism.
//! The oracle below was extracted directly from b0372eda:seeds.rs, rather than
//! from the parallel change's fixtures. Visibility, formatting and stand storage differ.
//! Landing, funding and bank helpers were unchanged by that change; the donor
//! sweep and linear runner-claim scan are frozen here. Do not call planning or
//! indexed-claim helpers from the oracle.
use super::*;
use cubarium_voxel::{Material, Topology, fixture};

#[allow(clippy::too_many_arguments)]
mod before_parallel {
    use super::*;
    pub(super) fn propagate(flora: &mut Flora, world: &World, dt: f64) {
        ensure_wheel(flora);
        let Flora {
            config,
            tick,
            stands,
            ground,
            ledger,
            deliveries,
            sky,
            bank_wheel,
            death_log,
            ..
        } = flora;
        let tick = *tick;
        let view = world.view();
        let world_seed = view.config.seed;
        let period = check_period(config);
        let daylight = world.life_daylight();
        let mut daughters: Vec<Daughter> = Vec::new();

        for si in 0..stands.len() {
            let donor = stands[si];
            stands[si].last_step_tick = tick;
            let sc = config.species(donor.species);
            let e_v = sc.energy_density;
            let slot = donor.species.index();
            let build = 1.0 + sc.build;
            // A cured stand is dormant: it funds nothing and sends nothing until it wakes.
            // MYC-SWITCH: the reference follows the rule: a saprotroph stand casts nothing.
            if donor.cured || sc.trophic == crate::Trophic::Saprotroph {
                continue;
            }

            // ---- what the rate asks for, and what the reserve can fund.
            if donor.wood >= sc.donor_min {
                let ask = (sc.propagule_rate * dt * propagule_fullness_factor(sc, &donor)).max(0.0);
                ledger.propagule_requested[slot] += ask / build;
                let floor = sc.donor_reserve_floor * sc.reserve_cap * donor.wood;
                let take = (donor.reserve - floor)
                    .max(0.0)
                    .min(ask)
                    .min(donor.reserve.max(0.0));
                if take > 0.0 {
                    let net = take / build;
                    stands[si].reserve -= take;
                    stands[si].parcel += net;
                    ledger.propagule_funded[slot] += net;
                    // Construction respiration, paid when the material is set aside; the
                    // parcel's mineral stays in the stand until the package leaves.
                    ledger.respired_out += take - net;
                    ledger.heat_out += e_v * (take - net);
                }
            }

            // ---- one whole package or nothing. A stand below `donor_min` still delivers
            // material it has already paid for.
            let package = package_of(sc);
            if package <= 0.0 || stands[si].parcel < package {
                continue;
            }
            let home = donor.site;
            let home_index = view.config.index(home.x as i64, home.y, home.z) as u64;

            // ---- a runner, when the draw says so and a neighbour will take it. A runner
            // that finds no face keeps its matter: the package stays in the parcel for the
            // next tick's draw (turf-establish). Only a species whose every package is a
            // runner sends it as a seed instead, so its parcel never strands.
            if sc.clonal_share > 0.0
                && Rng::keyed(DOMAIN_CLONAL, world_seed, home_index, tick).unit() < sc.clonal_share
            {
                let mut refused = 0u64;
                let target = runner_target(
                    &view,
                    config,
                    sky,
                    ground,
                    stands,
                    &daughters,
                    home,
                    donor.species,
                    world_seed,
                    tick,
                    daylight,
                    &mut refused,
                );
                ledger.runner_canopy_refused[slot] += refused;
                if let Some(site) = target {
                    let before = stands[si].material();
                    stands[si].last_send_tick = std::num::NonZeroU64::new(tick);
                    stands[si].parcel -= package;
                    let mineral = pull_mineral(&mut stands[si], before, package);
                    ledger.propagule_landed[slot] += package;
                    daughters.push(Daughter {
                        site,
                        species: donor.species,
                        organic: package,
                        mineral,
                        donor: donor.id,
                        origin: home,
                    });
                    continue;
                }
                if sc.clonal_share < 1.0 {
                    ledger.runner_kept[slot] += 1;
                    continue;
                }
            }

            // ---- one seed.
            let (site, banked) = match landing(
                &view, ground, config, sc, home, donor.wood, world_seed, tick,
            ) {
                Landing::Bank(site) => (site, true),
                Landing::Lost(site) => (site, false),
                Landing::Retry => continue,
            };
            let before = stands[si].material();
            stands[si].last_send_tick = std::num::NonZeroU64::new(tick);
            stands[si].parcel -= package;
            // The package takes the same fraction of the donor's mineral as it is of the
            // donor's whole material, parcel included.
            let mineral = pull_mineral(&mut stands[si], before, package);
            ledger.propagule_landed[slot] += package;
            let gi = provisioned_slot(config, ground, site, ledger);
            if banked {
                if ground[gi].seeds.is_empty() {
                    bank_wheel[check_phase(site, period) as usize].push(site);
                }
                add_cohort(&mut ground[gi], donor.species, package, mineral, tick, sc);
                ledger.seeds_landed[slot] += 1;
                // The receipt, written where the destination is known.
                deliveries.push(DeliveryReceipt {
                    tick,
                    donor: donor.id,
                    species: donor.species,
                    recipient: site,
                    organic: package,
                    mineral,
                    origin: home,
                    via: Via::Seed,
                });
            } else {
                add_litter_cap(
                    config.litter_energy_cap,
                    &mut ground[gi],
                    package,
                    mineral,
                    e_v * package,
                    ledger,
                );
                ledger.seeds_lost[slot] += 1;
            }
        }

        // ---- the daughters, now that the sweep is over. They join `stands` in one merge:
        // `runner_target` skips occupied and claimed faces, so no two share a site.
        let mut born: Vec<Stand> = Vec::with_capacity(daughters.len());
        for d in daughters {
            let slot = d.species.index();
            let gi = provisioned_slot(config, ground, d.site, ledger);
            // A runner onto a ground cover its species may root through
            // ([`SpeciesConfig::runners_overtop`]): the cover dies the ordinary death, booked
            // as overtopped by a runner, and the daughter takes the face.
            let place = config.face_layer(d.species);
            if let Ok(si) = find_stand(config, stands, d.site, place)
                && runner_may_take(config, d.species, stands[si].species)
                && (place != FaceLayer::Plant
                    || find_stand(config, stands, d.site, FaceLayer::Under).is_err())
            {
                let cover = stands.remove(si);
                die(
                    config,
                    &view,
                    &cover,
                    ground,
                    ledger,
                    DeathCause::Displaced,
                    death_log,
                );
                let c = cover.species.index();
                ledger.overtopped[c] += 1;
                ledger.overtop_pairs[c][slot] += 1;
                ledger.overtopped_organic[c] += cover.material();
                ledger.runner_displaced[c] += 1;
            }
            let gi = if ground.get(gi).is_some_and(|g| g.site == d.site) {
                gi
            } else {
                provisioned_slot(config, ground, d.site, ledger)
            };
            let taken = find_stand(config, stands, d.site, place).is_ok()
                || born
                    .iter()
                    .any(|b| b.site == d.site && config.face_layer(b.species) == place);
            if taken {
                // Unreachable — `runner_target` skips occupied and claimed faces — and
                // harmless if that changes: the paid package is banked where it fell.
                if ground[gi].seeds.is_empty() {
                    bank_wheel[check_phase(d.site, period) as usize].push(d.site);
                }
                add_cohort(
                    &mut ground[gi],
                    d.species,
                    d.organic,
                    d.mineral,
                    tick,
                    config.species(d.species),
                );
                ledger.seeds_landed[slot] += 1;
                continue;
            }
            let mut b = newborn(config, ledger, d.site, d.species, d.organic, d.mineral);
            b.last_step_tick = tick;
            // The parent feeds its daughter until it pays its own upkeep
            // ([`SpeciesConfig::runner_support_s`], `step::support_runners`).
            let dsc = config.species(d.species);
            if dsc.trophic == crate::Trophic::Photo && dsc.runner_support_s > 0.0 {
                b.support = Some(crate::Support {
                    parent: d.donor,
                    parent_site: d.origin,
                    left_s: dsc.runner_support_s,
                });
            }
            born.push(b);
            ledger.establishments += 1;
            ledger.clonal_births[slot] += 1;
            deliveries.push(DeliveryReceipt {
                tick,
                donor: d.donor,
                species: d.species,
                recipient: d.site,
                organic: d.organic,
                mineral: d.mineral,
                origin: d.origin,
                via: Via::Runner,
            });
        }
        crate::step::insert_sorted(config, stands, born);
        crate::step::settle_places_in(config, stands, ledger, &crate::spread::Active::all(), &mut None);
    }

    fn runner_target(
        view: &VoxelView<'_>,
        config: &FloraConfig,
        sky: &mut Vec<(Site, f64)>,
        ground: &[Ground],
        stands: &crate::StandStore,
        claimed: &[Daughter],
        home: Site,
        species: Species,
        world_seed: u64,
        tick: u64,
        daylight: f64,
        canopy_refused: &mut u64,
    ) -> Option<Site> {
        let sc = config.species(species);
        let c = view.config;
        let mut free: Vec<Site> = Vec::new();
        let reach = i64::from(sc.runner_reach);
        for z in c.wrap().z_span(home.z, reach as u32).iter() {
            for dx in -reach..=reach {
                if dx == 0 && z == home.z {
                    continue;
                }
                let x = home.x as i64 + dx;
                let Some(site) = support_near(view, x, z as u32, home.y) else {
                    continue;
                };
                // Only the runner's own place on the face: a turf runner roots beside a glowcap.
                let place = config.face_layer(species);
                let held = find_stand(config, stands, site, place)
                    .ok()
                    .map(|si| stands[si].species);
                // A face holding two plants (CONTEST) takes no runner.
                let full = place == FaceLayer::Plant
                    && find_stand(config, stands, site, FaceLayer::Under).is_ok();
                if site == home
                    || full
                    || free.contains(&site)
                    || held.is_some_and(|cover| !runner_may_take(config, species, cover))
                    || claimed
                        .iter()
                        .any(|d| d.site == site && config.face_layer(d.species) == place)
                {
                    continue;
                }
                // The face's gates, then the canopy gate: a runner is not sent where the light
                // through the taller foliage (its parent's included) cannot pay its upkeep.
                match establishes(view, sky, ground, stands, config, site, species, daylight) {
                    Establish::Yes => {}
                    Establish::Canopy => {
                        *canopy_refused += 1;
                        continue;
                    }
                    Establish::Gates => continue,
                }
                free.push(site);
            }
        }
        if free.is_empty() {
            return None;
        }
        let home_index = c.index(home.x as i64, home.y, home.z) as u64;
        Some(free[Rng::keyed(DOMAIN_RUNNER, world_seed, home_index, tick).below(free.len())])
    }
}

const MODES: [Dispersal; 5] = [
    Dispersal::Drop,
    Dispersal::Wind,
    Dispersal::Wald,
    Dispersal::Spores,
    Dispersal::Water,
];

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

fn habitat(width: u32, depth: u32, topology: Topology, wet: bool) -> World {
    // Torus geometry requires four z rows. Built padding keeps a requested
    // one-row fixture sparse without bypassing the world's validation.
    let physical_depth = if topology == Topology::Torus {
        depth.max(4)
    } else {
        depth
    };
    let mut c = fixture::config(width, 8, physical_depth, topology);
    c.seed = 29;
    let mut w = fixture::shaped(c, |_, y, z| {
        if y != 1 {
            Material::Air
        } else if z < depth {
            Material::Soil
        } else {
            Material::StoneWall
        }
    });
    if wet {
        for x in 0..width {
            for z in 0..depth {
                fixture::pour(&mut w, i64::from(x), z, 0.25);
            }
        }
    }
    assert!(w.life_daylight() > 0.0);
    w
}

// Mechanism knobs, not shipped ecological values. Binary fractions also let
// parcel accounting be checked exactly without tolerance hiding a lost package.
fn knobs(w: &World) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(w.config().voxel_m);
    c.groundcover_field = false;
    c.initial_mineral = 3.0;
    c.litter_energy_cap = 32.0;
    c.seed_check_s = 2.0 * DT;
    c.sprout_after_arming = true;
    c.wind_tries = 8;
    c.wind_scale_hops = 1.0;
    c.wind_shape = 2.0;
    c.seed_wind_m_per_s = 0.5;
    c.seed_eddy_ratio = 0.5;
    for species in Species::ALL {
        let s = c.species_mut(species);
        s.alive_min = 0.125;
        s.wood_max = 8.0;
        s.alpha = 1.0;
        s.reserve_cap = 2.0;
        s.build = 0.25;
        s.donor_min = 0.25;
        s.donor_reserve_floor = 0.0;
        s.propagule_rate = 0.15625;
        s.propagule_cap_share = 0.0;
        s.propagule_split = [0.5, 0.25, 0.25];
        s.energy_density = 8.0;
        s.seed_mass = 1;
        s.seed_attrition_per_s = 0.0;
        s.seed_max_age_s = 128.0 * DT;
        s.seed_cohorts_max = 4;
        s.hop = 1;
        s.dispersal = Dispersal::Drop;
        s.clonal_share = 0.0;
        s.runner_reach = 1;
        s.runner_support_s = 2.0;
        s.runners_overtop = false;
        s.ground_cover = false;
        s.overtop_per_check = 0.0;
        s.rooting_depth = 1;
        s.rooting_radius = 0;
        s.establish_water_min = 0.0;
        s.establish_saturated_max = 1.0;
        s.establish_soil_share_max = 1.0;
        s.establish_light_min = 0.0;
        s.establish_light_margin = 0.0;
        s.establish_substrate_min = 0.0;
        s.substrate_required = true;
        s.substrate_reach_up_down = 0;
        s.dark_spore_bias = 0.0;
        s.dark_sky_max = 0.0;
        s.dark_sky_full = 0.0;
        s.dark_establish_min = 0.0;
        s.drown_depth_m = 1.0;
        s.water_depth_min_m = 0.0;
        s.spore_tries = 16;
    }
    c
}

fn donor(f: &mut Flora, at: Site, species: Species, parcel: f64) -> u64 {
    let id = f.ledger.births;
    let mut s = built(&f.config, id, at, species, 4.0, 0.5);
    s.parcel = parcel;
    f.ledger.births += 1;
    f.ledger.seeded_organic_in += s.material();
    f.ledger.seeded_mineral_in += s.mineral;
    f.ledger.seeded_energy_in += s.material() * f.config.species(species).energy_density;
    let gi = provisioned_slot(&f.config, &mut f.ground, at, &mut f.ledger);
    assert_eq!(f.ground[gi].site, at);
    f.stands.push(s);
    f.stands.sort_by_key(|s| f.config.stand_key(s));
    id
}

fn ecology_eq(old: &Flora, new: &Flora, context: &str) {
    assert_eq!(
        old.deliveries, new.deliveries,
        "{context}: destinations/order"
    );
    assert_eq!(
        old.stands, new.stands,
        "{context}: parcels, mineral, daughters/support"
    );
    assert_eq!(
        old.ground, new.ground,
        "{context}: banks/cohorts, litter, arms"
    );
    assert_eq!(
        old.ledger, new.ledger,
        "{context}: per-species flows/recruits"
    );
    assert_eq!(
        old.bank_wheel, new.bank_wheel,
        "{context}: next-check wheel"
    );
    assert_eq!(old.death_log, new.death_log, "{context}: removed stands");
    assert_eq!(old.was_raining, new.was_raining);
}

fn advance(old: &mut Flora, new: &mut Flora, w: &World, threads: usize) {
    before_parallel::propagate(old, w, 1.0);
    propagate(new, w, 1.0, threads, &crate::spread::Active::all());
    ecology_eq(old, new, &format!("threads={threads}, tick={}", old.tick));
}

fn conserved(f: &Flora) {
    let v = f.view();
    assert!((v.organic() - f.ledger.expected_organic()).abs() < 1e-9);
    assert!((v.mineral() - f.ledger.expected_mineral()).abs() < 1e-9);
    assert!((v.energy() - f.ledger.expected_energy()).abs() < 1e-8);
}

#[test]
fn all_species_and_five_modes_preserve_banks_litter_and_germination() {
    // MYC-SWITCH: the glowcap (the saprotroph) is a mycelium now and never a stand: it casts
    // no spores and no seed of it germinates, so it has no landing or germination to witness.
    for species in Species::ALL.into_iter().filter(|&s| s != Species::Glowcap) {
        for mode in MODES {
            let w = habitat(4, 4, Topology::Torus, mode == Dispersal::Water);
            let mut c = knobs(&w);
            let sc = c.species_mut(species);
            sc.dispersal = mode;
            sc.seed_mass = 1 + species.index() as u32 % 3;
            let package = package_of(sc);
            let mut initial = Flora::new(c);
            for at in [site(0, 0), site(1, 0), site(0, 1)] {
                donor(&mut initial, at, species, 2.0 * package);
            }
            for threads in [1, 4] {
                let mut old = initial.clone();
                let mut new = initial.clone();
                for tick in 1..=2 {
                    old.tick = tick;
                    new.tick = tick;
                    advance(&mut old, &mut new, &w, threads);
                    conserved(&new);
                }
                assert!(
                    new.ledger.seeds_landed[species.index()] > 0,
                    "{species:?}/{mode:?}: landing witness"
                );
                // Use the real wheel, with two visits per phase: arm then sprout.
                for tick in 3..=6 {
                    old.tick = tick;
                    new.tick = tick;
                    seed_bank_at(&mut old, &w, tick, false, &crate::spread::Active::all());
                    seed_bank_at(&mut new, &w, tick, false, &crate::spread::Active::all());
                    ecology_eq(&old, &new, &format!("{species:?}/{mode:?}/check {tick}"));
                }
                assert!(
                    new.ledger.seeds_germinated[species.index()] > 0,
                    "{species:?}/{mode:?}: germination witness"
                );
                conserved(&new);
            }
        }
    }
}

#[test]
fn receiving_donors_still_send_once_and_schedule_each_bank_once() {
    let w = habitat(2, 1, Topology::Torus, false);
    let mut initial = Flora::new(knobs(&w));
    initial.config.bloomcrown.propagule_rate = 0.0;
    // Oversized reach enumerates each wrapped face repeatedly.
    initial.config.bloomcrown.hop = 4;
    donor(&mut initial, site(0, 0), Species::Bloomcrown, 0.5);
    donor(&mut initial, site(1, 0), Species::Bloomcrown, 0.5);
    for threads in [1, 4] {
        let mut old = initial.clone();
        let mut new = initial.clone();
        for tick in 1..=2 {
            old.tick = tick;
            new.tick = tick;
            advance(&mut old, &mut new, &w, threads);
        }
        assert_eq!(new.deliveries.len(), 4);
        for home in [site(0, 0), site(1, 0)] {
            assert_eq!(
                new.deliveries.iter().filter(|d| d.origin == home).count(),
                2
            );
            assert_eq!(
                new.deliveries
                    .iter()
                    .filter(|d| d.recipient == home)
                    .count(),
                2
            );
            assert_eq!(
                new.bank_wheel
                    .iter()
                    .flatten()
                    .filter(|&&s| s == home)
                    .count(),
                1
            );
        }
        assert!(new.stands.iter().all(|s| s.parcel == 0.0));
        conserved(&new);
    }
}

#[test]
fn two_seed_arrivals_merge_one_cohort_and_one_wheel_entry() {
    let w = habitat(3, 1, Topology::Ring, false);
    let mut c = knobs(&w);
    c.bloomcrown.propagule_rate = 0.0;
    let mut initial = Flora::new(c);
    donor(&mut initial, site(0, 0), Species::Bloomcrown, 0.25);
    donor(&mut initial, site(2, 0), Species::Bloomcrown, 0.25);
    initial.tick = (0..64)
        .find(|&tick| {
            initial.stands.iter().all(|s| {
                landing(
                    &w.view(),
                    &initial.ground,
                    &initial.config,
                    &initial.config.bloomcrown,
                    s.site,
                    s.wood,
                    w.config().seed,
                    tick,
                ) == Landing::Bank(site(1, 0))
            })
        })
        .expect("two centre-directed seeds");
    for threads in [1, 4] {
        let mut old = initial.clone();
        let mut new = initial.clone();
        advance(&mut old, &mut new, &w, threads);
        assert_eq!(new.deliveries.len(), 2);
        assert!(new.deliveries.iter().all(|d| d.recipient == site(1, 0)));
        let g = new.ground.iter().find(|g| g.site == site(1, 0)).unwrap();
        assert_eq!(g.seeds.len(), 1);
        assert_eq!(g.seed_organic(Species::Bloomcrown), 0.5);
        assert_eq!(
            new.bank_wheel
                .iter()
                .flatten()
                .filter(|&&s| s == site(1, 0))
                .count(),
            1
        );
        conserved(&new);
    }
}

#[test]
fn competing_runners_keep_the_first_serial_claim() {
    let w = habitat(3, 1, Topology::Ring, false);
    let mut c = knobs(&w);
    c.bloomcrown.clonal_share = 1.0;
    c.bloomcrown.propagule_rate = 0.0;
    let mut initial = Flora::new(c);
    let first = donor(&mut initial, site(0, 0), Species::Bloomcrown, 0.5);
    donor(&mut initial, site(2, 0), Species::Bloomcrown, 0.5);
    for threads in [1, 4] {
        let mut old = initial.clone();
        let mut new = initial.clone();
        advance(&mut old, &mut new, &w, threads);
        let runners: Vec<_> = new
            .deliveries
            .iter()
            .filter(|d| d.via == Via::Runner)
            .collect();
        assert_eq!(runners.len(), 1);
        assert_eq!(runners[0].donor, first);
        assert_eq!(runners[0].recipient, site(1, 0));
        assert_eq!(new.ledger.clonal_births[Species::Bloomcrown.index()], 1);
        conserved(&new);
    }
}

#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn earlier_lost_spore_opens_the_later_donors_substrate_gate() {
    let w = habitat(3, 1, Topology::Ring, false);
    let mut c = knobs(&w);
    c.glowcap.dispersal = Dispersal::Spores;
    c.glowcap.spore_tries = 1;
    c.glowcap.establish_substrate_min = 0.125;
    c.glowcap.propagule_rate = 0.0;
    let mut initial = Flora::new(c);
    donor(&mut initial, site(0, 0), Species::Glowcap, 0.25);
    let second = donor(&mut initial, site(2, 0), Species::Glowcap, 0.25);
    // Select a keyed draw, not a golden world result: both donors try the
    // centre, which initially fails the substrate gate. One bounded search.
    initial.tick = (0..512)
        .find(|&tick| {
            initial.stands.iter().all(|s| {
                landing(
                    &w.view(),
                    &initial.ground,
                    &initial.config,
                    &initial.config.glowcap,
                    s.site,
                    s.wood,
                    w.config().seed,
                    tick,
                ) == Landing::Lost(site(1, 0))
            })
        })
        .expect("a pair of centre-directed draws");
    for threads in [1, 4] {
        let mut old = initial.clone();
        let mut new = initial.clone();
        advance(&mut old, &mut new, &w, threads);
        let slot = Species::Glowcap.index();
        assert_eq!(new.ledger.seeds_lost[slot], 1);
        assert_eq!(new.ledger.seeds_landed[slot], 1);
        assert_eq!(new.deliveries[0].donor, second);
        let g = new.ground.iter().find(|g| g.site == site(1, 0)).unwrap();
        assert_eq!(g.litter, 0.25);
        assert_eq!(g.seed_organic(Species::Glowcap), 0.25);
        conserved(&new);
    }
}

#[test]
fn a_claimed_cover_donates_before_displacement_and_is_absent_next_tick() {
    let w = habitat(2, 1, Topology::Torus, false);
    let mut c = knobs(&w);
    c.bloomcrown.clonal_share = 1.0;
    c.bloomcrown.propagule_rate = 0.0;
    c.bloomcrown.runners_overtop = true;
    c.bloomcrown.overtop_covers = vec![Species::Springturf];
    c.springturf.ground_cover = true;
    c.springturf.propagule_rate = 0.0;
    let mut initial = Flora::new(c);
    donor(&mut initial, site(0, 0), Species::Bloomcrown, 0.5);
    let cover = donor(&mut initial, site(1, 0), Species::Springturf, 0.5);
    for threads in [1, 4] {
        let mut old = initial.clone();
        let mut new = initial.clone();
        advance(&mut old, &mut new, &w, threads);
        assert!(
            new.deliveries
                .iter()
                .any(|d| d.donor == cover && d.via == Via::Seed)
        );
        assert!(!new.stands.iter().any(|s| s.id == cover));
        assert_eq!(new.ledger.runner_displaced[Species::Springturf.index()], 1);
        assert_eq!(new.death_log.len(), 1);
        old.deliveries.clear();
        new.deliveries.clear();
        old.tick += 1;
        new.tick += 1;
        advance(&mut old, &mut new, &w, threads);
        assert!(!new.deliveries.iter().any(|d| d.donor == cover));
        conserved(&new);
    }
}

#[test]
fn retry_parcels_and_cured_or_removed_donors_survive_the_tick_boundary() {
    let w = habitat(3, 1, Topology::Ring, false);
    let mut c = knobs(&w);
    c.bloomcrown.hop = 0; // no destination: retain the fully funded package
    let mut initial = Flora::new(c);
    let active = donor(&mut initial, site(0, 0), Species::Bloomcrown, 0.125);
    let dormant = donor(&mut initial, site(2, 0), Species::Bloomcrown, 0.5);
    initial
        .stands
        .iter_mut()
        .find(|s| s.id == dormant)
        .unwrap()
        .cured = true;
    let home_index = w.config().index(0, 1, 0) as u64;
    initial.tick = (0..64)
        .find(|&tick| {
            drop_target(
                &w.view(),
                1,
                site(0, 0),
                w.config().seed,
                home_index,
                tick + 1,
            ) == Some(site(1, 0))
        })
        .expect("the resumed donor seeds the open gap");
    for threads in [1, 4] {
        let mut old = initial.clone();
        let mut new = initial.clone();
        advance(&mut old, &mut new, &w, threads);
        assert!(new.deliveries.is_empty());
        assert_eq!(
            new.stands.iter().find(|s| s.id == active).unwrap().parcel,
            0.25
        );
        assert_eq!(
            new.stands.iter().find(|s| s.id == dormant).unwrap().parcel,
            0.5
        );
        old.config.bloomcrown.hop = 1;
        new.config.bloomcrown.hop = 1;
        old.tick += 1;
        new.tick += 1;
        advance(&mut old, &mut new, &w, threads);
        assert_eq!(new.deliveries.len(), 1);
        assert_eq!(new.deliveries[0].donor, active);
        assert_eq!(
            new.stands.iter().find(|s| s.id == active).unwrap().parcel,
            0.125
        );
        for f in [&mut old, &mut new] {
            f.remove_stands(&[(site(0, 0), FaceLayer::Plant)]);
            f.deliveries.clear();
            f.tick += 1;
        }
        advance(&mut old, &mut new, &w, threads);
        assert!(new.deliveries.is_empty());
        for tick in new.tick + 1..=new.tick + 4 {
            seed_bank_at(&mut old, &w, tick, false, &crate::spread::Active::all());
            seed_bank_at(&mut new, &w, tick, false, &crate::spread::Active::all());
            ecology_eq(&old, &new, "bank after removal");
        }
        assert_eq!(new.ledger.seeds_germinated[Species::Bloomcrown.index()], 1);
    }
}

#[test]
fn torus_corner_wraps_and_ring_walls_clip_seed_and_runner_targets() {
    for topology in [Topology::Torus, Topology::Ring] {
        for mode in MODES {
            let mut w = habitat(4, 4, topology, mode == Dispersal::Water);
            for x in 0..4 {
                for z in 0..4 {
                    if (x, z) != (0, 0) && (x, z) != (3, 3) {
                        w.apply(cubarium_voxel::Command::SetMaterial {
                            x: i64::from(x),
                            y: 1,
                            z,
                            material: Material::StoneWall,
                        });
                    }
                }
            }
            for clonal in [0.0, 1.0] {
                let mut c = knobs(&w);
                c.wind_tries = 64;
                c.bloomcrown.spore_tries = 64;
                c.bloomcrown.dispersal = mode;
                c.bloomcrown.clonal_share = clonal;
                c.bloomcrown.propagule_rate = 0.0;
                let mut initial = Flora::new(c);
                donor(&mut initial, site(0, 0), Species::Bloomcrown, 0.25);
                for threads in [1, 4] {
                    let mut old = initial.clone();
                    let mut new = initial.clone();
                    advance(&mut old, &mut new, &w, threads);
                    if topology == Topology::Torus {
                        assert_eq!(new.deliveries.len(), 1, "{mode:?}/{clonal}: corner witness");
                        assert_eq!(new.deliveries[0].recipient, site(3, 3));
                        assert_eq!(
                            new.deliveries[0].via,
                            if clonal == 1.0 {
                                Via::Runner
                            } else {
                                Via::Seed
                            }
                        );
                    } else if !matches!(mode, Dispersal::Wind | Dispersal::Wald) {
                        // Wind kernels may travel farther and reflect off the wall.
                        // Local kernels cannot reach the opposite z edge on a ring.
                        assert!(new.deliveries.iter().all(|d| d.recipient.z != 3));
                    }
                    conserved(&new);
                }
            }
        }
    }
}

#[cfg(feature = "parallel")]
#[test]
fn four_worker_mixed_plans_match_one_worker_and_serial() {
    let w = habitat(40, 32, Topology::Torus, false);
    let mut c = knobs(&w);
    for species in Species::ALL {
        let sc = c.species_mut(species);
        sc.dispersal = MODES[species.index() % MODES.len()];
        sc.clonal_share = 0.5;
        sc.donor_reserve_floor = 0.25;
    }
    let mut initial = Flora::new(c);
    for x in 0..40 {
        for z in 0..32 {
            let n = x * 32 + z;
            if n % 5 == 0 {
                continue;
            }
            let species = Species::ALL[n as usize % Species::COUNT];
            donor(
                &mut initial,
                site(x, z),
                species,
                if n % 7 == 0 { 0.0 } else { 0.5 },
            );
        }
    }
    for (i, stand) in initial.stands.iter_mut().enumerate() {
        stand.cured = i % 17 == 0;
        if i % 11 == 0 {
            stand.wood = 0.125;
        }
    }
    let plans = plan_propagation(
        &initial.config,
        &w.view(),
        &initial.ground,
        &initial.stands,
        &(0..initial.stands.len() as u32).collect::<Vec<u32>>(),
        &initial.sky,
        0,
        1.0,
        w.life_daylight(),
        4,
    );
    // PAR-FINISH: the donors are planned in pieces, up to eight a worker, so four workers
    // get at least four pieces.
    assert!(
        plans.len() >= 4,
        "fixture must exercise at least four actual worker chunks, got {}",
        plans.len()
    );
    let mut old = initial.clone();
    let mut one = initial.clone();
    let mut four = initial;
    for tick in 1..=2 {
        old.tick = tick;
        one.tick = tick;
        four.tick = tick;
        before_parallel::propagate(&mut old, &w, 1.0);
        propagate(&mut one, &w, 1.0, 1, &crate::spread::Active::all());
        propagate(&mut four, &w, 1.0, 4, &crate::spread::Active::all());
        ecology_eq(&old, &one, "serial vs one worker");
        ecology_eq(&old, &four, "serial vs four workers");
        ecology_eq(&one, &four, "one vs four workers");
    }
    assert!(four.ledger.clonal_births.iter().sum::<u64>() > 0);
    assert!(four.ledger.seeds_landed.iter().sum::<u64>() > 0);
    assert!(four.ledger.seeds_lost.iter().sum::<u64>() > 0);
    assert!(four.ledger.runner_kept.iter().sum::<u64>() > 0);
    // MYC-SWITCH: the glowcap's stand sends no runner any more (the parity above still holds
    // for it: nothing on either side).
    for species in Species::ALL.into_iter().filter(|&s| s != Species::Glowcap) {
        assert!(
            four.ledger.clonal_births[species.index()] > 0,
            "{species:?}: clonal witness"
        );
    }
}
