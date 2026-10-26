//! Bounded hosted allocation/capture study. The same file is compiled against the main
//! baseline and the branch; no simulation is stepped and no rendering defaults change.
#![forbid(unsafe_code)]
use super::*;

#[test]
#[ignore = "study: run by name through labd (STRIP-LAZY)"]
fn strip_lazy_capture_study() -> Result<()> {
    let root = PathBuf::from(std::env::var("STRIP_LAZY_ROOT")?);
    let out = PathBuf::from(std::env::var("STRIP_LAZY_OUT")?);
    let kind = std::env::var("STRIP_LAZY_WORLD")?;
    let mode = std::env::var("STRIP_LAZY_VIEW")?;
    let size = (
        std::env::var("STRIP_LAZY_WIDTH")?.parse::<u32>()?,
        std::env::var("STRIP_LAZY_HEIGHT")?.parse::<u32>()?,
    );
    let config = crate::manifest_dir().join("../..").join(format!(
        "config/desktop/terrarium{}.toml",
        if kind == "torus" { "-512" } else { "" }
    ));
    let saved = PathBuf::from(std::env::var("STRIP_LAZY_SAVES")?)
        .join(if kind == "torus" {
            "torus512/save"
        } else {
            "census/base/s1/save"
        });
    let saved = cubarium_voxel_sim::saved::load(&saved, &[]).map_err(anyhow::Error::msg)?;
    assert_eq!(saved.world.config().wrap().wrap_z, kind == "torus");
    eprintln!("loaded {kind} save at minute {}", saved.minute);
    if std::env::var_os("STRIP_LAZY_LOAD_ONLY").is_some() {
        return Ok(());
    }
    std::fs::create_dir_all(&out)?;
    let host = Hosted::new(HostedOptions {
        config,
        root,
        screen: size,
        fps: 60.0,
        highlight_mix: 0.4,
    })?;
    // Compile before staging so both arms begin with the same free-camera pipeline state.
    warm::compile_now(&host.shared.cfg, size)?;
    let ticket = host.shared.warm_progress.begin();
    let (mut sink, proj) = host.shared.open(saved.world.config(), None, ticket)?;
    let deadline = Instant::now() + Duration::from_secs(240);
    while !(sink.stage_world(&saved.world, &saved.flora, &saved.fauna) && !sink.light_pending()) {
        assert!(Instant::now() < deadline, "world never staged");
        sink.wait_sky(Duration::from_millis(20));
    }
    sink.set_clock(saved.world.tick(), 0.0);
    // Not ready for the presenter: the study records the frames under the same sink lock,
    // with an exact camera/clock rather than wall-time camera easing. install owns the real
    // hosted strip readback in the baseline and on rings.
    host.shared.install(sink, proj, false, ticket)?;
    {
        let mut guard = host.shared.sink.lock().unwrap();
        let st = guard.as_mut().unwrap();
        let gpu = st.sink.gpu.clone();
        let report = |name: &str| -> Result<()> {
            let r = gpu
                .memory_report()
                .context("Vulkan allocator report required")?;
            std::fs::write(out.join(format!("{name}-memory.txt")), r.table(usize::MAX))?;
            Ok(())
        };
        report("installed")?;
        if mode == "free" {
            let p = st.sink.params();
            let mut flight = FreeFlight::<()>::default();
            let camera = CoreCamera::framing(
                [p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5],
                30.0,
                35.0,
                free_cam::FOV_Y_DEG,
                160.0,
                size,
            );
            let view = camera.view(size);
            let sub =
                st.sink
                    .free_submit(&mut flight, &view, free_cam::app_look(), size, true, ())?;
            assert!(sub.submitted, "exact requested size must draw, no fallback");
            let mut pixels = Vec::new();
            st.sink.free_poll(&mut flight, true, |(), rows, _, _| {
                rows.copy_into(&mut pixels)
            })?;
            assert_eq!(pixels.len(), (size.0 * size.1 * 4) as usize);
            cubarium_gpu::target::write_png(&out.join("free.png"), size.0, size.1, &pixels)?;
            report("drawn")?;
            // A small binary-state note records whether any fixed view was ever built.
            std::fs::write(
                out.join("raster.txt"),
                format!(
                    "{}x{}\n",
                    st.sink.renderer.raster_texture().width(),
                    st.sink.renderer.raster_texture().height()
                ),
            )?;
            st.sink.free_release(&mut flight)?;
        } else {
            assert_eq!(mode, "strip");
            let raster = st.sink.renderer.raster_size();
            let mut ring = ReadbackRing::new(&gpu, raster, 1)?;
            assert!(ring.submit_source(&gpu, &mut st.sink.renderer, (), 0)?);
            let mut pixels = Vec::new();
            ring.drain_source(&gpu, &mut st.sink.renderer, |_, rgba| {
                pixels.extend_from_slice(rgba)
            })?;
            cubarium_gpu::target::write_png(&out.join("strip.png"), raster.0, raster.1, &pixels)?;
            report("drawn")?;
        }
        assert!(gpu.take_errors().is_empty());
    }
    drop(host);
    warm::quiesce();
    Ok(())
}
