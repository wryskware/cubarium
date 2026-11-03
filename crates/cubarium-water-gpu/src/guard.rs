//! **Who may open the GPU water's device** (GPU-WATER-DEFAULT, 2026-11-02). The GPU water is
//! the default backend, so every sim would open a GPU; three runs must not:
//!
//! - **Any run with `CUBARIUM_WATER_GPU=off`**, the kill switch (labd sets it on every task off
//!   a GPU lane).
//! - **An agent's run that names no card.** No agent may open the RTX 5080, which drives
//!   Wrysk's screen, and an unnamed adapter is whatever the driver calls high-performance. Like
//!   the window guard (`crates/cubarium/src/sink/hidden.rs`), an agent is `CLAUDECODE=1` (which
//!   labd also sets on every task) or any `CODEX_*` variable; `CUBARIUM_GPU=<card>` lets it
//!   through (labd's GPU lanes set it to the lane's card).
//! - **A test that has not opted in** with `CUBARIUM_WATER_GPU_TESTS=1`: a test binary (cargo's
//!   `deps/` directory, or `NEXTEST` set) that builds a default world steps its water on the
//!   CPU, whatever the host has.
//!
//! Each refusal is an error from [`crate::Gpu::open`] before any wgpu instance exists, so the
//! sim's backend says it once and steps the water on the CPU.

/// Why this process may not open the GPU water's device, or `None` when it may.
pub fn refusal() -> Option<String> {
    let vars: Vec<(String, String)> = std::env::vars().collect();
    refusal_in(vars.iter().map(|(k, v)| (k.as_str(), v.as_str())), test_binary())
}

/// Whether this process is a cargo test binary: cargo builds them into `target/<profile>/deps/`,
/// where `cargo run`'s binaries and examples never run from.
fn test_binary() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().and_then(|dir| dir.file_name()).map(|name| name == "deps"))
        .unwrap_or(false)
}

/// [`refusal`] over explicit variables and test-binary-ness.
pub fn refusal_in<'a>(vars: impl Iterator<Item = (&'a str, &'a str)> + Clone, test_binary: bool) -> Option<String> {
    let get = |name: &str| vars.clone().find(|(k, _)| *k == name).map(|(_, v)| v);
    if get("CUBARIUM_WATER_GPU") == Some("off") {
        return Some("CUBARIUM_WATER_GPU=off".into());
    }
    let test = test_binary || get("NEXTEST").is_some();
    if test && get("CUBARIUM_WATER_GPU_TESTS") != Some("1") {
        return Some("a test opens no GPU water device unless CUBARIUM_WATER_GPU_TESTS=1".into());
    }
    let agent = get("CLAUDECODE") == Some("1") || vars.clone().any(|(k, _)| k.starts_with("CODEX_"));
    if agent && get("CUBARIUM_GPU").is_none_or(str::is_empty) {
        return Some(
            "an agent's or labd's run opens no GPU water device unless CUBARIUM_GPU names the card \
             (never the 5080 that drives Wrysk's screen; labd's GPU lanes set it)"
                .into(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{refusal_in, test_binary};

    fn refused(vars: &[(&str, &str)], test: bool) -> bool {
        refusal_in(vars.iter().copied(), test).is_some()
    }

    #[test]
    fn an_agent_opens_a_device_only_on_a_named_card() {
        assert!(!refused(&[("HOME", "/home/wrysk")], false), "Wrysk's own launch opens the GPU water");
        assert!(refused(&[("CLAUDECODE", "1")], false));
        assert!(refused(&[("CODEX_THREAD_ID", "x")], false));
        assert!(refused(&[("CLAUDECODE", "1"), ("CUBARIUM_GPU", "")], false), "an empty name names no card");
        assert!(!refused(&[("CLAUDECODE", "1"), ("CUBARIUM_GPU", "5090")], false));
        assert!(!refused(&[("CODEX_X", "1"), ("CUBARIUM_GPU", "5090")], false));
        assert!(!refused(&[("CLAUDECODE", "0")], false), "only CLAUDECODE=1 is an agent");
    }

    #[test]
    fn the_kill_switch_wins_over_a_named_card() {
        assert!(refused(&[("CUBARIUM_WATER_GPU", "off")], false));
        assert!(refused(&[("CUBARIUM_WATER_GPU", "off"), ("CUBARIUM_GPU", "5090")], false));
        assert!(refused(&[("CUBARIUM_WATER_GPU", "off"), ("CUBARIUM_GPU", "5090"), ("CUBARIUM_WATER_GPU_TESTS", "1")], true));
        assert!(!refused(&[("CUBARIUM_WATER_GPU", "on")], false));
    }

    #[test]
    fn a_test_opens_a_device_only_when_it_opts_in() {
        assert!(refused(&[], true));
        assert!(refused(&[("NEXTEST", "1")], false), "nextest's processes are tests too");
        assert!(refused(&[("CUBARIUM_GPU", "5090")], true), "a named card is not an opt-in");
        assert!(!refused(&[("CUBARIUM_WATER_GPU_TESTS", "1")], true));
        // An opted-in test under an agent still needs a named card.
        assert!(refused(&[("CUBARIUM_WATER_GPU_TESTS", "1"), ("CLAUDECODE", "1")], true));
        assert!(!refused(&[("CUBARIUM_WATER_GPU_TESTS", "1"), ("CLAUDECODE", "1"), ("CUBARIUM_GPU", "5090")], true));
    }

    #[test]
    fn this_test_binary_knows_it_is_one() {
        assert!(test_binary(), "{:?}", std::env::current_exe());
    }
}
