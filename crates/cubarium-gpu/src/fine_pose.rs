//! FINE-SKIN-APP (2026-10-24): **a rigged fine animal's pose from what the sim says it does**,
//! for any drawing of a rigged model (Arm SKIN's bending voxels or Arm LIVE's re-voxelised
//! mesh): each body's skinning rows ([`crate::frig::Rows`], model frame, world voxels)
//! this frame.
//!
//! - **What it does**: moving (its drawn ground speed, smoothed, above a threshold in body
//!   lengths a second) walks; otherwise eating grazes; otherwise it stands at rest (the rig's
//!   rest pose: every row the identity).
//! - **Clip time on the frame clock**: the walk clip advances at the body's drawn ground speed
//!   over the clip's own (`speed_mps`, a body length a second when the rig gives none), so its
//!   feet keep pace with the ground; the graze clip at its own rate, from its start each bout.
//!   Each body keeps its walk's phase (seeded from its id, so a herd is out of step).
//! - **Nothing pops**: a change of clip cross-fades from the pose it had (the blend it was in,
//!   when one was still fading) to the new clip's, over the look's fade, on the frame clock.
//! - **VEILHOUND-FINE: more looping clips**, each used only when the rig's entry names it
//!   ([`PoseClips`]): asleep plays its sleep; moving above a speed runs; still and alert stands
//!   upright; at rest it may play its rest clip rather than hold one pose. A body's states ride
//!   in [`States`].
//! - **VEILHOUND-CLIPS: the shows**: showing aggression plays its display clip, calling its
//!   pack a howl (one call, `howl_loops` loops of the clip, once it stands).
//! - **The order** (asleep first): asleep; moving (run, walk); eating; a due howl; display;
//!   alert (upright); rest. Eating beats the shows (a body at a kill that calls goes on
//!   feeding); a calling or displaying body that moves walks. In the air: eating; gliding
//!   (SKEWGAZE-GLIDE); else the walk clip (its wing beat).
//! - **Glide** (SKEWGAZE-GLIDE, Wrysk 2026-12-11: "add a glide when it coasts or comes down";
//!   [`PoseClips::glide`]): a body in the air glides (its glide clip, looped at its own rate)
//!   while it comes down, and flaps while it climbs; level, it glides at speed and flaps slowly,
//!   a level glide broken by a short burst of beats every so often. Speeds are its drawn ones,
//!   smoothed ([`States::height`] gives the vertical). The beat keeps its phase while it glides;
//!   a gliding body lands as a flapping one does.
//! - **When a call is howled**: a call (the body entering the calling set) is due while the
//!   signal that carries it lasts; it howls once the body stands (still, awake, not eating)
//!   with the signal still there, and is dropped when the signal ends before that, so a call
//!   made on the run, at a kill or asleep is never howled later. A howl begun plays through
//!   after the signal ends unless an act above it cuts in. A call arriving as the body stops is
//!   howled even though its smoothed drawn speed reads walking for a few frames more.
//! - **A call at a display** (HOWL-FIRST, Wrysk 2026-12-07: "probably howl first i guess"):
//!   the pack meeting howls on the tick its display opens, so a due howl comes before the
//!   display: the body howls standing, then rises into the display if its signal is still on.
//!   - A call that comes with a display signal (or one whose display opens before the body
//!     stood for it) stays due while either signal lasts, until the body stands: a hound that
//!     walks up as the meeting opens (its smoothed speed reads walking for longer than the
//!     call's signal) howls once it stands, then displays. When both signals end before it
//!     stands the call is dropped, never howled later. A call with no display signal keeps the
//!     rule above exactly.
//!   - A call that comes while the body is already reared in the display's loop (the display
//!     act with its lead-in done, or with no lead) and the display signal on is dropped: the
//!     display is not broken by a settle, a howl and a second rise. One that comes before that
//!     (standing, upright, or during the rise, which reverses from where it is) is howled
//!     first. A body first seen displaying is in the display's loop already.
//! - **Leads** (VEILHOUND-CLIPS, [`LeadClips`]): a state may have a one-shot clip that leads
//!   into its loop from standing and one that leads out back to standing. Entering the state
//!   plays the lead-in from its start and then the state's loop from its start; leaving plays
//!   the lead-out and then the next act. Two states with the same two leads are one posture
//!   (upright and display, both reared): a change between them fades. A body first seen in a
//!   state is shown in it at once.
//!   - **Interruptions**: a lead cut short by a change that keeps the body still reverses from
//!     where it is, along the clip it is playing (so it can never jump); one cut short by
//!     moving (walk or run) is dropped at once and the body fades into its walk from the pose
//!     it shows: the sim moves the body whether the picture is ready or not, so a lead never
//!     holds up motion.
//! - **Landing** (BELLWING-PERCH, [`PerchClips`]): a lead on rest with one clip played forward
//!   as the body comes to rest and backward before it does anything else, its landed pose
//!   (folded, settled on what it stands on) reached and left by the clip's own path; once
//!   landed it may play a slow looped clip. Unlike a state's lead it holds everything up,
//!   walking and flying included (the bellwing's unfolding before it flies).
//! - **Both on one species** (none has both today): the landing is the rest act's pose alone.
//!   With a landing, `Rest` shows the landing (and its landed loop) in place of the rest clip,
//!   held or played; every other act, VEILHOUND-FINE's asleep, run and upright included, is
//!   "anything else": it waits for the landing to run back to its start, as walking, flying
//!   and eating do.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::frig::{IDENTITY, Rig, Rows};

/// What a body's pose shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Rest,
    Walk,
    Graze,
    /// VEILHOUND-FINE: moving above the run speed.
    Run,
    /// Asleep (the sim's `Asleep`).
    Asleep,
    /// Still, awake and alert.
    Upright,
    /// VEILHOUND-CLIPS: still and showing aggression ([`States::display`]).
    Display,
    /// VEILHOUND-CLIPS: still and calling its pack ([`States::calling`]).
    Howl,
    /// SKEWGAZE-GLIDE: in the air, not eating, gliding ([`PoseClips::glide`]).
    Glide,
}

/// The acts a state's lead may belong to (the moving ones never have one; rest's is the
/// landing).
const ACTS: usize = 9;

impl Act {
    fn ix(self) -> usize {
        self as usize
    }
}

/// The driver's knobs (`[render.fine]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseLook {
    /// Seconds a change of clip cross-fades over.
    pub fade_s: f64,
    /// Body lengths a second of drawn ground speed above which it walks (it stops below half).
    pub walk_min_bl_s: f64,
    /// Seconds the drawn ground speed is smoothed over.
    pub speed_smooth_s: f64,
}

/// SHREDDER-APP: which of a rig's clips each act plays, and the walk clip's rate (a species'
/// `[render.fine.rigs.<lineage>]` entry).
#[derive(Clone, Debug, PartialEq)]
pub struct PoseClips {
    /// Moving plays this clip (missing from the rig: it rests).
    pub walk: String,
    /// Eating plays this clip (missing: it rests).
    pub eat: String,
    /// At rest it holds this clip's pose at this time (seconds); `None`, or a clip the rig
    /// lacks: the rig's rest pose (every row the identity).
    pub rest: Option<(String, f64)>,
    /// The walk clip's rate is this times the drawn ground speed over the clip's own, held
    /// within `walk_rate_min ..= walk_rate_max` times the clip's own rate while it walks.
    pub walk_rate: f64,
    pub walk_rate_min: f64,
    pub walk_rate_max: f64,
    /// VEILHOUND-FINE: at rest it plays `rest`'s clip looping from its start each bout, in
    /// place of holding it at its time.
    pub rest_plays: bool,
    /// Moving faster than `run_min_bl_s` body lengths a second plays this clip (walking again
    /// below [`RUN_HOLD`] of it), at the walk's rate rule over its own speed. Empty, or a clip
    /// the rig lacks: not used.
    pub run: String,
    pub run_min_bl_s: f64,
    /// Asleep plays this clip (empty or missing: it rests).
    pub asleep: String,
    /// Still, awake and alert plays this clip (empty or missing: it rests).
    pub upright: String,
    /// VEILHOUND-CLIPS: still and showing aggression ([`States::display`]; for the app, standing
    /// at a meeting's display) plays this clip, looping (empty or missing: not used, the body
    /// is upright or rests as before).
    pub display: String,
    /// VEILHOUND-CLIPS: still and calling its pack plays this clip (empty or missing: not
    /// used), `howl_loops` loops of it a call (at least one).
    pub howl: String,
    pub howl_loops: u32,
    /// The caller's signals that read as calling its pack (for the app: the lineage's call
    /// kinds by name, `cubarium_voxel_fauna::calls::kinds_of`); kept for its caller
    /// ([`PoseDriver::howl_when`]). Empty: nothing does.
    pub howl_when: Vec<String>,
    /// VEILHOUND-CLIPS: the one-shot clips into and out of a state's clip ([`LeadClips`]).
    /// Empty: every state is entered and left by the cross-fade alone (the look before).
    pub leads: Vec<LeadClips>,
    /// BELLWING-PERCH: how it comes to rest; `None`: it holds `rest` (the look before). With a
    /// landing, `rest` and `rest_plays` are not used.
    pub perch: Option<PerchClips>,
    /// SKEWGAZE-GLIDE: a body in the air, not eating, plays this clip, looped at its own rate,
    /// while it glides (module note); empty, or a clip the rig lacks: not used (it beats the
    /// whole time, the look before). It glides, by its drawn speeds smoothed:
    /// - sinking at `glide_sink_m_s` or more (metres a second);
    /// - not when climbing at `glide_climb_m_s` or more;
    /// - level (between the two), at a drawn ground speed of `glide_min_bl_s` body lengths a
    ///   second or more, for at most `glide_level_s` seconds from the level glide's start, then
    ///   it beats for `glide_burst_s`, then may glide again (`glide_level_s` 0: never level).
    ///
    /// Each line is left only past [`RUN_HOLD`] of it (a sink or a speed below it, a climb
    /// below it), so a speed at a line does not flicker.
    pub glide: String,
    pub glide_sink_m_s: f64,
    pub glide_climb_m_s: f64,
    pub glide_min_bl_s: f64,
    pub glide_level_s: f64,
    pub glide_burst_s: f64,
}

/// VEILHOUND-CLIPS: **a state's lead-in and lead-out**: `state` names a looping state clip
/// (one of `asleep`, `upright`, `display`, `howl` or `eat`); `into` a one-shot clip from the
/// standing pose to the state clip's first pose, `out` one from that pose back to standing.
/// Each plays over its own length (the rig's frames and rate).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeadClips {
    pub state: String,
    pub into: String,
    pub out: String,
}

