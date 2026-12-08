//! **VH-TACTICS: a Veilhound pack that tests, cuts off, encircles, harries and gives up**
//! (`design/behaviour-ai-2026-10-11.md` package 5: §2.1, §2.2, §4, §11.2, §11.4–§11.6; the
//! brief `design/handoffs/vh-tactics-2026-10-12.md`).
//!
//! A child of [`crate::pack`]: it reuses the pack's walking, routing and strike-approach rules
//! (`route_go`, `route_step`, `close_in`, `way_home`). [`crate::pack::steer`] always runs
//! [`tactic`] (BONDS stage 1 removed the old pack tactic and its switch).
//!
//! # What a hound reads (§2.1, §11.2)
//!
//! Its own body (pose, size, wound, reserve, stamina), its own percept record (prey, kin and
//! threat tracks with what sight saw of them, the carcasses it scanned, the scent), the calls
//! it heard ([`crate::calls`]), its den (a home place it always knows), the ground under it as
//! its marks read ([`crate::marks::Ground`]; BONDS stage 1) and its own tactical memory
//! ([`Hound`]). Never another
//! body's record or hunger, a packmate it does not sense, a true position, the pack's target
//! or feast. What it sees of a sensed body is read off the track (size, lame, posture,
//! heading, moving) or, for a visible act, off that body only while a sight track of it is
//! fresh: a kick wound up or recovering ([`observe_kicks`]).
//!
//! # The intent layer (§2.2, §4.2)
//!
//! Each controller sample a hungry hound weighs the Veilhound menu's intents
//! ([`crate::intent::VEILHOUND`]) from its scene and holds one with the shared rule
//! ([`crate::intent::arbitrate`]: `hold_s`, then `switch_margin` on probabilities at the
//! lineage's temperature). Its proposal (the best before the hold) and its held intent go to
//! the intent record ([`HoundTeach`]): these are the brains' teachers later.
//! - **search** (nothing to hunt): a hunt cue it heard, a regroup howl, the scent, the nearest
//!   packmate it sees, the patrol;
//! - **stalk** (a lone prey not yet taken): close under the stalk's quiet until the rush;
//! - **test** (a group, nobody taken yet): approach openly to `test_m`, watch, a short rush,
//!   then commit to the best of the group or break off (§4.3: the test is where the choice is
//!   made);
//! - **drive**, **cut_off**, **intercept**, **encircle**, **harry** (committed): scored and
//!   held;
//! - **give_up**: the value fell under `give_up_value`, or its wound, stamina or time without
//!   progress passed a knob: break off, shun it, howl, go home or walk off and rest;
//! - **feed**, **rest**, **den**: a carcass it knows, the rhythm, the den walk. SCENT-CARRION:
//!   off a hunt with no carcass in its scan, the carrion it smells is walked up as a carcass
//!   it knows is walked to — before a new hunt ([`carrion_trail`]).
//!
//! # Target value (§4.3)
//!
//! `value = meat × p_kill − chase cost − risk`, all from what the hound senses ([`assess`]).
//! Bookkeeping (the pack's target, feast and chase events, the census) is written for the
//! readouts and read by no rule here ([`bookkeep_start`], [`bookkeep_end`]).

use std::f64::consts::{FRAC_PI_2, PI};

use serde::{Deserialize, Serialize};

use super::*;
use crate::intent::{Subject, VEILHOUND};
use crate::perception::{SIGHT, posture};

// ------------------------------------------------------------------ knobs

/// **The Veilhound's tactics** ([`crate::Pack::tactics`]). Value is in meals of the hound's
/// own size (a prey of its own length is 1). Placeholders, untuned: the topic-8 target (a
/// rare feast) is reached by turning them, not asserted.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tactics {
    /// **Foreign ground** (BONDS stage 1, [`crate::marks::Ground::is_foreign`]): a chase's
    /// value carries this cost, meals, while the hound stands on ground freshly marked by
    /// others and not by its own. It replaced the old territory rule, which read every den.
    pub foreign_ground_risk: f64,
    /// **Meat**: a prey of length `l` is worth `(l / own length)^meat_exp` (mass goes as
    /// length cubed).
    pub meat_exp: f64,
    /// **Meat by mass** (VH-FIX): on, a prey is worth the organic matter its lineage carries
    /// at the length the hound sees (the lineage's `body_max × (length / adult length)³`) over
    /// the hound's own body — the same unit as its gut room. Off: `meat_exp` on lengths. A
    /// switch.
    pub meat_by_mass: bool,
    /// **Usable meals** (VH-FIX): on, the meat counted is at most what the hounds at hand can
    /// eat before the carcass is gone ([`Me::usable`] × the hounds): their gut room now plus
    /// what the gut takes over `carcass_keep_s`, bounded by what their reserves and upkeep
    /// can absorb. A carcass bigger than that is worth no more than that. A switch.
    pub usable_meals: bool,
    /// ...the time a kill stays worth returning to, as a hound judges it, seconds (about the
    /// carrion's e-folding time: 1 / `flora.carrion_decomposition`).
    pub carcass_keep_s: f64,
    /// **Chase cost**: value spent per metre between the hound and the prey.
    pub chase_cost_per_m: f64,
    /// **`p_kill`**, one hound's chance on a grown, sound, alert prey of its own length with
    /// no factor applied, 0..1. The factors below (each "×") multiply its odds, `p / (1 − p)`,
    /// so none saturates at certainty.
    pub p_one: f64,
    /// ...× `(own length / prey length)^size_exp`: a bigger body is harder to pull down.
    pub size_exp: f64,
    /// A body shorter than this share of its lineage's adult length looks young.
    pub young_length_fraction: f64,
    /// ...× `(1 + young_gain × (1 − length / adult length))`: the younger, the easier.
    pub young_gain: f64,
    /// ...× `(1 + lame_gain)` for a body it sees limp.
    pub lame_gain: f64,
    /// ...× `(1 + isolation_gain × min(d, isolation_m) / isolation_m)`, d the distance from
    /// the prey to the nearest grown body of its lineage the hound senses (none: the full
    /// gain). Metres, factor.
    pub isolation_m: f64,
    pub isolation_gain: f64,
    /// ...× `(1 + resting_gain)` for a body it sees lying or asleep.
    pub resting_gain: f64,
    /// ...× `(1 + fleeing_gain)` for a body it sees running away from it.
    pub fleeing_gain: f64,
    /// Grown bodies of the prey's lineage within this of it guard it, metres.
    pub guard_m: f64,
    /// ...each guard: × `adult_factor` (numbers), counting at most `adults_max`.
    pub adult_factor: f64,
    pub adults_max: u32,
    /// ...each grown body (guards and the prey itself) it sees facing a hound within
    /// `facing_deg`: × `facing_factor`.
    pub facing_factor: f64,
    pub facing_deg: f64,
    /// ...each guard in guard stance: × `guard_factor`. No lineage shows a guard stance yet
    /// (LS-DEFEND gives the loftstrider one): reads none until then.
    pub guard_factor: f64,
    /// **Risk**: a grown body at least this many times the hound's length kicks (a hoofed
    /// adult; a calf or a grazer does not).
    pub kicker_length_ratio: f64,
    /// ...each kicker (the prey and its guards) is worth this many expected kicks, × `(1 +
    /// kick_facing_gain)` facing a hound, × `(1 + kick_guard_gain)` in guard stance, and none
    /// while it recovers from a kick the hound saw ([`Tactics::kick_recovery_s`]).
    pub kick_chance: f64,
    pub kick_facing_gain: f64,
    pub kick_guard_gain: f64,
    /// ...an expected kick costs this much value, × `(1 + own wound)`, × `(1 − hunger_relief
    /// × hunger)` (hunger is 1 − its reserve fraction): a starving hound risks more.
    pub wound_cost: f64,
    pub hunger_relief: f64,
    /// A kicker's reach as a hound judges it, as a share of the kicker's length.
    pub kick_reach_fraction: f64,
    /// A kick it saw counts for this long (it keeps farther off that body), seconds.
    pub kick_memory_s: f64,
    /// ...and the kicker is taken as recovering for this long after it (no kick expected),
    /// seconds. Only a kick the hound saw (or felt land on itself: [`felt_kick`]); otherwise
    /// unknown.
    pub kick_recovery_s: f64,
    /// **VH-FEED-KICK: keep clear of a kicker** ([`keep_clear`]). On: a grown hound that senses
    /// a kicker it saw kick (or felt kick it) within `kick_memory_s`, or sees in guard stance,
    /// nearer than `clear_lengths` of that kicker's lengths where it senses it, or last sensed
    /// it within its subject's expiry (`intent.subject_lost_s`, or `kick_memory_s` of a kick from
    /// it; [`remembers`]: walking away puts the kicker
    /// behind it, out of sight; [`note_kickers`]), walks straight away from it before anything else — eating, resting, the walk home, a give-up's rest — unless the
    /// kicker is of the lineage it is hunting (the chase's own `dc` rule meets those). A carcass
    /// within that distance of such a kicker is weighed as the hunt weighs a kick
    /// ([`weigh_carcass`]): not worth it, the hound gives it up as a hunt is given up
    /// ([`give_up_carcass`]: shunned for `shun_s`, a rest off for `rest_s`; in an emergency it
    /// waits off it); worth it, it goes, not kept clear of those kickers. Off: as
    /// before (a hound fed, rested and walked home through a guarding mother's kicks). A switch.
    pub keep_clear: bool,
    /// ...the distance it keeps, in the kicker's lengths as it sees them (centre to centre).
    pub clear_lengths: f64,
    /// **Commitment**: a chase starts on a value of at least this.
    pub commit_value: f64,
    /// ...a group (a prey with another of its lineage within `group_m`) is tested first when
    /// its best member is worth at least `test_floor` (below `commit_value`: the test learns
    /// what the group does). Metres, value.
    pub group_m: f64,
    pub test_floor: f64,
    /// **The test**: approach openly to `test_m` of the group's best, watch for
    /// `test_watch_s`, rush for `test_rush_s`; then commit to the best of the group or break
    /// off. Metres, seconds.
    pub test_m: f64,
    pub test_watch_s: f64,
    pub test_rush_s: f64,
    /// A commitment holds its target this long; after it, another prey worth `switch_ratio`
    /// times the target may take the hunt. Seconds, ratio.
    pub commit_s: f64,
    pub switch_ratio: f64,
    /// **Give up**: the value under this; the hound's wound at or over `give_up_wound`; its
    /// stamina spent to `give_up_spent` (1: winded); or `give_up_stall_s` without closing by
    /// `progress_m` or wounding the target. A test's approach that has not closed by
    /// `progress_m` in `give_up_stall_s` is broken off (VH-STILL-2). Value, wound, stamina,
    /// seconds, metres.
    pub give_up_value: f64,
    pub give_up_wound: f64,
    pub give_up_spent: f64,
    pub give_up_stall_s: f64,
    pub progress_m: f64,
    /// A body given up on (or a group broken off), or a carcass given up to a kicker
    /// (VH-FEED-KICK, [`give_up_carcass`]), is not taken again for this, seconds.
    pub shun_s: f64,
    /// After giving up (a hunt, or a carcass to a kicker) it goes home, or walks `retreat_m` off
    /// the kicker that hurt it or the nearest it senses (HOUND-WOUND, [`retreat_from`]; with
    /// none, the point it gave up at) and rests, for `rest_s` before it hunts again. Seconds,
    /// metres.
    pub rest_s: f64,
    pub retreat_m: f64,
    /// **HOUND-WOUND, lying up** (Wrysk 2026-10-15, "yeah lets do B"): a hound whose own wound
    /// reaches `lie_up_wound` starts no hunt (no test, no commitment, no hunt cue taken up, no
    /// switch) on any prey until it has healed under `hunt_again_wound`; between the two it
    /// stays as it was (hysteresis). A test in hand is broken off; a committed chase runs on
    /// under the give-up rule. It still feeds, rests, walks home and provisions; hungry, it
    /// walks to a regroup howl it heard (the pack at a kill), else walks off the kicker and lies
    /// up ([`lie_up`]). `lie_up_wound` 1: off. Wound (0..1), both.
    pub lie_up_wound: f64,
    pub hunt_again_wound: f64,
    /// **VH-MEND, hunger gets it up** (Wrysk 2026-10-28, "yeah go ahead with C"): a hound lying
    /// up whose emergency latch ([`crate::Animal::emergency`]) stays on for this long without
    /// intake gets up despite the wound: it tests and commits again, and its own wound
    /// (`give_up_wound`) no longer breaks its chase; every other hunt term (value, the kick
    /// risk its wound raises, hunger relief) stands. Before desperation, only a meal that
    /// builds its reserve resets the clock (VH-CLOCK, `clock_reset_reserve`). Once desperate,
    /// it stays so through intake until the emergency latch goes off, clearing desperation and
    /// the clock; the lie-up rule then applies again.
    /// Seconds (infinite: never becomes desperate).
    pub desperate_s: f64,
    /// **VH-CLOCK, only a meal that builds reserve resets the clock** (Wrysk 2026-10-29, "you
    /// can do A i guess"): before desperation the starving clock restarts only once the
    /// hound's reserve has risen this share of its full reserve above the lowest it has been
    /// since the clock started. Scraps that upkeep burns before they reach the reserve, and a
    /// reserve jittering at zero, leave the clock running. Fraction of the reserve (0..1).
    pub clock_reset_reserve: f64,
    /// **Encircle** (Escobedo et al. 2014): approach to `dc` (a kicker's reach as judged plus
    /// `dc_margin_m`), and inside `da = da_factor × dc` of the target move away from the
    /// packmates and grown kin there. `dc` × `dc_lame_factor` for a lame target, + `dc_kick_m`
    /// after a kick seen from it. Metres, factors.
    pub dc_margin_m: f64,
    pub da_factor: f64,
    pub dc_lame_factor: f64,
    pub dc_kick_m: f64,
    /// ...the approach force reaches full pace `approach_band_m` off `dc` (bounded approach).
    pub approach_band_m: f64,
    /// ...the repulsion's strength, `repel_gain × dc / max(distance, repel_floor × dc)` from
    /// each body (the floor keeps it finite for bodies on top of each other). Factor, × dc.
    pub repel_gain: f64,
    pub repel_floor: f64,
    /// ...and a tangential bias by the hound's approach side, `side_bias × (1 − r / dc)` for
    /// each repelling body nearer than `dc` (a stable per-hound tie-break, so symmetric hounds
    /// part; it fades once they stand apart, so a settled ring does not circle).
    pub side_bias: f64,
    /// ...under this pace (a share of full pace) a hound on the ring stands, facing the
    /// target.
    pub still_pace: f64,
    /// A walk to a point (the test's stand, the cut-off point) has arrived within this,
    /// metres.
    pub arrive_m: f64,
    /// A moving body seen heading within this of straight away from the hound is running
    /// away (`fleeing_gain`), degrees.
    pub flee_deg: f64,
    /// **Cut off**: the point between the target and its nearest grown kin, this share of the
    /// way along the safe part of the line, 0..1; a packmate within `cut_taken_m` of it holds
    /// it already. Fraction, metres.
    pub cut_fraction: f64,
    pub cut_taken_m: f64,
    /// **Intercept**: lead at most `lead_max_s`; a lead that terrain blocks is halved down to
    /// `lead_min_s`, then the interception fails. Seconds.
    pub lead_max_s: f64,
    pub lead_min_s: f64,
    /// ...worth taking when straight pursuit lags: the target crossing the hound's line at
    /// more than `intercept_cross_deg`, or running at `intercept_pace_ratio` of the hound's
    /// sprint or faster. Degrees, ratio.
    pub intercept_cross_deg: f64,
    pub intercept_pace_ratio: f64,
    /// **Harry**: dart in when the target faces another hound within `harry_face_deg`, or
    /// recovers from a kick the hound saw; out again after `harry_s`; only with at least
    /// `harry_hounds` hounds (itself included) within `da` of it. Degrees, seconds, hounds.
    pub harry_face_deg: f64,
    pub harry_s: f64,
    pub harry_hounds: u32,
    /// A packmate it sees moving within `role_heading_deg` of straight at the target, nearer
    /// than it, is driving it (a role read from its movement). Degrees.
    pub role_heading_deg: f64,
    /// **The committed intents' scores** (logits at the lineage's intent temperature): each
    /// option's base, `drive_bonus` per sign the target is driveable (running, young, lame,
    /// isolated), `cut_bonus` per reason to cut off (young or running to adults, a packmate
    /// driving), and `role_damp` off an option a packmate already takes.
    pub w_drive: f64,
    pub drive_bonus: f64,
    pub w_cut_off: f64,
    pub cut_bonus: f64,
    pub w_intercept: f64,
    pub w_encircle: f64,
    pub w_harry: f64,
    pub role_damp: f64,
    /// **Calls** (§2.1, §11.2). Who heeds: a hungry hound with no target heeds a hunt cue
    /// (`heed_cue`) and a regroup howl (`heed_howl`). Switches.
    pub heed_cue: bool,
    pub heed_howl: bool,
    /// ...a hearer adopts the caller's quarry only with its own track on it and the caller in
    /// sight within `cue_caller_m` of where the cue came from, heading at it within
    /// `cue_heading_deg`. Metres, degrees.
    pub cue_caller_m: f64,
    pub cue_heading_deg: f64,
    /// ...it remembers where a regroup howl came from for this long, seconds; a howl from
    /// within `follow_m` of it is not worth walking to, metres.
    pub howl_keep_s: f64,
    pub follow_m: f64,
    /// ...a hungry hound at its den howls at most this often, seconds (0: never).
    pub den_howl_s: f64,
    /// **Strikes** (§11.4): a young body in the capsule whose one-hound `p_kill` is at least
    /// this may be struck in place of the target (an explicit substitution).
    pub substitute_p_kill: f64,
    /// **Strike timing** (VH-FIX): with the target in its capsule, a hound strikes only when
    /// the lunge it would start now lands on the target as it senses it moving (its sighting
    /// carried on at its velocity estimate over the track's age, the windup and the lunge);
    /// else it holds the strike and keeps closing. Off: it strikes whatever is in the capsule
    /// at once (a body fleeing at the lunge's own pace is then never hit). A switch.
    pub time_strikes: bool,
    /// **Closing on a moving target** (VH-FIX): the last metres' approach ([`close_in`]) adds
    /// the target's pace away from the hound, from its own velocity estimate, so it closes to
    /// its stand on a fleeing body instead of trailing it where the approach's slowing matches
    /// the body's pace. Off: the plain approach. A switch.
    pub lead_close: bool,
    /// A carcass within this of where its target was last sensed, when the target is gone
    /// from its senses, is its kill. Metres.
    pub kill_site_m: f64,
    /// **BONDS-STAY, the den hold near term** (Wrysk 2026-12-05: "she stays and is fed like
    /// wolves do"; PIT-2's `Pack::whelp_at_den`, [`crate::pack::holds_den`]): a carrier whose
    /// gestation has this share or less of its length left holds its den — hungry, it does not
    /// leave to hunt or patrol, only in its emergency — and relies on its packmates to feed it
    /// ([`crate::pack::provision`]), as a mother with young under the travel age does. 0..1
    /// (0: no carrier holds; 1: the whole gestation). Fraction of the gestation.
    pub hold_term_share: f64,
    /// **BONDS P4, the meeting ladder** ([`meeting`]): a grown hound that senses a grown
    /// Veilhound not of its pack by odour (a neighbour or a stranger)
    /// within this starts a meeting with the nearest. Metres.
    pub meet_m: f64,
    /// ...it displays (stands facing it; a regroup howl as it starts) for this long before it
    /// may strike one facing it or chase one out of touch; one it sees breaking off (turned
    /// away from it) ends the display there and is chased at once (BONDS-CHASE, Wrysk
    /// 2026-12-06). Seconds.
    pub display_s: f64,
    /// ...at every step it yields (breaks off home and writes the other as a rival it lost to)
    /// while its resolve is under this × the other side's apparent strength
    /// (`resolve_ally`, + `resolve_old` for an old one, per grown opponent it senses, × that
    /// one's length over its own). Ratio.
    pub yield_ratio: f64,
    /// ...one that does not yield chases the other, anywhere (BONDS-RESOLVE, Wrysk
    /// 2026-12-05: "chase anywhere up to the limit like wolves do"), no farther than this from
    /// where the chase began, and strikes it in touch. Metres.
    pub chase_max_m: f64,
    /// **BONDS-CHASE, the chase's pace** (Wrysk 2026-12-06): a fraction between the body's
    /// cruise (0) and its sprint (1, [`crate::gait::sprint_forward`]; held as the sprint gate
    /// allows) at which it runs at the other in the chase. A placeholder: the higher, the more
    /// dangerous the chase (at 0 an unhurt hound breaking off at its sprint is not caught).
    /// Fraction.
    pub chase_speed: f64,
    /// **Resolve** (BONDS-RESOLVE, Wrysk 2026-12-05: "follow the wolves": numbers and old
    /// hounds decide, own ground does not), added: its den within 2 × `den_radius_m`, its own
    /// dependent young sensed, and `resolve_ally` for itself and per grown packmate sensed
    /// (`resolve_ally` + `resolve_old` for an old one; a packmate's × its length over the
    /// hound's own, as an opponent's: BONDS-BATCH3, Wrysk 2026-12-06). Resolve.
    pub resolve_den: f64,
    pub resolve_young: f64,
    /// ...**its mouth on the meat** (BONDS-RIVAL-MEAT, Wrysk 2026-12-06: "1, mouth on the meat
    /// adds resolve"): added while its mouth is on the meat ([`crate::hunt::mouth_at_meat`]: a
    /// usable carcass under its mouth from where it stands, facing it; eating now or not:
    /// BONDS-RIVAL-MEAT2). Unlike the den, it shows: it
    /// also counts on the other side for an opponent that sees it so (sight among the senses
    /// that last detected it), so whoever is back on the meat first holds it. Resolve.
    pub resolve_meat: f64,
    pub resolve_ally: f64,
    /// ...an **old** grown hound (itself, a packmate or an opponent: its age, read as
    /// [`old_hound`] does, at or past `old_age` × its lineage's `independence_age_s`) counts
    /// this much more than `resolve_ally` on its side. Resolve.
    pub resolve_old: f64,
    /// ...the age at which a grown hound is old, in multiples of `independence_age_s`.
    pub old_age: f64,
    /// ...× 0.5^(its own wound / this): a wounded hound yields sooner. Wound.
    pub resolve_wound_half: f64,
    /// ...× (1 + this) against a rival it beat, × (1 − this) against one it lost to (its own
    /// rival slot), so the same two settle at display next time. Fraction.
    pub rival_factor: f64,
    /// **BONDS-RIVAL, the rival kept through a short loss of the senses** (Wrysk 2026-12-06:
    /// "the meeting goes on until one side yields, the loser leaves and the winner eats"): a
    /// hound in a meeting it has not yielded that no longer senses its rival (turned away, the
    /// rival behind it) keeps the meeting this long from the tick it last sensed it, turning to
    /// face where it last sensed it ([`Meeting::seen`]); sensed again, the meeting goes on.
    /// Past it, the meeting ends as before. 0: it ends at once. A placeholder. Seconds.
    pub rival_keep_s: f64,
    /// **BONDS-RIVAL-MEAT3, a hound that yielded keeps off** (what yielding means; the parent's
    /// rule on Wrysk's standing go, 2026-12-06): for this long from its yield
    /// ([`Meeting::keep_off`]) it does not come within `meet_m` of the one it yielded to while
    /// it senses it: inside, it breaks off again (at its sprint); within a body length beyond,
    /// it stands facing it; farther, it does as it would. Its real need (its reserve, less what
    /// it holds back, under `border_cross_reserve` of its cap) ends it early. 0: it may come
    /// straight back. A placeholder. Seconds.
    pub yield_keep_off_s: f64,
    /// **VH-POINTS, a hound keeps off more than one rival** (the parent's rule on Wrysk's
    /// standing go, 2026-12-07): the most yield records it holds at once ([`Meeting::kept`]),
    /// each kept off as [`Tactics::yield_keep_off_s`] says and ending by its own clock; a new
    /// yield with this many held drops the oldest. Read as at least 1 and at most
    /// [`KEEP_OFF_CAP`] (1: the latest yield only, as before). A placeholder. Records.
    pub keep_off_max: u32,
    /// **BONDS-CARRIER, packmates feed a carrier** (Wrysk 2026-12-04: "packmates should feed
    /// the carrier"; [`crate::pack::provision`]): a grown packmate carrying a litter at the den
    /// that is hungry ([`crate::pack::hungry`]) takes from a giver home there by the paths,
    /// floors and ration that feed a wounded packmate, after the begging pups and (BONDS-STAY,
    /// Wrysk 2026-12-05, "1, pups then the mother then wounded") before the wounded. Off: only
    /// pups and the wounded are fed. A switch, read on the giver's lineage.
    pub feed_carrier: bool,
    /// **BONDS-GORGE, a well-stocked hound rests** (Wrysk 2026-12-05: "gorge then rest like
    /// wolves do"; [`crate::pack::searches`]): a hound whose appetite is open
    /// ([`crate::pack::hungry`]: its stomach) gets up to look for food — stays up or wakes out
    /// of its hours ([`crate::pack::wants_rest`]) and patrols ([`search`]) — only while its
    /// reserve, less what it holds back ([`crate::step::hunger`]), is under this share of its
    /// cap. At or above it, it rests on an empty stomach. Its appetite still decides whether
    /// it eats. 1: any reserve short of full gets it up; 0: only its emergency. Fraction.
    pub search_reserve: f64,
    /// **BONDS-BATCH2, the patrol keeps off foreign ground** (Wrysk 2026-12-05: "1, keep off
    /// unless in real need like wolves do"; [`keeps_off`]): a searching hound standing on ground
    /// another pack marked fresh ([`crate::pack::foreign_to`]) turns back and patrols elsewhere
    /// while its reserve, less what it holds back ([`crate::step::hunger`]), is at or above this
    /// share of its cap; under it, it crosses. 0: it never crosses; 1: it crosses unless its
    /// reserve is full. VH-POINTS: a walk to its pack's howl or cue keeps off the same way
    /// ([`call_walk_keeps_off`]), except toward its own den or dependent young. Fraction.
    pub border_cross_reserve: f64,
    /// **BONDS-ODOUR, lean parents cut grown young off kills** (Wrysk 2026-12-06, decided:
    /// "in lean times parents cut their grown young off kills"; [`lean_warning`]): a parent at
    /// a kill whose reserve, less what it holds back ([`crate::step::hunger`]), is under this
    /// share of its cap warns off a grown young of its own by display, never a strike. 0: never
    /// lean. Fraction.
    pub lean_reserve: f64,
    /// ...a grown young of its own (by the pedigree) within this of it is warned off. Metres.
    pub lean_warn_m: f64,
    /// ...a warned young keeps off, standing clear of the parent by more than `lean_warn_m`,
    /// for this long after the last warning it saw ([`warned_off`]). It stays of the pack.
    /// Seconds.
    pub lean_warn_hold_s: f64,
}

impl Default for Tactics {
    fn default() -> Tactics {
        Tactics::VEILHOUND
    }
}

impl Tactics {
    /// The Veilhound's, on (Wrysk's decided behaviour, §0 rows 1, 6 and 8). Placeholders:
    /// - value: meat as mass (cube of length); a metre of chase costs a fiftieth of a meal;
    ///   one hound's chance on an alert, sound adult of its size a quarter, halved again by a
    ///   loftstrider's length (squared);
    /// - the young (under 0.8 of the adult length), the lame, the isolated (6 m from a grown
    ///   kin), the resting and the fleeing raise it; each guard within 6 m takes 0.4 off,
    ///   each grown body facing the pack half (MacNulty et al. 2007; Mech 1970);
    /// - a grown body 1.2 × the hound's length kicks: 0.3 expected kicks, doubled facing a
    ///   hound, at half a meal each (topic 6: three kicks kill);
    /// - VH-FEED-KICK: it keeps two of a kicker's lengths from one that guards or kicked
    ///   within the kick memory (on a hunt, one not of the hunted lineage; centre to centre:
    ///   past a hoof's reach from the front of a body that long, about where a defending
    ///   ungulate's short charge ends);
    /// - groups are tested from 5 m, 3 s watching, a 3 s rush; chases held 30 s; give up at a
    ///   wound of a third, winded, or 20 s without progress; shun 2 min; rest a minute;
    /// - encircle beyond a kick's reach (0.6 of the kicker's length) plus 0.5 m, repulsion
    ///   inside 1.5 × that (Escobedo et al. 2014: `da = 1.5 dc`).
    pub const VEILHOUND: Tactics = Tactics {
        foreign_ground_risk: 0.5,
        meat_exp: 3.0,
        meat_by_mass: true,
        usable_meals: true,
        carcass_keep_s: 3600.0,
        chase_cost_per_m: 0.02,
        p_one: 0.25,
        size_exp: 2.0,
        young_length_fraction: 0.8,
        young_gain: 3.0,
        lame_gain: 2.0,
        isolation_m: 6.0,
        isolation_gain: 1.0,
        resting_gain: 1.0,
        fleeing_gain: 1.0,
        guard_m: 6.0,
        adult_factor: 0.6,
        adults_max: 4,
        facing_factor: 0.5,
        facing_deg: 45.0,
        guard_factor: 0.5,
        kicker_length_ratio: 1.2,
        kick_chance: 0.3,
        kick_facing_gain: 1.0,
        kick_guard_gain: 1.0,
        wound_cost: 0.5,
        hunger_relief: 0.5,
        kick_reach_fraction: 0.6,
        kick_memory_s: 30.0,
        kick_recovery_s: 2.5,
        keep_clear: true,
        clear_lengths: 2.0,
        commit_value: 0.0,
        group_m: 6.0,
        test_floor: -1.0,
        test_m: 5.0,
        test_watch_s: 3.0,
        test_rush_s: 3.0,
        commit_s: 30.0,
        switch_ratio: 1.5,
        give_up_value: 0.0,
        give_up_wound: 0.34,
        give_up_spent: 1.0,
        give_up_stall_s: 20.0,
        progress_m: 0.5,
        shun_s: 120.0,
        rest_s: 60.0,
        retreat_m: 8.0,
        // HOUND-WOUND (placeholders): one grown loftstrider's kick (about 0.35) lays a hound
        // up with room to spare, a glancing one does not; healed under 0.1 (0.5 per half
        // hour) it hunts again: a one-kick hound lies up about a quarter of an hour, a
        // two-kick one about forty minutes.
        lie_up_wound: 0.25,
        hunt_again_wound: 0.1,
        // VH-MEND (placeholder): an hour (half a game day, 12 game hours). The emergency
        // latch goes on at a tenth of its reserve, a game day and a quarter of upkeep lying
        // still, which its healing (one body's worth of reserve per unit of wound) spends in
        // minutes; then its body pays, about 8% a game day, and it starves only weeks of game
        // time later (under a tenth of its grown body). Half a day leaves the pack a rest at
        // the den to bring it food, and it gets up while still near its grown size to hunt.
        desperate_s: 3600.0,
        // VH-CLOCK (placeholder): 1% of the reserve, about a quarter hour of its upkeep lying
        // still (the latch's tenth is a game day and a quarter): a real meal, not a scrap.
        clock_reset_reserve: 0.01,
        dc_margin_m: 0.5,
        da_factor: 1.5,
        dc_lame_factor: 0.7,
        dc_kick_m: 0.5,
        approach_band_m: 1.0,
        repel_gain: 1.0,
        repel_floor: 0.25,
        side_bias: 0.2,
        still_pace: 0.15,
        arrive_m: 0.25,
        flee_deg: 60.0,
        cut_fraction: 0.3,
        cut_taken_m: 1.5,
        lead_max_s: 4.0,
        lead_min_s: 0.25,
        intercept_cross_deg: 45.0,
        intercept_pace_ratio: 0.8,
        harry_face_deg: 45.0,
        harry_s: 1.5,
        harry_hounds: 2,
        role_heading_deg: 30.0,
        w_drive: 1.0,
        drive_bonus: 0.5,
        w_cut_off: 0.8,
        cut_bonus: 0.5,
        w_intercept: 0.8,
        w_encircle: 1.5,
        w_harry: 2.5,
        role_damp: 1.0,
        heed_cue: true,
        heed_howl: true,
        cue_caller_m: 2.0,
        cue_heading_deg: 30.0,
        howl_keep_s: 120.0,
        follow_m: 3.0,
        den_howl_s: 300.0,
        substitute_p_kill: 0.5,
        time_strikes: true,
        lead_close: true,
        kill_site_m: 2.0,
        // BONDS-STAY (a placeholder): the last third of the gestation, about the last three of
        // a wolf's nine weeks, when the mother keeps to the den while the others bring food.
        hold_term_share: 1.0 / 3.0,
        // BONDS P4 (placeholders, the bond plan's §6): a meeting from 8 m, ten seconds of
        // display, a yield under 0.8 of the other side, a chase of at most 15 m; own young
        // count a whole unit, the den and each grown hound half; resolve halves at a wound of
        // a half; a rival met before moves it by half. BONDS-RESOLVE (placeholders): in 121
        // Yellowstone encounters an extra old wolf (6+ years) raised the odds of winning about
        // as much as an extra wolf (x2.5 against x2.4), so an old hound counts as two
        // (`resolve_old` = `resolve_ally`); old from 4 x the age of independence, 80 days of
        // the shipped clocks' 120-day median life (its last third).
        meet_m: 8.0,
        display_s: 10.0,
        yield_ratio: 0.8,
        chase_max_m: 15.0,
        // BONDS-CHASE (a placeholder): the chase at cruise, as before.
        chase_speed: 0.0,
        resolve_den: 0.5,
        resolve_young: 1.0,
        // BONDS-RIVAL-MEAT (a placeholder; wolves respect a wolf in possession of food, but a
        // larger pack takes a carcass): as the den, half a grown hound. A lone unhurt feeder
        // then reads 0.5 + 0.5 = 1 against one equal arrival's 0.5, and the arrival reads
        // 0.5 under 0.8 x (0.5 + 0.5) = 0.8 and yields at the display; two arrivals read
        // 1.0, not under 0.8 x 1, so numbers still decide.
        resolve_meat: 0.5,
        resolve_ally: 0.5,
        resolve_old: 0.5,
        old_age: 4.0,
        resolve_wound_half: 0.5,
        rival_factor: 0.5,
        // BONDS-RIVAL (a placeholder): a few seconds, time for a standing hound to turn about
        // and look again; short enough that a rival truly gone is let go.
        rival_keep_s: 3.0,
        // BONDS-RIVAL-MEAT3 (a placeholder): a minute, long enough that the winner of a carcass
        // gets a real feed before a hungry loser tries again, not so long that it gives the meat up.
        yield_keep_off_s: 60.0,
        // VH-POINTS (a placeholder): a hound seldom loses to more than a few hounds inside one
        // keep-off minute; four covers a neighbouring pack's grown members.
        keep_off_max: 4,
        // BONDS-CARRIER: packmates feed a hungry carrier at the den.
        feed_carrier: true,
        // BONDS-GORGE (placeholder): a day's awake basal upkeep is about 1.4 of a grown
        // hound's reserve cap (`maintenance_per_s` x 7200 s / `reserve_cap`), so no line keeps
        // a day in hand; 0.7 gets it up with about 60 world minutes of awake upkeep left, some
        // seven times the old 10 % emergency point.
        search_reserve: 0.7,
        // BONDS-BATCH2 (placeholder): real need, well under the search line and three times the
        // old 10 % emergency point.
        border_cross_reserve: 0.3,
        // BONDS-ODOUR (placeholders): lean above the border line (0.3, real need), so a parent
        // keeps a kill from its grown young before it would cross into another pack's ground;
        // two body lengths of a grown hound for the warning; the hold about one display and a
        // meal's first bites, so the young is warned again if the parent is still lean.
        lean_reserve: 0.4,
        lean_warn_m: 2.0,
        lean_warn_hold_s: 20.0,
    };
}

