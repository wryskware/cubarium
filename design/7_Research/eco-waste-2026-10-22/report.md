# ECO-WASTE: unpollinated flowers and uneaten meat

2026-10-22. Research only (evidence, no design_status). Nothing here changes a default. Each suggestion is marked as
the author's, for Wrysk to decide. Asked by Wrysk: "uhh why arent flowers being pollinated?" and "wtf the world just
has a ton of spare meat lying around?? that doesnt seem right..".

## In one minute

**Flowers.** The visit booking works; no bug was found. There are simply far more flowers than pollinator visits.

- The vines open about 2.0–2.4 million single-face flowers a day, about 1,500 a minute.
- The bellwings make 3,000–8,000 feeding stops an hour, and about 90 % of those stops are at bloomcrowns. Bloomcrowns
  set no fruit and need no pollen.
- A bloomcrown head holds 65× the nectar of a vine flower. A flower's glow and scent scale with the nectar it holds,
  so a vine flower reads at 1.5 % of a bloomcrown.
- Bellwings eat only about a tenth of the vine nectar alone.
- As a result, 99 % of vine flowers and 80–95 % of lanternberry flowerings are never visited.
- Where seedporters survived, they were the main vine pollinator, brushing past the vines (s1: 79 % of vine visits).
  The pack ate them out in s2 and s3.

**Meat.** No bug either. Most of the "spare" meat is grazers dying of old age, and nothing in the roster can find a
large carcass.

