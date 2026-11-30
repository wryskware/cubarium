//! GPU-WATER-DEFAULT, the independent pass: [`Gpu::open`]'s guard through the real process
//! environment and the real Vulkan loader, never a device.
//!
//! The rule (Wrysk 2026-11-02): no agent's run may open the RTX 5080, which drives Wrysk's
//! screen, so an agent (`CLAUDECODE=1` or any `CODEX_*` variable) that names no card in
//! `CUBARIUM_GPU` (unset or empty) opens nothing, and the refusal comes before any wgpu
//! instance exists.
//!
//! Each case re-runs this binary as a child with a scrubbed environment and the Vulkan loader
//! pointed at no driver and no implicit layer, so even a broken guard can open nothing. The
//! loader's own debug log (`VK_LOADER_DEBUG=all`) shows whether a Vulkan instance was begun:
//! a refused open must leave it silent, and a control case that passes the guard proves the
//! log would have spoken.

use std::process::Command;

use cubarium_water_gpu::Gpu;

const CHILD: &str = "CUBARIUM_WATER_GPU_GUARD_INDEP_CHILD";
const AGENT_REFUSAL: &str = "GUARD-REFUSED an agent's or labd's run";

/// The child: open, and print why it failed.
#[test]
fn guard_indep_child() {
    if std::env::var(CHILD).ok().as_deref() != Some("1") {
        return;
    }
    match Gpu::open(false) {
        Ok(gpu) => println!("GUARD-OPENED {}", gpu.name),
        Err(e) => println!("GUARD-REFUSED {e:#}"),
    }
}

struct Child {
    /// The child's `GUARD-…` line.
    said: String,
    stderr: String,
}

/// Run [`guard_indep_child`] with exactly `vars` over a scrubbed environment (no agent,
/// nextest, Codex or Cubarium variables of the parent's), no Vulkan driver or implicit layer,
/// and the loader's debug log on.
fn child(vars: &[(&str, &str)]) -> Child {
    let exe = std::env::current_exe().expect("this test binary");
    let mut cmd = Command::new(exe);
    // The test's name in the shared binary is its module path below the crate root.
    cmd.args(["guard_indep::guard_indep_child", "--exact", "--nocapture", "--test-threads=1"]);
    for (k, _) in std::env::vars() {
        if k == "CLAUDECODE" || k == "NEXTEST" || k.starts_with("CODEX_") || k.starts_with("CUBARIUM_") || k.starts_with("VK_") {
            cmd.env_remove(k);
        }
    }
    cmd.env("VK_ICD_FILENAMES", "/nonexistent/none.json")
        .env("VK_DRIVER_FILES", "/nonexistent/none.json")
        .env("VK_LOADER_LAYERS_DISABLE", "~all~")
        .env("VK_LOADER_DEBUG", "all")
        .env(CHILD, "1");
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run the child");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "child failed: {stdout}\n{stderr}");
    let at = stdout.find("GUARD-").unwrap_or_else(|| panic!("the child did not run: {stdout}"));
    Child { said: stdout[at..].lines().next().unwrap_or_default().to_owned(), stderr }
}

/// Whether the Vulkan loader logged anything (it does from the moment an instance is begun).
fn loader_spoke(stderr: &str) -> bool {
    stderr.lines().any(|l| l.contains("Vulkan Loader") || l.contains("loader_") || l.contains("LOADER"))
}

/// "Any `CODEX_*` variable" is the variable's presence: Codex may export one with an empty
/// value, and that run is still an agent's.
#[test]
fn an_empty_codex_variable_still_marks_an_agent() {
    let got = child(&[("CODEX_SANDBOX", ""), ("CUBARIUM_WATER_GPU_TESTS", "1")]);
    assert!(got.said.starts_with(AGENT_REFUSAL), "{}", got.said);
}

/// An empty `CUBARIUM_GPU` names no card, through the real environment, for either agent mark.
#[test]
fn an_agent_with_an_empty_card_name_opens_nothing() {
    for agent in [("CLAUDECODE", "1"), ("CODEX_THREAD_ID", "t")] {
        let got = child(&[agent, ("CUBARIUM_GPU", ""), ("CUBARIUM_WATER_GPU_TESTS", "1")]);
        assert!(got.said.starts_with(AGENT_REFUSAL), "{agent:?}: {}", got.said);
    }
}

/// The refusal comes before any wgpu instance: the Vulkan loader is never even begun. The
/// control passes the guard (Wrysk's own opted-in run naming a card) and must reach the
/// loader, which proves the probe can see an instance being made.
#[test]
fn a_refused_open_never_begins_a_vulkan_instance() {
    let control = child(&[("CUBARIUM_WATER_GPU_TESTS", "1"), ("CUBARIUM_GPU", "no-such-card")]);
    assert!(!control.said.starts_with(AGENT_REFUSAL), "the control passed the guard: {}", control.said);
    assert!(loader_spoke(&control.stderr), "the control reached the loader, which logged: {}", control.stderr);

    for (what, vars) in [
        ("agent without a card", &[("CLAUDECODE", "1"), ("CUBARIUM_WATER_GPU_TESTS", "1")][..]),
        ("test not opted in", &[][..]),
        ("kill switch", &[("CUBARIUM_WATER_GPU", "off"), ("CUBARIUM_WATER_GPU_TESTS", "1"), ("CUBARIUM_GPU", "x")][..]),
    ] {
        let got = child(vars);
        assert!(got.said.starts_with("GUARD-REFUSED"), "{what}: {}", got.said);
        assert!(!loader_spoke(&got.stderr), "{what}: the loader was begun before the refusal:\n{}", got.stderr);
    }
}