// ------------------------------------------------------------------ memory

/// Where a test stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestPhase {
    #[default]
    None,
    /// Walking openly to `test_m` of the group.
    Approach,
    /// Standing, watching.
    Watch,
    /// The short rush at the group.
    Rush,
}

/// **A hound's tactical memory** (§11.5). Saved with the world: a load continues a hunt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hound {
    /// The body it hunts; committed: a chase, else a test or a stalk.
    pub target: Option<u64>,
    pub committed: bool,
    /// The tick it took the target, and the tick its commitment expires.
    pub since_tick: u64,
    pub until_tick: u64,
    /// The test's phase and the tick that phase began.
    pub test: TestPhase,
    pub phase_tick: u64,
    /// Its own progress: its nearest distance to the target so far and the last tick it
    /// closed by `progress_m` or saw the target's wound rise (it limps).
    pub best_m: f64,
    pub progress_tick: u64,
    /// The target's last two sightings, for its velocity: `[x, z]` and tick; and the estimate.
    pub last: [f64; 2],
    pub last_tick: u64,
    pub vel: [f64; 2],
    /// Bodies it shuns, each until a tick (`(0, 0)`: empty).
    pub shunned: [(u64, u64); 4],
    /// Kicks it saw: `(kicker, tick)`.
    pub kicks: [Option<(u64, u64)>; 3],
    /// The tick it last gave a hunt up (0: never), and the point it walks off from.
    pub gave_up_tick: u64,
    pub gave_up_at: [f64; 2],
    /// A carcass it knows of, its kill or one it fed at: the dead body's remains id
    /// ([`crate::Remains::id`]; REMAINS). Saved under a new name: an older save's carcass face
    /// is a field removed, ignored.
    #[serde(default, rename = "carcass_id")]
    pub carcass: Option<u64>,
    /// Where the last regroup howl it heard came from, and when (`tick` 0: none).
    pub howl: [f64; 2],
    pub howl_tick: u64,
    /// The tick it last howled at its den, and last darted in (harry).
    pub den_howl_tick: u64,
    pub dart_tick: u64,
    /// The target was seen lame at its last sighting (its wound rising is progress).
    pub saw_lame: bool,
    /// Its own hold over the chase's intents (§2.2): the held intent's menu index, the tick
    /// its hold began and the target it was held on.
    pub held: u8,
    pub held_since: u64,
    pub held_on: Option<u64>,
    /// **The carrion trail** (SCENT-CARRION, [`carrion_trail`]): the tick its current trail
    /// began and the tick of its last sample on it (`[0, 0]`: none). Saved by name: its
    /// give-up clock runs on through a load as in the running world (LOAD-EQUAL).
    #[serde(default)]
    pub trail: [u64; 2],
    /// **BONDS-PATROL, the spent trail** ([`carrion_trail`]): it gave a carrion trail up and
    /// has smelled carrion ever since, so the scent it smells is the one it gave up; cleared
    /// the first sample it smells none. Saved by name.
    #[serde(default)]
    pub trail_spent: bool,
    /// **VH-MEND, the starving clock** ([`Tactics::desperate_s`]): the tick its emergency
    /// latch started running (0: clock reset). A meal that builds reserve resets it before
    /// desperation only; the latch going off always resets it.
    /// Saved by name; a world saved before it loads with no clock running.
    #[serde(default)]
    pub starving_tick: u64,
    /// **VH-CLOCK:** the lowest reserve since the clock last started (None: none sampled), so
    /// only a rise of `clock_reset_reserve` over it resets the clock. Older saves start
    /// without one (the next sample sets it).
    #[serde(default)]
    pub starving_floor: Option<f64>,
    /// **VH-MEND:** the starving clock expired; stays desperate through intake until the
    /// emergency latch goes off. Older saves start without this latch set.
    #[serde(default)]
    pub desperate: bool,
    /// **Its feast** (BONDS stage 1, the bookkeeping the pack record held): the kill it last
    /// ate at, by remains id, and the carrion it ate there since; a readout for the census
    /// ([`crate::PackEvent::FeastEnd`]), read by no rule. By name.
    #[serde(default)]
    pub feast: Option<u64>,
    #[serde(default)]
    pub feast_eaten: f64,
    /// **Its meeting** (BONDS P4, [`meeting`]): the grown non-packmate it faces and the step
    /// it stands at. By name; a save without it reads no meeting.
    #[serde(default)]
    pub meet: Meeting,
    /// **BONDS-PUPFLEE, the stranger a pup sensed** ([`pup_alarmed`]): the last tick this
    /// dependent pup sensed a grown Veilhound not of its pack (0: never); it
    /// keeps to its den while that is within `pup_flee_hold_s`. By name; a save without it
    /// reads no stranger.
    #[serde(default)]
    pub stranger_tick: u64,
    /// **BONDS-PUPFOLLOW, the carer a pup trails** ([`pup_trail`]): the grown packmate this
    /// travelling pup follows out from its den (`None`: none), where it last sensed it and the
    /// tick it did. By name; a save without them reads no carer.
    #[serde(default)]
    pub carer: Option<u64>,
    #[serde(default)]
    pub carer_at: [f64; 2],
    #[serde(default)]
    pub carer_tick: u64,
    /// **BONDS-ODOUR, the grown young this lean parent warns off its kill** ([`lean_warning`]),
    /// and the tick it last did (0: never). By name.
    #[serde(default)]
    pub warns: Option<u64>,
    #[serde(default)]
    pub warn_tick: u64,
}

/// The step a hound stands at in a meeting ([`meeting`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetPhase {
    #[default]
    None,
    /// Standing, facing the other.
    Display,
    /// Running at the other, anywhere, within `chase_max_m` of where the chase began.
    Chase,
    /// In touch after the display, the other facing it or caught in the chase: striking it.
    Fight,
    /// Breaking off home.
    Yield,
}

/// **A hound's meeting** (BONDS P4): its own, in its tactical memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meeting {
    /// The one it faces.
    pub rival: Option<u64>,
    pub phase: MeetPhase,
    /// The tick the meeting began (its display's start).
    pub since: u64,
    /// Its chase began (once a meeting), and where.
    pub chased: bool,
    pub chase_from: [f64; 2],
    /// Its fight began (counted once a meeting, however often a chase and a fight alternate).
    pub fought: bool,
    /// Where it last sensed the other.
    pub seen: [f64; 2],
    /// **BONDS-RIVAL:** the tick it last sensed the other ([`Tactics::rival_keep_s`]). By name;
    /// a save without it reads 0 (the hold run out).
    pub seen_tick: u64,
    /// The other was last seen turned away from it (heading within `flee_deg` of straight
    /// away): breaking off.
    pub away: bool,
    /// **BONDS-RIVAL-MEAT3:** the one it last yielded to and the tick it yielded
    /// ([`Tactics::yield_keep_off_s`]); kept when the meeting ends ([`Meeting::over`]), cleared
    /// when the keep-off has run or its real need ends it. By name; a save without it reads none.
    pub keep_off: Option<(u64, u64)>,
    /// **BONDS-RIVAL-LAND:** where it last sensed the one it keeps off ([`Meeting::keep_off`]):
    /// with that one out of its senses it walks on until it is `meet_m` from here. Kept when the
    /// meeting ends, as `keep_off` is. By name; a save without it reads the origin.
    pub keep_off_seen: [f64; 2],
    /// **BONDS-RIVAL-END:** the one its last meeting that it did not yield ended on: while that
    /// one keeps off it by its own yield record ([`Meeting::keep_off`]) it does not open a meeting
    /// with it again. Kept when the meeting ends; cleared once that record is gone. By name; a
    /// save without it reads none.
    pub ran_off: Option<u64>,
    /// **VH-POINTS, its earlier yield records** (the parent's rule on Wrysk's standing go,
    /// 2026-12-07: a hound keeps off more than one rival): the ones it yielded to before the
    /// latest ([`Meeting::keep_off`], [`Meeting::keep_off_seen`]), newest first, each kept off as
    /// the latest is and ending by its own `yield_keep_off_s`; all end at its real need. With
    /// [`Tactics::keep_off_max`] records held, a new yield drops the oldest. Kept when the
    /// meeting ends. By name; a save without it reads none (the latest record is the field it
    /// always was).
    pub keep_off_earlier: [Option<KeepOff>; KEEP_OFF_CAP - 1],
    /// **VH-POINTS, a chase it won** (the parent's rule on Wrysk's standing go, 2026-12-07: a
    /// catch inside a chase does not re-open the assessment): it has chased the other in this
    /// meeting and the other yielded to it in it ([`yielded_in`]). From then on it does not yield
    /// in this meeting: a catch goes to the fight, and the chase ends where it ends. By name; a
    /// save without it reads false.
    pub chase_won: bool,
}

/// **VH-POINTS, the most yield records a hound holds** ([`Tactics::keep_off_max`] is read up
/// to this): the latest in [`Meeting::keep_off`], the rest in [`Meeting::keep_off_earlier`].
pub const KEEP_OFF_CAP: usize = 8;

/// **VH-POINTS, one yield record** ([`Meeting::keep_off_earlier`]): the one it yielded to, the
/// tick it yielded, and where it last sensed that one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeepOff {
    pub rival: u64,
    pub at: u64,
    pub seen: [f64; 2],
}

impl Meeting {
    /// The meeting over: no rival, no phase; what it keeps of its yields ([`Meeting::keep_off`],
    /// [`Meeting::keep_off_earlier`]) carried.
    pub fn over(self) -> Meeting {
        Meeting { keep_off: self.keep_off, keep_off_seen: self.keep_off_seen, keep_off_earlier: self.keep_off_earlier, ran_off: self.ran_off, ..Meeting::default() }
    }

    /// **VEILHOUND-DISPLAY:** it stands at this meeting's display now: a rival named and the
    /// phase [`MeetPhase::Display`] (the reading [`meeting_holds_mouth`] makes of it). A readout
    /// for the presenter ([`crate::FaunaView::displaying`]); no rule reads it.
    pub fn displaying(&self) -> bool {
        self.rival.is_some() && self.phase == MeetPhase::Display
    }

    /// **VH-POINTS:** its yield records, newest first (the latest, then the earlier ones), packed
    /// to the front.
    pub fn kept(&self) -> [Option<KeepOff>; KEEP_OFF_CAP] {
        let latest = self.keep_off.map(|(rival, at)| KeepOff { rival, at, seen: self.keep_off_seen });
        let mut out = [None; KEEP_OFF_CAP];
        for (slot, k) in out.iter_mut().zip(latest.into_iter().chain(self.keep_off_earlier.iter().flatten().copied())) {
            *slot = Some(k);
        }
        out
    }

    /// **VH-POINTS:** the yield records `recs`, newest first, as its own (past [`KEEP_OFF_CAP`]
    /// dropped): the first in [`Meeting::keep_off`], the rest in [`Meeting::keep_off_earlier`].
    pub fn set_kept(&mut self, recs: impl IntoIterator<Item = KeepOff>) {
        let mut all = [None; KEEP_OFF_CAP];
        for (slot, k) in all.iter_mut().zip(recs) {
            *slot = Some(k);
        }
        self.keep_off = all[0].map(|k| (k.rival, k.at));
        self.keep_off_seen = all[0].map_or([0.0; 2], |k| k.seen);
        self.keep_off_earlier.copy_from_slice(&all[1..]);
    }

    /// **VH-POINTS:** a yield to `k.rival` recorded, newest: a record it held of that one
    /// goes; with `max` records (at least 1, at most [`KEEP_OFF_CAP`]) the oldest goes.
    pub fn record_yield(&mut self, k: KeepOff, max: u32) {
        let max = (max as usize).clamp(1, KEEP_OFF_CAP);
        let old = self.kept();
        self.set_kept(std::iter::once(k).chain(old.into_iter().flatten().filter(|o| o.rival != k.rival)).take(max));
    }

    /// **VH-POINTS:** its yield record of body `other`, if it holds one.
    pub fn kept_record(&self, other: u64) -> Option<KeepOff> {
        self.kept().into_iter().flatten().find(|k| k.rival == other)
    }

    /// **VH-POINTS:** body `other`, a record of which it holds, sensed at `at`.
    fn saw_kept(&mut self, other: u64, at: [f64; 2]) {
        let mut recs = self.kept();
        if let Some(k) = recs.iter_mut().flatten().find(|k| k.rival == other) {
            k.seen = at;
            self.set_kept(recs.into_iter().flatten());
        }
    }

    /// Whether this hound is in a contest with body `other`: every meeting is one (it
    /// displays, chases, fights or yields). Time in a contest is not calm time together: its
    /// tie to the one it contests does not grow (`perception::social_sense`).
    pub fn contests(&self, other: u64) -> bool {
        self.phase != MeetPhase::None && self.rival == Some(other)
    }
}

impl Hound {
    fn shuns(&self, id: u64, now: u64) -> bool {
        self.shunned.iter().any(|&(s, until)| s == id && now < until)
    }

    fn shun(&mut self, id: u64, until: u64) {
        let k = (0..self.shunned.len()).min_by_key(|&k| if self.shunned[k].0 == id { 0 } else { self.shunned[k].1.max(1) }).unwrap_or(0);
        self.shunned[k] = (id, until);
    }

    fn saw_kick(&mut self, kicker: u64, tick: u64) {
        if let Some((_, at)) = self.kicks.iter_mut().flatten().find(|k| k.0 == kicker) {
            *at = (*at).max(tick);
            return;
        }
        let k = (0..self.kicks.len()).min_by_key(|&k| self.kicks[k].map_or(0, |x| x.1.saturating_add(1))).unwrap_or(0);
        self.kicks[k] = Some((kicker, tick));
    }

    /// The tick it last saw `kicker` kick.
    fn kick_seen(&self, kicker: u64) -> Option<u64> {
        self.kicks.iter().flatten().find(|k| k.0 == kicker).map(|k| k.1)
    }

    fn drop_target(&mut self) {
        self.target = None;
        self.committed = false;
        self.test = TestPhase::None;
    }
}

/// The hound `id`'s memory (default when it has none).
pub(crate) fn memory(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Hound {
    let fauna = &fauna.see();
    fauna.side.hounds().get(&id).copied().unwrap_or_default()
}

/// **The teacher's labels** of a hound's sample (§10.2, §11.3): its proposal (the best intent
/// before the hold), the intent it held, their subject, and the call it made (0 none, `k + 1`
/// the lineage's kind `k`). Session state, read by [`crate::intent::teacher_label`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoundTeach {
    pub proposal: &'static str,
    pub held: &'static str,
    pub subject: Subject,
    pub call: u8,
}

/// The call kinds' indices ([`crate::calls::kinds_of`]).
const HUNT_CUE: usize = 0;
const REGROUP_HOWL: usize = 1;

// ------------------------------------------------------------------ what it senses

/// The hound itself: what it knows of its own body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Me {
    pub x: f64,
    pub z: f64,
    pub len: f64,
    pub wound: f64,
    /// 1 − its reserve fraction, 0..1.
    pub hunger: f64,
    pub spent: f64,
    /// Its own body (organic matter) and the meals it can still use from one carcass
    /// ([`Me::usable_meals`]), in units of that body.
    pub body: f64,
    pub usable: f64,
}

impl Me {
    pub(crate) fn of(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> Me {
        let fauna = &fauna.see();
        let len = crate::body_of(&fauna.config, a).map_or(1.0, |g| g.length_m);
        Me {
            x: a.pose.x,
            z: a.pose.z,
            len,
            wound: a.wound.max(0.0),
            hunger: (1.0 - reserve_fraction(fauna, a)).clamp(0.0, 1.0),
            spent: a.founder_state.sprint_spent,
            body: a.body,
            usable: Me::usable_meals(fauna, a),
        }
    }

    /// **The meals a hound can still use from one carcass** (VH-FIX, [`Tactics::usable_meals`]),
    /// in units of its own body, from its own body's state: its stomach's room now, plus what
    /// its gut takes over `carcass_keep_s` (the stomach `k · body` emptied every digestion
    /// time `τ` of carrion), the latter bounded by what it can absorb in that time (its
    /// reserve's room and its upkeep over the keep, at its carrion yield). Infinite when the
    /// switch is off or the body is no founder.
    pub(crate) fn usable_meals(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> f64 {
        let fauna = &fauna.see();
        let Some(f) = a.founder else { return f64::INFINITY };
        let phys = fauna.config.founder(f);
        let Some(tac) = phys.pack.map(|p| p.tactics).filter(|t| t.usable_meals) else { return f64::INFINITY };
        let body = a.body.max(1e-9);
        let core = crate::body::effective_config(&fauna.config, a);
        let carrion = crate::Food::Carrion.index();
        let gut = phys.gut;
        let room = (gut.capacity(body) - a.stomach.organic()).max(0.0) / body;
        let tau = gut.digestion_s[carrion] / gut.throughput_factor(body, core.body_max).max(1e-9);
        let keep = tac.carcass_keep_s.max(0.0);
        let through = if tau > 0.0 { gut.stomach_k * keep / tau } else { f64::INFINITY };
        let yield_ = phys.yield_by_food[carrion].max(1e-9);
        let absorb = ((core.reserve_of(a.body) - a.reserve).max(0.0) + core.maintenance_per_s * body * keep) / yield_ / body;
        room + through.min(absorb)
    }
}

/// The ring delta from `(ax, az)` to `(bx, bz)` and its length.
fn gap(ax: f64, az: f64, bx: f64, bz: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> (f64, f64, f64) {
    let ring = ring.into();
    let (dx, dz) = ring.delta((ax, az), (bx, bz));
    (dx, dz, (dx * dx + dz * dz).sqrt())
}

/// `x` around a ring of circumference `ring` (unchanged off the ring: `ring` infinite).
fn on_ring(x: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    if ring.x_m.is_finite() && ring.x_m > 0.0 { x.rem_euclid(ring.x_m) } else { x }
}

/// The smallest angle between two bearings, radians in `[0, π]`.
fn angle_between(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(TAU);
    if d > PI { TAU - d } else { d }
}

/// The adult length of lineage `lineage` (a [`crate::Founder::index`]).
fn adult_len(config: &crate::FaunaConfig, lineage: u8) -> Option<f64> {
    crate::Founder::ALL.get(usize::from(lineage)).map(|&f| config.founder(f).adult_length_m)
}

/// Whether a track looks young: shorter than `young_length_fraction` of its lineage's adult.
pub(crate) fn looks_young(config: &crate::FaunaConfig, tac: &Tactics, t: &Track) -> bool {
    adult_len(config, t.lineage).is_some_and(|l| t.size_m < tac.young_length_fraction * l)
}

/// Whether sight shows body `t` facing the point `(x, z)` within `deg`.
fn faces(t: &Track, x: f64, z: f64, deg: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
    let ring = ring.into();
    if t.modes & SIGHT == 0 {
        return false;
    }
    let (dx, dz, d) = gap(t.x, t.z, x, z, ring);
    d > 1e-9 && angle_between(t.heading, dx.atan2(dz)) <= deg.to_radians()
}

/// Whether sight shows body `t` in guard stance (LS-DEFEND: [`crate::perception::stance`]).
fn guarding(t: &Track) -> bool {
    t.modes & SIGHT != 0 && t.stance == crate::perception::stance::GUARD
}

/// Whether body `t` looks like a kicker to a hound of length `own_len`.
fn kicker(tac: &Tactics, t: &Track, own_len: f64) -> bool {
    t.size_m >= tac.kicker_length_ratio * own_len
}

/// The organic body a track of lineage `t.lineage` and length `t.size_m` stands for.
fn body_est(config: &crate::FaunaConfig, t: &Track) -> f64 {
    let Some(&f) = crate::Founder::ALL.get(usize::from(t.lineage)) else { return 0.0 };
    let p = config.founder(f);
    let r = if p.adult_length_m > 0.0 { (t.size_m / p.adult_length_m).clamp(0.0, 1.0) } else { 1.0 };
    p.core.body_max * r * r * r
}

/// The size (window units) a track stands for, and its window size as prey
/// ([`crate::predation::window_size`] on the estimate).
fn sizes_est(config: &crate::FaunaConfig, t: &Track) -> (f64, f64) {
    let Some(&f) = crate::Founder::ALL.get(usize::from(t.lineage)) else { return (0.0, 0.0) };
    let p = config.founder(f);
    let body = body_est(config, t);
    let size = p.size(body);
    let window = if body >= p.core.birth_body { size * p.adult_size_window_factor.max(1.0) } else { size };
    (size, window)
}

/// The kin tracks a hound reads as its grown packmates: own lineage, not young-looking,
/// fresh within the subject's expiry, and (BONDS-ODOUR) a packmate by odour
/// ([`crate::pack::packmate`]), so two groups that meet never hunt as one.
fn mates_of(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, tac: &Tactics, lost_s: f64) -> Vec<Track> {
    let fauna = &fauna.see();
    let now = fauna.tick;
    fauna.percept(me).map_or_else(Vec::new, |p| {
        p.tracks()
            .iter()
            .filter(|t| t.known && t.class == class::KIN && !looks_young(&fauna.config, tac, t) && age_s(t, now) <= lost_s && crate::pack::packmate(fauna, me, t.id))
            .copied()
            .collect()
    })
}

/// The prey tracks of its record, fresh within the subject's expiry.
fn prey_of(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, lost_s: f64) -> Vec<Track> {
    let fauna = &fauna.see();
    let now = fauna.tick;
    fauna.percept(me).map_or_else(Vec::new, |p| {
        p.tracks().iter().filter(|t| t.known && t.class == class::PREY && age_s(t, now) <= lost_s).copied().collect()
    })
}

fn age_s(t: &Track, now: u64) -> f64 {
    now.saturating_sub(t.tick) as f64 * DT
}

/// **What a hound makes of a prey** (§4.3), from its own senses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Assess {
    /// The meat counted (at most `usable`), the carcass's whole meat, and what the hounds at
    /// hand can use of it (meals of the hound's body).
    pub meat: f64,
    pub meat_raw: f64,
    pub usable: f64,
    /// One hound's chance, and the chance with the hounds at hand (itself and the packmates
    /// it senses within `pack_radius_m`).
    pub p_one: f64,
    pub p_kill: f64,
    pub chase_cost: f64,
    pub expected_kicks: f64,
    pub risk: f64,
    pub value: f64,
    pub young: bool,
    pub lame: bool,
    /// Distance to its nearest grown kin sensed (∞: none).
    pub kin_m: f64,
    pub guards: u32,
    pub facing: u32,
    pub kicker: bool,
    pub moving: bool,
    pub fleeing: bool,
    /// Standing, seen facing a hound.
    pub at_bay: bool,
    /// Another of its lineage within `group_m`.
    pub in_group: bool,
    pub hounds: u32,
}

/// **Assess prey `t`** for hound `me` (§4.3) from its prey tracks `prey`, its packmates
/// `mates` (grown kin tracks), its kick memory `mem` and pack table `pk` (for
/// `pack_radius_m`). Pure: reads only what the hound senses.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assess(config: &crate::FaunaConfig, tac: &Tactics, pk: &Pack, me: &Me, mem: &Hound, t: &Track, prey: &[Track], mates: &[Track], now: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Assess {
    let ring = ring.into();
    let len = t.size_m.max(1e-6);
    let alen = adult_len(config, t.lineage).unwrap_or(len).max(1e-6);
    let young = t.size_m < tac.young_length_fraction * alen;
    let (_, _, d) = gap(me.x, me.z, t.x, t.z, ring);
    // Its grown kin the hound senses, by distance from it.
    let kin: Vec<(&Track, f64)> = prey
        .iter()
        .filter(|k| k.id != t.id && k.lineage == t.lineage && !looks_young(config, tac, k))
        .map(|k| (k, gap(t.x, t.z, k.x, k.z, ring).2))
        .collect();
    let kin_m = kin.iter().map(|k| k.1).fold(f64::INFINITY, f64::min);
    let in_group = prey.iter().any(|k| k.id != t.id && k.lineage == t.lineage && gap(t.x, t.z, k.x, k.z, ring).2 <= tac.group_m);
    let guards: Vec<&Track> = kin.iter().filter(|k| k.1 <= tac.guard_m).map(|k| k.0).collect();
    // Seen facing a hound: itself or a packmate it senses.
    let facing_pack = |k: &Track| faces(k, me.x, me.z, tac.facing_deg, ring) || mates.iter().any(|m| faces(k, m.x, m.z, tac.facing_deg, ring));
    let grown: Vec<&Track> = guards.iter().copied().chain((!young).then_some(t)).collect();
    let facing = grown.iter().filter(|k| facing_pack(k)).count() as u32;
    let guarding_n = guards.iter().filter(|k| guarding(k)).count() as u32;
    let lame = t.lame;
    // Asleep, or still and not seen facing a hound (a still body facing the pack stands at
    // bay: alert, not resting).
    let resting = t.posture == posture::ASLEEP || (t.posture == posture::REST && !facing_pack(t));
    let (mx, mz, md) = gap(me.x, me.z, t.x, t.z, ring);
    let fleeing = t.moving && md > 1e-9 && angle_between(t.heading, mx.atan2(mz)) < tac.flee_deg.to_radians();
    // The factors multiply the odds, `p / (1 − p)`, so none saturates: a calf near the top of
    // the scale is still worth less guarded than alone.
    let base = tac.p_one.clamp(0.0, 1.0 - 1e-9);
    let mut p = base / (1.0 - base) * (me.len / len).powf(tac.size_exp);
    p *= 1.0 + tac.young_gain * (1.0 - len / alen).max(0.0);
    if lame {
        p *= 1.0 + tac.lame_gain;
    }
    if tac.isolation_m > 0.0 {
        p *= 1.0 + tac.isolation_gain * kin_m.min(tac.isolation_m) / tac.isolation_m;
    }
    if resting {
        p *= 1.0 + tac.resting_gain;
    }
    if fleeing {
        p *= 1.0 + tac.fleeing_gain;
    }
    p *= tac.adult_factor.powi((guards.len() as u32).min(tac.adults_max) as i32);
    p *= tac.facing_factor.powi(facing as i32);
    p *= tac.guard_factor.powi(guarding_n as i32);
    let p_one = (p / (1.0 + p)).clamp(0.0, 1.0);
    let hounds = 1 + mates.iter().filter(|m| gap(me.x, me.z, m.x, m.z, ring).2 <= pk.pack_radius_m).count() as u32;
    let p_kill = 1.0 - (1.0 - p_one).powi(hounds as i32);
    // Risk: the kickers about it.
    let expected_kicks: f64 = grown.iter().filter(|k| kicker(tac, k, me.len) && !recovering(tac, mem, k, now)).map(|k| kicks_expected(tac, k, facing_pack(k))).sum();
    let risk = kick_risk(tac, me, expected_kicks);
    let raw = if tac.meat_by_mass { body_est(config, t) / me.body.max(1e-9) } else { (len / me.len.max(1e-6)).powf(tac.meat_exp) };
    // Usable meals (VH-FIX): no more than the hounds at hand can eat before it is gone — its
    // own room taken for each packmate it senses (their guts are not sensed).
    let usable = if tac.usable_meals { me.usable * f64::from(hounds) } else { f64::INFINITY };
    let meat = raw.min(usable);
    let chase_cost = tac.chase_cost_per_m * d;
    let at_bay = !t.moving && facing_pack(t);
    Assess {
        meat,
        meat_raw: raw,
        usable,
        p_one,
        p_kill,
        chase_cost,
        expected_kicks,
        risk,
        value: meat * p_kill - chase_cost - risk,
        young,
        lame,
        kin_m,
        guards: guards.len() as u32,
        facing,
        kicker: !young && kicker(tac, t, me.len),
        moving: t.moving,
        fleeing,
        at_bay,
        in_group,
        hounds,
    }
}

/// Whether kicker `k` is taken as recovering from a kick hound memory `mem` saw (or felt) within
/// `kick_recovery_s`: no kick expected from it.
fn recovering(tac: &Tactics, mem: &Hound, k: &Track, now: u64) -> bool {
    mem.kick_seen(k.id).is_some_and(|at| now.saturating_sub(at) as f64 * DT <= tac.kick_recovery_s)
}

/// The kicks kicker `k` is expected to land: `kick_chance`, × `(1 + kick_facing_gain)` seen
/// `facing` a hound, × `(1 + kick_guard_gain)` in guard stance.
fn kicks_expected(tac: &Tactics, k: &Track, facing: bool) -> f64 {
    tac.kick_chance * if facing { 1.0 + tac.kick_facing_gain } else { 1.0 } * if guarding(k) { 1.0 + tac.kick_guard_gain } else { 1.0 }
}

/// What `expected` kicks cost hound `me`: × `wound_cost`, × `(1 + own wound)`, × `(1 −
/// hunger_relief × hunger)` (a starving hound risks more).
fn kick_risk(tac: &Tactics, me: &Me, expected: f64) -> f64 {
    expected * tac.wound_cost * (1.0 + me.wound) * (1.0 - tac.hunger_relief * me.hunger).clamp(0.0, 1.0)
}

/// The window a hound judges it has (the pack seam, §11.4 split): its own size and its
/// packmates' it senses within `pack_radius_m`, from what it sees of them.
fn sensed_window(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, mates: &[Track], pk: &Pack, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let fauna = &fauna.see();
    let own = a.founder.map_or(a.body, |f| fauna.config.founder(f).size(a.body));
    own + mates.iter().filter(|m| gap(a.pose.x, a.pose.z, m.x, m.z, ring).2 <= pk.pack_radius_m).map(|m| sizes_est(&fauna.config, m).0).sum::<f64>()
}

/// Whether the hound at `i` judges it may take prey `t` with window `window`: its list, a
/// young-only list's grown body excluded, the estimated size within its window, and in reach.
fn takes(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, h: &crate::Hunter, t: &Track, window: f64) -> bool {
    let fauna = &fauna.see();
    let Some(&pf) = crate::Founder::ALL.get(usize::from(t.lineage)) else { return false };
    if !h.hunts(pf) || !takeable(fauna, i, t) {
        return false;
    }
    let adult = body_est(&fauna.config, t) >= fauna.config.founder(pf).core.birth_body;
    if h.prey_juveniles_only[pf.index()] && adult {
        return false;
    }
    // ARRIVAL-2: a prey it judges too small to be worth its while is not a target
    // ([`crate::Hunter::worth_hunting`], its estimated size against its lineage's adult's).
    let own_adult = fauna.animals[i].founder.map_or(0.0, |f| {
        let p = fauna.config.founder(f);
        p.size(p.core.body_max)
    });
    if !h.worth_hunting(sizes_est(&fauna.config, t).0, own_adult) {
        return false;
    }
    // TEMPERAMENT: a bold hound takes on relatively bigger prey.
    let ratio = crate::temperament::Dials::of(&fauna.config, &fauna.animals[i]).hunter(h).prey_max_ratio;
    sizes_est(&fauna.config, t).1 <= ratio * window
}

/// A candidate: its track and assessment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pick {
    pub track: Track,
    pub assess: Assess,
}

