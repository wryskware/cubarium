//! REVIEW-RENDER-FIX-TESTS B9: the shader listing guard, tested against its law rather than
//! its rule. The law (package brief B9): no shader module built for a device without ray
//! queries contains ray-query code, and the guard ([`super::unlisted`] over
//! [`super::wgsl_functions`]) reports every function of an included WGSL file whose text no
//! listed source shows, so the 3070 checks never pass a text they did not read.
//!
//! Expectations are hand-worked on small WGSL texts: a function the listed sources do not
//! show (by name or by its ray-query lines) must be reported; nothing here is copied from the
//! guard's output. CPU only: no device.

use super::{unlisted, wgsl_functions};
#[cfg(not(feature = "rtx"))]
use super::{RTX_ONLY, sources};

/// A listed function, five counted lines (the guard counts trimmed lines over two characters).
const LISTED: &str = "fn sunReaches(p: vec3<f32>) -> bool {
    let d = sunDir();
    let t = march(p, d);
    let hit = t < 1e30;
    return !hit;
}
";

fn included(name: &str, text: &str) -> Vec<(String, String)> {
    vec![(name.to_owned(), text.to_owned())]
}

/// **A same-named function whose differing lines are ray-query code is reported**, however
/// few lines differ: the listed text marches, the built one traces, so the 3070 checks would
/// read a module that is not the one built. (The brief's suspicion: the "more than half" rule
/// lets a ray query survive in the under-half remainder.)
#[test]
fn a_ray_query_in_the_under_half_remainder_is_reported() {
    // One line of five replaced by a ray query (4 of 5 lines match: 8 > 5).
    let replaced = LISTED.replace(
        "let t = march(p, d);",
        "rayQueryInitialize(&rq, mrTlas, RayDesc(0u, 0xFFu, 0.0, 1e30, p, d));",
    );
    // Three ray-query lines added to the five listed ones (5 of 8 match: 10 > 8).
    let added = LISTED.replace(
        "    return !hit;",
        "    var rq: ray_query;\n    rayQueryInitialize(&rq, mrTlas, RayDesc(0u, 0xFFu, 0.0, 1e30, p, d));\n    while (rayQueryProceed(&rq)) {}\n    return !hit;",
    );
    for (case, text) in [("one line replaced", &replaced), ("three lines added", &added)] {
        assert!(text.contains("rayQueryInitialize"), "fixture ({case})");
        assert_eq!(unlisted(&included("new.wgsl", text), LISTED), ["new.wgsl: fn sunReaches"], "{case}:\n{text}");
    }
}

/// **An entry point is a definition wherever its attributes sit**: on the line above, on the
/// `fn` line, or split over lines. Each placement defines `fn main`, whose body the listed
/// sources do not show, so each is reported.
#[test]
fn an_entry_point_is_seen_with_its_attributes_anywhere() {
    let listed = "@compute @workgroup_size(64)\nfn main() { let a = 1u; }\n";
    let body = "main(@builtin(global_invocation_id) id: vec3<u32>) {\n    let traced = id.x * 7u;\n}\n";
    let cases = [
        ("above", format!("@compute @workgroup_size(64)\nfn {body}")),
        ("same line", format!("@compute @workgroup_size(64) fn {body}")),
        ("split, fn after an attribute line", format!("@compute\n@workgroup_size(64) fn {body}")),
        ("split, fn on its own line", format!("@compute @workgroup_size(\n    8, 8, 1\n)\nfn {body}")),
        ("split, fn after the closing parenthesis", format!("@compute @workgroup_size(\n    8, 8, 1\n) fn {body}")),
    ];
    let mut wrong = Vec::new();
    for (case, text) in &cases {
        let names: Vec<String> = wgsl_functions(text).into_iter().map(|(n, _)| n).collect();
        let missing = unlisted(&included("new.wgsl", text), listed);
        if names != ["main"] || missing != ["new.wgsl: fn main"] {
            wrong.push(format!("{case}: found {names:?}, reported {missing:?}"));
        }
    }
    assert!(wrong.is_empty(), "entry points the guard does not see:\n{}", wrong.join("\n"));
}

/// **A renamed function is a new function**: the same body under a name no listed source
/// defines is reported (a module built from it is not listed).
#[test]
fn a_renamed_function_is_reported() {
    let renamed = LISTED.replace("fn sunReaches(", "fn sunReachesLit(");
    assert_eq!(unlisted(&included("new.wgsl", &renamed), LISTED), ["new.wgsl: fn sunReachesLit"]);
}

/// **A comment is not a listing**: a listed source that only mentions a function in a comment
/// (a line comment, or a block of commented-out code) does not hold that function.
#[test]
fn a_function_named_only_in_a_listed_comment_is_reported() {
    let fresh = "fn fresh(x: f32) -> f32 {\n    let y = x * 2.0;\n    return y + 1.0;\n}\n";
    let line_comment = "// fn fresh(x: f32) -> f32 {\n//     let y = x * 2.0;\n//     return y + 1.0;\n// }\nfn other() { }\n";
    let block_comment = format!("/*\n{fresh}*/\nfn other() {{ }}\n");
    let mut wrong = Vec::new();
    for (case, listed) in [("line comment", line_comment.to_owned()), ("block comment", block_comment)] {
        let missing = unlisted(&included("new.wgsl", fresh), &listed);
        if missing != ["new.wgsl: fn fresh"] {
            wrong.push(format!("{case}: reported {missing:?}"));
        }
    }
    assert!(wrong.is_empty(), "a commented-out definition held a real one:\n{}", wrong.join("\n"));
}

/// **The whole function is compared**: a closing brace inside a comment does not end it, so
/// a ray query after such a comment is still seen.
#[test]
fn a_brace_in_a_comment_does_not_hide_the_rest_of_the_function() {
    let listed = "fn walk(n: u32) -> u32 {\n    // the loop's } closes the lap\n    let a = n * 3u;\n    return a;\n}\n";
    let built = listed.replace("    return a;", "    rayQueryInitialize(&rq, mrTlas, RayDesc(0u, 0xFFu, 0.0, 1e30, p, d));\n    return a;");
    assert_eq!(unlisted(&included("new.wgsl", &built), listed), ["new.wgsl: fn walk"]);
}

#[cfg(not(feature = "rtx"))]
fn ray_query_code(text: &str) -> Option<&'static str> {
    ["rayQuery", "ray_query", "acceleration_structure", "wgpu_ray_query"].into_iter().find(|t| text.contains(t))
}

/// **The law on the real tree, without `rtx`: no module the app can build holds ray-query
/// code**, and every shader file that holds some is one only the `rtx` feature builds.
#[cfg(not(feature = "rtx"))]
#[test]
fn no_module_built_without_rtx_holds_ray_query_code() {
    let carrying: Vec<String> = sources()
        .into_iter()
        .filter_map(|(name, text)| ray_query_code(&text).map(|t| format!("{name}: {t}")))
        .collect();
    assert!(carrying.is_empty(), "modules built without rtx that hold ray-query code:\n{}", carrying.join("\n"));

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
    let mut seen = 0;
    let mut unmarked = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "wgsl") {
            continue;
        }
        seen += 1;
        let text = std::fs::read_to_string(&path).unwrap();
        let name = format!("shaders/{}", path.file_name().unwrap().to_string_lossy());
        if ray_query_code(&text).is_some() && !RTX_ONLY.contains(&name.as_str()) {
            unmarked.push(name);
        }
    }
    assert!(seen > 10, "fixture: only {seen} shader files under {}", dir.display());
    assert!(unmarked.is_empty(), "shader files with ray-query code not in RTX_ONLY: {unmarked:?}");
}
