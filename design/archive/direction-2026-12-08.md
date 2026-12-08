---
design_status: leaning
last_reviewed: 2026-10-27
---

# Cubarium — game-design direction

Wrysk's stated direction for what the game and the ambient piece should be, collected from
conversations and dated, with Wrysk's words quoted where they carry the point. This is a
**leaning**, not canon: only items citing an accepted ledger entry (D-NNNN in
[0_Canon/DECISIONS.md](../0_Canon/DECISIONS.md)) bind. Where two items disagree, the newer dated one
supersedes the older. Items marked *idea* are not decided at all.

**Archived 2026-12-08: add nothing to it.** This log was split into topic documents, listed in
[design/README.md](../README.md), "Direction by topic"; they hold the direction now. This file is history.
The full log as split (other sessions' uncommitted entries included) is
`/archive/keep/cubarium/2026-12-08-rules/before/repo/design/direction.md.working-copy`.

## Principles

- **Colonists can enrich the world** (2026-10-27): "the world shouldnt necessarily be better off
  without the colonists. colonists can enrich and create a fuller world thats more fun to watch."
  Stewardship should offer positive possibilities for the living world as well as consequences
  for extraction. Specific mechanics remain open.
- **Art, species attachment and local stories are selling points** (2026-10-27): "a big selling
  point for Cubarium would be the artwork and relatability to the alien species, as well as story
  building in an isolated world. another reason why real arists is a must-have."
  Wrysk intends commissioned art to replace generated assets; the existing art direction remains
  his. Funding context is recorded in `design/handoffs/prelanding-gameplay-2026-10-26.md`.
- **Balance through roles** (2026-10-05): "too many nutrients locked in a mushroom infestation?
  something should be thiving that eats them because theyre so abundant. this idea should go for
  everything. ... numbers arent always enough." Ask what should thrive on a runaway stock; rates
  come last (WORKING_POLICY.md "Balance through roles").
- **Eaters hold numbers** (2026-10-16): "ideally if theres more of them then someone eats more. and
  i mean its okay if populations go through cycles". Populations are regulated by predators,
  catchability and the food web. Abstract regulators (crowding, density death, caps) exist only as
  off-by-default switches ("might be a useful toolkit").
- **Shape situations, not behaviour** (2026-10-08): "if animals dont have to move to ever get food,
  thats an issue with the food supply being too abundant. we really need to stop "telling them what
  to do" and construct situations which naturally push towards the desired behaviour." Nothing
  rewards a behaviour; absurd world models are fixed at the world; each rule is a plausible response
  to what the animal senses (WORKING_POLICY.md).
- **New organisms are alien** (2026-10-17, on a proposed parasitoid wasp): "wasps are boring and
  nobody likes them anyway, and they arent really alien". A new organism is pitched by ecological
  role, then as alien takes; the real analogue is only the plausibility argument. Options that tie
  into existing species are preferred.
- **Look is Wrysk's.** Art, palette, bodies, motion, terrain look and UI are Wrysk's calls
  (`design/game-art-workflow.md`); the binding art document is
  `design/art-direction/Cubarium_Art_Direction_v0.1.md` (2026-09-17). Palette family (2026-09-11):
  Outrun / desktop-wallpaper (indigo, violet, electric cyan, magenta, one warm accent); the piece
  runs at 60 fps.

## Setting

- **Asteroid belt round a red dwarf** (2026-10-19, "fyi for lore"): "this is gonna be like a weird
  astroid belt around a red dwarf so we can think of each asteroid as its own micro world. and
  somehow theres gravity and atmosphere.. lol". Each map or cube is one asteroid with its own closed
  web; physics is hand-waved on purpose. Red-dwarf light shapes biology (near-IR flowers and lures,
  see Flora).
- **The Core** ("yeah that works"): an ancient race's machine in each asteroid explains the pumped
  spring, gravity and air. It reads as natural until colonists dig deep enough; ambient pieces never
  show machinery. In the colony game: find it, study it, damage it; in a bare-asteroid terraforming
  mode, waking it could be the first goal. Seasons (2026-10-19): "the core is doing a maintenance
  cycle and circulates less water? this actually could fit into progression so like eventually it
  will just break and you have to rebuild it to bring back wetness".

## World and terrain

- **Wardian's display world: wide and deep** (2026-11-03, after the flood wrecked its old 640 × 128 × 96 world): "yeah
  have wardian start a new world. id honestly do a wide world thats twice as deep or at least 128 deep".
- **Fixed-view rule** (2026-09-16, 30° tilt): "try not to have any occlusions because of terrain ...
  make the height peak or plateau at the far edge". Strip/ring fixed view only, not torus worlds.
- **Terrarium generator is the bar** (2026-09-22/23, Kowloon/Hong Kong massing;
  `design/handoffs/landscape-generation-rethink-2026-09-22.md`). Mostly open levels plus some
  chambers; the cat tree inspires terraces and spaciousness only. Terraces not flat, levels not one
  storey height ("that part immediately is what kills it"); plants top out like earth trees.
- **Square worlds wrap both ways** (2026-10-23, "yeah wrap both ways, go with A"): 512² worlds are a
  torus, free camera only ("square can be free only, sure"); the strip keeps its ring and back wall.
  An automatic ambient camera (drone sweeps) is later. `design/wrap-both-ways-plan-2026-10-23.md`.
- **Map types** (2026-10-21 → 10-24): a growing roster, each first-class. The rolled scarp is tests
  only ("honestly i hate the scarf map"); ridge/massif/crater rejected ("sooo bad ... everything is
  so flat and sparse"). Lakes big and irregular. Target looks: the six Flux 3 concepts
  (`art/gen/runs/terrain-concepts-2026-10-23/flux3/overview.png`). Method: compose → layered height
  stack → water → voxel carve ("yah go with A"); build order stacked masses round a lake → karst →
  caldera → mesas → fjords → valley lakes. Research:
  `design/7_Research/terrain-creative-{opus,astra}-2026-10-23.md`.
  - Rules from the stack rounds: always erode after generation; features whole or none; outlines
    shaped by geology and water, never spline blobs; routes up look like geology (talus, ledges),
    never stairs; coverage over "fewer, taller, narrower"; vary softness and height.
  - Round 5 approved (2026-10-24): "round 5 looks amazing"; "landmarks can be on the lakes shore".
    Headroom: "we gotta leave room at the tallest map point so that plants and animals can still fit
    ... itd be okay if its just enough height for colonists and maybe some of their buildings".
    Letting life go above the grid locally: open.
  - All six concepts wanted (2026-10-27): "i remember liking all of them; we just started with that
    one". The stacked masses go in the New World picker and the Map Editor ("yeah we should add it").
  - Caldera: a big fall, about 200 L/s against the terrarium spring's 1.6–8 L/s (2026-10-27): "i like the
    idea of a massive flow, if we can make that happen".
  - Karst round 1 is the right direction; round 2 goes after the tower shapes first (2026-10-28, on
    uneven setbacks, rubbly soft towers, no stripes, broader channels, fewer slimmer towers): "k go on
    to round 2".
  - Caldera redesign (2026-10-28, after round 1): the crater lake on top is the spring source, and a
    waterfall out of the caldera feeds a river through the valley around it: "what if the top is a
    lake and also the spring source, and then theres a waterfall out of the caldera the goes down to
    a river that runs through the valley area around it". With round 2's look fixes ("you can do
    option 1 but with my feedback as well").
  - Caldera round 2 "looks really good" (2026-10-28). A wish, not a requirement: more flat ground along
    the crater lake's shores, or a softer outer slope, so that "you progress tech enough to build stairs
    up to the top and its like a perfect safe habitat and theres room there to build homes and
    workshops ... but anyway it looks good as it is too. lets worry about water cost later."
    Chosen the same day, from the topographic maps (rim top about 44–74 m² flat, a 4–6 m cliff ring all
    round): a flat shore bench just above the lake inside the rim, keeping the outer cliff so the top stays
    safe and needs stairs: "yeah B, go with the shore bench". Not chosen: softening the outer slope.
  - Karst round 2 (2026-10-28): "looks really bad. everything is flat and the karsts are tiny and sparse
    and nothing could use them. the first round looked better. i think the agents are taking the flux
    illustrations too literally rather than taking their general idea." Next round close to option 1
    (raise the islands, rough the towers): "keep the number of karsts but make them bigger".
  - Natural terrain, not vector shapes (2026-10-28): "the waterways look programitically drawn in a
    vector drawing tool... what happened to like using natural fractal land algorithms? im sure there
    are all sorts of different variants for base terrain and then we can add features on and then do a
    blending step". A shared pipeline (base terrain → add features → blend) is the leaning; Astra
    xhigh reviews the process and proposes it.
  - Map views (2026-10-28): full-size 2D topographic maps (height heat map, water shaded), from "a
    small tool / library that reads a map file and generates a 2d topographic map from it".
- **Water sleep** (2026-10-28): built but untested at scale → ship it on: "if so, just use it anyway".
- **Founding** (2026-10-23): "waay too much time spent on water physics ... just like plop them down
  do some checks, move on?" Set lakes and moisture directly (basins filled to spill level); a fix
  that changes how a founded world looks is still Wrysk's call.
- **Scale** (2026-10-18, colony path on bigger maps): per-column water table ("i almost definitely
  think we should make the water table change"); "definitely we'll make optimizations for things
  that arent visible"; bigger sim voxels with organism graphics at today's resolution. **The camera
  decides drawing only** ("yeah go with A"): ecology runs the same watched or not. Groundcover
  becomes a per-face carpet, trees and glowcaps stay stands; chunked HPA* pathfinding ("i like the
  suggestions"); vine as a rock-seep drinker later.
- **Sim speed** (2026-10-27): "the biggest idea i think would be reducing the sim voxel size, and making
  the finer details more cosmetic, or use some LoD system"; water "i want the local detail, but maybe its
  possible to reduce it to larger block level calculations when its not surface or flowing"; minerals and
  roots coarser. On the cost lookup (`design/7_Research/sim-cost-2026-10-27.md`): "yeah do C": the cheap
  same-ecology steps first, a coarser-voxel design note in parallel to decide on with their numbers.
- **Sim speed, an order of magnitude** (2026-10-31, after the render benchmark measured 2.5–5 ticks/s at
  512²): "we need like an order of magnitude simulation improvement, whether than maybe means finding ways
  to cut fidelity or grouping things"; "the rain causing the whole map to update concerns me". Asked
  whether moss/turf carpeting (the groundcover field) was on. To pick up in a morning session.
  Later that night: "not just code improvements, like we need an order of magnitude change, or be able to
  massively parallelize". On the options (`design/7_Research/sim-order-of-magnitude-2026-10-31.md`): "yeah
  definitely do the shared map fix" (animals read shared maps instead of each searching); "your plan, 1-3, then
  4 sounds good": (1) rain soaks into the ground where the soil can take it, only runoff moves; (2) the shared
  maps; (3) a slow clock for slow systems, bellwings deciding at the walkers' rate, soil water and upkeep once a
  second; then (4) tiles that use every core, or water on the GPU: "water moving to gpu might be something that
  could have a big payout, even in game". 2026-11-05, with the water on the GPU by default: "yeah measure it first" = time steady rain against dry on main with the GPU water before building (1); if rain is within about 10 % of dry, drop (1). Measured 2026-11-05 (World 5, 5090, labd 1105-001403-rain-gpu-f256, runs/rain-gpu-2026-11-05/job/run/report.txt): steady rain 43.6 ms a tick vs dry 41.5 (+4.9 %, dry drift 2.4 %), so (1) is dropped. The water leg itself grows 17 -> 30 ms in rain but runs beside the animals and plants.
- **Plant neighbour lookups, 2026-11-02:** after the block-layout test came out slower at every size, he asked about
  per-plant neighbour lists ("since theyre not really going to move"); shown they would cost ~100 MB and that a
  per-column index (~1–2 MB) plus stable plant ids avoids rebuilds on add/remove, he approved a spike of the
  column index on the slow phases first: "yeah sounds worth trying".
- **Full GPU water, 2026-11-02:** shown CPU fixes at 38 ms dry / 76 ms downpour (tick 57 / 96 ms vs the 50 ms real
  time needs) and the spike's 0.3 ms vs 5.7 ms, he chose to build the full substep loop on the GPU now, AMD compile
  check first, CPU water kept as the fallback: "yes do it." The AMD check is a data point, not a gate: "if it doesnt work i dont
  necessarily want to stop the effort ... we might need to go back later to support older hardware."
- **Sim speed, 2026-11-02.** Plants: spread the 2 s plant step over its 40 ticks ("yeah do 1"), with
  dependent updates incremental: "do the other dependent updates incrementally with the plant updates
  rather than having sections of the world that are out of sync with eachother"; slices are "random tiles
  and try to optimize for memory", plants stored in sized blocks (block size from a spike, predicted from
  L2+L3). Animals: "sorting animals into blocks might not be worth the extra work, especially since they
  move. but we should probably be storing like 'whos in this block' by ID like minecraft does". Bellwings
  stay at 0.05 s: "k drop bellwing. maybe keep an eye on it in future profile runs. especially if theres
  like a bellwing swarm". GPU water: a spike first ("yeah do 2"); "i dont mind if we use CUDA first. we
  could also do that thing where we write rust transpiled gpu code". Snails pick water by walk distance
  ("use (1) for the snails").
- **Ripple-snail water choice** (2026-11-02): "use (1) for the snails" on shared-maps
  §7: choose standing water by walking distance, so a thirsty snail takes the pond it can
  reach soonest rather than the straight-line nearer pond across a ridge. Implemented in
  WATER-FIELDS (M5); the film facts refresh on their own timer, independent of plant slices.
  No water in reach (2026-11-02): asked whether a thirsty snail with no water within its search
  range should go looking, Wrysk: "yeah sure have it wander".
- **Groundcover look** (2026-10-31, on `art/gen/runs/groundcover-2026-10-27/look-{density,young-tree}.png`):
  "theres literally no difference visually on any row from a/b". So the cheapest, already-built options: whole
  tufts placed by per-face density on their own face (no 3×3/5×5 window), and the tuft stays drawn under young
  trees (today's under-layer merge). The field's default-on switch is for the morning sim session.

## Water and weather

- **Closed cycle** (2026-09-20): evaporation and transpiration feed a lumped atmosphere; showers
  draw from it; visible clouds on top. A drought lock is a feature: in the game tech restores
  reserves; for the ambient piece, reject non-viable worlds or add water by hand.
- **Terrarium water** (2026-09-23): a breathing lake; the spring draws from the aquifer, never the
  atmosphere ("that will affect weather"), from high plateaus with long courses.
- **Rain leads, the spring corrects** (2026-10-19): "id lean towards c but only as a correction ...
  1/10th flow feels like a lot to cut. the new large colony maps might want to have more than one
  spring and with different or smaller volumes that trickle into a larger river/ lake system."
- **Cloud store and dry season** (2026-10-19, "all sounds good"): clouds rain by thickness and burn
  off as air warms; "the pump shuts down during maintenance"; dry season = pump off (maybe a
  trickle), warmer, clear skies (overcast "will feel weird"); transpiration falls as air saturates
  (2026-10-20). Open: mid-to-late dry-season showers. The dry season is an option (2026-10-06), on
  only in Wrysk's display config.
- **Thin water** (2026-10-19): "like surface tension would never allow this. 1mm might even be too
  slim". Retention depth ≥ 1 mm below which water doesn't spread (nothing deleted); thin water fades
  in by depth; creeks sized for the stream plus an overflow branch, reviewed visually by Wrysk.
- **Virtual pipes** (2026-10-20): "yes option 1 pipes. i do think theres some value is surface
  physics, but we dont need to actually simulate that; shader effects which make lakes look less
  like mirrors would be fine". No wave physics; caves keep the confined rule.
  `design/7_Research/astra-water-flow-review-2026-10-20.md`.
- **Fidelity per mode**: display water every tick (2026-10-04: "for actaul display runs i dont want
  4x slower flow"); studies full water since 2026-10-19; fast-forward coarser.
- **Weather** (2026-09-24 on): day clock a setting; rain drawn from humidity, temperature and time
  of day per climate preset (default tropical jungle); storms short and intense. Night stops
  photosynthesis. Day sky "red dwarf" (dimmer, redder, lilac zenith).

## Flora

- **Succession** (2026-10-03/05): velvetpad moss is the early colonizer; springturf is "like wild
  grasses (and maybe wildflowers later)", drought-resistant, more foliage than moss; the world must
  not get leaner. Woody plants win by shading ("woody plants are supposed to beat grass… that's
  intentional"; "seedlings deffo shouldnt just colonize and murder the grass").
- **End state**: "i want vault trees to spread for sure. and definitely groves of lanternberries. i
  guess itd be nice if we came up with a way for grass to have its own niche so that meadows are
  also present" — judged by at least one continuous meadow patch, not a share number.
- **Springturf spreads** (2026-10-04): wind seeds, burrs carried by animals, runners. In drought
  "grass should go dormant in drought and not starve".
- **Springturf stays green between rains** (2026-12-02, after a replayed day of World 5 showed the
  whole meadow woken by an afternoon rain, its root water gone about 1.5 game hours after the rain
  stopped, and all of it straw by midnight; asked whether turf should stay green through an ordinary
  gap between rains and go straw only in a real dry spell): "yah turf should stay green between
  rains, do the water budget". So the straw state is for real dry spells, not for the hours after a
  rain; what counts as a real dry spell is not settled. The water budget comes before any number
  changes.
  Then, shown the budget (98.6 % of the root zone's loss is the turf drinking; a full meadow drinks
  23 mm a game hour, 100-200 times a real meadow per game day while rain is about 12 times nature;
  straw turf keeps drinking) and offered drinking per area of ground at about a tenth of today
  together with straw turf drinking nothing: "yah build 1 and 2". Both are to be built. Predicted
  from a small model, not a run: 94-98 % of turf green through the replayed day; the dry season is
  expected still to turn it straw.
- **Glowcap**: caves and dark overhangs ("really love", 2026-10-01); coexists with plants ("normal
  mushrooms grow under trees and are symbiotes"); stands get eaten (2026-10-07: "theyre still
  growing too fast ... and not getting eaten"). Candle-like flicker; not near-IR.
  2026-10-26, after the slow-rot test found the sun killing ~97% of new glowcaps on open litter: "maybe
  mushrooms dont need that much shade? just enough dampness? or maybe theres kinds of fungi that dont
  need shade. its a red dwarf, so the light spectrum is way red-shifted compared to earth, so this
  probably affects what kind of light the fungi can tollerate"; "we could also model it more realistically,
  with more of the fungi's body in the micelium than in the fruiting body" (leaning;
  `runs/rot-eco-2026-10-26/why/report.md`). 2026-10-27, on the plan (mycelium in the litter and soil, hurt by
  drying not light; caps a small share; mycelium grows with the food in reach): "mushroom plan sounds good. caps
  can also pop up at night, since regular fungi can make their fruiting bodies pretty fast too like after a wet
  spell i think".
- **More fungi** (2026-10-27, to come back to): "the less UV light should mean theyre much more able to grow
  abundantly on the planet. we can make like large fungal stands like primitive earth and make them either
  partly edible (glowcaps should be edible by colonists too i thikh) or even dangerous depending on the route
  we go".
- **Latticevine** (dossier D15): rock-face ivy; takes the tallest walls, grows up walls and down
  from overhangs, spreads by runners, dormant in drought; must be easy to see ("i cant really tell
  where any latticevine is", 2026-10-02).
- **Near-IR flowers** (2026-10-08): "theyre meant to reflect near IR from the red dwarf sun, not
  emit it". Flowers reflect and go dark at night; only the lanternjaw lure emits, mimicking a full
  flower; nectar is near-IR reflective, so a drained flower dims.
- **Fruit and pollination** (2026-10-09, "yes"): lanternberries set fruit only where a bellwing
  visited; chain lanternjaw → bellwing → berries → seedporter → seed spread. 2026-10-22: bloomcrown
  nectar cut to a quarter, vine flowers in clusters, the bloomcrown's "swelling heart" fruit for
  seedporters and colonists.
- **Glassfilm light under a red sun** (2026-10-27): on letting the film live deeper, "we could lift it a
  bit at least. on the other hand, we're dealing with a much redder spectrum. doesnt IR get readily
  absorbed by water?"; then "yeah B.": water takes the red dwarf's light fast (about 2 /m, against
  0.8 for Earth-like red), and film growth levels off in bright light (half speed at about 15 % of
  full light). So the film's lower edge is set by light, about 2 m in open water and shallower
  under cover, not by a fixed depth; the deep middle of a lake stays bare.
- **Other**: "drained soil should still hold water" (2026-09-23); glassfilm "should definitely die
  when it dries out" (2026-10-02).

## Fauna

- **Motion**: pace in body lengths, ~1 BL/s cruise (2026-09-14: "calibrating to px doesn't seem the
  right units"); motor cost by rough physics (2026-09-16: "model everything as balls or cylinders");
  stop-and-go (2026-10-09: "sometimes stoped to pause and inspect, then moved on"). Seedporter "can
  glide like 2x their base speed. and climb is slower that walking."
- **Real senses** (2026-10-06; `design/7_Research/senses-review-2026-10-06.md`): the real analogue's
  senses, not a search knob. Veilhound "like wolves or lions"; bellwing smell-led, drawn to bright
  near-IR; seedporter "excellent vision, just like monkeys and other primates."
- **Defence by body plan**: frondgrazer = armour ("their body plan kinda doesnt look like something
  that would move fast"), hunkering under its shield; but (2026-10-07) "id like to see heards
  running visually as well. so there needs to be a balance of running and hunkering". Herding made
  to pay by the world (2026-10-09, option C). Loftstrider stands its ground; seedporter goes to the
  trees. Prey watch a resting predator instead of fleeing (2026-10-06).
- **Loftstriders aren't territorial** (2026-10-16): "they have no reason to attack a veilhound that
  isnt actively hunting ... loftstriders should probably move off when veilhounds are nearby".
- **Predation** (2026-09-28, `design/predation-and-flight-2026-09-28.md`): wounds, not one-hit
  kills; lanternjaw egg bank and host-riding larvae; Veilhounds with den, one breeder per pack,
  territory; cubs "should be very expensive to birth and to rear. like lions and wolves only have
  one litter a year" (2026-10-06). Wrysk wants some way of noticing when a hunt happens.
- **Bellwings and snails** (2026-10-06/09): bellwings breed fast ("the point of having the
  population boom was so that they can be eaten"); ripple-snails are amphibious and lay on land.
  2026-10-27: a boom should cost something ("having them explode doesnt really affect the ecosystem
  (though it should)"). "sure do A": in a boom the larvae can strip their host plants, then starve
  and crash (boom and bust); crops become a larva host once farming exists. Check whether booms
  follow the Veilhounds' loss ("we should really find out whether the bellwing boom was really
  because the veilhounds dissapeared"). The 24 h run says they don't. On how: "C sounds okay" =
  larvae on tree crowns only for now (vines regrow too fast to strip), and Wrysk's vine split returns
  once vines pay for being eaten. 2026-11-04, after the crowns-only run (bellwings held at 20-45 adults, most crown larvae eaten by seedporters and tree-guard colonies; runs/bw-crowns-2026-10-27/reading.txt): "you can do your suggestion" = crowns only, plus cover in thick foliage: larvae deep in a dense crown are harder for predators to find, and larvae on a thin or stripped crown are easy to find, so bellwings build up on big leafy trees, strip them, and are eaten as the crowns thin (boom and bust through the host). 2026-11-23, after the 20 h check of that (no build-up: adults fell from about 90 to 30-34, crowns thin from hour 2 so cover averaged 0.2-0.5, late larvae starved; runs/bw-cover-2026-11-04/): "go ahead with merge"; it is the default, and the next round looks at the host crowns. Lanternjaws: "feel like we should fix the lanterjaw birth rate"
  (most eggs die unhatched). "yes do A": a hatchling with no host in reach at dusk goes looking
  for one nearby, and lives free as a scavenger if it finds none. The adult-nearby hatch block goes
  off: "im not sure adult nearby is something we still need tbh. seems like the population is
  already fairly self limiting. try without that and if it explodes, we can turn it back on, or
  instead of "any" its a max-of-N." Snail and capgnawer young dying of old age before they grow
  up: "we really need to fix growth for those other species." Not by a longer life: "48h snails
  seems too long. id prefer they grow faster if possible."
- **Rhythms** (2026-10-09; Wrysk confirmed 2026-10-26 that this supersedes the 2026-10-06 diurnal
  pass): rhythms are leanings with random rests, not on/off. Littershredder "randomly always active
  … just take random breaks"; capgnawer nocturnal-leaning; grazers mostly day, vigilant at night;
  **Veilhound hunts any time** and "like lions tend to sleep or play a lot when they arent hunting";
  loftstrider more active by day; **bellwing more active at night**, "huge swarms at dawn/dusk";
  seedporter diurnal.
- **Heights** (2026-10-09): vaulttree tops out of loftstrider reach; the Veilhound "can get up on
  its hind legs and probably jump a few feet on top of that". Seedporters glide and climb; bellwings
  truly fly.

## Animal behaviour

- **Learned brains parked** (2026-10-18): "yeah i think its probably time we park them. maybe we
  could reinvest towards temperment affecting the rules choices?" Rules drive every animal,
  colonists included; brain code stays in the repo. Brain-era record:
  `design/behaviour-ai-2026-10-11.md`.
- **Signals, no group mind** (2026-10-11, "suggestion B seems right"): sight and calls only; the
  pack record is bookkeeping. Rest mostly light (2026-10-12, "it sounds more interesting to watch").
- **Calves** (2026-10-12): mother guards hers hardest; "young loftstriders and non-infant
  seedporters should have some level of curiosity to stray from their parent and explore though,
  increasing the older they get" — by disposition, not reward.
- **Hunt targets** (2026-10-12): about one loftstrider a game year per pack, mostly strayed calves;
  an adult once in several years; standoffs that usually end with the pack giving up. A target to
  bracket, not a gate.
- **Temperament** (2026-10-18 on, `design/temperament-2026-10-18.md` §0): three traits (bold–shy,
  social–loner, restless–patient; "3 traits is a fine start"); young copy the mother plus a nudge
  ("A is fine for now"); about 1 birth in 10 fresh; fixed for life; scales rule numbers ±40 %
  (2026-10-20: "40% is good. 80% is way too strong"). If two-parent mixing comes, never close kin
  ("any way we could not have oedipus incestual lineages in this game?"). *Ideas, parked*:
  experience shifting traits; an LLM "teacher".
- **Idles are random actions** (2026-10-11): "dont play 24s animations on repeat.. idles should be
  like, randomized, like how in the sims or in WoW" — a still base plus short one-shot actions at
  random; the whole body moves; no idle reads as feeding.

## Ecology targets and balance

- **Rates held to a multiple of nature, tied to the day clock** (2026-12-02, a leaning and an
  audit to come, after plant water use was found 100-200 times nature against rain at about 12
  times): "this keeps coming up so i think we should come up with like general rules like "keep
  everything in a 10-20x range of nature" where that number is closely related to how much faster
  our day clock ticks. well actually i dunno cuz repro cycles are not 10-20x depending on how you
  count.. anyway thats what the audit will be for along with looking for suggestions on how to make
  all the numbers more cohesive". Wrysk is asking another thread (neon) for an ecology audit. Not a
  rule yet: the multiple is unsettled, and breeding cycles may not fit it.
- **Clocks scaled to a play sitting, tested against milestone scenarios** (2026-12-02, on being
  asked to choose a biological clock from the ecology blueprint; a direction for how to decide,
  no clock chosen): "i want to hold off. we really need to scale the clocks based on players' mean
  sitting time. and i think we need to make some tangible scenarios to test this against. like we
  know we want something bad to happen if the player cuts down all or too many trees. we should
  come up with a few scenarios that would be easy enough to see the consequences of and could
  result from player decisions. then we can see if our clocks make these realistic within the span
  of a play session. for reference, we can ask what the expected play time is in timberborn before
  the first drought and first badwater, as those are the two key milestones that gate your initial
  colony. we basically need a few milestones like that in this game." The clock decision and the
  ecology refactor that depends on it (Stage C of the 2026-12-02 audit) wait on this. The
  scenarios and the sitting time are not chosen yet.
  Same day, asking for other colony sims' milestones to compare: "afaic, both day and year clocks
  are variables we're deciding. we could have much faster days like timberborne." So the 2-hour
  game day is open too, not only the year.
  After the comparison in `design/7_Research/colony-pacing-2026-12-02.md` (other colony sims put
  their first gate 45 minutes to 2 hours in, with days of 5 to 17 real minutes): "yeah makes
  sense. and i think shorter days makes a lot of sense so you can see colonists going to sleep and
  arent waiting like 40 minutes for the colony to wake up so you can work again lol. so yeah i
  think the answer to the first dry season is we should follow what these games do for the first
  milestone, somewhere between 1-2hr normal speed, with my lean closer to 60-90min". So: the
  first dry season about 1 to 2 real hours in at normal speed, leaning 60 to 90 minutes; days
  much shorter than today's 2 hours.
  Offered 8, 10 or 15 real minutes a day: "maybe do 12 and we can adjust later? my feeling is that
  theres a fair bit of stuff we can observe the world doing at night which could be interesting so
  having the extra 40 seconds of night might be interesting. idk? and the first dry season can come
  anywhere from 5-10 day cycles (1-2hr) depending on how we tune difficulty or what prep actually
  looks like." So the working number is a 12-minute day (a leaning, to adjust later; nights are
  meant to be worth watching), the first dry season 5 to 10 days in. Not built: today's clocks
  stand until the ecology is re-worked against these.
  Same day, on the four-scenario test set (meeting the first dry season unprepared, felling too
  many trees, killing off the Veilhounds, and hunting out the grazers): "your four suggestions
  sound like a good set."
  Same day, on biological year length and progressive dry/wet cycles: "well yeah bio year should
  at least be visible to players after a few sessions. 12h might even be a bit long for that
  assuming like veilhounds have a litter once a year at most. dry seasons should get longer and
  wet seasons shorter as we progress." So: the biological year should be shorter than 12 real
  hours (e.g. roughly 6–8 h at 1× so annual events like a Veilhound litter are visible within a
  few sittings), and the Core dry/wet cycle is a progressive escalating schedule (longer dry
  seasons, shorter wet seasons over time) — separate from the fixed biological year.
  Same day, on fast-forward speed: "yes there will be 2x/3x although we're currently struggling
  just to get 1x.." So 2×/3× speed is planned (design pacing should read cleanly at 1× and
  benefit from 2×/3× once performance allows).
  Same day, comparing the 8-hour (`P4`, 40 twelve-minute days) and 6-hour (`P5`, 30 days)
  biological year rows in `design/handoffs/ecology-12m-pacing-blueprint-2026-12-02.md`: "i think
  8h is fine". So the working biological year is **8 real hours** (40 twelve-minute days, matching
  today's 24 h / 48 h mammal lifespans; still a working leaning until Stage C is authorised).
  Same day, on saves across the `1 org = 1 kg dry` unit change (Decision 4): "what i dont want is
  code that has to support both versions. if that means throwing out existing worlds, the only
  real cost of that is that established worlds we use to test have to be regenerated. so
  potentially converting is useful, but again, not code i want to maintain." So Stage C Package 1
  will NOT carry dual-version save/sim support in the codebase; existing worlds can be
  regenerated (or converted via a disposable one-off migration only if needed to fork a grown
  test save, never maintained in runtime).
- **Colony agriculture, domesticated grazers, pests, and invasive species** (2026-12-02, a leaning
  while sizing colony pacing and scenarios, not yet fleshed out or built): "i was also just
  thinking though colonists should have to set up agriculture so maybe thats part of having enough
  food. maybe its not so much an early gate thing but like their crops have to survive a dry season
  too and also not get eaten by pests (we dont really have any pests yet though). guess i havent
  fully fleshed it out but theres defintiely something there, whether or not we use it for this
  pass. agriculture needs to be super important for the colony. crops as well as domesticated
  grazers (potentially others). and potentially introduced invasive species!" So: agriculture (crops
  that must survive dry seasons and pests, plus domesticated grazers and potentially other
  livestock) is meant to be central to colony food supply, and introduced invasive species are a
  potential later ecosystem pressure. Not built; keep crop/pasture dry-season survival and wild
  herbivores/larvae acting as proto-pests in mind when sizing clocks.
- **Nursing, pup-feeding and healing at what an animal can earn, from real biology** (2026-11-02, on the Food
  Book finding that all three run 4–124× above the giver's surplus and stop only at a reserve floor, or at empty
  for healing): "yeah we can do option 2 i guess. we should try to match more realistic numbers from biology."
  Transfers at about the giver's surplus (real lactation: intake 2–4× non-breeding), healing at about +10–50 %
  of upkeep over game days, healing stopping at a reserve floor. He finds the Food Book's numbers impossible
  to read ("theres so mnay numbers in the book") and asked whether the web model could be solved as an
  optimisation problem; shown the plan (rates only, inside their ranges; biology yardsticks as limits;
  coexistence as the goal; a derivative-free search; a short table of changes plus the yardsticks no numbers
  can meet, which point at rules), he said "go ahead".
  The solver's full set, forked in the sim, boomed capgnawers (+35–77 % in 3 h) and starved bellwings
  (−30–50 % fullness); asked whether to take only the meat digestion (80–90 % kept) and Veilhound pieces
  and test those, Wrysk (2026-11-02): "sure".
  That test froze 3 of 8 packs hungry and asleep: the solver had raised the Veilhound's reserve to 2.25 bodies,
  and the rules' fixed lines (out of starving above 0.9 body, pups fed above about 1.1-1.35) were never reached.
  Asked whether to hold the solver to a store of one body or less instead of rewriting those lines as shares
  of the store, Wrysk (2026-11-03): "yah do 1" (the store stays at most one body).
- **Wandering snails may dry out** (2026-11-03, after the wander fork showed about 1 drying death per 50-100 snails
  per real hour on older worlds, none before): "yeah keep the snails i guess. i mean idk what else wed do".
- **Healing is paid from the reserve only** (2026-11-03): wounds heal from the body reserve above a quarter full;
  fat (fuel) never pays, since tissue repair needs protein. Asked to keep that or let fat count, Wrysk: "go with
  your option 1" (keep it).
- **The solver's meat and Veilhound numbers are the defaults** (2026-11-03, after the 8-world comparison showed no
  frozen packs, fuller Veilhounds and less litter, the rest in the noise): "set the new numbers as defaults".

- **GPU water on by default** (2026-11-02, after it agreed with the CPU on World 5 and cut the tick 30–40 %):
  "turn on the gpu water by default now and if something goes wrong we can adjust then".
- **GPU water's 64-bit maths by hand on 32-bit halves** (2026-11-03, after two driver u64 miscompiles in two days,
  the 5090's min/div and the 3070's floored subtraction, the latter flooding wardian): "yeah do 1" — no native u64
  in the water's kernels, so no card or driver's emulation can be trusted wrong.
- **GPU water need not repeat itself** (2026-11-30, told that the GPU water gives about 4,000 of 98,304 cells
  different after one tick between two identical runs on one world): "gpu water doesnt need to be deterministic
  as long as its \"correct\", ie, no clearly incorrect behavior at the larger scale." So the GPU water is
  held to being right at scale (water conserved, levels and flows that look and behave right), not to
  bit-identical runs; tests of it compare against the physics and the CPU water within a tolerance, never one
  GPU run against another bit for bit. (My reading: this is about the GPU water; nothing was said about the CPU
  water or the rest of the sim.)

- **Plant pace stays** (2026-10-09): about 10 h real at 1× (one game year) to establish. "you dont
  really see changes in a 5 minute window watching it, but you do see changes as you glance at it
  throughout the day". Slowing plants was rejected ("i dont want to watch it like its a house
  plant").
- **Animals eat a real share** (2026-10-09): leaf-only fixes rejected ("the animals basically dont
  affect the plants in the world rather than being a real interconnected system"). Route:
  per-lineage `mass_scale` and a real 3–7× upkeep gut; leaf eaters take 10–30 % of leaf growth;
  every lineage persists. Leaf life is the next lever, Wrysk's call.
- **Population targets** (2026-10-09), on the wide world (`config/desktop/terrarium-wide.toml`):
  "the right balace is really one veilhound pack and one loftstrider family per wide d96 world"
  (each ~2–6); the rest scale with floor area. *Later*: "if theres over population of veilhounds,
  packs should fight over territory."
- **Veilhound young and room for packs** (2026-10-26, after the 24 h ecology run): grown pups stay
  with the pack until a place opens and leave only if it is still full once they are fully grown
  ("yeah start with A"); a pup with no place living on as a loner and starting a new pack where there
  is room is wanted too ("i do want B too though"). "the pack size was tuned for the terrarium or wide
  worlds, not the 512sq now. 512 and up should more than likely be enough space for multiple packs."
- **Lifespans and meals**: "2 days irl is probably about the right lifespan to cap at" (2026-10-15);
  alien stage lengths tuned "around what gives good average larval and adult numbers"; Veilhounds
  "only need to eat one big meal every 1-2 days" (2026-10-02); a game day is 2 h real at 1×.
- **Numbers track the world, no hard caps** (2026-10-26): "512 might only want to start with 2 packs. it
  can grow given B to reach a natural carrying capacity. if theres not enough resources for the hounds,
  then the weaker packs will start to die off. i wouldnt make it a strict limit in pack or population
  number. if we can get numbers to naturally track their environment, thats ideal." His example cascade:
  colonists pen all the grazers behind fences, the hounds die out or shrink, "and ideally that would
  cascade into something like bellwing population explosion which destroys the colony's crops".
- **Failure scenarios as design targets** (2026-10-26): "come up with these kind of predicted failure
  scenarios and then see if there's a way to match our game ecology so that those scenarios can come
  about. i suspect this means adding more ecological niches. as things start to settle." Plan to make 1–2
  that "work and play out in a 24h-real world which we can time lapse and show eco stats for", as pitch
  deck slides: "the scope of this game might require some investment money ... lots of eco-training
  means ++AWS credits" (figures later). 2026-10-27: a failure scenario must reach the colonists: "the
  failure mode has to affect the colonists though. like its a lose-game scenario." Look past the
  current roster for it: "i wanna think out of the box on this like in case there are other animals or
  niches we should add cuz im not sure our food web is really complete or robust right now."
  Chains he likes (2026-10-27): "starving veilhounds should definitely be more bold and attack colonists
  for food": overhunting, or fencing off all the frondgrazers as livestock with none left for the hounds,
  makes them very aggressive toward colonists, driven by hunger and by the disposition-toward-colonists
  meter. Disease "is always a good route" (snail version not set: "unclear why colonists would kill off
  the snails"); colonists might kill lanternjaws out of fear, "or maybe lanterjaw tails have really
  valueable "glow orb" material that lets colonists build artificial lights. i like that version."
  Lanternjaws "should be" scavengers, and could be the night insect hunter ("or one possibility").
- **Balance from the food pyramid down, not animal by animal** (Wrysk, 2026-12-03, while the ecology was being
  re-set for the 12-minute day; direction, how to work). After a round that fixed the large plant-eaters and then
  found the Veilhounds short: "youre basically playing whackamole. i feel like honestly this shouldnt be so hard.
  like irl all animals are going to have metabolisms in a similar range and need to consume similar amounts of
  plants or meat. like idk... irl maybe 20 deer isnt enough to feed a pack of 4 wolves? ... it still feels to me
  like we have some problems at a higher level and these iterations are far too myopic in scope to address the
  root issues." On whether this world out-produces Earth: "i mean it probably is more productive. idk. its a
  game; it has to be reasonably paced to play well, and the ecology should be fun to watch. but yes lets work on
  this". So: work out what a world of a given size can carry at each level (plants, plant-eaters, hunters) and
  set the roster from that; pace and watchability come before Earth realism (a leaning, no numbers decided).
- **Arrival by capacity is how the roster is set** (Wrysk, 2026-12-03, accepted as the way to work: "arrival by
  capacity sounds fine"). A lineage arrives when the level below it can carry its smallest viable group, worked
  out from the food pyramid (`design/7_Research/food-pyramid-2026-12-03.md` on the ecology branch); a world too
  small to carry a lineage does not get it. How an arrival looks is not decided.
- **Ambient mode is to be rethought, later** (Wrysk, 2026-12-03, a note, nothing decided): "i think we're going
  to want to rethink ambient mode anyway cuz it doesnt really have any game loop at the moment. its fine for art
  but a colony is cool for art too. i mean i remember i had some vague ideas about managing the asteroid remotely
  and setting up a camp as the ships AI and drones, but none of that is fleshed out and feels like something to
  work on later when im in more of the game design mode vs engine design phase."
- **Bellwings are few, like hummingbirds, not a swarm of flies** (Wrysk, 2026-12-03, on a balance run that
  reached 936 and 1,930 bellwings in three hours): "we cant be having like 2000 bellwing. just doesnt make sense.
  they arent like flies, theyre like hummingbirds. and we certainly do not need to be simulating an extra 2000
  individuals making flight decisions at 20hz. the map in game is going to look cluttered and itll create terrible
  lag." Direction; no count decided. The cost of many flying bodies goes to the sim-speed thread (dynamic
  podding/swarm work), the population itself to the ecology balance.
- **Rework the bellwing as bird-like, and add a separate swarming pest species it eats** (Wrysk, 2026-12-03, a
  leaning with a design round commissioned; nothing settled): "maybe we should rethink belwings as more bird like?
  and we create a separate species to act as pests/insect consumers. like a space locust or something. bellwing
  could actually eat them. we'll have to think of the right trigger, maybe its picking too much fruit or clearing
  too many plants, but if the colony causes bellwing populations to sink - maybe they are extra vulnerable to
  pesticide? ooh that makes sense actually - then the locust population will swarm and wipe out colonists' crops."
  The bellwing becomes "a more reasonably numbered species" and "doesnt necessarily need dynamic pod/swarming,
  although i we should have this system in place regardless. the locusts will definitely use it because they do
  not need to be fine grained individuals though they arent exactly colonies either the way those treeguard ants
  are." On the new species: "they shouldnt be called locusts btw, thats just the closest earth model ... and they
  need to still feel alien. and i do want artwork for them unlike the ants, although they might not be visible as
  any voxels except at the closest range. otherwise theyd just be like stylized dots." No size or numbers are
  proposed by Wrysk "other than that i do think they should be prey for bellwing (whos new mass is probably going
  to change as well)". Process: competing high-level proposals (Fable and Astra), reviewed with Wrysk, then the
  dossiers are updated on the settled decisions.
- **Bellwing and pest proposals: first reactions** (Wrysk, 2026-12-03, on the two proposals at
  `/build/scratch/SPECIES/proposal-astra.md` (rimling) and `proposal-fable.md` (latchmote); leanings, the final
  decision is still to come: "for the final decision here ill get back to you. im leaning more towards astra's
  rimling though").
  - Pesticide: "spray probably makes the insects poisonous (they dont all die or dont immediately or are just
    weakened) and then bellwing die off when they accumulate too much of it."
  - Count: "i think we can do more than 16. i mean we probably want a few more bird species in the long run but
    for now its like, consider how many birds a map could reasonably expect to support. in any case, exact
    numbers have have to be tuned using our same top-down approach and balanced wrt/ everything else."
  - Bellwings territorial: "if there are only like 16 on a wide map, should be pretty territorial the way like
    bonded corvid pairs are. also means players get to see them defend against others of the species, and cool
    stuff like that."
- **Territory and social groups for many species** (Wrysk, 2026-12-03, a leaning): "territoriality is probably
  something we want to implement for a lot of the species, like veilhounds for sure. probably "tribes" of
  seedporters. frondgrazers even might want to be assigned to a "herd" (though assign should be loose, like
  never a field in a struct, like it should be based on social bonds and have different levels of fluidity per
  species. very tight for veilhound packs, fairly loose for frondgrazers, etc.)"
- **Loftstriders: not territorial, but all of them bond** (Wrysk, 2026-12-03, a comment on the bonded-groups
  work before reading the proposals): "loftstriders arent territorial in the sense that every one of them should
  bond. like they should be very eusocial." Corrected the same day: "i guess i meant prosocial or something if
  theres another word for it". So: a highly social (gregarious) animal in which every loftstrider bonds with
  the others it lives beside, with no defended ground; not castes or a single breeder.
- **Pest review, first answers** (Wrysk, 2026-12-03 evening, reviewing the rimling against the latchmote; the
  rimling is the concept being carried forward, its details still under review): "i still think we'll benefit from
  implementing the new simulation approach in the long run. idk if we really need to use the "tender leaves"
  notion or just any leaves will be fine. 0.1g seems.. small. like iirc veilhound are "7.5kg" so i guess the
  scale we use is much smaller and not actually kg, although it would be nice to show like real kg units in player
  facing dociers, etc." So: the count-per-host simulation (the latchmote proposal's approach) is wanted for the
  pest; any leaf may do as its food; its size is open; player-facing dossiers should show real weights.
  - Rimling size (same review): "yeah closer to 1g seems right. though possibly going larger like 2g depending on
    look and feel". Live weight; about 0.3 g dry in the sim's units (dry mass is roughly 30 % of live weight).
  - Bellwing size (same review): "blue jay are aparently around 80g too so i guess that size works. we might add
    larger birds like hawk/eagle later depending (i think wed need more prey species like small mammals or sneks)".
    About 80 g live, about 24 g dry.
  - A flavor line for the player dossier, offered tentatively ("omg idk if we should put this in ... if they
    indeed are called Rimlings"): *"A rumor circulates among the colonists about finding these stuck in some
    unpleasant places, though it could just be evoked from the somewhat tone deaf name the AI has assigned to the
    research file."*
  - The name (same review): "keep rimling for now".
  - The rimling keeps its three stages (same review: "keep the stages"): eggs in damp soil that hatch after rain,
    young attached under a leaf, flying adults.
  - **The bellwing stays the pollinator; the rimling hunter is a new bird species** (same review, changing the
    earlier "rework the bellwing as bird-like" leaning): "maybe bellwing isnt the right thing to rework here. the
    body type is really meant to be a pollinator. maybe bellwing are not birds and are more like large bees? or
    they stay as hummingbirds. we just need to do something about their population control. maybe we have a new
    species / art for the bluejays. also i think we need to keep the pollinator niche intact." So the about-80 g
    territorial pair that hunts rimlings is a new, unnamed species with its own art; what the bellwing is (large
    bee or hummingbird) and how its numbers are held are open.
  - Bellwing numbers (same review, choosing among a hummingbird life, a bee colony and today's insect life with
    a predator): "lets do A. makes the most sense to me." A = a hummingbird life: a female holds a patch of
    flowering plants, builds one small nest and raises one or two young at a time; no crown larvae; numbers
    follow the count of flower patches. Rimling young on leaves replace the larvae as food for seedporters and
    tree-guards.
  - The swarm trigger (same review; accepted: "yeah this sounds good"): feeders that have eaten a plant down lift
    off together; in mixed wild growth a lifted group scatters and is hunted, on a dense bed of one crop it lands
    together on the next row and repeats. A swarm needs both enough surviving rimlings (fewer birds, or a
    rain-timed hatch) and dense planting. Nothing watches the colony. "i like something about naively farming
    makes the plants more attractive to pests."
  - Crops, an idea and not a decision ("we also havent decided anything about what the crops are"): "maybe they
    are invasive non-native plants (or you have that option) and the pests love them / get extra nutrient density
    so they swarm -- which kindof makes an interesting tradeoff. gmo plants that are super efficient to grow for
    food but clearly hurt the environment unless you are like very careful with how they are planted
    (greenhouses, hydroponics, etc)."
  - The new bird's diet (same review; choosing rimlings plus fruit as a fallback, young fed rimlings only): "B is
    fine. if they have other animal sources, it would be like worms or other bugs. unhosted lanterjaw larvae are
    the only things that really fit this niche. littershredders work too if the population supports it (fully
    grown littershredders are probably too big though)".
  - Who else eats rimlings (same review; all four accepted): seedporters take young attached under leaves;
    the tree-guard colony takes young on its own tree; lanternjaws take fliers at night at the lure (and keep
    catching bellwings at flowers); littershredders eat the dead. Bellwings do not eat them.
  - After the design note (`design/rimling-bird-bellwing-2026-12-03.md`), same night: the rimlings' share of leaf:
    "2% is fine" (about 26 new birds on a wide world by the note's budget). Bellwings and lanternjaws: "maybe
    bellwings need to be able to eat more nectar and therfore have more young so they still feed lanternjaw"
    (a suggestion; other proposals invited). Pesticide: "pesticide should harm bellwing too. they might even be
    more sensitive since they consume the nectar directly and have small bodies with fast metabolism."
  - Lanternjaws (same night; on splitting rimling control between the new bird by day and the lanternjaw at
    night, so that hunting lanternjaws for glow orbs still leads to a crop-eating outbreak): "eh idk. its fine i
    guess but i do still want them to eat bellwing with the lure. i guess the lure also attracts capgnawers. i do
    think theres possibly more that needs work wrt/ lanterjaw's niche in the web". A lukewarm acceptance, not a
    decision; the lanternjaw's place in the web is an open design item. Wrysk's concern, in their words: "one
    crash we had planned before was going to be like that if lanternjaw are hunted for their glow orbs, then
    bellwing population explodes and something bad happens. with this change, lanternjaw are just a another
    generalist predator and idk what real consequence hunting them would have."
- **The new bird's look, first reactions** (Wrysk, 2026-12-04, on the first concept sheets at
  `/build/scratch/BIRD/gpt/gpt-bird-sheet.png` (A Forkjaw, B Frillray, C Slat-throat, D Hooktail) and
  `/build/scratch/BIRD/gemini/gemini-bird-sheet.png`; nothing chosen): "ehh idk how i feel about these concepts. i
  do think it should be blue and have a warm accent though. the way birds are pretty and decorated. i do think gpt
  b,c,d are all cute though. gemini a is okay but the others arent so good. have astra and fable do a round of text
  based description proposals".
- **Bonded groups review, decision 1: marks and calls carry identity** (Wrysk, 2026-12-04, reviewing the two
  proposals at `/build/scratch/BONDS/proposal-astra.md` and `proposal-fable.md`). Asked "why do scent marks have
  to be anonymous? same for calls." Accepted ("yes lets go with this version"): Veilhounds leave scent marks, the
  new bird and the bellwing call, and both carry the individual that made them, recognised only by animals that
  hold a bond to that individual (packmate, known neighbour or stranger). No guessing "ours" by distance from
  home.
  - Decision 2, young that leave (same review): "loners stay. i mean they should be able to form their own pack if
    theres a bunch of them and enough space, no?" Grown young that leave stay in the world as loners and can form
    a new pack where there is room; none is removed from the world.
  - Decision 2, follow-up on mates (same review): "what exactly does two unrelated loners mean? because the
    population is so limited i think theyre gonna have to mate incestually no matter what lol. maybe they prefer
    more distantly related individuals.." Relatedness is a preference, not a ban: an animal prefers a more
    distantly related mate and still pairs with a relative when there is no one else.
  - Decision 3, fights and pups (same review): accepted ("your suggestion sounds fine") that territory fights can
    wound and occasionally kill adults through the normal wound system, with no special rule making them deadly
    or safe. On pups: "i think even in the wild, some carnivore species will take care of abandoned unrelated
    young, so we can do this as well (which kinda fits with the "open slot" reading anyway)". Pups are not
    attacked; abandoned or orphaned young, related or not, can be taken in and raised.
  - Decision 4, build order (same review): "build order makes sense, lets start". Stage 1 is Veilhounds (bonds
    replace the stored pack; identified scent marks, boundary meetings, loners and new packs); then the new
    bird's pairs and calls once the bird exists; then loose groups (frondgrazer herds, seedporter tribes,
    loftstriders).
  - Stage 1 plan question 1, sexes (same review; plan at `/build/scratch/BONDS/plan-stage1.md`): "any two adults
    is fine btw". Veilhounds have no sexes in stage 1: any two adults may pair, and the better-fed one carries.
    Sexes stay a separate, later question.
  - Stage 1 plan question 2, parent and young (same review): parent and its own young never pair. "never is fine
    as long as arrival by capacity is turned on and also only activates when the current population cant breed.
    and tbh idk if we even want to turn it on because its like oops you extincted the veilhound, good job.. as
    part of a regular game scenario." So: a population that cannot breed may die out, and that extinction is a
    leaning toward being a real outcome of a regular game. If animals ever re-arrive after the first arrival, it
    is only when the population present cannot breed (re-arrival is off by default today,
    `fauna.founding.arrival.rearrive`).
  - Stage 1 plan question 3, widowed breeder (same review): "yes". A Veilhound conceives only with a living mate
    it has been with recently; a widowed breeder has no new litter until it pairs again, and the litter already
    born is still raised.
  - Stage 1 plan question 4, litters and dens (same review): "yes one litter per den". A den holds one litter at
    a time; a second pair settles its own den on unmarked ground, which is how a new pack forms.
  - Stage 1 plan question 5, pack size (same review): "yes no limit". No stored maximum for a Veilhound pack;
    size follows from one litter per den, mate choice and food (this replaces the fixed maximum behind the
    2026-10-26 "until a place opens").
  - Stage 1 plan question 6, the dead (same review): "hounds dont eat hounds". A Veilhound's body is remains for
    every other eater, and Veilhounds leave it, so killing a neighbour never feeds a pack.
- **The new bird's look, round 2 reactions** (Wrysk, 2026-12-04, on the ten written looks rendered at
  `/build/scratch/BIRD/r2-gpt/` and `/build/scratch/BIRD/r2-gemini/`; nothing chosen): "OMG why are gpt images all
  so derpy looking. its hilarious. the gemini ones kinda are too. tbh i have no idea now." Back-pocket is out:
  "yah backpocket is a no. looks like a weird vagina slot." Flag-hands: "flag hands is weird. like its was okay
  maybe overall but would prefer the accent at the wingtips or something. flag hands dont make biological sense
  unless its like using them as semaphores.."
  - Later the same day, on the shortlist sheet `/build/scratch/BIRD/bird-shortlist-2026-12-04.png`: "no medalion
    tail or pod cloak. peephole could maybe be changed so that it is a flat accented tail pad instead of one with a
    hole." Out so far: Back-pocket, Folded neck, Medallion-tail, Pod-cloak. Peephole continues as a variant with a
    solid tail pad that carries the accent.
  - On the tail-pad variant (`/build/scratch/BIRD/r3/gpt-r3-tail-pad-sheet.png`): "id make the head more bird like
    but im not opposed to four legs since we have a lot of hexapod animals already". Four legs plus wings is
    acceptable for the bird; the head should read as a bird's.
  - On the bird-head rendering (`/build/scratch/BIRD/r3/gpt-r3-tail-pad-birdhead-sheet.png`): "yeah that raelyl did
    a bad job. it took bird and made the rest of the body more bird and changed the wings. maybe lets just skip to
    seeing what a voxel model at the highest detail looks like for this one. id also like to see models for the
    (wingtipped accented) flag-hands, the spoon tips, frill-ray, and slat-throat".
  - On the five voxel models (`/build/scratch/BIRD/models/bird-models-all-sheet.png`): "all look good except
    spoontip which is shit and flag hand thing would be fine but i meant remove the "hand" pads altogether."
    Spoon tips is out. Still in as models: tail-pad, Flag-hands without the paddle arms (accent at the wingtips),
    Frillray, Slat-throat.
- **The bellwing is drawn too big; bring it down** (Wrysk, 2026-12-04, seeing today's bellwing model beside the
  bird candidates at one scale, `/build/scratch/BIRD/models/compare/bird-models-compare.png`): "bring bellwing
  down. its drawn size would make it extremeley not-dense. which like it is made of mostly membranes, but yeah i
  dont thin its right at 33cm wide." Also asked for a high-detail bellwing model this pass, "but adjust its size
  first". The size to draw it at is not yet given a number by Wrysk (my working target for the candidate model:
  bell about 10 cm, vanes spanning 22 to 25 cm). On the bird: "the tail-pad seems smaller than the others btw? is
  the 3 voxel wingspang something that is fixed or can we make these guys a little bigger?" (a leaning toward a
  somewhat bigger bird; the 3 to 5 voxel span was never Wrysk's number).
- **Bird candidates kept; Slat-throat the favourite, its throat to be reworked in concept art** (Wrysk,
  2026-12-04, on the four jay-size models): "so i think we should save all of these as other potential bird
  candidates, maybe recolored or slightly modified. the slat jaw is kindof my favorite though not because its
  necessarily the best but because its so endearingly derpy. the offset pupils and tongue hanging out are so
  great. i do think its worth reworking the throat thing though so its not just like a perfect ball thats
  attached in front. like give it some shape and some texture, maybe ridges? probably better to do in concept
  art first than on the model". The four are kept in `art/gen/runs/bird-candidates-2026-12-04/` (untracked).
  A favourite, not a final pick. Keep: the offset pupils and the tongue hanging out.
  - On the throat (same day, from the word "pleated" in the list of concept variants, before seeing pictures):
    "pleated made me think of like that dragonscale texture you can make with crochet, or maybe im thinking of
    dragon eggs. where its that like wedged scales look, although these would be soft more like feathers". An
    idea to see drawn: overlapping wedge-shaped scales, soft like feathers.
- **Bellwing model: lighter colours, iridescent wings** (Wrysk, 2026-12-04, on the high-detail bellwing model
  at the smaller size): "i forgot how dark the original bellwing concept are was. can we lighten the colors on
  the model? and the wings should read as irridescant". How much lighter is not given; options to be shown.
  - On the three feather-scale takes (`/build/scratch/BIRD/r4/gpt-r4-slat-throat-scaled-strip.png`): "(1) or
    (3) for the throats. but ugh we needa keep reminding gpt to not do fucking outter glow. these should be
    transparent pngs.." Take 1 is the looser, fluffier bib; take 3 the larger flatter scales with pale rims.
    Concept images: no outer glow, transparent background.
  - Throat direction chosen (same day, on the clean redraws): "yeah i like mine the best so lets go with that
    direction. i think keep the pronounced throat bulbous but the floof can go down its chest a bit like a bib."
    So: the soft feather-scale throat; the throat stays a pronounced bulb; the fluff continues down the chest
    as a bib.
- **Bellwing: redo the palette, do not lighten it** (Wrysk, 2026-12-04, on three lightness steps of the same
  hues): "no all these lightenings of the bellwing are no good. they just look desaturated and greyed out. we
  need to actually redo the bellwing's palette. also the proboscusy thing was always a bit too pale for me but
  i couldnt get the right color theory balanced on the older pass." New palettes to be shown as options; the
  siphon gets a stronger colour the palette is balanced around.
  - On the four bib concepts (`/build/scratch/BIRD/r4/gpt-r5-slat-throat-bib-sheet.png`): "i dont like how any
    of the most recent generations make two separate sections- the throat and the bib. i kinda wanted one
    oblong piece." Wrysk also meant to show a picture of the scale pattern they had in mind; only a screenshot
    of the model arrived, so the pattern reference is still to come.
  - Bellwing palettes (`/build/scratch/BIRD/models/bellwing/bellwing-palette-sheet.png`): "vivid plum or
    cobalt-cyan. we could even have both maybe or a mix? dimorphism? lineages?" Two palettes in play; how both
    might be used is an open question Wrysk raised, not a decision.
  - With the pattern reference (crocheted "dragon eggs", raised cupped wedge scales in overlapping rows; kept
    at `art/gen/runs/bird-candidates-2026-12-04/concept/wrysk-scale-pattern-reference.png`), on the one-piece
    concepts E to H (`/build/scratch/BIRD/r4/gpt-r6-slat-throat-oblong-sheet.png`): "i guess g is the closest
    shape because i like the tapered point end going into the body although this particular image it just looks
    copy-pasted on top.. in any case, we can move forward with the model changes without the art being perfect
    as long as we have a clear description. maybe one more round."
  - Bellwing colours (same message): "inherited is fine. i actually like cobalt cyan and cobalt magenta-lip as
    the two choices, dropping the other contender. and maybe the cyan->magenta depends on something like tis
    health or how well fed it is, the way flamingos turn pink. like they drink from mostly pink flowers so its
    plausible the color comes from those." Vivid-plum is out. The two forms are cobalt-cyan and cobalt with a
    magenta lip. Colour from diet is a "maybe", not decided.
  - Bellwing colour comes from diet only (Wrysk, 2026-12-04, asked "diet instead of inherited, or both?":
    "diet only"). One scale from cobalt with a cyan lip (no pigment) to cobalt with a magenta lip (full
    pigment); no inherited colour lines. How the pigment shows on the body is still to be picked from options.
  - Picks (Wrysk, 2026-12-04): throat concept "probably J" (`/build/scratch/BIRD/r4/gpt-r7-slat-throat-crochet-1.png`:
    pointed shingle-like raised scales, the piece tapering to a sharp point); bellwing pigment shows as
    "blush lip, the first row" (`/build/scratch/BIRD/models/bellwing/bellwing-blush-sheet.png`: lip, underside,
    the band above the lip and the vane edges shift cyan to magenta; the bell stays cobalt).
  - On my remark that the lip-only pigment is subtle from straight above: "i mean we'll litearlly almost never
    be viewing anything from straight above.." Looks are judged at the game's own camera angle (it opens at a
    45 degree pitch), not top-down.
  - On the scaled throat built on the model (`/build/scratch/BIRD/models/slat-throat/slat-throat-throat-closeup.png`):
    "yeah it looks good. its pretty uniform, like if i made a python script to make a pinecone and then
    intersected it with the body. but other than that its basically there. im also not sure we need to nitpick
    too much further on the model at this point before an artist does their own pass". The rough models stop
    here; an artist's pass comes later. The uniformity of the scales is the known flaw to hand to that pass.
- **Hungry Veilhounds patrol; reserves are not hunger** (Wrysk 2026-12-04, on hounds that stood or slept at the den until their reserves fell below 10 %, offered "patrol when hungry / raise the emergency point / leave it"): "yah reserves dont generally correspond to how hungry something is. definitely 1". A hungry hound leaves the den to look for prey; hunger is not read off the reserve level.
- **Packmates feed a carrying Veilhound** (Wrysk 2026-12-04, on pregnancies that ended because the carrier's reserve could not pay for them, offered "packmates feed a carrier at the den / wait for the patrol change / soften the failure rule / accept it"): "1, packmates should feed the carrier".
- **A packmate feeds only a carrier leaner than itself** (Wrysk 2026-12-04, offered "only when the carrier is leaner than the giver / only when its reserve runs short of its next payments / keep it as built" after a hound at 0.53 reserve was seen feeding a carrier at 0.75): "1".
- **A Veilhound pack is everyone tied together as packmates** (Wrysk 2026-12-05, on helper siblings who pair while still sharing the parents' den and hunts, offered "a pack is everyone tied together as packmates, however many pairs it holds / pair = pack stays / helpers don't pair while the parents' den has a brood"): "1".
- **A Veilhound moves to its mate's den** (Wrysk 2026-12-05, on a mated pair found holding two dens a few metres apart, offered "the mate follows / leave it / only at breeding"): "sure do 1. but like, can a pack have more than one den? does that ever happen in the wild?" (The question about several dens in one pack is open, not a decision.)
- **One active Veilhound den per litter** (Wrysk 2026-12-05, after asking whether a pack has more than one den in the wild and hearing the wolf case, offered "one active den per litter: a pack with two carrying pairs can have two dens, otherwise the pack converges on one / one den per pack always / leave it open"): "okay right the wolf one is what i remember too. do 1".
- **A helper pair ready to breed leaves to found its own den, and only breeds in real abundance** (Wrysk 2026-12-05, on the den rules making a helper pair wait until the parents' litter is grown, offered "a pair ready to breed leaves to found its own den / as built: helpers wait / two broods may share one den"): "1 works. but like they shouldnt have another litter unless theres really an abundance of food".
- **Veilhound decisions follow how wolves do it; kin are not forgotten** (Wrysk 2026-12-05, asked whether former packmates whose ties have faded should fight as strangers): "idk. for every decision, you should think about how wolves do this in the wild. how do they know not to have too many pups? this question is another example. wolves have excellent memory. they *will* kick out their young though which isnt that they dont remember but its tough parenting".
- **Kin meetings follow the wolves** (Wrysk 2026-12-05, after the cited wolf note showed related packs still fight and dispersers are taken back by their family; this replaces the "never a fight" part of the bullet below; offered "keep kin display-or-chase-never-fight as a game choice / follow the wolves: a returning relative can be taken back into its family, but once it belongs to another pack, meetings between the packs run the full ladder, fights included"): "2, follow the wolves i guess unless theres some reason not to".
- **Veilhound kin are remembered for life; parents turn intolerant in lean times; no sibling pairing** (Wrysk 2026-12-05, offered "kin are remembered for life and parents turn intolerant when food is short: ties to kin never fade to stranger, in lean times parents stop sharing kills with grown young and warn them off so the young leave, a remembered relative met later at a border gets a display or a chase, never a fight / kin remembered but young leave only by their own drive / keep fading ties", and asked whether to take sibling pairing at home out): "1, and take sibling pairing out".
- **Veilhounds eat at the kill and carry food home in the stomach** (Wrysk 2026-12-05, on kills being dragged toward the den and dropped exactly 10 m out where they pile up, offered "eat at the kill and carry food home in the stomach, no dragging of whole carcasses, pups and the carrier fed by regurgitation / drag all the way to the den / keep the 10 m ring"): "1, eat at the kill like wolves do".
- **Veilhound pups can come out of the den to eat at the kill** (Wrysk 2026-12-05, right after choosing eat-at-the-kill): "pups can come out of the den to eat at the kill. thatd be interesting to watch".
- **Veilhound meetings are decided the wolf way** (Wrysk 2026-12-05, told that in 121 Yellowstone encounters an extra pack member multiplied the odds of winning by 2.4, an extra old wolf by 2.5, an extra adult male by 1.65, and home ground had no effect; offered "follow the wolves: resolve comes from numbers and from old experienced hounds, own ground drops out, den and young nearby stay / keep own ground as a game choice / both"): "1, follow the wolves".
- **A carrying Veilhound stays at the den and is fed** (Wrysk 2026-12-05, on a carrier leaving to hunt once her reserve falls to half, where packmates cannot feed her; offered "she stays and is fed: near term and while nursing the carrier holds the den and relies on packmates, leaving only in a real emergency / as built: she leaves at half reserve / packmates feed her wherever she is"): "1, she stays and is fed like wolves do".
- **Veilhounds gorge then rest** (Wrysk 2026-12-05, on stomach-only hunger sending a hound with an 86-99 % reserve patrolling for 45 minutes; offered "a hound with a well-stocked reserve rests even on an empty stomach and goes looking when the reserve has dropped by some share (a knob) / keep stomach-only hunger / it only patrols once no carcass of its pack is left nearby"): "1, gorge then rest like wolves do". This refines "Hungry Veilhounds patrol; reserves are not hunger" above: the stomach says it wants food, the reserve says whether it is worth getting up for.
- **Veilhound founders arrive as young adults** (Wrysk 2026-12-05, on founders drawn at ages across the whole adult lifespan, 3 of 24 dying of old age within four hours of a staged world; offered "young adults just past the age of independence, like a dispersing pair / keep the spread of ages / young adults for a new pair, the spread for a world that starts already populated"): "1, young adults like a dispersing pair".
- **Veilhound pups run home when strangers show up at a kill** (Wrysk 2026-12-05, on older pups now walking out to kills and standing in the middle of a meeting; offered "pups stay untouchable, and run home when a stranger shows up at the kill / pups can be attacked by strangers, like wolves / leave it: untouchable, and they keep eating"): "1, pups run home when strangers show up". Pups stay never struck by another pack's hounds.
- **Veilhound founders ageing out together is accepted** (Wrysk 2026-12-05, on young-adult founders all dying of old age about 90 to 95 world days after arrival; offered "accept it: a pack that raises no young in 90 days should end / widen the age band / wait for a long run"): "sure. 90 days is a long time".
- **Veilhound pups follow a carer out to a kill, and can come to the howl too** (Wrysk 2026-12-05, on older pups finding a kill only by seeing a packmate feed or hearing the pack's howl; offered "leave it as built / pups follow a carer out to a known kill / look up what wolves do first"): "i mean i had imagined 2 tbh. but they should probably be able to hear the howl too". The howl stays; following a grown packmate out is added.
- **Veilhound pup travel numbers stay placeholders, tuned to the 512-square map** (Wrysk 2026-12-05, on the travel age (half the age of independence) and travel distance (30 m from the den); offered "keep both as placeholders and tune after watching a litter / set them now"): "1, keep them as placeholders for now. tune the numbers to the 512sq map though". The 512-square map is 64 m across, so distances are judged against that.
- **A resting Veilhound still takes prey that comes to it** (Wrysk 2026-12-05, on a hound with an empty stomach and a reserve above the search line, which does not patrol but still starts a hunt on prey it senses and joins a packmate's hunt; offered "leave it / it ignores live prey too until its reserve drops below the line / it joins a packmate's hunt but never starts one itself"): "1, leave it".
- **A carrying Veilhound holds the den for the last third of term, then while nursing** (Wrysk 2026-12-05, on when the hold starts; offered "the last third of term, then while nursing; she hunts with the pack early in pregnancy / the whole pregnancy / only from birth"): "1, last third then while nursing like wolves do". The share is a knob.
- **A fed Veilhound feeds pups, then the mother, then the wounded** (Wrysk 2026-12-05, on the order at the den, where the carrier came last only because nothing said otherwise; offered "pups, then the carrier or nursing mother, then wounded / keep pups, wounded, mother / whoever is leanest"): "1, pups then the mother then wounded".
- **Abundance for a second Veilhound litter is the pair's own sustained condition** (Wrysk 2026-12-05, on the reading as built: both mates at a high reserve and not hungry over the last days, knobs; a well-fed first pair counts too; offered "keep it as built / add a pack-size condition / add a prey reading"): "1, keep it as built".
- **How Veilhound packs are counted stays as built** (Wrysk 2026-12-05, on the readout's two details: one hound with ties into two packs does not fuse them, and a helper is counted in the pack holding its strongest tie; offered "keep both / any tie fuses / show the counts both ways first"): "1, keep both".
- **A Veilhound needs no stake to fight** (Wrysk 2026-12-05, on the rule that a hound displays or chases only with its ground, den or young nearby, so two packs meeting away from both dens would never fight; offered "no stake needed: packs that meet can escalate anywhere, decided by numbers and old hounds, the den and young making a side fight harder / a stake is still needed / no stake needed but away from dens it stops at the chase"): "1, no stake needed, follow the wolves".
- **The winning Veilhound chases anywhere, up to the limit; hounds should keep off other packs' ground unless the risk is worth it** (Wrysk 2026-12-05, on the chase after a side yields, which was limited to the winner's own ground; offered "the winner chases anywhere, up to the distance limit, and strikes a hound it catches / only near its own den or young / no chase"): "1, chase anywhere up to the limit like wolves do. but if theres always a chase and an attack, like wolves normally would not go in other wolves teritory unless the risk was worth it. and idk if we model anything as sophistcated as that." The second half is a stated concern, not yet a decided rule: how hounds weigh entering marked ground is open.
- **A patrolling Veilhound keeps off other packs' ground unless in real need** (Wrysk 2026-12-05, told that marks today only make a prey chase worth less on foreign ground and bar dens there, while the patrol ignores them; offered "the patrol turns back at fresh foreign marks and crosses only when its reserve is low (a knob) / leave the patrol as it is / never cross"): "1, keep off unless in real need like wolves do".
- **The Veilhound's spent-trail rule stays as built** (Wrysk 2026-12-05, on a hound that gives up a carrion scent taking no trail again until it has stopped smelling carrion once; offered "keep it as built / reset after a fixed time instead / show how often it triggers first"): "1, keep it as built".
- **When Veilhound mates hold two dens, the older den wins** (Wrysk 2026-12-05, on the tie-break after "a mate with a den stays against one with none" and "a den with a litter stays"; offered "keep the older den wins / the female's den wins / look up what wolves do first"): "1, keep the older den wins".
- **The Veilhound's chase starts when the loser breaks off, at a speed set by a knob** (Wrysk 2026-12-06, after the built rule turned out to give almost no chases: the winner waited out the whole display while the loser left, and followed at a walk; offered "the chase starts the moment the loser breaks off, at a speed set by a knob that starts at walking pace / starts at once and runs at a sprint, so most decisive fights end in a death / leave it as built"): "1 is fine". The knob starts harmless and can make the chase dangerous later.
- **A den-holding Veilhound mother may go to a meal within her young pups' reach, and they come with her** (Wrysk 2026-12-06, on a mother who ate only within the den radius (4 m) while her young pups could walk to a carcass 10 m out; Wrysk first asked "can pups not just follow the mother if she goes further?" (older pups already do, and she is no longer held then; the gap is pups below the travel age); offered "she may go to a meal she knows of within the 10 m her young pups can reach, and they come with her / young pups follow their mother anywhere / lower the travel age / leave it"): "ok makes sense. 1 is fine then".
- **A Veilhound's hunt in hand is never interrupted by a meeting** (Wrysk 2026-12-06, after own ground stopped counting in meetings, which had been the only place a hunt was protected; offered "keep it: a hunt in hand is never interrupted, anywhere / a meeting always breaks off a hunt / only a hungry hound keeps hunting"): "1, keep it".
- **Size counts on both sides of a Veilhound meeting** (Wrysk 2026-12-06, told that each opponent is weighed by its size relative to the hound while its own packmates all count the same; offered "count size on both sides / drop size from both sides / leave it as built"): "1, count size on both sides."
- **Show an animal's size in the game, some day** (Wrysk 2026-12-06, in the same answer; a note for later, not scheduled): "btw i dont think we show size anywhere in the game. we might want to make a note to show this at some point with model variants that correspond to like physical size / amount of reserves."
- **A Veilhound pup never runs from its own pack; adapt the bond model toward scent, not exceptions** (Wrysk 2026-12-06, told that a pup treats a grown packmate that has not yet fed or tended it as a stranger and runs from it; offered "a pup never runs from a member of its own pack / leave it: a pup trusts only hounds that have cared for it"): "1, a pup never runs from its own pack. yeah i think our bond system the way we made it is a poor approximation. scent markers are more important for animals liek wolves, although they have memory of interactions too of course. we might want to extend or adapt the bonding model rather than making exceptions or workarounds". A leaning on the bond model as a whole: recognition by scent first, memory of interactions on top; no design for it is decided yet.
- **Veilhounds of two packs at one carcass: the meeting goes on until one side yields** (Wrysk 2026-12-06, told that two hungry hounds of different packs fight once, end up back to back, lose track of each other and eat side by side by accident; offered "the meeting goes on until one side yields, the loser leaves and the winner eats; a hound keeps track of a rival it has just fought even when it cannot see it for a moment / after one exchange they settle and eat side by side, as a real rule / leave it as built"): "1".
- **The Veilhound bond model becomes a carried pack odour, with kin from the family tree and memory on top** (Wrysk 2026-12-06, choosing among the three designs in `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`: "a carried pack odour, with kin from the family tree and memory on top / the den as the pack's smell / count a packmate's packmate"): "1". The proposal's further decisions (how kin is known, what changes a hound's odour, howls, marks, the reach of no sibling pairing, the pack count) are still open.
- **Veilhound kin is known for life from the family tree** (Wrysk 2026-12-06, decision 2 of the scent-bonds proposal; told the tree also "knows" a sibling born after the hound left home, and offered "the family tree, as is / the family tree, but only kin born before the hound left home / memory slots that never fade"; Wrysk first said of real memory against the tree: "hmm i mean 2 sounds better but im not sure anyone would notice if we cheated and did 1", then): "1 is fine".
- **A Veilhound with its mouth on the meat holds it harder** (Wrysk 2026-12-06, a leaning). Measured on branch
  `bonds-rival`: two evenly matched hungry hounds at one carcass strike each other in the same instant, both yield,
  and then yield to each other again about every 4 seconds (64 times in 90 seconds) while almost nothing is eaten.
  Offered: (1) a hound with its mouth on the meat gets added resolve, a knob, the way the den and young nearby
  already add it, so whichever gets back to the carcass first holds it and the other yields at the display;
  (2) a hound that yielded keeps away from that rival for a set time; (3) leave it. Wrysk: "1, mouth on the meat
  adds resolve". Wolf framing given with the question: the wolf note says nothing on draws; from memory, unchecked,
  a wolf on a carcass defends it harder than one arriving.
- **A Veilhound's pack odour changes only by sleeping beside packmates** (Wrysk 2026-12-06, a leaning; decision 3
  of `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`). Offered: (1) only sleeping beside resting
  packmates blends a hound's odour toward theirs over a set number of days, a knob; a hound that leaves keeps its
  odour; (2) any calm time near others; (3) sleeping together plus a slow fade when alone, so a loner gone very long
  smells foreign. Wrysk: "1, only sleeping beside packmates". Wolf framing given with the question: the wolf note
  says nothing on how pack scent is picked up; the rest was from memory, unchecked.
- **A Veilhound's howl is read by the caller's pack odour** (Wrysk 2026-12-06, a leaning; decision 4 of
  `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`). Offered: (1) a howl counts as "ours" if the
  caller carries our odour, a simplification (a voice heard is treated as a smell known); (2) by voice memory, the
  existing memory slots; (3) either. Wrysk: "1, by the caller's pack odour.. sure". Wolf framing given with the
  question: the wolf note says howling advertises location and strength; that wolves tell individual howls apart
  was from memory, unchecked.
- **A Veilhound's scent mark carries its pack's odour** (Wrysk 2026-12-06, a leaning; decision 5 of
  `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`). Offered: (1) the mark carries the pack's odour:
  any packmate reads it as "ours" and can refresh it, and it outlives the hound that left it; (2) the mark carries
  the individual, whose odour is looked up at read time (unreadable once its maker dies); (3) both stored. Wrysk:
  "1, the mark carries the pack's odour". Wolf framing given with the question: the wolf note says the breeding
  pair marks and marks last two to three weeks; it does not say how own and foreign marks are told apart. Open,
  to be asked on its own: today every grown den-holding hound marks, in wolves only the breeders.
- **Veilhound siblings and parent-young never pair; lesser kin only after the waiting time** (Wrysk 2026-12-06, a
  leaning; decision 6 of `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`). Offered: (1) no pairing
  at relatedness 0.5 or more, ever; lesser kin (0.25: half-siblings, aunts, uncles, grandparents) pair only after
  the kin waiting time, as today; (2) no pairing with any close kin, ever; (3) siblings may pair only when a hound
  knows no unrelated grown hound. Wrysk: "1, siblings and parent-young never pair". Wolf framing given with the
  question, from the wolf note: wolves avoid incest (16 mated pairs in two populations were unrelated or distant
  kin), yet breed with close kin where no unrelated mate exists (Isle Royale).
- **The Veilhound pack read-out groups by shared odour** (Wrysk 2026-12-06, a leaning; decision 7 of
  `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`). Offered: (1) hounds whose odours match are one
  pack in the census and tools, breeding pairs still from the mate memory, so the read-out counts the groups the
  hounds act on; (2) keep it by memory ties as today. Wrysk: "1, by shared odour".
- **Only the breeding pair of a Veilhound pack scent-marks** (Wrysk 2026-12-06, a leaning, taken on the agent's
  recommendation). The question was to be asked on its own: today every grown hound that holds a den marks; in
  wolves the breeders mark and subordinates mostly do not (wolf note section 7). Recommended: only a hound with a
  mate marks, so a pack with no pair holds no marked ground until a pair forms; packmates still read the pack's
  marks as their own. Wrysk, before the options were laid out: "just do your recommendation. ive been choosing
  what youve recommended for like evrey decision so far lol".
- **Veilhound rule details taken by the agent on Wrysk's go** (2026-12-06; Wrysk: "just do your recommendation.
  ive been choosing what youve recommended for like evrey decision so far lol"; leanings, each reported to Wrysk
  at the time, none asked as a question). At a carcass: a hound displaying or fighting takes no mouthful until the
  meeting is settled; a hound that yielded keeps beyond meeting range of that rival for a set time (knob
  `pack.tactics.yield_keep_off_s`, 60 s; real starvation ends it early), built because the feeding bonus alone,
  measured, left the loser returning every few seconds (this was option 2 of the draw question, which Wrysk had
  not picked; told to Wrysk as such); a draw, where both yield, leaves no winner or loser, each remembers the other
  as an acquaintance; a hound chasing a rival off does not yield mid-chase. Pack odour: a mark carries its maker's
  full odour and is read by the same match rule as a hound; every hound always has an odour (one placed alone
  gets a key of its own); odour moves only in light rest beside a sleeping hound; littermates keep their memory
  of each other; "has a mate" for marking means its own mate is alive. Open look call for Wrysk: the inspector
  shows the odour on the Group line.
- **In a Veilhound meeting only the rival's own pack counts on the other side** (2026-12-06, the agent's call on
  Wrysk's go, reported to Wrysk; a leaning). Before, every strange hound in sight was added together, so two
  unrelated packs counted as one side. Also: a hound keeping off the rival it yielded to can still meet any other
  hound, and a winner whose chase is over ends its meeting once the loser is turned away or keeping off.
- **World 5 is not converted; its landform is founded fresh and an ecology run's result is kept** (Wrysk
  2026-12-06, a leaning). Asked whether a one-off script could convert World 5 to the bonded-groups branch.
  Offered: (1) the same 512 planned landform founded fresh on the branch; (2) the played terrain carried over with
  fresh life; (3) a full conversion of plants and animals (four save-format steps: kilogram units, arrival roster,
  bonds, odour). Wrysk: "thats fine i guess. do 1. we can do an ecology run, and then just keep the world after
  its done. so its not totally t=0".
- **The ecology series and bonded groups go back to main** (Wrysk 2026-12-06, a leaning on process): "i didnt
  realize that the day stuff wasnt merged yet either ... 200 is a LOT to be diverged. we needa work on getting this
  all back to main." And for the World 5 run: "go ahead and try to get this ran on eidolon headless btw since its
  totalyl quiet rn".
- **Veilhound meeting leftovers and the hunter arrival count** (2026-12-07, agent-made rule details
  on Wrysk's standing go of 12-06 "just do your recommendation"; Wrysk, 12-07, on the list of open
  work: "do the remaining veilhound tasks"; not canon):
  - A hound that won a meeting and runs the loser down bites it; it does not assess again and cannot
    yield to the hound it beat. A chase begun on a yield from before this meeting still assesses.
  - A hound keeps off up to `pack.tactics.keep_off_max` rivals (default 4), each on its own clock;
    real need ends all. Schema-102 saves load unchanged.
  - Walks to a howl or cue keep off other packs' marked ground (where it stands, or where the call
    came from), except near its own den or with its own dependent young at the call's place. The wolf
    reference document is silent on catches and on travelling across neighbours' ground: both rest on
    the agent's recommendation. Left as they were: pups' walks to a howl; a sleeper woken by a howl it
    then will not walk to. Dependent young never howl today, so "its young's call" is read as "its
    dependent young sensed at the call's place".
  - A hunter's arrival counts only prey at breeding size (a rule bug: every living body was counted,
    so 83 lanternjaw hatchlings brought the Veilhounds in on day 8 of the World 5 run). Open with
    Wrysk: how many Veilhounds arrive on the 512 map (a pair, one pack of four, or two packs as now).
- **Veilhounds arrive as one pair** (2026-12-07, Wrysk; asked "how many Veilhounds arrive on the
  512 map?" with the options a pair / one pack of four / two packs as today, and the wolf answer first:
  new ground is settled by a dispersing pair, not by whole packs (from memory, not checked against the
  reference document)): "a pair is fine". Later packs come from their grown young leaving. Why it came
  up: in the 25-day World 5 run two packs of four arrived at once and were 16 by day 17, eating out
  the herd (/build/scratch/ECO-READ/report.md).
- **A click on grass, moss or a building picks the ground under it** (2026-12-07, Wrysk; asked what
  such a click should answer, since today it answers "sky" for every detailed-pass pixel that belongs
  to no figure, with the options the ground under it / its position only / the cover plant itself):
  "1" (the ground under it). Naming the cover plant itself may follow later as separate work.
- **The lanternjaw keeps main's laying gap; only its young's growth changes** (2026-12-07). After a
  25-day World 5 run in which no lanternjaw reached breeding size until day 24, asked whether to bring
  the unmerged growth branch onto main: "yah merge lanternjaws". The branch's laying gap ("yah 2 days is
  fine", 12-02) was said when a world day was two hours and the life 12 days; since the ecology series
  the life is 80 world days and the gap 14, a ratio of 0.175 against the 0.167 chosen then. Offered
  (1) keep main's 14 days, (2) two of today's days with the 80-day life (about 35 clutches a life),
  (3) two days and a 12-day life (first breeding takes 8 to 16 days, longer than that life), with (1)
  recommended: "sure". So the gap and the life stay as main derives them, and the change is that a
  young lanternjaw's reduced carrion finding and digestion end when it is shed, not at breeding size.
  A leaning for the lanternjaw's numbers.
- **Veilhound breeding follows the dry season** (2026-12-02, a leaning, asked while reviewing neon's clock
  package `eco-c2-clocks`, which moved the breeding window onto a fixed 8-hour year unrelated to the Core's dry
  season): "probably after dry season. its roughly the same timeframe?" It is not the same timeframe in that
  package: a dry-season cycle is 9 world days (108 real minutes), the year is 40 (8 hours). Offered the two readings (after every dry season, or after a
  dry season but at most once a year): "yeah the second reading is better." So: one litter a pack a year at
  most, conceived after a dry season ends. Not built.
- **Showing a year pass** (2026-12-02, a question Wrysk raised, nothing decided): "we should think how we want
  to actually illustrate a year passing though. like are there overall seasonal changes? astrological things
  that can be tracked? does ecology noticable change over the year in cycles?"
- **Veilhounds hunt on hunger; young come to the kill** (2026-10-26): the "one big meal every 1-2 days" line
  "as only like, roughly what to expect of their metabolism ... they should just make big kills based on
  hunger (or predicted hunger)". On half-eaten carcasses: "do they actually get full? if so then maybe
  bigger packs will fix that without any changes. also, the young can come out and eat it too; they dont
  need to be confined to the den."
- **Veilhounds drag kills home** (2026-10-26): "veilhounds should maybe bring their kills back within 10m
  of the den too. unless its like a giant loftstrider they couldnt reasonably move."
- **The pack feeds a wounded hound; hunger gets it up** (2026-10-28, on the lie-up trap: a wounded hound
  heals only from its reserve, so a starving one never healed or hunted): "in the wild i guess itd either
  have to or rely on the pack to bring it food (which i think might be cooler)", then "yeah go ahead with C"
  = a lying-up hound lies up at the den and packmates feed it as they feed pups; if it is still starving
  (alone, or the pack lean), hunger gets it up to hunt despite the wound.
- **Only a meal that builds reserve resets a wounded hound's hunger clock** (2026-10-29, on VH-STILL's finding: a
  wounded hound at zero reserve, fed scraps that upkeep burns at once, never healed and never got hungry enough
  to hunt): "you can do A i guess", with doubts about the model behind it (next entry).
- **The metabolism and reserve model feels off** (2026-10-29): "something about the model doesnt sound right or
  like its the correct way of modeling real animals or healing from wounds. or like \"reserves\" system is not
  right ... all our animals sitting close to that while theres so much abundant plant resources that like 90%
  just fall as litter and get composted?? something is just off about the food chain and metabolisms in the sim
  layer". Cites young that can't grow up faster and nursing that eats the mother's whole energy supply. Wants
  the data and parameters "presented in like a spreadsheet or at least something close to that ... i havent
  really looked at all the numbers or analyzed any of the data myself. i think thats the missing link here."
- **Littershredders go for carrion** (2026-10-27, after the slow-rot test found them taking the biggest pile, not
  the best food): "yah do A" (eat by what a bite builds) and "are they able to smell? cuz yeah if so then carrion
  should draw them more than litter".
- **Juveniles keep a buffer and eat more for their size** (2026-10-26): growth only from the reserve above
  about half full, plus bigger young appetites: "yeah id do A and tbh B isnt really a bad thing to add
  either. i guess we can see how the numbers look."
- **Loftstrider calves nurse lightly** (2026-10-26, "lets do A for calves"): about 1 real hour at about
  half the seedporter's milk rate, the calf at its mother's side meanwhile. Earlier: "they
  could nurse but i wouldnt put it on the level or length that seedporters do". He wants to revisit why
  juveniles of most species run near starving ("any extra energy goes straight into growth instead of
  reserves").
- **Loftstrider delayed entry** (2026-10-07): "im not expecting a world to support loftstriders
  until groves of vaultrees are established".

## Colony

Roadmap `design/colony-sim-roadmap-2026-10-19.md`; Wrysk's calls in `design/colony-p1-plan-2026-10-21.md`.
The colony sim is the active line, superseding the 2026-09-17 "ambient first, game later" order; the
ambient piece stays a mode.

- **Colonists are real sim animals** plus jobs (2026-10-19, "lets go with (A)"): they eat, get
  hunted, sleep, die. "i would really like to see if we could get this number to scale up to 100 or
  so. but 1-2 dozen for the first spike works". ~1 m, 8 voxels, humanoid ("1m seems about right to
  me then"). Dig unit 0.125 m if the engine can take it ("25cm stair is kinda tall for a 1m
  person").
- **Progress by study**; harsh losses ("yup sounds about right"); ecological milestones belong to a
  bare-asteroid terraforming mode unlocked by beating the main game. First experience: a finite
  scenario through the first dry season, "enough for a demo"; Timberborn's progression as model,
  default difficulty like Timberborn on hard; Frostpunk's societal layer later. Long game: the Core
  wears out until it breaks, rebuilding it the big goal.
- **Animals' sentiment toward the colonists** (2026-10-26, a line to explore): "the animals' general
  senitment towards the colonists, which i think is definitely something we do want to explore and whcih
  can evolve over time based on your choices". It grew out of the party-mode idea (Ideas not decided),
  where friendly social animals join in.
- **Arrival and population** (2026-10-22/25): "i dont think colonists can come in on a fresh world
  with only founders"; summoning unlocks on a grown world passing a readiness check ("C was the
  plan"); landing party 3 ("id start with 3 tbh") with ~1.5 game days of food. Arrival age is a
  start setting; renewal trends "eventually fully towards new births". *Idea*: "settling all the
  colonists from the mothership might be a metagame you follow". Births and repeat summons need a
  design pass with Wrysk.
- **Food** (2026-10-22/24): "do option 1 for now, and farming will be a thing later" — meat staple,
  fruit side. "most meat that they eat should really be from hunting (or livestock later on)", not
  carrion. Colonists keep real bodies and upkeep.
- **Stations** (2026-10-23): jobs come from stations, "like a hunters rack ... someone will do it
  (preferably whoever has the most hunting / fighting skills) because its an open job role"; the
  rack proxies for equipment; upgrades add posts. Same pattern later for cooking, study, workbench.
- **Job odds** (2026-10-25): "they should have a sense of how likely they are to be able to do a job
  vs its safety ... a strong weapon tips those odds ... danger falls when multiple go ... not
  something hard coded". Temperament sets accepted risk.
- **Orders** (2026-10-22; `design/handoffs/colony-orders-2026-10-22.md`): the player is the
  colonists' AI with drones; a paintbrush that infers the job ("id prefer A"); beacons ("really
  good"); a plan layer ("definitely how building and digging should work") drawn as a glowing cyber
  model (`design/art-direction/cyber-model.md`); orders as offers with priority dots, weighed
  against fear, hunger and temperament; the model shows only what the colony knows ("yeah B"). Out:
  crew chiefs.
- **Building and beacons from the cyber view** (2026-10-26): "all building i think should be from the
  cyber menu. same with like placing beacons." Every building (store, shelter, rack, latrine, pile, walls,
  digs) and every beacon is placed in the AI's plan view, not from the normal world view.
- **Buildings and designations as models in the world** (2026-11-26, a leaning): "as far as building and
  designations, im worried about just a simple text glyph ui. i think we should invest some time in making
  3d/voxel models of the things we are buidling to put into the world as well." The things the colony builds
  should stand in the world as 3D/voxel models, not show only as text glyph marks. Which things get a model,
  how the models are made and each model's look are open (the looks are Wrysk's).
