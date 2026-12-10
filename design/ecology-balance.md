---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Ecology balance

Wrysk's direction for the living world's targets, clocks and rates, and for how balance is done, moved from
`design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing here is decided by the ledger.

Related documents: the ecology model, `design/ecology.md`; the earlier time-scale and meal notes,
`design/ecology-timescales-2026-10-02.md` and `design/metabolism-meals-2026-10-02.md`; the current rebalance plan,
`design/bird-art-and-eco-balance-plan-2026-12-08.md`.

## Principles of balance

- **Balance through roles.** When a stock runs away, ask what should thrive on it: too many nutrients locked in a
  mushroom infestation means something should be thriving that eats them, and the idea goes for everything. Numbers are not always enough, and rates come last. The working form is in
  `WORKING_POLICY.md`, "Balance through roles".
- **Eaters hold numbers**: ideally, the more there are of an animal, the more of it something eats, and it is fine
  for populations to go through cycles. Populations are held by predators, by how catchable the prey is, and by the food
  web. Abstract regulators (crowding, density death, caps) exist only as switches that are off by default, as a
  possible toolkit.
- **Shape situations, not behaviour.** If animals never have to move to get food, the food supply is too
  abundant. Stop telling the animals what to do, and construct situations that naturally push them toward the
  behaviour wanted. Nothing rewards a behaviour; an absurd world is fixed at the world; each rule is
  a plausible response to what the animal senses. The working form is in `WORKING_POLICY.md`, "Shape the
  situation, don't script the behaviour".
- **Balance from the food pyramid down, not animal by animal.** Fixing one animal and then finding the next one
  short is whack-a-mole; the problems sit at a higher level. Real animals have metabolisms in a similar range and
  need similar amounts of plants or meat. So the work is to find what a world of a given size can carry at each
  level (plants, plant-eaters, hunters) and set the roster from that. This world may well out-produce Earth, and
  pace and watchability come before Earth realism: it is a game, it has to be reasonably paced to play well, and
  the ecology should be fun to watch. No numbers are decided. Research: `design/7_Research/food-pyramid-2026-12-03.md`.
- **Rates held to a multiple of nature, tied to the day clock** (a leaning, not a rule yet): a general rule like
  "keep everything in a 10-20x range of nature", where the multiple is closely tied to how much faster the game's
  day clock runs than a real day. The multiple is not settled, and breeding cycles may not fit it, depending on
  how they are counted. An ecology audit is to look at this and suggest how to make all the numbers more cohesive.
- **The metabolism and reserve model may be wrong.** Wrysk doubts the model of reserves, of healing from wounds
  and of real animals' metabolism: animals sit near empty while plants are so abundant that most of their growth
  falls as litter and is composted, young cannot grow up faster, and nursing eats the mother's whole energy
  supply: something is off about the food chain and the metabolisms in the sim. The data and parameters
  should be laid out like a spreadsheet, or close to one, for Wrysk to read; Wrysk has not yet looked at all the
  numbers and thinks that is the missing link. A book of every number was too many numbers to read.
- **The web's rates can be solved as an optimisation** (accepted as a method): rates only, each inside its
  range, with biology's yardsticks as limits and coexistence of every lineage as the goal, by a derivative-free
  search, reported as a short table of changes plus the yardsticks no numbers can meet (those point at rules to
  change).

## Clocks and pace

- **Clocks are scaled to a play sitting**, the players' mean sitting time. They are tested against tangible scenarios that follow from the player's choices and whose consequences
  are easy to see, so that the clocks make those consequences play out within a session (cutting down all or too
  many trees should bring something bad). The model is a colony sim's milestones, such as how long Timberborn
  plays before the first drought and the first badwater, the two milestones that gate its first colony; this game
  needs a few milestones like that. Both the day clock and the year clock are the game's to choose (the working
  numbers are below). The players' sitting time is not chosen yet.
- **The test scenarios** are four: meeting the first dry season unprepared, felling too many trees, killing off
  the Veilhounds, and hunting out the grazers. The demo's version of these is in `design/colony.md`, "The first
  demo".
- **The first dry season** comes 1 to 2 real hours in at normal speed, as in other colony sims, leaning 60 to 90
  minutes: 5 to 10 days in, depending on how difficulty is tuned and what preparing for it looks like. The
  comparison with other colony sims: `design/7_Research/colony-pacing-2026-12-02.md`.
- **A day is 12 real minutes**, a working number to adjust later. Days are much shorter than two hours so that
  you see the colonists go to sleep and do not wait some 40 minutes for the colony to wake and work again. Wrysk's
  feeling is that the world does enough at night to be worth watching.
- **The biological year is 8 real hours** (40 twelve-minute days), a working leaning. It should be visible to a
  player within a few sittings, so that a yearly event such as a Veilhound litter (at most one a year) is seen;
  8 hours matches the mammals' 24-hour and 48-hour lifespans. The row behind it is `P4` in
  `design/handoffs/ecology-12m-pacing-blueprint-2026-12-02.md`. The biological year is fixed and separate from the
  Core's dry and wet cycle, which escalates over the game (longer dry seasons, shorter wet ones).
- **Fast-forward**: 2x and 3x speed are planned. Pacing should read cleanly at 1x and gain from 2x and 3x once
  performance allows.
- **Plant pace stays** at about 10 real hours at 1x for plants to establish: no change is seen in a five-minute
  watch, but changes show when glancing at the world through the day. Slower plants are
  rejected; the world is not to be watched like a house plant.
- **Lifespans**: "2 days irl is probably about the right lifespan to cap at". Alien stage lengths are tuned around
  what gives good average numbers of larvae and adults.

## Populations and carrying capacity

- **Numbers track the world, with no hard caps**: no strict limit on the number of packs or animals. A population
  grows to the world's natural carrying capacity, and when there is not enough for the hounds, the weaker packs
  die off. Ideally, numbers track their environment of themselves.
- **Arrival by capacity sets the roster** (accepted as the way to work). A lineage arrives when the level below it
  can carry its smallest viable group, worked out from the food pyramid
  (`design/7_Research/food-pyramid-2026-12-03.md`); a world too small to carry a lineage does not get it. How an
  arrival looks is not decided. How many Veilhounds arrive, and how later packs come: `design/veilhound.md`.
- **Loftstriders come late.** A world is not expected to support loftstriders until groves of vaultrees are
  established.
- **Population targets**: "the right balace is really one veilhound pack and one loftstrider family per wide d96
  world" (`config/desktop/terrarium-wide.toml`), each about 2 to 6 animals; the rest scale with floor area.
- **Room for packs.** The pack size was tuned for the terrarium and wide worlds, not the 512 map: "512 and up
  should more than likely be enough space for multiple packs."
- **Animals eat a real share of the plants.** Fixes that touch only the leaves are rejected, since they leave the
  animals barely affecting the plants instead of being a real interconnected system. The route: a per-lineage
  `mass_scale` and a real gut at 3 to 7 times upkeep; leaf eaters take 10 to 30 % of leaf growth; every lineage
  persists. Leaf life is the next lever, and it is Wrysk's call.
- **Colonists living wild** (Wrysk 2026-12-10, card 20261210-w8bbb): hunting and gathering with no farming feeds
  the three landing colonists in the wet season but not through the dry one, so the first dry season needs a store
  or a farm, or someone goes hungry, as in Timberborn's drought. Wild fruit falls sharply, most of all in the dry
  season. Wrysk's caution: colonists are animal-sized, so the world cannot be tuned to feed only three without
  starving everything else. The working approach (the rebalance's, not decided): fill each lineage to its band,
  then measure what is left for three colonists in each season.

## Meals, reserves, growth and healing

- **Nursing, pup-feeding and healing run at what an animal can earn**, matched to real biology (Wrysk, of these rates: try to match more realistic numbers from biology): nursing and
  feeding young cost about the giver's surplus (a real lactating mammal eats 2 to 4 times its ordinary intake),
  and healing costs about 10 to 50 % above upkeep over game days, stopping at a reserve floor.
- **Healing is paid from the reserve only**, from what is above a quarter full. Fat (fuel) never pays for it,
  since repairing tissue needs protein.
- **Juveniles keep a buffer and eat more for their size**: a young animal grows only from the reserve above about
  half full, and young appetites are bigger; the numbers are to be watched. Wrysk wants to revisit why the young
  of most species run near starving, with any extra energy going straight into growth instead of reserves.
- **Meat and the Veilhound's numbers are the optimisation's.** The solver's meat digestion (80 to 90 % kept) and
  its Veilhound numbers are the defaults; its full set was not taken. A Veilhound's store is at most one body.
- **A Veilhound needs one big meal every 1 to 2 days** (the non-breeding pack's target in
  `design/metabolism-meals-2026-10-02.md`; said when a game day was 2 real hours).

## Per-species calls

- **Snails.** Snails wander, even though wandering snails may dry out.
- **Littershredders go for carrion.** A littershredder picks food by what a bite builds, not the biggest pile. If
  littershredders can smell, carrion should draw them more than litter.
- **Loftstrider calves nurse lightly**: about one real hour at about half the seedporter's milk rate, the calf at
  its mother's side meanwhile; never at the level or length that seedporters nurse.
- **Lanternjaws.**
  - Lanternjaws should be scavengers, and could be the night insect hunter (one possibility).
  - They are insect-like and short-lived: an insectoid should not live longer than any other animal when the
    loftstrider is megafauna. This is a call for the lanternjaw,
    not a rule for other animals' lives.
  - Their life and the gap between clutches stay as main derives them since the ecology series (80 world days
    and 14 days): a gap of about a sixth of a life, as chosen before the 12-minute day.
  - Most of their young die: hostless young starve or are eaten, about 10 % surviving. A young lanternjaw finds
    and digests carrion poorly until it is shed from its host, and no longer after that. The growth change:
    `design/handoffs/lanternjaw-growth-for-rebalance-2026-12-02.md`.
  - The lanternjaw surplus is eaten by a hunter of its own size: either the seedporter taking more, or a new small
    hunter by its role. Which one is not settled; as they are, seedporters cannot eat the surplus. The runs behind
    this: `runs/eco-bw-2026-11-30/read-3.md` and `runs/eco-lj-hunter-2026-12-01/budget-audit.md`.

## Failure scenarios

- **Failure scenarios are design targets.** Predict how the world could fail, then shape the game's ecology so
  those failures can come about, which probably means adding ecological niches as things settle. Look past the
  current roster: the food web may not be complete or robust, and there may be animals or niches to add.
- **A failure reaches the colonists**, as a lose-game scenario.
- **One or two that play out in a 24-real-hour world**, time-lapsed with ecology stats, as pitch-deck slides: the
  game's scope may need investment, and ecology training costs compute.
- **The chains Wrysk likes:**
  - Starving Veilhounds should get bolder and attack colonists for food. Overhunting, or fencing off all the
    frondgrazers as livestock with none left for the hounds, makes them very aggressive toward colonists, driven
    by hunger and by their disposition toward the colonists.
  - Colonists pen all the grazers behind fences, the hounds die out or shrink, and ideally that cascades into
    something like a bellwing explosion that destroys the colony's crops.
  - Disease is always a good route. The snail version is not set: it is unclear why colonists would kill off the
    snails.
  - Colonists might kill lanternjaws out of fear, or (the version Wrysk likes) lanternjaw tails hold a valuable
    glow-orb material that lets colonists build artificial lights.

## Pointers to direction that lives elsewhere

- What a grown Veilhound pup does when the pack is full, and packs fighting over territory when Veilhounds are
  too many: `design/veilhound.md`.
- Bellwings are few, like hummingbirds: `design/fauna.md`, "The bellwing".
- The lanternjaw's place in the web, its lure, and the new bird eating hostless lanternjaw young: `design/fauna.md`,
  "The lanternjaw's place in the web".
- The Core's dry and wet seasons over the game: `design/weather-and-year.md`, "The Core's dry and wet cycle over the game".
