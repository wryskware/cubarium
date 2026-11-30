//! GPU-WATER-DEFAULT: [`Gpu::open`] refuses an agent's run that names no card and a test that
//! has not opted in, before it touches a driver. Each case re-runs this binary as a child with
//! its own variables, and with the Vulkan loader pointed at no driver at all, so even a broken
//! guard opens nothing: the child prints why its open failed, and the parent reads which step
//! refused it. No case needs a GPU; every case runs everywhere.

use std::process::Command;

use cubarium_water_gpu::Gpu;

const CHILD: &str = "CUBARIUM_WATER_GPU_GUARD_CHILD";

/// The child: open, and print why it failed.
#[test]
fn guard_child() {
    if std::env::var(CHILD).ok().as_deref() != Some("1") {
        return;
    }
    match Gpu::open(false) {
        Ok(gpu) => println!("GUARD-OPENED {}", gpu.name),
        Err(e) => println!("GUARD-REFUSED {e:#}"),
    }
}

/// Run [`guard_child`] with `vars` over a scrubbed environment: what it printed.
fn child(vars: &[(&str, &str)]) -> String {
    let exe = std::env::current_exe().expect("this test binary");
    let mut cmd = Command::new(exe);
    // The test's name in the shared binary is its module path below the crate root.
    cmd.args(["agent_guard::guard_child", "--exact", "--nocapture", "--test-threads=1"]);
    for (k, _) in std::env::vars() {
        if k == "CLAUDECODE" || k == "NEXTEST" || k.starts_with("CODEX_") || k.starts_with("CUBARIUM_") {
            cmd.env_remove(k);
        }
    }
    // No Vulkan driver: nothing can be opened whatever the guard does.
    cmd.env("VK_ICD_FILENAMES", "/nonexistent/none.json").env("VK_DRIVER_FILES", "/nonexistent/none.json");
    cmd.env(CHILD, "1");
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run the child");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "child failed: {stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    // libtest prints the test's name on the same line, before the child's own output.
    let at = stdout.find("GUARD-").unwrap_or_else(|| panic!("the child did not run: {stdout}"));
    stdout[at..].lines().next().unwrap_or_default().to_owned()
}

#[test]
fn an_agent_without_a_named_card_opens_nothing() {
    for agent in [("CLAUDECODE", "1"), ("CODEX_THREAD_ID", "x")] {
        let got = child(&[agent, ("CUBARIUM_WATER_GPU_TESTS", "1")]);
        assert!(got.starts_with("GUARD-REFUSED an agent's or labd's run"), "{agent:?}: {got}");
    }
}

#[test]
fn an_agent_with_a_named_card_gets_past_the_guard() {
    // Past the guard, the open looks for the named adapter and (no driver) finds none.
    let got = child(&[("CLAUDECODE", "1"), ("CUBARIUM_WATER_GPU_TESTS", "1"), ("CUBARIUM_GPU", "no-such-card")]);
    assert!(got.starts_with("GUARD-REFUSED no Vulkan adapter matches CUBARIUM_GPU=no-such-card"), "{got}");
}

#[test]
fn a_test_that_has_not_opted_in_opens_nothing() {
    let got = child(&[]);
    assert!(got.starts_with("GUARD-REFUSED a test opens no GPU water device"), "{got}");
    let got = child(&[("CUBARIUM_GPU", "no-such-card")]);
    assert!(got.starts_with("GUARD-REFUSED a test opens no GPU water device"), "{got}");
}

#[test]
fn the_kill_switch_opens_nothing_even_with_a_card() {
    let got = child(&[("CUBARIUM_WATER_GPU", "off"), ("CUBARIUM_WATER_GPU_TESTS", "1"), ("CUBARIUM_GPU", "no-such-card")]);
    assert_eq!(got, "GUARD-REFUSED CUBARIUM_WATER_GPU=off");
}
