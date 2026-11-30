//! BUILD-QUICK-TESTS: what a result row's build ID says, asked of the checkout when the
//! build stamped nothing.
//!
//! The contract, from the package brief and `build.rs`: a release build stamps
//! `git rev-parse --short=12 HEAD`, with `-dirty` when tracked files differ from it, or the
//! `CUBARIUM_SEARCH_BUILD` it was built with; a dev or test build stamps nothing and must
//! give the same answer from the checkout **as it is when the process asks**, so a commit
//! after the build shows without a rebuild. Where git cannot answer, `unknown`, never a
//! panic. The expectations here ask git themselves, in the same environment, so the test
//! holds run under `GIT_DIR=/nonexistent` or without git on `PATH` as well.

use cubarium_search::evaluate::BUILD_ID;

fn git(args: &[&str]) -> Option<String> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(env!("CARGO_MANIFEST_DIR"))
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8(o.stdout).expect("utf-8").trim().to_string())
}

#[test]
fn the_build_id_is_the_release_stamp_of_the_checkout_as_it_is_now() {
    let id: &str = &BUILD_ID;
    eprintln!("BUILD_ID {id}");
    let stamped = env!("CUBARIUM_SEARCH_BUILD");
    if !stamped.is_empty() {
        // Built with an override (or in release): the stamp wins over git.
        assert_eq!(id, stamped, "a stamped build reports its stamp");
        return;
    }
    let expected = match git(&["rev-parse", "--short=12", "HEAD"]) {
        None => "unknown".to_string(),
        Some(rev) => {
            let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
            if dirty { format!("{rev}-dirty") } else { rev }
        }
    };
    assert_eq!(id, expected, "the dev build's ID is what a release build of this checkout would stamp");
    // Asked once: a second read in the same process is the same string.
    assert_eq!(&*BUILD_ID, id);
}