/// **The choice** (§4.3) of hound `i`: of the prey it senses that it judges it takes, not
/// shunned, not in `exclude`, outside every other territory, the best by value (ties: the
/// lower id). Reads only its own record, memory and body ([`assess`]); the caller checks the
/// route ([`reachable`]).
pub(crate) fn choose(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, exclude: &[u64]) -> Option<Pick> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let f = a.founder?;
    let phys = fauna.config.founder(f);
    let pk = phys.pack?;
    // TEMPERAMENT: its own tactics, its dials on the lineage's.
    let tac = crate::temperament::Dials::of(&fauna.config, a).tactics(&pk.tactics);
    let h = phys.active_hunter()?;
    let lost = phys.intent.subject_lost_s;
    let ring = fauna.geometry_wrap();
    let me = Me::of(fauna, a);
    let mem = memory(fauna, a.id);
    let prey = prey_of(fauna, a.id, lost);
    let mates = mates_of(fauna, a.id, &tac, lost);
    let window = sensed_window(fauna, a, &mates, &pk, ring);
    // BONDS stage 1: on foreign ground a chase costs `foreign_ground_risk` meals.
    let foreign = fauna.percept(a.id).is_some_and(|p| p.ground.is_foreign());
    let mut best: Option<Pick> = None;
    for t in &prey {
        if exclude.contains(&t.id) || mem.shuns(t.id, fauna.tick) || !takes(fauna, i, &h, t, window) {
            continue;
        }
        let mut s = assess(&fauna.config, &tac, &pk, &me, &mem, t, &prey, &mates, fauna.tick, ring);
        if foreign {
            s.value -= tac.foreign_ground_risk;
        }
        if best.is_some_and(|b| b.assess.value > s.value || (b.assess.value == s.value && b.track.id < t.id)) {
            continue;
        }
        best = Some(Pick { track: *t, assess: s });
    }
    best
}

/// The hound's assessment of body `id` as it senses it now (its record, else its focus's
/// last-known point while fresh).
pub(crate) fn assess_of(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, id: u64) -> Option<Pick> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let f = a.founder?;
    let phys = fauna.config.founder(f);
    let pk = phys.pack?;
    let tac = crate::temperament::Dials::of(&fauna.config, a).tactics(&pk.tactics);
    let lost = phys.intent.subject_lost_s;
    let ring = fauna.geometry_wrap();
    let p = fauna.percept(a.id)?;
    let track = p.track(id).copied().or_else(|| Some(p.focus).filter(|t| t.known && t.id == id))?;
    if age_s(&track, fauna.tick) > lost {
        return None;
    }
    let me = Me::of(fauna, a);
    let mem = memory(fauna, a.id);
    let prey = prey_of(fauna, a.id, lost);
    let mates = mates_of(fauna, a.id, &tac, lost);
    Some(Pick { track, assess: assess(&fauna.config, &tac, &pk, &me, &mem, &track, &prey, &mates, fauna.tick, ring) })
}

/// **What a hound makes of each prey it senses now** (a readout: the harness's trace; no rule
/// reads it): `(id, assessment)` for every fresh prey track of hound `id`.
pub(crate) fn values(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Vec<(u64, Assess)> {
    let fauna = &fauna.see();
    let Ok(i) = fauna.animals.binary_search_by_key(&id, |a| a.id) else { return Vec::new() };
    let a = &fauna.animals[i];
    let Some(phys) = a.founder.map(|f| fauna.config.founder(f)) else { return Vec::new() };
    prey_of(fauna, id, phys.intent.subject_lost_s).iter().filter_map(|t| assess_of(fauna, i, t.id).map(|p| (t.id, p.assess))).collect()
}

/// **The prey hound `id` would choose now** ([`choose`], before the route check) and the grown
/// packmates it holds (a readout: the BONDS-FEED trace; no rule reads it).
pub(crate) fn choice(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> (Option<(u64, Assess)>, usize) {
    let see = fauna.see();
    let Ok(i) = see.animals.binary_search_by_key(&id, |a| a.id) else { return (None, 0) };
    let mates = see.animals.iter().filter(|b| crate::pack::packmate(&see, id, b.id) && !crate::social::dependent(&see.config, b)).count();
    (choose(fauna, i, &[]).map(|p| (p.track.id, p.assess)), mates)
}

/// **Why hound `id` passes over each prey it senses** (a readout: the BONDS-FEED trace; no
/// rule reads it): per fresh prey track, `(id, lineage, estimated size, window, reason)`,
/// the reason the first of [`choose`]'s and [`takes`]' gates that refuses it (`shun`, `list`,
/// `reach`, `juv_only`, `small`, `big`), or `ok`.
pub(crate) fn refusals(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Vec<(u64, u8, f64, f64, &'static str)> {
    let see = fauna.see();
    let fauna = &see;
    let Ok(i) = fauna.animals.binary_search_by_key(&id, |a| a.id) else { return Vec::new() };
    let a = &fauna.animals[i];
    let Some(f) = a.founder else { return Vec::new() };
    let phys = fauna.config.founder(f);
    let (Some(pk), Some(h)) = (phys.pack, phys.active_hunter()) else { return Vec::new() };
    let tac = crate::temperament::Dials::of(&fauna.config, a).tactics(&pk.tactics);
    let lost = phys.intent.subject_lost_s;
    let ring = fauna.geometry_wrap();
    let mem = memory(fauna, id);
    let mates = mates_of(fauna, id, &tac, lost);
    let window = sensed_window(fauna, a, &mates, &pk, ring);
    let own_adult = phys.size(phys.core.body_max);
    let ratio = crate::temperament::Dials::of(&fauna.config, a).hunter(&h).prey_max_ratio;
    prey_of(fauna, id, lost)
        .iter()
        .map(|t| {
            let (size, top) = sizes_est(&fauna.config, t);
            let why = match crate::Founder::ALL.get(usize::from(t.lineage)) {
                None => "list",
                Some(_) if mem.shuns(t.id, fauna.tick) => "shun",
                Some(&pf) if !h.hunts(pf) => "list",
                Some(_) if !crate::pack::takeable(fauna, i, t) => "reach",
                Some(&pf) if h.prey_juveniles_only[pf.index()] && body_est(&fauna.config, t) >= fauna.config.founder(pf).core.birth_body => "juv_only",
                Some(_) if !h.worth_hunting(size, own_adult) => "small",
                Some(_) if top > ratio * window => "big",
                Some(_) => "ok",
            };
            (t.id, t.lineage, size, window, why)
        })
        .collect()
}

/// Why a hound gives a hunt up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GiveUp {
    /// Its value fell under `give_up_value`.
    Value,
    /// Its own wound passed `give_up_wound`.
    Wound,
    /// Its stamina spent to `give_up_spent`.
    Winded,
    /// `give_up_stall_s` without progress.
    Stalled,
}

impl GiveUp {
    /// The pack event's reason ([`crate::ChaseEnd`]) it is logged under.
    fn chase_end(self) -> crate::ChaseEnd {
        match self {
            GiveUp::Value => crate::ChaseEnd::BrokeOff,
            GiveUp::Wound | GiveUp::Winded => crate::ChaseEnd::Spent,
            GiveUp::Stalled => crate::ChaseEnd::Late,
        }
    }
}

/// **The give-up rule** (§4.3) of a committed hound: its own wound, stamina, time without
/// progress, then the value it puts on the target now. Pure.
pub(crate) fn give_up(tac: &Tactics, me: &Me, value: f64, stalled_s: f64) -> Option<GiveUp> {
    if me.wound >= tac.give_up_wound {
        Some(GiveUp::Wound)
    } else if me.spent >= tac.give_up_spent {
        Some(GiveUp::Winded)
    } else if stalled_s >= tac.give_up_stall_s {
        Some(GiveUp::Stalled)
    } else if value < tac.give_up_value {
        Some(GiveUp::Value)
    } else {
        None
    }
}

/// **HOUND-WOUND, the lie-up rule** ([`Tactics::lie_up_wound`]): whether a hound with its own
/// wound `wound` that was lying up (`was`) lies up now: at or over `lie_up_wound`, or still
/// at or over `hunt_again_wound` having lain up. Pure: it reads only its own body and whether
/// it was lying up.
pub(crate) fn lies_up(tac: &Tactics, wound: f64, was: bool) -> bool {
    wound >= tac.lie_up_wound || (was && wound >= tac.hunt_again_wound)
}

/// [`lies_up`] for hound `id` this sample, kept in `side.lying_up` ([`crate::side::SideTable`]): `(now, newly)`.
fn note_lying_up(fauna: &mut crate::live::Cx<'_>, id: u64, tac: &Tactics, wound: f64) -> (bool, bool) {
    let was = fauna.side.lying_up.contains_key(&id);
    let now = lies_up(tac, wound, was);
    if now && !was {
        fauna.side.lying_up.insert(id, crate::side::On);
    } else if !now && was {
        fauna.side.lying_up.remove(&id);
    }
    (now, now && !was)
}

/// **VH-MEND, the starving clock** ([`Tactics::desperate_s`]) of hound `a`, kept in its memory
/// ([`Hound::starving_tick`]): running while its emergency latch is on. Before desperation,
/// only a meal that builds reserve resets it (VH-CLOCK, [`Tactics::clock_reset_reserve`]): its
/// reserve risen more than that share of its full reserve over the lowest it has been since the clock
/// started ([`Hound::starving_floor`]). Scraps upkeep burns before they reach the reserve, and
/// a reserve jittering at zero, do not. Once it has run `desperate_s`, desperation persists
/// through intake until the emergency latch goes off, clearing both desperation and the
/// clock. Whether it is desperate. Its own body only.
fn note_starving(fauna: &mut crate::live::Cx<'_>, a: &Animal, tac: &Tactics) -> bool {
    let now = fauna.tick;
    let full = crate::body::effective_config(&fauna.config, a).reserve_of(a.body);
    let mem = fauna.side.hounds.entry(a.id).or_default();
    let floor = mem.starving_floor.map_or(a.reserve, |f| f.min(a.reserve));
    let built = a.reserve - floor > tac.clock_reset_reserve * full;
    mem.starving_floor = Some(if built { a.reserve } else { floor });
    if !a.emergency {
        mem.starving_tick = 0;
        mem.desperate = false;
        mem.starving_floor = Some(a.reserve);
    } else if !mem.desperate {
        mem.starving_tick = if built {
            0
        } else if mem.starving_tick == 0 {
            now.max(1)
        } else {
            mem.starving_tick
        };
        mem.desperate = mem.starving_tick > 0
            && now.saturating_sub(mem.starving_tick) as f64 * DT >= tac.desperate_s;
    }
    mem.desperate
}

// ------------------------------------------------------------------ positioning (pure)

/// The safe distance `dc` from target `t` (assessed `s`) for a hound: a kicker's reach as
/// judged plus `dc_margin_m`, × `dc_lame_factor` lame, + `dc_kick_m` after a kick it saw
/// within `kick_memory_s`; for a body that does not kick, the margin alone.
pub(crate) fn safe_m(tac: &Tactics, t: &Track, s: &Assess, mem: &Hound, now: u64) -> f64 {
    let reach = if s.kicker { tac.kick_reach_fraction * t.size_m } else { 0.0 };
    let mut dc = reach + tac.dc_margin_m;
    if s.lame {
        dc *= tac.dc_lame_factor;
    }
    if mem.kick_seen(t.id).is_some_and(|at| now.saturating_sub(at) as f64 * DT <= tac.kick_memory_s) {
        dc += tac.dc_kick_m;
    }
    dc.max(0.0)
}

/// **Encircle** (Escobedo et al. 2014; §4.2, §7): the velocity, in units of its pace, of a
/// hound at `me` around a target at `t`, with the bodies it repels from (`others`: packmates
/// and the target's grown kin it senses), its approach `side` (±1) and the knobs `tac`. Two
/// forces:
/// - **approach** to `dc`: along the line to the target, `(d − dc) / approach_band_m`
///   clamped to ±1 (it backs off inside `dc`, bounded: never past the target);
/// - **repulsion**, only while it is within `da` of the target, from each other body within
///   `da` of the target: away from it, `repel_gain × dc / max(r, repel_floor × dc)` —
///   packmates close to the prey spread around it. The switch is soft: the repulsion ramps in
///   from nothing at `da` to full at `dc` (`(da − d) / (da − dc)`), so the two forces balance
///   at one distance between `dc` and `da` and a ring settles there instead of chattering
///   across the `da` boundary (a hard switch over a controller period's step does);
/// - and, as a tie-break, a tangential `side × side_bias × (1 − r / dc)` for each repelling
///   body nearer than `dc`, so symmetric hounds part; it is gone once they stand `dc` apart.
pub fn encircle_velocity(me: (f64, f64), t: (f64, f64), others: &[(f64, f64)], dc: f64, da: f64, tac: &Tactics, side: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> (f64, f64) {
    let ring = ring.into();
    let (dx, dz, d) = gap(me.0, me.1, t.0, t.1, ring);
    if !(d > 1e-9) {
        return (0.0, 0.0);
    }
    let (ux, uz) = (dx / d, dz / d);
    let pull = ((d - dc) / tac.approach_band_m.max(1e-6)).clamp(-1.0, 1.0);
    let (mut vx, mut vz) = (ux * pull, uz * pull);
    if d <= da {
        let on = if da > dc { ((da - d) / (da - dc)).clamp(0.0, 1.0) } else { 1.0 };
        let dc = dc.max(1e-6);
        let mut tangent = 0.0;
        for &(ox, oz) in others {
            if gap(ox, oz, t.0, t.1, ring).2 > da {
                continue;
            }
            let (rx, rz, r) = gap(ox, oz, me.0, me.1, ring);
            if r < dc {
                tangent += 1.0 - r / dc;
            }
            if !(r > 1e-9) {
                continue;
            }
            let k = on * tac.repel_gain * dc / r.max(tac.repel_floor * dc);
            vx += k * rx / r;
            vz += k * rz / r;
        }
        // Tangential: perpendicular to the line to the target.
        vx += side * tac.side_bias * tangent * uz;
        vz -= side * tac.side_bias * tangent * ux;
    }
    (vx, vz)
}

/// **The cut-off point** (§4.2): between target `t` and its nearest defender `d`, at least
/// `t_safe` from the target and `d_safe` from the defender, `fraction` of the way along the
/// safe part of the line; tried there and then at the other safe points along it, the first
/// that `ok` accepts (reachable and safe). `None` when the line has no safe stretch or no
/// point of it is accepted.
pub fn cut_off_point(t: (f64, f64), d: (f64, f64), t_safe: f64, d_safe: f64, fraction: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy, ok: &mut dyn FnMut((f64, f64)) -> bool) -> Option<(f64, f64)> {
    let ring = ring.into();
    let (dx, dz, l) = gap(t.0, t.1, d.0, d.1, ring);
    let room = l - t_safe - d_safe;
    if !(l > 1e-9) || room < 0.0 {
        return None;
    }
    let (ux, uz) = (dx / l, dz / l);
    let f = fraction.clamp(0.0, 1.0);
    let tries = [f, 0.0, 0.25, 0.5, 0.75, 1.0];
    tries.into_iter().map(|g| t_safe + g * room).find_map(|r| {
        let p = (on_ring(t.0 + ux * r, ring), t.1 + uz * r);
        ok(p).then_some(p)
    })
}

/// **The interception point** (§4.2): where a hound at `me` running at `speed` meets a target
/// at `t` moving at `vel`, within `lead_max_s`; the point must be one the target can reach
/// along its line (`clear`: terrain bounds the prediction) — a blocked lead is halved down
/// to `lead_min_s` (replanned), the point then where the target is at that lead. `None`
/// when no interception is feasible (the target faster and moving away, or every lead
/// blocked): the hound cannot head it off.
#[allow(clippy::too_many_arguments)]
pub fn intercept_point(me: (f64, f64), t: (f64, f64), vel: (f64, f64), speed: f64, lead_max_s: f64, lead_min_s: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy, clear: &mut dyn FnMut((f64, f64)) -> bool) -> Option<((f64, f64), f64)> {
    let ring = ring.into();
    let (rx, rz, _) = gap(me.0, me.1, t.0, t.1, ring);
    // |r + v t| = s t: (v·v − s²) t² + 2 (r·v) t + r·r = 0.
    let a = vel.0 * vel.0 + vel.1 * vel.1 - speed * speed;
    let b = 2.0 * (rx * vel.0 + rz * vel.1);
    let c = rx * rx + rz * rz;
    let lead = if a.abs() < 1e-12 {
        if b < 0.0 { Some(-c / b) } else { None }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            None
        } else {
            let q = disc.sqrt();
            [(-b - q) / (2.0 * a), (-b + q) / (2.0 * a)].into_iter().filter(|x| *x > 0.0).fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.min(x))))
        }
    }?;
    if !(lead <= lead_max_s) {
        return None;
    }
    let mut l = lead;
    while l >= lead_min_s.max(1e-6) {
        let p = (on_ring(t.0 + vel.0 * l, ring), t.1 + vel.1 * l);
        if clear(p) {
            return Some((p, l));
        }
        l *= 0.5;
    }
    None
}

/// The hound's approach side, ±1: a stable per-hound tie-break (§11.5).
pub(crate) fn side_of(id: u64) -> f64 {
    if id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 63 == 0 { 1.0 } else { -1.0 }
}

// ------------------------------------------------------------------ calls

/// **Kicks it sees** (§11.5): a prey it has in sight this sensing whose kick winds up or
/// recovers is remembered with the tick (the act is visible; nothing else of that body is
/// read).
fn observe_kicks(fauna: &mut crate::live::Cx<'_>, me: u64) {
    let now = fauna.tick;
    let Some(p) = fauna.percept(me) else { return };
    let seen: Vec<u64> = p
        .tracks()
        .iter()
        .filter(|t| t.known && t.class == class::PREY && t.modes & SIGHT != 0 && t.tick == p.tick)
        .filter(|t| {
            fauna.animals.binary_search_by_key(&t.id, |o| o.id).ok().is_some_and(|j| fauna.animals[j].kick.phase != crate::kick::Phase::Ready)
        })
        .map(|t| t.id)
        .collect();
    if seen.is_empty() {
        return;
    }
    let m = fauna.side.hounds.entry(me).or_default();
    for id in seen {
        m.saw_kick(id, now);
    }
}

/// **A kick felt** (VH-FEED-KICK): a kick that landed on pack body `target` is remembered as
/// a kick from `kicker` it saw — its own body tells it whose hoof it was, whether or not its
/// eyes were on the kicker (a feeding hound's head is down). With [`Tactics::keep_clear`]
/// off, nothing (as before).
pub(crate) fn felt_kick(fauna: &mut crate::live::Cx<'_>, target: u64, kicker: u64) {
    let now = fauna.tick;
    let Ok(j) = fauna.animals.binary_search_by_key(&target, |a| a.id) else { return };
    let a = &fauna.animals[j];
    let on = a.founder.and_then(|f| fauna.config.founder(f).pack).is_some_and(|pk| pk.tactics.keep_clear);
    if on {
        fauna.side.hounds.entry(target).or_default().saw_kick(kicker, now);
    }
}

/// Whether hound `a` (of length `len`, its memory `mem`) keeps clear of body `t` as it senses
/// or remembers it: a kicker (grown, at least `kicker_length_ratio` of its length) it saw or
/// felt kick within `kick_memory_s`, or one shown in guard stance.
fn clears(fauna: &(impl crate::live::AsSee + ?Sized), tac: &Tactics, t: &Track, len: f64, mem: &Hound, now: u64) -> bool {
    let fauna = &fauna.see();
    if !t.known || t.class != class::PREY || !kicker(tac, t, len) || looks_young(&fauna.config, tac, t) {
        return false;
    }
    let kicked = mem.kick_seen(t.id).is_some_and(|at| now.saturating_sub(at) as f64 * DT <= tac.kick_memory_s);
    kicked || guarding(t)
}

/// **The kickers it remembers** (VH-FEED-KICK, `side.kickers_seen` ([`crate::side::SideTable`])) for hound `i`,
/// each sample before [`keep_clear`]: every kicker it senses now that it keeps clear of
/// ([`clears`]) is remembered as sensed (one it senses that no longer qualifies is forgotten),
/// and one not sensed for its subject's expiry (`subject_lost_s`) is forgotten unless its kick
/// is still remembered ([`remembers`]). Walking away
/// from a kicker turns its back on it: a still kicker behind it is neither seen nor heard,
/// and with only what it sensed this sample the hound stopped, turned back to its carcass
/// and ate under the hoof (s7: kicked three times, never moving). Off with the switch.
pub(crate) fn note_kickers(fauna: &mut crate::live::Cx<'_>, i: usize, tac: &Tactics) {
    let a = fauna.animals[i];
    if !tac.keep_clear {
        fauna.side.kickers_seen.remove(&a.id);
        return;
    }
    let Some(f) = a.founder else { return };
    let lost = fauna.config.founder(f).intent.subject_lost_s;
    let now = fauna.tick;
    let len = Me::of(fauna, &a).len;
    let mem = memory(fauna, a.id);
    let fresh = 2 * fauna.config.perception.stagger_ticks();
    let sensed: Vec<Track> = fauna
        .percept(a.id)
        .map(|p| p.tracks().iter().filter(|t| t.known && t.class == class::PREY && now.saturating_sub(t.tick) <= fresh).copied().collect())
        .unwrap_or_default();
    let mut kept: Vec<Track> = fauna.side.kickers_seen.get(&a.id).cloned().unwrap_or_default();
    kept.retain(|k| remembers(tac, &mem, k, now, lost) && !sensed.iter().any(|t| t.id == k.id));
    kept.extend(sensed.iter().filter(|t| clears(fauna, tac, t, len, &mem, now)).copied());
    if kept.is_empty() {
        fauna.side.kickers_seen.remove(&a.id);
    } else {
        fauna.side.kickers_seen.insert(a.id, kept);
    }
}

/// Whether a hound with memory `mem` still remembers where kicker `k` stood, unsensed since:
/// within its subject's expiry `lost` of last sensing it, or (follow-up 2) while it remembers
/// a kick from it (`kick_memory_s`). Kicked, walked clear and forgetting where the hoof stood
/// after `subject_lost_s` while still remembering the kick, it walked back to its carcass by
/// the family and was kicked again (s7, m203 save: h104, 13 s after its first kick).
fn remembers(tac: &Tactics, mem: &Hound, k: &Track, now: u64, lost: f64) -> bool {
    age_s(k, now) <= lost || mem.kick_seen(k.id).is_some_and(|at| now.saturating_sub(at) as f64 * DT <= tac.kick_memory_s)
}

/// The kickers hound `i` keeps clear of ([`clears`]) as it senses them now, then those it
/// remembers ([`note_kickers`], [`remembers`]) and does not sense now.
fn kickers_kept(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, tac: &Tactics) -> Vec<Track> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let now = fauna.tick;
    let len = Me::of(fauna, a).len;
    let mem = memory(fauna, a.id);
    let fresh = 2 * fauna.config.perception.stagger_ticks();
    let sensed = fauna.percept(a.id).map_or(&[][..], |p| p.tracks());
    let sensed = sensed.iter().filter(|t| now.saturating_sub(t.tick) <= fresh);
    let lost = a.founder.map_or(0.0, |f| fauna.config.founder(f).intent.subject_lost_s);
    let remembered = fauna.side.kickers_seen().get(&a.id).map_or(&[][..], |v| v.as_slice());
    let remembered = remembered.iter().filter(|k| remembers(tac, &mem, k, now, lost) && !fauna.percept(a.id).is_some_and(|p| p.tracks().iter().any(|t| t.id == k.id && now.saturating_sub(t.tick) <= fresh)));
    sensed.chain(remembered).filter(|t| clears(fauna, tac, t, len, &mem, now)).copied().collect()
}

/// **Keep clear of a kicker** (VH-FEED-KICK, [`Tactics::keep_clear`]) for hound `i`, from its
/// own record and its memory of the kickers it last sensed ([`note_kickers`]): those it
/// keeps clear of ([`clears`]) standing nearer than `clear_lengths` of their own length,
/// where it senses them now or last sensed them — except those of lineage `hunting`, the one
/// its hunt is on. `Some`: walk straight away from them (each weighted by how far inside its
/// distance the hound stands), feeding off, with the nearest as the subject. HOUND-KICKS: at the
/// strip's end a heading out through it is taken along the end, on the side away from them
/// ([`crate::vigil::along_end`], a flight's EDGE rule): pressing into the end it stood at the
/// edge of a guard's reach until charged (s2, h110: pinned at z 0.2 m for two minutes, kicked
/// three times and killed).
pub(crate) fn keep_clear(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, tac: &Tactics, hunting: Option<u8>, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<(Actions, Track)> {
    let ring = ring.into();
    let fauna = &fauna.see();
    keep_clear_but(fauna, i, view, tac, hunting, ring, &[])
}

/// [`keep_clear`] but for the kickers `dared`: those over a carcass the hound judges worth
/// their kicks ([`weigh_carcass`]).
fn keep_clear_but(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, tac: &Tactics, hunting: Option<u8>, ring: impl Into<cubarium_voxel::WrapM> + Copy, dared: &[u64]) -> Option<(Actions, Track)> {
    let ring = ring.into();
    let fauna = &fauna.see();
    if !tac.keep_clear {
        return None;
    }
    let a = &fauna.animals[i];
    let (mut sx, mut sz) = (0.0, 0.0);
    let mut nearest: Option<(f64, Track)> = None;
    for t in kickers_kept(fauna, i, tac) {
        if Some(t.lineage) == hunting || dared.contains(&t.id) {
            continue;
        }
        let keep = tac.clear_lengths * t.size_m;
        let (dx, dz, d) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
        if !(d < keep) {
            continue;
        }
        let w = (keep - d) / keep.max(1e-9);
        if d > 1e-9 {
            sx -= dx / d * w;
            sz -= dz / d * w;
        }
        if nearest.is_none_or(|(nd, n)| d < nd || (d == nd && t.id < n.id)) {
            nearest = Some((d, t));
        }
    }
    let (_, k) = nearest?;
    let away = if sx * sx + sz * sz > 1e-18 {
        sx.atan2(sz)
    } else {
        // On top of it (or exactly between two): turn from the way it faces.
        a.pose.heading_rad + PI
    };
    let r = crate::body_of(&fauna.config, a).map_or(0.0, |g| g.footprint_radius());
    Some((head(a, crate::vigil::along_end(view, a, r, away, -sx), 1.0, 0.0), k))
}

/// **A carcass under a kicker, weighed** (VH-FEED-KICK follow-up 2): what hound `i` makes of
/// carcass `s` (the dead body holding `carrion`) with kickers it keeps clear of ([`kickers_kept`])
/// standing within `clear_lengths` of their lengths of it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Weighed {
    /// The kickers over it, and the one nearest the hound (its subject while it waits).
    pub over: Vec<u64>,
    pub kicker: Track,
    /// Its value: the meals it can use of it, less the walk to it, less the kicks' cost.
    pub value: f64,
    /// Worth the kicks: it goes (and is not kept clear of those kickers).
    pub dare: bool,
}

