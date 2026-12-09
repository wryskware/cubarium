---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# The Veilhound

The Veilhound is the world's pack hunter. This page is Wrysk's direction for how it lives: its pack, kin, dens,
litters, hunting and meetings with other packs. It was moved from `design/archive/direction-2026-12-08.md`; a leaning, like the rest
of this page. Nothing here is decided by the ledger. Rules marked "the agent's call" were made by an agent on
Wrysk's standing go ("just do your recommendation", 2026-12-06, and on 2026-12-07 "do the remaining veilhound
tasks"); none was asked as a question.

## Follow the wolves

"for every decision, you should think about how wolves do this in the wild." The wolf reference behind the rules
below: `design/7_Research/veilhound-wolf-reference-2026-12-05.md`. Wolves have excellent memory, and they still
drive their young out: that is tough parenting, not forgetting.

## The pack and its odour

- **Scent first, memory on top.** A hound knows its pack by a pack odour it carries, knows its kin for life from
  the family tree, and remembers its dealings with others on top of that. Wrysk's leaning for the bond model as
  a whole: it might want extending or adapting rather than exceptions or workarounds. The design is
  option A of `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`.
- **A pack is every hound that shares the pack's odour**, however many breeding pairs it holds: helpers who pair
  while still sharing the parents' den and hunts stay in the pack.
