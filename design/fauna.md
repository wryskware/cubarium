---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Fauna

Wrysk's direction for the animals: how they move and sense the world, their daily rhythms, defence and hunts,
young, food and water, the rules behind their behaviour, bonded groups and territory, and the bellwing, the pest
and the new bird. It was moved from `design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing here is
decided by the ledger. The Veilhound's own rules are in `design/veilhound.md`; the numbers and how balance is done
are in `design/ecology-balance.md`.

## Motion

- **Pace is measured in body lengths**, not pixels: about one body length a second at cruise.
- **Moving costs what rough physics says**, with every body modelled as balls or cylinders.
- **Stop and go.** An animal sometimes stops to pause and inspect, then moves on.
- **The seedporter** "can glide like 2x their base speed. and climb is slower that walking."
- **Heights.** A vaulttree's top is out of a loftstrider's reach. The Veilhound can get up on its hind legs and
  probably jump a few feet on top of that. Seedporters glide and climb; bellwings truly fly.
- **Idles are random actions**, as in The Sims or World of Warcraft: a still base plus short one-shot actions at
  random, never a long animation on repeat. The whole body moves, and no idle reads as feeding.

## Senses

- **Each animal has its real analogue's senses**, not a search knob. The Veilhound senses like wolves or lions;
  the bellwing is led by smell and drawn to bright near-infrared; the seedporter has excellent vision, like
  monkeys and other primates. Review: `design/7_Research/senses-review-2026-10-06.md`.

## Daily rhythms

- Animals wake by the drawn sun, and the sun's distance acts through light and heat: `design/weather-and-year.md`,
  "The seasons are real".
- **Rhythms are leanings with random rests**, not on and off.
  - The littershredder is always active, at random, and just takes random breaks.
  - The capgnawer leans nocturnal.
  - Grazers are mostly active by day and vigilant at night.
  - The Veilhound hunts at any time and, like lions, tends to sleep or play a lot when it is not hunting.
  - The loftstrider is more active by day.
  - The bellwing is more active at night.
  - The seedporter is diurnal.

## Defence, predators and hunts

- **Defence follows the body plan.** The frondgrazer is armoured: its body does not look like one that moves
  fast, and it hunkers under its shield. Herds should also be seen running, so there is a balance of running and
  hunkering. Herding is made to pay by the world. The loftstrider stands its ground; the seedporter goes to the
  trees.
- **Prey watch a resting predator** instead of fleeing.
- **Loftstriders leave the Veilhounds alone.** They have no reason to attack a Veilhound that is not hunting, and
  should probably move off when Veilhounds are nearby.
- **Wounds, not one-hit kills.** Predation plan: `design/predation-and-flight-2026-09-28.md` (which also holds
  the lanternjaw's egg bank and its larvae that ride a host).
- **Noticing a hunt.** Wrysk wants some way of noticing when a hunt happens; how is not said.
- **What a pack hunts** (a target to bracket, not a gate): about one loftstrider a game year per Veilhound pack,
  mostly strayed calves; an adult once in several years; and standoffs that usually end with the pack giving up.
- The Veilhound's den, pack, territory and litters: `design/veilhound.md`.

## Young and growing up

- **Calves.** A mother guards her own young hardest. Young loftstriders and seedporters past infancy should have
  some curiosity to stray from their parent and explore, growing with age; it comes from their disposition, not
  from a reward.
- **Young should grow up faster, not live longer.** Snail and capgnawer young were dying of old age before they
  grew up, and growth for those species needs fixing; Wrysk prefers faster growth to a longer life (a 48-hour
  snail life seems too long). Juvenile growth rules: `design/ecology-balance.md`, "Meals, reserves, growth and
  healing".
- **Ripple-snails are amphibious** and lay on land.
- **Lanternjaw young.** A hatchling with no host in reach at dusk goes looking for one nearby, and lives free as a
  scavenger if it finds none. There is no block on hatching with an adult nearby: the population seems fairly
  self-limiting, and if it explodes the block can come back, or become a limit of N adults instead of any. How
  poorly hostless young fare, and the lanternjaw's breeding numbers: `design/ecology-balance.md`, "Per-species
  calls".

## Food, water and thirst

- **Animals get thirst: water from food plus drinking** (a leaning; Wrysk adds it will be good for the
  marketing content). Green plants, fruit, nectar and prey carry
  water; cured turf carries little. Small animals and nectar feeders need never drink; large grazers drink more as
  the turf cures, so the dry season holds them near water without the lake having to shrink. It is to be balanced
  in one ecology pass together with the rimling and the skewgaze. Open: the numbers, and which species drink.
- **Ripple-snails choose water by walking distance.** A thirsty snail takes the standing water it can reach
  soonest, not the pond nearer in a straight line across a ridge (option 1 of
  `design/fauna-shared-maps-plan-2026-10-31.md` §7). A thirsty snail with no water in its search range wanders
  to look for some. That wandering snails may dry out is accepted: `design/ecology-balance.md`, "Per-species
  calls".
- **No food in reach means searching for food.** An animal so full of eggs that it is about to burst may lay
  before it eats.

## Behaviour: rules and temperament

- **Rules drive every animal**, colonists included. The learned brains are parked, and their code stays in the
  repository; the effort goes instead toward temperament shaping which rules an animal chooses. The brain-era
  record: `design/behaviour-ai-2026-10-11.md`.
- **Signals, no group mind.** Animals act together only through what they see and hear (calls); there is no
  shared mind. How groups hold together is under "Bonded groups and territory".
- **Rest is mostly light**, because that is more interesting to watch.
- **Temperament** (`design/temperament-2026-10-18.md` §0).
  - Three traits to start: bold or shy, social or loner, restless or patient.
  - Young copy their mother plus a nudge (for now); about one birth in ten is fresh.
  - Traits are fixed for life.
  - They scale the rules' numbers by up to 40 % either way (80 % is far too strong).
  - If two-parent mixing comes, close kin should not breed; the newer rule is a preference, not a ban ("Bonded
    groups and territory").
  - *Ideas, parked:* experience shifting traits; an LLM "teacher".

## Bonded groups and territory

- **Territory and social groups for many species** (a leaning): territory for the Veilhound for sure, probably
  "tribes" of seedporters, and maybe herds of frondgrazers. A group is never assigned: "never a field in a
  struct". It comes from social bonds, with a fluidity that differs by species: very tight for Veilhound packs,
  fairly loose for frondgrazers.
- **Loftstriders hold no ground, and all of them bond.** The loftstrider is a highly social animal: every
  loftstrider bonds with the others it lives beside, with no defended ground, and with no castes and no single
  breeder.
- **Marks and calls carry who made them.** Scent marks and calls carry the individual that left them, and are
  recognised only by an animal that holds a bond to that individual (packmate, known neighbour or stranger).
  Nothing guesses "ours" by distance from home. The new bird and the bellwing call. For the Veilhound, marks and
  howls are read by the pack's odour instead: `design/veilhound.md`, "The pack and its odour".
- **Grown young that leave stay in the world** as loners, and can form their own pack where there are enough of
  them and room (said of packs; other groups likewise is a reading). None is removed from the world.
- **Relatedness is a preference, not a ban.** Because populations are small, an animal prefers a more distantly
  related mate and still pairs with a relative when there is no one else. The Veilhound is stricter with close
  kin: `design/veilhound.md`, "Kin, grown young and pairing".
- **Territory fights wound** through the normal wound system, and can occasionally kill an adult. No special rule
  makes them deadly or safe.
- **Pups are not attacked** (said of pups; other young likewise is a reading), and abandoned or orphaned young, related or not, can be taken in and raised, as
  some wild carnivores do.
- **A population that cannot breed may die out**, a leaning toward extinction as a real outcome of a regular
  game. If animals ever arrive again after the first arrival, it is only when the population present cannot
  breed; re-arrival is off by default (`fauna.founding.arrival.rearrive`), and Wrysk doubts it should be turned
  on at all.
- **Build order.** First the Veilhounds (bonds replace the stored pack; marks that identify; meetings at
  boundaries; loners and new packs), then the new bird's pairs and calls once the bird exists, then the loose
  groups: frondgrazer herds, seedporter tribes, loftstriders. The proposals behind this:
  `/build/scratch/BONDS/proposal-astra.md` and `/build/scratch/BONDS/proposal-fable.md`.

### The Veilhound

The first stage of bonded groups was the Veilhound's (plan: `/build/scratch/BONDS/plan-stage1.md`). Its calls
(any two adults may pair, a widowed breeder waits to pair again, one litter per den, no limit on pack size,
hounds do not eat hounds) and every later rule of the pack are in `design/veilhound.md`.

## The bellwing, the pest and the new bird

These calls reshape three animals and the loop between them and the colony: the bellwing stays the pollinator
with a hummingbird's life, a new swarming pest (the rimling) eats leaves, and a new bird (the skewgaze) hunts it.
The design note that describes the three together, with its budget: `design/rimling-bird-bellwing-2026-12-03.md`
(exploration). The working plan for the bird's art and the balance:
`design/bird-art-and-eco-balance-plan-2026-12-08.md`. The first runs with the rimling and the skewgaze:
`design/handoffs/rimling-skewgaze-founding-2026-12-08.md`. What thousands of bellwings cost a tick:
`design/handoffs/bellwing-boom-profile-2026-12-07.md`. The proposals: `/build/scratch/SPECIES/proposal-astra.md`
(the rimling) and `/build/scratch/SPECIES/proposal-fable.md` (the latchmote, whose count-per-host simulation is
wanted for the rimling).

### The bellwing

- **Bellwings are few**: "they arent like flies, theyre like hummingbirds". Thousands would clutter the map and
  lag the game. No count is decided; the population is the ecology balance's (`design/ecology-balance.md`).
- **The bellwing stays the pollinator**, and the pollinator niche is kept intact. What the bellwing is, a large
  bee or a hummingbird, is open.
- **A hummingbird's life.** A female holds a patch of flowering plants, builds one small nest and raises one or
  two young at a time. There are no larvae on tree crowns. Bellwing numbers follow the count of flower patches.
- **A patch is held by a pair**, the female and one male, and both chase other bellwings off its flowers (the male probably). Other
  males are floaters.
- **Floaters stay, and probably starve where flowers are claimed.** No animal leaves the world (below), so a bellwing
  without a patch stays as a non-breeding floater. It feeds only where no claim covers the flowers, and should
  probably starve where claims cover them; it ends only by the deaths the world has.
- **Food.** Nectar; the bellwing does not eat rimlings. A suggestion, with other proposals invited: bellwings may
  need to eat more nectar and so raise more young, so that they still feed the lanternjaws.
- **Pollination with few bellwings.** The fruit set per visit is raised so a few dozen bellwings keep the
  lanternberry crop. Pollination might want a stricter effect, but this is fine for now, to be tuned in the crash
  scenario tests.
- **Pesticide harms bellwings too**, and they may be more sensitive than the birds: they take nectar directly and
  have small bodies with a fast metabolism.
- **No pods for bellwings, for now.** With its numbers reworked the bellwing does not necessarily need dynamic pods or swarming, and probably needs no pods now.
  Pods are decided only if booms are still a problem after the rebalance; the two pod proposals stay as reference
  in `/build/scratch/SIM-3X/pods-astra/` and `/build/scratch/SIM-3X/pods-neon/`. A pod and swarm system should
  still exist regardless, for the rimling.

### The rimling, the pest

- **A separate swarming pest species** whose closest Earth model is the locust, but it is not called a locust and
  must still feel alien. The name is "rimling", for now.
- **It has artwork**, unlike the tree-guard ants, though it may show as voxels only at the closest range and as
  stylised dots otherwise.
- **Three stages**: eggs in damp soil that hatch after rain, young attached under a leaf, and flying adults.
- **Food: any leaf may do**; it need not be tender leaves.
- **Size**: about 1 g live, possibly up to 2 g depending on look and feel; about 0.3 g dry in the sim's units.
- **Player-facing dossiers would ideally show real live weights**, not the sim's units.
- **Simulated as counts**: eggs and attached young counted per host, fliers as pods. Wrysk expects this new
  simulation approach to pay off in the long run. It is neither fine-grained individuals nor a colony like the
  tree-guard ants.
- **Its share of leaf**: 2 % of all leaf is fine (about 26 new birds on a wide world by the design note's budget).
- **Who eats it.** The new bird takes the fliers; seedporters take young attached under leaves; the tree-guard
  colony takes young on its own tree; lanternjaws take fliers at night at the lure; littershredders eat the dead.
  Bellwings do not eat it. Rimling young replace the bellwing larvae as food for seedporters and tree-guards.
- **The swarm.** Feeders that have eaten a plant down lift off together. In mixed wild growth a lifted group
  scatters and is hunted; on a dense bed of one crop it lands together on the next row and repeats. A swarm needs
  both enough surviving rimlings (fewer birds, or a hatch timed by rain) and dense planting. Nothing watches the
  colony: naive farming itself makes the plants more attractive to pests. The crops themselves are an idea:
  `design/colony.md`, "Food and cooking".
- **Pesticide.** Spraying makes the insects poisonous: they do not all die, or not at once, or are only weakened.
  The birds that eat them die off as they accumulate it. So a colony that sinks the birds lets the pest swarm and
  wipe out its crops.
- *Idea, offered tentatively:* a flavour line for the rimling's dossier, if the name stays: *"A rumor circulates
  among the colonists about finding these stuck in some unpleasant places, though it could just be evoked from
  the somewhat tone deaf name the AI has assigned to the research file."*

### The new bird, the skewgaze

- **A new species with its own art**, the rimling's hunter; the bellwing is not reworked into it. Its name is
  skewgaze, for now (see the pointers below).
- **About 80 g live**, the size of a blue jay; about 24 g dry. Larger birds, like a hawk or an eagle, may come
  later, which would need more prey species, such as small mammals or snakes.
- **More than 16 on a wide map.** Count how many birds a map could reasonably support; there may be a few more
  bird species in the long run. Exact numbers are tuned top-down and balanced with everything else.
- **Bonded, territorial pairs**, like bonded corvid pairs, so players get to see them defend against others of
  their kind. Their calls carry who made them (under "Bonded groups and territory").
- **Diet**: rimlings, with fruit as a fallback; the young are fed rimlings only. Other animal food would be like
  worms or other bugs: unhosted lanternjaw larvae fit that niche, and littershredders too if their numbers allow
  (not fully grown ones, which are probably too big).
- **Pesticide reaches it** through the sprayed rimlings it eats.
- **It gleans rimlings through the leaves** (2026-12-11, a routine call, Wrysk may veto): settled rimlings sit
  under a plant's leaves and a flying bird lands on top of the canopy, so a hungry skewgaze perched on a crown or
  vine picks off a settled pod within its bill's reach on the plane and up to about a crown's depth below, as a
  jay works through a bush; a pod it cannot close on is skipped for a while. A starving bird hunts while its
  stomach has room, even when fruit has half-filled it.
- **It eats rimlings until it is full** (Wrysk 2026-12-11): feeding itself it takes one head per handling time
  (about 2 s, as a jay handles and swallows a small insect) while the next head fits its stomach; when one would
  not, its meal ends and it digests until it is hungry again. Its gut sets its pace, not a fixed gap between
  catches. A parent filling its bill for a hungry chick takes heads at the same pace whatever its own stomach holds.

### The lanternjaw's place in the web

- **The lanternjaw still eats bellwings with its lure**, at flowers, and the lure also draws capgnawers. It takes
  flying rimlings at night at the lure, while the skewgaze takes them by day. Wrysk accepted that split
  lukewarmly; it is not a decision.
- Open: the lanternjaw's niche in the web needs more work. Wrysk's concern is the crash planned before (hunting
  lanternjaws for their glow orbs lets the bellwings explode, and something bad follows): with this change the
  lanternjaw is just another generalist predator, and it is unclear what real consequence hunting it would have.
  The failure chains: `design/ecology-balance.md`, "Failure scenarios".

## Dead bodies

- **One path for every dead body.** A kill leaves its body across the footprint like any other death; no death
  takes a different path by its cause.
- **A dead body stays a body**, in a decomposing state (Wrysk's "maybe", given its go): every death leaves a
  remains record holding the body's stock and how long it has been dead; eating, butchering and dragging act on
  the record, and decomposition sheds to the ground under the footprint. How a carcass looks: the art picks
  (`design/art-direction/standing-picks.md`, "Dead bodies").

## Nothing leaves the world

- **No animal exits the map**, for every species and system: the whole world is the map, and there is nowhere to
  leave to. An animal ends only by the deaths the world has.

## Pointers to direction that lives elsewhere

- The new bird's look, its candidates and Wrysk's favourite: `design/art-direction/standing-picks.md`, "The new bird, the skewgaze".
- The new bird's name ("lets go with skewgaze for now"), and the bellwing's model, size and palette:
  `design/art-direction/standing-picks.md`, "The bellwing".
- How bellwings set fruit on the lanternberry: `design/flora.md`, "Flowers, fruit and pollination".