/// **Weigh a carcass under a kicker the way the hunt weighs a kick** (VH-FEED-KICK follow-up 2,
/// with [`Tactics::keep_clear`]). `None`: no kicker it keeps clear of stands within
/// `clear_lengths` of its lengths of carcass `s`. Else its value as [`assess`] values a prey
/// that is already dead (`p_kill` 1): the meals it can use (`carrion` over its own body, at
/// most its usable meals), less `chase_cost_per_m` of the walk to it, less the risk of the
/// kickers over it ([`kicks_expected`]; one recovering from a kick counts too, unlike the hunt's
/// strike, as a meal outlasts the recovery), costed by [`kick_risk`]: a starving hound risks
/// more, a wounded one less. It dares on a
/// value of at least `commit_value` when the hunt would not give up on it ([`give_up`]: its
/// wound, winded, or the value under `give_up_value`). Otherwise it waits it out (wolves wait
/// off a carcass a mother guards): kicked and walked clear, it was walked straight back to
/// eat beside the family and kicked dead on the return (s7, m203 save: h104, h102).
pub(crate) fn weigh_carcass(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, tac: &Tactics, s: Site, carrion: f64, v: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Weighed> {
    let ring = ring.into();
    let fauna = &fauna.see();
    if !tac.keep_clear {
        return None;
    }
    let (cx, cz) = centre(s, v);
    let over: Vec<Track> = kickers_kept(fauna, i, tac).into_iter().filter(|t| gap(t.x, t.z, cx, cz, ring).2 < tac.clear_lengths * t.size_m).collect();
    if over.is_empty() {
        return None;
    }
    let a = &fauna.animals[i];
    let me = Me::of(fauna, a);
    let lost = a.founder.map_or(0.0, |f| fauna.config.founder(f).intent.subject_lost_s);
    let mates = mates_of(fauna, a.id, tac, lost);
    let facing_pack = |k: &Track| faces(k, me.x, me.z, tac.facing_deg, ring) || mates.iter().any(|m| faces(k, m.x, m.z, tac.facing_deg, ring));
    // Every kicker over it counts, one recovering from a kick too: a meal outlasts a kick's
    // recovery (the hunt's exception is for a strike's moment).
    let expected: f64 = over.iter().map(|k| kicks_expected(tac, k, facing_pack(k))).sum();
    let risk = kick_risk(tac, &me, expected);
    let meat = (carrion.max(0.0) / me.body.max(1e-9)).min(me.usable);
    let value = meat - tac.chase_cost_per_m * gap(me.x, me.z, cx, cz, ring).2 - risk;
    let dare = value >= tac.commit_value && give_up(tac, &me, value, 0.0).is_none();
    let kicker = *over
        .iter()
        .map(|t| (gap(me.x, me.z, t.x, t.z, ring).2, t))
        .min_by(|p, q| p.0.total_cmp(&q.0).then(p.1.id.cmp(&q.1.id)))
        .map(|(_, t)| t)
        .expect("not empty");
    Some(Weighed { over: over.iter().map(|t| t.id).collect(), kicker, value, dare })
}

/// Hound `i` holds off dead body `c`: it weighs it ([`weigh_carcass`], at the face it lies on,
/// by what it still holds) and does not dare. The kicker it waits on.
fn holds_off(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, tac: &Tactics, c: u64, v: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Track> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let (s, carrion) = lying(fauna, c)?;
    weigh_carcass(fauna, i, tac, s, carrion, v, ring).filter(|w| !w.dare).map(|w| w.kicker)
}

/// **REMAINS: dead body `c` as a hound reads it**: the face it lies on and the organic matter
/// it still holds, while it holds any (`None`: eaten, rotted away, or never there).
fn lying(fauna: &(impl crate::live::AsSee + ?Sized), c: u64) -> Option<(Site, f64)> {
    let see = fauna.see();
    crate::remains::find(&see.remains, c).filter(|r| r.edible()).map(|r| (r.site, r.held.organic))
}

/// **DEAD-RIVAL: whether hound `a` sees body `rv` lying dead**: `rv`'s remains are on the frozen
/// view within `reach` of where `a` stands. Not the carcass percept: that lists the meals a body
/// knows, and a Veilhound's own lineage's dead are no meal to it (`hunter.leaves_own_dead`),
/// so a rival hound's body never shows there. Eaten or not, a body lying there is dead.
fn sees_dead(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, rv: u64, reach: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
    crate::remains::find(&fauna.see().remains, rv).is_some_and(|r| gap(a.pose.x, a.pose.z, r.pose.x, r.pose.z, ring).2 <= reach)
}

/// The face dead body `c` lies on, while it holds organic matter ([`lying`]).
fn lies_at(fauna: &(impl crate::live::AsSee + ?Sized), c: u64) -> Option<Site> {
    lying(fauna, c).map(|(s, _)| s)
}

/// Whether body `b`'s mouth (standing as it is) reaches dead body `c` ([`crate::body::mouth_reaches`],
/// read from the frozen body as the bite is).
fn mouth_on(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, b: &Animal, c: u64) -> bool {
    let see = fauna.see();
    let Some(f) = b.founder else { return false };
    let Some(r) = crate::remains::find(&see.remains, c).filter(|r| r.edible()) else { return false };
    let geometry = see.config.founder(f).body_at(b.body);
    let cols = crate::body::mouth_columns(view, &b.pose, &geometry);
    crate::body::mouth_reaches(r, i64::from(view.config.width), &cols, b.site.y)
}

/// Waiting off carcass `s`: standing, turned to watch it (and the kickers over it).
fn wait_off(a: &Animal, s: Site, v: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Actions {
    let ring = ring.into();
    let (x, z) = centre(s, v);
    let (dx, dz, d) = gap(a.pose.x, a.pose.z, x, z, ring);
    if d > 1e-9 { head(a, dx.atan2(dz), 0.0, 0.0) } else { Actions::REST }
}

/// The tag of a carcass in a hound's shun list ([`Hound::shunned`], whose entries are body
/// ids): a dead body's remains id is the id it had alive, so its entry is tagged with the top
/// bit, which no body id reaches, and a shunned living body never shuns its own carcass
/// (VH-FEED-KICK follow-up 3; REMAINS: keyed by remains id).
const CARCASS_KEY: u64 = 1 << 63;

/// Dead body `c` as an entry of a hound's shun list ([`CARCASS_KEY`]).
fn carcass_key(c: u64) -> u64 {
    CARCASS_KEY | c
}

/// Hound `a` (memory `mem`) shuns dead body `c` now: it gave it up to a kicker within `shun_s`
/// ([`give_up_carcass`]). Never in an emergency (its hunger past its reserve's floor): then it
/// weighs the carcass again ([`weigh_carcass`]).
fn shuns_carcass(a: &Animal, mem: &Hound, c: u64, now: u64) -> bool {
    !a.emergency && mem.shuns(carcass_key(c), now)
}

/// **A carcass given up to a kicker** (VH-FEED-KICK follow-up 3), as a hunt is given up
/// ([`start_give_up`]): hound `i`, judging dead body `c` (lying on `s`) not worth the kicks of the kickers over
/// it ([`weigh_carcass`]), shuns it for `shun_s` (it keeps it in mind and weighs it again after;
/// not in an emergency, [`shuns_carcass`]) and rests off it for `rest_s` ([`rest_off`]: clear of
/// the kicker first, then home or `retreat_m` off the carcass), labelled a give-up on kicker
/// `k`. Before this the hound stood waiting at the kicker's kept distance and walked straight
/// back the moment it lost the kicker from its senses and its kick from memory: kicked dead on
/// the return (s7, m203 save: h102 at 204.92, 31 s after its last kick).
#[allow(clippy::too_many_arguments)]
fn give_up_carcass(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, den: Site, (c, s): (u64, Site), k: &Track) -> Actions {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let v = view.config.voxel_m;
    let mut mem = memory(fauna, a.id);
    mem.shun(carcass_key(c), now + cubarium_voxel::ticks_at_least_one(tac.shun_s));
    mem.gave_up_tick = now;
    let (cx, cz) = centre(s, v);
    mem.gave_up_at = [cx, cz];
    fauna.side.hounds.insert(a.id, mem);
    label(fauna, a.id, "give_up", Subject::of_track(k));
    rest_off(fauna, i, view, tac, pk, h, geometry, mem, den)
}

/// **The carrion trail** (SCENT-CARRION, [`crate::HuntConfig::carrion_scent`]) of hound `i`,
/// off a hunt with no usable carcass in its scan: a point a metre up the carrion gradient it
/// smells where it stands (its percept's carrion reading, at its lineage's `smell_min` or
/// above), which it walks to as it walks to a carcass it knows. `None` when its lineage does
/// not follow carrion ([`crate::perception::follows_carrion`]), when it smells none, when it or
/// that point is within `carrion_trail_shun_m` of a place a trail was given up (its hunt
/// memory's fruitless places, [`crate::hunt::HuntMemory::near_fruitless`]), or when this trail
/// has run `carrion_trail_give_up_s` without its scan finding a carcass: then the place is
/// remembered fruitless for `fruitless_memory_s`. A trail is one run of samples with no gap
/// over two controller periods. BONDS-PATROL: after a give-up it takes no trail until it has
/// smelled no carrion once ([`Hound::trail_spent`]): the scent it still smells is the one it
/// gave up, and a hungry hound's patrol would otherwise carry it out past the shunned place and
/// back up the same scent.
fn carrion_trail(fauna: &mut crate::live::Cx<'_>, i: usize, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<(f64, f64)> {
    let ring = ring.into();
    let a = fauna.animals[i];
    let founder = a.founder?;
    if !crate::perception::follows_carrion(&fauna.config, founder) {
        return None;
    }
    let cfg = fauna.config.hunt;
    let floor = fauna.config.founder(founder).senses.smell_min;
    let r = fauna.percept(a.id)?.scent[crate::ScentChannel::Carrion.index()];
    let g = (r.gx * r.gx + r.gz * r.gz).sqrt();
    if !(r.level >= floor) {
        if memory(fauna, a.id).trail_spent {
            fauna.side.hounds.entry(a.id).or_default().trail_spent = false;
        }
        return None;
    }
    if !(g > 0.0 && g.is_finite()) || memory(fauna, a.id).trail_spent {
        return None;
    }
    let to = (a.pose.x + r.gx / g, a.pose.z + r.gz / g);
    let now = fauna.tick;
    let shunned = |x: f64, z: f64| a.hunt.near_fruitless(cfg.carrion_trail_shun_m, x, z, now, ring);
    if shunned(a.pose.x, a.pose.z) || shunned(to.0, to.1) {
        return None;
    }
    let mut mem = memory(fauna, a.id);
    let gap_ticks = 2 * founder.manifest().cadence_ticks().max(1);
    if mem.trail[0] == 0 || now.saturating_sub(mem.trail[1]) > gap_ticks {
        mem.trail[0] = now.max(1);
    }
    if now.saturating_sub(mem.trail[0]) as f64 * DT >= cfg.carrion_trail_give_up_s {
        mem.trail = [0, 0];
        mem.trail_spent = true;
        fauna.side.hounds.insert(a.id, mem);
        let until = now + cubarium_voxel::ticks_at_least_one(cfg.fruitless_memory_s);
        fauna.animals[i].hunt.remember_fruitless(a.pose.x, a.pose.z, until);
        fauna.ledger_mut().carrion_trail_give_ups += 1;
        return None;
    }
    mem.trail[1] = now;
    fauna.side.hounds.insert(a.id, mem);
    fauna.ledger_mut().carrion_trail_samples += 1;
    Some(to)
}

/// **A hunt cue heard** (§11.2): the freshest one's point, if any. BONDS stage 1: only a
/// packmate's cue (or its mother's or young's) is heeded ([`crate::calls::from_own`]).
fn cue_heard(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, keep_s: f64) -> Option<crate::calls::CallRecord> {
    let fauna = &fauna.see();
    let now = fauna.tick;
    crate::calls::heard(fauna, me)
        .iter()
        .filter(|r| usize::from(r.kind) == HUNT_CUE && crate::calls::from_own(r) && now.saturating_sub(r.tick) as f64 * DT <= keep_s)
        .max_by_key(|r| r.tick)
        .copied()
}

/// **Adopting a caller's quarry** (§2.1, §11.2): from hunt cue `r`, the prey hound `me`
/// adopts — one it has its own track on, with a packmate in sight within `cue_caller_m` of
/// where the cue came from heading at it within `cue_heading_deg`. The record gives only the
/// cue's bearing and point; never the quarry. Of several, the nearest the caller.
pub(crate) fn adopt_from_cue(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, r: &crate::calls::CallRecord, tac: &Tactics, lost_s: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<u64> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let prey = prey_of(fauna, me, lost_s);
    let callers: Vec<Track> = mates_of(fauna, me, tac, lost_s)
        .into_iter()
        .filter(|m| m.modes & SIGHT != 0 && gap(m.x, m.z, r.x, r.z, ring).2 <= tac.cue_caller_m)
        .collect();
    let mut best: Option<(f64, u64)> = None;
    for c in &callers {
        for t in &prey {
            let (dx, dz, d) = gap(c.x, c.z, t.x, t.z, ring);
            if d > 1e-9 && angle_between(c.heading, dx.atan2(dz)) <= tac.cue_heading_deg.to_radians() && best.is_none_or(|b| d < b.0) {
                best = Some((d, t.id));
            }
        }
    }
    best.map(|b| b.1)
}

/// Emit call kind `kind` from hound `i`; the call for its teacher's label (`k + 1`), else 0.
fn call_kind(fauna: &mut crate::live::Cx<'_>, i: usize, kind: usize) -> u8 {
    if crate::calls::emit(fauna, i, kind) { kind as u8 + 1 } else { 0 }
}

// ------------------------------------------------------------------ bookkeeping

/// The grown hounds `me` holds as packmates ([`crate::pack::packmate`]), in id order
/// (bookkeeping only).
fn packmates_of(fauna: &(impl crate::live::AsSee + ?Sized), me: u64) -> Vec<u64> {
    let fauna = &fauna.see();
    fauna.animals.iter().filter(|b| crate::pack::packmate(fauna, me, b.id)).map(|b| b.id).collect()
}

/// **Bookkeeping, a chase begins** (census and harness readouts; read by no rule; BONDS stage
/// 1: the hound's own, not a pack record's): counted and logged as
/// [`crate::PackEvent::ChaseStart`] when neither the hound nor a packmate already chases the
/// target (holds it committed); `prev` is the hound's own last target.
fn bookkeep_start(fauna: &mut crate::live::Cx<'_>, i: usize, pick: &Pick) {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let tid = pick.track.id;
    let prev = fauna.side.hounds.get(&a.id).and_then(|h| h.target);
    // A chase already held: the hound's or a packmate's committed target (a test's target is
    // not a chase).
    let chasing = |id: u64| fauna.side.hounds.get(&id).filter(|h| h.committed).and_then(|h| h.target);
    let held = chasing(a.id) == Some(tid) || packmates_of(fauna, a.id).into_iter().any(|m| chasing(m) == Some(tid));
    if !held {
        fauna.ledger_mut().pack_chases += 1;
        for (k, bit) in crate::perception::MODALITIES.iter().enumerate() {
            if pick.track.modes & bit != 0 {
                fauna.ledger_mut().pack_chases_by_sense[k] += 1;
            }
        }
        fauna.log_pack_event(crate::PackEvent::ChaseStart {
            tick: now,
            hound: a.id,
            participants: pick.assess.hounds,
            taker: a.id,
            target: tid,
            score: pick.assess.value,
            prev,
            prev_score: None,
        });
    }
    crate::perception::approach(fauna, a.id, tid);
}

/// **Bookkeeping, a hound drops `tid`** (`why`): logged when no packmate of it still hunts it
/// (their memories, read for the readout only).
fn bookkeep_end(fauna: &mut crate::live::Cx<'_>, i: usize, tid: u64, why: crate::ChaseEnd) {
    let me = fauna.animals[i].id;
    let still = packmates_of(fauna, me).into_iter().any(|m| fauna.side.hounds.get(&m).is_some_and(|h| h.target == Some(tid)));
    if still {
        return;
    }
    let now = fauna.tick;
    match why {
        crate::ChaseEnd::BrokeOff => fauna.ledger_mut().pack_break_offs += 1,
        crate::ChaseEnd::Lost => fauna.ledger_mut().pack_targets_lost += 1,
        crate::ChaseEnd::Killed => fauna.ledger_mut().pack_chase_kills += 1,
        _ => {}
    }
    fauna.log_pack_event(crate::PackEvent::ChaseEnd { tick: now, hound: me, why, target: tid, by: me });
}

/// **Bookkeeping, a kill eaten**, dead body `c`: hound `me`'s own feast record for the census
/// ([`Hound::feast`]; read by no rule of this tactic). A new feast ends the last one.
fn bookkeep_feast(fauna: &mut crate::live::Cx<'_>, me: u64, c: u64) {
    let now = fauna.tick;
    let h = fauna.side.hounds.get(&me).copied().unwrap_or_default();
    if let Some(old) = h.feast.filter(|&f| f != c) {
        fauna.log_pack_event(crate::PackEvent::FeastEnd { tick: now, hound: me, remains: old, eaten: h.feast_eaten, why: crate::FeastEnd::Replaced });
    }
    let m = fauna.side.hounds.entry(me).or_default();
    if m.feast != Some(c) {
        m.feast_eaten = 0.0;
    }
    m.feast = Some(c);
}

/// The lineage ([`crate::Founder::index`]) of body `id`, from the world (bookkeeping only).
fn lineage_of(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Option<usize> {
    let fauna = &fauna.see();
    fauna.animals.binary_search_by_key(&id, |a| a.id).ok().and_then(|j| fauna.animals[j].founder).map(|f| f.index())
}

/// Whether a packmate of `me` holds a target of lineage `lineage` (their memories and the
/// world, read for the readout only).
fn pack_holds(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, lineage: usize) -> bool {
    let fauna = &fauna.see();
    packmates_of(fauna, me)
        .into_iter()
        .any(|b| fauna.side.hounds().get(&b).and_then(|h| h.target).and_then(|t| lineage_of(fauna, t)) == Some(lineage))
}

/// **Bookkeeping, hound `i` takes `tid`** (a test or a chase; HOUND-KICKS): a pack hunt on
/// its lineage begins unless the hound or a packmate already holds one
/// ([`crate::FaunaLedger::pack_hunts_by_prey`]). Call before its memory names `tid`.
fn bookkeep_take(fauna: &mut crate::live::Cx<'_>, i: usize, tid: u64) {
    let me = fauna.animals[i].id;
    let Some(l) = lineage_of(fauna, tid) else { return };
    let held = memory(fauna, me).target.and_then(|t| lineage_of(fauna, t)) == Some(l);
    if !held && !pack_holds(fauna, me, l) {
        fauna.ledger_mut().pack_hunts_by_prey[l] += 1;
    }
}

/// **Bookkeeping, hound `i` gave up a body of lineage `lineage`** (a test broken off or a
/// chase given up; HOUND-KICKS): the pack's hunt on that lineage ends in a standoff when no
/// packmate still holds one ([`crate::FaunaLedger::pack_standoffs_by_prey`]).
fn bookkeep_give_up(fauna: &mut crate::live::Cx<'_>, i: usize, lineage: usize) {
    let me = fauna.animals[i].id;
    if lineage < crate::Founder::COUNT && !pack_holds(fauna, me, lineage) {
        fauna.ledger_mut().pack_standoffs_by_prey[lineage] += 1;
    }
}

// ------------------------------------------------------------------ walking

/// Walk hound `a` toward the point `(gx, gz)` on a face at layer `y`: straight when its route
/// graph walks the line (or either end is off it), else the next node of the route to it
/// (searched out to the chase's reach). `forward` scales a straight walk (a sprint above 1);
/// stops within `stop_m`.
#[allow(clippy::too_many_arguments)]
fn walk_to(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, a: &Animal, geometry: &crate::Body, h: &crate::Hunter, pk: &Pack, (gx, gz): (f64, f64), y: u32, forward: f64, stop_m: f64, feed: f64) -> Actions {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (dx, dz, d) = gap(a.pose.x, a.pose.z, gx, gz, ring);
    if d <= stop_m {
        return Actions { forward: 0.0, turn: 0.0, feed };
    }
    let straight = |a: &Animal| head(a, dx.atan2(dz), forward, feed);
    let (own_r, _) = node_radii(geometry, h, v);
    let graph = fauna.pack_routes(view, founder);
    let col = |m: f64, n: u32| ((m / v).floor() as i64).rem_euclid(i64::from(n.max(1))) as u32;
    let goal = Site { x: col(gx, view.config.width), y, z: if ring.z_m > 0.0 { view.config.wrap().z((gz / v).floor() as i64).unwrap() } else { ((gz / v).floor().max(0.0) as u32).min(view.config.depth.saturating_sub(1)) } };
    let (Some(from), Some(to)) = (graph.node_near(a.site, (a.pose.x, a.pose.z), own_r), graph.node_near(goal, (gx, gz), own_r + 1)) else {
        return straight(a);
    };
    if from == to || graph.walk_line_to(from, (a.pose.x, a.pose.z), (gx, gz), to) {
        return straight(a);
    }
    let cruise = fauna.config.manifest(founder).cruise_m_per_s;
    let field = graph.distances(to, reach_steps(pk, cruise, v));
    match route_point(fauna, founder, &graph, &field, from, a) {
        Some(p) => route_go(fauna, view, a, founder, p, ring, feed),
        None => straight(a),
    }
}

/// Stand facing the point `(x, z)`, feed `feed`.
fn face_point(a: &Animal, x: f64, z: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy, feed: f64) -> Actions {
    let ring = ring.into();
    let (dx, dz, _) = gap(a.pose.x, a.pose.z, x, z, ring);
    let diff = angle_to(a.pose.heading_rad, dx.atan2(dz));
    Actions { forward: 0.0, turn: (diff / std::f64::consts::FRAC_PI_4).clamp(-1.0, 1.0), feed }
}

// ------------------------------------------------------------------ the tactic

/// The Veilhound menu's index of intent `name`.
fn ix(name: &str) -> usize {
    VEILHOUND.index(name).expect("a Veilhound intent")
}

/// Label the hound's sample: its proposal, held intent, subject and call.
fn teach(fauna: &mut crate::live::Cx<'_>, id: u64, proposal: &'static str, held: &'static str, subject: Subject, call: u8) {
    let call = fauna.side.hound_teach.get(&id).map_or(call, |t| if call == 0 { t.call } else { call });
    fauna.side.hound_teach.insert(id, HoundTeach { proposal, held, subject, call });
    hint(fauna, id, held);
}

/// One label for both (no hold between them: a phase or a body state).
fn label(fauna: &mut crate::live::Cx<'_>, id: u64, name: &'static str, subject: Subject) {
    teach(fauna, id, name, name, subject, 0);
}

/// A feeding adult the pup can see is its cue and escort: the dead bodies such adults' mouths
/// reach. Read the frozen bodies, never the bookkeeping feast or another hound's private
/// target memory.
fn pup_feasts(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, view: &VoxelView<'_>) -> Vec<u64> {
    let see = fauna.see();
    let lost = a.founder.map_or(0.0, |f| see.config.founder(f).intent.subject_lost_s);
    see.percept(a.id).map_or_else(Vec::new, |p| p.tracks().iter().filter_map(|t| {
        if !t.known || t.modes & SIGHT == 0 || age_s(t, see.tick) > lost {
            return None;
        }
        let b = see.animal_by_id(t.id)?;
        if b.id == a.id || !crate::pack::packmate(&see, a.id, b.id) || crate::social::dependent(&see.config, b)
            || b.founder_state.held.feed <= 0.0 {
            return None;
        }
        let geometry = see.config.founder(b.founder?).body_at(b.body);
        let cols = crate::body::mouth_columns(view, &b.pose, &geometry);
        let f = b.founder?;
        crate::body::mouth_remains(&see.remains, view, &cols, b.site.y, see.config.founder(f).dead_left(f)).map(|(c, _)| c)
    }).collect())
}

/// A regroup howl body `id` hears from its own (mother, young or packmate) is remembered with
/// where it came from ([`Hound::howl`]), the latest kept.
fn remember_howl(fauna: &mut crate::live::Cx<'_>, id: u64) {
    if let Some(r) = crate::calls::heard(fauna, id).iter().filter(|r| usize::from(r.kind) == REGROUP_HOWL && crate::calls::from_own(r)).max_by_key(|r| r.tick).copied() {
        let mm = fauna.side.hounds.entry(id).or_default();
        if r.tick > mm.howl_tick {
            mm.howl = [r.x, r.z];
            mm.howl_tick = r.tick;
        }
    }
}

pub(crate) fn free_to_drink(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> bool {
    let f = fauna.see();
    let hound = f.side.hounds().get(&a.id);
    !hound.is_some_and(|h| h.target.is_some() || h.meet.phase != MeetPhase::None)
        && (crate::wild_thirst::weak(&f.config, a) || !crate::pack::holds_den(fauna, a))
}

fn go_drink(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    let (goal, actions) = crate::wild_thirst::goal(fauna, &fauna.animals[i], view)?;
    fauna.animals[i].drink_goal = Some(goal);
    Some(actions)
}

/// **BONDS-EAT, a pup old enough to travel**: a dependent at least `pup_travel_age_fraction`
/// of `independence_age_s` old ([`Pack::pup_travel_age_fraction`]).
pub(crate) fn pup_travels(pk: &Pack, a: &Animal) -> bool {
    a.age_ticks as f64 * DT >= pk.pup_travel_age_fraction.max(0.0) * pk.independence_age_s
}

/// **BONDS-PUPFLEE, a stranger near the litter** (Wrysk 2026-12-05: "pups run home when
/// strangers show up"): whether dependent pup `a` senses, by its own percept (fresh within
/// `lost_s`), a grown Veilhound — alive, not young-looking ([`looks_young`]) — that is not of
/// its pack by odour ([`crate::pack::packmate`], BONDS-ODOUR: a neighbour or a stranger, as the
/// meeting ladder tells a non-packmate; one of its pack it never met is no stranger). Sensing one, it writes the tick to its own
/// memory ([`Hound::stranger_tick`]). True while it senses one and for `pup_flee_hold_s` after
/// it last did.
fn pup_alarmed(fauna: &mut crate::live::Cx<'_>, a: &Animal, tac: &Tactics, pk: &Pack, lost_s: f64) -> bool {
    let now = fauna.tick;
    let Some(lineage) = a.founder.map(|f| f.index() as u8) else { return false };
    let senses = {
        let see = fauna.see();
        see.percept(a.id).is_some_and(|p| {
            p.tracks().iter().any(|t| {
                t.known
                    && t.class == class::KIN
                    && t.lineage == lineage
                    && t.id != a.id
                    && age_s(t, now) <= lost_s
                    && !looks_young(&see.config, tac, t)
                    && see.animal_by_id(t.id).is_some()
                    && !crate::pack::packmate(&see, a.id, t.id)
            })
        })
    };
    if senses {
        fauna.side.hounds.entry(a.id).or_default().stranger_tick = now;
        return true;
    }
    let last = memory(fauna, a.id).stranger_tick;
    last != 0 && now.saturating_sub(last) as f64 * DT <= pk.pup_flee_hold_s.max(0.0)
}

/// **BONDS-EAT, a travelling pup to its pack's howl**: pup `a`'s remembered regroup howl
/// ([`Hound::howl`]) heard within `howl_keep_s`, from farther than `den_radius_m` and at most
/// `reach_m` from its den centre `(dcx, dcz)`: the step of its litter's wading way there
/// (`pup_way_to`, on the route node nearest the howl). Within `follow_m` of it the howl is
/// spent (forgotten) and `None`; `None` too with no wading way.
#[allow(clippy::too_many_arguments)]
fn pup_to_howl(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, a: &Animal, tac: &Tactics, pk: &Pack, geometry: &crate::Body, h: &crate::Hunter, (dcx, dcz): (f64, f64), reach_m: f64) -> Option<Actions> {
    let now = fauna.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let mem = memory(fauna, a.id);
    if mem.howl_tick == 0 || now.saturating_sub(mem.howl_tick) as f64 * DT > tac.howl_keep_s {
        return None;
    }
    let (hx, hz) = (mem.howl[0], mem.howl[1]);
    let (dx, dz) = ring.delta((dcx, dcz), (hx, hz));
    let from_den = (dx * dx + dz * dz).sqrt();
    if from_den <= pk.den_radius_m || from_den > reach_m {
        return None;
    }
    if gap(a.pose.x, a.pose.z, hx, hz, ring).2 <= tac.follow_m {
        fauna.side.hounds.entry(a.id).or_default().howl_tick = 0;
        return None;
    }
    let graph = fauna.pack_routes(view, founder);
    let (own_r, _) = node_radii(geometry, h, v);
    let col = |m: f64, n: u32| ((m / v).floor() as i64).rem_euclid(i64::from(n.max(1))) as u32;
    let guess = Site { x: col(hx, view.config.width), y: a.site.y, z: col(hz, view.config.depth) };
    let goal = graph.faces[graph.node_near(guess, (hx, hz), own_r + 1)?];
    let to = pup_way_to(fauna, view, founder, a, goal)?;
    Some(route_go(fauna, view, a, founder, to, ring, 0.0))
}

/// What a pup reads of a grown packmate it senses now ([`pup_trail`]).
struct Carer {
    id: u64,
    /// Where it senses it, and how far its eye is from it.
    x: f64,
    z: f64,
    d_m: f64,
    /// Seen (not only heard or felt).
    seen: bool,
    /// Walking out: hungry (its eating latch), moving no faster than its cruise, its heading
    /// away from the pup's den.
    walks_out: bool,
    /// Running: its forward above cruise (a rush or a sprint: a hunt).
    runs: bool,
}

/// **BONDS-PUPFOLLOW, a pup trails its carer out to a kill** (Wrysk 2026-12-05: pups follow a
/// carer out to a known kill, "i mean i had imagined 2 tbh"; the howl path stays). A hungry pup
/// old enough to travel `a`, within `den_radius_m` of its den centre `(dcx, dcz)`, that SEES a
/// grown packmate (by odour, [`crate::pack::packmate`]; not a dependent) WALKING OUT
/// (that one's eating latch on, its held forward above 0 and at most 1, cruise, and its sensed
/// heading pointing away from the den centre) takes it as its carer ([`Hound::carer`], its own
/// memory). It reads nothing of the carer's memory: where it goes is wherever the carer walks.
/// Trailing, it walks after the carer by its litter's wading way (`pup_way_to`) and stands,
/// facing it, within `pup_follow_m` of it. It gives the carer up and `None` (the caller's
/// home rule walks it back) when: the carer RUNS (sensed by any sense, held forward above 1:
/// a hunt is no place for a pup), the pup is `reach_m` (`pup_kill_m`) or farther from the den,
/// it has not sensed the carer for `pup_follow_lost_s` (until then it walks to where it last
/// sensed it), or it has no wading way there. A feeding carer in sight is the existing
/// [`pup_feasts`] escort's, which comes first. `pup_follow_m` 0: no trail.
#[allow(clippy::too_many_arguments)]
fn pup_trail(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    founder: crate::Founder,
    a: &Animal,
    pk: &Pack,
    geometry: &crate::Body,
    h: &crate::Hunter,
    (dcx, dcz): (f64, f64),
    d_den: f64,
    reach_m: f64,
    lost_s: f64,
) -> Option<Actions> {
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let mem = memory(fauna, a.id);
    let give_up = |fauna: &mut crate::live::Cx<'_>| {
        if let Some(m) = fauna.side.hounds.get_mut(&a.id) {
            m.carer = None;
        }
    };
    if !(pk.pup_follow_m > 0.0) || (mem.carer.is_none() && d_den > pk.den_radius_m) {
        if mem.carer.is_some() {
            give_up(fauna);
        }
        return None;
    }
    let carers: Vec<Carer> = {
        let see = fauna.see();
        see.percept(a.id).map_or_else(Vec::new, |p| {
            p.tracks()
                .iter()
                .filter_map(|t| {
                    if !t.known || t.class != class::KIN || t.id == a.id || age_s(t, now) > lost_s {
                        return None;
                    }
                    let b = see.animal_by_id(t.id)?;
                    if crate::social::dependent(&see.config, b) || !crate::pack::packmate(&see, a.id, b.id) {
                        return None;
                    }
                    let fwd = b.founder_state.held.forward;
                    let (ox, oz) = ring.delta((dcx, dcz), (t.x, t.z));
                    let away = ox * t.heading.sin() + oz * t.heading.cos() > 0.0;
                    Some(Carer {
                        id: b.id,
                        x: t.x,
                        z: t.z,
                        d_m: t.d_m,
                        seen: t.modes & SIGHT != 0,
                        walks_out: b.eating && fwd > 0.0 && fwd <= 1.0 && away,
                        runs: fwd > 1.0,
                    })
                })
                .collect()
        })
    };
    let carer = match mem.carer {
        Some(c) => c,
        None => {
            let c = carers.iter().filter(|c| c.seen && c.walks_out && !c.runs).min_by(|p, q| p.d_m.total_cmp(&q.d_m).then(p.id.cmp(&q.id)))?;
            c.id
        }
    };
    if d_den >= reach_m {
        give_up(fauna);
        return None;
    }
    let (tx, tz) = match carers.iter().find(|c| c.id == carer) {
        Some(c) if c.runs => {
            give_up(fauna);
            return None;
        }
        Some(c) => {
            let m = fauna.side.hounds.entry(a.id).or_default();
            m.carer = Some(carer);
            m.carer_at = [c.x, c.z];
            m.carer_tick = now;
            (c.x, c.z)
        }
        None if now.saturating_sub(mem.carer_tick) as f64 * DT > pk.pup_follow_lost_s.max(0.0) => {
            give_up(fauna);
            return None;
        }
        None => (mem.carer_at[0], mem.carer_at[1]),
    };
    if gap(a.pose.x, a.pose.z, tx, tz, ring).2 <= pk.pup_follow_m {
        return Some(face_point(a, tx, tz, ring, 0.0));
    }
    let v = view.config.voxel_m;
    let graph = fauna.pack_routes(view, founder);
    let (own_r, _) = node_radii(geometry, h, v);
    let col = |m: f64, n: u32| ((m / v).floor() as i64).rem_euclid(i64::from(n.max(1))) as u32;
    let guess = Site { x: col(tx, view.config.width), y: a.site.y, z: col(tz, view.config.depth) };
    let way = graph.node_near(guess, (tx, tz), own_r + 1).and_then(|n| pup_way_to(fauna, view, founder, a, graph.faces[n]));
    let Some(to) = way else {
        give_up(fauna);
        return None;
    };
    Some(route_go(fauna, view, a, founder, to, ring, 0.0))
}

/// **The Veilhound's tactic** (module note) for pack body `i`, over its own heuristic's
/// `held` actions. `None` leaves them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tactic(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    clock_on: bool,
    daylight: f64,
    held: Actions,
    occupancy: Option<crate::senses::Occ<'_>>,
) -> Option<Actions> {
    let a = fauna.animals[i];
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let pk = phys.pack?;
    // TEMPERAMENT: its own tactics, its dials on the lineage's.
    let tac = crate::temperament::Dials::of(&fauna.config, &a).tactics(&pk.tactics);
    let h = phys.active_hunter()?;
    // BONDS stage 1: its own den; a hound with none hunts alone and rests in the field (its
    // own face stands for the den: it is always home).
    let den_held = crate::pack::den_of(fauna, a.id);
    let den = den_held.unwrap_or(a.site);
    let own = a.id;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (dcx, dcz) = centre(den, v);
    let d_den = distance(&a, dcx, dcz, ring);
    let geometry = phys.body_at(a.body);
    let now = fauna.tick;
    let id = a.id;
    fauna.side.hound_teach.remove(&id);
    // REMAINS: a carcass is a dead body, by remains id: there while it holds organic matter
    // ([`lying`]), at the face it lies on now; at it when this hound's mouth reaches it.
    let feast_left = |fauna: &crate::live::Cx<'_>, c: u64| lies_at(fauna, c).is_some();
    let at_feast = |fauna: &crate::live::Cx<'_>, c: u64| mouth_on(fauna, view, &a, c);
    let eat = Actions { forward: 0.0, turn: 0.0, feed: 1.0 };
    let in_den = |fauna: &crate::live::Cx<'_>, c: u64| {
        lies_at(fauna, c).is_some_and(|s| {
            let (x, z) = centre(s, v);
            let (dx, dz) = ring.delta((dcx, dcz), (x, z));
            (dx * dx + dz * dz).sqrt() <= pk.den_radius_m
        })
    };
    // Where dead body `c` lies, as the point a hound measures to (its face's centre; far
    // away once it is gone).
    let at = |fauna: &crate::live::Cx<'_>, c: u64| lies_at(fauna, c).map_or((f64::INFINITY, f64::INFINITY), |s| centre(s, v));

    // A hungry pup keeps its den-radius path, or follows a visible feeding adult out.
    if crate::social::dependent(&fauna.config, &a) {
        label(fauna, id, "den", Subject::None);
        // BONDS stage 1, the orphan rule: a dependent that has met no carer for `orphan_days`
        // follows the nearest grown hound it sees (any group's), so it reaches a den and is fed.
        let orphan = crate::bonded::orphan(fauna, &a);
        if orphan {
            let lost = phys.intent.subject_lost_s;
            let lead = fauna.percept(id).and_then(|p| {
                p.tracks()
                    .iter()
                    .filter(|t| t.known && t.class == class::KIN && t.modes & SIGHT != 0 && age_s(t, now) <= lost && !looks_young(&fauna.config, &tac, t))
                    .min_by(|x, y| x.d_m.total_cmp(&y.d_m).then(x.id.cmp(&y.id)))
                    .copied()
            });
            if let Some(t) = lead {
                label(fauna, id, "follow", Subject::None);
                return Some(go_to(&a, t.x, t.z, ring, pk.rest_radius_m.max(geometry.length_m), 0.0));
            }
        }
        // BONDS-PUPFLEE (Wrysk 2026-12-05, "pups run home when strangers show up"): a pup with a
        // den, not an orphan (that one seeks out any grown hound), that senses a grown
        // Veilhound not of its pack, or did within `pup_flee_hold_s` ([`pup_alarmed`]),
        // keeps to its den: outside `den_radius_m` it drops what it is doing, hungry or not, and
        // runs home at its sprint; within it, it sets out for no kill and no howl (below).
        let alarmed = den_held.is_some() && !orphan && pup_alarmed(fauna, &a, &tac, &pk, phys.intent.subject_lost_s);
        if alarmed && d_den > pk.den_radius_m {
            let top = crate::gait::sprint_forward(&fauna.config, founder);
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, den);
            return Some(if routed {
                route_run(fauna, view, &a, founder, to, ring, top, 0.0)
            } else {
                let act = go_to(&a, to.0, to.1, ring, 0.0, 0.0);
                Actions { forward: act.forward * top, ..act }
            });
        }
        // BONDS-EAT (Wrysk 2026-12-05, "pups can come out of the den to eat at the kill"): a
        // pup old enough to travel ([`pup_travels`]) goes to a kill within `pup_kill_m` of its
        // den; a younger one keeps to `pup_feast_m` and is fed at the den.
        let travels = pup_travels(&pk, &a);
        let reach_m = if travels { pk.pup_kill_m.max(pk.pup_feast_m) } else { pk.pup_feast_m };
        if travels && !alarmed && let Some(go) = go_drink(fauna, i, view) {
            return Some(go);
        }
        if travels {
            remember_howl(fauna, id);
        }
        if a.eating {
            crate::perception::refresh(fauna, i, view, None, crate::perception::Want { carcasses: true, ..Default::default() });
            // Seeing an adult feed reveals that carcass even beyond the pup's own scan.
            let escorted = pup_feasts(fauna, &a, view);
            let near = fauna.percept(id).and_then(|p| p.carcass_ids().chain(escorted.iter().copied()).filter(|&c| {
                let (x, z) = at(fauna, c);
                let (dx, dz) = ring.delta((dcx, dcz), (x, z));
                // BONDS-PUPFLEE: alarmed, only a carcass within the den.
                feast_left(fauna, c) && (in_den(fauna, c) || (!alarmed && (dx * dx + dz * dz).sqrt() <= reach_m && escorted.contains(&c)))
            }).min_by(|p, q| {
                let (px, pz) = at(fauna, *p);
                let (qx, qz) = at(fauna, *q);
                distance(&a, px, pz, ring).total_cmp(&distance(&a, qx, qz, ring)).then(p.cmp(q))
            }));
            if let Some((fc, fs)) = near.and_then(|c| lies_at(fauna, c).map(|s| (c, s))) {
                if at_feast(fauna, fc) {
                    label(fauna, id, "feed", Subject::None);
                    return Some(eat);
                }
                if let Some(to) = pup_way_to(fauna, view, founder, &a, fs) {
                    label(fauna, id, "feed", Subject::None);
                    return Some(route_go(fauna, view, &a, founder, to, ring, 1.0));
                }
            }
            // BONDS-EAT: no feeding packmate in sight, a regroup howl of its pack (the pack at
            // a kill) heard within `howl_keep_s`, from beyond the nursery and within
            // `pup_kill_m` of the den: it walks there by its litter's wading way, where the
            // feeding adults are its escort. Reached (within `follow_m`), that howl is spent.
            if travels && tac.heed_howl && !alarmed {
                if let Some(act) = pup_to_howl(fauna, view, founder, &a, &tac, &pk, &geometry, &h, (dcx, dcz), reach_m) {
                    label(fauna, id, "follow", Subject::None);
                    return Some(act);
                }
            }
            // BONDS-PUPFOLLOW (Wrysk 2026-12-05, pups follow a carer out to a kill): no feeding
            // packmate in sight and no howl to walk to, a travelling pup trails a grown packmate
            // it saw walk out from the den hungry, at a walk, within `pup_kill_m` ([`pup_trail`]).
            if travels && !alarmed {
                let lost = phys.intent.subject_lost_s;
                if let Some(act) = pup_trail(fauna, view, founder, &a, &pk, &geometry, &h, (dcx, dcz), d_den, reach_m, lost) {
                    label(fauna, id, "follow", Subject::None);
                    return Some(act);
                }
            }
        }
        // BONDS-PUPFOLLOW: sated, too young or alarmed, it trails no one.
        if !(a.eating && travels && !alarmed) {
            if let Some(m) = fauna.side.hounds.get_mut(&id) {
                m.carer = None;
            }
        }
        if d_den > 0.5 * pk.den_radius_m {
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, den);
            return Some(if routed { route_go(fauna, view, &a, founder, to, ring, 0.0) } else { go_to(&a, to.0, to.1, ring, 0.0, 0.0) });
        }
        return Some(Actions { forward: 0.0, turn: held.turn, feed: held.feed });
    }

    crate::perception::refresh(fauna, i, view, occupancy, crate::perception::Want { scent: true, carcasses: true, ..Default::default() });
    let lost_s = phys.intent.subject_lost_s;
    observe_kicks(fauna, id);
    remember_howl(fauna, id);
    let hungry = a.eating || a.emergency;
    // HOUND-WOUND: wounded at `lie_up_wound` it starts no hunt until healed under
    // `hunt_again_wound` (its own body, [`lies_up`]).
    let (laid_up, newly_laid_up) = note_lying_up(fauna, id, &tac, a.wound.max(0.0));
    // VH-MEND: starved `desperate_s` lying up, hunger gets it up: it hunts despite the wound
    // (still lying up by the wound rule: fed out of the emergency, it lies up again).
    let desperate = note_starving(fauna, &a, &tac) && laid_up;
    let barred = laid_up && !desperate;

    // VH-FEED-KICK: a kicker that guards or kicked it, near: away first — off the carcass,
    // out of the rest or the walk home; on a hunt, from any kicker but the hunted lineage's.
    note_kickers(fauna, i, &tac);
    let hunting = memory(fauna, id).target.and_then(|t| fauna.percept(id).and_then(|p| p.track(t)).map(|k| k.lineage));
    // Follow-up 2: a hungry hound off a hunt that judges the carcass it would feed at worth the
    // kicks of the kickers over it ([`weigh_carcass`]) goes, and is not kept clear of them.
    // Follow-up 3: a carcass it gave up to a kicker is shunned for `shun_s` ([`shuns_carcass`]).
    let (feed_site, weighed): (Option<(u64, Site)>, Option<Weighed>) = {
        let mem = memory(fauna, id);
        let resting_off = mem.gave_up_tick > 0 && now.saturating_sub(mem.gave_up_tick) as f64 * DT < tac.rest_s;
        let feeds = a.eating && (a.emergency || !wants_rest(fauna, i, view, clock_on, daylight)) && !mem.committed && !resting_off;
        let scan = fauna.config.hunt.carcass_scan_m.max(0.0);
        let c = feeds.then(|| mem.carcass.filter(|&c| feast_left(fauna, c) && !shuns_carcass(&a, &mem, c, now))).flatten().or_else(|| {
            feeds.then(|| fauna.percept(id).and_then(|p| {
                p.carcass_ids()
                    .filter(|&c| feast_left(fauna, c) && !shuns_carcass(&a, &mem, c, now))
                    .map(|c| {
                        let (x, z) = at(fauna, c);
                        (distance(&a, x, z, ring), c)
                    })
                    .filter(|&(d, _)| d <= scan)
                    .min_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)))
                    .map(|(_, c)| c)
            }))
            .flatten()
        });
        let lies = c.and_then(|c| lying(fauna, c).map(|l| (c, l)));
        (lies.map(|(c, (s, _))| (c, s)), lies.and_then(|(_, (s, carrion))| weigh_carcass(fauna, i, &tac, s, carrion, v, ring)))
    };
    let dared: Vec<u64> = weighed.as_ref().filter(|w| w.dare).map(|w| w.over.clone()).unwrap_or_default();
    if let Some((act, k)) = keep_clear_but(fauna, i, view, &tac, hunting, ring, &dared) {
        // Follow-up 3: walked off the carcass it would feed at by a kicker over it that it
        // judges not worth the kicks: the carcass is given up (shunned, rest off).
        if let (Some(cs), Some(w)) = (feed_site, weighed.as_ref().filter(|w| !w.dare && !a.emergency)) {
            let act = give_up_carcass(fauna, i, view, &tac, &pk, &h, &geometry, den, cs, &w.kicker);
            return Some(act);
        }
        label(fauna, id, "give_up", Subject::of_track(&k));
        return Some(act);
    }

    // BONDS P4: a grown hound it does not hold as a packmate, near: the meeting ladder.
    if let Some(act) = meeting(fauna, i, view, &tac, &pk, &h, &geometry, den_held, lost_s) {
        return Some(act);
    }

    if a.drinking && free_to_drink(fauna, &a)
        && let Some(go) = go_drink(fauna, i, view)
    {
        return Some(go);
    }

    // Fed or out of phase: home to rest; a hunt in hand is dropped. BONDS-GORGE: a hound
    // kept up by its hunger ([`crate::pack::stays_up`]: one that searches, or one gorging at
    // a carcass) is never out of phase ([`wants_rest`]): it hunts or eats, and rests once fed.
    if !a.emergency && (wants_rest(fauna, i, view, clock_on, daylight) || !a.eating) {
        drop_hunt(fauna, i, crate::ChaseEnd::Spent);
        if must_walk_home(fauna, i, view) {
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, den);
            if routed {
                label(fauna, id, "den", Subject::None);
                return Some(route_go(fauna, view, &a, founder, to, ring, 0.0));
            }
        }
        label(fauna, id, "rest", Subject::None);
        return Some(Actions::REST);
    }

    // BONDS-ODOUR (Wrysk 2026-12-06, "in lean times parents cut their grown young off kills"):
    // a lean parent at a kill warns off a grown young of its own by display; a young so warned
    // keeps clear of it. Neither strikes, and the young stays of the pack.
    if let Some(act) = lean_warning(fauna, i, view, &tac, lost_s, ring) {
        return Some(act);
    }
    if let Some(act) = warned_off(fauna, i, &tac, lost_s, ring) {
        return Some(act);
    }

    // BONDS-STAY (Wrysk 2026-12-05, "she stays and is fed like wolves do"): a carrier near
    // term and a mother with young under the travel age hold the den ([`crate::pack::holds_den`],
    // PIT-2's litter at the den): hungry, it stays home eating a carcass it knows within its
    // reach of the den and is fed there by its packmates ([`crate::pack::provision`]); only
    // its emergency takes it out, and it comes home once that clears.
    // BONDS-BATCH2 (Wrysk 2026-12-06, "she may go to a meal she knows of within the 10 m her
    // young pups can reach, and they come with her"): its reach is `pup_feast_m` about the den
    // centre (never less than `den_radius_m`), the ring a young pup may walk to a carcass in
    // ([`pup_feasts`]: a hungry young pup that sees her feeding there goes to her). A meal it
    // knows: a carcass it remembers or senses, or (none of those in reach) a regroup howl of
    // its own pack it heard from inside the ring ([`meal_known`]'s reading). Fed, it walks
    // straight home (the fed rule above). OPEN: a carrier near term gets the same reach (one
    // rule for whatever holds the den); whether only a nursing mother should is undecided.
    if !a.emergency && crate::pack::holds_den(fauna, &a) {
        drop_hunt(fauna, i, crate::ChaseEnd::Spent);
        label(fauna, id, "den", Subject::None);
        let reach_m = pk.den_radius_m.max(pk.pup_feast_m);
        let in_ring = |x: f64, z: f64| {
            let (dx, dz) = ring.delta((dcx, dcz), (x, z));
            (dx * dx + dz * dz).sqrt() <= reach_m
        };
        if a.eating {
            let mem = memory(fauna, id);
            let mut sites: Vec<(f64, u64)> = mem
                .carcass
                .into_iter()
                .chain(fauna.percept(id).map(|p| p.carcass_ids().collect::<Vec<_>>()).unwrap_or_default())
                .filter(|&c| lies_at(fauna, c).is_some_and(|s| {
                    let (x, z) = centre(s, v);
                    in_ring(x, z)
                }) && feast_left(fauna, c) && !shuns_carcass(&a, &mem, c, now))
                .map(|c| {
                    let (x, z) = at(fauna, c);
                    (distance(&a, x, z, ring), c)
                })
                .collect();
            sites.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
            // Follow-up 2: one under a kicker not worth its kicks is left out; with only
            // those, it gives the nearest up (follow-up 3), or in an emergency waits off it.
            let held_off: Vec<(u64, Track)> = sites.iter().filter_map(|&(_, c)| holds_off(fauna, i, &tac, c, v, ring).map(|k| (c, k))).collect();
            if !sites.is_empty() && held_off.len() == sites.len() {
                let (c, k) = held_off[0];
                let s = lies_at(fauna, c).expect("a carcass weighed lies somewhere");
                if !a.emergency {
                    let act = give_up_carcass(fauna, i, view, &tac, &pk, &h, &geometry, den, (c, s), &k);
                    return Some(act);
                }
                label(fauna, id, "give_up", Subject::of_track(&k));
                return Some(wait_off(&a, s, v, ring));
            }
            sites.retain(|(_, c)| !held_off.iter().any(|(h, _)| h == c));
            if let Some(&(_, c)) = sites.first() {
                label(fauna, id, "feed", Subject::None);
                if at_feast(fauna, c) {
                    return Some(eat);
                }
                if fauna.config.hunt.meal_first {
                    if let Some(go) = crate::hunt::meal_step_to(fauna, i, view, c) {
                        return Some(go);
                    }
                } else {
                    let (x, z) = at(fauna, c);
                    return Some(go_to(&a, x, z, ring, 0.0, 1.0));
                }
            }
            // BONDS-BATCH2: no carcass in reach that it knows, a regroup howl of its own pack
            // (a packmate's feast call, [`remember_howl`]) heard within `howl_keep_s` from inside
            // the ring, farther than `follow_m`: it walks there, where its scan finds the meal.
            if sites.is_empty() && tac.heed_howl && mem.howl_tick > 0 && now.saturating_sub(mem.howl_tick) as f64 * DT <= tac.howl_keep_s && in_ring(mem.howl[0], mem.howl[1]) && gap(a.pose.x, a.pose.z, mem.howl[0], mem.howl[1], ring).2 > tac.follow_m
                // VH-POINTS: the walk keeps off foreign ground ([`call_walk_keeps_off`]).
                && !call_walk_keeps_off(fauna, view, &a, &tac, &pk, den, (mem.howl[0], mem.howl[1])) {
                label(fauna, id, "feed", Subject::None);
                return Some(walk_to(fauna, view, founder, &a, &geometry, &h, &pk, (mem.howl[0], mem.howl[1]), a.site.y, 1.0, tac.follow_m, 0.0));
            }
        }
        if d_den > 0.5 * pk.den_radius_m {
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, den);
            let go = if routed { route_go(fauna, view, &a, founder, to, ring, 0.0) } else { go_to(&a, to.0, to.1, ring, 0.0, 0.0) };
            return Some(go);
        }
        return Some(Actions::REST);
    }
    if hungry {
        fauna.ledger_mut().pack_hungry_samples += 1;
    }

    // ---- the hunt in hand: killed, lost, given up.
    let mut mem = memory(fauna, id);
    if let Some(tid) = mem.target {
        let sensed = fauna.percept(id).and_then(|p| p.track(tid).copied());
        let last = fauna.percept(id).map(|p| p.focus).filter(|f| f.known && f.id == tid);
        let lastk = sensed.or(last);
        // Gone from its senses with its own dead body (REMAINS: the record keeps the dead
        // animal's id) known to it where it was last sensed: its kill. Another body lying
        // there (a bystander, an older kill) is not its prey.
        let kill = if sensed.is_none() {
            lastk.and_then(|k| {
                fauna.percept(id).and_then(|p| p.carcass_ids().filter(|&c| c == tid && feast_left(fauna, c)).find(|&c| {
                    let (x, z) = at(fauna, c);
                    gap(k.x, k.z, x, z, ring).2 <= tac.kill_site_m
                }))
            })
        } else {
            None
        };
        if let Some(c) = kill {
            mem.drop_target();
            mem.carcass = Some(c);
            fauna.side.hounds.insert(id, mem);
            bookkeep_end(fauna, i, tid, crate::ChaseEnd::Killed);
            // BONDS-EAT (Wrysk 2026-12-05, "eat at the kill like wolves do"): the kill stays
            // where it fell; the pack eats there and carries food home in the stomach.
            bookkeep_feast(fauna, id, c);
        } else if lastk.is_none_or(|k| age_s(&k, now) > lost_s) {
            mem.drop_target();
            mem.shun(tid, now + cubarium_voxel::ticks_at_least_one(tac.shun_s));
            fauna.side.hounds.insert(id, mem);
            bookkeep_end(fauna, i, tid, crate::ChaseEnd::Lost);
        } else if let Some(k) = lastk {
            // Progress and the velocity estimate, from its own sightings: closing by
            // `progress_m` past its nearest so far (a breakaway out of contact restarts the
            // measure), or the target newly limping.
            let d = distance(&a, k.x, k.z, ring);
            if mem.best_m <= pk.close_in_m && d > pk.close_in_m {
                mem.best_m = d;
            }
            if d <= mem.best_m - tac.progress_m || (k.lame && !mem.saw_lame) {
                mem.best_m = d;
                mem.progress_tick = now;
            }
            mem.saw_lame = k.lame;
            if k.tick > mem.last_tick && mem.last_tick > 0 {
                let dt = (k.tick - mem.last_tick) as f64 * DT;
                let (dx, dz, _) = gap(mem.last[0], mem.last[1], k.x, k.z, ring);
                if dt > 0.0 {
                    mem.vel = [dx / dt, dz / dt];
                }
            }
            if k.tick > mem.last_tick {
                mem.last = [k.x, k.z];
                mem.last_tick = k.tick;
            }
            if !k.moving {
                mem.vel = [0.0, 0.0];
            }
            fauna.side.hounds.insert(id, mem);
            fauna.side.percepts.entry(id).or_default().set_focus(tid, now);
            if mem.committed {
                let s = assess_of(fauna, i, tid).map_or(f64::NEG_INFINITY, |p| p.assess.value);
                let stalled = now.saturating_sub(mem.progress_tick) as f64 * DT;
                // VH-MEND: a desperate hound's own wound does not give its chase up.
                let gt = if desperate { Tactics { give_up_wound: f64::INFINITY, ..tac } } else { tac };
                if let Some(why) = give_up(&gt, &Me::of(fauna, &a), s, stalled) {
                    let act = start_give_up(fauna, i, view, own, &tac, &pk, &h, &geometry, k, why);
                    return Some(act);
                }
            } else if barred {
                // HOUND-WOUND: a test in hand is broken off (it would end in a commitment).
                let act = start_give_up(fauna, i, view, own, &tac, &pk, &h, &geometry, k, GiveUp::Wound);
                return Some(act);
            }
        }
    }
    let mut mem = memory(fauna, id);

    // ---- given up: home or walk off and rest, for `rest_s`.
    if mem.gave_up_tick > 0 && now.saturating_sub(mem.gave_up_tick) as f64 * DT < tac.rest_s {
        let act = rest_off(fauna, i, view, &tac, &pk, &h, &geometry, mem, den);
        label(fauna, id, "give_up", Subject::None);
        return Some(act);
    }

    // ---- a carcass it knows: feed (and howl the pack to it once).
    if !mem.committed {
        let known = mem.carcass.and_then(|c| lies_at(fauna, c).map(|s| (c, s)));
        if mem.carcass.is_some() && known.is_none() {
            mem.carcass = None;
            fauna.side.hounds.insert(id, mem);
        }
        // Follow-up 3: one it gave up to a kicker it keeps in mind, shunned for `shun_s`.
        if let Some((c, s)) = known.filter(|&(c, _)| !shuns_carcass(&a, &mem, c, now)) {
            // Follow-up 2: a carcass under a kicker not worth its kicks: given up (follow-up
            // 3), or in an emergency waited out off it.
            if let Some(k) = holds_off(fauna, i, &tac, c, v, ring) {
                if !a.emergency {
                    let act = give_up_carcass(fauna, i, view, &tac, &pk, &h, &geometry, den, (c, s), &k);
                    return Some(act);
                }
                label(fauna, id, "give_up", Subject::of_track(&k));
                return Some(wait_off(&a, s, v, ring));
            }
            if at_feast(fauna, c) {
                let call = call_kind(fauna, i, REGROUP_HOWL);
                teach(fauna, id, "feed", "feed", Subject::None, call);
                return Some(eat);
            }
            if let Some(go) = if fauna.config.hunt.meal_first { crate::hunt::meal_step_to(fauna, i, view, c) } else {
                let (x, z) = centre(s, v);
                Some(go_to(&a, x, z, ring, 0.0, 1.0))
            } {
                label(fauna, id, "feed", Subject::None);
                return Some(go);
            }
        }
        if mem.target.is_none() {
            // Follow-up 2: the carcasses it senses under a kicker not worth its kicks are left
            // out; with only those, it gives the nearest up (follow-up 3; in an emergency it
            // waits off it). Those it shuns (follow-up 3) are left out.
            let scan = fauna.config.hunt.carcass_scan_m.max(0.0);
            let mut sensed: Vec<(f64, u64)> = fauna
                .percept(id)
                .map(|p| {
                    p.carcass_ids()
                        .filter(|&c| feast_left(fauna, c))
                        .map(|c| {
                            let (x, z) = at(fauna, c);
                            (distance(&a, x, z, ring), c)
                        })
                        .filter(|&(d, _)| d <= scan)
                        .collect()
                })
                .unwrap_or_default();
            sensed.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
            let shunned = sensed.iter().any(|&(_, c)| shuns_carcass(&a, &mem, c, now));
            sensed.retain(|&(_, c)| !shuns_carcass(&a, &mem, c, now));
            let held_off: Vec<(u64, Track)> = sensed.iter().filter_map(|&(_, c)| holds_off(fauna, i, &tac, c, v, ring).map(|k| (c, k))).collect();
            let step = if held_off.is_empty() && !shunned {
                crate::hunt::meal_step(fauna, i, view)
            } else if let Some(&(_, c)) = sensed.iter().find(|(_, c)| !held_off.iter().any(|(h, _)| h == c)) {
                crate::hunt::meal_step_to(fauna, i, view, c)
            } else if let Some(&(c, k)) = held_off.first() {
                let s = lies_at(fauna, c).expect("a carcass weighed lies somewhere");
                if !a.emergency {
                    let act = give_up_carcass(fauna, i, view, &tac, &pk, &h, &geometry, den, (c, s), &k);
                    return Some(act);
                }
                label(fauna, id, "give_up", Subject::of_track(&k));
                return Some(wait_off(&a, s, v, ring));
            } else {
                None
            };
            // SCENT-CARRION: a trail that brought a carcass into its scan has found it.
            let on_trail = memory(fauna, id).trail;
            if on_trail[0] > 0 && !sensed.is_empty() {
                fauna.side.hounds.entry(id).or_default().trail = [0, 0];
                if now.saturating_sub(on_trail[1]) <= 2 * founder.manifest().cadence_ticks().max(1) {
                    fauna.ledger_mut().carrion_trail_finds += 1;
                }
            }
            // SCENT-CARRION: none in its scan, none it shuns there: the carrion it smells,
            // which it walks up as to a carcass it knows (a carcass before a new hunt).
            let step = if step.is_none() && sensed.is_empty() && !shunned {
                carrion_trail(fauna, i, ring).map(|(x, z)| go_to(&a, x, z, ring, 0.0, 0.0))
            } else {
                step
            };
            if let Some(go) = step {
                // The carcass it fed at becomes one it knows.
                let left = fauna.config.founder(founder).dead_left(founder);
                let fed_at = crate::body::mouth_remains(&fauna.remains, view, &crate::body::mouth_columns(view, &a.pose, &geometry), a.site.y, left).map(|(c, _)| c);
                if let Some(c) = fed_at {
                    fauna.side.hounds.entry(id).or_default().carcass = Some(c);
                }
                label(fauna, id, "feed", Subject::None);
                return Some(go);
            }
        }
    }

    // ---- HOUND-WOUND: lying up, no hunt in hand: no new one; to the pack's howl or lie up.
    if barred && mem.target.is_none() {
        if newly_laid_up {
            // The point it walks off from once the kicker is out of its senses and memory:
            // where that kicker stood, or (none) where it lies up.
            let at = retreat_from(fauna, i, &tac, ring).map_or([a.pose.x, a.pose.z], |k| [k.x, k.z]);
            fauna.side.hounds.entry(id).or_default().gave_up_at = at;
        }
        let act = lie_up(fauna, i, view, &tac, &pk, &h, &geometry, den);
        return Some(act);
    }

    // ---- a hunt cue it hears: adopt the caller's quarry, with its own track on it.
    if mem.target.is_none() && tac.heed_cue {
        let keep = phys.calls.keep_s;
        if let Some(r) = cue_heard(fauna, id, keep) {
            if let Some(q) = adopt_from_cue(fauna, id, &r, &tac, lost_s, ring) {
                if let Some(p) = assess_of(fauna, i, q).filter(|p| !mem.shuns(q, now) && p.assess.value >= tac.test_floor) {
                    commit(fauna, i, &p, &tac);
                    mem = memory(fauna, id);
                }
            }
        }
    }

    // ---- a new target: the best it senses.
    if mem.target.is_none() {
        // The best it senses whose strike face it can walk to within the chase.
        let mut no: Vec<u64> = Vec::new();
        let mut pick = None;
        while let Some(p) = choose(fauna, i, &no) {
            if reachable(fauna, view, founder, &pk, &geometry, &h, &a, &p.track) {
                pick = Some(p);
                break;
            }
            no.push(p.track.id);
            if no.len() >= 4 {
                break;
            }
        }
        if let Some(p) = pick {
            if p.assess.in_group && p.assess.value >= tac.test_floor {
                // A group: test it.
                fauna.ledger_mut().hound_tests += 1;
                bookkeep_take(fauna, i, p.track.id);
                let mm = fauna.side.hounds.entry(id).or_default();
                mm.target = Some(p.track.id);
                mm.committed = false;
                mm.test = TestPhase::Approach;
                mm.phase_tick = now;
                mm.since_tick = now;
                mm.best_m = distance(&a, p.track.x, p.track.z, ring);
                mm.progress_tick = now;
                mm.last = [p.track.x, p.track.z];
                mm.last_tick = p.track.tick;
                fauna.side.percepts.entry(id).or_default().set_focus(p.track.id, now);
            } else if !p.assess.in_group && p.assess.value >= tac.commit_value {
                // A lone prey worth it: stalk it (committed: it is the hunt).
                commit(fauna, i, &p, &tac);
            }
        }
        mem = memory(fauna, id);
    }

    // ---- the test.
    if mem.target.is_some() && !mem.committed {
        let act = test_step(fauna, i, view, own, &tac, &pk, &h, &geometry, mem);
        return Some(act);
    }

    // ---- the chase: score the committed intents, hold one, run its skill.
    if let (Some(tid), true) = (mem.target, mem.committed) {
        // After its commitment expires, a prey worth `switch_ratio` times it may take the hunt.
        if now >= mem.until_tick {
            let cur = assess_of(fauna, i, tid).map_or(f64::NEG_INFINITY, |p| p.assess.value);
            // HOUND-WOUND: lying up, it switches to no new prey (the chase runs on).
            if let Some(q) = choose(fauna, i, &[tid]).filter(|_| !barred).filter(|q| q.assess.value >= tac.switch_ratio * cur.max(1e-9) && q.assess.value >= tac.commit_value) {
                let old = tid;
                fauna.side.hounds.entry(id).or_default().drop_target();
                bookkeep_end(fauna, i, old, crate::ChaseEnd::Switched);
                commit(fauna, i, &q, &tac);
            } else {
                fauna.side.hounds.entry(id).or_default().until_tick = now + cubarium_voxel::ticks_at_least_one(tac.commit_s);
            }
            mem = memory(fauna, id);
        }
        if let Some(act) = chase(fauna, i, view, own, &tac, &pk, &h, &geometry, mem) {
            return Some(act);
        }
    }

    // ---- search.
    let act = search(fauna, i, view, fv, &tac, &pk, &h, &geometry, held, occupancy, den);
    Some(act)
}

