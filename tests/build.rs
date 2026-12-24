//! Builds the fixtures and looks at the files.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn animotion(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_animotion")).args(args).output().unwrap()
}

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(path)
}

/// Builds one deck, and gives the text of `<name>.js` and `<name>.html`.
fn build(deck: &Path, flags: &[&str]) -> (String, String) {
    let out = tempfile::tempdir().unwrap();
    let mut args = vec!["build", deck.to_str().unwrap(), "-o", out.path().to_str().unwrap()];
    args.extend(flags);
    let output = animotion(&args);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let read = |extension| {
        let name = deck.with_extension(extension);
        std::fs::read_to_string(out.path().join(name.file_name().unwrap())).unwrap()
    };
    (read("js"), read("html"))
}

/// Builds a deck with this source, and gives what it prints when it fails.
fn failure(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let deck = dir.path().join("deck.svelte");
    std::fs::write(&deck, source).unwrap();
    let out = dir.path().join("out");
    let output = animotion(&["build", deck.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(!output.status.success());
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn output_is_self_contained() {
    let (js, html) = build(&fixture("upstream/demo.svelte"), &["--no-minify"]);
    for line in js.lines() {
        assert!(!line.starts_with("import ") && !line.starts_with("export * from"), "{line}");
    }
    assert!(js.contains("animotion-demo"));
    assert!(!js.contains("__ANIMOTION_"), "a token is left");
    assert_eq!(html.matches("</script").count(), 1);
    assert!(
        !html.contains(" src=\"") || !html.split("<script").next().unwrap().contains(" src=\"")
    );
}

#[test]
fn builds_are_reproducible() {
    let deck = fixture("features/widget.svelte");
    assert_eq!(build(&deck, &[]), build(&deck, &[]));
}

#[test]
fn a_widget_does_not_pay_for_slides() {
    let (js, _) = build(&fixture("features/widget.svelte"), &[]);
    assert!(js.len() < 80_000, "{} bytes", js.len());
    assert!(!js.contains("font-face"));
}

#[test]
fn errors_name_the_place() {
    let error = failure("<p>fine</p>\n{#each}\n");
    assert!(error.contains("deck.svelte:2:"), "{error}");
}

#[test]
fn a_missing_package_gets_advice() {
    let error = failure("<script>import { chunk } from 'lodash-es'; chunk([]);</script>");
    assert!(error.contains("lodash-es") && error.contains("https://esm.sh/"), "{error}");
}

#[test]
fn a_url_import_is_left_to_the_browser() {
    let dir = tempfile::tempdir().unwrap();
    let deck = dir.path().join("deck.svelte");
    let source = "<script>import x from 'https://esm.sh/x@1'; const y = x();</script>{y}";
    std::fs::write(&deck, source).unwrap();
    let (js, _) = build(&deck, &[]);
    assert!(js.contains("https://esm.sh/x@1"));
}

#[test]
fn css_errors_name_the_file() {
    let error = failure("<p>x</p><style>p { background: url('./nope.png'); }</style>");
    assert!(error.contains("nope.png"), "{error}");
}

#[test]
fn unknown_languages_are_refused() {
    let deck = fixture("features/widget.svelte");
    let output = animotion(&["build", deck.to_str().unwrap(), "--lang", "klingon"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("klingon"));
}

#[test]
fn new_makes_a_deck_that_builds() {
    let dir = tempfile::tempdir().unwrap();
    let deck = dir.path().join("decks/hello.svelte");
    assert!(animotion(&["new", deck.to_str().unwrap()]).status.success());
    assert!(!animotion(&["new", deck.to_str().unwrap()]).status.success(), "overwrote it");
    build(&deck, &[]);
}

#[test]
fn licenses_cover_what_is_bundled() {
    let text = String::from_utf8(animotion(&["licenses"]).stdout).unwrap();
    for name in ["svelte", "reveal.js", "@animotion/core", "@fontsource/monaspace-neon"] {
        assert!(text.contains(&format!("==== {name} (")), "{name}");
    }
}
