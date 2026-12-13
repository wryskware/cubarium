//! Catch new Cargo auto-discovered integration executables anywhere in the workspace.

#[test]
fn integration_tests_share_one_target() {
    // labd can reuse a binary after its build checkout has gone. Use the running
    // checkout from Cargo, falling back to the build path for standalone runs.
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let root = std::path::PathBuf::from(manifest_dir).join("../..");
    // No separate targets are currently needed. Any future exception needs a reason here.
    let exceptions: &[&str] = &[];
    let mut files = Vec::new();
    for entry in std::fs::read_dir(root.join("crates")).unwrap() {
        let tests = entry.unwrap().path().join("tests");
        if !tests.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(tests).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                let relative = path.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
                if !exceptions.contains(&relative.as_str()) {
                    files.push(relative);
                }
            }
        }
    }
    files.sort();
    assert!(
        files.is_empty(),
        "move integration tests into tests/it/ and declare their modules in main.rs:\n{}",
        files.join("\n")
    );
}