// ------------------------------------------------------------------ lean parents (BONDS-ODOUR)

/// Whether body `young` is a young of body `parent` by the pedigree ([`crate::kin`]).
fn young_of(fauna: &(impl crate::live::AsSee + ?Sized), young: u64, parent: u64) -> bool {
    let see = fauna.see();
    see.side.kin().get(&young).is_some_and(|k| k.parents.contains(&parent))
}

/// Whether grown hound `a` is lean: its reserve, less what it holds back, under `lean_reserve`
/// of its cap.
fn lean(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, tac: &Tactics) -> bool {
    let see = fauna.see();
    let Some(f) = a.founder else { return false };
    1.0 - crate::step::hunger(a, &see.config.founder(f).core) < tac.lean_reserve
}

/// **A lean parent at a kill warns off its grown young** (BONDS-ODOUR; Wrysk 2026-12-06,
/// decided: "in lean times parents cut their grown young off kills"; wolves restrict older
/// young's food when it is scarce): grown hound `i`, lean ([`lean`]) with its mouth on a dead
/// body it knows or senses, sensing (fresh within `lost_s`) a grown young of its own by the
/// pedigree within `lean_warn_m`, stops feeding and stands facing the nearest (a display, no
/// strike), writing it and the tick to its own memory ([`Hound::warns`]). `None`: no warning.
fn lean_warning(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, lost_s: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Actions> {
    let ring = ring.into();
    let a = fauna.animals[i];
    let now = fauna.tick;
    if !(tac.lean_reserve > 0.0) || !lean(fauna, &a, tac) {
        return None;
    }
    let lineage = a.founder?.index() as u8;
    let young = {
        let see = fauna.see();
        let p = see.percept(a.id)?;
        let at_kill = memory(&see, a.id).carcass.into_iter().chain(p.carcass_ids()).any(|c| mouth_on(&see, view, &a, c));
        if !at_kill {
            return None;
        }
        p.tracks()
            .iter()
            .filter(|t| t.known && t.class == class::KIN && t.lineage == lineage && t.id != a.id && age_s(t, now) <= lost_s)
            .filter(|t| gap(a.pose.x, a.pose.z, t.x, t.z, ring).2 <= tac.lean_warn_m)
            .filter(|t| see.animal_by_id(t.id).is_some_and(|b| !crate::social::dependent(&see.config, b)) && young_of(&see, t.id, a.id))
            .min_by(|x, y| x.d_m.total_cmp(&y.d_m).then(x.id.cmp(&y.id)))
            .copied()?
    };
    let mut mem = memory(fauna, a.id);
    mem.warns = Some(young.id);
    mem.warn_tick = now;
    fauna.side.hounds.insert(a.id, mem);
    label(fauna, a.id, "feed", Subject::of_track(&young));
    Some(face_point(&a, young.x, young.z, ring, 0.0))
}

/// **A grown young warned off a kill** (BONDS-ODOUR, [`lean_warning`]'s other side): grown
/// hound `i` sensing (fresh within `lost_s`) a parent of its own by the pedigree whose memory
/// says it warned this hound within `lean_warn_hold_s` keeps clear of that parent: within
/// `1.5 × lean_warn_m` of it, it walks straight away from it; farther, it stands turned to
/// watch it. No meeting and no strike: it stays of the pack. `None`: not warned.
fn warned_off(fauna: &mut crate::live::Cx<'_>, i: usize, tac: &Tactics, lost_s: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Actions> {
    let ring = ring.into();
    let a = fauna.animals[i];
    let now = fauna.tick;
    let hold = tac.lean_warn_hold_s.max(0.0);
    let parent = {
        let see = fauna.see();
        let p = see.percept(a.id)?;
        p.tracks()
            .iter()
            .filter(|t| t.known && t.id != a.id && age_s(t, now) <= lost_s && young_of(&see, a.id, t.id))
            .filter(|t| {
                let m = memory(&see, t.id);
                m.warns == Some(a.id) && m.warn_tick > 0 && now.saturating_sub(m.warn_tick) as f64 * DT <= hold
            })
            .min_by(|x, y| x.d_m.total_cmp(&y.d_m).then(x.id.cmp(&y.id)))
            .copied()?
    };
    label(fauna, a.id, "give_way", Subject::of_track(&parent));
    let (dx, dz, d) = gap(a.pose.x, a.pose.z, parent.x, parent.z, ring);
    let clear = 1.5 * tac.lean_warn_m;
    if d < clear && d > 1e-9 {
        // Straight away from the parent, to `clear` off it.
        let (ux, uz) = (dx / d, dz / d);
        return Some(go_to(&a, parent.x - ux * clear, parent.z - uz * clear, ring, 0.0, 0.0));
    }
    Some(face_point(&a, parent.x, parent.z, ring, 0.0))
}

// ------------------------------------------------------------------ meetings (BONDS P4)

/// **The meeting ladder** (BONDS P4; the bond plan §2 "Meeting ladder"; BONDS-RESOLVE, Wrysk
/// 2026-12-05: "follow the wolves") of the grown hound at `i`, from its own senses, its own
/// slots and its own memory ([`Hound::meet`]):
/// - **Who**: the grown Veilhounds it senses (fresh within `lost_s`, not young-looking) that
///   are not its packmates by odour ([`crate::odour::relation`]: a neighbour or a stranger). A
///   meeting starts with the nearest within `meet_m` and holds that one.
/// - **Resolve**: `resolve_den` with its den within 2 × `den_radius_m`, `resolve_young` with
///   its own dependent young sensed, `resolve_meat` with its mouth on the meat
///   ([`crate::hunt::mouth_at_meat`]: from where it stands, eating now or not; BONDS-RIVAL-MEAT,
///   Wrysk 2026-12-06: "1, mouth on the meat adds resolve"), `resolve_ally` for itself, and per grown packmate
///   sensed `resolve_ally` × that one's length over its own (BONDS-BATCH3, Wrysk 2026-12-06:
///   "1, count size on both sides."), + `resolve_old` for each of those that is old
///   ([`old_hound`]; a packmate's also × its length over its own); × the bold dial;
///   × 0.5^(wound / `resolve_wound_half`); × (1 ± `rival_factor`) against a rival it beat or
///   lost to. Where it stands (its own ground or another's) does not count.
/// - **The other side**: per grown opponent it senses, `resolve_ally` (+ `resolve_old` when
///   that one is old), × that one's length over its own (their apparent number, age and size),
///   + `resolve_meat` for one it sees with its mouth on the meat (sight among the senses that
///   last detected it; a den does not show, a hound at the meat does). Only the rival and the
///   sensed hounds that are the rival's packmates by odour count (BONDS-THIRD: two strange
///   packs are not allies).
/// - **Yield**, at every step: resolve under `yield_ratio` × the other side. It writes the
///   other as a rival it lost to (when its yielded meeting ends one-sided, the other's table
///   gets it as one it beat: BONDS-RIVAL-MEAT4, [`yielded_meeting_over`]) and breaks off home
///   ([`yield_home`]) at its
///   sprint while it senses the other; with the other out of its senses (turned away), on at
///   a walk until `meet_m` from where it last sensed it. Not while it stood in the chase at its
///   last step (BONDS-RIVAL-MEAT3: the other has broken off), and never again in a meeting it
///   won by a chase (VH-POINTS, [`Meeting::chase_won`]: it chased the other and the other
///   yielded to it in this meeting; a catch goes to the fight, not to a new assessment).
/// - **A draw** (BONDS-RIVAL-MEAT3): the second of the two to yield in one meeting (the other's
///   yield record names it, [`Meeting::keep_off`]) writes no loss and turns both rival slots
///   neutral, never absent ([`crate::bonds::on_draw`]).
/// - **The keep-off** (BONDS-RIVAL-MEAT3, [`Tactics::yield_keep_off_s`]): after its meeting,
///   for that long from its yield, while it senses the one it yielded to it does not come
///   within `meet_m` of it (it breaks off again inside, stands facing it within a body length
///   beyond); with it out of its senses, on at a walk until `meet_m` from where it last sensed
///   it ([`Meeting::keep_off_seen`], BONDS-RIVAL-LAND); its real need (`border_cross_reserve`)
///   ends it. Within the body length beyond `meet_m` it stands facing the other only when it is
///   not already leaving (BONDS-RIVAL-END: turning to face a chaser there, it had to turn
///   straight back when the chaser crossed `meet_m`). It is from the ones it yielded to only
///   (BONDS-THIRD), up to `keep_off_max` of them, each by its own clock (VH-POINTS,
///   [`Meeting::kept`]): it steers the hound only when no meeting has a claim. A meeting it
///   holds with another hound, or one it would open with another hound within `meet_m`, comes
///   first; the opener never picks one its records name, and a meeting step does not walk it
///   toward one within a body length beyond `meet_m` of it ([`step_off_kept`]).
/// - **Run off** (BONDS-RIVAL-END): a hound that has chased and whose chase is over, with the
///   other seen turned away or keeping off it by its own yield record, ends its meeting (a
///   rival it beat when seen turned away), and opens none with that one again while it keeps
///   off ([`Meeting::ran_off`]).
/// - **Display**: for `display_s` from the start it stands facing the other, with a regroup
///   howl as it starts; it ends at once when it sees the other breaking off (turned away from
///   it: BONDS-CHASE, Wrysk 2026-12-06), whether or not `display_s` has run.
/// - **Fight**: after the display, the other within `close_in_m` (touch) and not seen
///   breaking off (turned away from it), or caught in the chase: it closes and strikes
///   ([`close_in`]); the strike rule lets it strike only that body ([`strike_rule`],
///   [`contest_rival`]) and the strike and its wound go the normal path.
/// - **Chase**: begins once a meeting, the moment it sees the other breaking off, or after the
///   display with the other out of touch; anywhere, until it is `chase_max_m` from where it
///   began: it runs at the other out of touch (between its cruise and its sprint by
///   `chase_speed`) and strikes it in touch (a catch). It goes on through a catch, and
///   ends for the meeting when it stands again (the limit reached): past it, it lets one
///   breaking off go unstruck.
/// - **The hold** (BONDS-RIVAL, Wrysk 2026-12-06: "the meeting goes on until one side
///   yields"): a hound that has not yielded and no longer senses the other at all keeps the
///   meeting for `rival_keep_s` from the tick it last sensed it ([`Meeting::seen_tick`]),
///   standing and turning to face where it last sensed it ([`Meeting::seen`]). The meeting
///   comes before its eating, so a hungry hound at a carcass does not settle to feed with its
///   rival behind it.
/// - **The end**: the other out of `meet_m` (out of the chase), or out of its senses past the
///   hold. A hound that did not yield and last saw the other turned away from it, or saw its
///   dead body, writes it as a rival it beat.
///
/// A hunt in hand is not broken: the meeting waits for it to end. Any other step it takes
/// drops the hunt ([`crate::ChaseEnd::Trespass`]). `None`: no meeting; the tactic goes on.
// Out of line: the tactic's own frame does not take the meeting's locals.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn meeting(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, den: Option<Site>, lost_s: f64) -> Option<Actions> {
    let a = fauna.animals[i];
    let founder = a.founder?;
    let id = a.id;
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let r = crate::bonds::Rules::of_body(&fauna.config, &a)?;
    let mut mem = memory(fauna, id);
    let before = mem.meet;
    // A hunt in hand runs on by the hunt's own rules.
    if mem.committed {
        if before != before.over() {
            yielded_meeting_over(fauna, id, &before, &r, now);
            mem.meet = before.over();
            fauna.side.hounds.insert(id, mem);
        }
        return None;
    }
    // What it senses: the grown others (nearest first, the lower id on a tie; each with
    // whether it is old and whether it is seen with its mouth on the meat), its grown
    // packmates' weight, its own dependent young.
    let len = geometry.length_m.max(1e-9);
    let lineage = founder.index() as u8;
    let weight = |old: bool| tac.resolve_ally + if old { tac.resolve_old } else { 0.0 };
    let (opp, allies, young) = {
        let bonds = fauna.side.bonds.get(&id);
        let who = |x: u64| crate::odour::Who { id: x, odour: fauna.side.odour.get(&x), bonds: fauna.side.bonds.get(&x), kin: fauna.side.kin.get(&x) };
        let mut opp: Vec<(f64, Track, bool, bool)> = Vec::new();
        let (mut allies, mut young) = (0.0f64, false);
        if let Some(p) = fauna.percept(id) {
            for t in p.tracks().iter().filter(|t| t.known && t.class == class::KIN && t.lineage == lineage && t.id != id && age_s(t, now) <= lost_s) {
                if bonds.and_then(|b| b.get(t.id, now, &r)).is_some_and(|b| b.kind == crate::bonds::BondKind::Young && b.dependent_care(now)) {
                    young = true;
                    continue;
                }
                if looks_young(&fauna.config, tac, t) {
                    continue;
                }
                // The dead are no one to contest: a record can still hold the last track of a
                // body that has since died (a deep sleeper's does), and with the dead one's slot
                // forgotten at the death its id would read as a stranger's.
                let Some(body) = fauna.animal_by_id(t.id) else { continue };
                let old = old_hound(pk, tac, body);
                match crate::odour::relation(&r, now, who(id), who(t.id)) {
                    // BONDS-BATCH3 (Wrysk 2026-12-06: "1, count size on both sides."): a
                    // packmate's weight × its sensed length over its own, as an opponent's.
                    crate::odour::Relation::Packmate => allies += weight(old) * t.size_m / len,
                    crate::odour::Relation::Neighbour | crate::odour::Relation::Stranger => {
                        // BONDS-RIVAL-MEAT: a hound at the meat shows it (a den does not): read
                        // by eye, as its posture is.
                        let meat = t.modes & SIGHT != 0 && fauna.see().animals.index_of(t.id).is_some_and(|j| crate::hunt::mouth_at_meat(&*fauna, j, view));
                        opp.push((gap(a.pose.x, a.pose.z, t.x, t.z, ring).2, *t, old, meat));
                    }
                    crate::odour::Relation::Itself => {}
                }
            }
        }
        opp.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.id.cmp(&q.1.id)));
        (opp, allies, young)
    };
    // BONDS-THIRD (the parent's rule on Wrysk's standing go, 2026-12-06: the keep-off is from the
    // rival the hound yielded to, only): its yield record while it binds (within
    // `yield_keep_off_s` of the yield, its real need not on it), and the one it names when sensed
    // within a body length beyond `meet_m` of it and not the hound the step is about
    // ([`step_off_kept`]: a meeting with another hound may not walk it in toward that one).
    // VH-POINTS (the parent's rule on Wrysk's standing go, 2026-12-07: a hound keeps off more
    // than one rival): each yield record it holds ([`Meeting::kept`]) binds by its own clock, all
    // of them until its real need; per record the same as the one record before.
    let stocked = 1.0 - crate::step::hunger(&a, &fauna.config.founder(founder).core);
    let mut keep_live = [None; KEEP_OFF_CAP];
    for (slot, k) in keep_live.iter_mut().zip(mem.meet.kept().into_iter().flatten().filter(|k| (now.saturating_sub(k.at) as f64 * DT) < tac.yield_keep_off_s && stocked >= tac.border_cross_reserve)) {
        *slot = Some(k);
    }
    let near_kept = |other: u64| {
        let mut near = [None; KEEP_OFF_CAP];
        for (slot, t) in near.iter_mut().zip(keep_live.iter().flatten().filter(|k| k.rival != other).filter_map(|k| opp.iter().find(|(d, t, ..)| t.id == k.rival && *d <= tac.meet_m + len)).map(|&(_, t, ..)| t)) {
            *slot = Some(t);
        }
        near
    };
    for k in keep_live.iter().flatten() {
        if let Some((_, t, ..)) = opp.iter().find(|(_, t, ..)| t.id == k.rival) {
            mem.meet.saw_kept(t.id, [t.x, t.z]);
        }
    }
    // The meeting it holds goes on while the other is within `meet_m`, or it chases it.
    let from_chase = gap(a.pose.x, a.pose.z, mem.meet.chase_from[0], mem.meet.chase_from[1], ring).2;
    let chasing = mem.meet.phase == MeetPhase::Chase && from_chase <= tac.chase_max_m;
    let held = mem.meet.rival.and_then(|rv| opp.iter().find(|(_, t, ..)| t.id == rv).map(|&(d, t, ..)| (d, t))).filter(|&(d, _)| d <= tac.meet_m || chasing);
    let (d, t) = match held {
        Some(x) => x,
        // Breaking off, the other out of its senses (turned away, it no longer sees it): on
        // until it is `meet_m` from where it last sensed it.
        None if mem.meet.phase == MeetPhase::Yield
            && mem.meet.rival.is_some_and(|rv| !opp.iter().any(|(_, t, ..)| t.id == rv))
            && gap(a.pose.x, a.pose.z, mem.meet.seen[0], mem.meet.seen[1], ring).2 <= tac.meet_m =>
        {
            let kept = mem.meet.rival.map_or([None; KEEP_OFF_CAP], near_kept);
            fauna.side.hounds.insert(id, mem);
            drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
            let act = yield_home(fauna, i, view, pk, h, geometry, den, mem.meet.seen, 1.0);
            return Some(step_off_kept(&a, act, &kept, ring));
        }
        // BONDS-RIVAL (Wrysk 2026-12-06: "the meeting goes on until one side yields"): not
        // yielded, the other out of its senses (not sensed at all; one sensed beyond `meet_m`
        // out of a chase goes, as before) and not seen dead, within `rival_keep_s` of the tick
        // it last sensed it: the meeting holds; it stands and turns to face where it last
        // sensed it, so it senses it again if it is still there. Its eating waits. Not once the
        // other is run off (BONDS-RIVAL-END: it chased, the chase is over, and the other was last
        // seen turned away or keeps off it by its own yield record): nothing is left to settle.
        None if matches!(mem.meet.phase, MeetPhase::Display | MeetPhase::Chase | MeetPhase::Fight)
            && mem.meet.rival.is_some_and(|rv| !opp.iter().any(|(_, t, ..)| t.id == rv) && !sees_dead(&*fauna, &a, rv, tac.meet_m, ring))
            && !mem.meet.rival.is_some_and(|rv| mem.meet.chased && mem.meet.phase != MeetPhase::Chase && (mem.meet.away || keeps_off_from(fauna, rv, id, now, tac)))
            && now.saturating_sub(mem.meet.seen_tick) as f64 * DT < tac.rival_keep_s =>
        {
            fauna.side.hounds.insert(id, mem);
            drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
            return Some(face_point(&a, mem.meet.seen[0], mem.meet.seen[1], ring, 0.0));
        }
        None => {
            // Over: the other went, seen turned away or dead, and it did not yield: a rival it
            // beat. DEAD-RIVAL: one dead is not written down: the kill made the survivors forget
            // it (`bonded::forget_dead`, BONDS stage 1), and a tie to a body gone would read as
            // a stranger's slot.
            if let Some(rv) = mem.meet.rival {
                let alive = fauna.animal_by_id(rv).is_some();
                if alive && mem.meet.phase != MeetPhase::Yield && mem.meet.away {
                    fauna.side.bonds.entry(id).or_default().note(rv, crate::bonds::BondKind::Rival { won: true }, r.social.familiar_level, now, &r, 0);
                }
            }
            yielded_meeting_over(fauna, id, &mem.meet, &r, now);
            let ran_off = mem.meet.rival.filter(|_| mem.meet.phase != MeetPhase::Yield).or(mem.meet.ran_off);
            mem.meet = Meeting { ran_off, ..mem.meet.over() };
            // BONDS-RIVAL-MEAT3 (the parent's rule on Wrysk's standing go, 2026-12-06: a hound
            // that yielded keeps off): within `yield_keep_off_s` of its yield, while it senses
            // the one it yielded to, it does not come within `meet_m` of it: inside, it breaks
            // off again (no meeting: it is not contesting); within a body length beyond, it
            // stands facing it; farther, it goes on as it would. Its real need ends the keep-off.
            // BONDS-RIVAL-LAND (the parent's rule on Wrysk's standing go, 2026-12-06): with that
            // one out of its senses it does not stop where it is: it walks on until it is
            // `meet_m` from where it last sensed it ([`Meeting::keep_off_seen`]), as a hound
            // breaking off inside its meeting does (the `MeetPhase::Yield` arm above).
            // BONDS-THIRD (the parent's rule on Wrysk's standing go, 2026-12-06: the keep-off is
            // from the rival the hound yielded to, only): the keep-off steers it only when nothing
            // else in the meeting code has a claim. A meeting it holds with another hound runs
            // above; a hound it would open a meeting with now (the opener below) comes first too.
            // The keep-off still bars the one its record names from the opener, and the meeting
            // steps keep it from walking in toward that one ([`step_off_kept`]). Before it, a hound in
            // the band beyond its winner's `meet_m` stood facing it and never met a third hound
            // 3 m off.
            // VH-POINTS: per record as above; the records that no longer bind go (each by its own
            // clock, all at its real need). Of several that steer it, one sensed within the body
            // length beyond `meet_m` comes first (the nearest), else one out of its senses still
            // within `meet_m` of where it last sensed it (the nearest such point).
            let mut keep_step: Option<Result<Track, [f64; 2]>> = None;
            if mem.meet.keep_off.is_some() {
                // Its records as they stand now (the seen points updated above), live ones only.
                let now_kept = mem.meet.kept();
                mem.meet.set_kept(now_kept.into_iter().flatten().filter(|k| keep_live.iter().flatten().any(|l| l.rival == k.rival)));
                let (mut band, mut lost): (Option<(f64, Track)>, Option<(f64, [f64; 2])>) = (None, None);
                for k in mem.meet.kept().into_iter().flatten() {
                    match opp.iter().find(|(_, t, ..)| t.id == k.rival) {
                        Some(&(d, t, ..)) => {
                            if d <= tac.meet_m + len && band.is_none_or(|(b, _)| d < b) {
                                band = Some((d, t));
                            }
                        }
                        None => {
                            let g = gap(a.pose.x, a.pose.z, k.seen[0], k.seen[1], ring).2;
                            if g <= tac.meet_m && lost.is_none_or(|(b, _)| g < b) {
                                lost = Some((g, k.seen));
                            }
                        }
                    }
                }
                keep_step = band.map(|(_, t)| Ok(t)).or(lost.map(|(_, p)| Err(p)));
            }
            // BONDS-RIVAL-END: not again with the one its last meeting ended on while that one
            // keeps off it by its own yield record ([`Meeting::ran_off`]): it has yielded and been
            // run off, and nothing is left to settle until its keep-off runs out or its need ends
            // it (coming back then is a new meeting). Without this, a winner whose meeting ended on
            // a loser turned away inside `meet_m` met it again at the next tick. A yield it never
            // met (the other broke off before this one opened) still opens a meeting: the chase
            // starts at the break-off (BONDS-CHASE), and a second yield there is a draw.
            if mem.meet.ran_off.is_some_and(|o| !keeps_off_from(fauna, o, id, now, tac)) {
                mem.meet.ran_off = None;
            }
            // The one it opens with: the nearest sensed hound within `meet_m` (the lower id on a
            // tie), not the one its last meeting ran off, not the one its own yield record keeps
            // it off.
            let settled = mem.meet.ran_off;
            let kept = mem.meet.kept();
            let Some(&(d, t, ..)) = opp.iter().find(|(d, t, ..)| *d <= tac.meet_m && settled != Some(t.id) && !kept.iter().flatten().any(|k| k.rival == t.id)) else {
                match keep_step {
                    // Within a body length beyond `meet_m` of one it keeps off.
                    Some(Ok(t)) => {
                        fauna.side.hounds.insert(id, mem);
                        drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
                        // BONDS-RIVAL-END (the hesitation): within the body length beyond
                        // `meet_m` it stands facing the other only if it is not already leaving
                        // (its heading with a component away from it). A hound breaking off that
                        // turned there to face a chaser had to turn straight back the moment the
                        // chaser crossed `meet_m` (two targets, either side of one line): it stood
                        // turning about 1.7 s and was caught. One leaving goes on, out of the
                        // band, at its sprint.
                        let (ox, oz, d) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
                        let leaving = angle_between(a.pose.heading_rad, (-ox).atan2(-oz)) < FRAC_PI_2;
                        if d <= tac.meet_m || leaving {
                            let top = crate::gait::sprint_forward(&fauna.config, founder);
                            return Some(yield_home(fauna, i, view, pk, h, geometry, None, [t.x, t.z], top));
                        }
                        return Some(face_point(&a, t.x, t.z, ring, 0.0));
                    }
                    // Out of its senses, still within `meet_m` of where it last sensed it.
                    Some(Err(seen)) => {
                        fauna.side.hounds.insert(id, mem);
                        drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
                        return Some(yield_home(fauna, i, view, pk, h, geometry, None, seen, 1.0));
                    }
                    None => {}
                }
                if before != mem.meet {
                    fauna.side.hounds.insert(id, mem);
                }
                return None;
            };
            mem.meet = Meeting { rival: Some(t.id), phase: MeetPhase::Display, since: now, ..mem.meet };
            fauna.ledger_mut().meetings += 1;
            (d, t)
        }
    };
    mem.meet.seen = [t.x, t.z];
    mem.meet.seen_tick = t.tick;
    mem.meet.saw_kept(t.id, [t.x, t.z]);
    {
        let (dx, dz, dd) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
        mem.meet.away = t.modes & SIGHT != 0 && dd > 1e-9 && angle_between(t.heading, dx.atan2(dz)) < tac.flee_deg.to_radians();
    }
    // Its resolve, and the other side as it sees it.
    let near_den = den.is_some_and(|s| {
        let (x, z) = centre(s, view.config.voxel_m);
        gap(a.pose.x, a.pose.z, x, z, ring).2 <= 2.0 * pk.den_radius_m
    });
    let on = |b: bool, w: f64| if b { w } else { 0.0 };
    // BONDS-RIVAL-MEAT (Wrysk 2026-12-06: "1, mouth on the meat adds resolve"): its mouth on
    // the meat from where it stands (BONDS-RIVAL-MEAT2: where it stands, not whether it is
    // eating: the meeting itself stops its meal and turns it to face the other).
    let meat = crate::hunt::mouth_at_meat(&*fauna, i, view);
    let mut resolve = on(near_den, tac.resolve_den) + on(young, tac.resolve_young) + on(meat, tac.resolve_meat) + weight(old_hound(pk, tac, &a)) + allies;
    resolve = crate::temperament::Dials::of(&fauna.config, &a).mul(crate::temperament::Trait::Bold, crate::temperament::Sign::Up, resolve);
    if tac.resolve_wound_half > 0.0 {
        resolve *= 0.5f64.powf(a.wound.max(0.0) / tac.resolve_wound_half);
    }
    match fauna.side.bonds.get(&id).and_then(|b| b.get(t.id, now, &r)).map(|b| b.kind) {
        Some(crate::bonds::BondKind::Rival { won: true }) => resolve *= 1.0 + tac.rival_factor,
        Some(crate::bonds::BondKind::Rival { won: false }) => resolve *= (1.0 - tac.rival_factor).max(0.0),
        _ => {}
    }
    // BONDS-RIVAL-MEAT: + `resolve_meat` for one seen at the meat (unscaled, as on its own side).
    // BONDS-THIRD (the parent's rule on Wrysk's standing go, 2026-12-06: two strange packs are
    // not allies): the other side is the rival `t` and the sensed hounds that are its packmates
    // by odour ([`crate::pack::packmate`] from the rival: their pack odours overlap at its
    // `odour_match`), nothing else. Before it every sensed hound not of its own pack counted, so
    // with three packs in sight a hound read two strange packs as one side.
    let other: f64 = opp.iter().filter(|(_, o, ..)| o.id == t.id || crate::pack::packmate(&*fauna, t.id, o.id)).map(|&(_, o, old, meat)| weight(old) * o.size_m / len + on(meat, tac.resolve_meat)).sum();
    // The one its yield record keeps it off, when that is another hound sensed near (the band).
    let kept = near_kept(t.id);

    // Yield, at any step; and a hound that has yielded stays yielded for this meeting (its
    // resolve moves tick to tick as packmates pass in and out of its senses: it does not turn
    // back and forth with it).
    // BONDS-RIVAL-MEAT3 (the parent's rule on Wrysk's standing go, 2026-12-06): a hound that
    // stood in the chase at its last step does not yield: the other has broken off, and its
    // assessment waits until the chase ends (VH-POINTS: in a meeting it won by a chase, not
    // even then, nor at a catch).
    let chasing_now = mem.meet.phase == MeetPhase::Chase;
    // VH-POINTS (the parent's rule on Wrysk's standing go, 2026-12-07: a catch inside a chase
    // does not re-open the assessment): one that has chased the other in this meeting, the other
    // having yielded to it in it ([`yielded_in`]), has won it ([`Meeting::chase_won`]): it does
    // not assess again until the meeting is over. A catch goes to the fight below, and the chase
    // ends where it ends (the run-off, or the other past `meet_m` out of the chase). Before it,
    // the chaser's fight at a catch put it back to the resolve sum, and a chase could end with
    // the winner yielding to the one it ran down.
    if mem.meet.chased && !mem.meet.chase_won && yielded_in(&memory(fauna, t.id).meet, id, mem.meet.since) {
        mem.meet.chase_won = true;
    }
    if mem.meet.phase == MeetPhase::Yield || (!chasing_now && !mem.meet.chase_won && resolve < tac.yield_ratio * other) {
        if mem.meet.phase != MeetPhase::Yield {
            mem.meet.phase = MeetPhase::Yield;
            mem.meet.record_yield(KeepOff { rival: t.id, at: now, seen: [t.x, t.z] }, tac.keep_off_max);
            // BONDS-RIVAL-MEAT3, a draw (the parent's rule on Wrysk's standing go,
            // 2026-12-06: when both sides of one meeting yield, neither holds the other as a
            // rival it lost to or beat from it): the other has yielded to it in this meeting
            // already: its yield record ([`Meeting::keep_off`]) names this hound, made at or
            // after this meeting began or while the other's own meeting still stands at its
            // yield against this one (its meeting may have begun a tick before this one's). The
            // second to yield books the contest's ending for both, as `bonds::on_contest` does
            // (the tactic runs on the serial lane): each one's rival slot for the other turns
            // neutral, a fresh neutral one where it has none ([`crate::bonds::on_draw`]).
            // Otherwise it writes the other as a rival it lost to (the other's win is written
            // when this yielded meeting ends one-sided: [`yielded_meeting_over`]).
            let drew = yielded_in(&memory(fauna, t.id).meet, id, mem.meet.since);
            if drew {
                crate::bonds::on_draw(&mut fauna.side.bonds, &r, now, id, t.id);
                fauna.ledger_mut().meeting_draws += 1;
            } else {
                fauna.side.bonds.entry(id).or_default().note(t.id, crate::bonds::BondKind::Rival { won: false }, r.social.familiar_level, now, &r, 0);
            }
            fauna.ledger_mut().meeting_yields += 1;
        }
        fauna.side.hounds.insert(id, mem);
        drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
        // BONDS-RESOLVE-FINISH (OPEN: the decisions do not say how a yielder leaves): it
        // breaks off at its sprint while it senses the one it yielded to, so a hound that
        // yields unhurt is not caught by a chaser at the same top speed; a wounded one is
        // slower (`wound_slow`) and may be.
        let top = crate::gait::sprint_forward(&fauna.config, founder);
        let act = yield_home(fauna, i, view, pk, h, geometry, den, [t.x, t.z], top);
        return Some(step_off_kept(&a, act, &kept, ring));
    }
    let shown = now.saturating_sub(mem.meet.since) as f64 * DT >= tac.display_s;
    // The chase (BONDS-RESOLVE-FINISH: "the winner chases anywhere up to `chase_max_m` and
    // strikes a hound it catches"): it begins, once a meeting, the moment it sees the other
    // breaking off (turned away from it), the display cut short (BONDS-CHASE, Wrysk
    // 2026-12-06: "the chase starts the moment the loser breaks off"), or after the display
    // with the other out of touch; it lasts while it is within `chase_max_m` of where it
    // began. A hound breaking off is struck only as a catch inside that chase: past the limit
    // the winner stands and lets it go.
    let began = !mem.meet.chased && (mem.meet.away || (shown && d > pk.close_in_m));
    if began {
        mem.meet.chased = true;
        mem.meet.chase_from = [a.pose.x, a.pose.z];
        fauna.ledger_mut().meeting_chases += 1;
    }
    let far = gap(a.pose.x, a.pose.z, mem.meet.chase_from[0], mem.meet.chase_from[1], ring).2;
    let chase_on = mem.meet.chased && far <= tac.chase_max_m && (began || matches!(mem.meet.phase, MeetPhase::Chase | MeetPhase::Fight));
    // BONDS-RIVAL-END (the parent's rule on Wrysk's standing go, 2026-12-06: the meeting goes
    // on until one side yields, the loser leaves and the winner eats): its chase run and over,
    // and the other seen turned away from it or keeping off it by its own yield record, the
    // other has yielded and been run off; nothing is left to settle and its meeting ends here.
    // Seen turned away, it writes the other as a rival it beat (as at any end); the yielder's own
    // end writes it too ([`yielded_meeting_over`]). It does not meet that one again while it
    // keeps off (the opener above). Before it, the winner stood displaying at a loser turned
    // away 2.48 m off to the end of the den scene.
    if mem.meet.chased && !chase_on && (mem.meet.away || keeps_off_from(fauna, t.id, id, now, tac)) {
        if mem.meet.away {
            fauna.side.bonds.entry(id).or_default().note(t.id, crate::bonds::BondKind::Rival { won: true }, r.social.familiar_level, now, &r, 0);
        }
        mem.meet = Meeting { ran_off: Some(t.id), ..mem.meet.over() };
        fauna.side.hounds.insert(id, mem);
        return None;
    }
    // Fight: in touch after the display, the other facing it, or caught in the chase.
    if d <= pk.close_in_m && ((shown && !mem.meet.away) || chase_on) {
        if !mem.meet.fought {
            mem.meet.fought = true;
            fauna.ledger_mut().meeting_fights += 1;
        }
        mem.meet.phase = MeetPhase::Fight;
        fauna.side.hounds.insert(id, mem);
        drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
        let act = close_in(fauna, view, founder, &a, &t, geometry, h, pk, ring).unwrap_or_else(|| go_to(&a, t.x, t.z, ring, 0.0, 0.0));
        return Some(step_off_kept(&a, act, &kept, ring));
    }
    // Chase, out of touch, while it lasts: through a catch it goes on; once it stood again
    // (the limit reached) it is over for this meeting.
    if chase_on && d > pk.close_in_m {
        mem.meet.phase = MeetPhase::Chase;
        fauna.side.hounds.insert(id, mem);
        drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
        let cruise = fauna.config.manifest(founder).cruise_m_per_s;
        // BONDS-CHASE: its pace, `chase_speed` of the way from its cruise (1) to its sprint.
        let sprint = crate::gait::sprint_forward(&fauna.config, founder).max(1.0);
        let top = 1.0 + tac.chase_speed.clamp(0.0, 1.0) * (sprint - 1.0);
        let act = match route_step(fauna, view, founder, id, pk, cruise, &a, &t, geometry, h, (t.x, t.z)) {
            Some(p) => route_run(fauna, view, &a, founder, p, ring, top, 0.0),
            None => {
                let act = go_to(&a, t.x, t.z, ring, 0.5 * geometry.length_m, 0.0);
                Actions { forward: act.forward * top, ..act }
            }
        };
        return Some(step_off_kept(&a, act, &kept, ring));
    }
    // Display: stand facing it; a regroup howl as it starts.
    mem.meet.phase = MeetPhase::Display;
    fauna.side.hounds.insert(id, mem);
    drop_hunt(fauna, i, crate::ChaseEnd::Trespass);
    if mem.meet.since == now {
        let _ = call_kind(fauna, i, REGROUP_HOWL);
    }
    Some(face_point(&a, t.x, t.z, ring, 0.0))
}

