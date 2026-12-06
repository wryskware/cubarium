//! Required fallback behaviour, using live materials/IDs and named mark pigments as oracles.
//! Only the explicit scheduler is shared with the existing tests; no saved pictures or hashes.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::stand::{Style, carrion_style, litter_style};
use cubarium_gpu::wgpu_backend::render_core::Projection as CameraProjection;
use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};

const SIZE: (u32, u32) = (160, 96);

fn driver(name: &str) -> Option<Driver> {
    let gpu = match crate::sink::gpu::open_device() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("SKIPPED FALLBACK-PERIOD: GPU unavailable: {e:#}");
            return None;
        }
    };
    let info = gpu.adapter.get_info();
    eprintln!(
        "FALLBACK-PERIOD GPU: {} ({:04x}:{:04x})",
        info.name, info.vendor, info.device
    );
    // Any card labd assigns will do (Wrysk, 2026-12-06: jobs never name a card); only the display
    // card needs a lane named, as in the animal-pick fixture.
    if let Some(expected) = selected_lab_gpu() {
        assert_eq!((info.vendor, info.device), expected, "the fixture must run on the selected lab adapter");
    } else {
        assert!(!info.name.contains("5080"), "display GPU requires an explicit lab lane");
    }
    drop(gpu);
    let d = Driver::new(name)?;
    d.host.set_fine_enabled(false);
    d.host.set_free(true);
    Some(d)
}

fn install(d: &mut Driver, live: &Live, fed: bool) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            NO_FEED.with(|c| c.set(false));
        }
    }
    let _reset = Reset;
    NO_FEED.with(|c| c.set(!fed));
    d.install(live);
    assert_eq!(d.hook.fed, fed, "fixture installed the requested mode");
    let guard = d.host.shared.pack_side.lock().unwrap();
    assert!(
        guard.as_ref().unwrap().encoder().is_some(),
        "fallback must retain an encoder"
    );
    drop(guard);
    d.host.with_free(|f| {
        f.rig = Some(FreeRig::new(CoreCamera {
            focus: [16.0, 3.0, 6.0],
            yaw_deg: 0.0,
            pitch_deg: 45.0,
            zoom: 7.0,
            projection: CameraProjection::Orthographic,
            slice: None,
        }));
        f.size = SIZE;
        f.locked = false;
        f.perspective = false;
        f.collide = Collide::Off;
    });
}

fn period(d: &mut Driver, live: &Live, now: f64) {
    d.at(now);
    d.hook.period(
        &live.world,
        &live.flora,
        &live.fauna,
        true,
        Driver::clock(live),
    );
    let packs = d.pack_posted();
    if d.hook.fed {
        assert_eq!(packs, 0, "fed period packs nothing on the pack worker");
    }
}

// Fixed presentation attempts, with a readback barrier once a frame has been submitted.
// No elapsed-time deadline, readiness loop, sleep or wall-clock-derived fixture state.
fn draw(d: &Driver, live: &Live) -> HostedFrame {
    let mut last = None;
    for _ in 0..6 {
        let presented = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| d.frame()));
        assert!(presented.is_ok(), "a period must present without panicking");
        if let Some(frame) = presented.unwrap() {
            last = Some(frame);
        }
        let g = d.host.shared.sink.lock().unwrap();
        let sink = &g.as_ref().unwrap().sink;
        if sink.frames > 0
            && let Some(core) = &sink.core
        {
            core.0.read_surface(&sink.gpu).unwrap();
        }
    }
    let frame = last.expect("six submitted frames must produce a picture");
    // Frame time is the presentation clock; snapshot adoption is checked separately.
    let frame_tick = (d.now * f64::from(cubarium_voxel::TICK_HZ)).floor() as u64;
    assert_eq!(frame.tick, frame_tick, "picture uses the explicit frame clock");
    let g = d.host.shared.sink.lock().unwrap();
    let state = g.as_ref().unwrap();
    assert_eq!(
        frame.generation, state.generation,
        "picture belongs to this install"
    );
    assert_eq!(
        state.sink.staged_tick,
        Some(Driver::clock(live).tick),
        "picture adopted the snapshot posted by this period"
    );
    assert_eq!(frame.rgba.len(), (SIZE.0 * SIZE.1 * 4) as usize);
    frame
}

fn surfaces(d: &Driver) -> Vec<Option<SurfaceHit>> {
    let g = d.host.shared.sink.lock().unwrap();
    let sink = &g.as_ref().unwrap().sink;
    sink.core
        .as_ref()
        .unwrap()
        .0
        .read_surface(&sink.gpu)
        .unwrap()
        .into_iter()
        .map(SurfaceHit::decode)
        .collect()
}

