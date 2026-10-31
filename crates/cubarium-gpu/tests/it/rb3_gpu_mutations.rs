//! Each lab-only proof mutates the snapshots source, runs its focused test, and restores it.
//! The nested filters contain only cubarium library tests, never these proof drivers.
#![forbid(unsafe_code)]
fn prove(name: &str) {
    let manifest = cubarium_gpu::manifest_dir();
    let script = manifest.join("tests/it/rb3_mutations.py");
    let status = std::process::Command::new("timeout")
        .args(["270", "python3"])
        .arg(script)
        .arg(name)
        .env("RB3_NESTED_MUTATION", "1")
        .current_dir(manifest.join("../.."))
        .status()
        .expect("mutation proof driver");
    assert!(
        status.success(),
        "mutation {name} survived or its proof did not complete"
    );
}
#[test]
fn rb3_gpu_mutation_early_flip() {
    prove("early-flip");
}
#[test]
fn rb3_gpu_mutation_cpu_copy() {
    prove("cpu-copy");
}
#[test]
fn rb3_gpu_mutation_mesh_before_texels() {
    prove("mesh-before-texels");
}
#[test]
fn rb3_gpu_mutation_paused_redraw() {
    prove("paused-redraw");
}
#[test]
fn rb3_gpu_mutation_whole_wake() {
    prove("whole-wake");
}
#[test]
fn rb3_gpu_mutation_whole_recovery() {
    prove("whole-recovery");
}
#[test]
fn rb3_gpu_mutation_frame_only_pick() {
    prove("frame-only-pick");
}
#[test]
fn rb3_gpu_mutation_pick_world() {
    prove("pick-world");
}

#[test]
fn rb3_gpu_mutation_staged_seam() {
    prove("staged-seam");
}
