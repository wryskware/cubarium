//! Behaviour checks against live animal IDs and the GPU's visible silhouettes.
//! Reuses only the independently scheduled feed harness, not the fix's tests.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::figure::{FigurePick, PickFigure};
use cubarium_gpu::wgpu_backend::render_core::Projection as CameraProjection;
use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};

const SIZE: (u32, u32) = (160, 96);
const RADIUS: f32 = 5.0;

fn scene(two: bool) -> (Live, Vec<u64>) {
    let mut live = Live::new(Topology::Ring);
    for x in if two { vec![12, 19] } else { vec![16] } {
        assert!(live.fauna.apply(
            &live.world,
            AnimalCommand::IntroduceFounder {
                x,
                z: 6,
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
    }
    let ids = live.fauna.view().animals.iter().map(|a| a.id).collect();
    (live, ids)
}

fn camera() -> CoreCamera {
    CoreCamera {
        focus: [16.0, 4.0, 6.0],
        yaw_deg: 0.0,
        pitch_deg: 35.0,
        zoom: 12.0,
        projection: CameraProjection::Orthographic,
        slice: None,
    }
}

fn setup(name: &str, live: &Live, fed: bool) -> Option<Driver> {
    let mut d = Driver::new(name)?;
    d.host.set_fine_enabled(false);
    d.host.set_free(true);
    NO_FEED.with(|c| c.set(!fed));
    d.install(live);
    NO_FEED.with(|c| c.set(false));
    assert_eq!(d.hook.fed, fed, "fixture must use the requested feed arm");
    {
        let g = d.host.shared.sink.lock().unwrap();
        let sink = &g.as_ref().unwrap().sink;
        let info = sink.gpu.adapter.get_info();
        eprintln!(
            "ANIMAL-PICK independent GPU: {} ({:04x}:{:04x})",
            info.name, info.vendor, info.device
        );
        if let Some(expected) = selected_lab_gpu() {
            assert_eq!((info.vendor, info.device), expected);
        } else {
            assert!(!info.name.contains("5080"), "display GPU requires an explicit lab lane");
        }
    }
    d.host.with_free(|f| {
        f.rig = Some(FreeRig::new(camera()));
        f.size = SIZE;
        f.locked = false;
        f.perspective = false;
        f.collide = Collide::Off;
    });
    // A period refreshes the CPU fallback's pick map as well as the fed path's.
    d.at(10.0);
    d.hook.period(&live.world, &live.flora, &live.fauna, true, Driver::clock(live));
    d.pack_posted();
    d.frames(8);
    Some(d)
}

fn surface(d: &Driver) -> Vec<Option<SurfaceHit>> {
    let g = d.host.shared.sink.lock().unwrap();
    let sink = &g.as_ref().unwrap().sink;
    sink.core
        .as_ref()
        .expect("render core")
        .0
        .read_surface(&sink.gpu)
        .unwrap()
        .into_iter()
        .map(SurfaceHit::decode)
        .collect()
}

fn pixel(i: usize) -> (u32, u32) {
    (i as u32 % SIZE.0, i as u32 / SIZE.0)
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn body_pixels(surface: &[Option<SurfaceHit>], figures: &FigurePick, id: u64) -> Vec<(u32, u32)> {
    surface
        .iter()
        .enumerate()
        .filter_map(|(i, hit)| {
            let index = hit.as_ref()?.figure()?;
            (figures
                .figures
                .get(index)
                .expect("valid GPU figure index")
                .id
                == id)
                .then(|| pixel(i))
        })
        .collect()
}

/// Select by the rendered silhouette alone, never by whether the picker accepts it.
/// A floor pixel 1 or 2 pixels from coverage, outside the anchor's entire reach.
fn floor_beside(d: &Driver, id: u64) -> (u32, u32) {
    let figures = d.host.figure_pick().expect("published figures");
    let surface = surface(d);
    let body = body_pixels(&surface, &figures, id);
    assert!(!body.is_empty(), "fixture: animal {id} has kind-3 coverage");
    let f = figures.figures.iter().find(|f| f.id == id).unwrap();
    let cam = d.host.free_camera().unwrap();
    let anchor = cam
        .view(SIZE)
        .project([f.pos[0], f.pos[1] + 0.5, f.pos[2]], SIZE)
        .unwrap();
    let anchor_reach = RADIUS + 0.5 * SIZE.1 as f32 / cam.picture_height();
    let mut candidates = Vec::new();
    for &(x, y) in &body {
        for (dx, dy) in [
            (-2, 0),
            (-1, 0),
            (1, 0),
            (2, 0),
            (0, -2),
            (0, -1),
            (0, 1),
            (0, 2),
        ] {
            let (qx, qy) = (x as i32 + dx, y as i32 + dy);
            if qx < 0 || qy < 0 || qx >= SIZE.0 as i32 || qy >= SIZE.1 as i32 {
                continue;
            }
            let at = (qx as u32, qy as u32);
            if !surface[(at.1 * SIZE.0 + at.0) as usize]
                .is_some_and(|h| h.kind == 1 && h.cell[1] == 2)
            {
                continue;
            }
            let gap = body
                .iter()
                .map(|&(x, y)| distance((x as f32, y as f32), (at.0 as f32, at.1 as f32)))
                .fold(f32::INFINITY, f32::min);
            let from_anchor = distance(
                (at.0 as f32 + 0.5, at.1 as f32 + 0.5),
                (anchor[0], anchor[1]),
            );
            if (1.0..=2.0).contains(&gap) && from_anchor > anchor_reach + 1.0 {
                candidates.push((from_anchor, at, gap));
            }
        }
    }
    let (from_anchor, at, gap) = candidates
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .expect("fixture: floor 1–2 px off the body beyond anchor reach");
    eprintln!(
        "animal {id}: floor {at:?}, silhouette gap {gap:.1}px, anchor distance {from_anchor:.1}px > reach {anchor_reach:.1}px"
    );
    at
}

fn click(d: &Driver, at: (u32, u32), radius: f32) -> FreePick {
    d.host.free_set_pointer(Some(at), radius);
    // Submit, cross the harness's GPU readback barrier, then deliver the pick.
    d.frames(3);
    let pick = d
        .host
        .free_pick()
        .expect("the submitted pointer produced a pick");
    assert_eq!(pick.at, at, "answer belongs to this pointer");
    pick
}

fn centres(pick: &FigurePick, f: &PickFigure) -> Vec<[f32; 3]> {
    let end = f
        .first
        .checked_add(f.count)
        .expect("cell range does not overflow");
    assert!(f.count > 0, "animal {} must have body cells", f.id);
    let cells = pick
        .voxels
        .get(f.first as usize..end as usize)
        .unwrap_or_else(|| {
            panic!(
                "animal {}: cells {}..{} outside {} voxels",
                f.id,
                f.first,
                end,
                pick.voxels.len()
            )
        });
    cells
        .iter()
        .map(|v| {
            let o = v.offset().map(f32::from);
            [0, 1, 2].map(|axis| {
                f.pos[axis]
                    + o[0] * f.axes[0][axis]
                    + (o[1] + 0.5) * f.axes[1][axis]
                    + o[2] * f.axes[2][axis]
            })
        })
        .collect()
}

#[test]
fn animal_pick_independent_fed_cells_match_visible_bodies() {
    let (live, ids) = scene(true);
    let Some(d) = setup("animal-cells", &live, true) else {
        return;
    };
    let pick = d.host.figure_pick().expect("published pick list");
    assert_eq!(
        pick.figures.iter().map(|f| f.id).collect::<BTreeSet<_>>(),
        ids.iter().copied().collect()
    );
    let surface = surface(&d);
    let cam = d.host.free_camera().unwrap();
    // A projected unit cube fits inside sqrt(3)/2 voxels. Allow one further
    // voxel for pose settling/rig bones, and one pixel for raster rounding.
    let tolerance = (3.0f32.sqrt() / 2.0 + 1.0) * SIZE.1 as f32 / cam.picture_height() + 1.0;
    for f in &pick.figures {
        let points: Vec<_> = centres(&pick, f)
            .into_iter()
            .map(|p| {
                let s = cam.view(SIZE).project(p, SIZE).unwrap();
                (s[0], s[1])
            })
            .collect();
        let body = body_pixels(&surface, &pick, f.id);
        assert!(!body.is_empty(), "each live animal is visibly drawn");
        for &(x, y) in &body {
            assert!(
                points
                    .iter()
                    .any(|&p| distance(p, (x as f32 + 0.5, y as f32 + 0.5)) <= tolerance),
                "drawn pixel ({x},{y}) has no nearby pick cell for {}",
                f.id
            );
        }
        for p in points {
            assert!(
                body.iter()
                    .any(|&(x, y)| distance(p, (x as f32 + 0.5, y as f32 + 0.5)) <= tolerance),
                "pick cell {p:?} lies outside animal {}'s visible body",
                f.id
            );
        }
    }
}

/// The floor pixel is chosen from the four-sample picture's silhouette, asked for by name:
/// a full-size surface drawn at pixel centres. Smooth's surface is the render scale's jittered
/// samples (the resolve's picks answer within half a scene sample of the pointer: TAA-UP 5),
/// whose silhouette lies up to a pixel further out on one frame or another, so a pixel chosen
/// 1–2 px off it can be 3 px off the body. The near miss itself is the same at every
/// sampling: the animal is found by its cells projected with the centred camera. So under
/// Smooth at 67 % and 50 % the same pointer pixel names the same live animal on every frame of
/// a whole jitter cycle.
fn off_body(fed: bool) {
    use cubarium_voxel::registry::Antialiasing;
    let (live, ids) = scene(false);
    let Some(d) = setup(
        if fed {
            "animal-floor-fed"
        } else {
            "animal-floor-packed"
        },
        &live,
        fed,
    ) else {
        return;
    };
    d.host.set_antialiasing(Antialiasing::FourSamples);
    d.frames(8);
    assert!(d.host.free_look().unwrap().temporal.is_none(), "fixture: four samples asked by name");
    let at = floor_beside(&d, ids[0]);
    let answer = click(&d, at, RADIUS);
    assert_eq!(
        answer.hit.unwrap().kind,
        1,
        "floor, not direct figure coverage"
    );
    assert_eq!(
        answer.animal,
        Some(ids[0]),
        "a near miss must name the live animal"
    );
    for ratio in [1.5f32, 2.0] {
        d.host.set_antialiasing(Antialiasing::Smooth);
        d.host.set_render_ratio(ratio);
        d.frames(8);
        let settings = d.host.free_look().unwrap().temporal.expect("Smooth draws through the resolve");
        assert_eq!(settings.render_ratio, ratio);
        for frame in 0..settings.phases() {
            d.host.free_set_pointer(None, RADIUS);
            d.frames(1);
            assert_eq!(
                click(&d, at, RADIUS).animal,
                Some(ids[0]),
                "Smooth at render ratio {ratio}, frame {frame}: the same near miss names the live animal"
            );
        }
    }
}

#[test]
fn animal_pick_independent_fed_floor_beyond_anchor() {
    off_body(true);
}

#[test]
fn animal_pick_independent_packed_floor_beyond_anchor() {
    off_body(false);
}

#[test]
fn animal_pick_independent_nearest_of_two() {
    let (live, ids) = scene(true);
    let Some(d) = setup("animal-nearest", &live, true) else {
        return;
    };
    for &id in &ids {
        let at = floor_beside(&d, id);
        // Both animals lie within this deliberately broad search radius.
        // Query both sides, so taking the first/last list entry cannot pass.
        let pick = d.host.figure_pick().unwrap();
        let cam = d.host.free_camera().unwrap();
        let q = (at.0 as f32 + 0.5, at.1 as f32 + 0.5);
        let distances: Vec<_> = ids
            .iter()
            .map(|&other| {
                let f = pick.figures.iter().find(|f| f.id == other).unwrap();
                centres(&pick, f)
                    .into_iter()
                    .chain([[f.pos[0], f.pos[1] + 0.5, f.pos[2]]])
                    .map(|p| {
                        let s = cam.view(SIZE).project(p, SIZE).unwrap();
                        distance(q, (s[0], s[1]))
                    })
                    .fold(f32::INFINITY, f32::min)
            })
            .collect();
        let own = ids.iter().position(|&a| a == id).unwrap();
        assert!(
            distances[own] + 2.0 < distances[1 - own],
            "unambiguous nearest animal, with 2px margin"
        );
        assert!(
            distances.iter().all(|&d| d < 80.0),
            "both candidates in reach"
        );
        assert_eq!(
            click(&d, at, 80.0).animal,
            Some(id),
            "nearest body wins regardless of list order"
        );
    }
}

#[test]
fn animal_pick_independent_fixed_view_locates_live_animals() {
    let (live, ids) = scene(true);
    let Some(d) = setup("animal-fixed", &live, true) else {
        return;
    };
    let pick = d.host.figure_pick().unwrap();
    for &id in &ids {
        let at = d
            .host
            .animal_at(id)
            .expect("fixed view locates each living animal");
        // The two animals have separate silhouettes. Their reported position
        // must remain near their own world anchor in the baseline projection.
        let f = pick.figures.iter().find(|f| f.id == id).unwrap();
        let projected = cubarium_gpu::figures::project(pick.s, pick.rise, pick.base, f.pos);
        assert!(
            distance(at, (projected[0], projected[1])) < 6.0 * pick.s as f32,
            "fixed locator is within the browser's body extent"
        );
        assert_eq!(
            d.host.pick(at.0.floor() as i32, at.1.floor() as i32, 5.0),
            Some(id)
        );
    }
    assert_eq!(
        d.host.animal_at(u64::MAX),
        None,
        "unknown animal has no location"
    );
}

#[test]
fn animal_pick_independent_kind3_names_its_animal() {
    let (live, ids) = scene(true);
    let Some(d) = setup("animal-kind3", &live, true) else {
        return;
    };
    let surface = surface(&d);
    let figures = d.host.figure_pick().unwrap();
    for id in ids {
        let body = body_pixels(&surface, &figures, id);
        let at = *body
            .get(body.len() / 2)
            .expect("visible kind-3 pixel for each animal");
        let answer = click(&d, at, 0.0);
        assert_eq!(answer.hit.unwrap().kind, 3);
        assert_eq!(
            answer.animal,
            Some(id),
            "covered pixels preserve figure identity"
        );
    }
}

#[test]
fn animal_pick_independent_plant_slots_keep_stand_identity() {
    let mut live = Live::new(Topology::Ring);
    let ids = [
        live.seed(12, 6, Species::Bloomcrown),
        live.seed(19, 6, Species::Bloomcrown),
    ];
    let Some(d) = setup("animal-plant-slots", &live, true) else {
        return;
    };
    let surface = surface(&d);
    for (id, x) in ids.into_iter().zip([12, 19]) {
        // Choose the stand by its planted world column, not the slot-to-ID
        // lookup whose identity this test is meant to check.
        let at = surface
            .iter()
            .enumerate()
            .find_map(|(i, h)| {
                let h = h.as_ref()?;
                (h.plant_slot.is_some() && h.cell[0] == x && h.cell[2] == 6).then(|| pixel(i))
            })
            .expect("each planted column has a visible slot pixel");
        let answer = click(&d, at, 0.0);
        assert!(answer.hit.unwrap().plant_slot.is_some());
        assert_eq!(answer.stand, Some(id));
        assert_eq!(answer.animal, None);
    }
}