- 27–65 % of the carcass mass in the soak is the founding cohort ageing out together. Every animal is born at minute 0,
  and the founding pack ages out with them. LIFESPAN-SPREAD (founders with a steady population's ages) takes care of
  this.
- Under that wave sits a structural cause. Grazers live 12 physiological days, so 14–22 % of everything they eat ends
  up as carcass. Real mammal herbivores turn only about 1–3 % of their food into body mass (recalled, not checked).
- The only big meat-eater is one pack, and it sees carcasses only within 3 m.
- The world lays a carrion scent field, but no rule reads it.

## 1. Pollination

Source: soak `runs/lab/1019-190345-colony-soak-b1df/continuation/colony/s{1..4}`, m20–m1440.

| per 24 h | s1 | s2 | s3 | s4 |
|---|---|---|---|---|
| bellwings at end / seedporters at end | 92 / 36 | 225 / 0 | 195 / 0 | 24 / 7 |
| vine flowerings (err.log `vine: flowers=`) | 2.23 M | 2.39 M | 2.05 M | 2.11 M |
| vine flowerings visited at least once | 1.07 % | 0.36 % | 0.43 % | 0.46 % |
| vine visit events: seedporter contact / bellwing sip | 26.1k / 6.9k | 3.0k / 11.8k | 3.1k / 8.4k | 8.3k / 3.7k |
| lanternberry flowerings (crops_set less vine bunches) | 13.9k | 17.8k | 12.5k | 16.8k |
| lanternberry visits per flowering (full set needs 3) | 0.34 | 0.12 | 0.72 | 0.21 |
| bellwing forage stays | 156k | 196k | 156k | 71k |
| bellwing stays that can be at a fruiting flower | ≤ 7 % | ≤ 7 % | ≤ 11 % | ≤ 10 % |
| bellwing nectar swallowed / vine nectar opened | 68 / 680 | 95 / 730 | 72 / 625 | 32 / 645 |

- **Booking path checked; no bug.**
  - `act.rs:885–956` (`flyer_sip`) books a visit at every bloom but the last.
  - `flight.rs:859` (`pollinated_faces`) books the sipped and wing-brushed faces.
  - `cover.rs:2591` (`visit_face`) and `lib.rs:6846` (`visit_stand`) count only a flower that is in flower.
  - `cover.rs:1852` and `step.rs:3734` set fruit through `pollinated_share` (`step.rs:3900`).
  - The census agrees with itself: 23,834 faces with at least one visit against 24,079 visited bunches (s1).
- **Vine flowers sit undrunk.** At m1440 the standing nectar per open vine flower is 0.000305 in every seed, exactly
  what a flower opens with. Bloomcrown nectar meanwhile piles up, to 13–23 at m1440.
- **Why bellwings go to bloomcrowns.**
  - A flower's beacon power and scent are its nectar divided by `scent.nectar_full` (0.02, a full bloomcrown head)
    (`light.rs:609–640`, `nectar_scent_tests.rs:131`).
  - That puts a vine face at 0.015 of a bloomcrown and a lanternberry at 0.25.
  - The bite is `want · E/(E+K)` with K = 0.002: about 0.9 of a full bite at a bloomcrown, about 0.13 at one vine flower.
- **Capacity.**
  - Pollinating every vine flower once needs about 90k face visits an hour.
  - All bellwing stays together are 3k–8k an hour, and a sip brushes only a few faces.
  - Even if every stay were at a vine, coverage would reach at most 10–40 %.
  - Lanternberries need 3 visits × 520–740 flowerings an hour, which is 1.6k–2.2k visits an hour, or 25–60 % of
    today's stays.
  - So better attraction can fix the lanternberries but cannot fix the vines.
- **For scale.** Pollen limitation is common in real plants: about 63 % of species studied set more fruit with added
  pollen (Knight et al. 2005, *Annu. Rev. Ecol. Evol. Syst.* 36:467, via a secondary citation). A plant with 99 % of
  its flowers unvisited is far outside that range.

**Options**

- **P1. Keep it, and say so.**
  - The pollination floor (0.1) already sets 85–90 % of the fruit, so pollinators are nearly decorative for vines.
  - Fruit stays at 9.4–10.5/h, and Wrysk sees nothing new.
- **P2. Make the bloomcrown a rival, not a free buffet (a role change).**
  - Either lower its nectar cap from 0.02 to 0.005, or make it set seed by visits so it has a reason to pay nectar.
  - Predicted lanternberry visits per flowering: 0.1–0.7 rising to about 1–3.
  - Predicted stand fruit: about 2/h rising to 12–15/h. The bushes pay 30–37/h of reserve for it, under 0.1 % of
    fixation.
  - Vines barely change.
  - Wrysk sees bellwings working the bushes, laden lanternberries and more fruit falling.
- **P3. Clustered vine flowers (an alien take; a look decision for Wrysk).**
  - One flower cluster per about 30 faces, holding about 0.009, so it reads as one bloom and one sip pollinates the
    cluster.
  - That is about 3k flowerings an hour, inside the bellwing budget.
  - If a third of stays go to vines, about 70 % of clusters are visited.
  - Vine fruit rises from 7.7/h to about 50/h. Most of it falls to litter, adding under 0.1 % of the litter input.
- **P4. Rain-washed vine pollen (an alien take).** Vine fruit would follow showers rather than pollinators. No
  prediction can be made until the wash rule is decided.

**Author's suggestion:** P2 for the lanternberry; P1 for the vine unless Wrysk wants it to be a pollinator plant, in
which case P3 is the only option that fits the bellwing budget. Before P2, run a 30-minute check from a 24-hour
checkpoint with a per-bloom sip ledger added to the census, to replace the "≤ 7–11 %" inference with a direct count.

## 2. Meat

Source: vitals `life.csv`. Mass is peak_size × body_max, an upper bound.

| 24 h | s1 | s2 | s3 | s4 |
|---|---|---|---|---|
| large-body carcass mass (grazers, Veilhounds, loftstriders) | 21.2k | 14.7k | 27.2k | 19.8k |
| share that is the founding cohort ageing out | 51 % | 65 % | 27 % | 42 % |
| grazers killed by the pack (median age) | 39 (6.5 h) | 15 (3.8 h) | 69 (5.7 h) | 44 (7.9 h) |
| grazer carcass mass / grazer food swallowed | 22 % | 14 % | 19 % | 20 % |
| Veilhounds alive at m1440 (8 at m360) | 2 | 0 | 1 | 0 |

- **The founding wave.**
  - The 20 founding grazers (median lifespan 86,400 s) and the 4 founding hounds are all born at m0.
  - Their old-age deaths fall between m950 and m1450, and make up most of the late inflow: about 1,200/h against a
    steady 550–650/h.
  - The first litter of pups disperses at m577.6 in every seed (the census's Veilhound dispersal column reads 4; the
    vitals log the cause as `unknown`). This is by design, not a bug.
  - So the pack ages out together with the founding herd. In s2 the last hounds ate nothing from m900 to m1260 while
    200–1,200 of carrion lay about.
- **Who can eat carrion.**

  | animal | body (org) | eats |
  |---|---|---|
  | Veilhound | 412 | carrion only |
  | seedporter | 0.71 | fruit, carrion and larvae |
  | littershredder | 0.75 | litter and carrion |
  | lanternjaw | 2.1 | carrion through its catch |
  | colonist | — | fruit and carrion |

  Apart from the pack, all are 100–600× smaller than a 300–450 org carcass, and together they eat under 2/h.
- **How a carcass is found.**
  - A hunter sees a carcass only within `hunt.carcass_scan_m` = 3 m (`perception.rs:832`). That covers about 28 m² of
    the 960 m² floor. Otherwise the pack eats only its own kills (`pack.rs` 2085–2256).
  - Carrion scent is laid (`scent.rs:350`) but no rule follows it. `prey_channels` skips it (`perception.rs:1123`),
    and the only reader is the parked brains (`observe_v3.rs:228`).
  - This is a dead sense. It should matter for a smell-led, wolf-like Veilhound.
- **Is 1.0/h decay plausible?**
  - It is a half-life of 42 min, 0.35 of the 2-h physiological day.
  - Real carcasses last days:
    - summer pig carcasses reach advanced decay in about 9 days;
    - vertebrates removed 65 % of small carcasses, mean 5.6 days (DeVault & Rhodes 2002, *Acta Theriol.*);
    - vertebrates take an estimated 35–75 % of terrestrial carrion (DeVault, Rhodes & Shivik 2003, *Oikos* 102:225,
      range via a 2022 review);
    - insects can do the whole job when vertebrates are excluded (kangaroo study, doi:10.5061/dryad.ht76hdrz0).
  - Here, decay is about 10–20× fast per physiological day but about 10× slow per lifetime: a grazer lives 12 days,
    a deer about 3,000.
  - In the sim, decay stands in for the insects and microbes. Vertebrates take 10–20 % here against 35–75 % in real
    systems, and only while the pack lives.
- **The cause underneath.**
  - Compressed lives (the life-cycle decision, about 2 real days) turn 14–22 % of grazer food into carcass, against
    about 1–3 % for real mammal herbivores (recalled, not checked).
  - Carrion is 3–8 % of the detritus input, so the litter web barely notices either way.

**Options**

- **M1. Found at a stable age spread.** Draw founder ages from the survival curve and mix the pack's ages.
  - Predicted: late inflow falls from about 1,200/h to 550–650/h, and the pack survives past 24 h.
  - Wrysk sees no die-off wave and no empty world at 24 h.
  - Since taken up: Wrysk asked for natural lifespan variance on 2026-10-22, and LIFESPAN-SPREAD carries it.
- **M2. Hunters follow the carrion scent they already lay.**
  - Predicted: the pack eats old-age carcasses instead of killing juveniles, so kills fall by up to about
    1–1.5 grazers/h.
  - Uneaten carrion falls by up to the pack's need of 160–285/h, about 15–35 % of the steady leftover.
  - Wrysk sees hounds trotting to old carcasses.
- **M3. A new scavenger role (an alien take).**
  - Eating about 200–250/h needs 4–10k org of standing scavenger, roughly 0.5–1 of the grazer herd. That is a new
    trophic level and would need a re-budget.
  - The colonists' carrion staple already fills this role: 6 colonists eat 20–37 % of the steady leftover.

**Author's suggestion:** M2 after LIFESPAN-SPREAD lands; it turns on a sense that is already built, and it needs
living hounds, which the age fix gives past 24 h. Leave decay as it is, and let the colonists be the scavengers.
After the age fix, expect a steady leftover of about 300–500/h in this world. That is not a bug.

## Sources (web, checked 2026-10-22)

- https://digitalcommons.unl.edu/icwdm_usdanwrc/269
- https://pmc.ncbi.nlm.nih.gov/articles/PMC8861590
- https://springerlink.bibliotecabuap.elogim.com/doi/10.1007/BF03192458
- https://datadryad.org/dataset/doi:10.5061/dryad.ht76hdrz0
- https://digitalcommons.unl.edu/entomologydiss/13
- https://academic.oup.com/aob/article/129/2/iii/6445856
- https://labs.eemb.ucsb.edu/mazer/susan/node/1490
