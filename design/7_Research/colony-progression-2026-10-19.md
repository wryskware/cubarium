# PROGRESSION: how colony sims structure progression, difficulty and engagement after the base is stable

2026-10-19. Research only (exploration, no design_status). For Wrysk's Q7 note (`design/colony-sim-roadmap-2026-10-19.md`
§8): Timberborn's progression, a Timberborn-hard default, engagement after the scenario without sandbox
drift, Frostpunk's society later; widened to RimWorld, Dwarf Fortress and others. Sources: official wikis,
developer posts, Wikipedia. *(unverified)* marks general knowledge where a page wouldn't fetch (Frostpunk
fandom 402; DF wiki rate-limited).

## 1. Timberborn (Mechanistry; 1.0 on 2026-03-12)

**Progression.**
- **Science.** Staffed science buildings make science points (the Inventor about 1 SP per worker-hour;
  later the Observatory or Numbercruncher). Points unlock buildings in any order, with no strict tree,
  which one reviewer counted against the game.
- **Districts.** A new District Center splits the colony into separate path networks, each with its own
  population, well-being and stock; goods cross at District Crossings. Players found one when work sites
  drift past the roughly 70-block path range.
- **Factions.** Iron Teeth unlock once a Folktails colony reaches well-being 15.
- **Wonders** (Update 6, Oct 2024). Huge four-phase builds. Activating one triggers the map's win (a
  summary, a badge, Flexible Start). Play can continue, but the Wonder's +10 well-being needs supplies and
  re-triggering.
- **1.0** added automation and map objects: Unstable Cores (explode, reshape terrain), Seeps, Aquifers.

**The hazard cycle.** One cycle is a temperate season plus a hazard season.
- **Drought:** sources stop. Only tanks and reservoirs hold water, and evaporation drains even those.
- **Badtide:** every source emits badwater. Contamination ramps from 50% to 100% over 12 h, and plants on
  contaminated ground die in 0.2–0.3 days.
- **Escalation:** each hazard's length is rolled from the mode's range, then scaled by a "handicap" that
  rises linearly from a mode-set percentage to 100% over N cycles. Early hazards are short; the full range
  arrives later.
- **Badtide odds:** none for the first few cycles. After that each hazard has a 40% badtide chance,
  rising to 70% after five droughts in a row and 100% after seven.
- **Warning:** a forecast warns before each hazard season; the wiki says to finish preparations when it
  appears. It doesn't say how far ahead the warning comes or whether the hazard's length is shown.

**Difficulty (wiki, Version 1 table).**

| | Easy | Normal | Hard |
|---|---|---|---|
| Food / water consumption | 40% | 100% | 100% |
| Starting food / water | 300 / 250 | 130 / 0 | 90 / 0 |
| Temperate season | 16–19 d | 13–17 d | **5–8 d** |
| Drought (handicap) | 2–4 d (25% over 8 cycles) | 5–9 d (38% over 5) | **15–30 d** (20% over 12) |
| Cycles without badtide | 5 | 4 | 3 |
| Badtide (handicap) | 1–3 d (30% over 6) | 4–8 d (15% over 5) | **15–30 d** (40% over 9) |
| First drought / badtide | 1 / 1 d | 2–3 / 1 d | 3–6 / 6–12 d |
| Injury chance / rubble refund | 30% / 90% | 100% / 75% | 100% / 75% |

What Hard does: it inverts the season ratio (at full ramp the hazard runs 2–6× the good season), starts
lean, and ramps gently early and harshly later. Per-capita consumption is unchanged.

**Well-being** sums met needs; the average buys work speed (about +20% per 5 points, up to +260%),
movement, kit growth and lifespan. Hunger, thirst and injury are separate penalties.

**The weak point after the base is stable.** Ctrl.blog (2021): once food and water are solved "you're
pretty much done"; it "ran out of gameplay" (suggested: floods, needs growing with population, fire, wear,
migrants). Mechanistry's answers: the ramp, badtides, Wonders, 1.0's hazard objects. **Lesson:** players solve any hazard they can bank against (drought, with
a reservoir); a new kind of hazard reopens the game.

