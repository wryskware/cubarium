//! MYC-SWITCH independent tests (package 4 of `design/glowcap-troops-plan-2026-12-14.md`):
//! rule 9 founding through the public `Flora::found_mycelium`, and no glowcap stand from a
//! seed bank or a spore.
//!
//! Expectations come from the plan's rule 9 and knob table, worked by hand with every knob
//! the test reads set here: a face's capacity is `k_litter · litter + k_wood · wood +
//! dark_capacity_per_m2 · area · darkness`; a new network takes a disc of `found_radius_m` at
//! capacity and a store half of `min(max(troop_min_kg, store_cap_share · mass),
//! troop_max_kg)`; networks are founded on the best faces at least `found_spacing_m` apart.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command, Deposit, DepositKind, Flora, FloraConfig, Provision, Site, Species};

// ------------------------------------------------------------------ the founding fixture

const V: f64 = 0.125;
const W: u32 = 32;
const D: u32 = 8;
/// Columns `x` in these ranges: rock roof over wet soil (dark), wet soil with leaf litter
/// under open sky, and a bare rock surface under open sky. The rest is bare wet soil.
const DARK: std::ops::Range<u32> = 0..8;
const LITTER: std::ops::Range<u32> = 12..18;
const ROCK: std::ops::Range<u32> = 22..28;
const LITTER_KG: f64 = 0.003;
/// One face carries ten times the litter: rule 9's best face on this map.
const HEAVY: Site = Site { x: 15, y: 2, z: 4 };
const HEAVY_KG: f64 = 0.03;

// The knobs, set explicitly (the plan's table values where it gives one).
const K_LITTER: f64 = 0.10;
const K_WOOD: f64 = 0.03;
const DARK_CAP: f64 = 0.020;
const SPACING: f64 = 0.5;
const STORE_SHARE: f64 = 0.75;
const TROOP_MIN: f64 = 1.0e-4;
const TROOP_MAX: f64 = 0.10;
const DARK_SKY_FULL: f64 = 0.1;
const DARK_SKY_MAX: f64 = 0.45;

fn founding_world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: V,
        seed: 97,
        topology: Topology::Ring,
        ..VoxelConfig::default()
    });
    let fc = w.config().materials.field_capacity(Material::Soil)
        * w.config().materials.pore_capacity(Material::Soil)
        * w.config().voxel_volume();
    for z in 0..D {
        for x in 0..W {
            let xi = i64::from(x);
            w.apply(WorldCommand::SetMaterial { x: xi, y: 0, z, material: Material::Bedrock });
            if ROCK.contains(&x) {
                for y in 1..=2 {
                    w.apply(WorldCommand::SetMaterial { x: xi, y, z, material: Material::Rock });
                }
            } else {
                for y in 1..=2 {
                    w.apply(WorldCommand::AddWater { x: xi, y, z, volume_m3: fc });
                    w.apply(WorldCommand::SetMaterial { x: xi, y, z, material: Material::Soil });
                }
            }
            if DARK.contains(&x) {
                w.apply(WorldCommand::SetMaterial { x: xi, y: 4, z, material: Material::Rock });
            }
        }
    }
    w
}

fn founding_config() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(V);
    // Every face's ground is laid down at creation, so founding books only the fungus (a
    // lazily provisioned face would book its soil mineral as seeded when the network took it).
    c.provision = Provision::AtCreation;
    c.glowcap.dark_sky_full = DARK_SKY_FULL;
    c.glowcap.dark_sky_max = DARK_SKY_MAX;
    let m = &mut c.mycelium;
    m.k_litter = K_LITTER;
    m.k_wood = K_WOOD;
    m.dark_capacity_per_m2 = DARK_CAP;
    m.found_spacing_m = SPACING;
    // A disc of the founding face alone, so each network's home is the face it was founded on.
    m.found_radius_m = 0.0;
    m.store_cap_share = STORE_SHARE;
    m.troop_min_kg = TROOP_MIN;
    m.troop_max_kg = TROOP_MAX;
    c
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn all_faces() -> impl Iterator<Item = Site> {
    (0..D).flat_map(|z| (0..W).map(move |x| face(x, z)))
}