/// BELLWING-PERCH: **a landing** in place of the held rest pose.
/// - `land`, a clip from the pose the body flies or walks in (its start) to its landed pose
///   (its end), is played forward over `land_s` seconds when the body comes to rest, and
///   backward over the same time before it walks, flies or eats again.
/// - `idle`, a looped clip whose first frame is `land`'s last, plays once it has landed, one
///   loop every so many seconds (each body from its own phase when first seen landed).
/// - A body hanging under a roof ([`States::hanging`], [`PoseDriver::step_aloft`]'s `hanging`)
///   is lowered or raised as it lands so that the top of its root bone's own voxels meets the
///   roof.
/// - BELLWING-WALL: a body clinging to a wall ([`States::clinging`], a [`Cling`]) is turned as
///   it lands so the landed pose's base (its rig's `y = 0` plane: the bell's lip) lies flat on
///   the wall's face and its up (the bell's crown) points out of the wall, the bell's axis at
///   the middle of the face it clings to, raised (BELLWING-WALL-FIX) so its lowest point never
///   dips below the floor of the face's row: by one fixed lift per landing (the largest reach of
///   its landed frames, the landing clip and the whole idle loop, from the bell's axis in any
///   direction across it), eased in with the turn, so an idle body does not bob.
#[derive(Clone, Debug, PartialEq)]
pub struct PerchClips {
    pub land: String,
    pub land_s: f64,
    pub idle: Option<(String, f64)>,
}

/// A running body walks again below this share of the run speed (so a pace at the line does
/// not flicker between the two).
pub const RUN_HOLD: f64 = 0.8;

impl Default for PoseClips {
    /// FINE-SKIN-APP's: `walk`, `graze`, the rig's rest pose, the feet keeping pace; none of
    /// VEILHOUND-FINE's or VEILHOUND-CLIPS' clips.
    fn default() -> Self {
        PoseClips {
            walk: "walk".into(),
            eat: "graze".into(),
            rest: None,
            walk_rate: 1.0,
            walk_rate_min: 0.0,
            walk_rate_max: f64::INFINITY,
            rest_plays: false,
            run: String::new(),
            run_min_bl_s: f64::INFINITY,
            asleep: String::new(),
            upright: String::new(),
            display: String::new(),
            howl: String::new(),
            howl_loops: 1,
            howl_when: Vec::new(),
            leads: Vec::new(),
            perch: None,
            glide: String::new(),
            glide_sink_m_s: 0.5,
            glide_climb_m_s: 0.5,
            glide_min_bl_s: 4.0,
            glide_level_s: 0.0,
            glide_burst_s: 0.5,
        }
    }
}

/// VEILHOUND-FINE: the states of this frame's bodies beyond moving and eating, by id: in the
/// air (the bellwing's powered flight), asleep, and alert; BELLWING-PERCH's `hanging`: at rest
/// under a roof, with the roof's height above its anchor (metres), see [`PerchClips`];
/// VEILHOUND-CLIPS' `display` (showing aggression, while it lasts) and `calling` (the sim says
/// it calls its pack this frame: a howl begins when a body enters the set).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct States {
    pub flying: std::collections::HashSet<u64>,
    pub asleep: std::collections::HashSet<u64>,
    pub alert: std::collections::HashSet<u64>,
    pub hanging: HashMap<u64, f32>,
    pub display: std::collections::HashSet<u64>,
    pub calling: std::collections::HashSet<u64>,
    /// BELLWING-WALL: at rest on a wall's face, see [`PerchClips`] and [`Cling`].
    pub clinging: HashMap<u64, Cling>,
    /// SKEWGAZE-GLIDE: each body's drawn height (world voxels, as [`Seen::pos`]), from which
    /// its vertical speed is read ([`PoseClips::glide`]). A body missing from it has none.
    pub height: HashMap<u64, f32>,
}

/// BELLWING-WALL: **a body landed on a wall** (the sim's vine-face perch): the face it clings
/// to, as the sim holds it, and the body's own heading and height, so its landed pose can be
/// turned onto the face ([`PerchClips`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cling {
    /// The solid world voxel whose side it clings to.
    pub cell: [u32; 3],
    /// The world `(dx, dz)` from the body into that voxel (one of the four sides): the face
    /// looks the other way.
    pub into: [i8; 2],
    /// The body's heading (radians from +z toward +x: its rig's forward faces it).
    pub heading: f32,
    /// Its anchor's height (metres; the rig's origin is drawn there).
    pub base_m: f32,
}

impl Cling {
    /// `[R | t]` that turns a landed pose `s` of the way (0 none, 1 all) onto the wall from a
    /// body seen at `pos` (world voxels, x and z), on a ring `wrap` (world voxels), in a rig of
    /// `unit_m` metres to the world voxel. Fully turned: the rig's down (`-y`) points into the
    /// wall, its `y = 0` plane lies on the face, its forward-up plane stays upright (the turn is
    /// about the horizontal line along the wall), and its origin is at the height of the face's
    /// middle, or `reach` (world voxels: the landed body's farthest point from its axis) above
    /// the face's floor when that is higher, so no part of it is below its row.
    fn turn(&self, s: f32, pos: [f32; 2], wrap: [Option<f32>; 2], unit_m: f32, reach: f32) -> Rows {
        let [ix, iz] = self.into.map(f32::from);
        // The face's plane along its axis, and the body's way to it (wrapped).
        let (k, sign) = if ix != 0.0 { (0, ix) } else { (1, iz) };
        let cell = [self.cell[0], self.cell[2]][k] as f32;
        let plane = if sign > 0.0 { cell } else { cell + 1.0 };
        let mut d = plane - pos[k];
        if let Some(w) = wrap[k].filter(|w| *w > 0.0) {
            d -= w * (d / w).round();
        }
        let gap = sign * d;
        let rise = self.cell[1] as f32 + reach.max(0.5) - self.base_m / unit_m;
        // Into the wall in the rig's frame: forward (sin h, 0, cos h), side (-cos h, 0, sin h).
        let (sh, ch) = self.heading.sin_cos();
        let (dx, dz) = (ix * sh + iz * ch, -ix * ch + iz * sh);
        // A turn of s quarter turns about the axis (-dz, 0, dx), which takes -y to (dx, 0, dz).
        let (sn, cs) = (s * std::f32::consts::FRAC_PI_2).sin_cos();
        let a = [-dz, 0.0, dx];
        let mut r: Rows = [[0.0; 4]; 3];
        for i in 0..3 {
            for j in 0..3 {
                let eye = if i == j { 1.0 } else { 0.0 };
                // Rodrigues: cos I + sin [a]x + (1 - cos) a a^T.
                let cross = match (i, j) {
                    (0, 1) => -a[2],
                    (0, 2) => a[1],
                    (1, 0) => a[2],
                    (1, 2) => -a[0],
                    (2, 0) => -a[1],
                    (2, 1) => a[0],
                    _ => 0.0,
                };
                r[i][j] = cs * eye + sn * cross + (1.0 - cs) * a[i] * a[j];
            }
        }
        r[0][3] = s * gap * dx;
        r[1][3] = s * rise;
        r[2][3] = s * gap * dz;
        r
    }
}

/// One body this frame: where it is drawn (world voxels, x and z) and whether the sim has it
/// eating.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub id: u64,
    pub pos: [f32; 2],
    pub eating: bool,
}

/// VEILHOUND-CLIPS: what body's pose is drawn from this frame ([`PoseDriver::showing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Showing<'a> {
    pub act: Act,
    /// The clip its pose is sampled from (`None`: the held rest pose), and the time into it
    /// (seconds).
    pub clip: Option<&'a str>,
    pub at_s: f64,
    /// Where it is along its act's lead: 0 standing, 1 in the state's loop; `None`: its act has
    /// no lead.
    pub lead: Option<f64>,
    /// Still cross-fading from an earlier pose.
    pub fading: bool,
}

#[derive(Clone, Debug)]
struct Track {
    act: Act,
    /// The act's clip time (seconds); the walk's phase is kept apart, across bouts.
    t: f64,
    walk_t: f64,
    /// The pose it fades from, and when the fade began (frame clock).
    from: Option<(Vec<Rows>, f64)>,
    last: [f32; 2],
    /// Drawn ground speed, world voxels a second, smoothed.
    speed: f64,
    /// How far along its act's lead it is (0 standing, 1 in the state's loop; BELLWING-PERCH's
    /// landing: 0 not begun, 1 landed), the state loop's clip time once there, and (landing)
    /// how far up its landed pose is moved to hang from a roof (world voxels).
    lead: f64,
    loop_t: f64,
    lift: f32,
    /// BELLWING-WALL: the wall its landed pose is turned onto, as it lands ([`Cling`]).
    cling: Option<Cling>,
    /// VEILHOUND-CLIPS: the lead's pose comes from its lead-out clip (else its lead-in).
    out_clip: bool,
    /// VEILHOUND-CLIPS: in `calling` last frame; a howl is due (a call not yet howled).
    calling: bool,
    howl_due: bool,
    /// The due call has had the body standing (its howl chosen) on some frame: it outlives
    /// its signal (module note, when a call is howled).
    howl_stood: bool,
    /// HOWL-FIRST: the due call came with a display signal (or a display opened before it
    /// stood): it stays due while either signal lasts (module note, a call at a display).
    howl_display: bool,
    /// SKEWGAZE-GLIDE: its drawn height last frame (world voxels; `None`: not given), and its
    /// drawn vertical speed (world voxels a second, up), smoothed.
    height: Option<f32>,
    climb: f64,
    /// SKEWGAZE-GLIDE: past each glide line, held there until below [`RUN_HOLD`] of it
    /// ([`PoseClips::glide`]): sinking, climbing, fast enough to glide level.
    sinking: bool,
    climbing: bool,
    fast: bool,
    /// SKEWGAZE-GLIDE: seconds since its level glide began (gliding while under
    /// `glide_level_s`, then beating its burst); `None`: not level and fast.
    level: Option<f64>,
}

/// A state's lead (a [`LeadClips`] or a [`PerchClips`] landing) found in a rig.
#[derive(Clone, Copy, Debug)]
struct Lead {
    into: usize,
    /// `None`: `into` played backward (a landing).
    out: Option<usize>,
    /// Seconds the lead-in and the lead-out take.
    in_s: f64,
    out_s: f64,
    /// Every other act waits for it to run back (a landing); else moving cuts it short.
    holds: bool,
    /// The state's loop once the lead is done, and its clip seconds a second; `None`: the
    /// lead's end is held.
    looped: Option<(usize, f64)>,
    /// Whether reaching the loop from the lead-in's end, or from the lead-out's start (played
    /// back), needs a fade: the two poses differ.
    join: [bool; 2],
}

