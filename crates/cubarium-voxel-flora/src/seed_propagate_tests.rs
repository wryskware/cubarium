// Original serial sweep and runner search, retained as a small-fixture oracle.
// Source: b0372eda, before parallel planning or indexed claims.
use super::*;

fn propagate_serial(flora: &mut Flora, world: &World, dt: f64) {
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
            let target = runner_target_serial(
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

#[allow(clippy::too_many_arguments)]
fn runner_target_serial(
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

fn fixture(mode: Dispersal, clonal_share: f64, width: u32, depth: u32) -> (World, Flora) {
    use cubarium_voxel::{Command as WorldCommand, Material, fixture};
    let mut world = fixture::flat(fixture::torus(width, 8, depth), 0);
    for z in 0..depth {
        for x in 0..width {
            world.apply(WorldCommand::SetMaterial {
                x: i64::from(x),
                y: 1,
                z,
                material: Material::Soil,
            });
            fixture::pour(&mut world, i64::from(x), z, 0.2);
        }
    }
    let mut config = FloraConfig::for_voxel_size(world.config().voxel_m);
    for species in [Species::Springturf, Species::Bloomcrown, Species::Glowcap] {
        let sc = config.species_mut(species);
        sc.dispersal = mode;
        sc.clonal_share = clonal_share;
        sc.hop = 1;
        sc.runner_reach = 1;
        sc.donor_min = sc.alive_min * 2.0;
        sc.donor_reserve_floor = 0.0;
        sc.propagule_rate = package_of(sc) * (1.0 + sc.build);
        sc.establish_water_min = 0.0;
        sc.establish_saturated_max = 1.0;
        sc.establish_light_min = 0.0;
        sc.establish_light_margin = if species == Species::Bloomcrown {
            1e6
        } else {
            0.0
        };
        sc.establish_substrate_min = package_of(sc) * 0.5;
        sc.drown_depth_m = 1.0;
        sc.water_depth_min_m = 0.0;
        sc.spore_tries = 3;
    }
    let mut flora = Flora::new(config);
    for x in 0..width {
        for z in 0..depth {
            let n = x * depth + z;
            if n % 4 == 0 {
                continue;
            }
            let species =
                [Species::Springturf, Species::Bloomcrown, Species::Glowcap][n as usize % 3];
            let wood = flora.config.species(species).wood_max;
            assert!(flora.apply(
                &world,
                crate::Command::SeedOnFace {
                    site: Site { x, y: 1, z },
                    species,
                    wood,
                }
            ));
        }
    }
    for (i, stand) in flora.stands.iter_mut().enumerate() {
        let sc = flora.config.species(stand.species);
        let parcel = if i % 5 == 0 {
            0.0
        } else {
            package_of(sc) * 4.0
        };
        stand.parcel += parcel;
        stand.cured = i % 19 == 0;
        // Include paid packages on donors too small to fund more.
        if i % 7 == 0 {
            stand.wood = sc.alive_min;
        }
    }
    assert!(
        world.life_daylight() > 0.0,
        "fixture exercises daytime gates"
    );
    (world, flora)
}

fn assert_same(serial: &Flora, planned: &Flora) {
    assert_eq!(
        serial.stands, planned.stands,
        "donor parcels, minerals, births and support"
    );
    assert_eq!(
        serial.ground, planned.ground,
        "cohorts, bank totals and litter"
    );
    assert_eq!(
        serial.ledger, planned.ledger,
        "per-species landings, losses, refusals and recruits"
    );
    assert_eq!(
        serial.deliveries, planned.deliveries,
        "landing order and runner claims"
    );
    assert_eq!(serial.bank_wheel, planned.bank_wheel, "check scheduling");
    assert_eq!(serial.death_log, planned.death_log, "displaced covers");
}

#[test]
fn seed_modes_match_the_original_serial_sweep() {
    for mode in [
        Dispersal::Drop,
        Dispersal::Wind,
        Dispersal::Wald,
        Dispersal::Spores,
        Dispersal::Water,
    ] {
        let (world, mut serial) = fixture(mode, 0.0, 32, 24);
        let mut planned = serial.clone();
        for tick in 1..=4 {
            serial.tick = tick;
            planned.tick = tick;
            propagate_serial(&mut serial, &world, 1.0);
            propagate(&mut planned, &world, 1.0, 4, &crate::spread::Active::all());
            assert_same(&serial, &planned);
        }
        // Exercise spending the matching banks, including the same keyed lottery.
        for _ in 0..2 {
            let tick = serial.tick;
            seed_bank_at(&mut serial, &world, tick, true, &crate::spread::Active::all());
            seed_bank_at(&mut planned, &world, tick, true, &crate::spread::Active::all());
            assert_same(&serial, &planned);
            serial.tick += check_period(&serial.config);
            planned.tick = serial.tick;
        }
        assert!(
            planned.ledger.seeds_germinated.iter().sum::<u64>() > 0,
            "{mode:?}: bank spending exercised"
        );
    }
}

#[test]
fn parallel_runner_plans_preserve_claims_and_canopy_refusals() {
    for share in [0.5, 1.0] {
        // 576 donors: the production chunk splitter must use multiple workers.
        let (world, mut serial) = fixture(Dispersal::Spores, share, 32, 24);
        assert!(serial.stands.len() >= 512);
        let mut planned = serial.clone();
        for tick in 1..=3 {
            serial.tick = tick;
            planned.tick = tick;
            propagate_serial(&mut serial, &world, 1.0);
            propagate(&mut planned, &world, 1.0, 4, &crate::spread::Active::all());
            assert_same(&serial, &planned);
        }
        assert!(planned.ledger.clonal_births.iter().sum::<u64>() > 0);
        assert!(planned.ledger.runner_canopy_refused.iter().sum::<u64>() > 0);
    }
}

#[test]
fn wrapped_runner_candidates_keep_the_serial_duplicate_order() {
    // A torus needs depth >= 4; reach 4 still revisits sites through wrapped x offsets.
    let (world, mut serial) = fixture(Dispersal::Drop, 1.0, 4, 4);
    for species in [Species::Springturf, Species::Bloomcrown, Species::Glowcap] {
        serial.config.species_mut(species).runner_reach = 4;
    }
    let mut planned = serial.clone();
    for tick in 1..=3 {
        serial.tick = tick;
        planned.tick = tick;
        propagate_serial(&mut serial, &world, 1.0);
        propagate(&mut planned, &world, 1.0, 4, &crate::spread::Active::all());
        assert_same(&serial, &planned);
    }
    assert!(planned.ledger.clonal_births.iter().sum::<u64>() > 0);
}