/// The founding fixture with its litter laid: every [`LITTER`] face `LITTER_KG`, [`HEAVY`]
/// `HEAVY_KG`.
fn littered() -> (World, Flora) {
    let w = founding_world();
    let mut f = Flora::in_world(&w, founding_config());
    for s in all_faces().filter(|s| LITTER.contains(&s.x)) {
        let kg = if s == HEAVY { HEAVY_KG } else { LITTER_KG };
        assert!(f.deposit(s, Deposit { kind: DepositKind::Litter, organic: kg, mineral: 0.02 * kg, energy: 2.0 * kg }));
    }
    (w, f)
}

/// What kind of face `s` is on this map, checked against the sky it actually has: dark
/// faces are the roofed ones reading at or under `dark_sky_full` (darkness 1; the roof's
/// edge columns see past it and are `None`), the litter and rock zones must read at or over
/// `dark_sky_max` (darkness 0). Faces between the zones are `None`: the tests read nothing
/// off them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Dark,
    Litter,
    Rock,
}

fn kind(w: &World, s: Site) -> Option<Kind> {
    let sky = w.view().sky_visibility(i64::from(s.x), s.y, s.z);
    let k = if DARK.contains(&s.x) {
        Kind::Dark
    } else if LITTER.contains(&s.x) {
        Kind::Litter
    } else if ROCK.contains(&s.x) {
        Kind::Rock
    } else {
        return None;
    };
    match k {
        Kind::Dark if sky > DARK_SKY_FULL => return None,
        Kind::Dark => {}
        _ => assert!(sky >= DARK_SKY_MAX, "fixture: open face {s:?} reads sky {sky}"),
    }
    Some(k)
}

/// The hand capacity of a zone face: litter `K_LITTER · kg`, dark `DARK_CAP · V²`, rock 0.
fn hand_capacity(k: Kind, s: Site) -> f64 {
    match k {
        Kind::Dark => DARK_CAP * V * V,
        Kind::Litter => K_LITTER * if s == HEAVY { HEAVY_KG } else { LITTER_KG },
        Kind::Rock => 0.0,
    }
}