/// **A yielded meeting's end, one-sided** (BONDS-RIVAL-MEAT4; the parent's rule, 2026-12-06: "a
/// one-sided yield writes lost on the yielder and won on the other"): body `id`'s meeting `m`
/// ending while it stands yielded to its rival, with its own slot for that rival still a rival's
/// it lost to (a draw has turned it a companion's, [`crate::bonds::on_draw`]): the rival's
/// table gets `id` as a rival it beat, at `familiar_level` or its tie if stronger, as
/// [`crate::bonds::on_contest`] writes it. The winner no longer has to see its own meeting end
/// with the yielder turned away (it stays the winner's only other way to a win): a yielder
/// keeping off out of the winner's senses can stand inside `meet_m`, turned away, and the
/// winner's meeting then holds without end (the BONDS P4 den case). Written at the yielder's
/// end, not at its yield: a win written at the yield (× `1 + rival_factor` at once) lifted the
/// other over its line in the same tick, and two hounds that both read under it (the draw case)
/// no longer drew. Two bodies' tables, on the serial lane, as `on_draw`.
fn yielded_meeting_over(fauna: &mut crate::live::Cx<'_>, id: u64, m: &Meeting, r: &crate::bonds::Rules, now: u64) {
    let Some(rv) = m.rival.filter(|_| m.phase == MeetPhase::Yield) else { return };
    let lost = fauna.side.bonds.get(&id).and_then(|b| b.get(rv, now, r)).is_some_and(|b| b.kind == crate::bonds::BondKind::Rival { won: false });
    if lost && fauna.animal_by_id(rv).is_some() {
        fauna.side.bonds.entry(rv).or_default().note(id, crate::bonds::BondKind::Rival { won: true }, r.social.familiar_level, now, r, 0);
    }
}