/// A [`PerchClips`] found in a rig: its lead, and the top of the root bone's own voxels in the
/// landed pose (world voxels above the origin), and BELLWING-WALL-FIX's reach: the farthest any
/// vertex of the finest mesh lies from the rig's `y` axis over the landing and the idle loop
/// (world voxels), which a body turned onto a wall reaches below its axis at most.
#[derive(Clone, Debug)]
struct Perch {
    lead: Lead,
    top: f32,
    reach: f32,
}

/// SKEWGAZE-GLIDE: a rig's glide clip and its lines ([`PoseClips::glide`]).
#[derive(Clone, Copy, Debug)]
struct Glide {
    clip: usize,
    sink_m_s: f64,
    climb_m_s: f64,
    min_bl_s: f64,
    level_s: f64,
    burst_s: f64,
}

/// Two poses meet when no row entry differs by more than this.
const JOIN_GAP: f32 = 1e-4;

/// The poses of every rigged body, frame to frame.
pub struct PoseDriver {
    bones: usize,
    unit_m: f32,
    walk: Option<usize>,
    graze: Option<usize>,
    /// VEILHOUND-FINE: the run, sleep and upright clips, and the rest clip when it plays.
    run: Option<usize>,
    asleep: Option<usize>,
    upright: Option<usize>,
    rest_clip: Option<usize>,
    /// VEILHOUND-CLIPS: the display and howl clips, a call's howl in seconds, the caller's
    /// call names, and each act's lead.
    display: Option<usize>,
    howl: Option<usize>,
    howl_s: f64,
    howl_when: Vec<String>,
    leads: [Option<Lead>; ACTS],
    /// SKEWGAZE-GLIDE: the glide, when the rig has its clip.
    glide: Option<Glide>,
    /// Body lengths a second above which it runs.
    run_min_bl_s: f64,
    clips: Vec<crate::frig::Clip>,
    /// Body length, world voxels.
    length: f64,
    /// World voxels a second of walk clip carries the body.
    walk_speed: f64,
    /// The same of the run clip.
    run_speed: f64,
    /// The pose held at rest.
    rest: Vec<Rows>,
    perch: Option<Perch>,
    /// The box of the vertices the root bone alone moves (world voxels, rest pose).
    root_box: [[f32; 3]; 2],
    /// The rig's finest mesh (BELLWING-WALL-FIX: a landing's reach is measured on it).
    mesh: Option<crate::frig::Mesh>,
    /// The walk clip's rate: (scale, least, most), see [`PoseClips`].
    walk_rate: (f64, f64, f64),
    /// The ring's width and, when it wraps, depth (world voxels): a step across a seam is short.
    wrap: [Option<f32>; 2],
    tracks: HashMap<u64, Track>,
    now: Option<f64>,
}

fn lerp_rows(a: &[Rows], b: &[Rows], w: f32) -> Vec<Rows> {
    a.iter().zip(b).map(|(x, y)| std::array::from_fn(|r| std::array::from_fn(|c| x[r][c] + (y[r][c] - x[r][c]) * w))).collect()
}