/// Distance in metres on the ring (`x` wraps, `z` does not).
fn dist(a: Site, b: Site) -> f64 {
    let dx = (f64::from(a.x) - f64::from(b.x)).abs();
    let dx = dx.min(f64::from(W) - dx) * V;
    let dz = (f64::from(a.z) - f64::from(b.z)) * V;
    let dy = (f64::from(a.y) - f64::from(b.y)) * V;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn homes(f: &Flora) -> Vec<(u32, Site)> {
    let v = f.view();
    v.network_ids().map(|id| (id, v.network(id).expect("a listed network lives").home)).collect()
}

fn residuals(f: &Flora) -> [f64; 3] {
    let v = f.view();
    [
        v.organic() - v.ledger.expected_organic(),
        v.mineral() - v.ledger.expected_mineral(),
        v.energy() - v.ledger.expected_energy(),
    ]
}

fn stocks(f: &Flora) -> [f64; 3] {
    let v = f.view();
    [v.organic(), v.mineral(), v.energy()]
}

/// **Rule 9 founds on dark ground and on littered ground and never on bare lit rock**, each
/// held face at its hand capacity: a dark face `0.020 · 0.125² = 3.125e-4` kg, a littered
/// face `0.10 · 0.003 = 3e-4`, the heavy face `0.10 · 0.03 = 3e-3`. Under the open sky the
/// rock and the bare soil have no capacity, so nothing of the fungus is there.
#[test]
fn rule_9_founds_on_dark_and_littered_ground_and_never_on_bare_lit_rock() {
    let (w, mut f) = littered();
    let dark_faces = all_faces().filter(|s| kind(&w, *s) == Some(Kind::Dark)).count();
    assert!(dark_faces >= 16, "fixture: the roof makes dark faces ({dark_faces})");
    let founded = f.found_mycelium(&w);
    let homes = homes(&f);
    assert_eq!(founded, homes.len(), "the count returned is the networks living");
    let in_zone = |k: Kind| homes.iter().filter(|(_, s)| kind(&w, *s) == Some(k)).count();
    assert!(in_zone(Kind::Dark) > 0, "no network under the roof: {homes:?}");
    assert!(in_zone(Kind::Litter) > 0, "no network on the littered ground: {homes:?}");
    assert_eq!(in_zone(Kind::Rock), 0, "a network on bare lit rock: {homes:?}");
    let v = f.view();
    for s in all_faces() {
        let Some(k) = kind(&w, s) else { continue };
        let g = v.ground_at(s);
        let (myc, net) = g.map_or((0.0, 0), |g| (g.myc, g.net));
        if k == Kind::Rock {
            assert!(myc == 0.0 && net == 0, "mycelium on bare lit rock at {s:?}: {myc} kg, net {net}");
        }
        if net != 0 {
            let want = hand_capacity(k, s);
            assert!((myc - want).abs() <= 1e-12 * want, "{s:?} ({k:?}) holds {myc} kg, capacity {want}");
        }
    }
    // Bare soil under the open sky, past the roof's reach, has no capacity either.
    let bare_open = face(30, 4);
    assert!(w.view().sky_visibility(30, 2, 4) >= DARK_SKY_MAX, "fixture: {bare_open:?} is lit");
    assert!(v.ground_at(bare_open).is_none_or(|g| g.myc == 0.0 && g.net == 0), "mycelium on bare lit soil");
    assert!(v.stands.iter().all(|s| s.species != Species::Glowcap), "founding planted a glowcap stand");
}

/// **The networks keep `found_spacing_m` (0.5 m, four faces) apart, the best face is taken
/// first, and the founding is greedy to the end**: no two homes closer than the spacing; the
/// heavy-litter face, whose capacity is ten times any other's, is a home whatever order the
/// map is read in; and every face with capacity is a home or lies within the spacing of one
/// (a founding that stopped early, or founded only one zone, leaves one out).
#[test]
fn networks_keep_their_spacing_take_the_best_face_first_and_leave_no_candidate_unclaimed() {
    let (w, mut f) = littered();
    f.found_mycelium(&w);
    let homes = homes(&f);
    assert!(homes.len() >= 2, "fixture: several networks: {homes:?}");
    for (i, (a_id, a)) in homes.iter().enumerate() {
        for (b_id, b) in &homes[i + 1..] {
            let d = dist(*a, *b);
            assert!(d >= SPACING - 1e-9, "networks {a_id} at {a:?} and {b_id} at {b:?} are {d} m apart");
        }
    }
    assert!(homes.iter().any(|(_, s)| *s == HEAVY), "the best face {HEAVY:?} founded no network: {homes:?}");
    for s in all_faces() {
        let Some(k) = kind(&w, s) else { continue };
        if hand_capacity(k, s) > 0.0 {
            let near = homes.iter().any(|(_, h)| dist(*h, s) < SPACING - 1e-9 || *h == s);
            assert!(near, "{s:?} ({k:?}) has capacity, is no network's and no home is within {SPACING} m");
        }
    }
}

/// **Founding is booked as seeded and the three books close.** Each network holds its face
/// at capacity `m` and a store of `½ · clamp(0.75 · m, 1e-4, 0.1)`, worked per network from
/// its face's hand capacity; `seeded_organic_in` rises by exactly their sum, the mineral and
/// energy books by that sum at the glowcap's `n_tissue` and `energy_density`, and each book's
/// residual (stock minus expected) is what it was before.
#[test]
fn founding_is_booked_seeded_and_the_three_books_close() {
    let (w, mut f) = littered();
    let before_res = residuals(&f);
    let l0 = f.view().ledger.clone();
    f.found_mycelium(&w);
    let sc = f.config().species(Species::Glowcap).clone();
    let (n_t, e_t) = (sc.n_tissue, sc.energy_density);
    let homes = homes(&f);
    let mut want = 0.0;
    for (id, h) in &homes {
        let k = kind(&w, *h).unwrap_or_else(|| panic!("fixture: network {id} at {h:?} is between the zones"));
        let m = hand_capacity(k, *h);
        let store = 0.5 * (STORE_SHARE * m).max(TROOP_MIN).min(TROOP_MAX);
        let net = f.view().network(*id).expect("lives").clone();
        assert!((net.store.organic - store).abs() <= 1e-12 * store, "network {id}: store {} vs half-full {store}", net.store.organic);
        assert!(net.troop.is_none(), "a new network stands no troop yet");
        want += m + store;
    }
    // Each book's rise is a difference of a running sum (the creation's soil mineral is in
    // the mineral one), so it carries that sum's rounding: tolerance relative to the sum.
    let l = &f.view().ledger;
    for (book, after, before, scale) in [
        ("organic", l.seeded_organic_in, l0.seeded_organic_in, 1.0),
        ("mineral", l.seeded_mineral_in, l0.seeded_mineral_in, n_t),
        ("energy", l.seeded_energy_in, l0.seeded_energy_in, e_t),
    ] {
        let (got, w) = (after - before, scale * want);
        assert!((got - w).abs() <= 1e-12 * after.abs().max(w), "seeded {book}: {got} vs {w}");
    }
    let after_res = residuals(&f);
    let stock = stocks(&f);
    for k in 0..3 {
        assert!(
            (after_res[k] - before_res[k]).abs() <= 1e-12 * stock[k].abs().max(1.0),
            "book {k} moved: {before_res:?} -> {after_res:?}"
        );
    }
}

// ------------------------------------------------------- no stand from a spore or a seed

/// A strip at 1 m: bedrock, soil `y = 1..=2` at half its pore capacity, support faces at
/// `y = 2`; only columns `keep` are solid, so the only faces are theirs.
fn pillars(width: u32, keep: &[i64]) -> World {
    let mut w = World::empty(VoxelConfig { width, height: 10, depth: 1, voxel_m: 1.0, seed: 5, ..VoxelConfig::default() });
    for x in 0..i64::from(width) {
        if keep.contains(&x) {
            for y in 1..=2 {
                let water = 0.5 * cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil) * w.config().voxel_volume();
                w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: water });
                w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
            }
        } else {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z: 0, material: Material::Air });
        }
    }
    w
}

