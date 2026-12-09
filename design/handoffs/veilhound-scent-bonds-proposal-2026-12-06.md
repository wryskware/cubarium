# Veilhound bonds by scent first: a proposal (2026-12-06)

A proposal only. Nothing here is built, and nothing in it binds until Wrysk chooses. It answers
Wrysk's direction of 2026-12-06 (design/veilhound.md, "The pack and its odour", "Pups": "A Veilhound pup never runs from its own pack;
adapt the bond model toward scent"): "scent markers are more important for animals liek wolves,
although they have memory of interactions too of course. we might want to extend or adapt the
bonding model rather than making exceptions or workarounds". That is a leaning on the model; the
rules it must carry are the decided ones listed in section 3.

Code read on branch `bonds` at commit `ff9cd17db` (the branch moved while I read; line numbers are
from that commit). I built and ran nothing. Files, all under
`/build/cubarium-worktrees/bonds/crates/cubarium-voxel-fauna/src/`:
`bonds.rs`, `social.rs`, `marks.rs`, `kin.rs`, `bonded.rs`, `pack.rs`, `tactics.rs`, `perception.rs`,
`calls.rs`, `scent.rs`, `knobs.rs`, `body.rs`, `lib.rs`, `side.rs`, `snapshot.rs`, `step/births.rs`.
Wolf claims are tagged **[note §n]** (from
`/home/wrysk/wryskware/cubarium/design/7_Research/veilhound-wolf-reference-2026-12-05.md`) or
**[memory, unchecked]** (my own recollection, not looked up).

## 1. The model today

**A tie** (`bonds.rs:53-63`) is one hound's memory of one other: the peer's id, a kind (mate,
parent, young, companion, rival won or lost; `bonds.rs:31-42`), a strength 0-1, the tick they last
met, and for a care tie the tick the young stops being dependent. A hound holds at most 8 slots
(`bond_slots`, `knobs.rs:1446`); the two sides need not agree.

- **Made and strengthened.** Time together: every kin track within `bond_near_m` (4 m), both calm
  and not in a contest, adds to the hound's own slot at each sensing, double when both sleep or both
  eat (`perception.rs:886-916`, update rule `bonds.rs:220-228`). Events write both sides: a birth
  (carrier and sire as parent ties, any grown hound asleep at the den and the littermates as
  companions at 0.5; `bonds.rs:276-306`, called at `step/births.rs:407-429`), feeding a dependent
  (`bonds.rs:316-334` via `pack.rs:496`), pairing (`bonds.rs:344-361`), a contest's end
  (`bonds.rs:370-374`, and written in the meeting itself, `tactics.rs:2885` onward). Founders start
  with ties at 1.0 to every member (`lib.rs:8800`).
- **Lost.** Fading is lazy, halving every `half_fade_days` (20) apart (`bonds.rs:116-122`); a care
  tie is held at `group_level` while its young is dependent. A slot under `bond_drop` (0.05) is
  free. A full table gives a newcomer only a slot under `familiar_level` (0.25), so growth cannot
  break into a table of eight known hounds (`bonds.rs:192-213`). A death clears every slot naming
  the dead (`bonded.rs:615`).
- **Pack membership is one test**: `pack::packmate` (`pack.rs:56-64`) calls `marks::class_of`
  (`marks.rs:177-187`): self; packmate (a non-rival tie at `group_level`, 0.5, or above); neighbour
  (a rival, or any weaker tie); stranger (no live slot). Kin by pedigree (`kin.rs:73-114`) is read
  only by mate choice.