fn terrain_matches(d: &Driver, live: &Live) {
    let g = d.host.shared.sink.lock().unwrap();
    let sink = &g.as_ref().unwrap().sink;
    assert!(sink.feed_world.is_none(), "exercise CPU fallback");
    let c = live.world.config();
    let v = live.world.view();
    let front = &sink.packer.delta.master;
    assert_eq!(front.len(), (c.width * c.height * c.depth) as usize);
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                let at = ((z * c.height + y) * c.width + x) as usize;
                assert_eq!(
                    front[at].0[0] & 3,
                    v.material[c.index(x.into(), y, z)] as u8,
                    "adopted terrain at ({x},{y},{z})"
                );
            }
        }
    }
}

fn deposit(live: &mut Live, x: u32, z: u32, kind: DepositKind) {
    assert!(live.flora.deposit(
        Site { x, y: 2, z },
        Deposit {
            kind,
            organic: 1.0,
            mineral: 0.0,
            energy: 0.0,
        }
    ));
}

fn mark_colour(d: &Driver, cell: [u32; 3], want: Style) {
    let g = d.host.shared.sink.lock().unwrap();
    let sink = &g.as_ref().unwrap().sink;
    let p = sink.renderer.params();
    let i = ((cell[2] * p.height + cell[1]) * p.width + cell[0]) as usize;
    let texel = sink.packer.delta.master[i].0;
    assert_eq!(
        (texel[0] >> 2) & 7,
        cubarium_gpu::voxel::PART_FLOOR_MARK,
        "the mark occupies its own cell"
    );
    let stored = sink.renderer.stored().expect("drawn style table");
    let style = stored.styles[texel[3] as usize];
    for (got, expected) in [
        (style.wood, want.wood),
        (style.crown, want.crown),
        (style.heart, want.heart),
    ] {
        for channel in 0..3 {
            assert!(
                (got[channel] - expected[channel]).abs() < 1e-5,
                "mark at {cell:?} uses its named pigment, not an unrelated slot: {got:?} != {expected:?}"
            );
        }
    }
}

#[test]
fn fallback_period_first_and_later_draw_terrain_and_mark_colours() {
    let Some(mut d) = driver("fallback-period-colours") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    deposit(&mut live, 12, 6, DepositKind::Litter);
    deposit(&mut live, 20, 6, DepositKind::Carrion);
    install(&mut d, &live, false);
    for now in [10.0, 20.0, 30.0] {
        live.world.step();
        period(&mut d, &live, now);
        let frame = draw(&d, &live);
        terrain_matches(&d, &live);
        mark_colour(&d, [12, 3, 6], litter_style());
        mark_colour(&d, [20, 3, 6], carrion_style());
        assert!(
            surfaces(&d)
                .iter()
                .flatten()
                .filter(|s| s.kind == 1)
                .count()
                > 100,
            "the picture must contain visible terrain"
        );
        // A broad content check, not a pixel-identical reference image.
        let distinct: BTreeSet<_> = frame
            .rgba
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        assert!(distinct.len() > 8, "the world is drawn, not a blank frame");
    }
}

fn block(live: &mut Live, material: Material) {
    for z in 4..8 {
        for x in 13..19 {
            for y in 3..7 {
                live.world.apply(Command::SetMaterial { x, y, z, material });
            }
        }
    }
    live.world.step();
}

#[test]
fn fallback_period_terrain_edit_changes_the_drawn_surface() {
    let Some(mut d) = driver("fallback-period-edit") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    install(&mut d, &live, false);
    period(&mut d, &live, 10.0);
    let before = draw(&d, &live);
    for (now, material) in [(20.0, Material::Rock), (30.0, Material::Air)] {
        block(&mut live, material);
        period(&mut d, &live, now);
        let after = draw(&d, &live);
        terrain_matches(&d, &live);
        let raised = surfaces(&d)
            .iter()
            .flatten()
            .filter(|s| {
                s.kind == 1
                    && (13..19).contains(&s.cell[0])
                    && (4..8).contains(&s.cell[2])
                    && s.cell[1] >= 3
            })
            .count();
        if material == Material::Rock {
            assert!(raised > 20, "new rock must be visible above the old floor");
            let changed = before
                .rgba
                .chunks_exact(4)
                .zip(after.rgba.chunks_exact(4))
                .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 8))
                .count();
            assert!(
                changed > 20,
                "terrain edit must change picture pixels beyond 8/255 noise"
            );
        } else {
            assert_eq!(raised, 0, "removing rock must remove its drawn surface");
        }
    }
}