- **Building models: many candidates good, fidelity and materials** (2026-11-26, leanings, on round 1's voxel
  candidates in `art/gen/runs/build-models-2026-11-26/`): "gonna be a while to decide on the models. a lot of them
  are good. also we could do higher fidelity and LoD, the way we started for the frondgrazers." And: "I also think
  that we might use various models depending on material it was built with. like initial colony storage will be the
  tech storage containers, but when they build their own its from wood or stone, until maybe later in the tech tree
  when they can make the fancier ones again. similar with other objects, and there will definitely be like a tech
  progression wood/stone -> metals -> plastics / computers.. (something like that; dont take this verbatim yet)".
  So: no model is picked; one building may have several models by what it is made of and by tech (the ship's own
  containers first, then wood or stone, fancier ones later); the progression itself is a sketch, not a design.
- **Prelanding** (2026-10-26, exploration): the AI and drones scope the planet before landing; Wrysk
  worries it is a short loop. `design/handoffs/prelanding-gameplay-2026-10-26.md`.
- **Walls** (2026-10-22): "i think all options are valid building materials ... stone is the most
  durable but takes much longer. wood is maybe the most comfortable, but also costs a lot of the
  world's ecology ... neon door is fine i guess." Durability and comfort come from the world (decay,
  erosion), not scores.