| Reader | Where | What it reads | Where it approximates badly |
|---|---|---|---|
| Meeting ladder: who is an opponent, who counts as an ally | `tactics.rs:2885`, class at `2925`, rival factor near `2989` | `class_of`; rival won/lost slot | Two hounds of one pack with a weak tie are opponents to each other and run the ladder |
| Pup alarm (runs home) | `tactics.rs:2064-2088`, test at `2078` | `packmate` | A pup runs from a packmate that never tended it or was away at its birth (Wrysk's case) |
| Pup follows a carer out; pup sees a packmate feeding | `tactics.rs:2154`, `2191`; `2020`, `2028` | `packmate` | Same gap: only hounds it has spent days beside |
| Hunting partners and the strike window | `tactics.rs:889-895`; `pack.rs:137-153` | `packmate`; the window walks only the hound's own slots | Partners beyond 8 slots, or with faded ties, never count |
| Feeding at the den | `pack.rs:310` (own young first), `315` (any dependent of the lineage at the den, by place), `316`, `327` | Young slot; `packmate` for the wounded and the carrier | Pups are fed by place already; a grown packmate with a weak tie is not fed when laid up |
| Mate choice | `bonded.rs:96-140`, `148-170` | companion strength ≥ `pair_level`; pedigree (parent and young barred; close kin after `kin_patience_days`, `bonded.rs:110`, `132`) | Sibling pairing still allowed after 10 days |
| Dens: adoption, the mate's den, a second brood, orphans | `bonded.rs:174`, `301`, `525`, `641` | strongest tie; `class_of` over own slots | Packmates outside the table are invisible |
| Marks and foreign ground | `marks.rs:154-166`, `pack.rs:959`, `pack.rs:1045`, `1130`, `tactics.rs:1114`, `tactics.rs:3848`, laying `perception.rs:926-933` | each mark's marker id classed through the reader's own slots | A packmate's mark reads as foreign if the reader's tie to it is under 0.5 |
| Calls (who a howl or hunt cue is from) | `calls.rs:360-375` | `class_of` on the caller | Same gap for voices |
| Which kin a sensing weighs | `perception.rs:702` | strongest slots first | none worse than above |
| Pack read-out (census, inspector; no rule) | `social.rs:127-265`, `tied` at `134` | two-sided tie ≥ `group_level`, mate slots | Inherits every gap above |

**Where it approximates badly, in short.** Recognition of "my pack" is built one pair at a time
from days of being near, so it is patchy in exactly the places wolves are not: pups and absent
members, packs larger than the table, relatives who come home. The birth ties to others and to
littermates are written at 0.5 (`knobs.rs:1456-1457`), equal to `group_level` (`knobs.rs:1453`), and
a companion tie has no floor, so they drop under the packmate line at once unless time together
keeps them up.

## 2. Scent in the sim today

- **The scent field** (`scent.rs:1-40`, channels `scent.rs:52-64`): diffusing levels per channel
  (small prey, grazer, hunter, carrion, nectar) on a surface graph. By design it "gives a patch and a
  gradient, never an individual" (`scent.rs:3`). Veilhounds lay the hunter channel; nothing in it
  says which pack.
- **Marks** (`marks.rs:1-20`): per 2 m column cell at most 4 marks, each a marker id and a tick
  (`marks.rs:28`, `46-49`). Laid by every grown, awake hound that holds a den, never on foreign
  ground, refreshed every `mark_refresh_days` and at once over a non-packmate's mark
  (`perception.rs:926-933`). Read only at the hound's own cell, classed through its own slots.
- **Tracks**: a sensed body arrives with its exact id (`perception.rs:107-115`); `SMELL` is only a
  ledger bit for a draw up a scent, never a body's sense (`perception.rs:68`).
- **Missing for "this hound smells of my pack"**: nothing on a body or a mark says which group it
  belongs to. Identity exists only as an id, and group belonging exists only in the reader's slots.

Wolves: breeders scent-mark and subordinates mostly do not; marks last 2-3 weeks [note §7]. Canids
know individuals and group members largely by body odour, and a shared group odour builds through
sleeping and rubbing together; pups learn the smells round the den in their first weeks [memory,
unchecked; the group-odour evidence I recall is stronger for badgers and hyenas than for wolves].

## 3. Designs

The decided rules any design must carry (design/veilhound.md, "The pack and its odour", "Kin, grown young and pairing", "Meetings between packs and the chase"): kin remembered for life; a returning
relative with no pack is taken back; one that belongs to another pack meets the full meeting ladder;
parents cut grown young off from kills in lean times; no sibling pairing; a pup never runs from its
own pack; a patrol keeps off other packs' ground unless in real need (already built,
`tactics.rs:3848`).

### A (recommended). A carried pack odour, plus kin, plus memory