#[test]
fn fallback_period_coalescing_preserves_every_terrain_edit() {
    let Some(mut d) = driver("fallback-period-coalesced") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    install(&mut d, &live, false);
    period(&mut d, &live, 10.0);
    draw(&d, &live);
    let absorbed = d.host.shared.handover.absorbed();
    // Eight separated bricks: cumulative changes exceed the whole-upload threshold.
    // Withhold every frame until all eight periods have been packed and coalesced.
    for (i, (x, z)) in [1, 9, 17, 25]
        .into_iter()
        .flat_map(|x| [1, 9].map(|z| (x, z)))
        .enumerate()
    {
        live.world.apply(Command::SetMaterial {
            x,
            y: 2,
            z,
            material: Material::Rock,
        });
        live.world.step();
        period(&mut d, &live, 20.0 + i as f64);
    }
    assert!(
        d.host.shared.handover.absorbed() >= absorbed + 7,
        "fixture coalesced periods"
    );
    draw(&d, &live);
    terrain_matches(&d, &live);
    assert!(
        surfaces(&d)
            .iter()
            .flatten()
            .any(|s| s.kind == 1 && s.material == Material::Rock as u32 && s.cell[1] == 2),
        "coalesced edits reach the drawn surface"
    );
}

fn click(d: &Driver, pixel: usize) -> FreePick {
    let at = (pixel as u32 % SIZE.0, pixel as u32 / SIZE.0);
    d.host.free_set_pointer(Some(at), 0.0);
    // A pointer-only update can deliver a pick without redrawing the paused picture.
    d.frames(3);
    let pick = d
        .host
        .free_pick()
        .expect("a pointer produces a pick after adoption");
    assert_eq!(pick.at, at);
    pick
}

/// Pixels within `margin` (Chebyshev) of pixel `i` that are all on the picture.
fn around(i: usize, margin: i64) -> Option<Vec<usize>> {
    let (x, y) = ((i % SIZE.0 as usize) as i64, (i / SIZE.0 as usize) as i64);
    let mut out = Vec::new();
    for dy in -margin..=margin {
        for dx in -margin..=margin {
            let (qx, qy) = (x + dx, y + dy);
            if qx < 0 || qy < 0 || qx >= i64::from(SIZE.0) || qy >= i64::from(SIZE.1) {
                return None;
            }
            out.push((qy * i64::from(SIZE.0) + qx) as usize);
        }
    }
    Some(out)
}

/// The byte-exact picks are the four-sample picture's, asked for by name: a full-size surface
/// drawn at pixel centres, the same on every frame, so the silhouette's first pixel in scan
/// order (an edge pixel) is the animal on the frame clicked too. Smooth's picks answer from
/// the render scale's jittered samples, within half a scene sample of the pointer (TAA-UP 5:
/// 0.75 px at 67 %, 1 px at 50 %), and an edge pixel may name the ground on one frame and the
/// body on the next. Its arm: a body pixel and a ground pixel whose neighbours within one
/// pixel name the same animal or cell at four samples name them on every frame of a jitter
/// cycle at 67 % and 50 %.
#[test]
fn fallback_period_picks_name_terrain_and_live_animals() {
    use cubarium_voxel::registry::Antialiasing;
    let Some(mut d) = driver("fallback-period-picks") else {
        return;
    };
    d.host.set_antialiasing(Antialiasing::FourSamples);
    let mut live = Live::new(Topology::Ring);
    assert!(live.fauna.apply(
        &live.world,
        AnimalCommand::IntroduceFounder {
            x: 16,
            z: 6,
            founder: Founder::Browser,
            stores: StartingStores::FULL,
            heading_rad: 0.0,
        }
    ));
    let id = live.fauna.view().animals[0].id;
    install(&mut d, &live, false);
    period(&mut d, &live, 10.0);
    draw(&d, &live);
    let hits = surfaces(&d);
    let ground = hits
        .iter()
        .position(|s| {
            s.as_ref()
                .is_some_and(|s| s.kind == 1 && s.cell[0] < 12 && s.cell[1] == 2)
        })
        .expect("visible soil away from the animal");
    let expected = hits[ground].as_ref().unwrap().cell;
    let pick = click(&d, ground);
    assert_eq!(pick.hit.unwrap().cell, expected);
    assert_eq!(pick.animal, None, "terrain must not pick the nearby animal");
    assert_eq!(pick.stand, None);
    let figures = d
        .host
        .shared
        .sink
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .sink
        .figure_pick();
    let body = hits
        .iter()
        .position(|s| {
            s.as_ref()
                .and_then(SurfaceHit::figure)
                .is_some_and(|i| figures.figures[i].id == id)
        })
        .expect("visible animal silhouette");
    assert_eq!(
        click(&d, body).animal,
        Some(id),
        "visible body names its live animal"
    );

    let names_animal = |i: usize| hits[i].as_ref().and_then(SurfaceHit::figure).is_some_and(|f| figures.figures[f].id == id);
    let inner_body = (0..hits.len())
        .find(|&i| around(i, 1).is_some_and(|n| n.iter().all(|&q| names_animal(q))))
        .expect("fixture: a body pixel whose neighbours show the animal too");
    let inner_ground = (0..hits.len())
        .find(|&i| {
            hits[i].as_ref().is_some_and(|s| s.kind == 1 && s.cell[0] < 12 && s.cell[1] == 2)
                && around(i, 1).is_some_and(|n| n.iter().all(|&q| hits[q].as_ref().map(|s| (s.kind, s.cell)) == hits[i].as_ref().map(|s| (s.kind, s.cell))))
        })
        .expect("fixture: a soil pixel inside its cell's top");
    let ground_cell = hits[inner_ground].as_ref().unwrap().cell;
    for ratio in [1.5f32, 2.0] {
        d.host.set_antialiasing(Antialiasing::Smooth);
        d.host.set_render_ratio(ratio);
        draw(&d, &live);
        let settings = d.host.free_look().unwrap().temporal.expect("Smooth draws through the resolve");
        assert_eq!(settings.render_ratio, ratio);
        for frame in 0..settings.phases() {
            d.host.free_set_pointer(None, 0.0);
            d.frames(1);
            let ground = click(&d, inner_ground);
            assert_eq!(ground.hit.map(|h| h.cell), Some(ground_cell), "ratio {ratio}, frame {frame}: the soil names its cell");
            assert_eq!((ground.animal, ground.stand), (None, None), "ratio {ratio}, frame {frame}: terrain names no animal or stand");
            d.host.free_set_pointer(None, 0.0);
            d.frames(1);
            assert_eq!(click(&d, inner_body).animal, Some(id), "ratio {ratio}, frame {frame}: the body names its live animal");
        }
    }
}