- **Dirt** (2026-10-25, "go ahead"): "a dump is uncovered and a dirt pile they cover so that stuff
  wont grow and it doesnt get soggy ... if soil goes in a dump, plants could grow there."
- **Ore conserves mass** (2026-10-25): "i want to preserve mass too ... we can have ore deposits
  that are unnaturally rich compared to anything natural." Ores come with the tech tree.
- **Sanitation** (2026-10-26): "colonists have to poop obviously, so we need to set up bathrooms";
  "A with C later. can be more than once a day or vary randomly or with age. also probably changes
  later if they get sick"; "1/day is minimum tho". Latrines, else a spot away from camp; the pit
  feeds the soil; composting later. Animals unchanged.
- **Organic matter takes volume** (2026-10-26, "lets do B"): "theres a closed loop for nutrients and
  the masses are preserved, but like, that mass isnt represented visually or in the terrain ... can
  poop and carrion and compost start taking up real proportionate volume?" B: a face holding a
  voxel's worth grows a real voxel of a decaying material (dung, compost, rot) that shrinks as it
  decomposes; sub-voxel amounts show as thin layers. Carcasses become mounds; latrine pits fill.
  Numbers first: `runs/muck-numbers-2026-10-26/report.md`. Look of the new materials is Wrysk's.

