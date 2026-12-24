//! Lists the archives in `vendor/npm/` as `(package name, bytes)` for `src/npm.rs`.

use std::fmt::Write;
use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/npm");
    println!("cargo::rerun-if-changed={}", dir.display());

    let mut archives: Vec<_> = std::fs::read_dir(&dir)
        .expect("vendor/npm is missing: run `cargo xtask vendor`")
        .map(|entry| entry.unwrap().path())
        .collect();
    archives.sort();

    let mut out = String::from("[\n");
    for path in archives {
        let file = path.file_name().unwrap().to_str().unwrap();
        let name = file.trim_end_matches(".tar.zst").replace('+', "/");
        writeln!(out, "    ({name:?}, include_bytes!({path:?}) as &[u8]),").unwrap();
    }
    out.push(']');
    let to = Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("archives.rs");
    std::fs::write(to, out).unwrap();
}
