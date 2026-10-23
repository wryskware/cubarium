//! **WRAP-APP-2's probe**: does the session's loop answer colony edits on a founded torus?
//! Founds a world from a config (a size and the torus over it), installs it in a session as the
//! app does (feed on, vitals on), then each second times a `colony` query and reports the tick;
//! at `edit_s` lands colonists by the corner column and designates a dig across both seams,
//! timing each reply (`pause=1`: paused from the install on, as the app e2e is when it edits).
//! Headless, stdout only (the session's own slow-stage lines on stderr).
//!
//! ```text
//! cargo run --release -p cubarium-session --example torus_edit_probe -- \
//!     config=config/desktop/terrarium-512.toml [size=128,128,128] seed=7 seconds=30 edit_s=5 [pause=1] [ring=1]
//! ```

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cubarium_session::{Session, SessionOptions, SimParams, WorldSpec, prepare_new};
use serde_json::{Value, json};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let size = arg(&args, "size").map(|s| {
        let v: Vec<u32> = s.split(',').map(|x| x.parse().unwrap()).collect();
        [v[0], v[1], v[2]]
    });
    let seconds: f64 = arg(&args, "seconds").map_or(30.0, |s| s.parse().unwrap());
    let edit_s: f64 = arg(&args, "edit_s").map_or(5.0, |s| s.parse().unwrap());
    let ring = arg(&args, "ring").is_some_and(|v| v == "1");
    let pause = arg(&args, "pause").is_some_and(|v| v == "1");
    let spec = WorldSpec {
        config: arg(&args, "config").map(PathBuf::from),
        size,
        seed: Some(arg(&args, "seed").map_or(7, |s| s.parse().unwrap())),
        topology: Some(if ring { cubarium_voxel::Topology::Ring } else { cubarium_voxel::Topology::Torus }),
        ..WorldSpec::default()
    };
    let params = spec.sim_params()?;
    let at = Instant::now();
    let prepared = prepare_new(&params, &spec)?;
    let c = prepared.world.config().clone();
    println!("founded {}x{}x{} {:?} in {:.1} s", c.width, c.height, c.depth, c.topology, at.elapsed().as_secs_f64());
    let v = c.voxel_m;
    let top = |x: i64, z: u32| prepared.world.view().surface_y(x, z).unwrap_or(1);
    let corner_y = top(0, 0);
    let land_y = top(3, 3);
    let session = Session::new(SessionOptions { exec: SimParams { threads: params.threads.max(4), ..params.clone() }, ..SessionOptions::default() });
    session.install(prepared);
    if pause {
        session.command(cubarium_observatory::Command::Pause);
    }
    let t0 = Instant::now();
    let mut edited = false;
    while t0.elapsed().as_secs_f64() < seconds {
        let q = Instant::now();
        let colony = session.query("colony", &Value::Null);
        let st = session.status();
        println!(
            "t={:5.1}s tick={} running={} paused={} stepped={} step_ms={:.1} feed_ms={:.1} vitals_ms={:.2} colony_query={:.0} ms {}",
            t0.elapsed().as_secs_f64(),
            st.tick,
            st.running,
            st.paused,
            st.stepped,
            st.step_ms,
            st.feed_ms,
            st.vitals_ms,
            q.elapsed().as_secs_f64() * 1e3,
            colony.as_ref().err().map_or("", String::as_str),
        );
        if !edited && t0.elapsed().as_secs_f64() >= edit_s {
            edited = true;
            let spawn = json!({"colony": {"op": "spawn", "at": [3.5 * v, (f64::from(land_y) + 1.0) * v, 3.5 * v], "n": 3}});
            let e = Instant::now();
            println!("spawn -> {:?} in {:.0} ms", session.edit(&spawn, Duration::from_secs(60)), e.elapsed().as_secs_f64() * 1e3);
            let (w, d) = (i64::from(c.width), i64::from(c.depth));
            let dig = json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [w - 2, 4], "y": [corner_y, corner_y], "z": [d - 2, 4]}, "layer": "top", "face": [0, 1, 0], "instant": true}});
            let e = Instant::now();
            println!("dig {dig} -> {:?} in {:.0} ms", session.edit(&dig, Duration::from_secs(60)), e.elapsed().as_secs_f64() * 1e3);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    session.close();
    Ok(())
}