## Renderer and app look

- **D-0005** (2026-10-07): Godot owns the app shell; the Rust (wgpu) renderer draws the world.
  Godot's lighting was "not even CLOSE to parity"; the pixel-scale raster is "a lot more load
  bearing to the look than i had realized. definitely keep it".
- **One app renderer** (2026-10-25): every world opens in the render core; default a locked
  orthographic camera snapping between cardinals, V for free. "the point isnt just that its fixed,
  its that its orthographic too". The LED cube and Tachyon panel keep the fixed renderer.
- **Free camera look** (2026-10-19): smooth antialiased edges ("smooth is a lot better look than the
  pixel version"); falling water a soft sheet ("i guess C is okay. i dont love it").
- **Nothing pops** (2026-09-24, 10-10): "glowy things should never change brightness
  discontinuously"; every effect and every plant colour, tone or glow change eases on the frame
  clock.
- **Effect switches and pixel art** (2026-09-24): each lit effect has its own `[light]` switch,
  default off until Wrysk picks it; pixel art "is only for illustration" — light, shadow, bloom and
  water may be smooth.
- **Haze only for repeats** (2026-10-23): "i really hate haze in video games hiding the stuff thats
  like otherwise totalyl fine and visible". Zero haze before a start distance by ground distance,
  then a fast ramp ("1.5 with 1.0 ramp. maybe even do 1.25 with 1.0 ramp"). No far top-down zoom.
- **Water follows the weather** (2026-10-25): screen-space water default; "the look depends on the
  weather" (wind, rain, storm). Ray-traced water a later option; less-mirror lakes via shaders, low
  priority.
- **Plain voxels first** (2026-09-24): "im not convinced on the voxel textures in general yet";
  textures opt-in. The CPU renderer stays basic: "keep it as this basic version forever. its useful
  for PNG diagnostics."
- **Performance** (2026-10-23/25; `design/render-architecture-2026-10-20.md`): "at least reach 60
  fps at 4k, though really id expect this to run closer to 120 on my card"; VRAM "4gb at most
  probably. 6-8 maybe for 4k"; DLSS/FSR only for weaker GPUs; cost scales with screen pixels; "this
  is a game. games approximate things all the time".
- **Render path rebuild** (2026-10-31; `design/7_Research/render-map-2026-10-31.md`,
  `astra-render-rethink-2026-10-31.md`): live 512² game unplayable (camera stalls, world stepping). "rebuild":
  Astra's staged plan (camera never waits on world packing; write-time change journals; plants as
  instances, animals as interpolated poses; then GPU budget). "just use opus for all this. astra can still
  be our independent code review, and we can use codex to write independent tests"; "lets go through all
  the changes for this round".