/// **A meeting step kept clear of the ones its yield records name** (BONDS-THIRD; VH-POINTS:
/// each record as the one before): body `a`, in a meeting with another hound, sensing any of
/// `kept` (ones it yielded to) within a body length beyond `meet_m` of it, does not step toward
/// it (its heading with a component toward it): it stands there and turns as the step turns. Any
/// other step goes on as it is.
fn step_off_kept(a: &Animal, act: Actions, kept: &[Option<Track>], ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Actions {
    let ring = ring.into();
    let toward = |k: &Track| {
        let (dx, dz, dd) = gap(a.pose.x, a.pose.z, k.x, k.z, ring);
        dd > 1e-9 && angle_between(a.pose.heading_rad, dx.atan2(dz)) < FRAC_PI_2
    };
    if act.forward > 0.0 && kept.iter().flatten().any(toward) { Actions { forward: 0.0, ..act } } else { act }
}

/// **Whether body `other` keeps off body `id`** (BONDS-RIVAL-END; [`Meeting::kept`]): one of
/// its own yield records names `id` and is within `yield_keep_off_s` of that yield (its need
/// clears the records early, on its own step). Read off the other's tactical memory on the
/// serial lane, as the draw reads it ([`meeting`]).
fn keeps_off_from(fauna: &(impl crate::live::AsSee + ?Sized), other: u64, id: u64, now: u64, tac: &Tactics) -> bool {
    memory(fauna, other).meet.kept_record(id).is_some_and(|k| (now.saturating_sub(k.at) as f64 * DT) < tac.yield_keep_off_s)
}

/// **Whether meeting `om` (another hound's) has yielded to body `id` in the meeting `id` holds
/// since tick `since`** (BONDS-RIVAL-MEAT3, the draw's reading; VH-POINTS, [`Meeting::chase_won`]):
/// a yield record of `om`'s names `id`, made at or after `since`, or while `om` still stands at
/// its yield against `id` (its meeting may have begun a tick before this one's).
fn yielded_in(om: &Meeting, id: u64, since: u64) -> bool {
    om.kept_record(id).is_some_and(|k| k.at >= since || (om.rival == Some(id) && om.phase == MeetPhase::Yield))
}

/// **Whether grown hound `b` is old** (BONDS-RESOLVE, [`Tactics::old_age`]): its age at or
/// past `old_age` × `independence_age_s` of the pack table `pk`. Its age is the time it has
/// lived in this world (`age_ticks`) and, for an arrival (no real mother: a founder, whose
/// drawn age is carried only as a shortened `lifespan_ticks`), the least age a grown founder
/// arrives at, `founder_age_min` × `independence_age_s` ([`crate::draw_banded_lifespan_ticks`]),
/// so an arrival reads at most `founder_age_max − founder_age_min` independence ages young.
fn old_hound(pk: &Pack, tac: &Tactics, b: &Animal) -> bool {
    let arrived = if crate::mother_body(b).is_none() { pk.founder_age_min.max(0.0) * pk.independence_age_s } else { 0.0 };
    b.age_ticks as f64 * DT + arrived >= tac.old_age * pk.independence_age_s
}

/// **A yield** ([`meeting`]): home to its den by its way home, else (no den, or at it) off the
/// point `from` (where it sensed the other) along its route graph ([`walk_off`]), else
/// straight away from it; at `top` times its walk (1: the walk; its sprint while it still
/// senses the one it yielded to).
#[allow(clippy::too_many_arguments)]
fn yield_home(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, den: Option<Site>, from: [f64; 2], top: f64) -> Actions {
    let a = fauna.animals[i];
    let founder = a.founder.expect("a pack lineage");
    let ring = view.config.wrap_m();
    let pace = |act: Actions| Actions { forward: act.forward * top.max(1.0), ..act };
    if let Some(den) = den {
        let (x, z) = centre(den, view.config.voxel_m);
        if gap(a.pose.x, a.pose.z, x, z, ring).2 > pk.den_radius_m {
            let (to, routed) = way_home(fauna, view, founder, &a, geometry, h, den);
            return if routed { route_run(fauna, view, &a, founder, to, ring, top, 0.0) } else { pace(go_to(&a, to.0, to.1, ring, 0.0, 0.0)) };
        }
    }
    if let Some(act) = walk_off(fauna, view, founder, &a, from, ring) {
        return pace(act);
    }
    let (dx, dz, d) = gap(from[0], from[1], a.pose.x, a.pose.z, ring);
    let (ux, uz) = if d > 1e-9 { (dx / d, dz / d) } else { (a.pose.heading_rad.sin(), a.pose.heading_rad.cos()) };
    pace(go_to(&a, a.pose.x + ux * pk.den_radius_m.max(1.0), a.pose.z + uz * pk.den_radius_m.max(1.0), ring, 0.0, 0.0))
}

/// **The grown hound a contest lets body `i` strike** (BONDS P4): the one its meeting holds
/// while it stands at the fight ([`MeetPhase::Fight`]), when that body is alive, of a pack
/// lineage and grown — never a dependent young, whatever the meeting holds. `None` otherwise
/// (only the heuristic's tactic writes a meeting).
pub(crate) fn contest_rival(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> Option<u64> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    if !crate::pack::grown_hound(&fauna.config, a) {
        return None;
    }
    let m = fauna.side.hounds().get(&a.id)?.meet;
    let rv = m.rival.filter(|_| m.phase == MeetPhase::Fight)?;
    fauna.animal_by_id(rv).filter(|o| crate::pack::grown_hound(&fauna.config, o)).map(|o| o.id)
}

/// **A meeting holds the mouth of body `i`** (BONDS-RIVAL-MEAT2; the parent's reading of
/// Wrysk's "the meeting goes on until one side yields", 2026-12-06: snatching mouthfuls
/// mid-fight is out): a grown hound whose meeting names a rival and stands at its display or
/// its fight ([`MeetPhase::Display`], [`MeetPhase::Fight`]) takes no mouthful. Its fight's
/// held feed is a strike request ([`close_in`]); with no strike to start (one under way, or
/// the rival out of its jaws) the feed would otherwise fall through to a bite of the carcass
/// under it. A hound that has yielded, or whose meeting is over (it won), feeds by the rules as
/// before; a chase asks no feed.
pub(crate) fn meeting_holds_mouth(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    crate::pack::grown_hound(&fauna.config, a)
        && fauna.side.hounds().get(&a.id).is_some_and(|h| h.meet.rival.is_some() && matches!(h.meet.phase, MeetPhase::Display | MeetPhase::Fight))
}

/// Whether hound `a` can reach prey `t` on foot within the chase (the strike node on its
/// route field): the old choice's bound (bellwing-finding item 3).
#[allow(clippy::too_many_arguments)]
fn reachable(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, pk: &Pack, geometry: &crate::Body, h: &crate::Hunter, a: &Animal, t: &Track) -> bool {
    let routes = fauna.pack_routes(view, founder);
    reachable_on(fauna, &routes, view.config.voxel_m, founder, pk, geometry, h, a, t)
}

/// **VH-BOLD**: whether the patrol (`crate::hunt::steer`) of body `i` may engage prey `t`
/// it sees: for a Veilhound on its own tactic, only prey the choice's own bound
/// ([`reachable`]: a face it would strike it from, within the chase) passes, so the patrol
/// does not stand under a bellwing in a crown above its jaw band that the tactic refused; any
/// other body's patrol engages as before. PATROL-FROZEN: on either base
/// ([`crate::own::Rules`]): the lineage graph as [`reachable`] reads it (on a frozen base the
/// graph warmed for the stage; cold, the decision bails).
pub(crate) fn patrol_engages<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, t: &Track) -> bool {
    let a = fauna.animal(i);
    let Some(founder) = a.founder else { return true };
    let phys = *fauna.layer().core().config.founder(founder);
    let (Some(pk), Some(h)) = (phys.pack, phys.active_hunter()) else { return true };
    let routes = fauna.routes(view, founder);
    reachable_on(&fauna.layer(), &routes, view.config.voxel_m, founder, &pk, &phys.body_at(a.body), &h, &a, t)
}

/// [`reachable`] on `routes`, read only.
#[allow(clippy::too_many_arguments)]
fn reachable_on(fauna: &(impl crate::live::AsSee + ?Sized), routes: &crate::encounter::RouteGraph, v: f64, founder: crate::Founder, pk: &Pack, geometry: &crate::Body, h: &crate::Hunter, a: &Animal, t: &Track) -> bool {
    let fauna = &fauna.see();
    let (own_r, _) = node_radii(geometry, h, v);
    let Some(from) = routes.node_near(a.site, (a.pose.x, a.pose.z), own_r) else { return true };
    let cruise = fauna.config.manifest(founder).cruise_m_per_s;
    // PATH-S7: one yes or no, by the bounded A* to the strike node, not the whole field.
    strike_node(routes, t, height_of(fauna, t.id), geometry, h, v).is_some_and(|j| routes.reaches(from, j, reach_steps(pk, cruise, v)))
}

/// VH-TEACH: **the Veilhound's `Reach` block** for hound `i` and the prey on its `Prey` slot
/// (`prey`, as the slot shows it: known and within `fresh_s`):
/// - `den`: it knows a walking way home ([`super::den_way`]);
/// - `prey`: it can walk to a face it would strike that prey from within a chase
///   ([`reachable`], the choice's own bound), on its lineage's route graph as last built;
/// - `prey_lost`: it lost that prey within `shun_s` (its own memory of the chase,
///   [`Hound::shuns`]).
///
/// The tactic chooses only prey it can reach and has not just lost, and walks a sated hound
/// home only along a way it knows; without these a brain could not tell its search with such
/// a prey beside it from a hunt, or its rest away from a den it cannot reach from the walk
/// home. Read only; no slot prey reads 0 on both prey channels. A brain body's lost chases
/// are its teacher's memory (the tactic writes it), so only a heuristic or dry-taught hound
/// fills `prey_lost`.
pub(crate) fn reach(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, prey: &Track, fresh_s: f64) -> [f64; 3] {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let den = f64::from(super::den_way(fauna, a, view));
    let Some(founder) = a.founder else { return [den, 0.0, 0.0] };
    let phys = fauna.config.founder(founder);
    let slot = prey.known && fresh_s > 0.0 && prey.age(fauna.tick) as f64 * DT <= fresh_s;
    let (Some(pk), Some(h), true) = (phys.pack, phys.active_hunter(), slot) else { return [den, 0.0, 0.0] };
    let geometry = phys.body_at(a.body);
    let way = fauna
        .pack_routes
        .get(&founder.index())
        .is_some_and(|c| reachable_on(fauna, c.graph(), view.config.voxel_m, founder, &pk, &geometry, &h, a, prey));
    [den, f64::from(way), f64::from(memory(fauna, a.id).shuns(prey.id, fauna.tick))]
}

/// **Commit** hound `i` to `p` (a chase): its memory, focus, the hunt cue, and bookkeeping.
fn commit(fauna: &mut crate::live::Cx<'_>, i: usize, p: &Pick, tac: &Tactics) {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let ring = fauna.geometry_wrap();
    // Bookkeeping reads the chase state before this commitment (BONDS stage 1: the hound's own).
    bookkeep_start(fauna, i, p);
    bookkeep_take(fauna, i, p.track.id);
    let mm = fauna.side.hounds.entry(a.id).or_default();
    let fresh = mm.target != Some(p.track.id);
    mm.target = Some(p.track.id);
    mm.committed = true;
    mm.test = TestPhase::None;
    mm.since_tick = now;
    mm.until_tick = now + cubarium_voxel::ticks_at_least_one(tac.commit_s);
    mm.progress_tick = now;
    mm.best_m = gap(a.pose.x, a.pose.z, p.track.x, p.track.z, ring).2;
    mm.saw_lame = p.track.lame;
    if fresh {
        mm.last = [p.track.x, p.track.z];
        mm.last_tick = p.track.tick;
        mm.vel = [0.0, 0.0];
    }
    fauna.side.percepts.entry(a.id).or_default().set_focus(p.track.id, now);
    let call = call_kind(fauna, i, HUNT_CUE);
    if call > 0 {
        fauna.side.hound_teach.entry(a.id).or_default().call = call;
    }
}

/// Drop hound `i`'s hunt (fed, resting, whelping): bookkeeping with `why`.
fn drop_hunt(fauna: &mut crate::live::Cx<'_>, i: usize, why: crate::ChaseEnd) {
    let id = fauna.animals[i].id;
    let mut mem = memory(fauna, id);
    let Some(tid) = mem.target else { return };
    let committed = mem.committed;
    mem.drop_target();
    fauna.side.hounds.insert(id, mem);
    if committed {
        bookkeep_end(fauna, i, tid, why);
    }
}

/// **Give up** (§4.3): break off, shun the target, the regroup howl, rest; bookkeeping.
#[allow(clippy::too_many_arguments)]
fn start_give_up(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, own: u64, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, k: Track, why: GiveUp) -> Actions {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let mut mem = memory(fauna, a.id);
    let Some(tid) = mem.target else { return Actions::REST };
    mem.drop_target();
    mem.shun(tid, now + cubarium_voxel::ticks_at_least_one(tac.shun_s));
    mem.gave_up_tick = now;
    // HOUND-WOUND: it walks off the kicker that hurt it (or the nearest it senses), not the
    // target.
    let ring = view.config.wrap_m();
    mem.gave_up_at = retreat_from(fauna, i, tac, ring).map_or([k.x, k.z], |q| [q.x, q.z]);
    fauna.side.hounds.insert(a.id, mem);
    fauna.ledger_mut().hound_give_ups += 1;
    bookkeep_give_up(fauna, i, lineage_of(fauna, tid).unwrap_or(usize::from(k.lineage)));
    bookkeep_end(fauna, i, tid, why.chase_end());
    let call = call_kind(fauna, i, REGROUP_HOWL);
    teach(fauna, a.id, "give_up", "give_up", Subject::of_track(&k), call);
    let den = crate::pack::den_of(fauna, own).unwrap_or(a.site);
    rest_off(fauna, i, view, tac, pk, h, geometry, mem, den)
}

/// After giving up, or lying up: clear of a kicker first ([`keep_clear`]); then, HOUND-WOUND,
/// with a kicker it senses or remembers ([`retreat_from`]: the one that hurt it, else the
/// nearest) off it to `retreat_m` and rest there while it still senses it (a walk home past
/// the kicker took it back to the edge of the guard's reach); else home when it can walk there
/// (its den walk); else off the point it gave up at to `retreat_m`; then rest.
#[allow(clippy::too_many_arguments)]
fn rest_off(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, mem: Hound, den: Site) -> Actions {
    rest_off_by(fauna, i, view, tac, pk, h, geometry, mem, den, false)
}

/// [`rest_off`], or VH-MEND, `lying` up: clear of a kicker and off one it still senses as
/// there, then home by its route whatever its reserve ([`crate::pack::home_trip`] unbudgeted:
/// at the den is where its packmates feed it, [`crate::pack`]'s provisioning) and, at the
/// den, rest there; with no way home, as [`rest_off`].
#[allow(clippy::too_many_arguments)]
fn rest_off_by(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, _pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, mem: Hound, den: Site, lying: bool) -> Actions {
    let a = fauna.animals[i];
    let Some(founder) = a.founder else { return Actions::REST };
    let ring = view.config.wrap_m();
    // VH-FEED-KICK: the kicker that ended the hunt first (the hunt is dropped: every kicker).
    if let Some((act, _)) = keep_clear(fauna, i, view, tac, None, ring) {
        return act;
    }
    let off = |fauna: &mut crate::live::Cx<'_>, from: [f64; 2]| {
        let (_, _, d) = gap(a.pose.x, a.pose.z, from[0], from[1], ring);
        if !(d < tac.retreat_m && d > 1e-9) {
            return None;
        }
        walk_off(fauna, view, founder, &a, from, ring)
    };
    if let Some(k) = retreat_from(fauna, i, tac, ring) {
        return off(fauna, [k.x, k.z]).unwrap_or(Actions::REST);
    }
    let trip = if lying { crate::pack::home_trip(fauna, i, view, false) } else { crate::pack::Home::NoWay };
    if trip == crate::pack::Home::At {
        return Actions::REST;
    }
    if trip == crate::pack::Home::Walk || (!lying && must_walk_home(fauna, i, view)) {
        let (to, routed) = way_home(fauna, view, founder, &a, geometry, h, den);
        if routed {
            return route_go(fauna, view, &a, founder, to, ring, 0.0);
        }
        return go_to(&a, to.0, to.1, ring, 0.0, 0.0);
    }
    off(fauna, mem.gave_up_at).unwrap_or(Actions::REST)
}

/// **VH-WAYHOME, a walk off a point** (`from`, the kicker it retreats from or where it gave
/// up, [`rest_off`]) by pack body `a`'s route graph: toward the neighbouring node of the one
/// it stands on ([`crate::pack::stand_node`]) whose centre is farthest from the point, if
/// any is farther than its own node's (as a cornered flight's walk off, [`crate::vigil`]);
/// on its graph with none, no walk (`None`: it rests). Off its graph, toward the first face
/// of its own body's way back on ([`crate::encounter::RouteGraph::way_on_path`], out to
/// `pit_search_m`); with none, no walk. Each step is one its motor walks, and each takes it
/// farther from the point, so the walk ends. The straight walk off held its heading into
/// whatever stood in the way: in seed 1's terrarium-wide world a starving Veilhound lying up
/// 5 m from where it gave up faced a cliff and pressed it for two hours, never the 8 m
/// (`retreat_m`) off that would end the walk.
fn walk_off(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, a: &Animal, from: [f64; 2], ring: cubarium_voxel::WrapM) -> Option<Actions> {
    let phys = *fauna.config.founder(founder);
    let graph = fauna.pack_routes(view, founder);
    let v = view.config.voxel_m;
    let toward = |a: &Animal, (x, z): (f64, f64)| {
        let (dx, dz, _) = gap(a.pose.x, a.pose.z, x, z, ring);
        head(a, dx.atan2(dz), 1.0, 0.0)
    };
    let Some(at) = crate::pack::stand_node(view, &graph, &phys, a) else {
        let t = phys.pack?;
        let g = phys.body_at(a.body);
        let r = g.footprint_radius();
        let cols = if r.is_finite() && v > 0.0 { (r / v).ceil().max(0.0) as u32 } else { 0 };
        let reach = (t.pit_search_m / v).ceil().min(f64::from(u32::MAX)) as u32;
        let (step, _, _) = graph.way_on_path(view, a.site, (a.pose.x, a.pose.z), r, g.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&g), cols, reach)?;
        return Some(toward(a, ((f64::from(step.x) + 0.5) * v, (f64::from(step.z) + 0.5) * v)));
    };
    let far = |j: usize| {
        let (x, z) = graph.centre(j);
        gap(x, z, from[0], from[1], ring).2
    };
    let here = far(at);
    let best = graph
        .neighbours(at)
        .map(|j| (far(j), graph.node_key(j), j))
        .filter(|&(d, _, _)| d > here)
        // PATH-S0: a tie goes to the lower key, not the lower index.
        .max_by(|p, q| p.0.total_cmp(&q.0).then(q.1.cmp(&p.1)))?;
    Some(toward(a, graph.centre(best.2)))
}

/// **HOUND-WOUND, the kicker a hound walks off from** after a give-up or as it lies up: of the
/// kickers it keeps clear of ([`kickers_kept`]: sensed now or remembered), the one it last saw
/// or felt kick (the one that hurt it), else the nearest; else the nearest grown kicker it
/// senses now ([`kicker`], not young). Its own senses and memory only.
fn retreat_from(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, tac: &Tactics, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Track> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let mem = memory(fauna, a.id);
    let near = |p: &&Track, q: &&Track| gap(a.pose.x, a.pose.z, p.x, p.z, ring).2.total_cmp(&gap(a.pose.x, a.pose.z, q.x, q.z, ring).2).then(p.id.cmp(&q.id));
    let kept = kickers_kept(fauna, i, tac);
    let hurt = kept.iter().filter(|t| mem.kick_seen(t.id).is_some()).max_by(|p, q| mem.kick_seen(p.id).cmp(&mem.kick_seen(q.id)).then(q.id.cmp(&p.id)));
    if let Some(k) = hurt.or_else(|| kept.iter().min_by(near)) {
        return Some(*k);
    }
    let now = fauna.tick;
    let len = Me::of(fauna, a).len;
    let fresh = 2 * fauna.config.perception.stagger_ticks();
    fauna
        .percept(a.id)?
        .tracks()
        .iter()
        .filter(|t| t.known && t.class == class::PREY && now.saturating_sub(t.tick) <= fresh && kicker(tac, t, len) && !looks_young(&fauna.config, tac, t))
        .min_by(near)
        .copied()
}

/// **HOUND-WOUND, lying up** ([`Tactics::lie_up_wound`]) with no hunt in hand: hungry, to a
/// regroup howl it heard within `howl_keep_s` (the pack at a kill: it feeds there), else off
/// the kicker and, VH-MEND, home to its den by its route to lie up there, fed like a pup
/// ([`rest_off_by`]; with no way home, off the point it gave up at as before). No hunt cue, scent, packmate or patrol is followed.
#[allow(clippy::too_many_arguments)]
fn lie_up(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, den: Site) -> Actions {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let mem = memory(fauna, a.id);
    if let Some(founder) = a.founder.filter(|_| a.eating && tac.heed_howl && mem.howl_tick > 0) {
        // VH-POINTS: the walk keeps off foreign ground ([`call_walk_keeps_off`]).
        if now.saturating_sub(mem.howl_tick) as f64 * DT <= tac.howl_keep_s && gap(a.pose.x, a.pose.z, mem.howl[0], mem.howl[1], ring).2 > tac.follow_m && !call_walk_keeps_off(fauna, view, &a, tac, pk, den, (mem.howl[0], mem.howl[1])) {
            label(fauna, a.id, "search", Subject::None);
            return walk_to(fauna, view, founder, &a, geometry, h, pk, (mem.howl[0], mem.howl[1]), a.site.y, 1.0, tac.follow_m, 0.0);
        }
    }
    label(fauna, a.id, "rest", Subject::None);
    // VH-MEND: it lies up at its den, where the pack feeds it.
    rest_off_by(fauna, i, view, tac, pk, h, geometry, mem, den, true)
}

/// **The test** (§4.2, §4.3): approach openly to `test_m`, watch, a short rush; at its end,
/// or as soon as one of the group bolts worth a chase, commit to the best of the group, else
/// break off (the group shunned, the howl, rest).
#[allow(clippy::too_many_arguments)]
fn test_step(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, own: u64, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, mut mem: Hound) -> Actions {
    let a = fauna.animals[i];
    let founder = a.founder.expect("a pack lineage");
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let Some(p) = mem.target.and_then(|tid| assess_of(fauna, i, tid)) else {
        fauna.side.hounds.entry(a.id).or_default().drop_target();
        return Actions { forward: 0.0, turn: 0.0, feed: 0.0 };
    };
    let t = p.track;
    // The group: the target and its kin it senses within `group_m`.
    let lost = fauna.config.founder(founder).intent.subject_lost_s;
    let group: Vec<Track> = prey_of(fauna, a.id, lost).into_iter().filter(|k| k.lineage == t.lineage && gap(t.x, t.z, k.x, k.z, ring).2 <= tac.group_m).collect();
    let best = group.iter().filter_map(|k| assess_of(fauna, i, k.id)).filter(|q| !mem.shuns(q.track.id, now)).fold(None::<Pick>, |b, q| match b {
        Some(b) if b.assess.value >= q.assess.value => Some(b),
        _ => Some(q),
    });
    // One that bolts and is worth it is taken at once (selection by pursuit).
    if let Some(q) = best.filter(|q| q.assess.value >= tac.commit_value && (q.assess.fleeing || !q.assess.in_group)) {
        fauna.ledger_mut().hound_test_commits += 1;
        commit(fauna, i, &q, tac);
        return chase(fauna, i, view, own, tac, pk, h, geometry, memory(fauna, a.id)).unwrap_or(Actions { forward: 0.0, turn: 0.0, feed: 1.0 });
    }
    let since = now.saturating_sub(mem.phase_tick) as f64 * DT;
    let d = gap(a.pose.x, a.pose.z, t.x, t.z, ring).2;
    let subject = Subject::of_track(&t);
    match mem.test {
        TestPhase::None | TestPhase::Approach => {
            // VH-STILL: the approach's walk stops within `arrive_m` of its point `test_m`
            // short, so arrived it may stand up to `arrive_m` past `test_m`: that is the watch,
            // not a still approach for good (a starving juvenile stood 5.03 m off a bellwing,
            // every action off, its patrol never reached: s2a720 m871).
            if d <= tac.test_m + tac.arrive_m {
                mem.test = TestPhase::Watch;
                mem.phase_tick = now;
                fauna.side.hounds.insert(a.id, mem);
                label(fauna, a.id, "test", subject);
                return face_point(&a, t.x, t.z, ring, 0.0);
            }
            // VH-STILL-2: an approach that has not closed by `progress_m` in `give_up_stall_s`
            // (its point unreachable: a hound stood at a hole's edge 5.5 m off a calf it saw
            // every tick, its other rules never run) is broken off as a test is.
            if mem.test == TestPhase::Approach && now.saturating_sub(mem.progress_tick) as f64 * DT >= tac.give_up_stall_s {
                return break_off(fauna, i, view, own, tac, pk, h, geometry, mem, &t, &group);
            }
            mem.test = TestPhase::Approach;
            fauna.side.hounds.insert(a.id, mem);
            label(fauna, a.id, "test", subject);
            // Openly, to `test_m` short of it, from its own side.
            let (dx, dz, dd) = gap(t.x, t.z, a.pose.x, a.pose.z, ring);
            let (ux, uz) = if dd > 1e-9 { (dx / dd, dz / dd) } else { (0.0, 1.0) };
            let goal = (t.x + ux * tac.test_m, t.z + uz * tac.test_m);
            walk_to(fauna, view, founder, &a, geometry, h, pk, goal, t.site.1, 1.0, tac.arrive_m, 0.0)
        }
        TestPhase::Watch => {
            label(fauna, a.id, "test", subject);
            if since >= tac.test_watch_s {
                mem.test = TestPhase::Rush;
                mem.phase_tick = now;
                fauna.side.hounds.insert(a.id, mem);
                let call = call_kind(fauna, i, HUNT_CUE);
                teach(fauna, a.id, "test", "test", subject, call);
            }
            face_point(&a, t.x, t.z, ring, 0.0)
        }
        TestPhase::Rush => {
            if since >= tac.test_rush_s {
                match best.filter(|q| q.assess.value >= tac.commit_value) {
                    Some(q) => {
                        fauna.ledger_mut().hound_test_commits += 1;
                        commit(fauna, i, &q, tac);
                        return chase(fauna, i, view, own, tac, pk, h, geometry, memory(fauna, a.id)).unwrap_or(Actions { forward: 0.0, turn: 0.0, feed: 1.0 });
                    }
                    None => return break_off(fauna, i, view, own, tac, pk, h, geometry, mem, &t, &group),
                }
            }
            label(fauna, a.id, "test", subject);
            let top = crate::gait::sprint_forward(&fauna.config, founder);
            if let Some(act) = close_in(fauna, view, founder, &a, &t, geometry, h, pk, ring) {
                return timed(fauna, tac, &a, geometry, h, &t, &mem, ring, act);
            }
            let act = walk_to(fauna, view, founder, &a, geometry, h, pk, (t.x, t.z), t.site.1, top, 0.0, 1.0);
            timed(fauna, tac, &a, geometry, h, &t, &mem, ring, act)
        }
    }
}

/// **A test's break-off** ([`test_step`]): the group shunned for `shun_s`, the give-up
/// stamped and counted, the howl, rest.
#[allow(clippy::too_many_arguments)]
fn break_off(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, own: u64, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, mut mem: Hound, t: &Track, group: &[Track]) -> Actions {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let until = now + cubarium_voxel::ticks_at_least_one(tac.shun_s);
    let tid = t.id;
    mem.drop_target();
    for k in group {
        mem.shun(k.id, until);
    }
    mem.shun(tid, until);
    mem.gave_up_tick = now;
    mem.gave_up_at = retreat_from(fauna, i, tac, ring).map_or([t.x, t.z], |q| [q.x, q.z]);
    fauna.side.hounds.insert(a.id, mem);
    fauna.ledger_mut().hound_give_ups += 1;
    bookkeep_give_up(fauna, i, lineage_of(fauna, tid).unwrap_or(usize::from(t.lineage)));
    bookkeep_end(fauna, i, tid, crate::ChaseEnd::BrokeOff);
    let call = call_kind(fauna, i, REGROUP_HOWL);
    teach(fauna, a.id, "test", "give_up", Subject::of_track(t), call);
    let den = crate::pack::den_of(fauna, own).unwrap_or(a.site);
    rest_off(fauna, i, view, tac, pk, h, geometry, mem, den)
}

/// The committed options' scores (logits; `−∞` masked) for hound `i` on target `p`, with the
/// points its skills would take: the cut-off point and the interception point.
struct Options {
    scores: Vec<f64>,
    cut: Option<(f64, f64)>,
    intercept: Option<(f64, f64)>,
    dc: f64,
    da: f64,
    others: Vec<(f64, f64)>,
    opening: bool,
}

#[allow(clippy::too_many_arguments)]
fn options(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, mem: &Hound, p: &Pick) -> Options {
    let a = fauna.animals[i];
    let founder = a.founder.expect("a pack lineage");
    let now = fauna.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let lost = fauna.config.founder(founder).intent.subject_lost_s;
    let t = p.track;
    let s = p.assess;
    let mates = mates_of(fauna, a.id, tac, lost);
    let prey = prey_of(fauna, a.id, lost);
    let kin: Vec<Track> = prey.iter().filter(|k| k.id != t.id && k.lineage == t.lineage && !looks_young(&fauna.config, tac, k)).copied().collect();
    let mut sc = vec![f64::NEG_INFINITY; VEILHOUND.len()];
    let dc = safe_m(tac, &t, &s, mem, now);
    let da = tac.da_factor * dc;
    let (_, _, d) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
    // Roles read from packmates' movement: driving (moving at it, nearer than this hound).
    let driving = mates.iter().any(|m| {
        let (mx, mz, md) = gap(m.x, m.z, t.x, t.z, ring);
        m.moving && md < d && md > 1e-9 && angle_between(m.heading, mx.atan2(mz)) <= tac.role_heading_deg.to_radians()
    });
    let signs = f64::from(u8::from(s.fleeing) + u8::from(s.young) + u8::from(s.lame) + u8::from(s.kin_m > tac.isolation_m));
    sc[ix("drive")] = tac.w_drive + tac.drive_bonus * signs - if driving { tac.role_damp } else { 0.0 };
    // Cut off: between it and its nearest grown kin, beyond each one's reach as judged.
    let nearest = kin.iter().min_by(|x, y| gap(t.x, t.z, x.x, x.z, ring).2.total_cmp(&gap(t.x, t.z, y.x, y.z, ring).2));
    let mut cut = None;
    if let Some(dk) = nearest {
        let me = Me::of(fauna, &a);
        let mem2 = *mem;
        let dk_assess = assess(&fauna.config, tac, pk, &me, &mem2, dk, &prey, &mates, now, ring);
        let d_safe = safe_m(tac, dk, &dk_assess, &mem2, now);
        let others: Vec<(Track, f64)> = kin.iter().map(|k| {
            let ka = assess(&fauna.config, tac, pk, &me, &mem2, k, &prey, &mates, now, ring);
            (*k, safe_m(tac, k, &ka, &mem2, now))
        }).collect();
        let (own_r, _) = node_radii(geometry, h, v);
        let graph = fauna.pack_routes(view, founder);
        let from = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r);
        let cruise = fauna.config.manifest(founder).cruise_m_per_s;
        let field = from.map(|f| graph.distances(f, reach_steps(pk, cruise, v)));
        let width = view.config.width;
        let depth = view.config.depth;
        let mut ok = |q: (f64, f64)| {
            // Safe from every grown kin it senses, and reachable on its route graph.
            if others.iter().any(|(k, sm)| gap(k.x, k.z, q.0, q.1, ring).2 < *sm) {
                return false;
            }
            let (Some(field), Some(_)) = (field.as_ref(), from) else { return true };
            let site = Site { x: ((q.0 / v).floor() as i64).rem_euclid(i64::from(width)) as u32, y: t.site.1, z: if ring.z_m > 0.0 { view.config.wrap().z((q.1 / v).floor() as i64).unwrap() } else { ((q.1 / v).floor().max(0.0) as u32).min(depth.saturating_sub(1)) } };
            graph.node_near(site, q, own_r + 1).is_some_and(|j| field.contains_key(&j))
        };
        cut = cut_off_point((t.x, t.z), (dk.x, dk.z), dc, d_safe, tac.cut_fraction, ring, &mut ok);
        if let Some(c) = cut {
            let to_adults = s.moving && {
                let (kx, kz, _) = gap(t.x, t.z, dk.x, dk.z, ring);
                angle_between(t.heading, kx.atan2(kz)) < FRAC_PI_2
            };
            let reasons = f64::from(u8::from(s.young || to_adults) + u8::from(driving));
            let taken = mates.iter().any(|m| gap(m.x, m.z, c.0, c.1, ring).2 <= tac.cut_taken_m);
            sc[ix("cut_off")] = tac.w_cut_off + tac.cut_bonus * reasons - if taken { tac.role_damp } else { 0.0 };
        }
    }
    // Intercept: a moving target it can head off.
    let mut intercept = None;
    let speed = fauna.config.manifest(founder).cruise_m_per_s * crate::gait::sprint_forward(&fauna.config, founder);
    let vel = (mem.vel[0], mem.vel[1]);
    let vs = (vel.0 * vel.0 + vel.1 * vel.1).sqrt();
    if s.moving && vs > 1e-6 {
        let (own_r, _) = node_radii(geometry, h, v);
        let graph = fauna.pack_routes(view, founder);
        let tfrom = graph.node_near(t.face(), (t.x, t.z), own_r);
        let width = view.config.width;
        let depth = view.config.depth;
        let mut clear = |q: (f64, f64)| {
            let Some(tf) = tfrom else { return true };
            let site = Site { x: ((q.0 / v).floor() as i64).rem_euclid(i64::from(width)) as u32, y: t.site.1, z: if ring.z_m > 0.0 { view.config.wrap().z((q.1 / v).floor() as i64).unwrap() } else { ((q.1 / v).floor().max(0.0) as u32).min(depth.saturating_sub(1)) } };
            graph.node_near(site, q, own_r + 1).is_some_and(|j| graph.walk_line_to(tf, (t.x, t.z), q, j))
        };
        if let Some((q, _)) = intercept_point((a.pose.x, a.pose.z), (t.x, t.z), vel, speed, tac.lead_max_s, tac.lead_min_s, ring, &mut clear) {
            // Worth it when straight pursuit lags: crossing its path or as fast as it.
            let (bx, bz, _) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
            let crossing = angle_between(vel.0.atan2(vel.1), bx.atan2(bz)) > tac.intercept_cross_deg.to_radians();
            if crossing || vs >= tac.intercept_pace_ratio * speed {
                intercept = Some(q);
                sc[ix("intercept")] = tac.w_intercept;
            }
        }
    }
    // Encircle and harry: a kicker standing at bay.
    let others: Vec<(f64, f64)> = mates.iter().map(|m| (m.x, m.z)).chain(kin.iter().map(|k| (k.x, k.z))).collect();
    let mut opening = false;
    if s.kicker && s.at_bay {
        sc[ix("encircle")] = tac.w_encircle;
        let ringed = 1 + mates.iter().filter(|m| gap(m.x, m.z, t.x, t.z, ring).2 <= da).count() as u32;
        let faces_other = mates.iter().any(|m| faces(&t, m.x, m.z, tac.harry_face_deg, ring)) && !faces(&t, a.pose.x, a.pose.z, tac.harry_face_deg, ring);
        let cooling = mem.kick_seen(t.id).is_some_and(|at| now.saturating_sub(at) as f64 * DT <= tac.kick_recovery_s);
        opening = faces_other || cooling;
        if ringed >= tac.harry_hounds && opening {
            sc[ix("harry")] = tac.w_harry;
        }
    }
    Options { scores: sc, cut, intercept, dc, da, others, opening }
}

