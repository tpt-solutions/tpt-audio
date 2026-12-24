//! Keeps the root README's Quickstart in step with the facade's doc example.
//!
//! The facade's doctest proves the example compiles. This test proves the
//! README copy is still the same program, so the two cannot drift apart.

use std::fs;
use std::path::PathBuf;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The first ```` ```rust ```` block after the `## Quickstart` heading, without fences.
fn readme_quickstart(text: &str) -> Option<String> {
    let section = &text[text.find("## Quickstart")?..];
    let open = section.find("```rust")?;
    let body_start = open + section[open..].find('\n')? + 1;
    let body = &section[body_start..];
    let close = body.find("\n```")?;
    Some(body[..close].to_string())
}

/// The first ```` ```no_run ```` block under the "20-second version" heading in
/// `lib.rs`, with the `//!` doc prefix removed.
fn doc_example(text: &str) -> Option<String> {
    let section = &text[text.find("## The 20-second version")?..];
    let mut lines = Vec::new();
    let mut inside = false;
    for line in section.lines() {
        let Some(doc) = line.strip_prefix("//!") else {
            continue;
        };
        let doc = doc.strip_prefix(' ').unwrap_or(doc);
        if !inside {
            inside = doc == "```no_run";
            continue;
        }
        if doc == "```" {
            return Some(lines.join("\n"));
        }
        lines.push(doc.to_string());
    }
    None
}

/// Line-by-line comparison that ignores trailing whitespace and CRLF endings.
fn normalize(code: &str) -> Vec<String> {
    code.lines().map(|l| l.trim_end().to_string()).collect()
}

#[test]
fn facade_doc_example_matches_root_readme_quickstart() {
    let readme_path = crate_dir().join("..").join("README.md");
    let Ok(readme) = fs::read_to_string(&readme_path) else {
        // Published packages do not include the workspace README, so there is
        // nothing to compare against. The check runs in the repository.
        eprintln!("skipped: {} not found", readme_path.display());
        return;
    };
    let quickstart =
        readme_quickstart(&readme).expect("root README needs a ```rust block under ## Quickstart");

    let lib_rs =
        fs::read_to_string(crate_dir().join("src").join("lib.rs")).expect("read src/lib.rs");
    let example = doc_example(&lib_rs)
        .expect("lib.rs needs a ```no_run block under ## The 20-second version");

    assert_eq!(
        normalize(&quickstart),
        normalize(&example),
        "the root README Quickstart and the facade doc example have drifted apart; \
         update one to match the other"
    );
}