Three layers, each answering one question.

1. **Pack odour: "is this my pack?"** Each Veilhound carries an odour: at most 3 (key, weight)
   pairs, weights summing to 1. Two hounds share a pack when the overlap (sum over keys of the
   smaller weight) is at least `odour_match` (a knob; my leaning 0.6).
   - Birth: a newborn copies its mother's odour (the den smell). Founding: every founder gets one
     key, the founding label. Arrivals the same. No other new keys are ever made.
   - Living together: at each sensing, a hound asleep with resting kin within `bond_near_m` moves
     its odour toward their mean by `dt / odour_take_days`, then keeps its 3 heaviest keys. Read
     from the frozen view, written to its own body only. Awake contact, I suggest, does not count.
   - Joining: a newcomer sleeping with a pack takes its smell over `odour_take_days`; the pack
     barely moves (one hound against many). Two dispersers that rest together blend to a half and
     half odour, which matches neither home pack at 0.6: a new pack, with no new key.
   - Leaving: nothing changes while a hound is alone. A disperser still smells of home until it
     sleeps with others.
2. **Kin: "is this my close kin?"** For life, from the pedigree already stored (`kin.rs:22-28`,
   `relatedness` at `kin.rs:73`). No new state.
3. **Memory of interactions: "what has this one been to me?"** The slots stay for mate, parent and
   young (care), rival won or lost, and companion (acquaintance, for mate choice and to tell a
   known neighbour from a stranger). They fade as today.

**How the decided rules fall out, with no special case:**

- *A pup never runs from its own pack*: pup alarm asks layer 1; every member who sleeps at the den
  smells as the pup does, met or not.
- *A returning relative with no pack is taken back*: alone, it kept the pack smell, so it is a
  packmate on sight (wolves do take back dispersers after up to 17 months [note §6]).
- *One in another pack meets the full ladder*: it has slept with another pack, its odour has moved,
  it fails `odour_match`, so the meeting treats it as any opponent; kin only makes it a known
  neighbour, not a stranger (related neighbouring packs still kill each other [note §6]).
- *Kin remembered for life*: layer 2 never fades.
- *No sibling pairing*: mate choice already bars parent and young by pedigree (`bonded.rs:128`);
  it bars siblings the same way (r ≥ 0.5), and the patience path no longer reaches them. Wolves avoid
  incest almost completely, though isolated ones inbreed [note §1].
- *Parents cut grown young off from kills in lean times*: this needs one new rule (a lean parent at
  a kill warns off a grown young of its own by display, no strike). The model makes it plain: the
  young stays pack by smell (no meeting, no fight) and is told apart by layer 2 or its young slot.
  Parents restrict older young's food when it is scarce [note §2, §5].

**What is removed**: `class_of`'s slot-based packmate branch and every "walk my slots for
packmates" loop (`pack.rs:153`, `bonded.rs:301`, `525`) become odour tests over sensed or nearby
hounds; the birth's companion writes to others at the den (`bonds.rs:298-301`, the `others`
gathering at `step/births.rs:407-424`); `group_level` as the packmate line (it stays as the care
hold); the kin patience path for siblings. No old path stays beside the new one.

**Marks**: a mark carries the marker's heaviest odour key instead of its id, so any packmate
refreshes the pack's mark, and "own" and "packmate" merge (only `is_own` and `is_foreign` are read:
`marks.rs:76-83`). Reading a cell is a key compare, not a slot lookup.

**Save**: one schema bump (`snapshot.rs:277`, 101 to 102), no converter, old worlds stop loading.
A new side kind `odour` saved by field name: 3 × (u64 + f32) = 36 B raw per Veilhound, about
1.5 KB at 40 hounds before field names. Marks unchanged in size (the key replaces the id). Bond
tables shrink a little (no birth companion slots).

**Tick cost**: per body per sensing (4 Hz, staggered): the odour move, only while asleep, over at
most 6 kin tracks (`kin_tracks`, Veilhound table near `body.rs:7873`): about 6 × 3 × 3 compares.
Per body per controller period: one overlap (9 compares) per sensed kin track in the meeting, pup
alarm, hunt partners and pup trail, against one slot search today; about even. Per `pair_check_s`:
the second-brood check scans the hounds once instead of 8 slots. The read-out, on demand only:
hounds² × 9.