/// **The chase** of a committed hound: its options scored, one held (`hold_s`,
/// `switch_margin`), its skill run. `None` when it has no target it senses.
#[allow(clippy::too_many_arguments)]
fn chase(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, own: u64, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, mem: Hound) -> Option<Actions> {
    let a = fauna.animals[i];
    let founder = a.founder?;
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let p = assess_of(fauna, i, mem.target?)?;
    let t = p.track;
    let subject = Subject::of_track(&t);
    let o = options(fauna, i, view, tac, pk, h, geometry, &mem, &p);
    let knobs = fauna.config.founder(founder).intent;
    let valid: Vec<bool> = o.scores.iter().map(|s| s.is_finite()).collect();
    let probs = crate::intent::probabilities(&o.scores, &valid, knobs.temperature);
    let proposal = (0..probs.len()).filter(|&k| valid[k]).fold(None::<usize>, |b, k| match b {
        Some(j) if probs[j] >= probs[k] => Some(j),
        _ => Some(k),
    })?;
    // Its own hold (the intent record rides along: no rule reads it).
    let held_before = usize::from(mem.held);
    let early = mem.held_on != Some(t.id);
    let age = now.saturating_sub(mem.held_since) as f64 * DT;
    let held = crate::intent::arbitrate(&knobs, &valid, &probs, held_before, age, early);
    if held != held_before || early {
        let mm = fauna.side.hounds.entry(a.id).or_default();
        mm.held = held as u8;
        mm.held_since = now;
        mm.held_on = Some(t.id);
    }
    let name = VEILHOUND.name(held);
    let pname = VEILHOUND.name(proposal);
    let call = fauna.side.hound_teach.get(&a.id).map_or(0, |x| x.call);
    teach(fauna, a.id, pname, name, subject, call);
    let top = crate::gait::sprint_forward(&fauna.config, founder);
    let act = match name {
        "cut_off" if o.cut.is_some() => {
            let c = o.cut.expect("checked");
            if let Some(act) = close_in(fauna, view, founder, &a, &t, geometry, h, pk, ring) {
                act
            } else if gap(a.pose.x, a.pose.z, c.0, c.1, ring).2 <= tac.arrive_m {
                face_point(&a, t.x, t.z, ring, 1.0)
            } else {
                walk_to(fauna, view, founder, &a, geometry, h, pk, c, t.site.1, top, tac.arrive_m, 1.0)
            }
        }
        "intercept" if o.intercept.is_some() => {
            if let Some(act) = close_in(fauna, view, founder, &a, &t, geometry, h, pk, ring) {
                act
            } else {
                walk_to(fauna, view, founder, &a, geometry, h, pk, o.intercept.expect("checked"), t.site.1, top, 0.0, 1.0)
            }
        }
        "harry" | "encircle" => {
            // Harry: dart in for `harry_s` on an opening, then out to the ring; a new dart no
            // sooner than `harry_s` after the last one ended.
            let since = now.saturating_sub(mem.dart_tick) as f64 * DT;
            let mut darting = name == "harry" && mem.dart_tick > 0 && since <= tac.harry_s;
            if name == "harry" && o.opening && (mem.dart_tick == 0 || since > 2.0 * tac.harry_s) {
                fauna.side.hounds.entry(a.id).or_default().dart_tick = now;
                darting = true;
            }
            if darting && a.strike.is_none() {
                close_in(fauna, view, founder, &a, &t, geometry, h, pk, ring).unwrap_or_else(|| walk_to(fauna, view, founder, &a, geometry, h, pk, (t.x, t.z), t.site.1, top, 0.0, 1.0))
            } else {
                let vel = encircle_velocity((a.pose.x, a.pose.z), (t.x, t.z), &o.others, o.dc, o.da, tac, side_of(a.id), ring);
                let speed = (vel.0 * vel.0 + vel.1 * vel.1).sqrt();
                if speed < tac.still_pace {
                    face_point(&a, t.x, t.z, ring, 0.0)
                } else {
                    let m = fauna.config.manifest(founder);
                    let step = (m.cruise_m_per_s * m.controller_period_s).max(tac.arrive_m);
                    let goal = (a.pose.x + vel.0 / speed * step, a.pose.z + vel.1 / speed * step);
                    walk_to(fauna, view, founder, &a, geometry, h, pk, goal, a.site.y, speed.min(1.0), 0.0, 0.0)
                }
            }
        }
        _ => drive_step(fauna, i, view, own, pk, h, geometry, &t),
    };
    Some(timed(fauna, tac, &a, geometry, h, &t, &memory(fauna, a.id), ring, act))
}

/// **Drive**: the old driver's chase on the target as this hound senses it — the last
/// metres to its stand-off, its route, the stalk's quiet beyond `commit_m` and the rush.
#[allow(clippy::too_many_arguments)]
fn drive_step(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, own: u64, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, t: &Track) -> Actions {
    let a = fauna.animals[i];
    let founder = a.founder.expect("a pack lineage");
    let ring = view.config.wrap_m();
    if let Some(act) = close_in(fauna, view, founder, &a, t, geometry, h, pk, ring) {
        return act;
    }
    let cruise = fauna.config.manifest(founder).cruise_m_per_s;
    let act = match route_step(fauna, view, founder, own, pk, cruise, &a, t, geometry, h, (t.x, t.z)) {
        Some(p) => route_go(fauna, view, &a, founder, p, ring, 1.0),
        None => go_to(&a, t.x, t.z, ring, 0.5 * geometry.length_m, 1.0),
    };
    let d = gap(a.pose.x, a.pose.z, t.x, t.z, ring).2;
    match crate::vigil::stalk(fauna, &a, t, d, act.forward) {
        Some(forward) => {
            if forward > 1.0 {
                // The rush: the hunt cue.
                let call = call_kind(fauna, i, HUNT_CUE);
                if call > 0 {
                    fauna.side.hound_teach.entry(a.id).or_default().call = call;
                }
            } else if let Some(t2) = fauna.side.hound_teach.get_mut(&a.id) {
                if t2.held == "drive" && forward < act.forward {
                    t2.held = "stalk";
                    t2.proposal = "stalk";
                    hint(fauna, a.id, "stalk");
                }
            }
            Actions { forward, ..act }
        }
        None => act,
    }
}

/// **Search** (nothing to hunt): a hunt cue it heard (toward the caller), a regroup howl it
/// remembers, the scent, the nearest packmate it sees beyond `follow_m`, the patrol; one that
/// does not search ([`crate::pack::searches`]) with no hunt in hand rests (home first); at its
/// den, hungry, it howls now and then.
#[allow(clippy::too_many_arguments)]
fn search(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, tac: &Tactics, pk: &Pack, h: &crate::Hunter, geometry: &crate::Body, held: Actions, occupancy: Option<crate::senses::Occ<'_>>, den: Site) -> Actions {
    let a = fauna.animals[i];
    let founder = a.founder.expect("a pack lineage");
    let now = fauna.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let mem = memory(fauna, a.id);
    let phys = *fauna.config.founder(founder);
    let lost = phys.intent.subject_lost_s;
    label(fauna, a.id, "search", Subject::None);
    // At its den, hungry: the regroup howl now and then.
    let (dcx, dcz) = centre(den, v);
    if tac.den_howl_s > 0.0 && distance(&a, dcx, dcz, ring) <= pk.den_radius_m && (mem.den_howl_tick == 0 || now.saturating_sub(mem.den_howl_tick) as f64 * DT >= tac.den_howl_s) {
        let call = call_kind(fauna, i, REGROUP_HOWL);
        if call > 0 {
            fauna.side.hounds.entry(a.id).or_default().den_howl_tick = now;
            teach(fauna, a.id, "search", "search", Subject::None, call);
        }
    }
    // VH-POINTS (the parent's rule on Wrysk's standing go, 2026-12-07): a walk to its pack's cue
    // or howl keeps off foreign ground as its patrol does ([`call_walk_keeps_off`]); kept off, it
    // goes on below (on foreign ground, home). Before it, these calls took it across.
    if tac.heed_cue {
        if let Some(r) = cue_heard(fauna, a.id, phys.calls.keep_s) {
            if gap(a.pose.x, a.pose.z, r.x, r.z, ring).2 > tac.follow_m && !call_walk_keeps_off(fauna, view, &a, tac, pk, den, (r.x, r.z)) {
                return walk_to(fauna, view, founder, &a, geometry, h, pk, (r.x, r.z), a.site.y, 1.0, tac.follow_m, 0.0);
            }
        }
    }
    if tac.heed_howl && mem.howl_tick > 0 && now.saturating_sub(mem.howl_tick) as f64 * DT <= tac.howl_keep_s && gap(a.pose.x, a.pose.z, mem.howl[0], mem.howl[1], ring).2 > tac.follow_m && !call_walk_keeps_off(fauna, view, &a, tac, pk, den, (mem.howl[0], mem.howl[1])) {
        return walk_to(fauna, view, founder, &a, geometry, h, pk, (mem.howl[0], mem.howl[1]), a.site.y, 1.0, tac.follow_m, 0.0);
    }
    // BONDS-BATCH2 (Wrysk 2026-12-05, "1, keep off unless in real need like wolves do"): on
    // foreign ground, not in real need, it turns back home and patrols elsewhere ([`keeps_off`]).
    if keeps_off(fauna, view, &a, tac, den) {
        let until = now + cubarium_voxel::ticks_at_least_one(fauna.config.hunt.fruitless_memory_s);
        let m = &mut fauna.animals[i].hunt;
        if m.mode != crate::hunt::HuntMode::Idle {
            m.remember_fruitless(m.patch.0, m.patch.1, until);
        }
        m.mode = crate::hunt::HuntMode::Idle;
        m.samples = 0;
        label(fauna, a.id, "den", Subject::None);
        let (to, routed) = way_home(fauna, view, founder, &a, geometry, h, den);
        return if routed { route_go(fauna, view, &a, founder, to, ring, 0.0) } else { go_to(&a, to.0, to.1, ring, 0.0, 0.0) };
    }
    if let Some((x, z)) = scent_step(fauna, i, founder) {
        return go_to(&a, x, z, ring, 0.0, 1.0);
    }
    // Together: the nearest packmate it sees, when farther than the follow radius.
    let mates = mates_of(fauna, a.id, tac, lost);
    if let Some(m) = mates.iter().min_by(|x, y| x.d_m.total_cmp(&y.d_m).then(x.id.cmp(&y.id))) {
        if gap(a.pose.x, a.pose.z, m.x, m.z, ring).2 > pk.follow_radius_m {
            return walk_to(fauna, view, founder, &a, geometry, h, pk, (m.x, m.z), m.site.1, 1.0, pk.follow_radius_m, 0.0);
        }
    }
    // BONDS-PATROL (Wrysk 2026-12-04, "definitely 1"): the patrol, for a hungry hound that
    // its heuristic holds still or creeping, with or without feed: the lanternjaw's wait
    // beside a crown holds feed off, and a hungry hound held there (or at its den) stood until
    // its reserve ran into its emergency (VH-BOLD's gate was that emergency). Its hunger, not
    // the hold's feed, sends it out over its ground. BONDS-GORGE (Wrysk 2026-12-05, "gorge
    // then rest like wolves do"): only one that searches ([`crate::pack::searches`]: its
    // emergency, or an empty stomach and a reserve under `search_reserve`); a well-stocked one
    // stays. BONDS-GORGE-FIX: the hold's feed (on whenever its eating latch is) no longer
    // opens the patrol, which let a well-stocked hound patrol in its hours.
    if fauna.config.hunt.patrol && crate::pack::searches(&fauna.config, &a) && held.forward <= fauna.config.teachers.stalk && !crate::hunt::mouth_on_carcass(&fauna.remains, view, &a, geometry, fauna.config.founder(founder).dead_left(founder)) {
        if let Some((go, _)) = crate::hunt::steer(fauna, i, view, fv, occupancy) {
            return go;
        }
    }
    // BONDS-GORGE-INDEP (Wrysk 2026-12-05, "gorge then rest like wolves do"): one that does not
    // search, with no hunt in hand and nothing above to go to, does not walk on its heuristic's
    // own walk (the ambush teacher's walk to a crown, its move on from a fruitless wait), which
    // took a well-stocked hungry hound 3-4 m off its den in its hours: it rests, walking home
    // first as a fed hound does.
    if !crate::pack::searches(&fauna.config, &a) && mem.target.is_none() {
        if crate::pack::must_walk_home(fauna, i, view) {
            let (to, routed) = way_home(fauna, view, founder, &a, geometry, h, den);
            if routed {
                label(fauna, a.id, "den", Subject::None);
                return route_go(fauna, view, &a, founder, to, ring, 0.0);
            }
        }
        label(fauna, a.id, "rest", Subject::None);
        return Actions::REST;
    }
    held
}

/// **BONDS-BATCH2, whether searching hound `a` keeps off the ground it stands on** (Wrysk
/// 2026-12-05: "the patrol turns back at fresh foreign marks and crosses only when its reserve
/// is low (a knob)", "1, keep off unless in real need like wolves do"). All of, read off the
/// frozen layer and its own body and bonds:
/// - its own face is foreign ground to it ([`crate::pack::foreign_to`]: in its mark cell a mark
///   of a body it does not hold as a packmate, fresher than `social.mark_fresh` — a fade
///   `0.5^(age / mark_half_life_days)` above it — and no fresh mark of its own or a
///   packmate's);
/// - its own den's face is not ([`crate::pack::foreign_to`]): a hound whose den lies on
///   foreign ground, or with no den (its own face stands for one), does not turn back;
/// - its reserve, less what it holds back (`1 −` [`crate::step::hunger`], the reading
///   [`crate::pack::searches`] takes), is at or above `border_cross_reserve` of its cap: under
///   it, it is in real need and crosses.
///
/// A lineage with no social table never reads foreign ground.
pub(crate) fn keeps_off(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, tac: &Tactics, den: Site) -> bool {
    let see = fauna.see();
    minds_borders(&see, view, a, tac, den) && crate::pack::foreign_to(&see, a, a.site, view)
}

/// **VH-POINTS, whether hound `a` keeps off a walk to a pack call heard at `to`** (a regroup
/// howl or a hunt cue; the parent's rule on Wrysk's standing go, 2026-12-07: walks to a howl or
/// cue respect foreign ground, as its other walks do). The patrol's keep-off, read for this
/// walk: a hound that minds borders ([`minds_borders`]: not in real need, its den's face not
/// foreign) keeps off when the ground it stands on is foreign ([`keeps_off`]) or the place it
/// would walk to is ([`crate::pack::foreign_at`], as the patrol's choice of place reads it,
/// `crate::hunt::choose_patch`). Never toward its own den (`to` within `den_radius_m` of the
/// centre of `den`) or its own dependent young (one it senses within `follow_m` of `to`).
/// Read off the frozen layer and its own body, bonds and percept.
#[allow(clippy::too_many_arguments)]
fn call_walk_keeps_off(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, tac: &Tactics, pk: &Pack, den: Site, to: (f64, f64)) -> bool {
    let see = fauna.see();
    let ring = view.config.wrap_m();
    let (dcx, dcz) = centre(den, view.config.voxel_m);
    if gap(to.0, to.1, dcx, dcz, ring).2 <= pk.den_radius_m {
        return false;
    }
    if !minds_borders(&see, view, a, tac, den) {
        return false;
    }
    let young_there = a.founder.zip(crate::bonds::Rules::of_body(&see.config, a)).is_some_and(|(f, r)| {
        let lost = see.config.founder(f).intent.subject_lost_s;
        let bonds = see.side.bonds().get(&a.id);
        see.percept(a.id).is_some_and(|p| {
            p.tracks().iter().any(|t| {
                t.known
                    && age_s(t, see.tick) <= lost
                    && gap(t.x, t.z, to.0, to.1, ring).2 <= tac.follow_m
                    && bonds.and_then(|b| b.get(t.id, see.tick, &r)).is_some_and(|b| b.kind == crate::bonds::BondKind::Young && b.dependent_care(see.tick))
            })
        })
    });
    !young_there && (crate::pack::foreign_to(&see, a, a.site, view) || crate::pack::foreign_at(&see, a, to, view))
}

/// **Whether searching hound `a` minds other packs' ground** ([`keeps_off`] but for where it
/// stands): its reserve, less what it holds back, at or above `border_cross_reserve` of its
/// cap, and its den's face (`den`) not foreign to it.
fn minds_borders(see: &crate::live::See<'_>, view: &VoxelView<'_>, a: &Animal, tac: &Tactics, den: Site) -> bool {
    let Some(f) = a.founder else { return false };
    let stocked = 1.0 - crate::step::hunger(a, &see.config.founder(f).core);
    stocked >= tac.border_cross_reserve && !crate::pack::foreign_to(see, a, den, view)
}

/// **BONDS-BATCH3, whether the patrol of body `a` passes over foreign places** (Wrysk
/// 2026-12-05: "1, keep off unless in real need like wolves do"): for a body of a pack lineage
/// that minds borders as [`keeps_off`] reads it (its own tactics at its dials; its den, or its
/// own face with none), `crate::hunt::choose_patch` does not choose a place that reads foreign
/// to it ([`crate::pack::foreign_at`]). `Some(its den)` when it does, `None` otherwise (in real
/// need, a den on foreign ground, no pack table). Read off the frozen layer and its own body
/// and bonds.
pub(crate) fn patrol_keeps_off(see: &crate::live::See<'_>, view: &VoxelView<'_>, a: &Animal) -> Option<Site> {
    let pk = see.config.founder(a.founder?).pack?;
    let tac = crate::temperament::Dials::of(&see.config, a).tactics(&pk.tactics);
    let den = crate::pack::den_of(see, a.id).unwrap_or(a.site);
    minds_borders(see, view, a, &tac, den).then_some(den)
}

// ------------------------------------------------------------------ strikes and couplings

/// **What a tactics hound may strike** (§4.2, §11.4): its target, or a young body it senses
/// whose one-hound `p_kill` is at least `substitute_p_kill` (an explicit substitution).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StrikeRule {
    pub target: Option<u64>,
    pub substitutes: Vec<u64>,
    /// BONDS P4: the grown hound its meeting's fight lets it strike ([`contest_rival`]),
    /// whatever its prey list says.
    pub rival: Option<u64>,
}

impl StrikeRule {
    pub(crate) fn allows(&self, id: u64) -> bool {
        self.target == Some(id) || self.substitutes.contains(&id) || self.rival == Some(id)
    }
}

/// The strike rule of body `i`: `None` (no restriction) unless it is a grown member of a pack
/// whose tactics are on. A heuristic hound's target is its memory's; a brain's, its intent
/// record's body subject (no subject: no restriction, the old capsule rule).
pub(crate) fn strike_rule(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> Option<StrikeRule> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let f = a.founder?;
    let phys = fauna.config.founder(f);
    let pk = phys.pack?;
    if crate::social::dependent(&fauna.config, a) {
        return None;
    }
    let target = if fauna.controllers.layer(a.id) == crate::Layer::Heuristic {
        memory(fauna, a.id).target
    } else {
        Some(a.intent.subject.body()?)
    };
    let tac = pk.tactics;
    let lost = phys.intent.subject_lost_s;
    let substitutes = prey_of(fauna, a.id, lost)
        .iter()
        .filter(|t| looks_young(&fauna.config, &tac, t) && Some(t.id) != target)
        .filter(|t| assess_of(fauna, i, t.id).is_some_and(|p| p.assess.p_one >= tac.substitute_p_kill))
        .map(|t| t.id)
        .collect();
    Some(StrikeRule { target, substitutes, rival: contest_rival(fauna, i) })
}

/// **The last metres** (the pack's [`super::close_in`]) for a tactics hound: with
/// [`Tactics::lead_close`] and the target seen moving, its forward gains the target's pace
/// away from it (its own velocity estimate over cruise), up to its sprint, while it walks on
/// the target (a pivot or a step off is left as it is).
#[allow(clippy::too_many_arguments)]
fn close_in(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, a: &Animal, t: &Track, geometry: &crate::Body, h: &crate::Hunter, pk: &Pack, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Actions> {
    let ring = ring.into();
    let act = super::close_in(fauna, view, founder, a, t, geometry, h, pk, ring)?;
    if !pk.tactics.lead_close || !t.moving || act.forward <= 0.0 {
        return Some(act);
    }
    let mem = memory(fauna, a.id);
    let (dx, dz, d) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
    let away = if d > 1e-9 { (mem.vel[0] * dx + mem.vel[1] * dz) / d } else { 0.0 };
    let cruise = fauna.config.manifest(founder).cruise_m_per_s;
    if !(away > 0.0) || !(cruise > 0.0) {
        return Some(act);
    }
    let top = crate::gait::sprint_forward(&fauna.config, founder);
    Some(Actions { forward: (act.forward + away / cruise).min(top.max(act.forward)), ..act })
}

/// The horizontal distance from `p` to the segment `a → b`, on the ring.
fn to_segment(a: (f64, f64), b: (f64, f64), p: (f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let (bx, bz, _) = gap(a.0, a.1, b.0, b.1, ring);
    let (px, pz, _) = gap(a.0, a.1, p.0, p.1, ring);
    let len2 = bx * bx + bz * bz;
    let k = if len2 > 0.0 { ((px * bx + pz * bz) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ((px - k * bx).powi(2) + (pz - k * bz).powi(2)).sqrt()
}

/// **Strike timing** (VH-FIX, [`Tactics::time_strikes`]): for hound `a` (body `geometry`,
/// strike `h`) on target track `t` with its velocity estimate `vel` (its own sightings),
/// `Some(lands)` when the target sits in its strike capsule as it senses it — the jaw's sweep
/// from where it stands, `strike_reach` ahead — and `None` when it does not. `lands`: the
/// sweep of a lunge begun now (the windup standing, then `strike_reach` forward) meets the
/// target carried on at `vel` over the track's age, the windup and the lunge. Reads its own
/// body and what it senses (the track's place, size and age).
pub(crate) fn lunge_lands(config: &crate::FaunaConfig, a: &Animal, geometry: &crate::Body, h: &crate::Hunter, t: &Track, vel: (f64, f64), now: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<bool> {
    let ring = ring.into();
    let Some(&pf) = crate::Founder::ALL.get(usize::from(t.lineage)) else { return None };
    let pg = config.founder(pf).body_at(body_est(config, t));
    let radii = geometry.footprint_radius() + pg.footprint_radius();
    let (sin, cos) = a.pose.heading_rad.sin_cos();
    let jaw = h.jaw_forward_length_fraction * geometry.length_m;
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let from = (a.pose.x + jaw * sin, a.pose.z + jaw * cos);
    let to = (from.0 + reach * sin, from.1 + reach * cos);
    if to_segment(from, to, (t.x, t.z), ring) > radii {
        return None;
    }
    let lead = age_s(t, now) + h.windup_s + h.lunge_s;
    let there = (t.x + vel.0 * lead, t.z + vel.1 * lead);
    Some(to_segment(from, to, there, ring) <= radii)
}

/// [`lunge_lands`] applied to a tactics hound's actions: with the strike timed and its target
/// in the capsule where a lunge now would miss, the strike is held (`feed` 0) and it keeps
/// closing.
#[allow(clippy::too_many_arguments)]
fn timed(fauna: &(impl crate::live::AsSee + ?Sized), tac: &Tactics, a: &Animal, geometry: &crate::Body, h: &crate::Hunter, t: &Track, mem: &Hound, ring: impl Into<cubarium_voxel::WrapM> + Copy, act: Actions) -> Actions {
    let ring = ring.into();
    let fauna = &fauna.see();
    if !tac.time_strikes || act.feed <= 0.0 || a.strike.is_some() {
        return act;
    }
    let vel = if t.moving { (mem.vel[0], mem.vel[1]) } else { (0.0, 0.0) };
    match lunge_lands(&fauna.config, a, geometry, h, t, vel, fauna.tick, ring) {
        Some(false) => Actions { feed: 0.0, ..act },
        _ => act,
    }
}

/// **A prey seen running** (§2.1) for the stalk's rush: with tactics on, its track shows it
/// moving away from the hound (`flee_deg`), never its flight state; `None` for a lineage with
/// no pack table.
pub(crate) fn seen_running(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, t: &Track) -> Option<bool> {
    let fauna = &fauna.see();
    let tac = a.founder.and_then(|f| fauna.config.founder(f).pack).map(|p| p.tactics)?;
    let ring = fauna.geometry_wrap();
    let (dx, dz, d) = gap(a.pose.x, a.pose.z, t.x, t.z, ring);
    Some(t.moving && d > 1e-9 && angle_between(t.heading, dx.atan2(dz)) < tac.flee_deg.to_radians())
}

/// **Who works a hunkered prey** (§11.6, HERD's pry): hound `o` attacks `prey` by its own
/// local attack state — its tactics memory's target.
pub(crate) fn attacks(fauna: &(impl crate::live::AsSee + ?Sized), o: &Animal, prey: u64) -> bool {
    let fauna = &fauna.see();
    crate::pack::hound(&fauna.config, o) && fauna.side.hounds().get(&o.id).is_some_and(|h| h.target == Some(prey))
}

/// **The Social block's target and feast** (§2.1: no true pose): a pack body's target at its
/// last-known point in its own record (its tactics memory's target), and a carcass it knows
/// (its memory's).
pub(crate) fn social_target(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> Option<(f64, f64)> {
    let fauna = &fauna.see();
    if !crate::pack::hound(&fauna.config, a) {
        return None;
    }
    let tid = memory(fauna, a.id).target?;
    let p = fauna.percept(a.id)?;
    let t = p.track(tid).copied().or_else(|| Some(p.focus).filter(|f| f.known && f.id == tid))?;
    Some((t.x, t.z))
}

/// The face of the carcass a pack body knows (its memory's), where the dead body lies now;
/// `None` once it is gone.
pub(crate) fn social_feast(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> Option<Site> {
    let fauna = &fauna.see();
    if !crate::pack::hound(&fauna.config, a) {
        return None;
    }
    let c = memory(fauna, a.id).carcass?;
    crate::remains::find(&fauna.remains, c).map(|r| r.site)
}

/// **BONDS-GORGE-FIX: whether pack hound `a` knows of a meal to go to** (Wrysk 2026-12-05,
/// "gorge then rest like wolves do": the reserve line stops a hound roaming to find food, not
/// eating food that is there). Any of, read off its own memory and senses:
/// - the carcass its memory holds ([`Hound::carcass`]: its kill or one it fed at), still
///   lying with meat on it;
/// - a carcass its senses hold (within `hunt.carcass_scan_m`, not of its own lineage's dead it
///   leaves): awake, the scan where it stands now (it looks before it sleeps); asleep, its
///   percept's record;
/// - either of those only when it does not shun it ([`shuns_carcass`]) and its meal walk has
///   not marked the place fruitless ([`crate::hunt::HuntMemory::is_meal_fruitless`]): the
///   meal step would not walk there;
/// - carrion it smells and would follow ([`carrion_trail`]'s own conditions: its lineage
///   follows carrion, the reading at `smell_min` or above with a gradient, its trail not spent,
///   neither it nor the point a metre up the gradient within `carrion_trail_shun_m` of a place
///   a trail was given up);
/// - a regroup howl of its own (a packmate's feast call) heard within `howl_keep_s`, from
///   farther than `follow_m`, when its tactic heeds howls: the one it remembers or, newer, the
///   one its ears hold (so a hungry sleeper wakes to it).
///
/// Its appetite is not read here: [`crate::pack::stays_up`] asks it.
pub(crate) fn meal_known(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal) -> bool {
    let see = fauna.see();
    let Some(f) = a.founder else { return false };
    let phys = see.config.founder(f);
    let Some(pk) = phys.pack else { return false };
    let dials = crate::temperament::Dials::of(&see.config, a);
    let tac = dials.tactics(&pk.tactics);
    let cfg = dials.hunt(&see.config.hunt);
    let now = see.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let mem = memory(&see, a.id);
    let left = phys.dead_left(f);
    let usable = |c: u64| {
        crate::remains::find(&see.remains, c).is_some_and(|r| {
            let (x, z) = centre(r.site, v);
            r.edible() && !r.left_by(left) && !shuns_carcass(a, &mem, c, now) && !a.hunt.is_meal_fruitless(&cfg, x, z, now, ring)
        })
    };
    if mem.carcass.is_some_and(usable) {
        return true;
    }
    let p = see.percept(a.id);
    // BONDS-GORGE-INDEP: an awake hound looks before it sleeps (the carcass scan where it
    // stands now, [`crate::perception::carcass_scan`]: its record is refreshed only when its
    // tactic runs, after the circadian stage); a sleeper keeps what its last look left.
    let sensed: Vec<u64> = if a.state == crate::State::Asleep { p.map(|p| p.carcass_ids().collect()).unwrap_or_default() } else { crate::perception::carcass_scan(&see.config, &see.remains, a, view) };
    if sensed.into_iter().any(usable) {
        return true;
    }
    if crate::perception::follows_carrion(&see.config, f) && !mem.trail_spent {
        if let Some(r) = p.map(|p| p.scent[crate::ScentChannel::Carrion.index()]) {
            let g = (r.gx * r.gx + r.gz * r.gz).sqrt();
            if r.level >= phys.senses.smell_min && g > 0.0 && g.is_finite() {
                let to = (a.pose.x + r.gx / g, a.pose.z + r.gz / g);
                let shunned = |x: f64, z: f64| a.hunt.near_fruitless(see.config.hunt.carrion_trail_shun_m, x, z, now, ring);
                if !shunned(a.pose.x, a.pose.z) && !shunned(to.0, to.1) {
                    return true;
                }
            }
        }
    }
    // BONDS-GORGE-INDEP: the howl its ears hold as well as the one its memory holds
    // ([`remember_howl`] runs only in its tactic, so a sleeper's memory never takes one in):
    // a heard regroup howl of its own pack wakes a hungry sleeper.
    let heard = crate::calls::heard(&see, a.id).iter().filter(|r| usize::from(r.kind) == REGROUP_HOWL && crate::calls::from_own(r)).max_by_key(|r| r.tick).copied();
    let (howl, howl_tick) = match heard {
        Some(r) if r.tick > mem.howl_tick => ([r.x, r.z], r.tick),
        _ => (mem.howl, mem.howl_tick),
    };
    tac.heed_howl && howl_tick > 0 && now.saturating_sub(howl_tick) as f64 * DT <= tac.howl_keep_s && gap(a.pose.x, a.pose.z, howl[0], howl[1], ring).2 > tac.follow_m
}

#[cfg(test)]
#[path = "tactics_tests.rs"]
mod tactics_tests;

#[cfg(test)]
#[path = "vh_still_indep_tests.rs"]
mod vh_still_indep_tests;

#[cfg(test)]
#[path = "vh_wayhome_indep_tests.rs"]
mod vh_wayhome_indep_tests;

#[cfg(test)]
#[path = "vh_mend_tests.rs"]
mod vh_mend_tests;

#[cfg(test)]
#[path = "bonds_carrier_tests.rs"]
mod bonds_carrier_tests;

#[cfg(test)]
#[path = "bonds_carrier_indep_tests.rs"]
mod bonds_carrier_indep_tests;
