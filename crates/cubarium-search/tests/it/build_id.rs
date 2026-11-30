//! The build ID of a test build: `build.rs` stamps only release builds, so it is the
//! checkout's commit (with `-dirty` when tracked files differ from it), asked of git.

use cubarium_search::evaluate::BUILD_ID;

#[test]
fn an_unstamped_build_names_the_checkouts_commit_and_reads_as_a_string() {
    let id: &str = &BUILD_ID;
    assert_eq!(BUILD_ID.to_string(), id);
    assert_eq!(String::from(BUILD_ID), id);
    assert_eq!(serde_json::to_value(BUILD_ID).unwrap(), serde_json::json!(id));
    assert!(id.to_string() == BUILD_ID);
    if !env!("CUBARIUM_SEARCH_BUILD").is_empty() {
        return; // stamped through CUBARIUM_SEARCH_BUILD
    }
    let head = std::process::Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR"), "rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8(o.stdout).unwrap().trim().to_string());
    let rev = id.strip_suffix("-dirty").unwrap_or(id);
    match head {
        Some(head) => assert!(rev.len() >= 7 && head.starts_with(rev), "{id} is not HEAD {head}"),
        None => assert_eq!(id, "unknown"),
    }
}