fn pillar(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

fn log_on(f: &mut Flora, s: Site, organic: f64) {
    let sc = f.config().species(Species::Glowcap).clone();
    assert!(f.deposit(s, Deposit { kind: DepositKind::DeadWood, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic }));
}

fn no_glowcap_stand(f: &Flora, when: &str) {
    let v = f.view();
    assert!(v.stands.iter().all(|s| s.species != Species::Glowcap), "{when}: a glowcap stand stands");
    assert!(v.ground.iter().all(|g| g.sprouting_fungus != Some(Species::Glowcap)), "{when}: a glowcap sprouts");
}

/// **A banked glowcap spore on a log never comes up.** Before the switch a whole spore
/// package (`alive_min / propagule_split[0]`) banked on a face over a 1 kg log germinated in
/// a tick or two with the bank checked every tick. Now forty ticks pass and nothing stands,
/// and no establishment is booked.
#[test]
fn a_banked_glowcap_spore_on_a_log_never_comes_up() {
    let mut w = pillars(4, &[1, 2]);
    let config = FloraConfig::default().drop_seeds_checked_each_tick();
    let package = config.glowcap.alive_min / config.glowcap.propagule_split[0];
    let mut f = Flora::new(config);
    for s in [pillar(1), pillar(2)] {
        log_on(&mut f, s, 1.0);
    }
    let sc = f.config().species(Species::Glowcap).clone();
    assert!(f.deposit_seeds(pillar(2), Species::Glowcap, package, sc.n_tissue * package, sc.energy_density * package));
    for _ in 0..40 {
        f.step(&mut w);
        no_glowcap_stand(&f, "while stepping");
    }
    assert_eq!(f.view().ledger.establishments, 0, "something established");
}

/// **A glowcap stand casts no spores.** If a stand is planted by hand (a fixture's or the
/// editor's command; once the stands' code is gone the command may refuse it, and the test
/// then holds trivially), a full-grown, fast-saving one on a log with a free log face beside
/// it sends nothing in forty ticks: no package booked landed, no glowcap seed cohort
/// anywhere, no second stand.
#[test]
fn a_glowcap_stand_casts_no_spores() {
    let mut w = pillars(4, &[1, 2]);
    let mut config = FloraConfig::default().drop_seeds_checked_each_tick();
    config.glowcap.propagule_rate = 3.0;
    config.glowcap.donor_reserve_floor = 0.0;
    let mut f = Flora::new(config);
    for s in [pillar(1), pillar(2)] {
        log_on(&mut f, s, 1.0);
    }
    let wood = f.config().species(Species::Glowcap).wood_max;
    let planted = f.apply(&w, Command::SeedOnFace { site: pillar(1), species: Species::Glowcap, wood });
    for _ in 0..40 {
        f.step(&mut w);
    }
    let v = f.view();
    assert_eq!(v.ledger.propagule_landed[Species::Glowcap.index()], 0.0, "spores landed (planted {planted})");
    assert!(v.ground.iter().all(|g| g.seed_organic(Species::Glowcap) == 0.0), "a glowcap seed cohort lies banked");
    let glowcaps = v.stands.iter().filter(|s| s.species == Species::Glowcap).count();
    assert!(glowcaps <= usize::from(planted), "{glowcaps} glowcap stands from {} planted", usize::from(planted));
}