/// The largest difference between two poses' row entries.
fn rows_gap(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

/// A walk phase in [0, 1) from an id (splitmix).
fn smooth(w: f64) -> f64 {
    let w = w.clamp(0.0, 1.0);
    w * w * (3.0 - 2.0 * w)
}

/// A non-looped clip's time at its last frame (seconds).
fn end_s(c: &crate::frig::Clip) -> f64 {
    c.frames.saturating_sub(1) as f64 / f64::from(c.fps.max(1e-6))
}

/// The box of the vertices of `rig`'s finest mesh that its root bone (the first without a
/// parent) alone moves, in model units of `unit_m` metres.
fn root_box(rig: &Rig, unit_m: f32) -> [[f32; 3]; 2] {
    let root = rig.bones.iter().position(|b| b.parent < 0).unwrap_or(0) as u8;
    let mut b = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    if let Some(m) = rig.meshes.first() {
        for (v, p) in m.positions.iter().enumerate() {
            if m.joints[v][0] == root && m.weights[v][0] == 255 {
                for k in 0..3 {
                    b[0][k] = b[0][k].min(p[k] / unit_m);
                    b[1][k] = b[1][k].max(p[k] / unit_m);
                }
            }
        }
    }
    if b[0][0] > b[1][0] { [[0.0; 3]; 2] } else { b }
}

fn phase_of(id: u64) -> f64 {
    let mut z = id.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

impl PoseDriver {
    /// For `rig`'s clips `walk` and `graze` (either may be missing: that act then rests), its
    /// model units `unit_m` metres (the world voxel), on a ring `wrap` = (width, wrapping depth).
    pub fn new(rig: &Rig, unit_m: f32, wrap: [Option<f32>; 2]) -> PoseDriver {
        PoseDriver::with_clips(rig, unit_m, wrap, &PoseClips::default())
    }

    /// SHREDDER-APP: as [`PoseDriver::new`], with the clips and walk rate `clips` names.
    pub fn with_clips(rig: &Rig, unit_m: f32, wrap: [Option<f32>; 2], clips: &PoseClips) -> PoseDriver {
        let find = |name: &str| if name.is_empty() { None } else { rig.clips.iter().position(|c| c.name == name) };
        let walk = rig.clips.iter().position(|c| c.name == clips.walk);
        let run = find(&clips.run);
        let length = f64::from(rig.length_m / unit_m);
        let speed_of = |k: Option<usize>| k.and_then(|k| rig.clips[k].speed_mps).map_or(length, |v| f64::from(v / unit_m));
        let (walk_speed, run_speed) = (speed_of(walk), speed_of(run));
        let bones = rig.bones.len();
        let rest = match &clips.rest {
            Some((name, at)) => rig.clip(name).map(|c| c.rows_at(*at, bones, unit_m)),
            None => None,
        };
        let howl = find(&clips.howl);
        let mut d = PoseDriver {
            bones,
            unit_m,
            walk,
            graze: rig.clips.iter().position(|c| c.name == clips.eat),
            run,
            asleep: find(&clips.asleep),
            upright: find(&clips.upright),
            rest_clip: clips.rest.as_ref().filter(|_| clips.rest_plays).and_then(|(name, _)| find(name)),
            display: find(&clips.display),
            howl,
            howl_s: howl.map_or(0.0, |k| rig.clips[k].seconds() * f64::from(clips.howl_loops.max(1))),
            howl_when: clips.howl_when.clone(),
            leads: [None; ACTS],
            glide: find(&clips.glide).map(|clip| Glide {
                clip,
                sink_m_s: clips.glide_sink_m_s,
                climb_m_s: clips.glide_climb_m_s,
                min_bl_s: clips.glide_min_bl_s,
                level_s: clips.glide_level_s,
                burst_s: clips.glide_burst_s,
            }),
            run_min_bl_s: clips.run_min_bl_s,
            clips: rig.clips.clone(),
            length,
            walk_speed,
            run_speed,
            rest: rest.unwrap_or_else(|| vec![IDENTITY; bones]),
            perch: None,
            root_box: root_box(rig, unit_m),
            mesh: rig.meshes.first().cloned(),
            walk_rate: (clips.walk_rate, clips.walk_rate_min, clips.walk_rate_max),
            wrap,
            tracks: HashMap::new(),
            now: None,
        };
        // VEILHOUND-CLIPS: each state's lead, when the entry names one whose clips the rig
        // has (a name it lacks: no lead, the cross-fade as before).
        for (act, state) in [(Act::Asleep, d.asleep), (Act::Upright, d.upright), (Act::Display, d.display), (Act::Howl, d.howl), (Act::Graze, d.graze)] {
            let Some(k) = state else { continue };
            let Some(l) = clips.leads.iter().find(|l| l.state == d.clips[k].name) else { continue };
            if let (Some(into), Some(out)) = (find(&l.into), find(&l.out)) {
                d.leads[act.ix()] = Some(d.lead_of(into, Some(out), None, false, Some((k, 1.0))));
            }
        }
        // A landing naming a clip the rig lacks is none (`set_perch` says so to who asks).
        let _ = d.set_perch(clips.perch.as_ref());
        d
    }

    /// A lead from `into` (and `out`, else `into` backward) to the loop `looped`, each over
    /// its clip's length or over `secs` when given; `holds`: every other act waits for it.
    fn lead_of(&self, into: usize, out: Option<usize>, secs: Option<f64>, holds: bool, looped: Option<(usize, f64)>) -> Lead {
        let pose = |k: usize, t: f64| self.clips[k].rows_at(t, self.bones, self.unit_m);
        let join = match looped {
            Some((k, _)) => {
                let first = pose(k, 0.0);
                [rows_gap(&pose(into, end_s(&self.clips[into])), &first) > JOIN_GAP, out.is_some_and(|o| rows_gap(&pose(o, 0.0), &first) > JOIN_GAP)]
            }
            None => [false; 2],
        };
        let len = |k: usize| secs.unwrap_or_else(|| end_s(&self.clips[k]));
        Lead { into, out, in_s: len(into), out_s: out.map_or(len(into), len), holds, looped, join }
    }

    /// BELLWING-PERCH: how its bodies come to rest from now on (`None`: the held rest pose).
    /// Every body starts afresh (one seen landed is landed already). `Err`: a clip the rig
    /// lacks or a time that is not positive; the driver then keeps the held rest pose.
    pub fn set_perch(&mut self, perch: Option<&PerchClips>) -> Result<(), String> {
        self.perch = None;
        self.tracks.clear();
        let Some(p) = perch else { return Ok(()) };
        let find = |name: &str| self.clips.iter().position(|c| c.name == name).ok_or_else(|| format!("the rig has no clip {name:?}"));
        let land = find(&p.land)?;
        if !(p.land_s.is_finite() && p.land_s > 0.0) {
            return Err(format!("a landing of {} s", p.land_s));
        }
        let idle = match &p.idle {
            Some((name, period)) => {
                if !(period.is_finite() && *period > 0.0) {
                    return Err(format!("a landed loop of {period} s"));
                }
                let k = find(name)?;
                Some((k, self.clips[k].seconds() / period))
            }
            None => None,
        };
        let root = self.clips[land].rows_at(end_s(&self.clips[land]), self.bones, self.unit_m);
        let top = match root.first() {
            Some(r) => (0..8usize)
                .map(|c| {
                    let q: [f32; 3] = std::array::from_fn(|k| self.root_box[(c >> k) & 1][k]);
                    r[1][0] * q[0] + r[1][1] * q[1] + r[1][2] * q[2] + r[1][3]
                })
                .fold(f32::NEG_INFINITY, f32::max),
            None => 0.0,
        };
        // The landed loop starts on the landing's last frame (its contract): no join fade.
        let lead = Lead { join: [false; 2], ..self.lead_of(land, None, Some(p.land_s), true, idle) };
        // BELLWING-WALL-FIX: every pose the landed body holds (the landing's last frame and
        // each frame of the idle loop), its farthest vertex from the axis. The landing's
        // earlier frames are not counted: they are the flying pose, barely turned, and would
        // lift a folded body half a voxel up its row.
        let mut reach = 0.0f32;
        if let Some(m) = &self.mesh {
            let mut poses = vec![root];
            if let Some((k, _)) = idle {
                let c = &self.clips[k];
                poses.extend((0..c.frames).map(|f| c.rows_at(f as f64 / f64::from(c.fps.max(1e-6)), self.bones, self.unit_m)));
            }
            for rows in &poses {
                for v in crate::fine_live::skin(m, rows, self.unit_m) {
                    reach = reach.max(v[0].hypot(v[2]));
                }
            }
        }
        self.perch = Some(Perch { lead, top, reach });
        Ok(())
    }

    /// The top of the root bone's own voxels in the landed pose (world voxels above the rig's
    /// origin); `None` without a landing.
    pub fn landed_top(&self) -> Option<f32> {
        self.perch.as_ref().map(|p| p.top)
    }

    /// VEILHOUND-CLIPS: the caller's signals that read as calling its pack
    /// ([`PoseClips::howl_when`]).
    pub fn howl_when(&self) -> &[String] {
        &self.howl_when
    }

    /// Forget every body (each starts afresh, at rest).
    pub fn reset(&mut self) {
        self.tracks.clear();
        self.now = None;
    }

    pub fn bones(&self) -> usize {
        self.bones
    }

    fn delta(&self, a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|k| {
            let d = b[k] - a[k];
            match self.wrap[k] {
                Some(w) if w > 0.0 => d - w * (d / w).round(),
                _ => d,
            }
        })
    }

    /// Act `act`'s lead: rest's is the landing; `None`: none.
    fn lead(&self, act: Act) -> Option<&Lead> {
        if act == Act::Rest { self.perch.as_ref().map(|p| &p.lead) } else { self.leads[act.ix()].as_ref() }
    }

    /// Whether `a` and `b` are one posture: the same act, or two with the same two leads.
    fn posture(&self, a: Act, b: Act) -> bool {
        a == b || matches!((self.lead(a), self.lead(b)), (Some(x), Some(y)) if x.into == y.into && x.out == y.out)
    }

    /// The clip `tr`'s act shows and the time into it (`None`: the held rest pose): its lead
    /// when it has one (the lead-in, the lead-out, or the state's loop once there), the
    /// moving clips at the walk's phase, the others at the act's own time.
    fn source(&self, tr: &Track) -> (Option<usize>, f64) {
        if let Some(l) = self.lead(tr.act) {
            return if tr.lead >= 1.0 {
                match l.looped {
                    Some((k, _)) => (Some(k), tr.loop_t),
                    None => (Some(l.into), end_s(&self.clips[l.into])),
                }
            } else {
                match l.out.filter(|_| tr.out_clip) {
                    Some(o) => (Some(o), (1.0 - tr.lead) * end_s(&self.clips[o])),
                    None => (Some(l.into), tr.lead * end_s(&self.clips[l.into])),
                }
            };
        }
        match tr.act {
            Act::Rest => (self.rest_clip, tr.t),
            Act::Walk => (self.walk, tr.walk_t),
            Act::Run => (self.run, tr.walk_t),
            Act::Graze => (self.graze, tr.t),
            Act::Asleep => (self.asleep, tr.t),
            Act::Upright => (self.upright, tr.t),
            Act::Display => (self.display, tr.t),
            Act::Howl => (self.howl, tr.t),
            Act::Glide => (self.glide.map(|g| g.clip), tr.t),
        }
    }

    /// The pose of `tr`'s act, with no fade (a landing's lift added at rest).
    fn clip_rows(&self, tr: &Track) -> Vec<Rows> {
        let mut rows = match self.source(tr) {
            (Some(k), t) => self.clips[k].rows_at(t, self.bones, self.unit_m),
            (None, _) => self.rest.clone(),
        };
        if tr.act == Act::Rest && self.perch.is_some() {
            let lift = tr.lift * smooth(tr.lead) as f32;
            if lift != 0.0 {
                for r in &mut rows {
                    r[1][3] += lift;
                }
            }
            if let Some(c) = &tr.cling {
                let s = smooth(tr.lead) as f32;
                if s > 0.0 {
                    let reach = self.perch.as_ref().map_or(0.0, |p| p.reach);
                    let w = c.turn(s, tr.last, self.wrap, self.unit_m, reach);
                    for r in &mut rows {
                        *r = std::array::from_fn(|i| {
                            let mut row: [f32; 4] = std::array::from_fn(|j| (0..3).map(|k| w[i][k] * r[k][j]).sum());
                            row[3] += w[i][3];
                            row
                        });
                    }
                }
            }
        }
        rows
    }

    fn track_rows(&self, tr: &Track, now: f64, look: &PoseLook) -> Vec<Rows> {
        let to = self.clip_rows(tr);
        match &tr.from {
            Some((from, at)) => {
                let w = ((now - at) / look.fade_s.max(1e-6)).clamp(0.0, 1.0) as f32;
                lerp_rows(from, &to, w)
            }
            None => to,
        }
    }

    /// Seconds a howling body has howled (its clip's own time, or its loop's after a lead).
    fn howled(&self, tr: &Track) -> f64 {
        match self.lead(tr.act) {
            Some(_) if tr.lead < 1.0 => 0.0,
            Some(_) => tr.loop_t,
            None => tr.t,
        }
    }

    /// The bodies `seen` this frame at frame clock `now` (seconds); bodies not seen are
    /// forgotten.
    pub fn step(&mut self, now: f64, seen: &[Seen], look: &PoseLook) {
        self.step_flying(now, seen, &std::collections::HashSet::new(), look);
    }

    /// BELLWING-LOOK: as [`PoseDriver::step`], the bodies in `flying` (in powered flight: the
    /// bellwing's `Fly`) in the air: one plays the walk clip (its wing beat) whether it moves or
    /// holds still, and the eat clip while it eats; never the rest pose.
    pub fn step_flying(&mut self, now: f64, seen: &[Seen], flying: &std::collections::HashSet<u64>, look: &PoseLook) {
        self.step_states(now, seen, &States { flying: flying.clone(), ..States::default() }, look);
    }

    /// BELLWING-PERCH: as [`PoseDriver::step_flying`], the bodies in `hanging` at rest under a
    /// roof, each with the roof's height above its anchor (metres): with a landing
    /// ([`PerchClips`]) its landed pose is moved so the top of its root bone's voxels meets
    /// the roof; without one nothing changes. ([`PoseDriver::step_states`] with
    /// [`States::hanging`].)
    pub fn step_aloft(&mut self, now: f64, seen: &[Seen], flying: &std::collections::HashSet<u64>, hanging: &HashMap<u64, f32>, look: &PoseLook) {
        self.step_states(now, seen, &States { flying: flying.clone(), hanging: hanging.clone(), ..States::default() }, look);
    }

    /// VEILHOUND-FINE: as [`PoseDriver::step_flying`], with each body's sleep and alertness
    /// too ([`States`]). The act, in order: in the air as `step_flying` says; asleep, its sleep
    /// clip; moving, the run above its speed or the walk; eating, the graze; VEILHOUND-CLIPS:
    /// still with a call not yet howled, the howl (HOWL-FIRST: before the display); still and
    /// displaying, the display; alert and still, upright; else rest. An act whose clip the rig lacks (or the entry leaves empty)
    /// falls through. A state with a lead is entered and left through it (module note).
    /// BELLWING-PERCH: with a landing ([`PerchClips`]), at rest the landing runs on and any
    /// other act waits for it to run back (`hanging` as [`PoseDriver::step_aloft`] says).
    /// SKEWGAZE-GLIDE: in the air, not eating, a body that glides by its drawn speeds plays
    /// the glide clip in place of the walk's ([`PoseClips::glide`], [`States::height`]).
    pub fn step_states(&mut self, now: f64, seen: &[Seen], states: &States, look: &PoseLook) {
        let hanging = &states.hanging;
        let dt = self.now.map_or(0.0, |t| (now - t).max(0.0));
        self.now = Some(now);
        let keep: std::collections::HashSet<u64> = seen.iter().map(|s| s.id).collect();
        self.tracks.retain(|id, _| keep.contains(id));
        let smooth = if dt > 0.0 { 1.0 - (-dt / look.speed_smooth_s.max(1e-6)).exp() } else { 0.0 };
        for s in seen {
            let flies = states.flying.contains(&s.id);
            let sleeps = !flies && states.asleep.contains(&s.id);
            let asleep = sleeps && self.asleep.is_some();
            // Asleep it is never upright, with a sleep clip or without; nor does it show or call.
            let alert = !flies && !sleeps && states.alert.contains(&s.id) && self.upright.is_some();
            let display = !flies && !sleeps && states.display.contains(&s.id) && self.display.is_some();
            let calling = !flies && !sleeps && states.calling.contains(&s.id) && self.howl.is_some();
            let Some(mut tr) = self.tracks.remove(&s.id) else {
                let act = if s.eating && (!flies || self.graze.is_some()) && !asleep {
                    Act::Graze
                } else if flies && self.walk.is_some() {
                    Act::Walk
                } else if asleep {
                    Act::Asleep
                } else if display {
                    Act::Display
                } else if calling {
                    Act::Howl
                } else if alert {
                    Act::Upright
                } else {
                    Act::Rest
                };
                // Seen first in a state with a lead, it is in the state already (no lead-in
                // plays for a body coming into view); a landed one in its landed loop from its
                // own phase.
                let lead = if self.lead(act).is_some() { 1.0 } else { 0.0 };
                let (loop_t, lift, cling) = match &self.perch {
                    Some(p) if act == Act::Rest => (
                        p.lead.looped.map_or(0.0, |(k, _)| phase_of(s.id ^ 0x5bd1_e995) * self.clips[k].seconds()),
                        hanging.get(&s.id).map_or(0.0, |h| h / self.unit_m - p.top),
                        states.clinging.get(&s.id).copied(),
                    ),
                    _ => (0.0, 0.0, None),
                };
                let walk_period = self.walk.map_or(1.0, |k| self.clips[k].seconds());
                self.tracks.insert(s.id, Track {
                    act,
                    t: 0.0,
                    walk_t: phase_of(s.id) * walk_period,
                    from: None,
                    last: s.pos,
                    speed: 0.0,
                    lead,
                    loop_t,
                    lift,
                    cling,
                    out_clip: false,
                    calling,
                    howl_due: act == Act::Howl,
                    howl_stood: act == Act::Howl,
                    howl_display: false,
                    height: states.height.get(&s.id).copied(),
                    climb: 0.0,
                    sinking: false,
                    climbing: false,
                    fast: false,
                    level: None,
                });
                continue;
            };
            let d = self.delta(tr.last, s.pos);
            tr.last = s.pos;
            let dist = f64::from(d[0].hypot(d[1]));
            // A jump of more than a body length in one frame is a placement, not a step.
            if dt > 0.0 && dist <= self.length {
                tr.speed += (dist / dt - tr.speed) * smooth;
            }
            // SKEWGAZE-GLIDE: its vertical speed the same way (none without a height).
            match (tr.height, states.height.get(&s.id).copied()) {
                (Some(was), Some(h)) => {
                    let dy = f64::from(h - was);
                    if dt > 0.0 && dy.abs() <= self.length {
                        tr.climb += (dy / dt - tr.climb) * smooth;
                    }
                }
                (_, None) => tr.climb = 0.0,
                (None, Some(_)) => {}
            }
            tr.height = states.height.get(&s.id).copied();
            let glides = match self.glide {
                Some(g) if flies => self.glides(&mut tr, &g, dt),
                _ => {
                    (tr.sinking, tr.climbing, tr.fast, tr.level) = (false, false, false, None);
                    false
                }
            };
            let bl_s = tr.speed / self.length.max(1e-6);
            // A glide is the walk's flight with its wings held out: it lands and stops as a walk.
            let moving = matches!(tr.act, Act::Walk | Act::Run | Act::Glide);
            let walking = if moving { bl_s > 0.5 * look.walk_min_bl_s } else { bl_s > look.walk_min_bl_s };
            let running = self.run.is_some() && if tr.act == Act::Run { bl_s > RUN_HOLD * self.run_min_bl_s } else { bl_s > self.run_min_bl_s };
            // A call (the body entering `calling`) makes a howl due; one howled through is done.
            // HOWL-FIRST: one that comes once the body is reared in its display's loop is
            // dropped (module note, a call at a display).
            if calling && !tr.calling {
                let reared = tr.act == Act::Display && (self.lead(Act::Display).is_none() || tr.lead >= 1.0);
                tr.howl_due = !(display && reared);
                tr.howl_stood = false;
                tr.howl_display = false;
            }
            tr.calling = calling;
            // HOWL-FIRST: a due call not yet stood for is carried by a display signal too.
            if tr.howl_due && !tr.howl_stood && display {
                tr.howl_display = true;
            }
            let held = calling || (tr.howl_display && display);
            // Its signals over before the body stood: the call is dropped, never howled later.
            if !held && !tr.howl_stood {
                tr.howl_due = false;
            }
            // (Its clip time this frame would be the howl's length or more.)
            if tr.act == Act::Howl && self.howled(&tr) + dt >= self.howl_s - 1e-9 {
                tr.howl_due = false;
            }
            let act = if flies && s.eating && self.graze.is_some() {
                Act::Graze
            } else if glides {
                Act::Glide
            } else if flies && self.walk.is_some() {
                Act::Walk
            } else if asleep {
                Act::Asleep
            } else if walking && running {
                Act::Run
            } else if walking && self.walk.is_some() {
                Act::Walk
            } else if s.eating && self.graze.is_some() {
                Act::Graze
            } else if tr.howl_due && !walking && self.howl.is_some() {
                // HOWL-FIRST: a due howl before the display (module note).
                Act::Howl
            } else if display && !walking {
                Act::Display
            } else if alert && !walking {
                // Moving is never upright, with a walk clip or without.
                Act::Upright
            } else {
                Act::Rest
            };
            if act == Act::Howl {
                tr.howl_stood = true;
            }
            // An act above the howl takes the call's place once its signal has ended (module
            // note): a call still held stays due, so a body that called as it stopped howls
            // when its smoothed speed settles. Not yet stood for, a call at a display is held
            // by the display's signal too (a hound that walks up as the meeting opens); once
            // stood for, by its own signal alone.
            let still_held = if tr.howl_stood { calling } else { held };
            if !still_held && matches!(act, Act::Asleep | Act::Walk | Act::Run | Act::Graze | Act::Glide) {
                tr.howl_due = false;
            }
            // Leads (and BELLWING-PERCH's landing, rest's lead): into the act's posture (or on
            // in it) the lead runs on to its loop; out of it, the lead runs back first, unless
            // the body moves and the lead does not hold motion up.
            let was = tr.act;
            let mut act = act;
            let mut left_loop = None;
            let mut entry = None;
            let mut join = None;
            let fresh = !self.posture(was, act);
            if let Some(l) = self.lead(act).copied().filter(|_| tr.lead <= 0.0 || !fresh) {
                if act == Act::Rest {
                    if let Some(p) = &self.perch {
                        tr.lift = hanging.get(&s.id).map_or(0.0, |h| h / self.unit_m - p.top);
                        tr.cling = states.clinging.get(&s.id).copied();
                    }
                }
                let at = if fresh { 0.0 } else { tr.lead };
                if at >= 1.0 {
                    tr.loop_t += dt * l.looped.map_or(0.0, |(_, rate)| rate);
                } else {
                    let back = tr.out_clip && !fresh && l.out.is_some();
                    let p = (at + dt / (if back { l.out_s } else { l.in_s }).max(1e-9)).min(1.0);
                    if p >= 1.0 {
                        // The loop starts from its first frame; where the lead's end is not
                        // that pose, faded from it.
                        tr.loop_t = 0.0;
                        if !fresh && l.join[usize::from(back)] {
                            join = Some(self.track_rows(&tr, now, look));
                        }
                    }
                    if fresh {
                        entry = Some(p);
                    } else {
                        tr.lead = p;
                        if p >= 1.0 {
                            tr.out_clip = false;
                        }
                    }
                }
            } else if let Some(l) = self.lead(was).copied().filter(|_| tr.lead > 0.0) {
                if l.holds || !matches!(act, Act::Walk | Act::Run | Act::Glide) {
                    if tr.lead >= 1.0 {
                        // Out of the state's loop wherever it was: faded to the lead-out's path.
                        if l.looped.is_some() {
                            left_loop = Some(self.track_rows(&tr, now, look));
                        }
                        tr.out_clip = l.out.is_some();
                    }
                    let back = tr.out_clip && l.out.is_some();
                    tr.lead = (tr.lead - dt / (if back { l.out_s } else { l.in_s }).max(1e-9)).max(0.0);
                    if tr.lead > 0.0 {
                        act = was;
                    }
                }
                // Moving: dropped at the change below, faded from the pose it shows.
            }
            tr.t += dt;
            // Out of the landed loop: the fade starts from where the loop was (so a change of
            // act this same frame fades from there too).
            if let Some(from) = left_loop {
                tr.from = Some((from, now));
            }
            // A change fades from the pose the body showed last frame: sampled under the old act
            // before the moving clip's time is rescaled or advanced (sampled after a walk/run
            // rescale, it would be the old clip at a phase the body never showed: a pop).
            let from = (act != was).then(|| self.track_rows(&tr, now, look));
            // The moving clip's time runs at its rate; a change between walk and run keeps its
            // share of the cycle.
            if matches!(act, Act::Walk | Act::Run) && matches!(was, Act::Walk | Act::Run) && act != was {
                tr.walk_t *= self.cycle(act) / self.cycle(was);
            }
            // SKEWGAZE-GLIDE: gliding, the beat's phase runs on at the walk's rate, so beating
            // again does not restart it in step with every other bird.
            tr.walk_t += dt * self.moving_clip_rate(act, tr.speed, matches!(act, Act::Walk | Act::Run | Act::Glide));
            if let Some(from) = from {
                tr.from = Some((from, now));
                tr.act = act;
                tr.t = 0.0;
                if !self.posture(was, act) {
                    // Another posture: its lead from the start (or none), the old one's gone.
                    tr.lead = entry.unwrap_or(0.0);
                    tr.out_clip = false;
                } else if tr.lead >= 1.0 {
                    // The same posture's other state: its loop from its start.
                    tr.loop_t = 0.0;
                }
            } else if let Some(from) = join {
                tr.from = Some((from, now));
            } else if tr.from.as_ref().is_some_and(|(_, at)| now - at >= look.fade_s) {
                tr.from = None;
            }
            self.tracks.insert(s.id, tr);
        }
    }

    /// SKEWGAZE-GLIDE: whether a body in the air glides this frame by its smoothed speeds
    /// (`g`'s lines, [`PoseClips::glide`]), its held lines and its level glide's clock moved on
    /// by `dt`.
    fn glides(&self, tr: &mut Track, g: &Glide, dt: f64) -> bool {
        let up_m_s = tr.climb * f64::from(self.unit_m);
        let bl_s = tr.speed / self.length.max(1e-6);
        let past = |held: bool, v: f64, line: f64| v >= if held { RUN_HOLD * line } else { line };
        tr.sinking = past(tr.sinking, -up_m_s, g.sink_m_s);
        tr.climbing = !tr.sinking && past(tr.climbing, up_m_s, g.climb_m_s);
        tr.fast = past(tr.fast, bl_s, g.min_bl_s);
        if tr.sinking {
            tr.level = None;
            return true;
        }
        if tr.climbing || !tr.fast || !(g.level_s > 0.0) {
            tr.level = None;
            return false;
        }
        // Level and fast: a glide of `level_s` from its start, then a burst of beats, again.
        let period = g.level_s + g.burst_s.max(0.0);
        let at = tr.level.map_or(0.0, |c| (c + dt).rem_euclid(period));
        tr.level = Some(at);
        at < g.level_s
    }

    /// Seconds of the moving clip `act` plays (the walk's, or the run's), 1 when it has none.
    fn cycle(&self, act: Act) -> f64 {
        let k = if act == Act::Run { self.run } else { self.walk };
        k.map_or(1.0, |k| self.clips[k].seconds()).max(1e-6)
    }

    /// The rate of the moving clip `act` plays (the run's at its own speed, else the walk's).
    fn moving_clip_rate(&self, act: Act, speed: f64, walking: bool) -> f64 {
        if act == Act::Run {
            let (scale, least, most) = self.walk_rate;
            let rate = scale * speed / self.run_speed.max(1e-6);
            return if walking { rate.clamp(least, most.max(least)) } else { rate };
        }
        self.walk_clip_rate(speed, walking)
    }

    /// The walk clip's rate (clip seconds a second) at drawn ground speed `speed` (world
    /// voxels a second): the scale times the speed over the clip's own, held within its bounds
    /// while `walking`.
    pub fn walk_clip_rate(&self, speed: f64, walking: bool) -> f64 {
        let (scale, least, most) = self.walk_rate;
        let rate = scale * speed / self.walk_speed.max(1e-6);
        if walking { rate.clamp(least, most.max(least)) } else { rate }
    }

    /// Body `id`'s drawn ground speed, smoothed (world voxels a second; `None`: not seen).
    pub fn speed(&self, id: u64) -> Option<f64> {
        self.tracks.get(&id).map(|t| t.speed)
    }

    /// Body `id`'s skinning rows this frame (`None`: not seen).
    pub fn rows(&self, id: u64, look: &PoseLook) -> Option<Vec<Rows>> {
        let tr = self.tracks.get(&id)?;
        Some(self.track_rows(tr, self.now.unwrap_or(0.0), look))
    }

    /// What body `id` shows, and whether it is still fading into it.
    pub fn act(&self, id: u64) -> Option<(Act, bool)> {
        self.tracks.get(&id).map(|t| (t.act, t.from.is_some()))
    }

    /// VEILHOUND-CLIPS: what body `id`'s pose is drawn from this frame: its act, the clip and
    /// the time into it, where it is along its act's lead, and whether it is still fading.
    pub fn showing(&self, id: u64) -> Option<Showing<'_>> {
        let tr = self.tracks.get(&id)?;
        let (clip, at_s) = self.source(tr);
        Some(Showing {
            act: tr.act,
            clip: clip.map(|k| self.clips[k].name.as_str()),
            at_s,
            lead: self.lead(tr.act).map(|_| tr.lead),
            fading: tr.from.is_some(),
        })
    }

    /// Whether any body's pose changes from frame to frame (walking, grazing, any clip
    /// playing, a rest clip that plays, or fading): a still camera must keep redrawing.
    pub fn animating(&self) -> bool {
        // At rest: landing, or landed in a loop; with no landing, a rest clip that plays.
        let rest_moves = |t: &Track| match &self.perch {
            Some(p) => t.lead < 1.0 || p.lead.looped.is_some(),
            None => self.rest_clip.is_some(),
        };
        self.tracks.values().any(|t| t.act != Act::Rest || t.from.is_some() || rest_moves(t))
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::frig::bending_cylinder;

    /// The synthetic rig: 0.5 m long, its walk clip carrying it 0.5 m a clip second; world
    /// voxels of 0.125 m (a body 4 voxels long).
    fn driver() -> PoseDriver {
        PoseDriver::new(&bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05), 0.125, [None, None])
    }

    const LOOK: PoseLook = PoseLook { fade_s: 0.5, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };
    const FRAME: f64 = 1.0 / 60.0;

    /// `frames` frames of one body moving `v` voxels a second along x, eating or not.
    fn run(d: &mut PoseDriver, frames: usize, v: f32, eating: bool, from: &mut (f64, f32)) {
        for _ in 0..frames {
            from.0 += FRAME;
            from.1 += v * FRAME as f32;
            d.step(from.0, &[Seen { id: 7, pos: [from.1, 3.0], eating }], &LOOK);
        }
    }

    #[test]
    fn a_moving_body_walks_an_eating_one_grazes_and_a_still_one_rests() {
        let mut d = driver();
        let mut at = (0.0, 10.0);
        run(&mut d, 60, 0.0, false, &mut at);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
        // Half a body length a second.
        run(&mut d, 60, 2.0, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk);
        // Moving and eating: it walks.
        run(&mut d, 60, 2.0, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk);
        run(&mut d, 60, 0.0, true, &mut at);
        assert_eq!(d.act(7), Some((Act::Graze, false)));
        run(&mut d, 60, 0.0, false, &mut at);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
    }

    /// BELLWING-LOOK: a body in the air beats (walks) even holding still, and feeds while it
    /// eats; landed, the same body rests.
    #[test]
    fn a_flying_body_plays_its_walk_still_and_its_eat_while_eating() {
        let mut d = driver();
        let flying: std::collections::HashSet<u64> = [7].into();
        let mut now = 0.0;
        let mut step = |d: &mut PoseDriver, frames: usize, eating: bool, air: bool| {
            for _ in 0..frames {
                now += FRAME;
                let none = std::collections::HashSet::new();
                d.step_flying(now, &[Seen { id: 7, pos: [10.0, 3.0], eating }], if air { &flying } else { &none }, &LOOK);
            }
        };
        step(&mut d, 1, false, true);
        assert_eq!(d.act(7).unwrap().0, Act::Walk, "a new flying body beats at once");
        step(&mut d, 60, false, true);
        assert_eq!(d.act(7), Some((Act::Walk, false)));
        step(&mut d, 60, true, true);
        assert_eq!(d.act(7), Some((Act::Graze, false)));
        step(&mut d, 60, false, false);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
    }

    #[test]
    fn the_walk_keeps_pace_with_the_ground_and_a_change_of_clip_never_pops() {
        let mut d = driver();
        let mut at = (0.0, 10.0);
        run(&mut d, 30, 4.0, false, &mut at);
        let t0 = d.tracks[&7].walk_t;
        // At the clip's own speed (0.5 m/s: 4 voxels a second) for 1 s, a clip second passes
        // (the speed already settled: its smoothing is a 20th of that).
        run(&mut d, 60, 4.0, false, &mut at);
        let dt = d.tracks[&7].walk_t - t0;
        assert!((dt - 1.0).abs() < 0.02, "{dt}");
        // Stop: every frame's rows within a small step of the last frame's, through the fade.
        let mut last = d.rows(7, &LOOK).unwrap();
        let mut worst = 0.0f32;
        for _ in 0..60 {
            run(&mut d, 1, 0.0, true, &mut at);
            let rows = d.rows(7, &LOOK).unwrap();
            for (a, b) in last.iter().zip(&rows) {
                for r in 0..3 {
                    for c in 0..4 {
                        worst = worst.max((a[r][c] - b[r][c]).abs());
                    }
                }
            }
            last = rows;
        }
        assert_eq!(d.act(7).unwrap().0, Act::Graze);
        // The bend rotates by up to 1.2 rad; a frame of a 0.5 s fade moves a row entry by at
        // most about 1/30 of the gap between poses, never the whole of it.
        assert!(worst < 0.2, "a row jumped {worst} in one frame");
    }

    #[test]
    fn a_body_not_seen_is_forgotten_and_one_placed_far_does_not_walk() {
        let mut d = driver();
        d.step(0.0, &[Seen { id: 1, pos: [0.0, 0.0], eating: false }], &LOOK);
        d.step(FRAME, &[Seen { id: 1, pos: [40.0, 0.0], eating: false }], &LOOK);
        assert_eq!(d.act(1).unwrap().0, Act::Rest);
        d.step(2.0 * FRAME, &[], &LOOK);
        assert!(d.act(1).is_none() && !d.animating());
    }

    /// SHREDDER-APP: the walk clip's rate is the scale times the speed over the clip's own,
    /// held within its bounds while walking (hand-picked numbers: the synthetic rig's walk
    /// carries it 4 world voxels a clip second); a named rest clip is held at rest.
    #[test]
    fn the_walk_rate_is_scaled_and_bounded_and_rest_holds_its_clip() {
        let rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
        let clips = PoseClips { walk_rate: 0.5, walk_rate_min: 0.75, walk_rate_max: 2.0, rest: Some(("graze".into(), 0.1)), ..PoseClips::default() };
        let d = PoseDriver::with_clips(&rig, 0.125, [None, None], &clips);
        let own = d.walk_speed;
        for (speed, walking, want) in [(own, true, 0.75), (4.0 * own, true, 2.0), (3.0 * own, true, 1.5), (own, false, 0.5), (0.0, false, 0.0)] {
            assert!((d.walk_clip_rate(speed, walking) - want).abs() < 1e-9, "speed {speed} walking {walking}: {}", d.walk_clip_rate(speed, walking));
        }
        let mut d = d;
        d.step(0.0, &[Seen { id: 1, pos: [0.0, 0.0], eating: false }], &LOOK);
        d.step(FRAME, &[Seen { id: 1, pos: [0.0, 0.0], eating: false }], &LOOK);
        assert_eq!(d.act(1).unwrap().0, Act::Rest);
        assert_eq!(d.rows(1, &LOOK).unwrap(), rig.clip("graze").unwrap().rows_at(0.1, rig.bones.len(), 0.125), "rest holds the rest clip's pose");
    }

    /// VEILHOUND-FINE's synthetic rig: the bending cylinder's `walk` (0.5 m a clip second, a
    /// body length: 4 world voxels of 0.125 m) and `graze`, with `run` (the walk bent the other
    /// way, 1.5 m a clip second: 3 body lengths), `nap`, `stand` and `idle` (the walk's frames
    /// re-named, each turned a different amount, so each pose differs).
    fn more_clips() -> crate::frig::Rig {
        let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
        let walk = rig.clip("walk").unwrap().clone();
        let turned = |name: &str, by: f32, speed: Option<f32>| {
            let mut c = walk.clone();
            c.name = name.into();
            c.speed_mps = speed;
            for f in 0..c.frames {
                c.matrices[2 * f + 1] = crate::frig::turn_about_z(by * (1.0 + f as f32 / c.frames as f32), [0.25, 0.06, 0.0]);
            }
            c
        };
        rig.clips.push(turned("run", -0.8, Some(1.5)));
        rig.clips.push(turned("nap", 0.3, None));
        rig.clips.push(turned("stand", 0.6, None));
        rig.clips.push(turned("idle", 0.9, None));
        rig
    }

    fn named() -> PoseClips {
        PoseClips {
            run: "run".into(),
            run_min_bl_s: 2.0,
            asleep: "nap".into(),
            upright: "stand".into(),
            rest: Some(("idle".into(), 0.0)),
            rest_plays: true,
            ..PoseClips::default()
        }
    }

    /// `frames` frames of body 7 moving `v` voxels a second along x, its states as given.
    fn run_states(d: &mut PoseDriver, frames: usize, v: f32, eating: bool, asleep: bool, alert: bool, from: &mut (f64, f32)) {
        let mut st = States::default();
        if asleep {
            st.asleep.insert(7);
        }
        if alert {
            st.alert.insert(7);
        }
        for _ in 0..frames {
            from.0 += FRAME;
            from.1 += v * FRAME as f32;
            d.step_states(from.0, &[Seen { id: 7, pos: [from.1, 3.0], eating }], &st, &LOOK);
        }
    }

    /// Each state plays its named clip: asleep its sleep, fast its run, slow its walk, still
    /// and eating its graze, still and alert upright, still its rest; asleep wins over eating
    /// and alert, moving over eating and alert (speeds in body lengths of 4 voxels a second;
    /// the run from 2, so 12 voxels a second runs and 2 walks).
    #[test]
    fn each_state_plays_its_named_clip_in_the_drivers_order() {
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &named());
        let mut at = (0.0, 10.0);
        let act = |d: &PoseDriver| d.act(7).unwrap().0;
        run_states(&mut d, 60, 0.0, false, false, false, &mut at);
        assert_eq!(act(&d), Act::Rest);
        run_states(&mut d, 60, 0.0, true, true, true, &mut at);
        assert_eq!(act(&d), Act::Asleep, "asleep wins over eating and alert");
        run_states(&mut d, 60, 2.0, true, false, true, &mut at);
        assert_eq!(act(&d), Act::Walk, "half a body length a second walks, eating and alert or not");
        run_states(&mut d, 60, 12.0, false, false, true, &mut at);
        assert_eq!(act(&d), Act::Run, "three body lengths a second runs");
        run_states(&mut d, 60, 0.0, true, false, true, &mut at);
        assert_eq!(act(&d), Act::Graze, "still and eating grazes, alert or not");
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(act(&d), Act::Upright);
        run_states(&mut d, 60, 0.0, false, false, false, &mut at);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
        // Each act's rows are its own clip's: the upright is the `stand` clip's frames.
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        let rig = more_clips();
        assert_eq!(d.rows(7, &LOOK).unwrap(), rig.clip("stand").unwrap().rows_at(d.tracks[&7].t, 2, 0.125));
    }

    /// The run holds down to 0.8 of its speed and walks below; its clip time keeps pace with
    /// the ground at the run clip's own speed (1.5 m/s, 12 voxels a second: a clip second a
    /// second).
    #[test]
    fn the_run_keeps_its_own_pace_and_holds_to_four_fifths_of_its_speed() {
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &named());
        let mut at = (0.0, 10.0);
        run_states(&mut d, 60, 12.0, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Run);
        let t0 = d.tracks[&7].walk_t;
        run_states(&mut d, 60, 12.0, false, false, false, &mut at);
        let dt = d.tracks[&7].walk_t - t0;
        assert!((dt - 1.0).abs() < 0.02, "{dt} run clip seconds in a second at its own pace");
        // 1.7 body lengths a second (6.8 voxels): below the run's 2, above 0.8 of it.
        run_states(&mut d, 60, 6.8, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Run, "it runs on above 0.8 of the run speed");
        // 1.5 (6 voxels): below 1.6.
        run_states(&mut d, 60, 6.0, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk);
        run_states(&mut d, 60, 6.8, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk, "walking, it runs only above the run speed itself");
    }

    /// A clip the entry leaves empty, or names but the rig lacks, is not used: that state
    /// falls through to the next (asleep and alert rest, fast walks).
    #[test]
    fn an_empty_or_missing_clip_falls_through_to_the_next_act() {
        for clips in [PoseClips::default(), PoseClips { run: "gallop".into(), asleep: "doze".into(), upright: "rear".into(), run_min_bl_s: 2.0, ..PoseClips::default() }] {
            let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &clips);
            let mut at = (0.0, 10.0);
            run_states(&mut d, 60, 0.0, false, true, false, &mut at);
            assert_eq!(d.act(7).unwrap().0, Act::Rest, "{clips:?}: asleep");
            run_states(&mut d, 60, 0.0, false, false, true, &mut at);
            assert_eq!(d.act(7).unwrap().0, Act::Rest, "{clips:?}: alert");
            run_states(&mut d, 60, 12.0, false, false, false, &mut at);
            assert_eq!(d.act(7).unwrap().0, Act::Walk, "{clips:?}: fast");
        }
        // An upright clip but no sleep clip: asleep and alert at once rests, never stands.
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &PoseClips { upright: "stand".into(), ..PoseClips::default() });
        let mut at = (0.0, 10.0);
        run_states(&mut d, 60, 0.0, false, true, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Rest, "asleep is never upright");
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Upright);
    }

    /// A rig with an upright clip but no walk clip: an alert body that moves rests, never
    /// stands (moving is never upright); stopped, the same body stands.
    #[test]
    fn a_moving_alert_body_without_a_walk_clip_is_never_upright() {
        let clips = PoseClips { walk: "amble".into(), upright: "stand".into(), ..PoseClips::default() };
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &clips);
        let mut at = (0.0, 10.0);
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Upright);
        run_states(&mut d, 60, 2.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Rest, "moving and alert, with no walk clip");
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Upright);
    }

    /// A rest clip that plays changes the pose at rest frame to frame (and keeps a still camera
    /// redrawing); held (the default), the pose is its frame at `rest_at_s`, still.
    #[test]
    fn a_playing_rest_clip_moves_and_a_held_one_does_not() {
        let rig = more_clips();
        for plays in [true, false] {
            let mut d = PoseDriver::with_clips(&rig, 0.125, [None, None], &PoseClips { rest_plays: plays, ..named() });
            let mut at = (0.0, 10.0);
            run_states(&mut d, 30, 0.0, false, false, false, &mut at);
            let a = d.rows(7, &LOOK).unwrap();
            run_states(&mut d, 20, 0.0, false, false, false, &mut at);
            let b = d.rows(7, &LOOK).unwrap();
            assert_eq!(d.act(7), Some((Act::Rest, false)));
            assert_eq!(a != b, plays, "plays {plays}");
            assert_eq!(d.animating(), plays);
            if !plays {
                assert_eq!(a, rig.clip("idle").unwrap().rows_at(0.0, 2, 0.125));
            }
        }
    }

    /// The species before VEILHOUND-FINE (no run, sleep, upright or playing rest named): the
    /// states change nothing. One scripted run, its bodies asleep and alert throughout or never:
    /// the same act and rows every frame.
    #[test]
    fn without_the_new_clips_the_states_change_nothing() {
        let rig = more_clips();
        for clips in [PoseClips::default(), PoseClips { eat: "graze".into(), rest: Some(("graze".into(), 0.1)), walk_rate: 0.28, walk_rate_min: 0.75, walk_rate_max: 2.0, ..PoseClips::default() }] {
            let mut plain = PoseDriver::with_clips(&rig, 0.125, [None, None], &clips);
            let mut marked = PoseDriver::with_clips(&rig, 0.125, [None, None], &clips);
            let all = States { asleep: [7].into(), alert: [7].into(), ..States::default() };
            let (mut now, mut x) = (0.0, 10.0f32);
            for (frames, v, eating) in [(30, 0.0, false), (40, 2.0, false), (40, 12.0, true), (40, 0.0, true), (40, 0.0, false)] {
                for _ in 0..frames {
                    now += FRAME;
                    x += v * FRAME as f32;
                    let seen = [Seen { id: 7, pos: [x, 3.0], eating }];
                    plain.step(now, &seen, &LOOK);
                    marked.step_states(now, &seen, &all, &LOOK);
                    assert_eq!(plain.act(7), marked.act(7));
                    assert_eq!(plain.rows(7, &LOOK), marked.rows(7, &LOOK));
                }
            }
        }
    }

    // ---- BELLWING-PERCH: landings ---------------------------------------------------------

    const UNIT: f32 = 0.125;
    /// The synthetic landing: the root sinks this far (metres) while the tip turns `TURN`.
    const SINK_M: f32 = 0.05;
    const TURN: f32 = 1.4;
    const DRIFT: f32 = 0.2;
    const LAND_S: f64 = 0.4;

    fn turn_z(angle: f32, pivot: [f32; 3], down: f32) -> [f32; 16] {
        let (s, c) = angle.sin_cos();
        let t = [pivot[0] - (c * pivot[0] - s * pivot[1]), pivot[1] - (s * pivot[0] + c * pivot[1]) - down, 0.0];
        [c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
    }

    /// The synthetic rig (radius 0.06 m, 0.5 m long) with a landing: `land`, 13 frames, not
    /// looped: the root sinks `SINK_M` and the tip turns `TURN` about the joint, both evenly;
    /// `drift`, 60 frames, looped: sunk, the tip at `TURN + DRIFT sin`.
    fn landing_rig() -> Rig {
        let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
        let pivot = [0.25, 0.06, 0.0];
        let land = (0..13).flat_map(|f| {
            let w = f as f32 / 12.0;
            [turn_z(0.0, pivot, SINK_M * w), turn_z(TURN * w, pivot, SINK_M * w)]
        }).collect();
        rig.clips.push(crate::frig::Clip { name: "land".into(), fps: 60.0, frames: 13, looped: false, speed_mps: None, matrices: land });
        let drift = (0..60).flat_map(|f| {
            let a = TURN + DRIFT * (std::f32::consts::TAU * f as f32 / 60.0).sin();
            [turn_z(0.0, pivot, SINK_M), turn_z(a, pivot, SINK_M)]
        }).collect();
        rig.clips.push(crate::frig::Clip { name: "drift".into(), fps: 60.0, frames: 60, looped: true, speed_mps: None, matrices: drift });
        rig
    }

    /// A flyer's clips (its beat at its own rate whether it moves or not), landing by `perch`.
    fn flyer(rig: &Rig, perch: Option<PerchClips>) -> PoseDriver {
        PoseDriver::with_clips(rig, UNIT, [None, None], &PoseClips { walk_rate_min: 1.0, walk_rate_max: 1.0, perch, ..PoseClips::default() })
    }

    fn folded() -> Option<PerchClips> {
        Some(PerchClips { land: "land".into(), land_s: LAND_S, idle: None })
    }

    fn drifting(period: f64) -> Option<PerchClips> {
        Some(PerchClips { land: "land".into(), land_s: LAND_S, idle: Some(("drift".into(), period)) })
    }

    /// `frames` frames of body 7 holding still, flying or landed (hanging under a roof `hang`
    /// metres over its anchor when given); every frame's rows.
    fn hold(d: &mut PoseDriver, now: &mut f64, frames: usize, air: bool, hang: Option<f32>) -> Vec<Vec<Rows>> {
        let flying: std::collections::HashSet<u64> = if air { [7].into() } else { Default::default() };
        let hanging: HashMap<u64, f32> = hang.map(|h| (7, h)).into_iter().collect();
        (0..frames).map(|_| {
            *now += FRAME;
            d.step_aloft(*now, &[Seen { id: 7, pos: [10.0, 3.0], eating: false }], &flying, &hanging, &LOOK);
            d.rows(7, &LOOK).unwrap()
        }).collect()
    }

    fn gap(a: &[Rows], b: &[Rows]) -> f32 {
        a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
    }

    fn land_end(rig: &Rig) -> Vec<Rows> {
        rig.clip("land").unwrap().rows_at(12.0 / 60.0, 2, UNIT)
    }

    /// A flying body is the same whatever the landing: frame for frame its rows are those of a
    /// driver with none. And without a landing a landed body holds the rest pose, still.
    #[test]
    fn a_flying_body_is_unchanged_by_the_landing_and_no_landing_holds_the_rest_pose() {
        let rig = landing_rig();
        let (mut plain, mut fold, mut drift) = (flyer(&rig, None), flyer(&rig, folded()), flyer(&rig, drifting(2.0)));
        let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
        let want = hold(&mut plain, &mut a, 90, true, None);
        assert_eq!(hold(&mut fold, &mut b, 90, true, None), want);
        assert_eq!(hold(&mut drift, &mut c, 90, true, None), want);
        assert!(gap(&want[10], &want[25]) > 0.05, "the beat moves");
        let landed = hold(&mut plain, &mut a, 90, false, None);
        assert!(landed[40..].iter().all(|r| *r == vec![IDENTITY; 2]), "no landing: the rest pose, still");
    }

    /// Landed with no loop, the body ends on the landing clip's last frame and stays there;
    /// with a loop it moves on over the loop's period (half a period on it is elsewhere, a
    /// whole one on it is back) and the driver says it is animating.
    #[test]
    fn a_landed_body_holds_the_landings_end_or_drifts_over_its_period() {
        let rig = landing_rig();
        let end = land_end(&rig);
        let mut d = flyer(&rig, folded());
        let mut now = 0.0;
        hold(&mut d, &mut now, 30, true, None);
        let rows = hold(&mut d, &mut now, 120, false, None);
        assert!(gap(&rows[119], &end) < 1e-5, "it ends on the landing's last frame");
        assert!(gap(&rows[60], &rows[119]) < 1e-6 && !d.animating(), "and holds it");
        assert!(gap(&end, &[IDENTITY; 2]) > 0.3, "which is not the flying pose");
        // The loop: period 2 s (the clip's own second played at half rate).
        let mut d = flyer(&rig, drifting(2.0));
        let mut now = 0.0;
        hold(&mut d, &mut now, 30, true, None);
        let rows = hold(&mut d, &mut now, 60 + 240, false, None);
        // Landed and drifting by frame 60: a whole period (120 frames) on it is back, and over
        // that period the tip swings DRIFT either side of the landing's end (TURN).
        assert!(gap(&rows[60], &rows[180]) < 1e-3, "a period on: {}", gap(&rows[60], &rows[180]));
        let turned: Vec<f32> = rows[60..180].iter().map(|r| r[1][1][0].atan2(r[1][0][0])).collect();
        let (lo, hi) = turned.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &a| (lo.min(a), hi.max(a)));
        assert!((lo - (TURN - DRIFT)).abs() < 0.02 && (hi - (TURN + DRIFT)).abs() < 0.02, "the tip swung {lo} to {hi}");
        assert!(gap(&rows[60], &rows[120]) > 0.05, "half a period on it is elsewhere");
        assert!(d.animating(), "a still camera keeps redrawing a drifting body");
    }

    /// Landing and taking off never jump: no frame moves a row further than the landing clip's
    /// own motion in that frame's share of the landing time, plus the cross-fade's share of
    /// the gap between the poses it fades between, plus the beat's own step. The whole gap
    /// between flying and landed is many times that.
    #[test]
    fn landing_and_take_off_move_by_a_frames_share_and_never_jump() {
        let rig = landing_rig();
        let end = land_end(&rig);
        let (walk, land) = (rig.clip("walk").unwrap(), rig.clip("land").unwrap());
        let frames = |c: &crate::frig::Clip| (0..c.frames).map(|f| c.rows_at(f as f64 / 60.0, 2, UNIT)).collect::<Vec<_>>();
        let (wf, lf) = (frames(walk), frames(land));
        // The landing's own motion over the whole clip, as if at its fastest all the way.
        let land_rate = lf.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max) * 12.0;
        let beat_step = wf.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max);
        // The fades are between a flying pose and the landing's first frames, or (out of the
        // loop) between two landed poses: never further apart than any beat frame is from the
        // flying pose, or two loop frames are.
        let fade_gap = wf.iter().map(|w| gap(w, &lf[0])).fold(0.0, f32::max).max(2.0 * DRIFT);
        let bound = land_rate * (FRAME / LAND_S) as f32 + fade_gap * (FRAME / LOOK.fade_s) as f32 + beat_step;
        let whole = gap(&end, &[IDENTITY; 2]);
        assert!(bound < whole / 4.0, "the bound {bound} is a small part of the gap {whole}");
        for perch in [folded(), drifting(2.0)] {
            let mut d = flyer(&rig, perch.clone());
            let mut now = 0.0;
            let mut rows = hold(&mut d, &mut now, 40, true, None);
            rows.extend(hold(&mut d, &mut now, 97, false, None));
            rows.extend(hold(&mut d, &mut now, 80, true, None));
            // A landing cut short by a take-off, and a take-off cut short by a landing.
            rows.extend(hold(&mut d, &mut now, 9, false, None));
            rows.extend(hold(&mut d, &mut now, 5, true, None));
            rows.extend(hold(&mut d, &mut now, 60, false, None));
            let worst = rows.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max);
            assert!(worst <= bound * 1.05, "{perch:?}: a frame moved {worst}, more than {bound}");
            assert!(gap(&rows[136], &rows[0]) > 0.3 && gap(rows.last().unwrap(), &rows[0]) > 0.3, "it landed");
            // In the air again it beats as a body that never landed does.
            assert_eq!(d.act(7).unwrap().0, Act::Rest);
            let up = hold(&mut d, &mut now, 80, true, None);
            assert_eq!(d.act(7), Some((Act::Walk, false)));
            assert!(wf.iter().any(|w| gap(w, up.last().unwrap()) < 0.05), "back in the beat");
        }
    }

    /// A body first seen landed is landed already (no fold plays as it comes into view). One
    /// hanging under a roof is moved, as it lands, so the top of the root's own voxels meets
    /// the roof: the cylinder's root half is 0.12 m tall, sunk 0.05 m by the landing, so its
    /// top is 0.07 m up (0.56 voxels); a roof 0.03 m up lowers every bone 0.04 m (0.32
    /// voxels), one at 0.10 m raises them 0.03 m. A flying body is not moved.
    #[test]
    fn a_body_seen_landed_is_landed_and_a_hanging_one_meets_its_roof() {
        let rig = landing_rig();
        let end = land_end(&rig);
        let mut d = flyer(&rig, folded());
        assert!((d.landed_top().unwrap() - 0.56).abs() < 1e-4, "{:?}", d.landed_top());
        let mut now = 0.0;
        let first = hold(&mut d, &mut now, 1, false, None);
        assert!(gap(&first[0], &end) < 1e-6);
        for (roof, lift) in [(0.03f32, -0.32f32), (0.10, 0.24)] {
            let mut d = flyer(&rig, folded());
            let mut now = 0.0;
            let air = hold(&mut d, &mut now, 30, true, Some(roof));
            assert!(air.iter().all(|r| r[0] == IDENTITY), "flying: the root where it is");
            let rows = hold(&mut d, &mut now, 90, false, Some(roof));
            let got = rows.last().unwrap();
            for k in 0..2 {
                let mut want = end[k];
                want[1][3] += lift;
                assert!(gap(&got[k..k + 1], &[want]) < 1e-4, "roof {roof}: bone {k} {:?} for {want:?}", got[k]);
            }
        }
    }

    /// A landing that names a clip the rig lacks, or a time that is not positive, is refused
    /// by name and leaves the held rest pose.
    #[test]
    fn a_landing_the_rig_cannot_play_is_refused() {
        let rig = landing_rig();
        let mut d = flyer(&rig, None);
        let err = d.set_perch(Some(&PerchClips { land: "no-such".into(), land_s: 0.4, idle: None })).unwrap_err();
        assert!(err.contains("no-such"), "{err}");
        assert!(d.set_perch(Some(&PerchClips { land: "land".into(), land_s: 0.4, idle: Some(("nor-this".into(), 2.0)) })).unwrap_err().contains("nor-this"));
        assert!(d.set_perch(Some(&PerchClips { land: "land".into(), land_s: 0.0, idle: None })).is_err());
        assert!(d.set_perch(Some(&PerchClips { land: "land".into(), land_s: 0.4, idle: Some(("drift".into(), 0.0)) })).is_err());
        let mut now = 0.0;
        let rows = hold(&mut d, &mut now, 60, false, None);
        assert_eq!(rows[59], vec![IDENTITY; 2]);
        assert!(d.set_perch(folded().as_ref()).is_ok() && d.landed_top().is_some());
    }
}

/// VEILHOUND-FINE-TESTS: the independent pass's tests of the new clips (public interface only).
#[cfg(test)]
#[path = "fine_pose_indep_tests.rs"]
mod indep_tests;

/// VEILHOUND-CLIPS: leads, the display and the howl (public interface only).
#[cfg(test)]
#[path = "fine_pose_lead_tests.rs"]
mod lead_tests;

/// TESTS-CLIPS: the independent pass's tests of the leads, the howl and the shared landing
/// (public interface only).
#[cfg(test)]
#[path = "fine_pose_clips_indep_tests.rs"]
mod clips_indep_tests;

/// SKEWGAZE-GLIDE: the glide in the air (the public interface, with the module's helpers).
#[cfg(test)]
#[path = "fine_pose_glide_tests.rs"]
mod glide_tests;

/// GLIDE-TESTS: SKEWGAZE-GLIDE's glide in the air against its requirement (independent pass).
#[cfg(test)]
#[path = "fine_pose_glide_indep_tests.rs"]
mod glide_indep_tests;