**What it changes that Wrysk has seen or decided** (to check, not to assume):
- The pack read-out: "everyone tied together as packmates" becomes "everyone sharing the pack
  odour"; "a helper counts in the pack of its strongest tie" becomes "of its best odour match"
  (both decided 2026-12-05, "How Veilhound packs are counted stays as built").
- Hounds of one pack with weak ties stop meeting each other on the ladder; hunt partners, laid-up
  feeding and carrier feeding reach every packmate, not only well-known ones. Hunt and meeting
  counts in the census will move.
- A howl's relation (`calls.rs:368`) is read by odour (decision 4 below).
- A packmate's mark is never foreign ground to another packmate.

### B. The den as the pack's smell (nothing new stored)

A hound smells of the den it holds (`side.rs:593`, place memory); packmates share a den face. Cheap,
but it breaks decided rules: a loner has no den and smells of nothing; a pair that founds a second
den in real abundance (decided 2026-12-05) becomes a separate pack at once; a returning relative
whose den memory lapsed (`den_forget_days`, 10) is a stranger; a den that follows the litter
splits the pack while members catch up. I do not recommend it.

### C. Two-hop ties (extend today's slots)

A packmate is one I hold at `group_level`, or one that holds such a tie to one of my packmates,
read from its table in the frozen view (8 × 8 slot reads). Fixes the pup case, keeps the save as it
is. It still rests on days of contact and the 8-slot cap, and a returning relative needs a separate
no-fade rule: closer to the workaround Wrysk asked to avoid.

## 4. Decisions for Wrysk, most important first

1. **Which model?** A carried pack odour / B den smell / C two-hop ties. *Recommend A.*
2. **How is kin known for life?** By pedigree, read directly (cheap; also "knows" a sibling born
   after it left) / kin slots that never fade (truer memory; needs more than 8 slots) / no kin
   layer, odour and fading slots only. *Recommend pedigree.*
3. **What changes a hound's odour?** Only sleeping together / any calm time near / also a slow fade
   back to nothing when alone, so a loner gone very long smells foreign. *Recommend sleeping only*,
   so the returning relative is taken back however long it was away.
4. **How is a howl classed?** By the caller's pack odour (a simplification: a voice heard is
   treated as a smell known) / by voice memory, the slots / either. *Recommend odour.* Wolves tell
   individual howls apart [memory, unchecked].
5. **Marks: by pack key or by marker?** The key (any packmate refreshes; "own" and "packmate"
   merge) / the marker id, its odour looked up at read time (a dead marker's mark is then
   unreadable) / both. *Recommend the key.* Only breeders mark in wolves [note §7]; today every
   den holder marks. Whether to follow that is a separate question.
6. **Sibling pairing out: how far?** No pairing at r ≥ 0.5 ever, patience kept for lesser kin
   (r 0.25) / none at r ≥ `kin_close_r` (0.25) ever / patience only when it knows no unrelated
   grown hound. *Recommend the first*: the decided rule names siblings only.
7. **The pack read-out:** grouped by shared odour (pairs still from mate slots) / keep ties.
   *Recommend odour*, so the census counts what the hounds act on.

## 5. Build order (merge-sized; each with a separate test-author pass)

1. **ODOUR**: the odour side kind; birth copy; founding key; the sleeping move in the sense pass
   (read frozen, write own); `packmate` and mark classing by odour; marks by key; slot-walking
   readers rewritten; birth companion writes gone; schema 102. Tests: a pup never alarms at a
   pack hound it never met; a returning lone relative is a packmate; a hound that slept with
   another pack meets its family on the ladder.
2. **KIN-LIFE**: kin by pedigree as known neighbours; no sibling pairing.
3. **READ-OUT**: packs grouped by odour; the census and inspector show each hound's odour.
4. **LEAN**: lean parents warn grown young off kills (its knobs: the lean reserve line, the
   warning display).

Each step replaces the old path in the same merge. Step 1 carries most of the risk: it touches
every reader in the table in section 1.