- **Every hound has an odour**, and a hound placed alone gets one of its own (the agent's call).
- **Odour changes only by sleeping beside packmates.** A hound's odour moves toward that of the packmates it
  sleeps beside, over a set number of days (a knob). The agent's call on the detail: it moves while the hound
  rests lightly beside any sleeping hound. A hound that leaves keeps its odour, so a relative who comes home alone still
  smells of home.
- **A howl is read by the caller's odour.** A howl counts as "ours" if the caller carries our odour: a
  simplification, a voice heard treated as a smell known.
- **Scent marks carry the pack's odour.** Any packmate reads a mark as "ours" and can refresh it, and a mark
  outlives the hound that left it. A mark carries its maker's full odour and is read by the same match rule as a
  hound (the agent's call on the detail).
- **Only the breeding pair marks**, as in wolves, where subordinates mostly do not (wolf reference, section 7).
  Only a hound whose own mate is alive marks, so a pack with no pair holds no marked ground until a pair forms;
  packmates still read the pack's marks as their own (the agent's call, on Wrysk's go).
- **The pack read-out groups hounds by shared odour**, so the census and the tools count the groups the hounds act
  on. Breeding pairs still come from the mate memory.
- Open look call for Wrysk: the inspector shows a hound's odour on the Group line.

## Kin, grown young and pairing

- **Kin is known for life from the family tree.** Ties to kin never fade to stranger. The tree also "knows" a
  sibling born after the hound left home; that is accepted.
- **Littermates keep their memory of each other** (the agent's call).
- **A relative who comes back can be taken back into its family.** Once it belongs to another pack, meetings
  between the two packs run the full ladder of display, chase and fight, as related wolf packs still fight.
- **Grown young that leave live on as loners**, and can form a new pack where there is room; none is removed from
  the world. The 512 map and larger is more than likely room enough for several packs
  (`design/ecology-balance.md`, "Room for packs").
- **No limit on pack size.** No maximum is stored; a pack's size follows from one litter per den, mate choice and
  food. This replaces the fixed maximum behind the older call that grown pups stay until a place opens.
- **Any two adults may pair**, and the better-fed one carries. Veilhounds have no sexes for now; sexes are a
  separate, later question.
- **Parents turn intolerant in lean times.** When food is short, parents stop sharing kills with their grown young
  and warn them off, so the young leave.
- **Siblings and parent and young never pair**: no pairing at relatedness 0.5 or more, ever. Lesser kin
  (relatedness 0.25: half-siblings, aunts, uncles, grandparents) pair only after the kin waiting time.

## Dens and litters

- **Cubs should be very expensive to birth and to rear.**
- **One active den per litter**, and one litter per den, as in wolves. A pack with two carrying pairs can have two dens; otherwise the
  pack converges on one.
- **A widowed breeder has no new litter** until it pairs again: a hound conceives only with a living mate it has
  been with recently. The litter already born is still raised.
- **A hound moves to its mate's den.** When mates hold two dens, a mate with a den stays against one with none, a
  den with a litter stays, and otherwise the older den wins (as built).
- **A helper pair ready to breed leaves to found its own den**, rather than waiting until the parents' litter is
  grown. It should not have another litter unless there is really an abundance of food.
- **Abundance for a second litter is the pair's own sustained condition** (as built): both mates at a high reserve
  and not hungry over the last days (knobs). A well-fed first pair counts too.
- **A carrying hound holds the den for the last third of term, then while nursing**, as wolves do; the share is a
  knob. Early in pregnancy she hunts with the pack. While she holds the den she stays and is fed by packmates, and
  leaves only in a real emergency.
- **A den-holding mother may go to a meal she knows of within the 10 m her young pups can reach**, and they come
  with her.

## Breeding and the dry season

- **Breeding follows the dry season** (a leaning): a litter is conceived after a dry season ends, and each breeding
  pair has one litter a year at most (Wrysk, 2026-12-08: the limit is per pair, not per pack). It is not after
  every dry season: a dry-season cycle is shorter than the year.
- A second pair in one pack breeds only in real abundance ("Dens and litters" above).

## Hunting and feeding

- **Hounds do not eat hounds.** A dead Veilhound is remains for every other eater, and Veilhounds leave it, so
  killing a neighbour never feeds a pack.
- **Hunger, not the reserve, says a hound wants food; the reserve says whether it is worth getting up for.** Gorge
  then rest, as wolves do: a hound with a well-stocked reserve rests even on an empty stomach, and goes looking
  for prey when its reserve has dropped by some share (a knob). Hounds make big kills on hunger (or predicted
  hunger); "one big meal every 1-2 days" is only roughly what to expect of their metabolism.
- **A resting hound still takes prey that comes to it** (as built): with an empty stomach and a reserve above the
  search line it does not patrol, but it still starts a hunt on prey it senses and joins a packmate's hunt.
- **Hounds eat at the kill and carry food home in the stomach**, as wolves do. They do not drag whole carcasses;
  pups and the carrier are fed by regurgitation.
- **The spent-trail rule stays as built**: a hound that gives up on a carrion scent takes no trail again until it
  has stopped smelling carrion once.
- **Feeding at the den.** A fed hound feeds the pups first, then the carrying or nursing mother, then the wounded.
  A packmate feeds a carrier only when the carrier is leaner than itself.
- **The pack feeds a wounded hound.** A wounded hound lies up at the den and packmates feed it as they feed pups.
  If it is still starving (alone, or the pack lean), hunger gets it up to hunt despite the wound.
- **Only a meal that builds reserve resets a wounded hound's hunger clock**, so a wounded hound at zero reserve,
  fed scraps that its upkeep burns at once, still gets up to hunt. Wrysk took this with doubts about the
  metabolism and reserve model behind it (see the pointers at the end).

## Meetings between packs and the chase

- **At a meeting a hound howls first, then displays** (a leaning). Whether it can howl while displaying was asked
  about, not asked for.
- **Meetings are decided the wolf way.** Resolve comes from numbers and from old, experienced hounds. Own ground
  does not count. The den and young nearby add resolve, and so does a hound's mouth on the meat (a knob), so that
  whichever hound gets back to a carcass first holds it and the other yields at the display.
- **Size counts on both sides**: each hound on either side is weighed by its size.
- **Only the rival's own pack counts on the other side**, not every strange hound in sight (the agent's call).
- **No stake is needed to fight.** Packs that meet can escalate anywhere; the den and young nearby make a side
  fight harder.
- **A hunt in hand is never interrupted by a meeting**, anywhere.
- **At a carcass the meeting goes on until one side yields**; the loser leaves and the winner eats. A hound keeps
  track of a rival it has just fought even when it loses sight of it for a moment. A hound displaying or fighting
  takes no mouthful until the meeting is settled (the agent's call).
- **A hound that yielded keeps away from that rival** beyond meeting range for a set time
  (`pack.tactics.yield_keep_off_s`, 60 s); real starvation ends it early. A hound keeps off up to
  `pack.tactics.keep_off_max` rivals (4), each on its own clock, and real need ends all of them. While keeping off
  one rival it can still meet any other hound. (The agent's calls, added because the mouth-on-the-meat bonus
  alone left the loser coming back every few seconds; the keep-off was an option Wrysk had not picked, and was
  reported as such.)
- **A draw**, where both sides yield, leaves no winner or loser; each remembers the other as an acquaintance (the
  agent's call).
- **The chase.** The winner chases anywhere, up to the distance limit, and strikes a hound it catches, as wolves
  do. The chase starts the moment the loser breaks off, at a speed set by a knob that starts at walking pace: it
  starts harmless and can make the chase dangerous later. The agent's calls on the details: a hound chasing a
  rival off does not yield mid-chase; a winner that runs the loser down bites it, without assessing again, and
  cannot yield to the hound it beat (a chase begun on a yield from before this meeting still assesses); a winner
  whose chase is over ends its meeting once the loser is turned away or keeping off.
- **Wrysk's concern: hounds should keep off other packs' ground unless the risk is worth it**, as wolves do. How
  a hound weighs that is open beyond the two rules below.
  - A patrol turns back at fresh foreign marks and crosses only in real need, when its reserve is low (a knob).
  - A walk to a howl or a cue keeps off other packs' marked ground, where the hound stands or where the call came
    from, except near its own den or when its own dependent young are sensed at the call's place (the agent's
    call). Pups' walks to a howl are left as they were, as is a sleeper woken by a howl it will not walk to.
  - The wolf reference is silent on catches in a chase and on travelling across neighbours' ground; those rules
    rest on the agent's recommendation.

## Pups

- **A pup never runs from its own pack**: every hound that carries the pack's odour is safe to it, met or not.
- **Pups come out of the den to eat at the kill**; they are not confined to the den. Wrysk: it would be
  interesting to watch.
- **How pups find a kill.** An older pup follows a grown packmate out to a known kill, finds one by seeing a
  packmate feed, and hears the pack's howl too. Young pups below the travel age come with their mother to a meal
  within 10 m of the den ("Dens and litters").
- **Pup travel numbers stay placeholders for now**: the travel age (half the age of independence) and the travel
  distance (30 m from the den), to be tuned after watching a litter and tuned to the 512-square map, which is
  64 m across.
- **Pups run home when strangers show up at a kill**, and another pack's hounds never strike them.

## Arrival

- **Veilhounds arrive as one pair** on the 512 map, as new ground is settled by a dispersing pair rather than a
  whole pack (the wolf case as remembered, not checked against the reference). Later packs come from their grown
  young leaving. Two packs arriving at once grew fast and ate out the herd (`/build/scratch/ECO-READ/report.md`).
- **About a third of founders arrive old, the rest as young adults** (Wrysk 2026-12-08, replacing "founders
  arrive as young adults" of 12-05): each founder has a one-in-three chance of arriving aged 60-80 world days of
  its about 120, maned, counting as an old hound in meetings and dying of old age 40-60 days in; the rest arrive
  just past the age of independence (20-30 days), like a dispersing pair.
- **Young founders ageing out together is accepted**: a pack that raises no young in about 90 world days should
  end.
- **The mane grows through adulthood in steps** (Wrysk 2026-12-08: "we are supposed to have in-between manes
  too"): none in adolescence and young adulthood, then the model's mane 0.33, 0.66 and full. A hound is drawn by
  its age since birth, a founder's included.
- **A hunter's arrival counts only prey at breeding size** (the agent's call, fixing a rule that counted every
  living body, so a hatch of young prey brought the hounds in far too early).

## Ideas

- **Packs fight over territory when Veilhounds are too many** (later): "if theres over population of veilhounds,
  packs should fight over territory." The meeting rules above already carry much of it.
- **Starving Veilhounds grow bolder and attack colonists**, a failure chain Wrysk likes:
  `design/ecology-balance.md`, "Failure scenarios".
- **Show an animal's size in the game, some day** (a note, not scheduled): size is shown nowhere today; model
  variants could correspond to physical size or to the amount of reserves.

## Pointers to direction that lives elsewhere

- The Veilhound's numbers (the solver's meat and Veilhound defaults, room for packs), the doubt about the
  metabolism and reserve model, how the roster arrives, and that numbers track the world with no hard caps:
  `design/ecology-balance.md`. The one-pair arrival above replaces "512 might only want to start with 2 packs".
- The bonded-groups calls the pack rests on (fights wound through the normal wound system; pups are not attacked
  and orphans can be taken in; a population that cannot breed may die out, a leaning): `design/fauna.md`, "Bonded
  groups and territory". For the Veilhound, the marks carrying the individual there are replaced by "Scent marks
  carry the pack's odour" above, calls carrying the individual by "A howl is read by the caller's odour", and
  "relatedness is a preference" for close kin by "Siblings and parent and young never pair".
- The Veilhound's look, model, rig and clips: `design/art-direction/standing-picks.md`, "The Veilhound". The fur is parked: `design/veilhound-fur-parked-2026-12-07.md`.