Sources: [Difficulty](https://timberborn.wiki.gg/wiki/Difficulty), [Badtide](https://timberborn.wiki.gg/wiki/Badtide), [Weather](https://timberborn.wiki.gg/wiki/Weather), [Wellbeing](https://timberborn.wiki.gg/wiki/Wellbeing),
[Wonders](https://timberborn.wiki.gg/wiki/Wonders), [Districts](https://timberborn.wiki.gg/wiki/Districts), [Science Points](https://timberborn.wiki.gg/wiki/Science_Points), [Wikipedia](https://en.wikipedia.org/wiki/Timberborn),
[1.0 press release](https://mechanistry.com/press/lumberpunk-city-builder-timberborn-launches-into-1-0-with-new-features-bonus-content-more),
[ctrl.blog review](https://www.ctrl.blog/entry/review-timberborn-colonysim/).

## 2. Frostpunk 1 and 2 (11 bit studios)

**Frostpunk 1: hope and discontent.** Two city-wide meters; citizens revolt and the game ends when "hope
is too low, or discontent is too high for an extended period of time" (Wikipedia).
- **Laws** trade productivity for discontent (child labour, extended shifts) or raise hope (healthcare,
  entertainment). They escalate in sequence, so small compromises snowball.
- **Purpose:** an Order or Faith path. At either extreme the city turns totalitarian, which sidesteps the
  meters.
- **Promises** *(unverified detail)*: citizens' demands become timed promises ("build X within N
  hours"); keeping one raises hope, breaking one costs it. A failing city gets a last ultimatum.
- **Scenarios** each pose one problem: A New Home builds to a telegraphed Great Storm (Winterhome's fall
  a mid-game reveal); others: seed vaults, class conflict, a supply outpost, building the generator.
- **Endless mode:** survive repeated storms (Serenity: rarer; Endurance: random shutdowns; Builders).

**Frostpunk 2: tension, trust, factions, council.**
- **Communities and factions.** Communities each favour one direction for the city; factions are
  radicalised communities pushing three.
- **Council.** A 100-seat council votes on laws: 51 votes for most, two-thirds for laws that widen the
  Steward's power. A vote can be called at once or left for the automatic one every 10 weeks.
- **Negotiation.** Votes are bought with promises (fund a research item, build something) that carry
  deadlines. Breaking one costs that group's trust, and trust decides whether a group backs your laws.
- **Ideas and tension:** each faction offers its own solution, so adopting one angers others; tension grows with size.
- **Story:** weeks long, ending in a faction civil war (settle it, banish a faction, or seize power).
- **Utopia Builder** is the sandbox, but each run has a chosen goal (a metropolis, colonies, stockpiles).
  Optional challenges (a long whiteout, an outbreak) give bonuses if passed and end the game if failed. A
  later update added whiteout challenges that unlock Monuments, and a Serenity mode with short whiteouts
  and no faction conflict.

**Why it never turns into a sandbox:** a dated crisis or chosen goal frames every run; society answers back.

Sources: [Frostpunk](https://en.wikipedia.org/wiki/Frostpunk), [Frostpunk 2](https://en.wikipedia.org/wiki/Frostpunk_2),
[Game Informer preview](https://www.gameinformer.com/games/frostpunk/b/pc/archive/2018/03/25/new-game-from-this-war-of-mine-developer-leaves-you-with-difficult-choices.aspx),
[Twinfinite council guide](https://twinfinite.net/guides/frostpunk-2-council-voting-explained-how-to-pass-every-vote-negotiate-more/),
[update coverage](https://gamingbolt.com/frostpunk-2-update-adds-new-sandbox-map-overhauls-heating-serenity-mode-and-more).

## 3. RimWorld (Ludeon)

**Progression.** Research projects, gated by bench and tech level, on a planet of factions.

**Endings as horizon goals:** Ship to the Stars (the reactor draws raids), Royal Ascent, Archonexus, Void
Awakening, Mechhive; each needs stockpiles and brings "multiple raids or revenge waves". An optional
Planetkiller deadline makes a run a race to escape.

**Storytellers** pace events separately from difficulty: Cassandra a rising curve with rests between,
Phoebe long gaps then hard hits, Randy random. All three read the colony's state, holding events back
after recent deaths or severe wounds. Wanderers stop joining around 20 colonists or after day 10.

**The threat formula.** Raid points = (wealth points + pawn points) × threat scale × starting factor ×
adaptation, capped at 10,000.
- Wealth points are 0 below about 14k wealth and 2,400 at 400k; each colonist adds 15–200 pawn points.
- The starting factor is 0.7 until day 10 and 1.0 by day 40.
- Adaptation runs 0.4–1.47: it grows while you do well and falls on deaths and downings, a soft rubber
  band.
- Wealth-independent mode ramps threat by days elapsed instead ("years until maximum threat" 1–20,
  default 12).

**Difficulty presets** (Peaceful to Losing is Fun): threat scale 10 / 30 / 60 / 100 / 155 / 220%; mood
+10 to −10; harvest and mining yield 120% to 80%; research speed 120% to 90%; disease scaled to match.
Predators hunting humans and extreme weather are off on the two easiest presets.

**After the base is stable.** Threat scales with what you own, so success breeds danger; quests pull you
off the map; the endings give a horizon. Known weak points *(community consensus, unverified)*: players
keep their wealth low to keep raids small, and late raid defence grows monotonous.

Sources: [AI Storytellers](https://rimworldwiki.com/wiki/AI_Storytellers), [Raid points](https://rimworldwiki.com/wiki/Raid_points),
[Difficulty](https://rimworldwiki.com/wiki/Difficulty), [Ending](https://rimworldwiki.com/wiki/Ending).

## 4. Dwarf Fortress (Bay 12 / Kitfox; Steam v50+)

**Progression.** No tech tree; ranks (barony → duchy) by population and wealth, nobles' demands. Depth is
the frontier: cavern layers with their own life and threats, a catastrophe at the bottom. Self-set
megaprojects answer a stable fort *(general knowledge)*.

**Escalation with explicit triggers** (v53 difficulty page).

| Trigger (five levels) | Normal | Hard |
|---|---|---|
| Population | 20 / 50 / 80 / 110 / 140 | halved |
| Created wealth | 5k / 25k / 100k / 200k / 300k | halved |
| Exported wealth | 500 … 30k | halved |

- **Who reacts:** civilisations, megabeasts and werebeasts. A standard megabeast needs 100k wealth, 10k
  exported and 80 dwarves; forgotten beasts need 50k created wealth and an opened cavern. Megabeast and
  werebeast attacks come every 10 seasons on Normal, 8 on Hard.
- **Raids and sieges:** two raids before the first siege, then 3 raids between sieges (1 on Hard). Each
  attack has a 25% chance (50% on Hard) of being a siege. Siege sizes are 50 / 300 / 1000 / 500 on Normal
  and 100 / 600 / 1500 / 750 on Hard.
- **Ecological triggers:** felling more than 25 trees (10 on Hard) angers neighbouring elves, and in
  savage wilds 5 trees (1 on Hard) can draw an attack. These "wilderness irritation" settings are the
  genre's nearest precedent for the land answering what you take.

**Mood.** Stress drives tantrums; tantrum spirals are the classic death from inside *(general knowledge)*.

Sources: [Difficulty](https://dwarffortresswiki.org/index.php/Difficulty), [Megabeast](https://dwarffortresswiki.org/index.php/Megabeast),
[Stress](https://dwarffortresswiki.org/index.php/Stress) (not re-read).

## 5. Other references, where they add a distinct mechanism

- **Oxygen Not Included** (Klei), the nearest match to our setting: Duplicants on an asteroid with closed
  gas, water and heat cycles. Morale expectations rise with each skill learned, so growth raises demands;
  below the expectation, stress rises 2.5% per point per cycle. Imperatives are long goals with no timer:
  Colonize (200 cycles, morale 16, 12 Duplicants, a Great Monument); Escape (one Duplicant to the farthest
  point, plus in Spaced Out colonies on 5 asteroids and the Temporal Tear); Exploration (study artifacts).
  Planet packs tie a goal to buried machinery (reconnect Ceres's geothermal plant). Spaced Out spreads one
  colony over several asteroids.
  [Morale](https://oxygennotincluded.wiki.gg/wiki/Morale), [Achievements](https://oxygennotincluded.wiki.gg/wiki/Achievements).
- **Against the Storm** (Eremite) never settles into a sandbox. Each settlement is a short run: fill
  Reputation before the Queen's Impatience fills. A Blightstorm periodically wipes every settlement, a new
  map is generated, and unlocks carry over; reforging a seal weakens the storm. Hostility rises with time,
  villagers and opened forest glades, so exploitation raises danger *(rates unverified)*.
  [Wikipedia](https://en.wikipedia.org/wiki/Against_the_Storm_(video_game)).
- **Surviving Mars** (Haemimont / Paradox). Mysteries: one per game, chosen or random; it starts only once
  the colony is ready and unfolds over tens of sols, mixing disasters, alien anomalies and unlocked tech, a
  slow-reveal arc over a builder. Green Planet adds four terraforming parameters (atmosphere, temperature,
  water, vegetation) moved by buildings and 7 special projects. Lichen prepares soil for later plants, and
  overshoot has side effects (excess greenhouse gas brings acid rain that hurts soil).
  [Mysteries post](https://www.paradoxinteractive.com/games/surviving-mars-relaunched/news/mysteries-of-mars),
  [Green Planet](https://www.gog.com/game/surviving_mars_green_planet).
- **Terra Nil** (2023), a reverse city-builder in phases: clean the soil; grow grassland, wetland and
  forest (forest needs ash from burning your own buildings); bring back fauna; dismantle everything. The
  end state is a working ecosystem with your footprint removed.
  [TechRaptor](https://techraptor.net/gaming/reviews/terra-nil-review).
- **Farthest Frontier** (1.0 on 2025-10-23). Pressure comes from many small real systems: soil fertility
  and crop rotation, weeds, disease tied to water and diet (cholera, scurvy, plague), wildlife and raids. A
  forum report says hard mode mostly bites sprawling towns, and only late.
  [Wikipedia](https://en.wikipedia.org/wiki/Farthest_Frontier),
  [Steam](https://steamcommunity.com/app/1044720/discussions/0/3463849349646858903).
- **Banished** (2014), the cautionary tale: winter, starvation, fire and ageing cohorts, but critics found
  difficulty fell as the town grew and there was no end goal ("survival becomes less of a focus and city
  management takes over"). [Wikipedia](https://en.wikipedia.org/wiki/Banished_(video_game)).

## 6. Patterns that hold engagement without sandbox drift

1. **Pressure scales with the colony** (DF triggers, RimWorld raid points, ONI expectations, FP2 tension);
   where nothing scales (Banished, early Timberborn) the late game goes slack.
2. **Hazards you can't bank against forever** (Timberborn's ramp plus badtide, Frostpunk storms, the Blightstorm).
3. **A horizon goal that costs everything** (Wonders, RimWorld endings, ONI Imperatives, Utopia goals).
4. **A slow reveal** (Surviving Mars mysteries, DF depths, Winterhome).
5. **Resets or new maps** (Against the Storm, Spaced Out, Archonexus).
6. **Society answers back** (Frostpunk, DF stress, RimWorld breaks): resource choices become moral ones.
7. **The land answers what you take**: only weak versions exist (DF elves and wilderness irritation, glade
   hostility, acid rain). Cubarium's real ecology does it at full strength; no game here does.

## 7. Options for cubarium

Every option has to respect Wrysk's standing calls (roadmap §2, §8 and §9): no eco-health score,
hostility meter or forecast meter; never script a punishment or speed a process up on the quiet; shape
situations, never score behaviour; lost species stay lost; progress comes from study. §9 also keeps moods
and social sim, factions, a wealth-scaled threat director, campaigns and metaprogression out of the
prototype.

**Option 1: escalating dry seasons on a Timberborn-hard ramp (the difficulty spine).**
- *What the player sees:* each year's dry season is drawn from a range with a handicap ramp, so it runs
  longer and harsher than the last. Real signs telegraph it: the aquifer falls, siphonreed wilts, grazers
  crowd the wetland edge, the field guide records how long the pool held last year. The hard default is a
  short wet season and a long dry one (about 1:2 to 1:3 at full ramp), a lean start, and a first dry
  season that is short but real. After a few years a second kind of hazard arrives, so a cistern isn't the
  whole answer: a storm-flood year (stream swell already exists), a longer cold snap, or one species
  blooming, each from the world's own physics.
- *What the sim needs:* a per-year weather schedule whose numbers are registry knobs. The closed
  hydrology and the drought lock already exist.
- *Cost:* S–M. *Conflicts:* none, as long as the ramp is a stated world parameter shown in the scenario briefing
  (hiding it would be a quiet speed-up) and the forecast comes from signs in the world, not a meter.

**Option 2: the Core arc (a slow reveal with a horizon goal).**
- *What the player sees:* the spring reads as natural until a deep dig or a study of the water reveals
  the Core in stages (like a Surviving Mars mystery or Dwarf Fortress's depths). Study opens projects in
  turn: read its output, tend it, then repair it or wake a dormant function (a second spring, a stronger
  air shell, a vault of lost species). The last stage is a goal on the scale of a Wonder or an Imperative.
  Damaging the Core is a crash pathway: the stream fails.
- *What the sim needs:* the Core as an entity whose output follows a physical budget shared with colony
  pumping (the aquifer or the mineral stock), so overuse weakens it, never a timer; spring flow tied to
  that output; study gates and field-guide entries for places; a discovery hook on deep digs.
- *Cost:* M. *Conflicts:* the lore is already accepted. A timed decline would be a scripted punishment.

**Option 3: an asteroid chain in the manner of Against the Storm (engagement across maps).**
- *What the player sees:* after the first dry season, a choice: stay (open-ended, with the ramp
  continuing) or send a party on to the next asteroid. Each asteroid has its own climate preset, species
  mix and Core condition; a bare one is the terraforming mode, where Q5's milestones (C) apply. The field
  guide carries over (knowledge travels, stock doesn't). A species lost here may live on another asteroid,
  which gives the off-by-default drift-back switch a natural home and makes reintroduction a voyage.
- *What the sim needs:* per-asteroid scenario presets, a field-guide save separate from the world save,
  and travel as a menu step at first.
- *Cost:* L. *Conflicts:* §9 rules out campaigns and metaprogression for the prototype, so this is a later phase.

**Option 4: demand that grows with the colony (pressure without a director).**
- *What the player sees:* needs climb as the colony grows and specialises (the Oxygen Not Included and
  Timberborn pattern): specialists want shelter and a varied diet. So demand outruns any patch's regrowth,
  which is the roadmap's §2 hook. The wildlife answers through its own senses: the pack smells the meat
  store, scavengers follow middens, bellwings visit the gardens. This is Dwarf Fortress's wealth trigger
  rebuilt as ecology.
- *What the sim needs:* a small needs ladder per colonist on top of the existing gut and rhythm; stores
  and middens as smell sources; unmet needs that cost work speed or health.
- *Cost:* M. *Conflicts:* §9 rules out moods and a wealth-scaled threat director. This option stays legal only if
  nothing tallies wealth and needs act on bodies rather than on a mood score.

**Option 5: Frostpunk-style societal pressure (later).**
- *What the player sees:* colonists carry the planned three inherited temperament traits, and stances
  form around land use (conserve, exploit, revere the Core). Big choices act like Frostpunk laws: hunting
  the pack, felling the old grove, opening the Core. Promises come with deadlines. When a choice goes
  against a colonist's stance, they refuse, slow down or leave, so society shows through what colonists
  do, not a hope bar.
- *What the sim needs:* traits, a per-colonist stance that reacts to events the colonist can see, and a
  decision UI.
- *Cost:* L. *Conflicts:* §9 rules out moods, social sim and factions, and Wrysk said "later". A hope or discontent
  meter would clash with his no-meter stance.

**Difficulty knobs mapped to Timberborn hard** (for Option 1; usable now)

| Timberborn | Cubarium equivalent (world parameter, registry row) |
|---|---|
| Season lengths, with the handicap ramp | wet and dry length ranges per year, plus the number of ramp cycles |
| Starting food and water | the founding store; whether the cistern starts empty |
| Consumption % | stays at 100%: guts are real, so scaling them would fake the biology |
| When badtides start | the first year a second hazard kind can occur |
| Injury chance | predators' willingness to take colonists: emergent, so not scaled |
| Rubble refund | material recovered when a structure is removed |
| RimWorld's yield % | not used: plant pace stays (the food-budget decision) |

## 8. Pairing

**Best pair: Option 1 + Option 2.** Option 1 ports Timberborn's own answer (a ramp of hazards, with a
second kind added later) and gives the hard default cheaply, on systems that already exist. Option 2
supplies what Timberborn needed Wonders for: a goal on the horizon and a slow reveal, so a stable colony
still has somewhere to go. Unlike a Wonder, the Core is physical, so neglecting or overdrawing it hurts.
Together they cover patterns 2, 3 and 4 from §6 on one map, inside prototype scope; the ecology already
supplies pattern 7 and much of pattern 1. After that, Option 4 is the natural next step. Options 3 and 5
carry engagement past one map and add the society layer; §9 places both after the prototype.

**Main risk: Timberborn's failure mode.** If one structure, a big cistern for example, beats every dry
season, the ramp goes slack. The ecology is the guard: pumping degrades the wetland edge and the aquifer,
so banking water costs habitat. A P0 probe should check that the ramp can't be fully banked against
before Option 1 counts as working.
