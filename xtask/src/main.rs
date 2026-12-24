//! `cargo xtask vendor`: refreshes `vendor/npm/` from `vendor/packages.toml`.
//!
//! Needs `curl` and the npm registry, but no JavaScript toolchain.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use globset::{GlobBuilder, GlobSetBuilder};
use sha2::{Digest, Sha512};

#[derive(serde::Deserialize)]
struct Manifest {
    package: Vec<Package>,
}

#[derive(serde::Deserialize)]
struct Package {
    name: String,
    version: String,
    integrity: String,
    include: Vec<String>,
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("vendor") => vendor(),
        _ => bail!("usage: cargo xtask vendor"),
    }
}

fn vendor() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vendor");
    let manifest: Manifest = toml::from_str(&std::fs::read_to_string(root.join("packages.toml"))?)?;
    let out = root.join("npm");
    std::fs::create_dir_all(&out)?;

    let mut expected = Vec::new();
    for package in &manifest.package {
        let archive = pack(package).with_context(|| format!("vendoring {}", package.name))?;
        // Scoped names contain a slash; npm itself never allows `+` in a name.
        let file = format!("{}.tar.zst", package.name.replace('/', "+"));
        println!("{:>8} {}@{}", archive.len(), package.name, package.version);
        std::fs::write(out.join(&file), archive)?;
        expected.push(file);
    }
    for entry in std::fs::read_dir(&out)? {
        let entry = entry?;
        if !expected.iter().any(|name| entry.file_name() == name.as_str()) {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn pack(package: &Package) -> Result<Vec<u8>> {
    let Package { name, version, .. } = package;
    let base = name.rsplit('/').next().unwrap_or(name);
    let url = format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz");
    let output = Command::new("curl").args(["-fsSL", "--retry", "3", &url]).output()?;
    ensure!(output.status.success(), "{url}: {}", String::from_utf8_lossy(&output.stderr));

    let actual = format!("sha512-{}", BASE64_STANDARD.encode(Sha512::digest(&output.stdout)));
    ensure!(actual == package.integrity, "integrity mismatch: got {actual}");

    let mut include = GlobSetBuilder::new();
    for pattern in &package.include {
        include.add(GlobBuilder::new(pattern).literal_separator(true).build()?);
    }
    let include = include.build()?;

    // Sorted, with fixed metadata, so the same input always gives the same archive.
    let mut files = BTreeMap::new();
    let mut tarball = tar::Archive::new(flate2::read::GzDecoder::new(&output.stdout[..]));
    for entry in tarball.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().into_owned();
        // npm tarballs hold one top-level directory, usually but not always `package/`.
        let Some((_, path)) = path.split_once('/') else { continue };
        if entry.header().entry_type().is_file() && include.is_match(path) {
            let path = path.to_owned();
            let mut content = Vec::new();
            entry.read_to_end(&mut content)?;
            files.insert(path, content);
        }
    }
    ensure!(files.contains_key("package.json"), "no package.json matched");

    let mut tar = tar::Builder::new(Vec::new());
    for (path, content) in &files {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, path, &content[..])?;
    }
    Ok(zstd::encode_all(&tar.into_inner()?[..], 19)?)
}