- **GPU-resident world, fed by change lists** (2026-10-31; `design/7_Research/render-feed-2026-11-01.md`,
  §6 and the measured counts in §9): after reading the render audit, "clearly the problem is the packing.
  or copy+packing combined ... i would look into or research ways to replace the packing section of the
  path completely"; then "i like the sound of this idea", and, on adopting it as the render plan with the
  first stage (the sim sends the cells whose on-screen value changed; a compute pass writes them into the
  GPU's world): "yeah lets do it". CPU-pack tuning stops once RB-PACK-3 merges; the old CPU compose stays
  as the test reference and for the LED cube.
  - **Straight to the end state, not pixel identical** (2026-10-31, on whether to tune the CPU compose
    inside stage 1): "idk id say not waste effort on inbetween steps. its not going to take that long and
    im not really that worried about the look. on the past youve stalled on 'correctness' when visually
    theres no perceptible difference. i dont want to be in the same loop. pixel identical is not a
    requirement". Plants and animals go to the GPU as part of the same push; a render change is judged by
    what is visible (captures, the bench), and exact pack oracles are diagnostics, not merge gates.

## Art and models

- **Records**: `art/gen/artbook/`, `art/gen/SIGNOFF.md`,
  `design/art-direction/species-colours-2026-09-24.md` (colour source of truth),
  `design/art-direction/species-dossiers-2026-09-21.md`. Image models only generate; Wrysk directs
  (2026-10-22).
- **Standing picks**: size ladder A (grazer 6 voxels); lanternjaw purple mantis-scorpid, larva
  "leechfork"; loftstrider radial sixes ("lets do mixed" fronds); seedporter four poses on one rig;
  bone rigs with turned cubes (2026-10-10, "theres already precedent ... via minecraft"); foliage
  states by total foliage with cross-fades; vaulttree shelf crown ("new 2S variant is great"); drape
  cords 2 px ("jitter, 24p looks best"); bellwing poses paused
  (`design/handoffs/bellwing-poses-2026-10-07.md`).
- **Fine models are demo assets** (2026-10-24): "i think its likely we're just going to need real 3d
  artists, but at least we can get demo assets." The pipeline takes rigged glTF; limbs articulate
  ("they cant be disjoint voxels moving anymore"). SKIN over live re-voxelising ("the skin one looks
  better tbh"). Detail is a setting in 1080-reference pixels; app default ON (2026-10-25, "turn it
  on now").
- **Fine models for more organisms** (2026-11-27, leaning): "we could also work on LoD models for some of
  the other organisms"; asked which first: "capgnawer and littershredder by the frondgrazer route" (the
  accepted artbook image → a local image-to-mesh model → fine voxels coloured from the art → rig → skinned in
  the fine pass). Which mesh of each is used is Wrysk's pick from candidates
  (`art/gen/runs/org-fine-2026-11-27/`). Seen 2026-11-27: littershredder "looks okay on seed A. not
  perfect, but good enough to include before making real assets." Capgnawer "did not work. in fact, the
  original image has its legs like messed up, and none of the models were able to extrapolate a decent
  rear view so we might need to like make new art for it first, maybe flux 3". Seen 2026-11-29, after
  new reference sets from local models (`art/gen/runs/capgnawer-art-2026-11-27/`): "littershredder walk B,
  cropping A. the capgnawer stuff didnt realyl work. lets just move on and wait for an artist on it" (the
  capgnawer keeps today's coarse model; no generated capgnawer art is accepted). Asked the same day whether
  the fine littershredder should stay three quarters the length of the coarse one: "idk i mean the small
  ones look fine but if the sizing should be consistent across LoD" (a leaning: one size at every level
  of detail). 2026-11-30, shown films of today's body (0.375 m, the sim's adult) beside one a third larger
  (0.5 m, the far model's length) and offered A the close-up body made larger, B the far model made
  smaller, C leave it: "i guess we should do B for litershreder but tbh the larger ones look a little
  nicer in the video cuz theyre easier to see. but we can always readjust later i guess. lets keep the
  display representative of the actual simulation." So a drawn body is the simulation's body's size at
  every level of detail; legibility of small animals is a known cost that may be revisited. (My reading:
  the principle covers the frondgrazer, which has the same gap, and later animals.)
- **Veilhound: a little design rework before the high-detail rigged model** (Wrysk, 2026-12-06, asked whether
  the accepted picture `art/gen/artbook/chorister.png` goes straight to a model): "what if we change the design
  more like circular mouth with a muzzle like in the picture. i want the veilhound to still like come off as
  kindof cute/cool if you have one up close. like the way humans are like "omg lion tiger; is fren??". so yeah
  i think theres a little design rework first. also, the actual veilhound model we currently use has shorter
  legs and they are more evenly sized. idk what makes the most sense; will ahve to see". A leaning: a round
  mouth on a muzzle like the picture's; appealing up close the way big cats are. Leg length and evenness are
  open, to be picked from pictures (the picture's long legs against the game model's shorter even ones).
  - On round 1 (`art/gen/runs/veilhound-art-2026-12-06/r1/veilhound-r1-mouth-sheet.png`, `…-legs-sheet.png`; M3 = a round
    mouth with a ring of small teeth, L2 = short sturdy legs, L3 = intermediate), same day: "was expecting M3,
    yeah. although we need to rework it still like maybe theres more rows of teeth that work as like a
    grinder/macerator for raw flesh. prefer the stubby legs, but maybe actually keep the front ones a bit longer
    like intermediate and the middle in between? im also wondering like biologically whats the point of the 6
    legs? and how to they make kills? cuz rn they dont really have anything that can do damage. i had two ideas
    like maybe the fore arms have weapons and can strike so are less like legs, or maybe even their body type
    is more centuar? but idk about that one its a little too far maybe". Picked: the toothed round mouth, to be
    reworked toward several rows of teeth that grind flesh. Leaning: stubby hind legs, front pair a bit longer,
    middle pair in between. Open: what the hound kills with (striking forearms an idea; a centaur body an idea
    Wrysk thinks may be too far).
  - On round 2 (`art/gen/runs/veilhound-art-2026-12-06/r2/veilhound-r2-weapon-sheet.png`, `…-mouth-sheet.png`; W3 =
    grasping forearms set down like knuckles, W4 = forebody raised upright on the middle and hind pairs, T2 =
    teeth spiralling down the throat), same day: "okay so what i think is that all its feet should be big paws
    with claws like W3(a)(side). BUT, it can stand upright like a meerkat when alert or to look in the distance
    and while fighting or showing aggression just like W4(a)(left). also i would keep the way w3 and w4 have
    like shading on the hind feet but the front feet are the same purple all the way down. in fact, i htink
    they should have like a flare of fur that matches the underbelly color on the outer sides of their front
    limbs. this grows in only on the older individuals and is a sign of health/dominance." And: "i guess
    spiral teeth actually makes the most sense. probably wont really see it ever but just in case it does or
    ever comes up, they should have like a fibonacci spiral. and theyre like small grinding teeth that grow
    larger and outwards into attack / slicing teeth on the rim that are constantly being replaced. possibly
    some fangs should stick out but idk." And: "graded legs is moot now that ive decided on a body plan from
    W3/4." Decided body plan: W3 a's side view on all six big clawed paws, rearing upright like a meerkat (W4
    a's left view) when alert, looking far, fighting or showing aggression. Front limbs violet to the paw;
    darker lower legs behind them as pictured. Older individuals grow a flare of belly-coloured fur on the
    outer sides of the front limbs, a sign of health and dominance. Mouth: a Fibonacci spiral of small grinding
    teeth growing outward into larger slicing teeth at the rim, constantly replaced. Open: fangs showing.
  - The elder's fur flare (same day, correcting the assistant's "elbow toward wrist"): "id put the flare from
    mid way shoulder to wrist, and it should be floofy and like slightly tapered so its longer towards the
    wrists."
  - On round 3 (`art/gen/runs/veilhound-art-2026-12-06/r3/veilhound-r3-turnaround-sheet.png`,
    `…-upright-elder-sheet.png`, and the second flare sheet
    `art/gen/runs/veilhound-art-2026-12-06/r3-elder/veilhound-r3-elder-flare-sheet.png`), same day, asked two veil lobes or
    three: "two lobes. i think.. idk maybe 3 is okay but leaning on two. i think when we make the model itll
    look better either way just because the generated images are sloppy. i actually prefer the arm fur from the
    first batch better. also i would consider it like a beard or possibly a mane -- it gets more pronounced
    throughout adulthood, but is maybe absent in adolescence and young adulthood. i think there should also be
    some like actual beard-like hair under the chin and upper chest too that also gets more pronounced as they
    get older. also i think they could have some subtle color variation; i kinda liked how the second flare
    sheet had inconsistent body color which would make individuals more recognizable. the intensity of the
    flare-hair could also be genetically variant. id also make it a "male" trait if we do end up having sexes
    ever but idk if we really need them for now. also i am fine with the slightly smaller back paws as shown in
    the first sheet; that actually kinda makes sense to me. the back paws arent really the fighting limbs."
    Leaning: a two-lobed veil. Picked: the arm fur as in round 3's own elder cells (not the second sheet's);
    the fur is a beard or mane that grows through adulthood, with beard-like hair under the chin and on the
    upper chest too; back paws a little smaller than the front. Ideas: subtle body-colour variation between
    individuals; mane intensity varying by inheritance; a male trait if sexes ever exist ("idk if we really
    need them for now").
  - Fangs (same day, on the pictures with fang tips showing past the closed lip): "oh and i dont like the
    fangs. drop them". No fangs showing.
  - On the first voxel model (`art/gen/runs/veilhound-model-2026-12-07/round-1/per-world-16/veilhound-model-sheet.png`,
    `…/veilhound-face-sheet.png`), same day: "the arms are also like way too jacked lol. and the upright
    stance just looks awkward. what did work out was the teeth." Slimmer front limbs; the upright stance to be
    reworked; the Fibonacci teeth as built are good.
  - Detail and height (same day, asked whether 125 mm / 16 = 7.8 mm voxels is the level to aim for, the fine
    pass holding a model to 256 voxels an axis): "yeah lets aim for ÷16 and widen the limit. if really needed,
    it doesnt have to be every direction thats widended either cuz i imagine a lot of models will be longer in
    one dimension. also i didnt mention but i prefer the height of the pictures, not the shorter one here
    which i agree is giving "lizard"". The Veilhound model aims at 7.8 mm voxels and the fine pass's size
    limit is widened (one axis is enough if all three are costly). The animal stands as tall as the pictures
    draw it (back about 0.70 m at this length), not the simulation's present 0.6 m.
  - On the third voxel model, fitted to the artwork by measurement
    (`art/gen/runs/veilhound-model-2026-12-07/round-3/veilhound-round-3-compare-sheet.png`), same day: "astra's is way better. do
    another fitting round on the head. also for the standing pose, i prefered the (a) (left seed) version of
    the two variants. this kinda looks like it mighta used the (b) variant? the neck/chest mane is too light
    now. also i think maybe lets put back the darker front paws. i like how this did the dark closer to the
    paws and not as far up the legs btw." The standing body follows the (a) picture of the two side variants
    (my reading: "Right side A" of round 3's turnaround sheet, `veilhound-r3-side-a.png`). The neck and chest
    mane is to be fuller. The front paws are dark again like the others ("maybe"), and on every limb the dark
    sits low, close to the paw, not far up the leg. This replaces "front feet are the same purple all the way
    down" above.
  - On the fourth model's head (`art/gen/runs/veilhound-model-2026-12-07/round-4/veilhound-round-4-compare-sheet.png`), same
    day: "prefer round 3 head.. round 4 seems maybe lopsided? i like more of the mouth muzzel in 3 and also
    the smaller veil. and i dont like the black outline around the eyes." The head is round 3's: its muzzle
    showing as much as there, its smaller veil, and no dark outline round the eyes. (Nothing was said against
    round 4's body or paws.)
  - On the model's fur, same day: "also a lot of the fur looks weird, particularly the chest / beard. not
    sure how to do it better. the concept art was decent though but this looks stringy and doest really read
    well, especialyl the shorter versions, and the way it spreads/grows doesnt make sense. maybe do a round
    in text to get solid descriptions before we make more models?" The fur is described in words and agreed
    before it is modelled again.
  - Asked whether the fur lies against the body as a thick coat or hangs free and long (2026-12-07): "thick
    coat against the body, but floofy at the edges". The draft description this answered: each patch (chin
    beard, chest ruff, front-limb fringe) is one solid belly-coloured mass growing out of the pale underside,
    thicker and longer with age and never sparse strands; Wrysk has not yet gone through the rest of that
    draft, so only the coat-with-floofy-edges answer is theirs.
  - On the fur round built from that description as solid masses
    (`art/gen/runs/veilhound-model-2026-12-07/round-6/veilhound-fur-sheet.png`), same day: "nah this didnt help at all.
    lets move on i guess and leave round 5 for now." The model stays round 5 (round 3's head on round 4's
    body, with round 4's fur) for now; the fur is unsolved and parked by Wrysk, not accepted.
  - On the rig and its clips (rest, walk, run, graze, asleep, lie-down, get-up, upright, rise, settle,
    display, howl), 2026-12-07: "commit the rig folders to git. the poses are fine from the clips to include
    in the game." and, when they were first added from under the ignored run-output folder: "wait wtf dont
    add stuff from under an ignored folder! i assumed the final rigs live in some actual folder for game
    files.." The final rigs are game files in `assets/fine-rigs/veilhound/` (young, old), tracked; nothing
    the game loads lives under an ignored folder. The clips' poses are accepted for the game as they are.
  - As webpage material (2026-12-07, said in passing while the transitions were being wired; a leaning,
    nothing made or chosen): "btw, some of this veilhound clip stuff might be good marketing content for
    the webpage". Candidates on disk: the transitions, walk and upright films under
    `art/gen/runs/veilhound-fine-2026-12-06/` and the rig's clip previews under
    `art/gen/runs/veilhound-rig-2026-12-06/`.
  - Howl and display at a pack meeting (2026-12-07, a leaning; asked whether a hound goes straight into its
    display, dropping the howl the simulation makes as the display opens, or howls first): "uh can they howl
    while displaying? but yah probably howl first i guess". Howl first, then the display. Howling while
    displaying was asked about, not asked for: the rig has no such pose today (howl is a standing clip,
    display a reared one).
- **Colonist models** (2026-10-25): bare bodies from multi-angle references, outfits as separate
  attached models; "as for voxelization, im not sure what the best strategy will be" — open.
- **Colonist look** (2026-10-22): "something a bit like minecraft or stardew valley ... veloren is a
  good balance for their models. i dont like helmets or suits. they should be like naturalists and
  scientists and regular people ... scifi space solarpunk". Then eased off Minecraft shapes:
  natural, gently stylised proportions. Preferred concepts "more adult and theres actual male/female
  distinction and beards".

## UI

- **D-0006** (2026-10-09): neon pixel diorama; spec `design/ui/design-language.md`, a living
  direction ("dont get pedantic about it. design decisions like this can change at any time").
- Picks: type in three roles (Gridlite title and chrome, Pixelify Sans 23 px text: "maybe revise
  later if it ends up being too distracting"); "notched lines, dithered bands, i really like lit
  dots with glow focus"; settings dot row as progress ("dot row is honestly cleaner"); pause menu as
  hub plus a tabbed page (Field guide, Populations, Settings); loading screen as a neon panel over
  the dimmed world ("looks great"; "it should make the menu go away too").
- **Whole-UI mockup round** (2026-10-26): "lets do some html mockups of the entire UI, including the map
  editor cuz i think there's some style improvements that could work there too. and its good to do
  everything together to keep a consistent design language."
- **Plan view layout** (2026-11-23, round 5's first pick): the cyber-native frames, not a side panel or a bottom
  bar. "yeah i really like the cyber-frames". Spec in `design/ui/design-language.md`, Layout notes.
- **A top bar is always shown with a world; the dev panel shows the tick; a dev switch shows full weather**
  (2026-12-07, after opening a new world and finding no panels: the colony HUD, which holds the clock,
  shows only with colonists): "we should at least show like the top right bar with sim speed controls
  and time of day and other info like seasons etc (to the extent that we have the information). also
  the dev panel is missign sim tick speed + ms. and we probably want a dev setting to show full
  season/weather info as opposed to the limited colony \"sensed\" information". A leaning; wording,
  icons and which facts sit in the bar are still theirs to pick.
  The game had no speed controls before; offered (1) 1x, 2x, 3x, (2) 1x, 2x, 4x, (3) pause and 1x
  only, with (1) recommended: "1". No sensed weather exists yet, so by the 12-01 line on seasons the
  player's bar shows day, time and speed, and season and weather sit behind the dev switch.
- **Colony HUD** (2026-11-23, a leaning, not a pick): of round 5's edge strips (A), bottom dock (B) and instrument
  corners (C), "i like both B and C and im leaning towards the cyber look but like its definitely a little too
  busy". The colonists as a table, not chips: "i dont love the colonist chips; i think a table format like in C
  is better, particularly because it can then be scrollable or even later sorted by various things." And a
  page for them: "probably going to need to have a Colonists page/manu somewhere anyway to manage them outside
  of just getting a quick status view." After a calmer cyber round (D cyber dock, E calm corners, F rail): "i think
  i prefer F" = the rail: every colonist's id, job and mark in a narrow rail at rest, sliding out to the full
  table when one is picked. Spec in `design/ui/design-language.md`, Layout notes. The backing behind the bracket
  frames (plan view and HUD), from 66 %, 82 % and 94 % dark side by side: "B" = 82 %. The Colonists page, from
  three layouts (table + detail, rows that open in place, roster cards): "i think A is best" = the full table on
  the left and the picked colonist's detail in a panel on the right. Its home, from tab only, its own screen from
  the HUD, or the tab plus a shortcut: "C works" = a fourth tab in the tabbed page, and the rail opens it straight
  onto the picked colonist. Tool buttons, from chip + key, glyph tile and list row: "i like C the most too i
  think. B is great but C keeps the shortcut keys more readable which i think is more important for a game like
  this, especially if we implement controller use" = list rows with a keycap; readable shortcut keys matter more
  than icon-first tools, and controller use is a possibility ("if"). The colour of blocked and refused, from a
  hot pink X, a new red X and a warm "!": "B" = a red X in a new colour (#FF4F6E) kept for those two states.
  The map editor, from today's look, the bottom bar restyled, and floating pieces with a folding panel: "sure do
  C. probably should use consistent UI motifs though" = floating pieces; the screens should share their motifs.
  2026-11-24, on the frame options for those pieces (magenta edge, corner brackets, mixes): "i feel like theyre
  all missing something, or a little off. not sure i love the brackets. maybe they need to be offset like fully
  outer borders? i really need a designer tbh" = the frame style is not settled, and the corner brackets are in
  doubt. On the frame drawn outside the box (corner brackets, a full line, a dim line with bright corners): "i
  think i prefer H" = corner brackets set outside the box, on the purple backing, for the map editor's pieces.
  2026-11-25, the same outside brackets on the HUD and the plan view, on the dark or the purple backing: "B looks
  better to me. i think the purple ui blends too much into the landscape" = outside brackets on the dark backing.
  The map editor's pieces on the purple or that dark backing: "yeah K i guess. now H looks a bit better cuz the
  haze but maybe lets keep it consistent" = the dark backing there too, for consistency.
  The Populations tab, from a species list with one detail, a card per species, and one chart of all species: "A
  is good, except that its probably important to also keep a view where you can see all the populations at once.
  i dont liek C because the scales differ. cards arent great either if we start having more species. but
  something more like B with a detail view when clicking the card could be good" = the list-and-chart detail, plus
  a view of every species at once that still works with many species; no shared-scale chart. 2026-11-26, from
  rows with the detail beside them, small cards that open the detail, and small cards with the detail beside
  them: "D" = a table of every species with the picked one's detail beside it. The main screen, from the hub as
  built, the hub with a worlds list, and a large title on the undimmed world: "yeah C looks good" = the title on
  the world.
- **No F keys** (2026-11-26): "can we not use the F keys? i dont have any keyboards that have them, and prefer
  better hotkeys." Nothing in the app is bound to F1–F12, dev functions included; hotkeys sit on the main block.
- **Camera** (2026-12-01, after playing World 5): "panning should feel 1:1 with the mouse movement at all zoom
  levels" (drag and movement keys; "at max camera zoom, panning is unusably slow"). "orbit / free camera should
  always be the world default. make the toggle in settings and not a keybind, and call it something like "Fixed
  Camera" and maybe a note its like "for ambient mode"." Settings checkbox words, same day ("your copy sounds
  fine"): "Lock the view", "Show the zoom scope", "Use fine models".
  2026-12-02, offered three follow-ups the camera work left unbuilt (1 the forward key as fast on
  screen as the sideways ones; 2 the camera's focus kept on the ground so the wheel zooms toward what
  is seen; 3 a closer opening view on a wrapping world, which today shows the world twice): "yah do 2
  and 3 and ill get back to you on 1". 2 and 3 are to be built; 1 is undecided.
  Later the same day, after playing the merged camera: "movement key panning does not need
  adjustment" (so 1 is not built), and: "its possible to move the camera into mountains or mesas;
  theres no ground collision. (or with water although im fine with that)"; "its somewhat
  inconsistent. like you can mess around with orbiting and get the camera lower to the ground but
  just plain zooming doesnt do that. its like hard to understand sometimes what your anchor is and
  where "you" are."; "left/right orbiting is inverted and confusing." So: the camera should not pass
  into solid ground (water is fine); zoom and orbit should agree about how near the ground the camera
  can get, and what the camera is anchored to should be easy to read (how is open); the orbit drag's
  left-right direction is flipped (done, be8e87b1b).
  2026-12-02, shown three mock-ups of an anchor marker (A a ring on the ground, B a ring with a drop
  line, C no marker and the pointer becoming an orbit or zoom glyph at the anchor while the gesture
  runs): "probably choice C for the anchor. idk if we need a marker but could try it i guess...".
  A leaning to try C; whether any marker stays is undecided until they have played it.
- **Weather and season readout, earned by the colony** (2026-12-01, a leaning, nothing built): "we should probably
  show what season it is in the UI although maybe we dont actually until the colonists have built a weather
  beacon.. we could have it start out by showing like obvious feelz data like "warm" "cold" "downpour" "drizzle"
  and make it more detailed (temp in C, rain rate, etc) when they build beacons. not sure what the cutoff for
  detail should be though. definitely cant show what season it is without them doing more research into it."
  Open: where the cutoff for detail sits; what research reveals the season.
- **Plan view picture** (2026-11-26): of the render core's three treatments (A minimal outline, B volumetric, C
  dark solid forms with contour lines): "i like C with but with a bit more of the shading from B" = C, with some
  of B's shading. Amount, same day: "i like 50%", a working value: "somewhere between 25 and 50 might be a better
  final value but id rather see it in game before tuning further". Record: `design/art-direction/cyber-model.md`.

## Ideas not decided

- **Running the world at 3x** (2026-12-02, a leaning and a request for suggestions, nothing decided): "at
  some point we are going to want to be able to run the world at 3x. im pretty sure the only way we can
  get there is if we start cutting some stuff from the simulation. if theres more optimization to be
  found, sure, but i think we've already got all of the low hanging fruit." Asked for suggestions that
  change "the amount that we need to compute each tick? or even find a way to do fewer ticks. or maybe
  like its possible to run 5hz ticks and fidelity is not hugely affected. or maybe we decouple more
  things from a global world tick like we did with plant and water updates. so movement is still fluid
  but some other systems have more relaxed timing." What may be cut is not chosen. Study (evidence, not
  a decision): `design/7_Research/sim-3x-structural-2026-12-02.md`, merged to main 2026-12-02.
- **3x, first calls on the study** (2026-12-02, going through
  `design/7_Research/sim-3x-structural-2026-12-02.md` one topic at a time; these are Wrysk's calls on that
  study, not ledger entries):
  - Four changes the study expects to show nothing: lake seepage once a second, animal upkeep (hunger,
    healing, births, deaths) once a second, smell fields every 2 s, and a single dig no longer rebuilding
    whole-world tables: "yes on the four items. you can dispatch them whenever."
  - A slower plant clock, agreed in principle and mild at 1x: "i would do plants on the less aggressive
    end, at least at 1x play speed, but yes i agree with this in principle. at 2 or 3x it can ramp up. of
    course this makes the game non-deterministic in a way that the player can affect which isnt really
    ideal but its probably a fair tradeoff. lets use the measurements to determin the actual clock rates
    for 1-3x speed." So the plant clock may differ by play speed, the numbers come from measurement, and
    the cost Wrysk names (the outcome then depends on the speed the player chose) is accepted as "probably
    a fair tradeoff".
  - Grass and moss as a carpet instead of stands: "💯. i thought we had already worked on this actually
    to some extent. grass and moss should probably work more like latticevine. also we need finer LoD
    models for them too. grass right now just looks weird becuase its a uniform green blanket over
    everything, which makes it not really read as grass because theres very little texture to it. i think
    a new grass and moss look goes hand in hand with the carpet conversion task lane." So the conversion
    has the go, and a new grass and moss look (more texture, finer close-up models, working "more like
    latticevine": a leaning, "probably") belongs to the same lane. No look is chosen; pictures first.
  - An open question Wrysk raised: "i suppose no one has measured yet what the shorter days does to
    affect frame time because of rebuilding the sun shadow map more often?" Not measured as of this date.
  - Animals' sight through plants and litter (2026-12-02, asked whether to keep it and refresh it every
    1-2 s or drop it): foliage blocking sight stays, as a leaning: "on one hand, i like the concept of
    foliage blocking, though ive yet to actually see or notice it in action. i think it will be important
    for hunting colonists though, which might be where players actually notice if its poorly implemented
    or not present at all." A 1-2 s refresh is accepted ("1-2s is perfectly acceptable rate to update"),
    and the update should come from the systems that change things: "cant we fold plant updates to the
    visibility map into the plant update? ... just seems redundant if theres like a second loop when we
    already know when the plant updates the first time"; "i still think updates should be driven from
    plant and litter systems, and not from an independent \"update the vis map\" system". Thinking aloud,
    not a design ("im kindof just thinking about the problem generally"): a minimum grain for sight, with
    no update for a change smaller than it, "could be 1 voxel, or it could be subvoxel percentage
    visibility and whether something is seen is probabilistic over the voxels in line of sight". On
    litter: "if its stacked even a voxel high we should really start showing it, otherwise theres no way
    to know its blocking."
  - Who designs the grass models (2026-12-02): "grass, have fable or astra make the 3d models. we have
    more astra at the moment so astra xhigh might be best, though fable did an excellent job with the
    latticevine. itll need my eyes anyway so lets see how astra fares."
  - No loaders for stale worlds (2026-12-02, on a package that would have converted an existing save's
    grass and moss on load; Wrysk marked it important): "idc about converting existing saves all that
    much. i dont want to maintain legacy / dead code for older versions. **this is important** and will
    remain a pillar thoughout dev until much later in the process when theres a real cutoff. we basically
    need a new world for all the timing changes that neon is working out right now with the clock changes.
    a one-off conversion is fine if its like a script and very cheap to make and disposable. i do not want
    or ever need in-game loaders for stale world versions." So the carpet lane founds new worlds; the
    load-time converter was stopped and is not merged.
  - Calm animals deciding less often (2026-12-02, not agreed; a worry and two ideas): "i worry that a calm
    animal basically has blunted reaction time. i suspect it would be more expensive than its worth, but
    we could \"alertify\" animals before they actually sense any threat or thing to react to using basic
    collision boxes / radii. its also possible that we split decision lanes into different sub-clocks. not
    sure if thatd be useful or not but its an option."
  - The world tick stays at 20 a second (2026-12-02, asked whether to stay at 20 Hz with 10 Hz kept only
    as a fallback if the relaxed clocks fall short): "stay 20hz".
  - Small critters as pods or a density field (2026-12-02, an idea, explicitly not decided): "maybe we can
    consider dynamically podding when populations get too large. at that point no one will notice. and
    those pods can be fluid. like a bellwing thats caught and eaten dissapears like an individual. no one
    is going to be counting that there are actually 700 bellwing on the map. dynamic podding can also do
    like LoD where zoomed out it doesnt draw nearly as many of a swarm. anyway these are just ideas and i
    dont think we need to decide now. its kindof a bigger lift than either proposed option imo, but seems
    the right way to do it. and also its actually like a hybrid of both really." So: individuals stay for
    now; if this is ever built, the leaning is pods that form only when a population is large, stay
    fluid, lose members one at a time like individuals, and thin the drawn swarm when zoomed out.
  - No coarser simulation off camera (2026-12-02, asked whether animals far from the camera and the colony
    may be stepped coarsely on large worlds): "yah no, coarser sim off camera is not what this sim is
    about". The 2026-10-18 call stands: the camera decides drawing only.
  - Litter at real density (2026-12-02, late; asked whether litter height should come from a realistic
    density or stay visibly tall): "lets do real density litter. its also something we can draw with LoD
    later once we have like actual artwork for litter. 125mm cubes is not going to read as litter.." So:
    litter height comes from a real bulk density (a knob), it blocks sight only in whole voxels, pushed
    by the litter system when a face crosses a voxel step; drawing piles waits for litter artwork.
  - Simulated carpets stay (2026-12-02, late; told the carpet ties the stands on tick time and asked
    whether to keep it as a simulation or only as a drawing model): "lets keep sim carpets. we might find
    other cases that work well, like maybe glowcaps arent stands either and become cover. reeds can
    probably also be cover. idk how algae works, but its also basically cover. vines are kindof like cover
    but i guess do their own thing?" So: the carpet is kept as the simulation container; other
    cover-like organisms (glowcaps, reeds, algae) are candidates, not decided.
  - One path for every dead body (2026-12-02, late; told ordinary deaths now land across the body's
    footprint while kills still pile on one face with a carcass record): "kills should also be a
    footprint. idk why theyd not be. any dead body should be using the same simulation path, not different
    paths depending on cause of death.."
  - A dead body stays a body (2026-12-03, on what to do about carcass records and drags once bodies
    spread over a footprint): "maybe the body could still be an animal and its just in a 'decomposing'
    state. that might work better since one that dies of old age still becomes carrion but now it can
    keep a record of how long its been dead for and the decomposition state. so its not like going to be
    butchered 9 times out of 10. then meat can just be taken from the body record rather than being
    somethign that lives on a cell to be consumed out of the environment. that definitely helps
    butchering and consuming carcasses". Go given the same night for: every death leaves a remains
    record holding the body's stock; eating, butchering and dragging act on the record; decomposition
    sheds to the ground under the footprint. Look, for now: "carcases can just be like desaturated
    versions of the existing models or something like that which get more greyed and washed out as they
    decay? maybe shrink too although itd be better to have actual models for decayed corpses".
- **Dead bodies are drawn as the animal's own model** (Wrysk, 2026-12-03, on being shown that a carcass
  was a flat slab swapped for a white cube once mostly gone, and offered "draw the dead animal as its own
  model lying on its side, apply this fade to it, and drop the white cube so the fade runs to the end"):
  "yah do your suggestion".
- **Grass look: the dense family, with colour variation, and no flat mat when grazed** (Wrysk,
  2026-12-03, on the springturf candidates in art/gen/runs/cover-look-2026-12-02/pick/; a leaning, no
  design picked yet): "dense i think ... one thing that i think is important that dense family does is the
  color variation. the blanket of single color voxels with no texture was not a great look. these look
  more like meadows. but i dont especially like at least in ag-4 how the grazed still has like a flat
  green cover over the ground. thats getting back into the textureless teritory, and it makes the actual
  3d stuff hard to read because theres very little contrast." Reference named: "a really good reference
  actually is zelda breath of the wild, or tears of the kingdom! like they do that cell shaded effect
  which has a lot of solids and painterly look, but at the same time theres room for animation and lots
  of texture."
  Then, on blade shape (AG-4 sickle blades with AG-5's clumping offered): "yeah that combo works best. but
  i am not super attached to the shape. and i think the color patches need more octaves or noise (thatll
  be a call for the agent doing the new zelda grass effect probably). i mean we also have reference art
  for springturf although thats not voxely at all so maybe it doesnt translate well.."
- **Velvetpad moss look: AM-1 hummock mat, denser, with blue speckles** (Wrysk, 2026-12-03, on
  art/gen/runs/cover-look-2026-12-02/pick/moss-velvetpad-*.png; AM-1 offered with the grass's shared
  colour-field treatment): "agreed. although i think am-1 should be able to go denser than what's shown.
  like its 'normal' already looks half grazed. id also add some blue speckles throughout the moss, the
  way that real moss has like (was gonna say flowers but theyre not, theyre sporophytes or something i
  think?)", with the red-capsule moss photo on Wikipedia's Moss page (File:RedMoss.jpg) as reference.
  On the speckles: "they dont really need to be literally on stalks, maybe just like one voxel above the
  base thats a blue speckle".
- **Stonecushion is an alien succulent, redone denser** (Wrysk, 2026-12-03, on
  art/gen/runs/cover-look-2026-12-02/pick/moss-stonecushion-*.png; offered: S-B's small organic tufts at
  several times the density, stronger lilac, patchy colour): "stonecushion is actually more of a succulent
  btw (or at least it was supposed to be, idk how it got instantiated). agree with your suggestion
  though. but i think we can get looser with the art compared to the concept art and go more 'alien
  succulent' vibes".
- **Round 3 of the cover looks, Wrysk's reactions** (2026-12-03, on art/gen/runs/cover-look-2026-12-03/:
  AM-3 velvetpad, SC-3 stonecushion, AG-7 grass with its wind and orbit films): "the new velvetpad
  density now looks too uniform. it lost that nice uneven blobyness from the first iteration that i said
  i liked. i just wanted that but denser. grazed it should look the same shape as it was. stonecusion
  seem kinda small maybe idk. theyre okay i guess. need like some more texture rather than just round
  blobs scattered around. grass animation has a lot of shimmering to it which doesnt seem right. also
  the LoD is not good rn -- zoomed in it looks kinda okay but as soon as you zoom out its just flat paint
  on the surface with no 3d texture at all".
- **Round 4 moss looks accepted: AM-4 velvetpad and SC-4 stonecushion at 2x** (2026-12-03, on
  art/gen/runs/cover-look-2026-12-03/am4-close.png and sc4-large-close.png, after Claude suggested thinning
  velvetpad's full growth from 82 % cover to about 70 %): "these are all good. im not sure velvetpad needs
  to be thinner. it still has that bloby feel to me, like moss when a forrest floor is entirely covered in
  a moss". So velvetpad keeps its full cover. (The 2x size is the one Wrysk was shown; the 1.5x was not
  judged.)
- **Upscaling is not on by default** (2026-12-03, on the grass orbit film, which was rendered through the
  default smooth sampling at 67 % render scale): "theres still shimmer but didnt we turn on upscaling? maybe
  thats the problem. i dont actualyl want that turned on by default." Default render scale is 100 %; the
  lower scales stay as settings.
- **Grass at 100 % scale: orbit fixed, wind still wrong** (2026-12-03, on the ag8-*-scale-* films in
  art/gen/runs/cover-look-2026-12-03/): "wind with four samples doesnt look like anything at all. with one
  sample, theres patches that just vibrate and look broken, worse at 67%. but for orbiting, 100% scale fixed
  the original issue. idk whats wrong with wind though".
- **Grass wind is real motion: the cubes slide over each other, smoothly** (2026-12-03): "a few pixels is
  basically still like no movement. and idk who thought subpixel wind made any sense whatsoever.. like i
  would make the voxels move around relative to each other, but idk if thats too expensive or basically like
  animating each blade individually.." Offered a smooth shift or one snapped to small-cube steps: "only do
  smooth." Also: "i dont wanna put a ton of resources in it".
- **No seed marks on ground cover** (2026-12-03, on art/gen/runs/cover-look-2026-12-02/grass2-seed-marks.png,
  to "hide them wherever ground cover grows, keep them on bare ground"): "sure. they need actual art but we
  can wait on that. but i really dont like the little markers everyhwere all over the map currently".
- **Bellwing pods are not needed for now** (2026-12-03, to "ship the waste removal, measure it, decide pods
  only if booms are still a problem after the rebalance"): "yah your suggestion sounds fine. we probably dont
  even need podding now given the bellwing and locust rework i just proposed to the other thread." The two
  pod proposals stay as reference in /build/scratch/SIM-3X/pods-astra/ and pods-neon/.
- **Shadows follow the sun; smooth stays the default** (2026-12-03): on the side-by-side shadow film
  Wrysk said "i litearlly cant tell the difference. both sides have weird flickering going on in places",
  so `light.shadow_swap_painted` is on by default with no cross-fade. The flicker was smooth mode itself
  (the film was at 100 %): "lets pin the flickering stuff for next time im focusing on graphical
  performance or if i ask about it again". On antialiasing: "when im playing, id prefer to just use msaa
  anyway and have it look nicer". Measured on the RTX 5090 at 4K (World 5, GPU ms a frame, whole face |
  close): four samples 13.1 | 10.2, smooth at 100 % 6.6 | 5.4, smooth at 67 % 4.1 | 3.3
  (`runs/sim-bench/2026-12-03-aa-timing/table.txt`). Asked which should be the default: "keep the default"
  (smooth at 100 %); four samples is Wrysk's own setting.
- **Plant clock at 3x is 120 ticks** (2026-12-03): desktop timing on World 5 gave 22.7 ms a tick at the
  normal 40-tick clock, 18.7 at 80 and 18.1 at 120 (3x needs 16.7; 2x needs 25 and already fits). On
  "keep 2x at 40 and set 3x to 120": "sure, although we might want headroom on other cpus". At 3x a
  plant is then refreshed every 2 real seconds, as at 1x. Wardian (Ryzen 5 5600, water on the CPU) ran
  the same world at 42.9 ms, so it holds 1x only.
- **The game should run on Macs, eventually** (2026-12-03): asked after the first build on the MacBook
  (M3: 28 to 33 ms a tick on World 5 with the water on the CPU), "yes i do want it to run on mac
  eventually". Known gaps from that run: the GPU crate needs naga's SPIR-V writer switched on to compile
  on macOS, and the water asks for a Vulkan device only, so it fell back to the CPU.
- **Grass wind follows the weather, and wants the light sheen** (2026-12-04, on the AG-9 wind films at
  strengths 1 and 2): "i think wind strength should vary based on weather. the ranges shown seem fine.
  only comment would be that they dont have the lightness sheen that we observed from zelda."
  On the AG-10 sheen films (subtle, medium, strong; one travelling band): "medium or strong. possible
  controlled by wind strength. definitely should not be uniformly colored. also the motion being uniform
  looks weird.. less like wind and more like im on acid getting visuals lol. if the motion is not quite
  uniform, and sheen folows from how much displacement is made, then it falls out naturally."
  On the AG-11 films (drifting gust layers; each blade lightens by how far it bends, in its own colour;
  wind strength 0.4 / 1 / 2 for calm / breezy / lively, sheen gain 0.65): "looks really good."
  On the sheen gain (0.5, 0.65, 0.8 shown at breezy): "in mid weather id opt for the highest gain
  probably".
- **The new grass and moss are on by default in the game** (2026-12-04, after the game wiring merged with
  `render.meadow.cover_looks` off and a recap of its pictures and cost): "turn on by default".
- **The meadow wind stops while the world is paused** (2026-12-04, to "grass holds its pose on pause and
  carries on from there when you unpause; no jump on paused edits", against wind on the world's clock or on
  real time): "yah option 1, wind stops when paused". Its pace while running stays real time at every
  game speed.
- **The first play with the new ground cover: a list of renderer faults, and three rulings**
  (Wrysk, 2026-12-05, playing at 2K on the 5080): "omg there is so much wrong with the rendering i dont
  even know where to begin". Rulings in their words: seed marks go ("theres allso a million fucking
  seeds on the wall like get rid of seeds"); the camera's cursor glyphs go ("get rid of the cursor
  glyphs. they look stupid"); the temporal anti-aliasing does not ship ("the temporal aa is *absolute
  shit*. we are not shipping that. everything flickers. it looks awful"; MSAA "does not appreciably
  affect my frame rate in game"). Faults named: a hard border where the moss changes level of detail,
  not following distance from the camera; grass and vines that do not draw at all from some angles, even
  up close; frame rate far below what was measured (5 to 29 camera pictures a second) with the GPU near
  30 % busy, so "nothing about rendering is the bottleneck"; vines that "dont look at all liek what i
  approved ... the fine model just repeats like the same square everywhere"; no easing of plant changes
  ("huge jumps in like a lantern coming on or a section of grass that changes color, or a section of
  vines just disappears while watching it from a still viewpoint"); an "OUT OF VRAM" notice with 11 of
  16 GB in use. Also noted: traced shadows look clearly better than the shadow map, and GPU use seemed
  to go down with them on.
- **Speed work may change behaviour** (2026-12-04, when a water-facts speed-up was being designed around
  keeping animals' 20-tick-stale water data exactly as it is): "omg i really dont care if animal behavior
  changes because it was already looking at stale water data... jfc i keep saying this isnt a scientific
  experiement we need precise data from."
- **Colonist party mode** (2026-10-26, "for much later"): "one of them can DJ and they have a party with a
  bunch of cool LED lights (we do the lighting to animate it too) and music and dancing, and like even the
  animals can get involved if theyre on friendly terms with the colonists. like loftstriders wander over and
  bump and sway with the music, seedporters and maybe even some veilhounds. (basically the higher sentient,
  social animals)".
- **Eco stats in the game** (2026-10-26): "eco stats might even be an item that colonists can build at
  some point, or literally just that they place sensors in the wild which collect stats for them (more
  realistic and cooler imo)".
- **Map editor** (2026-10-24, in planning; `design/map-editor-plan-2026-10-24.md`): "games of this
  genre typically do include map editors ... i dont wanna design every asteroid, cube world by hand.
  maybe edit some." Generated terrain stays primary. Calls so far: its own main-screen mode; terrain
  → water → populate, save/load; live and async founding checks; live water by brush ("i like B");
  layout option D (`design/ui/map-editor/`).
- **Spherical worlds** (2026-10-23): "itd be kinda cool if you zoomed out enough and the world
  started to warp back into a spherical surface, but thats maybe not a bug priority"; "maybe we just
  have spherical worlds when we do part B". Distance haze first.
- **Constant-screen-voxel LOD** (2026-10-23): "what if we actually did that for everything? ... the
  voxel detail would basically keep roughly the same sized voxels independent of the zoom". Trial
  MP4s in `art/gen/runs/fine-voxel-2026-10-23/`.
- **Anthropomorphic colonist species** (2026-10-23): "what if the colonists are not people, theyre
  like a sentient earth species that took over after humans wiped themselves out" → "i really like
  this direction tbh. dont know if we'll definitely go this route"; also "maybe they are litearlly
  aquatic only colonists". Rounds in `art/gen/runs/colonist-species-2026-10-23/`. Until Wrysk picks,
  don't assume human colonists.
- **Fossil fuels and CO2** (2026-10-25, "just a thought"): "underground fossil fuels you could
  access but it would increase the CO2 levels. but tbh im not sure that such a small atmosphere
  would be stable".
- **Veilhound pack territory fights** under overpopulation (2026-10-09), later.
- **Ambient drone-sweep camera** for torus worlds (2026-10-23); a **VR ambient version**
  (2026-10-18).

## Where history lives

Finished, parked or superseded lines; read the doc or `git log --grep` when history matters.
- 2D cube-face presenter (Sept 2026, replaced by the voxel world):
  `crates/cubarium/src/art_present/`, `art/studies/`.
- Brain training (parked 2026-10-18): `design/voxel-senses.md`,
  `design/cotraining-plan-2026-10-01.md`, `design/training-plan-2026-10-08.md`,
  `design/handoffs/voxel-senses-handoff-2026-09-18.md`.
- "Ambient first, game later": `design/game-roadmap-2026-09-16.md` (superseded for planning).
- Ecology: `design/ecology-v1-contract.md`; delegated organism decisions
  `design/handoffs/voxel-organism-decisions-2026-09-21.md`; plant viability
  `design/handoffs/voxel-plant-viability-2026-09-23.md`; parameter audit
  `design/7_Research/ecology-parameter-audit-2026-09-28.md`; roster and viability
  `design/handoffs/voxel-roster-2026-10-01.md`, `design/metabolism-meals-2026-10-02.md`,
  `design/community-assembly-2026-10-03.md`.
- World and presentation: `design/handoffs/fable-voxel-world-first-wave-2026-09-16.md`,
  `design/terrain-generation-plan-2026-09-21.md`, `design/caves-and-hollows-plan-2026-09-21.md`,
  `design/handoffs/presentation-plan-2026-09-24.md`,
  `design/handoffs/tachyon-screen-plan-2026-09-16.md`,
  `design/handoffs/hybrid-renderer-2026-10-07.md`.
- Art: `design/handoffs/stage2-art-pipeline-plan-2026-09-21.md`, `art/gen/PROMPT-KIT.md`,
  `design/handoffs/species-design-session-2026-09-21.md`.
- GUI parameter list: `design/backlog.md`. Current plan: `design/implementation-plan.md`.