#[test]
fn fallback_period_reinstall_and_feed_switch_replace_the_world() {
    let Some(mut d) = driver("fallback-period-reinstall") else {
        return;
    };
    let mut previous_generation = 0;
    for (i, fed) in [false, false, true, false].into_iter().enumerate() {
        let mut live = Live::new(Topology::Ring);
        let material = if i % 2 == 0 {
            Material::Rock
        } else {
            Material::Air
        };
        block(&mut live, material);
        install(&mut d, &live, fed);
        period(&mut d, &live, 10.0 + i as f64 * 10.0);
        let frame = draw(&d, &live);
        assert!(frame.generation > previous_generation);
        previous_generation = frame.generation;
        if !fed {
            terrain_matches(&d, &live);
        }
        let raised = surfaces(&d)
            .iter()
            .flatten()
            .filter(|s| s.kind == 1 && s.cell[1] >= 3)
            .count();
        assert_eq!(
            raised > 0,
            material == Material::Rock,
            "new install owns the drawn geometry"
        );
        // Leave an old-world packet unadopted for the next install to discard.
        block(&mut live, Material::Soil);
        period(&mut d, &live, 15.0 + i as f64 * 10.0);
    }
}

#[test]
fn fallback_period_fully_fed_install_and_periods_do_no_cpu_pack() {
    let Some(mut d) = driver("fallback-period-fed-counter") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    let before = crate::sink::gpu::voxel::CPU_PACKS.with(|c| c.get());
    install(&mut d, &live, true);
    assert_eq!(
        crate::sink::gpu::voxel::CPU_PACKS.with(|c| c.get()),
        before,
        "fed install packs nothing"
    );
    let scratch = d
        .host
        .shared
        .pack_side
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .master()
        .len();
    let c = live.world.config();
    assert!(
        scratch < (c.width * c.height * c.depth) as usize,
        "fed install keeps only a placeholder, not a CPU world volume"
    );
    for (i, material) in [Material::Rock, Material::Soil].into_iter().enumerate() {
        block(&mut live, material);
        period(&mut d, &live, 10.0 + i as f64 * 10.0);
        draw(&d, &live);
        assert_eq!(
            crate::sink::gpu::voxel::CPU_PACKS.with(|c| c.get()),
            before,
            "fed period/presentation packs nothing"
        );
        let g = d.host.shared.sink.lock().unwrap();
        assert!(g.as_ref().unwrap().sink.feed_world.is_some());
        assert_eq!(
            d.host
                .shared
                .pack_side
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .master()
                .len(),
            scratch,
            "fully fed periods must not expand the CPU placeholder"
        );
    }
}
